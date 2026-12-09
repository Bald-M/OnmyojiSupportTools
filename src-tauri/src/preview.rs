use std::{
    fs,
    future::Future,
    io::ErrorKind,
    path::{Path, PathBuf},
    pin::Pin,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    net::TcpStream,
    process::Child,
    sync::Mutex,
    task::JoinHandle,
    time::{sleep, timeout},
};

use crate::{
    device::{AppError, CommandRunner},
    diagnostics,
    process::background_command,
};

pub(crate) type PreviewSink = Arc<dyn Fn(Vec<u8>) + Send + Sync>;
pub(crate) type PreviewEndSink = Arc<dyn Fn(PreviewEnd) + Send + Sync>;
pub(crate) type PreviewSessionSink =
    Arc<dyn Fn(u32, u32) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

const SCRCPY_SERVER_DISTRIBUTION_JSON: &str = include_str!("../scrcpy-server-distribution.json");
const DEVICE_SERVER_PATH: &str = "/data/local/tmp/onmyoji-support-tools-scrcpy-server.jar";
const SCRCPY_CODEC_H264: u32 = 0x6832_3634;
const MAX_PACKET_BYTES: usize = 16 * 1024 * 1024;
const PREVIEW_STALL_TIMEOUT: Duration = Duration::from_secs(8);
const ADB_SETUP_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_ATTEMPTS: u32 = 50;
const CONNECT_DEADLINE: Duration = Duration::from_secs(10);
const CONNECT_INTERVAL: Duration = Duration::from_millis(100);
const DUMMY_BYTE_TIMEOUT: Duration = Duration::from_secs(2);
const SERVER_EXIT_GRACE: Duration = Duration::from_secs(2);
const MAX_PREVIEW_STDERR_BYTES: usize = 4 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PreviewEnd {
    pub code: PreviewEndCode,
    pub exit_code: Option<i32>,
    pub first_chunk_at: Option<u64>,
    pub last_chunk_at: Option<u64>,
    pub stderr: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) enum PreviewEndCode {
    #[serde(rename = "PREVIEW_STREAM_EOF")]
    StreamEof,
    #[serde(rename = "PREVIEW_READ_FAILED")]
    ReadFailed,
    #[serde(rename = "PREVIEW_STREAM_STALLED")]
    StreamStalled,
    #[serde(rename = "PREVIEW_PROCESS_EXITED")]
    ProcessExited,
    #[serde(rename = "PREVIEW_PROTOCOL_ERROR")]
    ProtocolError,
}

/// Everything the capture backend needs to start a preview for the active device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewLaunch {
    pub adb: PathBuf,
    /// Arguments placed before `-s <serial>`, e.g. the isolated bundled server port.
    pub adb_prefix: Vec<String>,
    pub serial: String,
    pub server: PathBuf,
}

#[derive(Clone)]
pub(crate) struct PreviewSinks {
    pub chunk: PreviewSink,
    /// Called with the encoded size each time a capture session (re)starts, before its packets.
    pub session: PreviewSessionSink,
    pub end: PreviewEndSink,
}

#[derive(Deserialize)]
struct ScrcpyServerDistribution {
    version: String,
    sha256: String,
}

fn scrcpy_server_distribution() -> ScrcpyServerDistribution {
    serde_json::from_str(SCRCPY_SERVER_DISTRIBUTION_JSON)
        .expect("scrcpy-server-distribution.json is valid")
}

pub(crate) fn validate_scrcpy_server(path: &Path) -> Result<(), AppError> {
    let invalid = |message: String| {
        AppError::new(
            "SCRCPY_SERVER_INVALID",
            message,
            "请重新安装应用后再启动实时预览；静态截图仍可使用",
        )
    };
    let bytes =
        fs::read(path).map_err(|error| invalid(format!("无法读取内置 scrcpy-server：{error}")))?;
    if format!("{:x}", Sha256::digest(bytes)) != scrcpy_server_distribution().sha256 {
        return Err(invalid("内置 scrcpy-server 校验失败".to_owned()));
    }
    Ok(())
}

fn epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamEnd {
    Eof,
    ReadFailed,
    Stalled,
    Protocol,
}

struct StreamResult {
    end: StreamEnd,
    first_chunk_at: Option<u64>,
    last_chunk_at: Option<u64>,
}

async fn read_exact_within<R: AsyncRead + Unpin>(
    reader: &mut R,
    buffer: &mut [u8],
    stall_timeout: Duration,
) -> Result<(), StreamEnd> {
    match timeout(stall_timeout, reader.read_exact(buffer)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(error)) if error.kind() == ErrorKind::UnexpectedEof => Err(StreamEnd::Eof),
        Ok(Err(_)) => Err(StreamEnd::ReadFailed),
        Err(_) => Err(StreamEnd::Stalled),
    }
}

async fn read_exact_or_end<R: AsyncRead + Unpin>(
    reader: &mut R,
    buffer: &mut [u8],
) -> Result<(), StreamEnd> {
    match reader.read_exact(buffer).await {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => Err(StreamEnd::Eof),
        Err(_) => Err(StreamEnd::ReadFailed),
    }
}

/// Reads the scrcpy video socket after the dummy byte: codec id, then session packets
/// (flag bit set, width, height) and media packets (12-byte header + Annex-B payload).
/// Each media packet is forwarded as exactly one chunk so the decoder can treat it as one
/// access unit (or one parameter-set config packet).
async fn forward_stream<R: AsyncRead + Unpin>(
    reader: &mut R,
    stall_timeout: Duration,
    sinks: &PreviewSinks,
) -> StreamResult {
    let mut first_chunk_at = None;
    let mut last_chunk_at = None;
    let outcome: Result<(), StreamEnd> = async {
        let mut codec = [0_u8; 4];
        read_exact_within(reader, &mut codec, stall_timeout).await?;
        if u32::from_be_bytes(codec) != SCRCPY_CODEC_H264 {
            return Err(StreamEnd::Protocol);
        }
        loop {
            let mut header = [0_u8; 12];
            if first_chunk_at.is_some() {
                // Once video is flowing, a static screen may legitimately send nothing:
                // some encoders (MuMu's OMX.google.h264.encoder) ignore scrcpy's repeat-frame
                // setting. A dead server or lost device still ends the read with EOF.
                read_exact_or_end(reader, &mut header).await?;
            } else {
                read_exact_within(reader, &mut header, stall_timeout).await?;
            }
            if header[0] & 0x80 != 0 {
                let width = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
                let height = u32::from_be_bytes([header[8], header[9], header[10], header[11]]);
                if width == 0 || height == 0 {
                    return Err(StreamEnd::Protocol);
                }
                (sinks.session)(width, height).await;
                continue;
            }
            let size = u32::from_be_bytes([header[8], header[9], header[10], header[11]]) as usize;
            if size == 0 || size > MAX_PACKET_BYTES {
                return Err(StreamEnd::Protocol);
            }
            let mut packet = vec![0_u8; size];
            read_exact_within(reader, &mut packet, stall_timeout).await?;
            let received_at = epoch_millis();
            first_chunk_at.get_or_insert(received_at);
            last_chunk_at = Some(received_at);
            (sinks.chunk)(packet);
        }
    }
    .await;
    let end = outcome.err().unwrap_or(StreamEnd::Eof);
    StreamResult {
        end,
        first_chunk_at,
        last_chunk_at,
    }
}

async fn read_truncated_stderr(mut stderr: impl AsyncRead + Unpin) -> Vec<u8> {
    let mut retained = Vec::new();
    let mut buffer = [0_u8; 1024];
    while let Ok(length) = stderr.read(&mut buffer).await {
        if length == 0 {
            break;
        }
        let remaining = MAX_PREVIEW_STDERR_BYTES.saturating_sub(retained.len());
        retained.extend_from_slice(&buffer[..length.min(remaining)]);
    }
    retained
}

fn stderr_text(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

#[async_trait]
pub(crate) trait PreviewSessionHandle: Send {
    async fn stop(self: Box<Self>);
}

#[async_trait]
pub(crate) trait PreviewBackend: Send + Sync {
    async fn start(
        &self,
        launch: PreviewLaunch,
        sinks: PreviewSinks,
        live: Arc<AtomicBool>,
    ) -> Result<Box<dyn PreviewSessionHandle>, AppError>;
}

/// Runs the pinned scrcpy-server on the device through the selected ADB and reads its
/// H.264 video socket over an `adb forward` tunnel owned by this session.
pub(crate) struct ScrcpyPreviewBackend {
    runner: Arc<dyn CommandRunner>,
    connect_attempts: u32,
    server_exit_grace: Duration,
}

impl ScrcpyPreviewBackend {
    pub(crate) fn new(runner: Arc<dyn CommandRunner>) -> Self {
        Self {
            runner,
            connect_attempts: CONNECT_ATTEMPTS,
            server_exit_grace: SERVER_EXIT_GRACE,
        }
    }
}

fn start_failed(message: impl Into<String>) -> AppError {
    AppError::new(
        "PREVIEW_START_FAILED",
        message,
        "请确认设备在线后重试；静态截图仍可使用",
    )
}

fn device_args(launch: &PreviewLaunch, args: &[&str]) -> Vec<String> {
    let mut values = launch.adb_prefix.clone();
    values.push("-s".to_owned());
    values.push(launch.serial.clone());
    values.extend(args.iter().map(|value| (*value).to_owned()));
    values
}

fn server_args(launch: &PreviewLaunch, version: &str, scid: u32) -> Vec<String> {
    let classpath = format!("CLASSPATH={DEVICE_SERVER_PATH}");
    let scid = format!("scid={scid:08x}");
    device_args(
        launch,
        &[
            "shell",
            &classpath,
            "app_process",
            "/",
            "com.genymobile.scrcpy.Server",
            version,
            &scid,
            "log_level=info",
            "tunnel_forward=true",
            "audio=false",
            "control=false",
            "video_codec=h264",
            "video_bit_rate=8000000",
            "downsize_on_error=false",
            "power_on=false",
            "send_device_meta=false",
            "send_dummy_byte=true",
            "send_frame_meta=true",
            "send_stream_meta=true",
        ],
    )
}

/// Removes the session's `adb forward` rule; failures are ignored because the rule may
/// already be gone with the device or the ADB server.
#[derive(Clone)]
struct ForwardRule {
    runner: Arc<dyn CommandRunner>,
    adb: PathBuf,
    remove_args: Vec<String>,
}

impl ForwardRule {
    async fn remove(&self) {
        let _ = self
            .runner
            .run(&self.adb, &self.remove_args, ADB_SETUP_TIMEOUT)
            .await;
    }
}

impl ScrcpyPreviewBackend {
    async fn run_setup(
        &self,
        launch: &PreviewLaunch,
        args: &[&str],
        failure: &str,
    ) -> Result<Vec<u8>, AppError> {
        let output = self
            .runner
            .run(&launch.adb, &device_args(launch, args), ADB_SETUP_TIMEOUT)
            .await?;
        if !output.success {
            let detail = if output.stderr.is_empty() {
                &output.stdout
            } else {
                &output.stderr
            };
            return Err(start_failed(match stderr_text(detail) {
                Some(detail) => format!(
                    "{failure}：{}",
                    detail.chars().take(240).collect::<String>()
                ),
                None => failure.to_owned(),
            }));
        }
        Ok(output.stdout)
    }

    async fn connect_video(&self, port: u16, child: &mut Child) -> Option<TcpStream> {
        let deadline = tokio::time::Instant::now() + CONNECT_DEADLINE;
        for _ in 0..self.connect_attempts {
            if tokio::time::Instant::now() >= deadline {
                return None;
            }
            if let Ok(Ok(mut stream)) =
                timeout(DUMMY_BYTE_TIMEOUT, TcpStream::connect(("127.0.0.1", port))).await
            {
                let mut dummy = [0_u8; 1];
                // `adb forward` accepts the connection even before the device listens, so only
                // the server's dummy byte proves the tunnel reached scrcpy-server.
                if let Ok(Ok(1)) = timeout(DUMMY_BYTE_TIMEOUT, stream.read(&mut dummy)).await {
                    let _ = stream.set_nodelay(true);
                    return Some(stream);
                }
            }
            if matches!(child.try_wait(), Ok(Some(_))) {
                return None;
            }
            sleep(CONNECT_INTERVAL).await;
        }
        None
    }
}

struct ScrcpyPreviewSession {
    task: JoinHandle<()>,
    forward: ForwardRule,
}

#[async_trait]
impl PreviewSessionHandle for ScrcpyPreviewSession {
    async fn stop(self: Box<Self>) {
        self.task.abort();
        let _ = self.task.await;
        self.forward.remove().await;
    }
}

#[async_trait]
impl PreviewBackend for ScrcpyPreviewBackend {
    async fn start(
        &self,
        launch: PreviewLaunch,
        sinks: PreviewSinks,
        live: Arc<AtomicBool>,
    ) -> Result<Box<dyn PreviewSessionHandle>, AppError> {
        let version = scrcpy_server_distribution().version;
        let server = launch.server.to_string_lossy().into_owned();
        self.run_setup(
            &launch,
            &["push", &server, DEVICE_SERVER_PATH],
            "无法把 scrcpy-server 推送到设备",
        )
        .await?;

        let scid = rand::random::<u32>() & 0x7fff_ffff;
        let socket = format!("localabstract:scrcpy_{scid:08x}");
        let stdout = self
            .run_setup(
                &launch,
                &["forward", "tcp:0", &socket],
                "无法建立实时预览 ADB 隧道",
            )
            .await?;
        let port = String::from_utf8_lossy(&stdout)
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .ok_or_else(|| start_failed("ADB 未返回实时预览隧道端口"))?;
        let forward = ForwardRule {
            runner: self.runner.clone(),
            adb: launch.adb.clone(),
            remove_args: device_args(&launch, &["forward", "--remove", &format!("tcp:{port}")]),
        };

        let trace_id = diagnostics::current_trace_id();
        let started = Instant::now();
        diagnostics::record("preview_process", "start", None, None);
        let mut command = background_command(&launch.adb);
        command
            .args(server_args(&launch, &version, scid))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                forward.remove().await;
                diagnostics::record(
                    "preview_process",
                    "failure",
                    Some("PREVIEW_START_FAILED"),
                    Some(started.elapsed()),
                );
                return Err(start_failed(format!("无法启动 scrcpy-server：{error}")));
            }
        };
        let stderr_task = child
            .stderr
            .take()
            .map(|stderr| tokio::spawn(read_truncated_stderr(stderr)));

        let Some(mut stream) = self.connect_video(port, &mut child).await else {
            let _ = child.kill().await;
            let stderr = match stderr_task {
                Some(task) => task.await.unwrap_or_default(),
                None => Vec::new(),
            };
            forward.remove().await;
            diagnostics::record(
                "preview_process",
                "failure",
                Some("PREVIEW_START_FAILED"),
                Some(started.elapsed()),
            );
            return Err(start_failed(match stderr_text(&stderr) {
                Some(detail) => format!(
                    "scrcpy-server 未能建立视频连接：{}",
                    detail.chars().take(240).collect::<String>()
                ),
                None => "scrcpy-server 未能建立视频连接".to_owned(),
            }));
        };

        let task_forward = forward.clone();
        let server_exit_grace = self.server_exit_grace;
        let task = tokio::spawn(async move {
            let stream_result = forward_stream(&mut stream, PREVIEW_STALL_TIMEOUT, &sinks).await;
            drop(stream);
            // Only a process that exited on its own has a meaningful status: a killed one
            // reports exit code 1 on Windows and would look like a server failure.
            let status = if stream_result.end == StreamEnd::Eof {
                timeout(server_exit_grace, child.wait())
                    .await
                    .ok()
                    .and_then(Result::ok)
            } else {
                None
            };
            if status.is_none() {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
            let stderr = match stderr_task {
                Some(task) => task.await.unwrap_or_default(),
                None => Vec::new(),
            };
            task_forward.remove().await;
            let code = match (stream_result.end, status.as_ref()) {
                (StreamEnd::Stalled, _) => PreviewEndCode::StreamStalled,
                (StreamEnd::ReadFailed, _) => PreviewEndCode::ReadFailed,
                (StreamEnd::Protocol, _) => PreviewEndCode::ProtocolError,
                (StreamEnd::Eof, Some(status)) if status.code().is_some_and(|code| code != 0) => {
                    PreviewEndCode::ProcessExited
                }
                (StreamEnd::Eof, _) => PreviewEndCode::StreamEof,
            };
            let exit_code = status.and_then(|status| status.code());
            let stable_code = match code {
                PreviewEndCode::StreamEof => "PREVIEW_STREAM_EOF",
                PreviewEndCode::ReadFailed => "PREVIEW_READ_FAILED",
                PreviewEndCode::StreamStalled => "PREVIEW_STREAM_STALLED",
                PreviewEndCode::ProcessExited => "PREVIEW_PROCESS_EXITED",
                PreviewEndCode::ProtocolError => "PREVIEW_PROTOCOL_ERROR",
            };
            diagnostics::preview_end(trace_id, stable_code, exit_code, &stderr, started.elapsed());
            live.store(false, Ordering::Release);
            (sinks.end)(PreviewEnd {
                code,
                exit_code,
                first_chunk_at: stream_result.first_chunk_at,
                last_chunk_at: stream_result.last_chunk_at,
                stderr: stderr_text(&stderr),
            });
        });

        diagnostics::record("preview_process", "success", None, Some(started.elapsed()));
        Ok(Box::new(ScrcpyPreviewSession { task, forward }))
    }
}

struct ActivePreview {
    device_serial: String,
    session: Box<dyn PreviewSessionHandle>,
    live: Arc<AtomicBool>,
}

pub(crate) struct PreviewController {
    backend: Arc<dyn PreviewBackend>,
    active: Mutex<Option<ActivePreview>>,
}

impl PreviewController {
    pub(crate) fn new(backend: Arc<dyn PreviewBackend>) -> Self {
        Self {
            backend,
            active: Mutex::new(None),
        }
    }

    pub(crate) async fn start(
        &self,
        launch: PreviewLaunch,
        sinks: PreviewSinks,
    ) -> Result<(), AppError> {
        // Holding the lock across the backend start serializes start/stop: a concurrent stop
        // or device switch waits for this session and then tears it down, and overlapping
        // starts can never detach a running session.
        let mut active = self.active.lock().await;
        if let Some(previous) = active.take() {
            previous.session.stop().await;
        }
        let device_serial = launch.serial.clone();
        let live = Arc::new(AtomicBool::new(true));
        let session = self.backend.start(launch, sinks, live.clone()).await?;
        *active = Some(ActivePreview {
            device_serial,
            session,
            live,
        });
        Ok(())
    }

    pub(crate) async fn stop(&self) {
        if let Some(active) = self.active.lock().await.take() {
            active.session.stop().await;
        }
    }

    pub(crate) async fn active_device_serial(&self) -> Option<String> {
        let mut active = self.active.lock().await;
        if active
            .as_ref()
            .is_some_and(|preview| !preview.live.load(Ordering::Acquire))
        {
            active.take();
        }
        active.as_ref().map(|preview| preview.device_serial.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::{process::Command as StdCommand, time::Instant};

    use super::*;
    use crate::device::CommandOutput;
    use tokio::{
        io::AsyncWriteExt,
        net::{TcpListener, TcpStream as TokioTcpStream},
    };

    fn test_sinks(
        chunks: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
        sessions: Arc<std::sync::Mutex<Vec<(u32, u32)>>>,
        end: PreviewEndSink,
    ) -> PreviewSinks {
        PreviewSinks {
            chunk: Arc::new(move |chunk| chunks.lock().unwrap().push(chunk)),
            session: Arc::new(move |width, height| {
                sessions.lock().unwrap().push((width, height));
                Box::pin(async {})
            }),
            end,
        }
    }

    fn session_packet(width: u32, height: u32) -> Vec<u8> {
        let mut packet = vec![0x80, 0, 0, 0];
        packet.extend(width.to_be_bytes());
        packet.extend(height.to_be_bytes());
        packet
    }

    fn media_packet(flags: u64, payload: &[u8]) -> Vec<u8> {
        let mut packet = flags.to_be_bytes().to_vec();
        packet.extend((payload.len() as u32).to_be_bytes());
        packet.extend(payload);
        packet
    }

    fn scrcpy_stream(sessions: &[(u32, u32)]) -> Vec<u8> {
        let mut bytes = SCRCPY_CODEC_H264.to_be_bytes().to_vec();
        for (width, height) in sessions {
            bytes.extend(session_packet(*width, *height));
            bytes.extend(media_packet(1 << 62, &[0, 0, 0, 1, 0x67, 1]));
            bytes.extend(media_packet((1 << 61) | 7, &[0, 0, 0, 1, 0x65, 2]));
        }
        bytes
    }

    #[test]
    fn pinned_server_distribution_is_readable() {
        let distribution = scrcpy_server_distribution();
        assert_eq!(distribution.version, "5.0.1");
        assert_eq!(distribution.sha256.len(), 64);
    }

    #[test]
    fn server_validation_rejects_unexpected_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("scrcpy-server");
        std::fs::write(&path, b"not the pinned server").unwrap();

        let error = validate_scrcpy_server(&path).unwrap_err();

        assert_eq!(error.code, "SCRCPY_SERVER_INVALID");
    }

    #[tokio::test]
    async fn stream_forwards_one_chunk_per_packet_and_reports_each_session_size() {
        let bytes = scrcpy_stream(&[(1280, 720), (720, 1280)]);
        let chunks = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sessions = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sinks = test_sinks(chunks.clone(), sessions.clone(), Arc::new(|_| {}));

        let result = forward_stream(&mut bytes.as_slice(), Duration::from_secs(1), &sinks).await;

        assert_eq!(result.end, StreamEnd::Eof);
        assert_eq!(*sessions.lock().unwrap(), vec![(1280, 720), (720, 1280)]);
        assert_eq!(
            *chunks.lock().unwrap(),
            vec![
                vec![0, 0, 0, 1, 0x67, 1],
                vec![0, 0, 0, 1, 0x65, 2],
                vec![0, 0, 0, 1, 0x67, 1],
                vec![0, 0, 0, 1, 0x65, 2],
            ]
        );
        assert!(result.first_chunk_at.is_some());
    }

    #[tokio::test]
    async fn stream_rejects_a_non_h264_codec_and_oversized_packets() {
        let sinks = test_sinks(Default::default(), Default::default(), Arc::new(|_| {}));
        let mut wrong_codec = 0x6832_3635_u32.to_be_bytes().to_vec();
        wrong_codec.extend(session_packet(1280, 720));
        let result =
            forward_stream(&mut wrong_codec.as_slice(), Duration::from_secs(1), &sinks).await;
        assert_eq!(result.end, StreamEnd::Protocol);

        let mut oversized = SCRCPY_CODEC_H264.to_be_bytes().to_vec();
        oversized.extend(0_u64.to_be_bytes());
        oversized.extend((MAX_PACKET_BYTES as u32 + 1).to_be_bytes());
        let result =
            forward_stream(&mut oversized.as_slice(), Duration::from_secs(1), &sinks).await;
        assert_eq!(result.end, StreamEnd::Protocol);
    }

    /// #23: a preview left alone must not end because of a capture time limit, and keeping it
    /// alive must never depend on input sent to the device.
    #[test]
    fn server_launch_has_no_time_limit_and_no_control_channel() {
        let launch = PreviewLaunch {
            adb: PathBuf::from("adb"),
            adb_prefix: Vec::new(),
            serial: "device-1".to_owned(),
            server: PathBuf::from("scrcpy-server"),
        };

        let args = server_args(&launch, "5.0.1", 1);

        assert!(!args.iter().any(|arg| arg.starts_with("time_limit=")));
        assert!(!args.iter().any(|arg| arg == "screenrecord"));
        assert!(args.iter().any(|arg| arg == "control=false"));
    }

    #[tokio::test]
    async fn watchdog_is_refreshed_by_each_packet() {
        let (mut writer, mut reader) = tokio::io::duplex(256);
        let chunks = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sinks = test_sinks(chunks.clone(), Default::default(), Arc::new(|_| {}));
        let writer_task = tokio::spawn(async move {
            writer
                .write_all(&SCRCPY_CODEC_H264.to_be_bytes())
                .await
                .unwrap();
            for byte in 0..4_u8 {
                writer.write_all(&media_packet(0, &[byte])).await.unwrap();
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });

        let result = forward_stream(&mut reader, Duration::from_millis(35), &sinks).await;

        writer_task.await.unwrap();
        assert_eq!(result.end, StreamEnd::Eof);
        assert_eq!(chunks.lock().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn watchdog_reports_a_missing_first_frame() {
        let (mut writer, mut reader) = tokio::io::duplex(256);
        writer
            .write_all(&SCRCPY_CODEC_H264.to_be_bytes())
            .await
            .unwrap();
        let sinks = test_sinks(Default::default(), Default::default(), Arc::new(|_| {}));

        let result = forward_stream(&mut reader, Duration::from_millis(20), &sinks).await;

        assert_eq!(result.end, StreamEnd::Stalled);
        assert!(result.first_chunk_at.is_none());
    }

    #[tokio::test]
    async fn watchdog_reports_a_packet_cut_off_mid_payload() {
        let (mut writer, mut reader) = tokio::io::duplex(256);
        writer
            .write_all(&SCRCPY_CODEC_H264.to_be_bytes())
            .await
            .unwrap();
        writer.write_all(&media_packet(0, &[1])).await.unwrap();
        let truncated = media_packet(1, &[1, 2, 3, 4]);
        writer
            .write_all(&truncated[..truncated.len() - 2])
            .await
            .unwrap();
        let sinks = test_sinks(Default::default(), Default::default(), Arc::new(|_| {}));

        let result = forward_stream(&mut reader, Duration::from_millis(20), &sinks).await;

        assert_eq!(result.end, StreamEnd::Stalled);
        assert_eq!(result.first_chunk_at, result.last_chunk_at);
    }

    #[tokio::test]
    async fn a_static_screen_gap_after_the_first_frame_is_not_a_stall() {
        let (mut writer, mut reader) = tokio::io::duplex(256);
        let chunks = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sinks = test_sinks(chunks.clone(), Default::default(), Arc::new(|_| {}));
        let writer_task = tokio::spawn(async move {
            writer
                .write_all(&SCRCPY_CODEC_H264.to_be_bytes())
                .await
                .unwrap();
            writer.write_all(&media_packet(0, &[1])).await.unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await;
            writer.write_all(&media_packet(1, &[2])).await.unwrap();
        });

        let result = forward_stream(&mut reader, Duration::from_millis(20), &sinks).await;

        writer_task.await.unwrap();
        assert_eq!(result.end, StreamEnd::Eof);
        assert_eq!(chunks.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn stderr_is_drained_but_only_the_safe_prefix_is_retained() {
        let (mut writer, reader) = tokio::io::duplex(MAX_PREVIEW_STDERR_BYTES * 2);
        let expected = vec![b'x'; MAX_PREVIEW_STDERR_BYTES * 2];
        writer.write_all(&expected).await.unwrap();
        drop(writer);

        let retained = read_truncated_stderr(reader).await;

        assert_eq!(retained, expected[..MAX_PREVIEW_STDERR_BYTES]);
    }

    /// Answers ADB setup commands like a device would and records every call.
    struct TunnelRunner {
        port: u16,
        calls: Mutex<Vec<Vec<String>>>,
    }

    #[async_trait]
    impl CommandRunner for TunnelRunner {
        async fn run(
            &self,
            _program: &Path,
            args: &[String],
            _limit: Duration,
        ) -> Result<CommandOutput, AppError> {
            self.calls.lock().await.push(args.to_vec());
            let stdout = if args.iter().any(|arg| arg == "tcp:0") {
                format!("{}\n", self.port).into_bytes()
            } else {
                Vec::new()
            };
            Ok(CommandOutput {
                success: true,
                stdout,
                stderr: Vec::new(),
            })
        }
    }

    #[test]
    #[ignore = "stands in for the adb shell running scrcpy-server"]
    fn fake_scrcpy_server_process() {
        if let Some(path) =
            std::env::args().find_map(|arg| arg.strip_prefix("pidfile=").map(PathBuf::from))
        {
            std::fs::write(path, std::process::id().to_string()).unwrap();
        }
        std::thread::sleep(Duration::from_secs(30));
    }

    /// Runs this test binary as the "adb" executable: everything after `--` is a libtest
    /// filter, so only the named ignored test runs and the scrcpy arguments are inert.
    fn fake_launch(test_name: &str, pid_file: &Path) -> PreviewLaunch {
        PreviewLaunch {
            adb: std::env::current_exe().unwrap(),
            adb_prefix: strings(&[
                "--ignored",
                "--exact",
                "--nocapture",
                "--",
                test_name,
                &format!("pidfile={}", pid_file.display()),
            ]),
            serial: "device-1".to_owned(),
            server: PathBuf::from("scrcpy-server"),
        }
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    async fn serve_device_side(listener: TcpListener, stream_bytes: Vec<u8>) -> TokioTcpStream {
        let (mut socket, _) = listener.accept().await.unwrap();
        socket.write_all(&[0]).await.unwrap();
        socket.write_all(&stream_bytes).await.unwrap();
        socket
    }

    async fn wait_for_pid(pid_file: &Path) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(pid) = std::fs::read_to_string(pid_file)
                .ok()
                .and_then(|pid| pid.parse().ok())
            {
                return pid;
            }
            assert!(
                Instant::now() < deadline,
                "fake server did not report its pid"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn assert_process_exits(pid: u32) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while process_exists(pid) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!process_exists(pid), "scrcpy server process {pid} survived");
    }

    #[cfg(unix)]
    fn process_exists(pid: u32) -> bool {
        StdCommand::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "stat="])
            .output()
            .is_ok_and(|output| {
                let stat = String::from_utf8_lossy(&output.stdout);
                output.status.success() && !stat.trim().is_empty() && !stat.trim().starts_with('Z')
            })
    }

    #[cfg(windows)]
    fn process_exists(pid: u32) -> bool {
        StdCommand::new("tasklist.exe")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .is_ok_and(|output| {
                String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\""))
            })
    }

    #[tokio::test]
    async fn session_streams_packets_then_stop_kills_the_server_and_removes_the_tunnel() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let runner = Arc::new(TunnelRunner {
            port,
            calls: Mutex::new(Vec::new()),
        });
        let device = tokio::spawn(serve_device_side(listener, scrcpy_stream(&[(1920, 1080)])));
        let chunks = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sessions = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sinks = test_sinks(chunks.clone(), sessions.clone(), Arc::new(|_| {}));
        let live = Arc::new(AtomicBool::new(true));
        let directory = tempfile::tempdir().unwrap();
        let pid_file = directory.path().join("server.pid");
        let launch = fake_launch("preview::tests::fake_scrcpy_server_process", &pid_file);
        let prefix = launch.adb_prefix.len();

        let session = ScrcpyPreviewBackend::new(runner.clone())
            .start(launch, sinks, live.clone())
            .await
            .unwrap();
        let _device_socket = device.await.unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while chunks.lock().unwrap().len() < 2 {
            assert!(Instant::now() < deadline, "packets were not forwarded");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(*sessions.lock().unwrap(), vec![(1920, 1080)]);
        let pid = wait_for_pid(&pid_file).await;
        assert!(process_exists(pid));

        session.stop().await;

        assert_process_exits(pid).await;
        let calls = runner.calls.lock().await;
        assert_eq!(
            calls[0][prefix..],
            strings(&[
                "-s",
                "device-1",
                "push",
                "scrcpy-server",
                DEVICE_SERVER_PATH
            ])
        );
        assert_eq!(
            calls[1][prefix..prefix + 4],
            strings(&["-s", "device-1", "forward", "tcp:0"])
        );
        assert!(calls[1][prefix + 4].starts_with("localabstract:scrcpy_"));
        assert_eq!(
            calls.last().unwrap()[prefix..],
            strings(&[
                "-s",
                "device-1",
                "forward",
                "--remove",
                &format!("tcp:{port}")
            ])
        );
        assert!(
            live.load(Ordering::Acquire),
            "aborted session must not report a stream end"
        );
    }

    #[tokio::test]
    async fn server_closing_the_socket_ends_the_session_and_removes_the_tunnel() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let runner = Arc::new(TunnelRunner {
            port,
            calls: Mutex::new(Vec::new()),
        });
        let device = tokio::spawn(serve_device_side(listener, scrcpy_stream(&[(1280, 720)])));
        let (ended_tx, ended_rx) = tokio::sync::oneshot::channel();
        let ended_tx = std::sync::Mutex::new(Some(ended_tx));
        let sinks = test_sinks(
            Default::default(),
            Default::default(),
            Arc::new(move |end| {
                if let Some(sender) = ended_tx.lock().unwrap().take() {
                    let _ = sender.send(end);
                }
            }),
        );
        let live = Arc::new(AtomicBool::new(true));
        let directory = tempfile::tempdir().unwrap();
        let pid_file = directory.path().join("server.pid");

        let session = ScrcpyPreviewBackend::new(runner.clone())
            .start(
                fake_launch("preview::tests::fake_scrcpy_server_process", &pid_file),
                sinks,
                live.clone(),
            )
            .await
            .unwrap();
        drop(device.await.unwrap());
        let end = tokio::time::timeout(Duration::from_secs(10), ended_rx)
            .await
            .unwrap()
            .unwrap();

        assert_eq!(end.code, PreviewEndCode::StreamEof);
        assert!(end.first_chunk_at.is_some());
        assert!(!live.load(Ordering::Acquire));
        assert_process_exits(wait_for_pid(&pid_file).await).await;
        assert!(
            runner
                .calls
                .lock()
                .await
                .iter()
                .any(|call| call.contains(&"--remove".to_owned()))
        );
        session.stop().await;
    }

    #[tokio::test]
    async fn start_fails_without_a_dummy_byte_and_cleans_up() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        // Accept and immediately close, like `adb forward` when nothing listens on the device.
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                drop(socket);
            }
        });
        let runner = Arc::new(TunnelRunner {
            port,
            calls: Mutex::new(Vec::new()),
        });
        let backend = ScrcpyPreviewBackend {
            runner: runner.clone(),
            connect_attempts: 3,
            server_exit_grace: SERVER_EXIT_GRACE,
        };
        let directory = tempfile::tempdir().unwrap();
        let pid_file = directory.path().join("server.pid");

        let error = match backend
            .start(
                fake_launch("preview::tests::fake_scrcpy_server_process", &pid_file),
                test_sinks(Default::default(), Default::default(), Arc::new(|_| {})),
                Arc::new(AtomicBool::new(true)),
            )
            .await
        {
            Ok(_) => panic!("start must fail without a dummy byte"),
            Err(error) => error,
        };

        assert_eq!(error.code, "PREVIEW_START_FAILED");
        assert!(
            runner
                .calls
                .lock()
                .await
                .last()
                .unwrap()
                .contains(&"--remove".to_owned())
        );
        // On a slow runner the fake server may be killed before it writes its pid file.
        if let Some(pid) = std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|pid| pid.parse().ok())
        {
            assert_process_exits(pid).await;
        }
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn preview_server_process_does_not_create_a_console_window() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let runner = Arc::new(TunnelRunner {
            port,
            calls: Mutex::new(Vec::new()),
        });
        let device = tokio::spawn(serve_device_side(listener, scrcpy_stream(&[(1280, 720)])));
        let (ended_tx, ended_rx) = tokio::sync::oneshot::channel();
        let ended_tx = std::sync::Mutex::new(Some(ended_tx));
        let sinks = test_sinks(
            Default::default(),
            Default::default(),
            Arc::new(move |end| {
                if let Some(sender) = ended_tx.lock().unwrap().take() {
                    let _ = sender.send(end);
                }
            }),
        );

        let directory = tempfile::tempdir().unwrap();
        let backend = ScrcpyPreviewBackend {
            runner,
            connect_attempts: CONNECT_ATTEMPTS,
            // The probe must exit on its own; never kill it before it reports its exit code.
            server_exit_grace: Duration::from_secs(30),
        };
        let session = backend
            .start(
                fake_launch(
                    "process::tests::console_window_probe",
                    &directory.path().join("unused.pid"),
                ),
                sinks,
                Arc::new(AtomicBool::new(true)),
            )
            .await
            .unwrap();
        drop(device.await.unwrap());
        let end = tokio::time::timeout(Duration::from_secs(10), ended_rx)
            .await
            .unwrap()
            .unwrap();

        assert_eq!(end.code, PreviewEndCode::StreamEof);
        assert_eq!(end.exit_code, Some(0));
        session.stop().await;
    }

    struct SlowBackend {
        stops: Arc<std::sync::atomic::AtomicUsize>,
    }
    struct CountedSession {
        stops: Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait]
    impl PreviewSessionHandle for CountedSession {
        async fn stop(self: Box<Self>) {
            self.stops.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[async_trait]
    impl PreviewBackend for SlowBackend {
        async fn start(
            &self,
            _launch: PreviewLaunch,
            _sinks: PreviewSinks,
            _live: Arc<AtomicBool>,
        ) -> Result<Box<dyn PreviewSessionHandle>, AppError> {
            tokio::time::sleep(Duration::from_millis(50)).await;
            Ok(Box::new(CountedSession {
                stops: self.stops.clone(),
            }))
        }
    }

    #[tokio::test]
    async fn stop_during_a_slow_start_tears_down_the_new_session() {
        let stops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let controller = Arc::new(PreviewController::new(Arc::new(SlowBackend {
            stops: stops.clone(),
        })));
        let starting = {
            let controller = controller.clone();
            tokio::spawn(async move {
                controller
                    .start(
                        fake_launch("unused", Path::new("unused.pid")),
                        test_sinks(Default::default(), Default::default(), Arc::new(|_| {})),
                    )
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;

        controller.stop().await;

        starting.await.unwrap().unwrap();
        assert_eq!(stops.load(Ordering::SeqCst), 1);
        assert!(controller.active_device_serial().await.is_none());
    }

    struct EndedBackend;
    struct EndedSession;

    #[async_trait]
    impl PreviewSessionHandle for EndedSession {
        async fn stop(self: Box<Self>) {}
    }

    #[async_trait]
    impl PreviewBackend for EndedBackend {
        async fn start(
            &self,
            _launch: PreviewLaunch,
            sinks: PreviewSinks,
            live: Arc<AtomicBool>,
        ) -> Result<Box<dyn PreviewSessionHandle>, AppError> {
            live.store(false, Ordering::Release);
            (sinks.end)(PreviewEnd {
                code: PreviewEndCode::StreamEof,
                exit_code: Some(0),
                first_chunk_at: None,
                last_chunk_at: None,
                stderr: None,
            });
            Ok(Box::new(EndedSession))
        }
    }

    #[tokio::test]
    async fn completed_stream_is_not_reported_as_an_active_preview() {
        let controller = PreviewController::new(Arc::new(EndedBackend));
        let ended = Arc::new(AtomicBool::new(false));
        let ended_for_callback = ended.clone();

        controller
            .start(
                fake_launch("unused", Path::new("unused.pid")),
                test_sinks(
                    Default::default(),
                    Default::default(),
                    Arc::new(move |_| ended_for_callback.store(true, Ordering::Release)),
                ),
            )
            .await
            .unwrap();

        assert!(ended.load(Ordering::Acquire));
        assert!(controller.active_device_serial().await.is_none());
    }
}
