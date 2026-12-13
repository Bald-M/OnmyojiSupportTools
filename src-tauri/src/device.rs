use std::{
    collections::HashSet,
    env, fs,
    net::{IpAddr, SocketAddr, TcpListener},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::{Mutex, RwLock},
    time::timeout,
};

use crate::activity::{
    ActivityConfig, ActivityKind, ActivitySession, ClickRecord, FarmingLoop, LoopPhase,
    MAX_NAVIGATION_SECONDS, MAX_NAVIGATION_STEPS, NavigationProgress, PageRef, PopupMatch,
    RecognitionResult, Rect as ActivityRect, STABLE_FRAME_THRESHOLD, SafeAction, TaskEvent,
    TaskStatus, TicketGaugeEvaluation, TicketUnknownReason, TicketVerdict, VisualFeature,
    confirm_ticket_gauge, ensure_frame_matches, evaluate_ticket_gauge, extract_feature,
    features_match, next_navigation_step, recognize, recognize_popup, regions_stable,
    sample_regions, session_targets, transition_allowed, validate_farming_loop,
};
use crate::click::{ClickTarget, FrameBounds, Point, sample_target};
use crate::diagnostics;
use crate::emulator_discovery::{
    DiscoveredMuMuInstance, LocalEmulatorDiscovery, MuMuDiscovery, SystemLocalEmulatorDiscovery,
};
use crate::notification::{
    self, NotificationSettings, Notifier, PauseDetails, SecretStore, SmtpNotifier,
};
use crate::preview::{
    PreviewBackend, PreviewController, PreviewEndSink, PreviewLaunch, PreviewSessionSink,
    PreviewSink, PreviewSinks, ScrcpyPreviewBackend, validate_scrcpy_server,
};
use crate::process::background_command;
use crate::timeline::{ActivityTimeline, TimelineStep, safe_reason};
use rand::{Rng, SeedableRng, rngs::StdRng};

const ADB_TIMEOUT: Duration = Duration::from_secs(8);
const BUNDLED_ADB_SERVER_PORT: u16 = 5038;
const BUNDLED_ADB_DISTRIBUTION_JSON: &str = include_str!("../adb-distribution.json");
const MAX_ADB_SERVER_STATUS_BYTES: usize = 1024 * 1024;
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const STABLE_WAIT_LIMIT: Duration = Duration::from_secs(10);
/// How long frames that match no single page may follow a sent tap before the task pauses.
/// Taps start in-game transitions (battle entry, result animations) whose frames belong to
/// no calibrated page; no input is sent while waiting.
const TRANSITION_GRACE: Duration = Duration::from_secs(30);
/// How long the task stays on the chapter map after tapping a target before it searches and taps
/// once more; by then the character has long stopped walking without starting a battle.
const CHAPTER_MAP_RETRY_AFTER: Duration = Duration::from_secs(15);
/// How long after a page or jump tap, until a page is recognized again, global known popups are
/// ignored: loading frames of the next page can look like a popup, and closing it would tap
/// whatever the next page shows there. A popup that is still there afterwards is closed.
const POPUP_AFTER_TAP_DELAY: Duration = Duration::from_secs(10);

#[async_trait]
trait ActivityRuntime: Send + Sync {
    fn now(&self) -> tokio::time::Instant;
    fn random_seed(&self) -> u64;
    async fn sleep(&self, duration: Duration);
}

struct SystemActivityRuntime;

#[async_trait]
impl ActivityRuntime for SystemActivityRuntime {
    fn now(&self) -> tokio::time::Instant {
        tokio::time::Instant::now()
    }

    fn random_seed(&self) -> u64 {
        rand::rng().random()
    }

    async fn sleep(&self, duration: Duration) {
        tokio::time::sleep(duration).await;
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbCandidate {
    pub path: String,
    pub source: AdbSource,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AdbSource {
    Saved,
    Bundled,
    #[cfg(target_os = "windows")]
    MuMu12,
    #[cfg(target_os = "windows")]
    LdPlayer9,
    Path,
    Manual,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSummary {
    pub serial: String,
    pub display_name: String,
    pub model: Option<String>,
    pub status: DeviceStatus,
    pub transport: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceStatus {
    Online,
    Offline,
    Unauthorized,
    Unknown,
}

impl DeviceStatus {
    #[cfg(test)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Offline => "offline",
            Self::Unauthorized => "unauthorized",
            Self::Unknown => "unknown",
        }
    }
}

fn log_adb_source(source: AdbSource) {
    let label = match source {
        AdbSource::Saved => "saved",
        AdbSource::Bundled => "bundled",
        #[cfg(target_os = "windows")]
        AdbSource::MuMu12 => "mumu12",
        #[cfg(target_os = "windows")]
        AdbSource::LdPlayer9 => "ldplayer9",
        AdbSource::Path => "path",
        AdbSource::Manual => "manual",
    };
    diagnostics::adb_source(label);
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectEndpoint {
    pub host: String,
    pub port: u16,
}

pub(crate) type PreviewFrameSink = Arc<dyn Fn(FrameSummary) + Send + Sync>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameSummary {
    pub width: u32,
    pub height: u32,
    pub device_serial: String,
    pub captured_at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TapReceipt {
    pub device_serial: String,
    pub target: ClickTarget,
    pub delay_ms: u64,
    pub final_point: Point,
    pub press_duration_ms: u64,
    pub completed_at: u64,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClickSettings {
    pub delay_minimum_ms: u64,
    pub delay_maximum_ms: u64,
    pub point_radius: u32,
    pub press_minimum_ms: u64,
    pub press_maximum_ms: u64,
}

impl Default for ClickSettings {
    fn default() -> Self {
        Self {
            delay_minimum_ms: if cfg!(test) { 0 } else { 300 },
            delay_maximum_ms: if cfg!(test) { 0 } else { 900 },
            point_radius: 6,
            press_minimum_ms: 45,
            press_maximum_ms: 120,
        }
    }
}

impl ClickSettings {
    fn validate(self) -> Result<Self, AppError> {
        if self.delay_minimum_ms > self.delay_maximum_ms
            || self.point_radius == 0
            || self.press_minimum_ms == 0
            || self.press_minimum_ms > self.press_maximum_ms
        {
            return Err(AppError::new(
                "CLICK_CONFIG_INVALID",
                "随机点击配置范围无效",
                "请检查延时、偏移半径和按压时长",
            ));
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    pub adb_candidates: Vec<AdbCandidate>,
    pub selected_adb: Option<AdbCandidate>,
    pub devices: Vec<DeviceSummary>,
    pub active_device_serial: Option<String>,
    pub last_frame: Option<FrameSummary>,
    pub last_endpoint: Option<ConnectEndpoint>,
    pub preview_device_serial: Option<String>,
    pub click_settings: ClickSettings,
    pub activity_configs: Vec<ActivityConfig>,
    pub activity_session: ActivitySession,
    pub device_discovery_warnings: Vec<String>,
    pub notification: NotificationState,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationState {
    pub settings: NotificationSettings,
    /// Whether an SMTP authorization code is stored. The code itself never leaves the backend.
    pub has_password: bool,
    pub last_result: Option<NotificationResult>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationResult {
    pub success: bool,
    pub message: String,
    /// Unix time in milliseconds.
    pub at_ms: u64,
}

impl NotificationResult {
    fn now(success: bool, message: impl Into<String>) -> Self {
        Self {
            success,
            message: message.into(),
            at_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_millis() as u64),
        }
    }
}

/// A safety pause that may still need a mail. Pauses the user caused clear it.
struct PauseNotice {
    /// Distinguishes this pause from a later one, so a slow delivery never acts on a newer pause.
    id: u64,
    /// Runtime clock when the dispatcher first saw this pause.
    first_seen: Option<tokio::time::Instant>,
    failed_attempts: u8,
    next_attempt_at: Option<tokio::time::Instant>,
}

/// Automatic deliveries per pause before giving up, so a transient SMTP error is retried.
const PAUSE_NOTICE_ATTEMPTS: u8 = 3;
const PAUSE_NOTICE_RETRY_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[error("{message}")]
pub struct AppError {
    pub code: &'static str,
    pub message: String,
    pub recovery: Option<String>,
}

impl AppError {
    pub(crate) fn new(
        code: &'static str,
        message: impl Into<String>,
        recovery: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            recovery: Some(recovery.into()),
        }
    }
}

#[derive(Debug)]
pub(crate) struct CommandOutput {
    pub(crate) success: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

#[async_trait]
pub(crate) trait CommandRunner: Send + Sync {
    async fn run(
        &self,
        program: &Path,
        args: &[String],
        limit: Duration,
    ) -> Result<CommandOutput, AppError>;
}

struct ProcessRunner;

#[async_trait]
impl CommandRunner for ProcessRunner {
    async fn run(
        &self,
        program: &Path,
        args: &[String],
        limit: Duration,
    ) -> Result<CommandOutput, AppError> {
        let started = std::time::Instant::now();
        let class = diagnostics::command_class(args);
        let mut command = background_command(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let result = match timeout(limit, command.output()).await {
            Err(_) => {
                diagnostics::command_result(class, limit, started.elapsed(), Err("ADB_TIMEOUT"));
                return Err(AppError::new(
                    "ADB_TIMEOUT",
                    "ADB 操作超时",
                    "请确认模拟器仍在运行，然后重试",
                ));
            }
            Ok(Err(error)) => {
                diagnostics::command_result(class, limit, started.elapsed(), Err("ADB_NOT_FOUND"));
                return Err(AppError::new(
                    "ADB_NOT_FOUND",
                    format!("无法启动 ADB：{error}"),
                    "请重新选择有效的 adb.exe",
                ));
            }
            Ok(Ok(result)) => result,
        };

        diagnostics::command_result(
            class,
            limit,
            started.elapsed(),
            Ok(diagnostics::CommandResult {
                success: result.status.success(),
                exit_code: result.status.code(),
                stdout: &result.stdout,
                stderr: &result.stderr,
            }),
        );

        Ok(CommandOutput {
            success: result.status.success(),
            stdout: result.stdout,
            stderr: result.stderr,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AdbServerIdentity {
    version: String,
    executable_absolute_path: PathBuf,
}

#[derive(Clone, PartialEq, prost::Message)]
struct AdbServerStatusProto {
    #[prost(string, tag = "5")]
    version: String,
    #[prost(string, tag = "6")]
    build: String,
    #[prost(string, tag = "7")]
    executable_absolute_path: String,
}

#[async_trait]
trait AdbServerProbe: Send + Sync {
    async fn identity(&self, port: u16, limit: Duration) -> Result<AdbServerIdentity, AppError>;
}

struct SmartSocketAdbServerProbe;

#[async_trait]
impl AdbServerProbe for SmartSocketAdbServerProbe {
    async fn identity(&self, port: u16, limit: Duration) -> Result<AdbServerIdentity, AppError> {
        query_adb_server_identity(port, limit).await
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct StoredConfig {
    adb_path: Option<PathBuf>,
    active_device_serial: Option<String>,
    last_endpoint: Option<ConnectEndpoint>,
    #[serde(default)]
    click_settings: ClickSettings,
    #[serde(default)]
    activity_configs: Vec<ActivityConfig>,
    #[serde(default)]
    notification: NotificationSettings,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BundledAdbDistribution {
    version: String,
    files: Vec<BundledAdbFile>,
}

#[derive(Deserialize)]
struct BundledAdbFile {
    name: String,
    sha256: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BundledAdbIntegrity {
    Verify,
    #[cfg(test)]
    Skip,
}

/// A replacement frame invalidates planned input, but cannot undo an acknowledged swipe.
#[derive(Clone, Copy, PartialEq, Eq)]
struct InputGeneration {
    click: u64,
    frame: u64,
    manual: u64,
}

#[derive(Default)]
struct RuntimeState {
    initialized: bool,
    adb_candidates: Vec<AdbCandidate>,
    selected_adb: Option<AdbCandidate>,
    devices: Vec<DeviceSummary>,
    active_device_serial: Option<String>,
    last_frame: Option<FrameSummary>,
    config: StoredConfig,
    click_generation: u64,
    /// Manual input invalidates planned actions without discarding replies for sent commands.
    manual_generation: u64,
    last_click: Option<(String, Point)>,
    last_frame_bytes: Option<Vec<u8>>,
    activity_session: ActivitySession,
    activity_deadline: Option<tokio::time::Instant>,
    navigation_deadline: Option<tokio::time::Instant>,
    stable_wait: Option<StableWait>,
    /// Runtime clock of the first unrecognized frame in the current run of them after a tap.
    unrecognized_since: Option<tokio::time::Instant>,
    /// Runtime clock of the first frame in the current run of out-of-flow pages during a battle.
    unexpected_since: Option<tokio::time::Instant>,
    /// Whether the task has sent a tap since it started, switched loop phase or resumed.
    tapped_since_resume: bool,
    /// When the last chapter map target was tapped, for the single retry after a missed tap.
    chapter_map_tapped_at: Option<tokio::time::Instant>,
    /// Whether the single retry on the current chapter map was already sent.
    chapter_map_retried: bool,
    handled_popups: u8,
    /// Rule index matched on the previous capture. Display names need not be unique.
    pending_popup: Option<usize>,
    /// Runtime clock of the last page or jump tap whose next page has not been recognized yet.
    transition_tap_at: Option<tokio::time::Instant>,
    /// Consecutive failed or invalid captures in the activity session. Unlike the
    /// shared `retry_count`, any valid capture resets it, so isolated black frames
    /// during in-game transitions never add up to a pause.
    capture_failures: u8,
    device_discovery_warnings: Vec<String>,
    activity_timeline: ActivityTimeline,
    /// Changes on each stored frame, preview surface change or failed manual refresh.
    frame_generation: u64,
    /// Runtime clock when the current frame was captured; confirmation windows use it.
    frame_instant: Option<tokio::time::Instant>,
    /// Increments on every activity configuration save or delete.
    config_revision: u64,
    ticket_gauge: Option<TicketGaugeObservation>,
    /// End of the farming loop's total time budget.
    loop_deadline: Option<tokio::time::Instant>,
    /// Consecutive polls at the explore map whose ticket reading awaited confirmation.
    ticket_waits: u8,
    notification_has_password: bool,
    notification_last_result: Option<NotificationResult>,
    pause_notice: Option<PauseNotice>,
    last_pause_notice_id: u64,
}

/// Polls a farming loop may wait at the explore map for a confirmed ticket reading.
const LOOP_TICKET_WAIT_LIMIT: u8 = 4;

/// How long a ticket gauge reading counts as current evidence after its frame was captured.
const TICKET_EVIDENCE_TTL_MS: u64 = 10_000;
/// Longest gap between the captures of two consecutive frames that may confirm each other.
const TICKET_CONFIRMATION_WINDOW: Duration = Duration::from_secs(5);

struct TicketGaugeObservation {
    config_id: String,
    config_revision: u64,
    /// None for the manual readout. Only adjacent polls of the same loop can confirm a switch.
    loop_generation: Option<u64>,
    frame_generation: u64,
    observed_at: tokio::time::Instant,
    raw: TicketGaugeEvaluation,
    reading: TicketGaugeReading,
}

/// Read-only ticket gate result for one screenshot frame of the active device.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketGaugeReading {
    #[serde(flatten)]
    pub evaluation: TicketGaugeEvaluation,
    pub device_serial: String,
    pub frame_captured_at: u64,
    /// After this time the reading is stale evidence and must not drive a switch.
    pub expires_at: u64,
    /// Full and not yet expired when this reading was returned.
    pub switch_allowed: bool,
}

impl TicketGaugeReading {
    /// The only condition under which a task may act on this reading.
    pub fn allows_switch(&self, now_millis: u64) -> bool {
        self.evaluation.verdict == TicketVerdict::Full && now_millis <= self.expires_at
    }
}

/// Previous frame's region signatures while waiting for a page to stop changing; never pixels.
#[derive(Debug)]
struct StableWait {
    page: crate::activity::PageState,
    sample: Vec<VisualFeature>,
    deadline: tokio::time::Instant,
}

impl RuntimeState {
    /// A task poll takes its previous samples before capturing. Any samples still
    /// stored here are interrupted by this capture or a change of preview surface.
    fn advance_frame_generation(&mut self) {
        self.frame_generation = self.frame_generation.wrapping_add(1);
        self.stable_wait = None;
        self.pending_popup = None;
    }

    fn invalidate_device_context(&mut self, reason: &str) {
        self.click_generation = self.click_generation.wrapping_add(1);
        self.last_frame = None;
        self.last_frame_bytes = None;
        self.ticket_gauge = None;
        if !matches!(
            self.activity_session.status,
            TaskStatus::Idle | TaskStatus::Completed | TaskStatus::Failed
        ) {
            self.pause_activity_session(reason);
            self.activity_deadline = None;
        }
        self.stable_wait = None;
        self.unrecognized_since = None;
        self.unexpected_since = None;
        self.pending_popup = None;
        self.transition_tap_at = None;
        self.tapped_since_resume = false;
        self.chapter_map_tapped_at = None;
        self.chapter_map_retried = false;
    }

    /// Resets per-step runtime state and applies `config`'s timing when a session or loop phase
    /// starts on it.
    fn begin_phase(&mut self, config: &ActivityConfig, now: tokio::time::Instant) {
        self.click_generation = self.click_generation.wrapping_add(1);
        let settings = &mut self.config.click_settings;
        settings.delay_minimum_ms = config.click_delay.minimum_ms;
        settings.delay_maximum_ms = config.click_delay.maximum_ms;
        settings.press_minimum_ms = config.press_duration.minimum_ms;
        settings.press_maximum_ms = config.press_duration.maximum_ms;
        self.activity_deadline = Some(now + Duration::from_secs(60));
        self.navigation_deadline = None;
        self.stable_wait = None;
        self.unrecognized_since = None;
        self.unexpected_since = None;
        self.pending_popup = None;
        self.transition_tap_at = None;
        self.tapped_since_resume = false;
        self.chapter_map_tapped_at = None;
        self.chapter_map_retried = false;
        self.handled_popups = 0;
        self.capture_failures = 0;
        self.ticket_waits = 0;
    }

    fn record_retry(&mut self, code: &'static str) {
        self.activity_timeline
            .push(&self.activity_session, TimelineStep::Retry)
            .code = Some(code);
    }

    fn expired_deadline(&self, now: tokio::time::Instant) -> Option<&'static str> {
        if self.loop_deadline.is_some_and(|deadline| now >= deadline) {
            Some("绘卷循环已达到总时长上限")
        } else if self
            .navigation_deadline
            .is_some_and(|deadline| now >= deadline)
        {
            Some("页面跳转总耗时超过安全上限")
        } else if self
            .activity_deadline
            .is_some_and(|deadline| now >= deadline)
        {
            Some("等待页面状态转换超时")
        } else {
            None
        }
    }

    fn pause_and_cancel_input(&mut self, reason: &str) {
        self.click_generation = self.click_generation.wrapping_add(1);
        self.pause_activity_session(reason);
        self.activity_deadline = None;
        self.stable_wait = None;
        self.unrecognized_since = None;
        self.unexpected_since = None;
        self.pending_popup = None;
        self.transition_tap_at = None;
        self.tapped_since_resume = false;
        self.chapter_map_tapped_at = None;
        self.chapter_map_retried = false;
    }

    fn within_battle_grace(&self, now: tokio::time::Instant) -> bool {
        self.activity_session.current_state == Some(crate::activity::PageState::Battling)
            && self.activity_session.navigation.is_none()
            && self
                .unexpected_since
                .is_none_or(|since| now.saturating_duration_since(since) < TRANSITION_GRACE)
    }

    fn input_generation(&self) -> InputGeneration {
        InputGeneration {
            click: self.click_generation,
            frame: self.frame_generation,
            manual: self.manual_generation,
        }
    }

    fn accepts_step_result(&self, config_id: &str, generation: InputGeneration) -> bool {
        self.input_generation() == generation && self.accepts_tap_result(config_id, generation)
    }

    // Once sent, input belongs to the session even if a new frame arrives before ADB replies.
    fn accepts_tap_result(&self, config_id: &str, generation: InputGeneration) -> bool {
        self.click_generation == generation.click
            && self.activity_session.config_id == config_id
            && !matches!(
                self.activity_session.status,
                TaskStatus::Idle | TaskStatus::Paused | TaskStatus::Completed | TaskStatus::Failed
            )
    }

    fn pause_activity_session(&mut self, reason: &str) {
        // A config edit or a late pause request must never reopen an exhausted budget.
        if matches!(
            self.activity_session.status,
            TaskStatus::Idle | TaskStatus::Completed | TaskStatus::Failed
        ) {
            return;
        }
        self.activity_session.pause(reason);
        self.navigation_deadline = None;
        self.activity_timeline
            .paused(&self.activity_session, reason);
        self.last_pause_notice_id = self.last_pause_notice_id.wrapping_add(1);
        self.pause_notice = Some(PauseNotice {
            id: self.last_pause_notice_id,
            first_seen: None,
            failed_attempts: 0,
            next_attempt_at: None,
        });
    }

    /// Only a newly observed defeat consumes a failure, including the first frame on resume.
    fn check_failure_limit(&mut self, config: &ActivityConfig) {
        let limit = config
            .realm_raid
            .as_ref()
            .map(|raid| raid.failure_limit)
            .or_else(|| {
                config
                    .exploration
                    .as_ref()
                    .map(|exploration| exploration.failure_limit)
            });
        if self.activity_session.current_state == Some(crate::activity::PageState::Defeat)
            && limit.is_some_and(|limit| self.activity_session.consecutive_failures >= limit)
        {
            self.pause_activity_session("连续失败达到安全上限，请检查阵容或对手");
        }
    }
}

enum NavigationOutcome {
    /// The recognized page belongs to the activity flow; continue with its page action.
    Proceed(crate::activity::PageState),
    /// The raid skipped the battle frame. Check stability before adopting the new page.
    ConfirmRaidResult(crate::activity::PageState),
    /// This step is finished: a jump was taken, the session waits, or it paused.
    Done(Box<ActivitySession>),
}

pub struct DeviceManager {
    runner: Arc<dyn CommandRunner>,
    config_path: PathBuf,
    bundled_adb_path: Option<PathBuf>,
    bundled_adb_integrity: BundledAdbIntegrity,
    bundled_server_port: u16,
    bundled_server_owned: Mutex<bool>,
    // Hold a read guard from final click validation through ADB dispatch. Shutdown
    // waits for dispatched input before it tears down the owned server.
    input_closed: RwLock<bool>,
    server_probe: Arc<dyn AdbServerProbe>,
    scrcpy_server_path: Option<PathBuf>,
    state: Arc<RwLock<RuntimeState>>,
    preview: PreviewController,
    activity_runtime: Arc<dyn ActivityRuntime>,
    emulator_discovery: Arc<dyn LocalEmulatorDiscovery>,
    notifier: Arc<dyn Notifier>,
    secret_store: Arc<dyn SecretStore>,
}

impl DeviceManager {
    pub fn new(
        config_path: PathBuf,
        bundled_adb_path: Option<PathBuf>,
        scrcpy_server_path: Option<PathBuf>,
    ) -> Self {
        let runner: Arc<dyn CommandRunner> = Arc::new(ProcessRunner);
        let mut manager = Self::with_runner_and_optional_bundled_adb(
            config_path,
            bundled_adb_path,
            BundledAdbIntegrity::Verify,
            BUNDLED_ADB_SERVER_PORT,
            runner.clone(),
            Arc::new(SmartSocketAdbServerProbe),
            Arc::new(ScrcpyPreviewBackend::new(runner)),
        );
        manager.scrcpy_server_path = scrcpy_server_path;
        manager
    }

    /// Directory where the activity timeline is written on pause or failure.
    pub fn with_timeline_directory(self, directory: Option<PathBuf>) -> Self {
        self.state
            .try_write()
            .expect("new manager state is unshared")
            .activity_timeline
            .set_directory(directory);
        self
    }

    #[cfg(test)]
    fn with_runner(config_path: PathBuf, runner: Arc<dyn CommandRunner>) -> Self {
        Self::with_runner_and_optional_bundled_adb(
            config_path,
            None,
            BundledAdbIntegrity::Skip,
            BUNDLED_ADB_SERVER_PORT,
            runner.clone(),
            Arc::new(SmartSocketAdbServerProbe),
            Arc::new(ScrcpyPreviewBackend::new(runner)),
        )
    }

    #[cfg(test)]
    fn with_runner_and_bundled_adb(
        config_path: PathBuf,
        bundled_adb_path: PathBuf,
        runner: Arc<dyn CommandRunner>,
        server_probe: Arc<dyn AdbServerProbe>,
    ) -> Self {
        Self::with_runner_and_optional_bundled_adb(
            config_path,
            Some(bundled_adb_path),
            BundledAdbIntegrity::Skip,
            BUNDLED_ADB_SERVER_PORT,
            runner.clone(),
            server_probe,
            Arc::new(ScrcpyPreviewBackend::new(runner)),
        )
    }

    #[cfg(test)]
    fn with_runner_and_bundled_adb_on_port(
        config_path: PathBuf,
        bundled_adb_path: PathBuf,
        bundled_server_port: u16,
        runner: Arc<dyn CommandRunner>,
        server_probe: Arc<dyn AdbServerProbe>,
    ) -> Self {
        Self::with_runner_and_optional_bundled_adb(
            config_path,
            Some(bundled_adb_path),
            BundledAdbIntegrity::Skip,
            bundled_server_port,
            runner.clone(),
            server_probe,
            Arc::new(ScrcpyPreviewBackend::new(runner)),
        )
    }

    fn with_runner_and_optional_bundled_adb(
        config_path: PathBuf,
        bundled_adb_path: Option<PathBuf>,
        bundled_adb_integrity: BundledAdbIntegrity,
        bundled_server_port: u16,
        runner: Arc<dyn CommandRunner>,
        server_probe: Arc<dyn AdbServerProbe>,
        preview_backend: Arc<dyn PreviewBackend>,
    ) -> Self {
        Self {
            runner,
            config_path,
            bundled_adb_path,
            bundled_adb_integrity,
            bundled_server_port,
            bundled_server_owned: Mutex::new(false),
            input_closed: RwLock::new(false),
            server_probe,
            scrcpy_server_path: None,
            state: Arc::new(RwLock::new(RuntimeState::default())),
            preview: PreviewController::new(preview_backend),
            activity_runtime: Arc::new(SystemActivityRuntime),
            emulator_discovery: Arc::new(SystemLocalEmulatorDiscovery),
            notifier: Arc::new(SmtpNotifier),
            secret_store: notification::system_secret_store(),
        }
    }

    #[cfg(test)]
    fn with_runner_and_emulator_discovery(
        config_path: PathBuf,
        runner: Arc<dyn CommandRunner>,
        emulator_discovery: Arc<dyn LocalEmulatorDiscovery>,
    ) -> Self {
        let mut manager = Self::with_runner(config_path, runner);
        manager.emulator_discovery = emulator_discovery;
        manager
    }

    #[cfg(test)]
    fn with_runner_and_activity_runtime(
        config_path: PathBuf,
        runner: Arc<dyn CommandRunner>,
        activity_runtime: Arc<dyn ActivityRuntime>,
    ) -> Self {
        let mut manager = Self::with_runner(config_path, runner);
        manager.activity_runtime = activity_runtime;
        manager
    }

    #[cfg(test)]
    fn with_runner_and_preview_backend(
        config_path: PathBuf,
        runner: Arc<dyn CommandRunner>,
        preview_backend: Arc<dyn PreviewBackend>,
    ) -> Self {
        let mut manager = Self::with_runner_and_optional_bundled_adb(
            config_path,
            None,
            BundledAdbIntegrity::Skip,
            BUNDLED_ADB_SERVER_PORT,
            runner,
            Arc::new(SmartSocketAdbServerProbe),
            preview_backend,
        );
        manager.scrcpy_server_path = Some(PathBuf::from("scrcpy-server"));
        manager
    }

    pub async fn initialize(&self) -> Result<AppState, AppError> {
        if self.state.read().await.initialized {
            return Ok(self.snapshot().await);
        }

        let config = self.load_config()?;
        let mut candidates = Vec::new();
        let mut bundled_adb_error = None;
        for (path, source) in
            discover_adb_paths(config.adb_path.as_deref(), self.bundled_adb_path.as_deref())
        {
            match self.validate_adb(&path, source).await {
                Ok(candidate) => candidates.push(candidate),
                Err(error) if source == AdbSource::Bundled => {
                    bundled_adb_error = Some(AppError::new(
                        "BUNDLED_ADB_INVALID",
                        format!("应用内置 ADB 无法使用：{}", error.message),
                        "请重新安装应用，或手动选择一个有效的外部 adb.exe",
                    ));
                }
                Err(_) => {}
            }
        }

        let selected_adb = select_initial_adb(&candidates, config.adb_path.as_deref());
        let has_password = matches!(self.secret_store.read(), Ok(Some(_)));

        {
            let mut state = self.state.write().await;
            state.invalidate_device_context("ADB 已切换");
            state.initialized = true;
            state.adb_candidates = candidates;
            state.selected_adb = selected_adb;
            state.config = config;
            state.notification_has_password = has_password;
        }

        if self.state.read().await.selected_adb.is_some() {
            self.refresh_devices().await
        } else if let Some(error) = bundled_adb_error {
            Err(error)
        } else {
            Ok(self.snapshot().await)
        }
    }

    pub async fn set_adb_path(&self, path: PathBuf) -> Result<AppState, AppError> {
        let source = self
            .state
            .read()
            .await
            .adb_candidates
            .iter()
            .find(|candidate| same_path(Path::new(&candidate.path), &path))
            .map(|candidate| candidate.source)
            .unwrap_or(AdbSource::Manual);
        let candidate = self.validate_adb(&path, source).await?;
        self.preview.stop().await;
        {
            let mut state = self.state.write().await;
            state.initialized = true;
            state
                .adb_candidates
                .retain(|item| !same_path(Path::new(&item.path), &path));
            state.adb_candidates.push(candidate.clone());
            state.selected_adb = Some(candidate);
            state.devices.clear();
            state.active_device_serial = None;
            state.config.adb_path = Some(path);
            state.config.active_device_serial = None;
            self.save_config(&state.config)?;
        }

        self.refresh_devices().await
    }

    pub async fn refresh_devices(&self) -> Result<AppState, AppError> {
        let adb = diagnostics::step("selected_adb", self.selected_adb_path()).await?;
        self.ensure_bundled_server(&adb).await?;
        let initial_devices = diagnostics::step("device_list", self.list_devices(&adb)).await?;
        let discovery_started = std::time::Instant::now();
        diagnostics::record("emulator_discovery", "start", None, None);
        let (attempted_discovery, warnings, discovered_mumu) = self
            .connect_discovered_mumu_devices(&adb, &initial_devices)
            .await;
        diagnostics::record(
            "emulator_discovery",
            if warnings.is_empty() {
                "success"
            } else {
                "failure"
            },
            if warnings.is_empty() {
                None
            } else {
                Some("EMULATOR_DISCOVERY_PARTIAL")
            },
            Some(discovery_started.elapsed()),
        );
        let devices = if attempted_discovery {
            diagnostics::step("device_list", self.list_devices(&adb)).await?
        } else {
            initial_devices
        };
        let devices = enrich_devices(devices, &discovered_mumu);
        let (devices, aliases) = self.collapse_device_aliases(&adb, devices).await;
        if devices
            .iter()
            .any(|device| device.status == DeviceStatus::Offline)
        {
            diagnostics::record("device_status", "failure", Some("DEVICE_OFFLINE"), None);
        }
        if devices
            .iter()
            .any(|device| device.status == DeviceStatus::Unauthorized)
        {
            diagnostics::record(
                "device_status",
                "failure",
                Some("DEVICE_UNAUTHORIZED"),
                None,
            );
        }

        let online: Vec<_> = devices
            .iter()
            .filter(|device| device.status == DeviceStatus::Online)
            .map(|device| device.serial.clone())
            .collect();
        let active = {
            let state = self.state.read().await;
            let resolve = |serial: &String| aliases.get(serial).unwrap_or(serial).clone();
            state
                .active_device_serial
                .as_ref()
                .map(resolve)
                .filter(|serial| online.contains(serial))
                .or_else(|| {
                    state
                        .config
                        .active_device_serial
                        .as_ref()
                        .map(resolve)
                        .filter(|serial| online.contains(serial))
                })
                .or_else(|| (online.len() == 1).then(|| online[0].clone()))
        };

        // Stop outside the state lock: stopping runs ADB cleanup with its own timeout.
        if self.preview.active_device_serial().await != active {
            self.preview.stop().await;
        }

        let mut state = self.state.write().await;
        if active != state.active_device_serial {
            state.invalidate_device_context("活动设备已失效或切换");
        }
        state.devices = devices;
        state.device_discovery_warnings = warnings;
        state.active_device_serial = active.clone();
        state.config.active_device_serial = active;
        self.save_config(&state.config)?;
        drop(state);
        Ok(self.snapshot().await)
    }

    async fn list_devices(&self, adb: &Path) -> Result<Vec<DeviceSummary>, AppError> {
        let args = self.adb_args(adb, &["devices", "-l"]);
        let output = self.runner.run(adb, &args, ADB_TIMEOUT).await?;
        ensure_success(
            output.success,
            &output.stdout,
            &output.stderr,
            "DEVICE_LIST_FAILED",
            "无法读取设备列表",
            "请检查 ADB 和模拟器状态后重试",
        )?;
        Ok(parse_devices(&String::from_utf8_lossy(&output.stdout)))
    }

    async fn connect_discovered_mumu_devices(
        &self,
        adb: &Path,
        existing_devices: &[DeviceSummary],
    ) -> (bool, Vec<String>, Vec<DiscoveredMuMuInstance>) {
        let discovery = match self.emulator_discovery.discover_mumu_instances().await {
            Ok(discovery) => discovery,
            Err(error) => {
                return (
                    false,
                    vec![format!("MuMu 自动发现失败：{error}")],
                    Vec::new(),
                );
            }
        };
        let MuMuDiscovery {
            instances,
            mut warnings,
        } = discovery;
        let existing: HashSet<_> = existing_devices
            .iter()
            .map(|device| device.serial.as_str())
            .collect();
        let mut seen_ports = HashSet::new();
        let mut attempted = false;
        for instance in &instances {
            let port = instance.port;
            if !seen_ports.insert(port) {
                continue;
            }
            let serial = format!("127.0.0.1:{port}");
            if existing.contains(serial.as_str()) {
                continue;
            }
            attempted = true;
            if let Err(error) = self.connect_and_verify_mumu(adb, &serial).await {
                warnings.push(format!("MuMu {serial} 自动连接失败：{}", error.message));
            }
        }
        (attempted, warnings, instances)
    }

    /// MuMu can expose one instance under several serials (e.g. `emulator-5554` and
    /// `127.0.0.1:16384`). Online devices that share a model are compared by kernel boot id;
    /// aliases collapse into one entry, preferring the network serial MuMu discovery names.
    /// Returns the removed serial → kept serial map so a selected alias follows its instance.
    async fn collapse_device_aliases(
        &self,
        adb: &Path,
        devices: Vec<DeviceSummary>,
    ) -> (
        Vec<DeviceSummary>,
        std::collections::HashMap<String, String>,
    ) {
        let mut model_counts = std::collections::HashMap::new();
        for device in &devices {
            if let (DeviceStatus::Online, Some(model)) = (device.status, device.model.as_ref()) {
                *model_counts.entry(model.clone()).or_insert(0) += 1;
            }
        }
        let mut boot_ids = Vec::with_capacity(devices.len());
        for device in &devices {
            let shares_model = device.status == DeviceStatus::Online
                && device
                    .model
                    .as_ref()
                    .is_some_and(|model| model_counts[model] > 1);
            boot_ids.push(if shares_model {
                self.read_boot_id(adb, &device.serial).await
            } else {
                None
            });
        }

        let mut kept = std::collections::HashMap::new();
        for (index, boot_id) in boot_ids.iter().enumerate() {
            let Some(boot_id) = boot_id else { continue };
            let replace = kept.get(boot_id).is_none_or(|&current: &usize| {
                is_emulator_console_serial(&devices[current].serial)
                    && !is_emulator_console_serial(&devices[index].serial)
            });
            if replace {
                kept.insert(boot_id.clone(), index);
            }
        }
        let aliases = boot_ids
            .iter()
            .enumerate()
            .filter_map(|(index, boot_id)| {
                let kept_index = kept[boot_id.as_ref()?];
                (kept_index != index).then(|| {
                    (
                        devices[index].serial.clone(),
                        devices[kept_index].serial.clone(),
                    )
                })
            })
            .collect();
        let devices = devices
            .into_iter()
            .enumerate()
            .filter(|(index, _)| {
                boot_ids[*index]
                    .as_ref()
                    .is_none_or(|boot_id| kept[boot_id] == *index)
            })
            .map(|(_, device)| device)
            .collect();
        (devices, aliases)
    }

    async fn read_boot_id(&self, adb: &Path, serial: &str) -> Option<String> {
        let args = self.adb_args(
            adb,
            &[
                "-s",
                serial,
                "shell",
                "cat",
                "/proc/sys/kernel/random/boot_id",
            ],
        );
        let output = self.runner.run(adb, &args, ADB_TIMEOUT).await.ok()?;
        let boot_id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        (output.success && !boot_id.is_empty()).then_some(boot_id)
    }

    async fn connect_and_verify_mumu(&self, adb: &Path, serial: &str) -> Result<(), AppError> {
        let args = self.adb_args(adb, &["connect", serial]);
        let output = self.runner.run(adb, &args, ADB_TIMEOUT).await?;
        ensure_success(
            output.success,
            &output.stdout,
            &output.stderr,
            "DEVICE_CONNECT_FAILED",
            "连接自动发现的 MuMu 设备失败",
            "请确认 MuMu 实例仍在运行且已启用 ADB",
        )?;
        ensure_connect_response(&output.stdout)?;

        let args = self.adb_args(adb, &["-s", serial, "shell", "getprop", "ro.product.model"]);
        let output = self.runner.run(adb, &args, ADB_TIMEOUT).await?;
        let verified = output.success && !String::from_utf8_lossy(&output.stdout).trim().is_empty();
        if verified {
            return Ok(());
        }

        let disconnect_args = self.adb_args(adb, &["disconnect", serial]);
        let _ = self.runner.run(adb, &disconnect_args, ADB_TIMEOUT).await;
        Err(AppError::new(
            "DEVICE_VERIFY_FAILED",
            "自动发现的端口未返回 Android 设备型号",
            "请检查 MuMu 的 ADB 设置，或使用手动连接",
        ))
    }

    pub async fn connect_device(&self, endpoint: ConnectEndpoint) -> Result<AppState, AppError> {
        let target = diagnostics::sync_step("endpoint_validation", || parse_endpoint(&endpoint))?;
        let adb = self.selected_adb_path().await?;
        self.ensure_bundled_server(&adb).await?;
        let args = self.adb_args(&adb, &["connect", &target]);
        let output = self.runner.run(&adb, &args, ADB_TIMEOUT).await?;
        ensure_success(
            output.success,
            &output.stdout,
            &output.stderr,
            "DEVICE_CONNECT_FAILED",
            "连接模拟器失败",
            "请检查 IP、端口和模拟器的 ADB 设置",
        )?;
        diagnostics::sync_step("connect_response", || {
            ensure_connect_response(&output.stdout)
        })?;

        {
            let mut state = self.state.write().await;
            state.config.last_endpoint = Some(endpoint);
            self.save_config(&state.config)?;
        }
        self.refresh_devices().await
    }

    pub async fn select_device(&self, serial: String) -> Result<AppState, AppError> {
        diagnostics::step("device_selection", async {
            let available = self
                .state
                .read()
                .await
                .devices
                .iter()
                .any(|device| device.serial == serial && device.status == DeviceStatus::Online);
            if !available {
                return Err(AppError::new(
                    "DEVICE_NOT_READY",
                    "所选设备不在线",
                    "请刷新设备列表并选择在线设备",
                ));
            }
            Ok(())
        })
        .await?;

        if self.preview.active_device_serial().await.as_deref() != Some(&serial) {
            self.preview.stop().await;
        }
        let mut state = self.state.write().await;

        if state.active_device_serial.as_deref() != Some(&serial) {
            state.invalidate_device_context("活动设备已切换");
            // The user switched devices at the computer: no mail.
            state.pause_notice = None;
        }
        state.active_device_serial = Some(serial.clone());
        state.config.active_device_serial = Some(serial);
        self.save_config(&state.config)?;
        drop(state);
        Ok(self.snapshot().await)
    }

    pub async fn capture_screen(&self) -> Result<Vec<u8>, AppError> {
        match self.capture_frame(None).await {
            Ok((bytes, _)) => Ok(bytes),
            Err(error) => {
                // Keep the last valid image for calibration, but it cannot count
                // as another fresh screenshot after an unsuccessful manual refresh.
                let mut state = self.state.write().await;
                state.advance_frame_generation();
                state.ticket_gauge = None;
                Err(error)
            }
        }
    }

    async fn capture_frame(
        &self,
        activity_generation: Option<InputGeneration>,
    ) -> Result<(Vec<u8>, InputGeneration), AppError> {
        let (adb, serial) =
            diagnostics::step("active_device", self.active_command_context()).await?;
        self.ensure_bundled_server(&adb).await?;
        let args = self.adb_args(&adb, &["-s", &serial, "exec-out", "screencap", "-p"]);
        let output = self.runner.run(&adb, &args, ADB_TIMEOUT).await?;
        ensure_success(
            output.success,
            &output.stdout,
            &output.stderr,
            "CAPTURE_FAILED",
            "截图失败",
            "请确认设备已解锁并保持在线",
        )?;
        let (width, height) =
            diagnostics::sync_step("png_validation", || validate_png(&output.stdout))?;
        diagnostics::sync_step("frame_content", || ensure_visible_frame(&output.stdout))?;

        let mut state = self.state.write().await;
        if state.active_device_serial.as_deref() != Some(&serial) {
            return Err(AppError::new(
                "DEVICE_CHANGED",
                "截图期间活动设备已切换",
                "请重新获取当前设备截图",
            ));
        }
        if activity_generation.is_some_and(|generation| generation != state.input_generation()) {
            return Err(AppError::new(
                "CAPTURE_CANCELLED",
                "截图期间活动任务已变更",
                "请重新获取当前设备截图",
            ));
        }
        state.last_frame = Some(FrameSummary {
            width,
            height,
            device_serial: serial,
            captured_at: epoch_millis(),
        });
        state.last_frame_bytes = Some(output.stdout.clone());
        state.advance_frame_generation();
        state.frame_instant = Some(self.activity_runtime.now());
        Ok((output.stdout, state.input_generation()))
    }

    pub async fn tap_screen<T: Into<ClickTarget>>(
        &self,
        target: T,
    ) -> Result<TapReceipt, AppError> {
        self.tap_target(target.into(), None).await
    }

    async fn tap_activity_rect(
        &self,
        rect: ActivityRect,
        generation: InputGeneration,
    ) -> Result<TapReceipt, AppError> {
        self.tap_target(
            ClickTarget::Rect {
                left: rect.left,
                top: rect.top,
                width: rect.width,
                height: rect.height,
            },
            Some(generation),
        )
        .await
    }

    async fn tap_target(
        &self,
        target: ClickTarget,
        activity_generation: Option<InputGeneration>,
    ) -> Result<TapReceipt, AppError> {
        let (adb, serial, frame, settings, generation, previous) =
            diagnostics::step("frame_validation", async {
                let state = self.state.read().await;
                if let Some(adb) = &state.selected_adb {
                    log_adb_source(adb.source);
                }
                let adb = selected_path(&state)?;
                let serial = state.active_device_serial.clone().ok_or_else(|| {
                    AppError::new("DEVICE_NOT_FOUND", "尚未选择活动设备", "请先选择在线设备")
                })?;
                let frame = state
                    .last_frame
                    .clone()
                    .filter(|frame| frame.device_serial == serial)
                    .ok_or_else(|| {
                        AppError::new(
                            "FRAME_REQUIRED",
                            "点击前需要当前设备截图",
                            "请先刷新截图并选择坐标",
                        )
                    })?;
                let previous = state
                    .last_click
                    .as_ref()
                    .filter(|(device, _)| device == &serial)
                    .map(|(_, point)| *point);
                state.config.click_settings.validate()?;
                Ok((
                    adb,
                    serial,
                    frame,
                    state.config.click_settings,
                    activity_generation.unwrap_or_else(|| state.input_generation()),
                    previous,
                ))
            })
            .await?;
        let (delay_ms, press_duration_ms, final_point) = {
            let mut rng = StdRng::seed_from_u64(self.activity_runtime.random_seed());
            let delay = rng.random_range(settings.delay_minimum_ms..=settings.delay_maximum_ms);
            let press = rng.random_range(settings.press_minimum_ms..=settings.press_maximum_ms);
            let point = sample_target(
                &target,
                FrameBounds {
                    width: frame.width,
                    height: frame.height,
                },
                settings.point_radius,
                previous,
                &mut rng,
            )?;
            (delay, press, point)
        };
        self.activity_runtime
            .sleep(Duration::from_millis(delay_ms))
            .await;
        let input_closed = self.input_closed.read().await;
        if *input_closed {
            return Err(AppError::new(
                "CLICK_CANCELLED",
                "应用正在退出，点击已取消",
                "请重新打开应用",
            ));
        }
        let validate = async |dispatch: bool| {
            let mut state = self.state.write().await;
            let valid = state.input_generation() == generation
                && state.active_device_serial.as_deref() == Some(&serial)
                && state.last_frame.as_ref().is_some_and(|current| {
                    current.device_serial == serial && current.captured_at == frame.captured_at
                });
            if !valid {
                return Err(AppError::new(
                    "CLICK_CANCELLED",
                    "待执行点击已取消",
                    "设备、截图或点击配置已变化",
                ));
            }
            // The click delay or server preparation can outlast any active deadline.
            if activity_generation.is_some()
                && let Some(reason) = state.expired_deadline(self.activity_runtime.now())
            {
                state.pause_and_cancel_input(reason);
                return Err(AppError::new("CLICK_CANCELLED", reason, "请检查任务状态"));
            }
            // Manual intervention supersedes the previous raid tap, even if the
            // device never acknowledges the manual command.
            if dispatch && activity_generation.is_none() {
                state.manual_generation = state.manual_generation.wrapping_add(1);
                state.pending_popup = None;
                state.stable_wait = None;
                state.activity_session.interrupt_raid_confirmation();
            }
            Ok(())
        };
        diagnostics::step("post_delay_validation", validate(false)).await?;
        let x = final_point.x.to_string();
        let y = final_point.y.to_string();
        let duration = press_duration_ms.to_string();
        self.ensure_bundled_server(&adb).await?;
        // Server preparation can yield while shutdown cancels the current generation.
        validate(true).await?;
        let args = self.adb_args(
            &adb,
            &[
                "-s", &serial, "shell", "input", "swipe", &x, &y, &x, &y, &duration,
            ],
        );
        let output = self.runner.run(&adb, &args, ADB_TIMEOUT).await?;
        drop(input_closed);
        ensure_success(
            output.success,
            &output.stdout,
            &output.stderr,
            "TAP_FAILED",
            "设备点击失败",
            "请确认设备在线且允许 ADB 控制",
        )?;

        self.state.write().await.last_click = Some((serial.clone(), final_point));
        Ok(TapReceipt {
            device_serial: serial,
            target,
            delay_ms,
            final_point,
            press_duration_ms,
            completed_at: epoch_millis(),
        })
    }

    pub async fn set_click_settings(&self, settings: ClickSettings) -> Result<AppState, AppError> {
        let settings = settings.validate()?;
        let mut state = self.state.write().await;
        state.config.click_settings = settings;
        state.click_generation = state.click_generation.wrapping_add(1);
        self.save_config(&state.config)?;
        drop(state);
        Ok(self.snapshot().await)
    }

    /// Saves the mail settings. `password` replaces the stored code when non-empty, deletes it
    /// when empty and keeps it when `None`.
    pub async fn set_notification_settings(
        &self,
        settings: NotificationSettings,
        password: Option<String>,
    ) -> Result<AppState, AppError> {
        let settings = settings.validate()?;
        let mut state = self.state.write().await;
        let has_password = match password.as_deref() {
            Some(code) => !code.is_empty(),
            None => state.notification_has_password,
        };
        if settings.enabled && !has_password {
            return Err(AppError::new(
                "NOTIFICATION_SETTINGS_INVALID",
                "请填写邮箱的 SMTP 授权码",
                "授权码在邮箱网页版的 SMTP 设置中生成",
            ));
        }
        match password.as_deref() {
            Some("") => self.secret_store.delete()?,
            Some(code) => self.secret_store.write(code)?,
            None => {}
        }
        state.notification_has_password = has_password;
        state.config.notification = settings;
        self.save_config(&state.config)?;
        drop(state);
        Ok(self.snapshot().await)
    }

    /// Sends a test mail with the saved settings right away.
    pub async fn send_test_notification(&self) -> Result<AppState, AppError> {
        let settings = self.state.read().await.config.notification.clone();
        let result = self.deliver(&settings, &notification::test_message()).await;
        self.state.write().await.notification_last_result = Some(match &result {
            Ok(()) => NotificationResult::now(true, "测试邮件已发送"),
            Err(error) => NotificationResult::now(false, error.message.clone()),
        });
        result?;
        Ok(self.snapshot().await)
    }

    /// Cheap read of the notification state, polled by Vue while a session is paused so the
    /// last delivery result shows without a full state refresh.
    pub async fn notification_state(&self) -> NotificationState {
        notification_state_from(&*self.state.read().await)
    }

    /// Called on a fixed timer. Sends one mail for a safety pause that has lasted the
    /// configured delay without the session being resumed or stopped.
    pub async fn dispatch_pause_notification(&self) {
        let now = self.activity_runtime.now();
        let (notice_id, settings, message) = {
            let mut state = self.state.write().await;
            let state = &mut *state;
            let Some(notice) = state.pause_notice.as_mut() else {
                return;
            };
            if state.activity_session.status != TaskStatus::Paused
                || !state.config.notification.enabled
            {
                state.pause_notice = None;
                return;
            }
            let first_seen = *notice.first_seen.get_or_insert(now);
            let paused_for = now.saturating_duration_since(first_seen);
            let settings = state.config.notification.clone();
            if paused_for < Duration::from_secs(u64::from(settings.delay_minutes) * 60)
                || notice.next_attempt_at.is_some_and(|at| now < at)
            {
                return;
            }
            let notice_id = notice.id;
            let session = &state.activity_session;
            let config_name = state
                .config
                .activity_configs
                .iter()
                .find(|config| config.id == session.config_id)
                .map_or("未知配置", |config| config.name.as_str());
            // Device errors after the colon may name serials, addresses or paths.
            let reason = session
                .pause_reason
                .as_ref()
                .map_or_else(|| "未知原因".into(), |reason| safe_reason(&reason.message));
            let message = notification::pause_message(&PauseDetails {
                config_name,
                reason: &reason,
                page: session.current_state.map(crate::activity::page_state_label),
                completed_runs: session.completed_runs,
                target_runs: session.target_runs,
                paused_for,
            });
            (notice_id, settings, message)
        };
        // Delivery runs outside the state lock: device work never waits for SMTP.
        let result = self.deliver(&settings, &message).await;
        let mut state = self.state.write().await;
        state.notification_last_result = Some(match &result {
            Ok(()) => NotificationResult::now(true, "暂停通知邮件已发送"),
            Err(error) => NotificationResult::now(false, error.message.clone()),
        });
        // Meanwhile the user may have paused, resumed or the session paused again: only the
        // notice this delivery was for may be settled or retried.
        let Some(notice) = state
            .pause_notice
            .as_mut()
            .filter(|notice| notice.id == notice_id)
        else {
            return;
        };
        notice.failed_attempts = notice.failed_attempts.saturating_add(1);
        if result.is_ok() || notice.failed_attempts >= PAUSE_NOTICE_ATTEMPTS {
            state.pause_notice = None;
        } else {
            notice.next_attempt_at = Some(now + PAUSE_NOTICE_RETRY_INTERVAL);
        }
    }

    async fn deliver(
        &self,
        settings: &NotificationSettings,
        message: &notification::NotificationMessage,
    ) -> Result<(), AppError> {
        settings.require_complete()?;
        let password = self.secret_store.read()?.ok_or_else(|| {
            AppError::new(
                "NOTIFICATION_SETTINGS_INVALID",
                "尚未保存邮箱的 SMTP 授权码",
                "请在暂停通知设置中填写授权码后保存",
            )
        })?;
        self.notifier.send(settings, &password, message).await
    }

    pub async fn cancel_pending_click(&self) {
        let mut state = self.state.write().await;
        state.click_generation = state.click_generation.wrapping_add(1);
    }

    pub async fn save_activity_config(
        &self,
        config: ActivityConfig,
    ) -> Result<Vec<ActivityConfig>, AppError> {
        config.validate()?;
        let mut state = self.state.write().await;
        let changed_active = state.activity_session.uses_config(&config.id)
            && state.activity_session.status != TaskStatus::Idle;
        state
            .config
            .activity_configs
            .retain(|item| item.id != config.id);
        state.config.activity_configs.push(config);
        state.ticket_gauge = None;
        state.config_revision = state.config_revision.wrapping_add(1);
        if changed_active {
            state.pause_activity_session("正在使用的活动配置已修改");
            // The user is at the computer editing it: no mail.
            state.pause_notice = None;
            state.click_generation = state.click_generation.wrapping_add(1);
        }
        self.save_config(&state.config)?;
        Ok(state.config.activity_configs.clone())
    }

    pub async fn delete_activity_config(&self, id: &str) -> Result<Vec<ActivityConfig>, AppError> {
        let mut state = self.state.write().await;
        if state.activity_session.uses_config(id)
            && state.activity_session.status != TaskStatus::Idle
        {
            state.pause_activity_session("正在使用的活动配置已删除");
            state.pause_notice = None;
            state.click_generation = state.click_generation.wrapping_add(1);
        }
        state.config.activity_configs.retain(|item| item.id != id);
        state.ticket_gauge = None;
        state.config_revision = state.config_revision.wrapping_add(1);
        self.save_config(&state.config)?;
        Ok(state.config.activity_configs.clone())
    }

    /// Writes one activity configuration to a user-chosen file. The file holds only the
    /// configuration itself; app-level settings such as ADB paths or devices stay local.
    pub async fn export_activity_config(&self, id: &str, path: &Path) -> Result<(), AppError> {
        let state = self.state.read().await;
        let config = find_activity_config(&state.config.activity_configs, id)?;
        let bytes = serde_json::to_vec_pretty(config).map_err(activity_export_error)?;
        drop(state);
        fs::write(path, bytes).map_err(activity_export_error)
    }

    /// Adds a configuration read from an exported file. It never replaces an existing one, so
    /// a running session keeps its configuration untouched.
    pub async fn import_activity_config(
        &self,
        path: &Path,
    ) -> Result<Vec<ActivityConfig>, AppError> {
        let bytes = fs::read(path).map_err(|error| {
            AppError::new(
                "ACTIVITY_IMPORT_FAILED",
                format!("无法读取配置文件：{error}"),
                "请确认文件存在且可以读取",
            )
        })?;
        let mut config = ActivityConfig::from_export(&bytes)?;
        let mut state = self.state.write().await;
        let existing = &state.config.activity_configs;
        if existing
            .iter()
            .any(|item| item.id == config.id || item.name == config.name)
        {
            config.id = new_activity_config_id(existing);
            config.name = unique_activity_config_name(existing, &config.name, "（导入）");
        }
        self.add_activity_config(&mut state, config)
    }

    /// Adds a copy of a saved configuration under a new id and a "副本" name.
    pub async fn duplicate_activity_config(
        &self,
        id: &str,
    ) -> Result<Vec<ActivityConfig>, AppError> {
        let mut state = self.state.write().await;
        let existing = &state.config.activity_configs;
        let mut config = find_activity_config(existing, id)?.clone();
        config.id = new_activity_config_id(existing);
        config.name = unique_activity_config_name(existing, &config.name, " 副本");
        self.add_activity_config(&mut state, config)
    }

    /// Appends a configuration with a fresh id. The active session is left alone: its
    /// configuration and recognition revision do not change.
    fn add_activity_config(
        &self,
        state: &mut RuntimeState,
        config: ActivityConfig,
    ) -> Result<Vec<ActivityConfig>, AppError> {
        let mut stored = state.config.clone();
        stored.activity_configs.push(config);
        // Keep the in-memory list unchanged unless the file write succeeds.
        self.save_config(&stored)?;
        state.config = stored;
        Ok(state.config.activity_configs.clone())
    }

    pub async fn calibrate_activity_feature(
        &self,
        region: ActivityRect,
    ) -> Result<VisualFeature, AppError> {
        let state = self.state.read().await;
        let bytes = state.last_frame_bytes.as_deref().ok_or_else(|| {
            AppError::new(
                "FRAME_REQUIRED",
                "校准前需要当前设备截图",
                "请刷新截图后再框选识别区域",
            )
        })?;
        extract_feature(bytes, region)
    }

    pub async fn preview_activity_recognition(
        &self,
        config_id: &str,
    ) -> Result<RecognitionResult, AppError> {
        let state = self.state.read().await;
        let config = state
            .config
            .activity_configs
            .iter()
            .find(|item| item.id == config_id)
            .cloned()
            .ok_or_else(|| {
                AppError::new(
                    "ACTIVITY_CONFIG_NOT_FOUND",
                    "活动配置不存在",
                    "请选择或新建配置",
                )
            })?;
        let bytes = state.last_frame_bytes.as_deref().ok_or_else(|| {
            AppError::new("FRAME_REQUIRED", "识别前需要当前设备截图", "请刷新截图")
        })?;
        let session = &state.activity_session;
        let paused = session.status == TaskStatus::Paused && session.config_id == config_id;
        config.preview_recognition(bytes, paused.then_some(session))
    }

    /// Judges the current frame's ticket counter. A definite verdict needs this frame and the
    /// previously read frame, captured within the confirmation window, to agree.
    pub async fn read_ticket_gauge(&self, config_id: &str) -> Result<TicketGaugeReading, AppError> {
        self.read_ticket_frame(config_id, None).await
    }

    async fn read_ticket_frame(
        &self,
        config_id: &str,
        checkpoint: Option<InputGeneration>,
    ) -> Result<TicketGaugeReading, AppError> {
        let loop_generation = checkpoint.map(|generation| generation.click);
        let (config, bytes, frame, generation, revision, frame_instant, cached) = {
            let state = self.state.read().await;
            if checkpoint.is_some_and(|expected| state.input_generation() != expected) {
                return Err(AppError::new(
                    "FRAME_CHANGED",
                    "读券前截图或任务已变化",
                    "请重新读取挑战券",
                ));
            }
            let config = state
                .config
                .activity_configs
                .iter()
                .find(|item| item.id == config_id)
                .cloned()
                .ok_or_else(|| {
                    AppError::new(
                        "ACTIVITY_CONFIG_NOT_FOUND",
                        "活动配置不存在",
                        "请选择或新建配置",
                    )
                })?;
            let (Some(bytes), Some(frame)) = (&state.last_frame_bytes, &state.last_frame) else {
                return Err(AppError::new(
                    "FRAME_REQUIRED",
                    "读取挑战券前需要当前设备截图",
                    "请刷新截图",
                ));
            };
            if state.active_device_serial.as_deref() != Some(frame.device_serial.as_str()) {
                return Err(AppError::new(
                    "FRAME_REQUIRED",
                    "当前截图不属于活动设备",
                    "请刷新截图后再读取挑战券",
                ));
            }
            let generation = state.frame_generation;
            let revision = state.config_revision;
            let frame_instant = state
                .frame_instant
                .unwrap_or_else(|| self.activity_runtime.now());
            let cached = state
                .ticket_gauge
                .as_ref()
                .filter(|observation| {
                    observation.config_id == config_id
                        && observation.loop_generation == loop_generation
                        && observation.config_revision == revision
                        && observation.frame_generation == generation
                })
                .map(|observation| observation.reading.clone());
            (
                config,
                bytes.clone(),
                frame.clone(),
                generation,
                revision,
                frame_instant,
                cached,
            )
        };
        if let Some(mut reading) = cached {
            reading.switch_allowed = reading.allows_switch(epoch_millis());
            return Ok(reading);
        }
        // Decoding runs without holding the state lock; the result is dropped if the frame or
        // configuration changed meanwhile.
        let raw = evaluate_ticket_gauge(&bytes, &config)?;
        let mut state = self.state.write().await;
        if state.frame_generation != generation || state.config_revision != revision {
            return Err(AppError::new(
                "FRAME_CHANGED",
                "读取挑战券期间截图或配置已变化",
                "请重新读取挑战券",
            ));
        }
        // Only the directly preceding capture, taken under the same configuration and recently
        // enough, may confirm this frame.
        let previous = state
            .ticket_gauge
            .as_ref()
            .filter(|observation| {
                observation.config_id == config_id
                    && observation.loop_generation == loop_generation
                    && observation.config_revision == revision
                    && observation.frame_generation.wrapping_add(1) == generation
                    && frame_instant.duration_since(observation.observed_at)
                        <= TICKET_CONFIRMATION_WINDOW
            })
            .map(|observation| &observation.raw);
        let mut reading = TicketGaugeReading {
            evaluation: confirm_ticket_gauge(previous, raw.clone()),
            device_serial: frame.device_serial.clone(),
            frame_captured_at: frame.captured_at,
            expires_at: frame.captured_at.saturating_add(TICKET_EVIDENCE_TTL_MS),
            switch_allowed: false,
        };
        reading.switch_allowed = reading.allows_switch(epoch_millis());
        state.ticket_gauge = Some(TicketGaugeObservation {
            config_id: config_id.to_owned(),
            config_revision: revision,
            loop_generation,
            frame_generation: generation,
            observed_at: frame_instant,
            raw,
            reading: reading.clone(),
        });
        Ok(reading)
    }

    pub async fn start_activity(
        &self,
        config_id: String,
        target_runs: u32,
    ) -> Result<ActivitySession, AppError> {
        let mut state = self.state.write().await;
        let config = state
            .config
            .activity_configs
            .iter()
            .find(|item| item.id == config_id)
            .cloned()
            .ok_or_else(|| {
                AppError::new(
                    "ACTIVITY_CONFIG_NOT_FOUND",
                    "活动配置不存在",
                    "请选择有效配置",
                )
            })?;
        config.validate()?;
        if state.active_device_serial.is_none() {
            return Err(AppError::new(
                "DEVICE_NOT_FOUND",
                "尚未选择活动设备",
                "请先选择在线设备",
            ));
        }
        state.activity_session = ActivitySession::start_for(config.kind, config_id, target_runs)?;
        state.activity_timeline.clear();
        state.loop_deadline = None;
        state.begin_phase(&config, self.activity_runtime.now());
        Ok(state.activity_session.clone())
    }

    /// Starts hard exploration alternating with realm raid. The loop first walks to the explore
    /// map and reads the ticket gauge there before choosing a phase.
    pub async fn start_farming_loop(
        &self,
        exploration_config_id: String,
        raid_config_id: String,
        exploration_target: u32,
        raid_runs_per_round: u32,
        max_minutes: u32,
    ) -> Result<ActivitySession, AppError> {
        let mut state = self.state.write().await;
        let find = |id: &str| {
            state
                .config
                .activity_configs
                .iter()
                .find(|item| item.id == id)
                .cloned()
                .ok_or_else(|| {
                    AppError::new(
                        "ACTIVITY_CONFIG_NOT_FOUND",
                        "活动配置不存在",
                        "请选择有效配置",
                    )
                })
        };
        let exploration = find(&exploration_config_id)?;
        let raid = find(&raid_config_id)?;
        validate_farming_loop(&exploration, &raid)?;
        let farming_loop = FarmingLoop::new(
            exploration_config_id.clone(),
            raid_config_id,
            exploration_target,
            raid_runs_per_round,
            max_minutes,
        )?;
        if state.active_device_serial.is_none() {
            return Err(AppError::new(
                "DEVICE_NOT_FOUND",
                "尚未选择活动设备",
                "请先选择在线设备",
            ));
        }
        let mut session = ActivitySession::start_for(
            ActivityKind::HardExploration,
            exploration_config_id,
            exploration_target,
        )?;
        session.return_to = Some(crate::activity::PageState::StageEntry);
        session.farming_loop = Some(farming_loop);
        state.activity_session = session;
        state.activity_timeline.clear();
        let now = self.activity_runtime.now();
        state.loop_deadline = Some(now + Duration::from_secs(u64::from(max_minutes) * 60));
        state.begin_phase(&exploration, now);
        Ok(state.activity_session.clone())
    }

    /// Safety pause raised by the activity runtime itself; it may send a pause notification.
    pub async fn pause_activity(&self, reason: &str) -> ActivitySession {
        let mut state = self.state.write().await;
        state.pause_and_cancel_input(reason);
        state.activity_session.clone()
    }

    /// The pause button. The user is at the computer, so no mail is sent.
    pub async fn pause_activity_by_user(&self) -> ActivitySession {
        let mut state = self.state.write().await;
        state.pause_and_cancel_input("用户暂停");
        state.pause_notice = None;
        state.activity_session.clone()
    }

    pub async fn stop_activity(&self) -> ActivitySession {
        let mut state = self.state.write().await;
        state.click_generation = state.click_generation.wrapping_add(1);
        state.activity_session = ActivitySession::idle();
        state.activity_deadline = None;
        state.loop_deadline = None;
        state.navigation_deadline = None;
        state.stable_wait = None;
        state.unrecognized_since = None;
        state.unexpected_since = None;
        state.pending_popup = None;
        state.transition_tap_at = None;
        state.tapped_since_resume = false;
        state.chapter_map_tapped_at = None;
        state.chapter_map_retried = false;
        state.handled_popups = 0;
        state.activity_session.clone()
    }

    pub async fn resume_activity(&self) -> Result<ActivitySession, AppError> {
        let (config, mut resumed, generation) = {
            let state = self.state.read().await;
            if state.activity_session.status != TaskStatus::Paused {
                return Err(AppError::new(
                    "ACTIVITY_RESUME_INVALID",
                    "任务当前未暂停",
                    "请刷新任务状态",
                ));
            }
            if state
                .loop_deadline
                .is_some_and(|deadline| self.activity_runtime.now() >= deadline)
            {
                return Err(AppError::new(
                    "ACTIVITY_RESUME_INVALID",
                    "绘卷循环已达到总时长上限，不能恢复",
                    "请停止后重新开始循环",
                ));
            }
            let find = |id: &str| {
                state
                    .config
                    .activity_configs
                    .iter()
                    .find(|item| item.id == id)
                    .ok_or_else(|| {
                        AppError::new(
                            "ACTIVITY_CONFIG_NOT_FOUND",
                            "活动配置不存在",
                            "无法恢复任务",
                        )
                    })
            };
            if let Some(progress) = &state.activity_session.farming_loop {
                validate_farming_loop(
                    find(&progress.exploration_config_id)?,
                    find(&progress.raid_config_id)?,
                )?;
            }
            (
                find(&state.activity_session.config_id)?.clone(),
                state.activity_session.clone(),
                state.input_generation(),
            )
        };
        let config_id = config.id.as_str();
        let (bytes, generation) = self.capture_frame(Some(generation)).await?;
        let result = recognize(&bytes, &config)?;
        let context = config.popup_context(Some(&result), Some(&resumed));
        if let Some(reason) = recognize_popup(&bytes, &config, &context)?.block_reason() {
            return Err(AppError::new(
                "ACTIVITY_RESUME_INVALID",
                reason,
                "请保持暂停并检查页面",
            ));
        }
        let page = result.matched_page.ok_or_else(|| {
            AppError::new(
                "ACTIVITY_RESUME_UNSAFE",
                "当前页面无法唯一识别",
                "请处理页面后重新识别",
            )
        })?;
        // While paused the user may have opened another card by hand, so the panel shown may not
        // belong to the opponent tapped last; only resume from the grid.
        if config.kind == crate::activity::ActivityKind::RealmRaid
            && page == PageRef::State(crate::activity::PageState::Opponent)
        {
            return Err(AppError::new(
                "ACTIVITY_RESUME_INVALID",
                "对手详情页无法确认是哪个对手，不能恢复",
                "请关闭对手详情回到九宫格后再恢复",
            ));
        }
        resumed.status = TaskStatus::Navigating;
        resumed.pause_reason = None;
        // The user confirmed the chapter map again, so a target tap that missed may be retried.
        if page == PageRef::State(crate::activity::PageState::ChapterMap)
            && resumed
                .last_safe_action
                .as_ref()
                .is_some_and(is_chapter_map_action)
        {
            resumed.last_safe_action = None;
        }
        resumed.navigation = None;
        // The user may have changed the ticket count while paused on the same map.
        if page == PageRef::State(crate::activity::PageState::StageEntry)
            && resumed.current_state == Some(crate::activity::PageState::StageEntry)
            && resumed
                .farming_loop
                .as_ref()
                .is_some_and(|progress| progress.phase == LoopPhase::Exploration)
        {
            resumed.return_to = resumed.current_state;
        }
        match page {
            PageRef::State(state)
                if resumed.current_state == Some(state) || resumed.return_to == Some(state) => {}
            PageRef::State(state)
                if resumed.return_to.is_none()
                    && transition_allowed(config.kind, resumed.current_state, state) =>
            {
                resumed.observe_for(config.kind, state)?;
            }
            _ => {
                let targets = session_targets(config.kind, &resumed);
                if next_navigation_step(&config, &page, &targets).is_none() {
                    return Err(AppError::new(
                        "ACTIVITY_TRANSITION_INVALID",
                        "识别到的页面不符合安全状态转换，也没有通往任务所需页面的跳转",
                        "请手动回到任务所需页面，或在校准中配置页面跳转",
                    ));
                }
            }
        }
        resumed.current_page = Some(page);
        let mut state = self.state.write().await;
        if state.activity_session.status != TaskStatus::Paused
            || state.activity_session.config_id != config_id
            || state.input_generation() != generation
        {
            return Err(AppError::new(
                "ACTIVITY_RESUME_STALE",
                "任务在确认期间已经变化",
                "请重新检查任务状态",
            ));
        }
        let changed_page = state.activity_session.current_state != resumed.current_state;
        state.activity_session = resumed;
        if changed_page {
            state.check_failure_limit(&config);
        }
        state.capture_failures = 0;
        state.ticket_waits = 0;
        state.activity_deadline = Some(self.activity_runtime.now() + Duration::from_secs(60));
        state.navigation_deadline = None;
        state.stable_wait = None;
        state.unrecognized_since = None;
        state.unexpected_since = None;
        state.pending_popup = None;
        state.transition_tap_at = None;
        state.tapped_since_resume = false;
        state.chapter_map_tapped_at = None;
        state.chapter_map_retried = false;
        Ok(state.activity_session.clone())
    }

    pub async fn advance_activity(&self) -> Result<ActivitySession, AppError> {
        let result = self.advance_activity_step().await;
        if let Err(error) = &result
            && error.code != "ACTIVITY_NOT_RUNNING"
        {
            let mut state = self.state.write().await;
            let state = &mut *state;
            state
                .activity_timeline
                .failed(&state.activity_session, error.code);
        }
        result
    }

    async fn advance_activity_step(&self) -> Result<ActivitySession, AppError> {
        let (config_id, waiting_for_tickets, generation, mut previous_wait, previous_popup) = {
            let mut state = self.state.write().await;
            if matches!(
                state.activity_session.status,
                TaskStatus::Idle | TaskStatus::Paused | TaskStatus::Completed | TaskStatus::Failed
            ) {
                return Err(AppError::new(
                    "ACTIVITY_NOT_RUNNING",
                    "活动任务当前未运行",
                    "请开始任务或确认恢复",
                ));
            }
            if let Some(reason) = state.expired_deadline(self.activity_runtime.now()) {
                state.pause_and_cancel_input(reason);
                return Ok(state.activity_session.clone());
            }
            // Only the immediately preceding poll's sample may be compared.
            (
                state.activity_session.config_id.clone(),
                state.ticket_waits > 0,
                state.input_generation(),
                state.stable_wait.take(),
                state.pending_popup.take(),
            )
        };
        let config = {
            let state = self.state.read().await;
            state
                .config
                .activity_configs
                .iter()
                .find(|item| item.id == config_id)
                .cloned()
                .ok_or_else(|| {
                    AppError::new("ACTIVITY_CONFIG_NOT_FOUND", "活动配置不存在", "任务已暂停")
                })?
        };
        // Black or mismatched frames are invalid captures: they share the bounded
        // retry and never reach popup checks, recognition or input.
        let captured = self.capture_frame(Some(generation)).await;
        let generation = captured.as_ref().map_or(generation, |(_, id)| *id);
        let captured = captured.and_then(|(bytes, _)| {
            let (width, height) = validate_png(&bytes)?;
            ensure_frame_matches(width, height, config.frame)?;
            Ok(bytes)
        });
        let mut state = self.state.write().await;
        if !state.accepts_step_result(&config_id, generation) {
            return Ok(state.activity_session.clone());
        }
        if let Some(reason) = state.expired_deadline(self.activity_runtime.now()) {
            state.pause_and_cancel_input(reason);
            return Ok(state.activity_session.clone());
        }
        let bytes = match captured {
            Ok(bytes) => {
                state.capture_failures = 0;
                bytes
            }
            Err(error) => {
                state.activity_session.retry_count =
                    state.activity_session.retry_count.saturating_add(1);
                state.capture_failures += 1;
                state.record_retry(error.code);
                if state.capture_failures >= 3 {
                    state.pause_activity_session(&format!("截图连续失败：{}", error.message));
                }
                let retry = state.capture_failures;
                drop(state);
                if retry < 3 {
                    let mut rng = StdRng::seed_from_u64(self.activity_runtime.random_seed());
                    let jitter = rng.random_range(0..=250);
                    self.activity_runtime
                        .sleep(Duration::from_millis((1u64 << (retry - 1)) * 1000 + jitter))
                        .await;
                }
                let state = self.state.read().await;
                return Ok(state.activity_session.clone());
            }
        };
        drop(state);
        let recognition = recognize(&bytes, &config)?;
        let (context, within_battle_grace, wait_for_battle) = {
            let state = self.state.read().await;
            let session = &state.activity_session;
            // A battle effect can match both a different page and its popup. Only a
            // valid transition out of battle may grant the next page a close action.
            let within_grace = state.within_battle_grace(self.activity_runtime.now());
            let battle_ended = recognition
                .matched_state
                .is_some_and(|page| transition_allowed(config.kind, session.current_state, page));
            // An overlay can leave the battle visible or hide the page entirely.
            // Suppress input only when a different, out-of-flow page is visible.
            let wait = within_grace
                && recognition.matched_page.is_some()
                && recognition.matched_state != session.current_state
                && !battle_ended;
            // Keep checking the battle's own rules and global conflicts while waiting.
            let detected = (!wait).then_some(&recognition);
            (
                config.popup_context(detected, Some(session)),
                within_grace,
                wait,
            )
        };
        let matched = recognize_popup(&bytes, &config, &context)?;
        let popup = {
            let mut state = self.state.write().await;
            if !state.accepts_step_result(&config_id, generation) {
                return Ok(state.activity_session.clone());
            }
            // The wrong destination must not acquire a click through its own popup rules.
            if let Some(progress) = &state.activity_session.navigation
                && let Some(page) = &recognition.matched_page
                && page != &progress.from
                && page != &progress.expected
            {
                state.pause_and_cancel_input("页面跳转后到达非预期页面");
                return Ok(state.activity_session.clone());
            }
            if matched == PopupMatch::AwaitingRefreshDismissal {
                state.activity_session.last_event = Some(TaskEvent {
                    kind: "waitingForTransition".into(),
                    detail: "等待刷新确认消失".into(),
                });
                return Ok(state.activity_session.clone());
            }
            // Conflicting rules never fall through to the underlying page. A popup also
            // interrupts ticket evidence immediately, even during the loading window.
            if let Some(reason) = matched.block_reason()
                && (!matches!(matched, PopupMatch::Unique(_)) || waiting_for_tickets)
            {
                state.pause_and_cancel_input(reason);
                return Ok(state.activity_session.clone());
            }
            let now = self.activity_runtime.now();
            let in_transition = state.transition_tap_at.is_some_and(|tapped| {
                now.saturating_duration_since(tapped) < POPUP_AFTER_TAP_DELAY
            });
            // A global match during loading is not evidence for the next capture.
            let eligible = match matched {
                PopupMatch::Unique(index)
                    if !wait_for_battle
                        && (!in_transition || config.known_popups[index].page.is_some()) =>
                {
                    Some(index)
                }
                _ => None,
            };
            if eligible.is_some() && previous_popup != eligible {
                state.pending_popup = eligible;
                return Ok(state.activity_session.clone());
            }
            eligible.map(|index| &config.known_popups[index])
        };
        if let Some(popup) = popup {
            let (allowed, close) = {
                let mut state = self.state.write().await;
                state.handled_popups += 1;
                let runtime = &mut *state;
                runtime
                    .activity_timeline
                    .push(&runtime.activity_session, TimelineStep::Popup);
                (state.handled_popups <= 3, popup.close_action)
            };
            if !allowed {
                return Ok(self.pause_activity("已知弹窗重复出现超过安全上限").await);
            }
            let click = ClickRecord::ClosePopup(popup.name.clone());
            let repeated = self
                .state
                .read()
                .await
                .activity_session
                .repeated_click(&click);
            if let Some(reason) = repeated {
                return Ok(self.pause_activity(&reason).await);
            }
            {
                let mut state = self.state.write().await;
                let delay = popup.click_delay.unwrap_or(config.click_delay);
                let press = popup.press_duration.unwrap_or(config.press_duration);
                state.config.click_settings.delay_minimum_ms = delay.minimum_ms;
                state.config.click_settings.delay_maximum_ms = delay.maximum_ms;
                state.config.click_settings.press_minimum_ms = press.minimum_ms;
                state.config.click_settings.press_maximum_ms = press.maximum_ms;
            }
            let tapped = self.tap_activity_rect(close, generation).await;
            let mut state = self.state.write().await;
            if !state.accepts_tap_result(&config_id, generation) {
                return Ok(state.activity_session.clone());
            }
            if let Err(error) = tapped {
                state.pause_and_cancel_input(&format!("关闭已知弹窗失败：{}", error.message));
                return Ok(state.activity_session.clone());
            }
            state.activity_session.record_click(click);
            state.tapped_since_resume = true;
            return Ok(state.activity_session.clone());
        }
        for condition in config.pause_conditions() {
            if features_match(&bytes, &condition.features, config.matching.threshold)? {
                return Ok(self
                    .pause_activity(&format!("检测到安全暂停条件：{}", condition.name))
                    .await);
            }
        }
        {
            let mut state = self.state.write().await;
            let state = &mut *state;
            state.activity_timeline.recognized(
                &state.activity_session,
                recognition.matched_state,
                &recognition.scores,
            );
        }
        // A pending ticket check must not navigate back or act on another page.
        if waiting_for_tickets
            && recognition.matched_page
                != Some(PageRef::State(crate::activity::PageState::StageEntry))
        {
            return Ok(self.pause_activity("重读挑战券时无法确认探索地图").await);
        }
        let Some(recognized) = recognition.matched_page else {
            let mut state = self.state.write().await;
            let now = self.activity_runtime.now();
            // Taps start in-game transitions. Until the task has tapped since it started or
            // resumed, an unrecognized frame pauses at once.
            if state.tapped_since_resume {
                let since = *state.unrecognized_since.get_or_insert(now);
                if now.saturating_duration_since(since) < TRANSITION_GRACE {
                    state.activity_session.last_event = Some(TaskEvent {
                        kind: "waitingForTransition".into(),
                        detail: recognition.reason.clone().unwrap_or_default(),
                    });
                    return Ok(state.activity_session.clone());
                }
            }
            drop(state);
            return Ok(self
                .pause_activity(
                    recognition
                        .reason
                        .as_deref()
                        .unwrap_or("无法唯一识别当前页面"),
                )
                .await);
        };
        {
            let mut state = self.state.write().await;
            state.unrecognized_since = None;
            // The page the tap was sent on can still show for a few frames.
            if state.activity_session.current_page.as_ref() != Some(&recognized) {
                state.transition_tap_at = None;
            }
            let session = &mut state.activity_session;
            if session
                .last_event
                .as_ref()
                .is_some_and(|event| event.kind == "waitingForTransition")
            {
                session.last_event = None;
            }
        }
        let (page, missed_battle) = match self
            .navigate_activity(
                &config,
                &bytes,
                recognized,
                &mut previous_wait,
                generation,
                within_battle_grace,
            )
            .await?
        {
            NavigationOutcome::Proceed(page) => (page, false),
            NavigationOutcome::ConfirmRaidResult(page) => (page, true),
            NavigationOutcome::Done(session) => return Ok(*session),
        };
        if page == crate::activity::PageState::StageEntry {
            let checkpoint = {
                let state = self.state.read().await;
                state.activity_session.farming_loop.is_some()
                    && state.activity_session.return_to == Some(page)
            };
            if checkpoint {
                return self.farming_loop_checkpoint(&bytes, generation).await;
            }
        }
        let profile = config.states.iter().find(|profile| profile.state == page);
        // A missed battle needs two consecutive, stable result frames before
        // committing a win or loss, even if the action normally needs only one.
        if missed_battle {
            let profile = profile.expect("recognized raid result has a profile");
            if let Some(session) = self
                .wait_for_stable_frame(previous_wait.take(), &bytes, profile, generation)
                .await?
            {
                return Ok(session);
            }
        }
        // Settle a return before checking for another opponent, target or available refresh.
        {
            let mut state = self.state.write().await;
            if !state.accepts_step_result(&config_id, generation) {
                return Ok(state.activity_session.clone());
            }
            if state.activity_session.current_state != Some(page) {
                if let Err(error) = state.activity_session.observe_for(config.kind, page) {
                    state.pause_activity_session(&error.message);
                    return Ok(state.activity_session.clone());
                }
                state.check_failure_limit(&config);
                state.handled_popups = 0;
                state.chapter_map_tapped_at = None;
                state.chapter_map_retried = false;
                state.activity_deadline = Some(
                    self.activity_runtime.now()
                        + Duration::from_secs(match page {
                            crate::activity::PageState::Battling => 15 * 60,
                            crate::activity::PageState::Reward => 90,
                            _ => 60,
                        }),
                );
            }
            if state.activity_session.return_to.is_some()
                || matches!(
                    state.activity_session.status,
                    TaskStatus::Completed | TaskStatus::Paused
                )
            {
                return Ok(state.activity_session.clone());
            }
        }
        let (action, action_key) = if config.kind == ActivityKind::RealmRaid
            && page == crate::activity::PageState::Challenge
        {
            let realm_raid = config
                .realm_raid
                .as_ref()
                .expect("validated realm raid config");
            let (attempted, failed) = {
                let state = self.state.read().await;
                (
                    state.activity_session.attempted_opponents.clone(),
                    state.activity_session.failed_opponents.clone(),
                )
            };
            let mut available = None;
            for (index, opponent) in realm_raid.opponents.iter().enumerate() {
                if attempted.contains(&(index as u8)) {
                    continue;
                }
                if features_match(
                    &bytes,
                    &opponent.available_features,
                    config.matching.threshold,
                )? {
                    available = Some((index, opponent.action));
                    break;
                }
            }
            if let Some((index, action)) = available {
                (Some(action), SafeAction::RealmRaidOpponent(index as u8))
            } else {
                if !attempted.is_empty() && failed.len() == attempted.len() {
                    return Ok(self
                        .pause_activity("本轮所有可挑战对手均失败，请检查阵容或手动刷新")
                        .await);
                }
                let mut matching_rewards = Vec::new();
                for (index, reward) in realm_raid.progress_rewards.iter().enumerate() {
                    if features_match(&bytes, &reward.features, config.matching.threshold)? {
                        matching_rewards.push((
                            index,
                            reward.action.expect("validated progress reward action"),
                        ));
                    }
                }
                if matching_rewards.len() > 1 {
                    return Ok(self
                        .pause_activity("多个进度奖励同时匹配，无法安全选择")
                        .await);
                }
                if let Some((index, action)) = matching_rewards.first() {
                    (
                        Some(*action),
                        SafeAction::RealmRaidProgressReward(*index as u8),
                    )
                } else if features_match(
                    &bytes,
                    &realm_raid.refresh.features,
                    config.matching.threshold,
                )? {
                    (realm_raid.refresh.action, SafeAction::RealmRaidRefresh)
                } else {
                    return Ok(self
                        .pause_activity("没有唯一可信的可挑战对手，且刷新当前不可用")
                        .await);
                }
            }
        } else if config.kind == ActivityKind::HardExploration {
            let mut leave_now = false;
            if page == crate::activity::PageState::ChapterMap {
                // A target or the chapter-end chest was already tapped on this chapter map: wait
                // for the next page instead of tapping again while the character is walking.
                // One retry is allowed once the character has had time to reach the target
                // without a battle starting; after a failed retry the task leaves the chapter.
                // Leaving the chapter is never retried.
                let mut state = self.state.write().await;
                if state.activity_session.current_state == Some(page)
                    && let Some(action) = state.activity_session.last_safe_action.clone()
                    && is_chapter_map_action(&action)
                {
                    let missed = action != SafeAction::ExplorationLeave
                        && state.chapter_map_tapped_at.is_some_and(|at| {
                            self.activity_runtime.now().saturating_duration_since(at)
                                >= CHAPTER_MAP_RETRY_AFTER
                        });
                    if !missed {
                        return Ok(state.activity_session.clone());
                    }
                    if state.chapter_map_retried {
                        leave_now = true;
                    } else {
                        state.chapter_map_retried = true;
                        // The same target may be chosen again.
                        state.activity_session.last_safe_action = None;
                    }
                }
            }
            let chosen = if leave_now {
                // No calibrated way out: keep waiting until the step deadline pauses.
                let Some(exit) = config.chapter_exit() else {
                    return Ok(self.state.read().await.activity_session.clone());
                };
                Some(exit)
            } else {
                match config.exploration_action(&bytes, page) {
                    Ok(action) => action,
                    Err(error) => return Ok(self.pause_activity(&error.message).await),
                }
            };
            if matches!(chosen, Some((_, SafeAction::ExplorationLeave)))
                && self
                    .state
                    .read()
                    .await
                    .activity_session
                    .left_chapter_without_battle()
            {
                return Ok(self
                    .pause_activity("退出并重新进入章节后仍没有可信目标")
                    .await);
            }
            match chosen {
                Some((action, key)) => (Some(action), key),
                None => (None, SafeAction::Page(page)),
            }
        } else if config.kind == ActivityKind::RealmRaid
            && page == crate::activity::PageState::Opponent
        {
            let realm_raid = config
                .realm_raid
                .as_ref()
                .expect("validated realm raid config");
            // The detail panel opens next to the tapped card, so each opponent has its own
            // attack button and requirements; use the opponent tapped last in this round.
            let tapped = {
                let state = self.state.read().await;
                let session = &state.activity_session;
                // The fading panel can still match the page after its cost label disappears.
                if session.current_state == Some(page)
                    && session.last_safe_action == Some(SafeAction::Page(page))
                {
                    return Ok(session.clone());
                }
                session.attempted_opponents.last().copied()
            };
            let Some(detail) = tapped
                .and_then(|index| realm_raid.opponents.get(index as usize))
                .and_then(|opponent| opponent.detail.as_ref())
            else {
                return Ok(self
                    .pause_activity("无法确定当前打开的是哪个对手的详情，未进攻")
                    .await);
            };
            if !features_match(&bytes, &detail.features, config.matching.threshold)? {
                return Ok(self
                    .pause_activity("对手详情或消耗 1 未通过进攻前安全检查")
                    .await);
            }
            (detail.action, SafeAction::Page(page))
        } else {
            (
                profile.and_then(|profile| profile.action),
                SafeAction::Page(page),
            )
        };
        {
            let state = self.state.read().await;
            if state.activity_session.last_safe_action.as_ref() == Some(&action_key) {
                return Ok(state.activity_session.clone());
            }
        }
        if page != crate::activity::PageState::Battling {
            let Some(rect) = action else {
                return Ok(self.pause_activity("当前页面缺少安全动作区域").await);
            };
            if let Some(profile) =
                profile.filter(|profile| profile.require_stable && !missed_battle)
                && let Some(session) = self
                    .wait_for_stable_frame(previous_wait.take(), &bytes, profile, generation)
                    .await?
            {
                return Ok(session);
            }
            let click = ClickRecord::Safe(action_key.clone());
            let repeated = self
                .state
                .read()
                .await
                .activity_session
                .repeated_click(&click);
            if let Some(reason) = repeated {
                return Ok(self.pause_activity(&reason).await);
            }
            if let Some(profile) = profile {
                let mut state = self.state.write().await;
                let delay = profile.click_delay.unwrap_or(config.click_delay);
                let press = profile.press_duration.unwrap_or(config.press_duration);
                state.config.click_settings.delay_minimum_ms = delay.minimum_ms;
                state.config.click_settings.delay_maximum_ms = delay.maximum_ms;
                state.config.click_settings.press_minimum_ms = press.minimum_ms;
                state.config.click_settings.press_maximum_ms = press.maximum_ms;
            }
            let tapped = self.tap_activity_rect(rect, generation).await;
            let mut state = self.state.write().await;
            if !state.accepts_tap_result(&config_id, generation) {
                return Ok(state.activity_session.clone());
            }
            if let Err(error) = tapped {
                state.activity_session.retry_count += 1;
                state.record_retry(error.code);
                if state.activity_session.retry_count >= 3 {
                    state.pause_activity_session(&format!("安全动作连续失败：{}", error.message));
                }
                let retry = state.activity_session.retry_count;
                drop(state);
                if retry < 3 {
                    let mut rng = StdRng::seed_from_u64(self.activity_runtime.random_seed());
                    let jitter = rng.random_range(0..=250);
                    self.activity_runtime
                        .sleep(Duration::from_millis((1u64 << (retry - 1)) * 1000 + jitter))
                        .await;
                }
                let state = self.state.read().await;
                return Ok(state.activity_session.clone());
            }
            state.activity_session.retry_count = 0;
            state.activity_session.record_click(click);
            state.tapped_since_resume = true;
            state.transition_tap_at = Some(self.activity_runtime.now());
            if is_chapter_map_action(&action_key) {
                state.chapter_map_tapped_at = Some(self.activity_runtime.now());
            }
            let runtime = &mut *state;
            runtime
                .activity_timeline
                .push(&runtime.activity_session, TimelineStep::Action)
                .action = Some(action_key.clone());
            if config.kind == ActivityKind::RealmRaid {
                // A manual tap sent while waiting for the reply takes precedence.
                if generation.manual != state.manual_generation {
                    state.activity_session.interrupt_raid_confirmation();
                }
                if action_key == SafeAction::RealmRaidRefresh {
                    state.activity_session.attempted_opponents.clear();
                    state.activity_session.failed_opponents.clear();
                    state.activity_session.next_opponent_index = 0;
                } else if let SafeAction::RealmRaidOpponent(index) = action_key {
                    if !state.activity_session.attempted_opponents.contains(&index) {
                        state.activity_session.attempted_opponents.push(index);
                    }
                    state.activity_session.next_opponent_index = index.saturating_add(1);
                }
            }
            if matches!(
                page,
                crate::activity::PageState::Challenge
                    | crate::activity::PageState::ReturnChallenge
                    | crate::activity::PageState::Opponent
                    | crate::activity::PageState::BattleReady
                    | crate::activity::PageState::ChapterMap
            ) {
                state.activity_session.status = TaskStatus::Starting;
            }
        }
        Ok(self.state.read().await.activity_session.clone())
    }

    /// Return the current session without acting if the frame changed, was
    /// superseded, or exceeded the wait limit. Only adjacent samples can confirm.
    async fn wait_for_stable_frame(
        &self,
        previous: Option<StableWait>,
        bytes: &[u8],
        profile: &crate::activity::StateProfile,
        generation: InputGeneration,
    ) -> Result<Option<ActivitySession>, AppError> {
        let page = profile.state;
        let sample = sample_regions(bytes, &profile.features)?;
        let mut state = self.state.write().await;
        // Never put back a sample superseded while decoding the image.
        if state.input_generation() != generation {
            return Ok(Some(state.activity_session.clone()));
        }
        let now = self.activity_runtime.now();
        let previous = previous.filter(|wait| wait.page == page);
        let deadline = previous
            .as_ref()
            .map_or(now + STABLE_WAIT_LIMIT, |wait| wait.deadline);
        // The limit holds even when the late frame finally matches: no input after it expires.
        if now >= deadline {
            state.pause_and_cancel_input("等待画面稳定超时");
            return Ok(Some(state.activity_session.clone()));
        }
        let stable = previous
            .as_ref()
            .is_some_and(|wait| regions_stable(&wait.sample, &sample, STABLE_FRAME_THRESHOLD));
        if stable {
            state.activity_session.last_event = Some(TaskEvent {
                kind: "stableFrame".into(),
                detail: format!("{:?}", page),
            });
            return Ok(None);
        }
        state.stable_wait = Some(StableWait {
            page,
            sample,
            deadline,
        });
        state.activity_session.last_event = Some(TaskEvent {
            kind: "waitingForStableFrame".into(),
            detail: format!("{:?}", page),
        });
        Ok(Some(state.activity_session.clone()))
    }

    /// Runs at the explore map once a loop phase has returned there: after realm raid it
    /// switches back to exploration; during exploration it reads the ticket gauge and switches
    /// to realm raid on a confirmed full reading, continues exploring on a confirmed non-full one,
    /// and pauses when the count stays unknown.
    async fn farming_loop_checkpoint(
        &self,
        bytes: &[u8],
        generation: InputGeneration,
    ) -> Result<ActivitySession, AppError> {
        let farming_loop = {
            let mut state = self.state.write().await;
            if state.input_generation() != generation {
                return Ok(state.activity_session.clone());
            }
            // A preview or a previous loop must not supply the first of the two readings.
            if state.ticket_waits == 0 {
                state.ticket_gauge = None;
            }
            match state.activity_session.farming_loop.clone() {
                Some(farming_loop) => farming_loop,
                // Stopped while this step ran.
                None => return Ok(state.activity_session.clone()),
            }
        };
        if farming_loop.phase == LoopPhase::RealmRaid {
            return self
                .switch_loop_phase(LoopPhase::Exploration, bytes, generation)
                .await;
        }
        let reading = self
            .read_ticket_frame(&farming_loop.exploration_config_id, Some(generation))
            .await;
        let mut state = self.state.write().await;
        // A pause, stop or resume while the gauge was read owns the session now.
        if state.input_generation() != generation {
            return Ok(state.activity_session.clone());
        }
        let session = &mut state.activity_session;
        let unchanged = session.status == TaskStatus::Navigating
            && session.return_to == Some(crate::activity::PageState::StageEntry)
            && session
                .farming_loop
                .as_ref()
                .is_some_and(|item| item.phase == LoopPhase::Exploration);
        if !unchanged {
            return Ok(session.clone());
        }
        let reading = match reading {
            Ok(reading) => reading,
            Err(error) => {
                state.pause_and_cancel_input(&format!("读取挑战券失败：{}", error.message));
                return Ok(state.activity_session.clone());
            }
        };
        let evaluation = &reading.evaluation;
        if let Some(farming_loop) = session.farming_loop.as_mut() {
            farming_loop.ticket_verdict = Some(evaluation.verdict);
        }
        if reading.switch_allowed {
            drop(state);
            return self
                .switch_loop_phase(LoopPhase::RealmRaid, bytes, generation)
                .await;
        }
        if evaluation.verdict == TicketVerdict::NotFull {
            let session = &mut state.activity_session;
            session.return_to = None;
            session.current_state = Some(crate::activity::PageState::StageEntry);
            session.current_page = Some(PageRef::State(crate::activity::PageState::StageEntry));
            session.last_safe_action = None;
            session.status = TaskStatus::Navigating;
            session.last_event = Some(TaskEvent {
                kind: "loopContinue".into(),
                detail: "挑战券未满，继续探索".into(),
            });
            state.ticket_waits = 0;
            return Ok(state.activity_session.clone());
        }
        let waiting = matches!(
            evaluation.reason,
            Some(
                TicketUnknownReason::AwaitingConfirmation
                    | TicketUnknownReason::Unstable
                    | TicketUnknownReason::LowConfidence
            )
        );
        if waiting && state.ticket_waits < LOOP_TICKET_WAIT_LIMIT {
            state.ticket_waits += 1;
            return Ok(state.activity_session.clone());
        }
        let reason = evaluation
            .reason
            .map_or("读数已过期", TicketUnknownReason::message);
        state.pause_activity_session(&format!("无法确定挑战券张数：{reason}"));
        state.activity_deadline = None;
        state.stable_wait = None;
        state.unrecognized_since = None;
        state.unexpected_since = None;
        state.pending_popup = None;
        state.transition_tap_at = None;
        state.tapped_since_resume = false;
        state.chapter_map_tapped_at = None;
        state.chapter_map_retried = false;
        Ok(state.activity_session.clone())
    }

    /// Hands the session to the other loop phase at the explore map after both configurations
    /// still form a valid loop and the next phase's configuration recognizes the explore map.
    async fn switch_loop_phase(
        &self,
        next: LoopPhase,
        bytes: &[u8],
        generation: InputGeneration,
    ) -> Result<ActivitySession, AppError> {
        let (farming_loop, exploration, raid) = {
            let state = self.state.read().await;
            let Some(farming_loop) = state.activity_session.farming_loop.clone() else {
                return Ok(state.activity_session.clone());
            };
            let find = |id: &str| {
                state
                    .config
                    .activity_configs
                    .iter()
                    .find(|item| item.id == id)
                    .cloned()
            };
            (
                farming_loop.clone(),
                find(&farming_loop.exploration_config_id),
                find(&farming_loop.raid_config_id),
            )
        };
        let (Some(exploration), Some(raid)) = (exploration, raid) else {
            return Ok(self.pause_activity("绘卷循环的配置已删除").await);
        };
        if let Err(error) = validate_farming_loop(&exploration, &raid) {
            return Ok(self.pause_activity(&error.message).await);
        }
        let next_config = match next {
            LoopPhase::Exploration => exploration,
            LoopPhase::RealmRaid => raid,
        };
        let recognition = recognize(bytes, &next_config)?;
        let context = next_config.popup_context(Some(&recognition), None);
        let recognized = recognition.matched_page;
        let popup = recognize_popup(bytes, &next_config, &context)?;
        let mut state = self.state.write().await;
        let current = &state.activity_session;
        // A stop, pause or config change while switching owns the session now.
        if state.input_generation() != generation
            || current.status != TaskStatus::Navigating
            || current.farming_loop.as_ref().map(|item| item.phase) != Some(farming_loop.phase)
        {
            return Ok(current.clone());
        }
        if let Some(reason) = popup.block_reason() {
            state.pause_and_cancel_input(reason);
            return Ok(state.activity_session.clone());
        }
        if recognized != Some(PageRef::State(crate::activity::PageState::StageEntry)) {
            state.pause_and_cancel_input("切换阶段前，下一阶段的配置未能确认当前是探索地图");
            return Ok(state.activity_session.clone());
        }
        let mut farming_loop = farming_loop;
        let started = match next {
            LoopPhase::RealmRaid => {
                farming_loop.exploration_runs += current.completed_runs;
                farming_loop.raid_rounds += 1;
                ActivitySession::start_for(
                    ActivityKind::RealmRaid,
                    farming_loop.raid_config_id.clone(),
                    farming_loop.raid_runs_per_round,
                )
                .map(|mut session| {
                    session.current_state = Some(crate::activity::PageState::StageEntry);
                    session
                })
            }
            LoopPhase::Exploration => {
                farming_loop.raid_runs += current.completed_runs;
                ActivitySession::start_for(
                    ActivityKind::HardExploration,
                    farming_loop.exploration_config_id.clone(),
                    farming_loop
                        .exploration_target
                        .saturating_sub(farming_loop.exploration_runs),
                )
                .map(|mut session| {
                    session.return_to = Some(crate::activity::PageState::StageEntry);
                    session
                })
            }
        };
        let mut session = match started {
            Ok(session) => session,
            Err(error) => {
                state.pause_activity_session(&error.message);
                return Ok(state.activity_session.clone());
            }
        };
        farming_loop.phase = next;
        session.current_page = Some(PageRef::State(crate::activity::PageState::StageEntry));
        session.farming_loop = Some(farming_loop);
        session.last_event = Some(TaskEvent {
            kind: "loopPhaseChanged".into(),
            detail: match next {
                LoopPhase::RealmRaid => "挑战券已满，切换到结界突破",
                LoopPhase::Exploration => "本轮结界突破完成，切换回探索",
            }
            .into(),
        });
        state.activity_session = session;
        state.begin_phase(&next_config, self.activity_runtime.now());
        Ok(state.activity_session.clone())
    }

    /// In-flow pages proceed. Other calibrated pages take one jump of a shortest
    /// path back, and the next recognized page must be the expected destination.
    async fn navigate_activity(
        &self,
        config: &ActivityConfig,
        bytes: &[u8],
        recognized: PageRef,
        previous_wait: &mut Option<StableWait>,
        generation: InputGeneration,
        within_battle_grace: bool,
    ) -> Result<NavigationOutcome, AppError> {
        let config_id = config.id.clone();
        let edge = {
            let mut state = self.state.write().await;
            if !state.accepts_step_result(&config_id, generation) {
                return Ok(NavigationOutcome::Done(Box::new(
                    state.activity_session.clone(),
                )));
            }
            let now = self.activity_runtime.now();
            let RuntimeState {
                activity_session: session,
                navigation_deadline,
                unexpected_since,
                ..
            } = &mut *state;
            // Exploration that reaches the explore map other than by entering it from the
            // checkpoint (for example after the user closed the chapter popup while paused)
            // reads the tickets there before entering the chapter again.
            let explore_map = crate::activity::PageState::StageEntry;
            if recognized == PageRef::State(explore_map)
                && !within_battle_grace
                && !matches!(
                    session.current_state,
                    Some(crate::activity::PageState::Reward | crate::activity::PageState::Defeat)
                )
                && session.return_to.is_none()
                && session.current_state != Some(explore_map)
                && session
                    .farming_loop
                    .as_ref()
                    .is_some_and(|item| item.phase == LoopPhase::Exploration)
            {
                session.return_to = Some(explore_map);
                session.status = TaskStatus::Navigating;
            }
            // Do not carry a single unconfirmed result into the next poll's popup scopes.
            if let PageRef::State(page) = recognized
                && session.pending_raid_result(config.kind, page)
            {
                return Ok(NavigationOutcome::ConfirmRaidResult(page));
            }
            let in_flow = match (recognized.clone(), session.return_to) {
                (PageRef::State(page), Some(target)) => page == target,
                (PageRef::State(page), None) => {
                    session.current_state == Some(page)
                        || transition_allowed(config.kind, session.current_state, page)
                }
                (PageRef::Custom(_), _) => false,
            };
            if let Some(progress) = session.navigation.clone() {
                if recognized == progress.from {
                    // The jump has not taken effect yet; wait without further input.
                    return Ok(NavigationOutcome::Done(Box::new(session.clone())));
                }
                // Unexpected destinations were rejected before popup handling.
                debug_assert_eq!(recognized, progress.expected);
                if in_flow {
                    if let PageRef::State(page) = recognized
                        && session.current_state == Some(page)
                    {
                        session.arrive_at_current(page);
                    }
                    session.navigation = None;
                    *navigation_deadline = None;
                }
            }
            if within_battle_grace && !in_flow {
                unexpected_since.get_or_insert(now);
                session.last_event = Some(TaskEvent {
                    kind: "waitingForTransition".into(),
                    detail: "战斗中识别到非预期页面".into(),
                });
                return Ok(NavigationOutcome::Done(Box::new(session.clone())));
            }
            session.current_page = Some(recognized.clone());
            if in_flow {
                *unexpected_since = None;
                let PageRef::State(page) = recognized else {
                    unreachable!("only page states belong to the activity flow")
                };
                return Ok(NavigationOutcome::Proceed(page));
            }
            let steps = session
                .navigation
                .as_ref()
                .map_or(0, |progress| progress.steps);
            // The total navigation time limit is checked before capturing in `advance_activity`.
            let reason = (steps >= MAX_NAVIGATION_STEPS).then_some("页面跳转步数超过安全上限");
            let edge = reason.is_none().then(|| {
                let targets = session_targets(config.kind, &state.activity_session);
                next_navigation_step(config, &recognized, &targets)
            });
            match (reason, edge.flatten()) {
                (Some(reason), _) => {
                    drop(state);
                    return Ok(NavigationOutcome::Done(Box::new(
                        self.pause_activity(reason).await,
                    )));
                }
                (None, None) => {
                    drop(state);
                    return Ok(NavigationOutcome::Done(Box::new(
                        self.pause_activity("当前页面没有通往任务所需页面的跳转")
                            .await,
                    )));
                }
                (None, Some(edge)) => {
                    let delay = edge.click_delay.unwrap_or(config.click_delay);
                    let press = edge.press_duration.unwrap_or(config.press_duration);
                    let settings = &mut state.config.click_settings;
                    settings.delay_minimum_ms = delay.minimum_ms;
                    settings.delay_maximum_ms = delay.maximum_ms;
                    settings.press_minimum_ms = press.minimum_ms;
                    settings.press_maximum_ms = press.maximum_ms;
                    edge
                }
            }
        };
        if let Some((features, reason)) = config.navigation_gate(&edge.from, &edge.to)
            && !features_match(bytes, features, config.matching.threshold)?
        {
            return Ok(NavigationOutcome::Done(Box::new(
                self.pause_activity(reason).await,
            )));
        }
        // A page that requires stability also waits before its navigation jumps.
        if let PageRef::State(page) = edge.from
            && let Some(profile) = config
                .states
                .iter()
                .find(|profile| profile.state == page && profile.require_stable)
            && let Some(session) = self
                .wait_for_stable_frame(previous_wait.take(), bytes, profile, generation)
                .await?
        {
            return Ok(NavigationOutcome::Done(Box::new(session)));
        }
        let click = ClickRecord::Safe(SafeAction::Navigation(edge.to.clone()));
        let repeated = self
            .state
            .read()
            .await
            .activity_session
            .repeated_click(&click);
        if let Some(reason) = repeated {
            return Ok(NavigationOutcome::Done(Box::new(
                self.pause_activity(&reason).await,
            )));
        }
        let tapped = self.tap_activity_rect(edge.action, generation).await;
        let mut state = self.state.write().await;
        if !state.accepts_tap_result(&config_id, generation) {
            return Ok(NavigationOutcome::Done(Box::new(
                state.activity_session.clone(),
            )));
        }
        if let Err(error) = tapped {
            state.pause_and_cancel_input(&format!("页面跳转动作失败：{}", error.message));
            return Ok(NavigationOutcome::Done(Box::new(
                state.activity_session.clone(),
            )));
        }
        let now = self.activity_runtime.now();
        let steps = state
            .activity_session
            .navigation
            .as_ref()
            .map_or(0, |progress| progress.steps);
        state.activity_session.navigation = Some(NavigationProgress {
            from: edge.from,
            expected: edge.to.clone(),
            steps: steps + 1,
        });
        state.activity_session.status = TaskStatus::Navigating;
        state.activity_session.retry_count = 0;
        state.activity_session.record_click(click);
        state.tapped_since_resume = true;
        state.transition_tap_at = Some(now);
        let action = SafeAction::Navigation(edge.to);
        let runtime = &mut *state;
        runtime
            .activity_timeline
            .push(&runtime.activity_session, TimelineStep::Action)
            .action = Some(action);
        state.handled_popups = 0;
        state.activity_deadline = Some(now + Duration::from_secs(60));
        state
            .navigation_deadline
            .get_or_insert(now + Duration::from_secs(MAX_NAVIGATION_SECONDS));
        Ok(NavigationOutcome::Done(Box::new(
            state.activity_session.clone(),
        )))
    }

    pub async fn start_preview(
        &self,
        chunk: PreviewSink,
        frame: PreviewFrameSink,
        end: PreviewEndSink,
    ) -> Result<AppState, AppError> {
        diagnostics::step("preview_backend", async {
            let (adb, serial) = self.active_command_context().await?;
            let server = self.scrcpy_server_path.clone().ok_or_else(|| {
                AppError::new(
                    "SCRCPY_SERVER_INVALID",
                    "未找到内置 scrcpy-server",
                    "实时预览仅随 Windows 安装包提供；静态截图仍可使用",
                )
            })?;
            if self.bundled_adb_integrity == BundledAdbIntegrity::Verify {
                validate_scrcpy_server(&server)?;
            }
            self.ensure_bundled_server(&adb).await?;
            {
                let mut state = self.state.write().await;
                state.advance_frame_generation();
                state.last_frame = None;
                state.last_frame_bytes = None;
                state.ticket_gauge = None;
            }

            let state = self.state.clone();
            let session_serial = serial.clone();
            let session: PreviewSessionSink = Arc::new(move |width, height| {
                let state = state.clone();
                let serial = session_serial.clone();
                let frame = frame.clone();
                Box::pin(async move {
                    let mut guard = state.write().await;
                    if guard.active_device_serial.as_deref() != Some(serial.as_str()) {
                        return;
                    }
                    // A new capture surface invalidates pending clicks on the old one.
                    guard.advance_frame_generation();
                    let summary = FrameSummary {
                        width,
                        height,
                        device_serial: serial,
                        captured_at: epoch_millis(),
                    };
                    guard.last_frame = Some(summary.clone());
                    guard.last_frame_bytes = None;
                    guard.ticket_gauge = None;
                    drop(guard);
                    frame(summary);
                })
            });
            let launch = PreviewLaunch {
                adb_prefix: self.adb_args(&adb, &[]),
                adb,
                serial,
                server,
            };
            self.preview
                .start(
                    launch,
                    PreviewSinks {
                        chunk,
                        session,
                        end,
                    },
                )
                .await?;
            Ok(())
        })
        .await?;
        Ok(self.snapshot().await)
    }

    pub async fn stop_preview(&self) -> Result<AppState, AppError> {
        diagnostics::step("preview_backend", async {
            self.preview.stop().await;
            Ok(())
        })
        .await?;
        let mut state = self.state.write().await;
        state.advance_frame_generation();
        state.last_frame = None;
        state.last_frame_bytes = None;
        state.ticket_gauge = None;
        drop(state);
        Ok(self.snapshot().await)
    }

    pub async fn shutdown(&self) -> Result<(), AppError> {
        self.stop_activity().await;
        *self.input_closed.write().await = true;
        diagnostics::step("bundled_server_shutdown", async {
            self.preview.stop().await;
            let mut owned = self.bundled_server_owned.lock().await;
            if !*owned {
                return Ok(());
            }
            let Some(adb) = self.bundled_adb_path.as_deref() else {
                return Ok(());
            };
            if let Err(error) = self.verify_bundled_server_identity(adb).await {
                *owned = false;
                return Err(error);
            }

            let args = self.adb_args(adb, &["kill-server"]);
            let output = self.runner.run(adb, &args, ADB_TIMEOUT).await?;
            ensure_success(
                output.success,
                &output.stdout,
                &output.stderr,
                "ADB_SHUTDOWN_FAILED",
                "无法停止应用内置的 ADB 服务",
                "请关闭残留的 adb.exe 后再卸载或升级",
            )?;
            *owned = false;
            Ok(())
        })
        .await
    }

    async fn validate_adb(&self, path: &Path, source: AdbSource) -> Result<AdbCandidate, AppError> {
        log_adb_source(source);
        diagnostics::step("adb_validation", async {
            let bundled_distribution = if source == AdbSource::Bundled {
                let distribution = parse_bundled_adb_distribution()?;
                if self.bundled_adb_integrity == BundledAdbIntegrity::Verify {
                    validate_bundled_adb_files(path, &distribution)?;
                }
                Some(distribution)
            } else {
                None
            };

            if !path.is_file() {
                return Err(AppError::new(
                    "ADB_INVALID",
                    "所选路径不是 adb 可执行文件",
                    "请选择 MuMu、雷电或 Android Platform-Tools 中的 adb.exe",
                ));
            }

            let args = self.adb_args(path, &["version"]);
            let output = self.runner.run(path, &args, ADB_TIMEOUT).await?;
            ensure_success(
                output.success,
                &output.stdout,
                &output.stderr,
                "ADB_INVALID",
                "无法验证所选 ADB",
                "请选择可正常运行的 adb.exe",
            )?;
            let text = String::from_utf8_lossy(&output.stdout);
            let version = parse_adb_version(&text).ok_or_else(|| {
                AppError::new(
                    "ADB_INVALID",
                    "程序输出不符合 ADB 版本格式",
                    "请选择 Android Debug Bridge 可执行文件",
                )
            })?;
            if let Some(distribution) = bundled_distribution
                && version.split('-').next() != Some(distribution.version.as_str())
            {
                return Err(AppError::new(
                    "ADB_INVALID",
                    format!(
                        "应用内置 ADB 版本应为 {}，实际为 {version}",
                        distribution.version
                    ),
                    "请重新安装应用，或手动选择一个有效的外部 adb.exe",
                ));
            }

            Ok(AdbCandidate {
                path: path.to_string_lossy().into_owned(),
                source,
                version,
            })
        })
        .await
    }

    fn adb_args(&self, path: &Path, args: &[&str]) -> Vec<String> {
        let mut values = Vec::with_capacity(args.len() + 2);
        if self.is_bundled_adb(path) {
            values.push("-P".to_owned());
            values.push(self.bundled_server_port.to_string());
        }
        values.extend(strings(args));
        values
    }

    fn is_bundled_adb(&self, path: &Path) -> bool {
        self.bundled_adb_path
            .as_deref()
            .is_some_and(|bundled| same_path(bundled, path))
    }

    async fn ensure_bundled_server(&self, path: &Path) -> Result<(), AppError> {
        diagnostics::step("bundled_server", async {
            if !self.is_bundled_adb(path) {
                return Ok(());
            }

            let mut owned = self.bundled_server_owned.lock().await;
            if *owned {
                return Ok(());
            }

            if let Err(port_error) = ensure_bundled_server_port_available(self.bundled_server_port)
            {
                if self.verify_bundled_server_identity(path).await.is_ok() {
                    *owned = true;
                    return Ok(());
                }
                return Err(port_error);
            }

            let args = self.adb_args(path, &["start-server"]);
            let output = self.runner.run(path, &args, ADB_TIMEOUT).await?;
            ensure_success(
                output.success,
                &output.stdout,
                &output.stderr,
                "BUNDLED_ADB_START_FAILED",
                "无法启动应用内置的 ADB 服务",
                "请重试，或选择一个外部 adb.exe",
            )?;
            self.verify_bundled_server_identity(path).await?;
            *owned = true;
            Ok(())
        })
        .await
    }

    async fn verify_bundled_server_identity(&self, adb: &Path) -> Result<(), AppError> {
        let recovery = format!(
            "请关闭占用端口 {} 的程序后重试，或选择一个外部 adb.exe",
            self.bundled_server_port
        );
        let identity = self
            .server_probe
            .identity(self.bundled_server_port, ADB_TIMEOUT)
            .await
            .map_err(|error| {
                AppError::new(
                    "BUNDLED_ADB_SERVER_UNVERIFIED",
                    format!("无法确认应用内置 ADB 服务的身份：{}", error.message),
                    &recovery,
                )
            })?;
        let expected_version = parse_bundled_adb_distribution()?.version;
        if identity.version != expected_version {
            return Err(AppError::new(
                "BUNDLED_ADB_SERVER_UNVERIFIED",
                format!(
                    "端口 {} 上的 ADB 服务版本应为 {expected_version}，实际为 {}",
                    self.bundled_server_port, identity.version
                ),
                &recovery,
            ));
        }
        if !same_path(&identity.executable_absolute_path, adb) {
            return Err(AppError::new(
                "BUNDLED_ADB_SERVER_UNVERIFIED",
                format!(
                    "端口 {} 上的 ADB 服务不属于本应用",
                    self.bundled_server_port
                ),
                &recovery,
            ));
        }
        Ok(())
    }

    async fn selected_adb_path(&self) -> Result<PathBuf, AppError> {
        let state = self.state.read().await;
        if let Some(adb) = &state.selected_adb {
            log_adb_source(adb.source);
        }
        selected_path(&state)
    }

    async fn active_command_context(&self) -> Result<(PathBuf, String), AppError> {
        let state = self.state.read().await;
        if let Some(adb) = &state.selected_adb {
            log_adb_source(adb.source);
        }
        let adb = selected_path(&state)?;
        let serial = state.active_device_serial.clone().ok_or_else(|| {
            AppError::new(
                "DEVICE_NOT_FOUND",
                "尚未选择设备",
                "请刷新设备列表并选择在线设备",
            )
        })?;
        Ok((adb, serial))
    }

    async fn snapshot(&self) -> AppState {
        let state = self.state.read().await;
        let mut snapshot = snapshot_from(&state);
        drop(state);
        snapshot.preview_device_serial = self.preview.active_device_serial().await;
        snapshot
    }

    fn load_config(&self) -> Result<StoredConfig, AppError> {
        match fs::read(&self.config_path) {
            Ok(bytes) => serde_json::from_slice::<StoredConfig>(&bytes)
                .map(|mut config| {
                    config.activity_configs = config
                        .activity_configs
                        .into_iter()
                        .map(ActivityConfig::migrate)
                        .collect();
                    config
                })
                .map_err(|error| {
                    AppError::new(
                        "CONFIG_INVALID",
                        format!("应用配置无法读取：{error}"),
                        "请移除损坏的 config.json 后重新启动应用",
                    )
                }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(StoredConfig::default())
            }
            Err(error) => Err(AppError::new(
                "CONFIG_FAILED",
                format!("无法读取应用配置：{error}"),
                "请检查应用配置目录权限",
            )),
        }
    }

    fn save_config(&self, config: &StoredConfig) -> Result<(), AppError> {
        if let Some(parent) = self.config_path.parent() {
            fs::create_dir_all(parent).map_err(config_write_error)?;
        }
        let bytes = serde_json::to_vec_pretty(config).map_err(config_write_error)?;
        fs::write(&self.config_path, bytes).map_err(config_write_error)
    }
}

async fn query_adb_server_identity(
    port: u16,
    limit: Duration,
) -> Result<AdbServerIdentity, AppError> {
    timeout(limit, query_adb_server_identity_inner(port))
        .await
        .map_err(|_| {
            AppError::new(
                "BUNDLED_ADB_SERVER_UNVERIFIED",
                format!("读取端口 {port} 上的 ADB 服务状态超时"),
                "请关闭占用该端口的程序后重试，或选择一个外部 adb.exe",
            )
        })?
}

async fn query_adb_server_identity_inner(port: u16) -> Result<AdbServerIdentity, AppError> {
    use prost::Message;

    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|error| adb_server_protocol_error(port, error))?;
    let service = b"host:server-status";
    let request = format!("{:04x}", service.len());
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| adb_server_protocol_error(port, error))?;
    stream
        .write_all(service)
        .await
        .map_err(|error| adb_server_protocol_error(port, error))?;

    let mut status = [0_u8; 4];
    stream
        .read_exact(&mut status)
        .await
        .map_err(|error| adb_server_protocol_error(port, error))?;
    if &status != b"OKAY" && &status != b"FAIL" {
        return Err(AppError::new(
            "BUNDLED_ADB_SERVER_UNVERIFIED",
            format!("端口 {port} 返回了无效的 ADB 协议状态"),
            "请关闭占用该端口的程序后重试，或选择一个外部 adb.exe",
        ));
    }
    let payload_length = read_adb_protocol_length(&mut stream, port).await?;
    if payload_length > MAX_ADB_SERVER_STATUS_BYTES {
        return Err(AppError::new(
            "BUNDLED_ADB_SERVER_UNVERIFIED",
            format!("端口 {port} 返回的 ADB 服务状态数据过大"),
            "请关闭占用该端口的程序后重试，或选择一个外部 adb.exe",
        ));
    }
    let mut payload = vec![0_u8; payload_length];
    stream
        .read_exact(&mut payload)
        .await
        .map_err(|error| adb_server_protocol_error(port, error))?;
    if &status == b"FAIL" {
        return Err(AppError::new(
            "BUNDLED_ADB_SERVER_UNVERIFIED",
            format!(
                "端口 {port} 拒绝返回 ADB 服务状态：{}",
                String::from_utf8_lossy(&payload).trim()
            ),
            "请关闭占用该端口的程序后重试，或选择一个外部 adb.exe",
        ));
    }
    let server_status = AdbServerStatusProto::decode(payload.as_slice())
        .map_err(|error| adb_server_protocol_error(port, error))?;
    if server_status.version.is_empty() || server_status.executable_absolute_path.is_empty() {
        return Err(AppError::new(
            "BUNDLED_ADB_SERVER_UNVERIFIED",
            format!("端口 {port} 返回的 ADB 服务身份不完整"),
            "请关闭占用该端口的程序后重试，或选择一个外部 adb.exe",
        ));
    }
    Ok(AdbServerIdentity {
        version: server_status.version,
        executable_absolute_path: PathBuf::from(server_status.executable_absolute_path),
    })
}

async fn read_adb_protocol_length(stream: &mut TcpStream, port: u16) -> Result<usize, AppError> {
    let mut encoded = [0_u8; 4];
    stream
        .read_exact(&mut encoded)
        .await
        .map_err(|error| adb_server_protocol_error(port, error))?;
    let encoded =
        std::str::from_utf8(&encoded).map_err(|error| adb_server_protocol_error(port, error))?;
    usize::from_str_radix(encoded, 16).map_err(|error| adb_server_protocol_error(port, error))
}

fn adb_server_protocol_error(port: u16, error: impl std::fmt::Display) -> AppError {
    AppError::new(
        "BUNDLED_ADB_SERVER_UNVERIFIED",
        format!("无法读取端口 {port} 上的 ADB 服务状态：{error}"),
        "请关闭占用该端口的程序后重试，或选择一个外部 adb.exe",
    )
}

/// Chapter map actions that move the character; the next frame may still show the chapter map.
fn is_chapter_map_action(action: &SafeAction) -> bool {
    matches!(
        action,
        SafeAction::ExplorationTarget(_)
            | SafeAction::ExplorationMarker(_)
            | SafeAction::ExplorationChapterEnd
            | SafeAction::ExplorationLeave
    )
}

fn selected_path(state: &RuntimeState) -> Result<PathBuf, AppError> {
    state
        .selected_adb
        .as_ref()
        .map(|candidate| PathBuf::from(&candidate.path))
        .ok_or_else(|| {
            AppError::new(
                "ADB_NOT_FOUND",
                "尚未选择 ADB",
                "请选择检测到的 ADB，或手动定位 adb.exe",
            )
        })
}

fn snapshot_from(state: &RuntimeState) -> AppState {
    AppState {
        adb_candidates: state.adb_candidates.clone(),
        selected_adb: state.selected_adb.clone(),
        devices: state.devices.clone(),
        active_device_serial: state.active_device_serial.clone(),
        last_frame: state.last_frame.clone(),
        last_endpoint: state.config.last_endpoint.clone(),
        preview_device_serial: None,
        click_settings: state.config.click_settings,
        activity_configs: state.config.activity_configs.clone(),
        activity_session: state.activity_session.clone(),
        device_discovery_warnings: state.device_discovery_warnings.clone(),
        notification: notification_state_from(state),
    }
}

fn notification_state_from(state: &RuntimeState) -> NotificationState {
    NotificationState {
        settings: state.config.notification.clone(),
        has_password: state.notification_has_password,
        last_result: state.notification_last_result.clone(),
    }
}

fn find_activity_config<'a>(
    configs: &'a [ActivityConfig],
    id: &str,
) -> Result<&'a ActivityConfig, AppError> {
    configs.iter().find(|item| item.id == id).ok_or_else(|| {
        AppError::new(
            "ACTIVITY_CONFIG_NOT_FOUND",
            "找不到该活动配置",
            "请重新选择活动配置",
        )
    })
}

fn new_activity_config_id(configs: &[ActivityConfig]) -> String {
    loop {
        let value = rand::random::<u128>();
        let hex = format!("{value:032x}");
        let id = format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        );
        if configs.iter().all(|item| item.id != id) {
            return id;
        }
    }
}

/// Appends `suffix` to `name`, then a counter when that name is also taken.
fn unique_activity_config_name(configs: &[ActivityConfig], name: &str, suffix: &str) -> String {
    let taken = |candidate: &str| configs.iter().any(|item| item.name == candidate);
    let base = format!("{name}{suffix}");
    if !taken(&base) {
        return base;
    }
    (2..)
        .map(|index| format!("{base} {index}"))
        .find(|candidate| !taken(candidate))
        .expect("an unused name exists")
}

fn activity_export_error(error: impl std::fmt::Display) -> AppError {
    AppError::new(
        "ACTIVITY_EXPORT_FAILED",
        format!("无法导出活动配置：{error}"),
        "请选择可写入的位置后重试",
    )
}

fn config_write_error(error: impl std::fmt::Display) -> AppError {
    AppError::new(
        "CONFIG_FAILED",
        format!("无法保存应用配置：{error}"),
        "请检查应用配置目录是否可写",
    )
}

fn ensure_success(
    success: bool,
    stdout: &[u8],
    stderr: &[u8],
    code: &'static str,
    message: &'static str,
    recovery: &str,
) -> Result<(), AppError> {
    if success {
        return Ok(());
    }

    let detail = if stderr.is_empty() { stdout } else { stderr };
    let detail = String::from_utf8_lossy(detail);
    let detail = detail.trim();
    let message = if detail.is_empty() {
        message.to_owned()
    } else {
        format!(
            "{message}：{}",
            detail.chars().take(240).collect::<String>()
        )
    };
    Err(AppError::new(code, message, recovery))
}

fn ensure_connect_response(stdout: &[u8]) -> Result<(), AppError> {
    let response = String::from_utf8_lossy(stdout);
    let failed = response.lines().any(|line| {
        let line = line.trim().to_ascii_lowercase();
        line.starts_with("failed to connect") || line.starts_with("cannot connect")
    });
    if !failed {
        return Ok(());
    }

    Err(AppError::new(
        "DEVICE_CONNECT_FAILED",
        format!(
            "连接模拟器失败：{}",
            response.trim().chars().take(240).collect::<String>()
        ),
        "请检查 IP、端口和模拟器的 ADB 设置",
    ))
}

fn parse_endpoint(endpoint: &ConnectEndpoint) -> Result<String, AppError> {
    let ip = endpoint.host.trim().parse::<IpAddr>().map_err(|_| {
        AppError::new(
            "INVALID_ENDPOINT",
            "IP 地址格式无效",
            "请输入 IPv4 或 IPv6 地址，例如 127.0.0.1",
        )
    })?;
    if endpoint.port == 0 {
        return Err(AppError::new(
            "INVALID_ENDPOINT",
            "端口必须大于 0",
            "请输入 1 到 65535 之间的端口",
        ));
    }
    Ok(SocketAddr::new(ip, endpoint.port).to_string())
}

fn validate_png(bytes: &[u8]) -> Result<(u32, u32), AppError> {
    if bytes.len() < 24 || &bytes[..8] != PNG_SIGNATURE || &bytes[12..16] != b"IHDR" {
        return Err(AppError::new(
            "INVALID_FRAME",
            "ADB 返回的截图不是有效 PNG",
            "请确认模拟器已启动并解锁，然后重试截图",
        ));
    }

    let width = u32::from_be_bytes(bytes[16..20].try_into().expect("checked PNG header length"));
    let height = u32::from_be_bytes(bytes[20..24].try_into().expect("checked PNG header length"));
    if width == 0 || height == 0 {
        return Err(AppError::new(
            "INVALID_FRAME",
            "截图尺寸无效",
            "请确认模拟器画面可正常显示",
        ));
    }
    Ok((width, height))
}

/// A frame is near-black when fewer than one pixel in a thousand has any channel
/// above this level. Dark scenes keep lit UI text, icons and tinted backgrounds.
const BLACK_FRAME_CHANNEL_MAX: u8 = 16;

fn ensure_visible_frame(bytes: &[u8]) -> Result<(), AppError> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|_| {
            AppError::new(
                "INVALID_FRAME",
                "ADB 返回的截图无法解码",
                "请确认模拟器已启动并解锁，然后重试截图",
            )
        })?
        .into_rgb8();
    let total = u64::from(image.width()) * u64::from(image.height());
    let required = total.div_ceil(1000) as usize;
    let lit = image
        .pixels()
        .filter(|pixel| {
            pixel
                .0
                .iter()
                .any(|&channel| channel > BLACK_FRAME_CHANNEL_MAX)
        })
        .take(required)
        .count();
    if lit < required {
        return Err(AppError::new(
            "FRAME_BLACK",
            "截图画面全黑",
            "请确认模拟器已完成启动、游戏在前台且未最小化，然后重试截图",
        ));
    }
    Ok(())
}

fn parse_adb_version(output: &str) -> Option<String> {
    output
        .lines()
        .find_map(|line| line.trim().strip_prefix("Version ").map(str::to_owned))
        .or_else(|| {
            output.lines().find_map(|line| {
                line.trim()
                    .strip_prefix("Android Debug Bridge version ")
                    .map(str::to_owned)
            })
        })
}

fn parse_devices(output: &str) -> Vec<DeviceSummary> {
    output
        .lines()
        .skip_while(|line| !line.starts_with("List of devices attached"))
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let serial = fields.next()?;
            let raw_status = fields.next()?;
            let status = match raw_status {
                "device" => DeviceStatus::Online,
                "offline" => DeviceStatus::Offline,
                "unauthorized" => DeviceStatus::Unauthorized,
                _ => DeviceStatus::Unknown,
            };
            let mut model = None;
            let mut transport = None;

            for field in fields {
                if let Some(value) = field.strip_prefix("model:") {
                    model = Some(value.replace('_', " "));
                } else if let Some(value) = field.strip_prefix("transport_id:") {
                    transport = Some(value.to_owned());
                }
            }

            Some(DeviceSummary {
                serial: serial.to_owned(),
                display_name: model
                    .as_ref()
                    .map(|model| format!("{model} · {serial}"))
                    .unwrap_or_else(|| serial.to_owned()),
                model,
                status,
                transport,
            })
        })
        .collect()
}

fn enrich_devices(
    devices: Vec<DeviceSummary>,
    discovered_mumu: &[DiscoveredMuMuInstance],
) -> Vec<DeviceSummary> {
    let names: std::collections::HashMap<_, _> = discovered_mumu
        .iter()
        .map(|instance| {
            (
                format!("127.0.0.1:{}", instance.port),
                instance.display_name.as_deref(),
            )
        })
        .collect();
    let mut seen = HashSet::new();
    let mut devices: Vec<_> = devices
        .into_iter()
        .filter(|device| seen.insert(device.serial.clone()))
        .map(|mut device| {
            if let Some(name) = names.get(&device.serial) {
                device.display_name = name
                    .filter(|name| !name.trim().is_empty())
                    .map(|name| (*name).to_owned())
                    .unwrap_or_else(|| format!("MuMu · {}", device.serial));
            }
            device
        })
        .collect();

    // Instances may share a name (e.g. MuMu's default); the serial keeps each option distinguishable.
    let mut name_counts = std::collections::HashMap::new();
    for device in &devices {
        *name_counts.entry(device.display_name.clone()).or_insert(0) += 1;
    }
    for device in &mut devices {
        if name_counts[&device.display_name] > 1 && !device.display_name.contains(&device.serial) {
            device.display_name = format!("{} · {}", device.display_name, device.serial);
        }
    }
    devices
}

fn is_emulator_console_serial(serial: &str) -> bool {
    serial.starts_with("emulator-")
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn ensure_bundled_server_port_available(port: u16) -> Result<(), AppError> {
    TcpListener::bind(("127.0.0.1", port))
        .map(drop)
        .map_err(|error| {
            AppError::new(
                "BUNDLED_ADB_PORT_UNAVAILABLE",
                format!("应用内置 ADB 的专用端口 {port} 不可用：{error}"),
                "请关闭占用该端口的程序后重试，或选择一个外部 adb.exe",
            )
        })
}

fn parse_bundled_adb_distribution() -> Result<BundledAdbDistribution, AppError> {
    serde_json::from_str(BUNDLED_ADB_DISTRIBUTION_JSON).map_err(|error| {
        AppError::new(
            "ADB_INVALID",
            format!("无法读取内置 ADB 的分发清单：{error}"),
            "请重新安装应用，或手动选择一个有效的外部 adb.exe",
        )
    })
}

fn validate_bundled_adb_files(
    adb_path: &Path,
    distribution: &BundledAdbDistribution,
) -> Result<(), AppError> {
    let directory = adb_path.parent().ok_or_else(|| {
        AppError::new(
            "ADB_INVALID",
            "内置 ADB 路径缺少安装目录",
            "请重新安装应用，或手动选择一个有效的外部 adb.exe",
        )
    })?;

    for file in &distribution.files {
        let path = directory.join(&file.name);
        let bytes = fs::read(&path).map_err(|error| {
            AppError::new(
                "ADB_INVALID",
                format!("无法读取内置 ADB 文件 {}：{error}", file.name),
                "请重新安装应用，或手动选择一个有效的外部 adb.exe",
            )
        })?;
        let actual_sha256 = format!("{:x}", Sha256::digest(bytes));
        if actual_sha256 != file.sha256 {
            return Err(AppError::new(
                "ADB_INVALID",
                format!("内置 ADB 文件 {} 校验失败", file.name),
                "请重新安装应用，或手动选择一个有效的外部 adb.exe",
            ));
        }
    }

    Ok(())
}

fn find_candidate(candidates: &[AdbCandidate], path: &Path) -> Option<AdbCandidate> {
    candidates
        .iter()
        .find(|candidate| same_path(Path::new(&candidate.path), path))
        .cloned()
}

fn select_initial_adb(candidates: &[AdbCandidate], saved: Option<&Path>) -> Option<AdbCandidate> {
    saved
        .and_then(|path| find_candidate(candidates, path))
        .or_else(|| {
            candidates
                .iter()
                .find(|candidate| candidate.source == AdbSource::Bundled)
                .cloned()
        })
        .or_else(|| (candidates.len() == 1).then(|| candidates[0].clone()))
}

fn same_path(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

fn discover_adb_paths(
    saved: Option<&Path>,
    bundled_adb_path: Option<&Path>,
) -> Vec<(PathBuf, AdbSource)> {
    let mut candidates = Vec::new();
    if let Some(path) = bundled_adb_path {
        candidates.push((path.to_path_buf(), AdbSource::Bundled));
    }
    if let Some(path) = saved {
        candidates.push((path.to_path_buf(), AdbSource::Saved));
    }
    if let Some(path) = find_on_path() {
        candidates.push((path, AdbSource::Path));
    }
    candidates.extend(platform_adb_paths());

    let mut seen = HashSet::new();
    candidates.retain(|(path, _)| {
        seen.insert(path.canonicalize().unwrap_or_else(|_| path.clone()))
            && (path.is_file() || bundled_adb_path.is_some_and(|bundled| same_path(bundled, path)))
    });
    candidates
}

fn find_on_path() -> Option<PathBuf> {
    let executable = if cfg!(windows) { "adb.exe" } else { "adb" };
    env::var_os("PATH").and_then(|paths| {
        env::split_paths(&paths)
            .map(|directory| directory.join(executable))
            .find(|path| path.is_file())
    })
}

#[cfg(target_os = "windows")]
fn platform_adb_paths() -> Vec<(PathBuf, AdbSource)> {
    const KNOWN: &[(&str, AdbSource)] = &[
        (
            r"Program Files\Netease\MuMuPlayer-12.0\shell\adb.exe",
            AdbSource::MuMu12,
        ),
        (
            r"Program Files\Netease\MuMuPlayerGlobal-12.0\shell\adb.exe",
            AdbSource::MuMu12,
        ),
        (
            r"Program Files\NetEase\MuMuPlayer-12.0\shell\adb.exe",
            AdbSource::MuMu12,
        ),
        (
            r"Program Files\leidian\LDPlayer9\adb.exe",
            AdbSource::LdPlayer9,
        ),
        (
            r"Program Files\ChangZhi\LDPlayer\adb.exe",
            AdbSource::LdPlayer9,
        ),
        (r"LDPlayer\LDPlayer9\adb.exe", AdbSource::LdPlayer9),
    ];

    ('C'..='Z')
        .flat_map(|drive| {
            KNOWN.iter().map(move |(relative, source)| {
                (PathBuf::from(format!("{drive}:\\{relative}")), *source)
            })
        })
        .collect()
}

#[cfg(not(target_os = "windows"))]
fn platform_adb_paths() -> Vec<(PathBuf, AdbSource)> {
    Vec::new()
}

fn epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        net::TcpListener,
        path::{Path, PathBuf},
        sync::{
            Arc,
            atomic::{AtomicU64, AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use async_trait::async_trait;
    use image::{DynamicImage, ImageBuffer, ImageFormat, Rgb};
    use std::io::Cursor;
    use tokio::sync::Mutex;

    #[cfg(target_os = "windows")]
    use super::ProcessRunner;
    use super::{
        ActivityRuntime, AdbCandidate, AdbServerIdentity, AdbServerProbe, AdbServerStatusProto,
        AdbSource, AppError, BundledAdbDistribution, BundledAdbFile, CHAPTER_MAP_RETRY_AFTER,
        CommandOutput, CommandRunner, ConnectEndpoint, DeviceManager, DeviceStatus, DeviceSummary,
        DiscoveredMuMuInstance, LocalEmulatorDiscovery, MuMuDiscovery, Point, TRANSITION_GRACE,
        enrich_devices, ensure_bundled_server_port_available, ensure_success, ensure_visible_frame,
        parse_devices, parse_endpoint, query_adb_server_identity, select_initial_adb, strings,
        validate_bundled_adb_files, validate_png,
    };
    use crate::activity::{
        ActivityConfig, ActivityKind, ActivitySession, ClickRecord, ExplorationConfig,
        ExplorationTarget, FeatureAction, FrameSpec, KnownPopup, LoopPhase, NavigationEdge,
        NavigationPage, Orientation, PageRef, PageState, PopupScope, RealmRaidConfig,
        RealmRaidOpponent, RealmRaidPauseCondition, Rect, SafeAction, StateProfile, TargetMarker,
        TaskStatus, TicketGaugeConfig, TicketGaugeSource, TicketUnknownReason, TicketVerdict,
        TimingRange, extract_feature,
    };
    use crate::preview::{PreviewBackend, PreviewLaunch, PreviewSessionHandle, PreviewSinks};
    use crate::timeline::TimelineStep;

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn command_runner_does_not_create_a_console_window() {
        let output = ProcessRunner
            .run(
                &std::env::current_exe().unwrap(),
                &[
                    "--ignored".to_owned(),
                    "--exact".to_owned(),
                    "process::tests::console_window_probe".to_owned(),
                    "--nocapture".to_owned(),
                ],
                Duration::from_secs(5),
            )
            .await
            .unwrap();

        assert!(
            output.success,
            "console probe failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    struct FakeRunner {
        capture_reply: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
        swipe_reply: Mutex<()>,
        outputs: Mutex<VecDeque<Result<CommandOutput, AppError>>>,
        calls: Mutex<Vec<Vec<String>>>,
    }

    struct FakeActivityRuntime {
        base: tokio::time::Instant,
        elapsed_ms: AtomicU64,
        seed: u64,
        sleeps: std::sync::Mutex<Vec<Duration>>,
    }

    impl FakeActivityRuntime {
        fn new(seed: u64) -> Self {
            Self {
                base: tokio::time::Instant::now(),
                elapsed_ms: AtomicU64::new(0),
                seed,
                sleeps: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn advance(&self, duration: Duration) {
            self.elapsed_ms.fetch_add(
                u64::try_from(duration.as_millis()).expect("test duration fits u64"),
                Ordering::SeqCst,
            );
        }

        fn sleeps(&self) -> Vec<Duration> {
            self.sleeps.lock().expect("fake clock lock").clone()
        }
    }

    #[async_trait]
    impl ActivityRuntime for FakeActivityRuntime {
        fn now(&self) -> tokio::time::Instant {
            self.base + Duration::from_millis(self.elapsed_ms.load(Ordering::SeqCst))
        }

        fn random_seed(&self) -> u64 {
            self.seed
        }

        async fn sleep(&self, duration: Duration) {
            self.sleeps.lock().expect("fake clock lock").push(duration);
            self.advance(duration);
        }
    }

    struct FakePreviewBackend {
        calls: Mutex<Vec<PreviewLaunch>>,
        sinks: Mutex<Option<PreviewSinks>>,
        stop_count: Arc<AtomicUsize>,
    }

    impl FakePreviewBackend {
        fn new(stop_count: Arc<AtomicUsize>) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                sinks: Mutex::new(None),
                stop_count,
            }
        }
    }

    struct FakePreviewSession {
        stop_count: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl PreviewSessionHandle for FakePreviewSession {
        async fn stop(self: Box<Self>) {
            self.stop_count.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[async_trait]
    impl PreviewBackend for FakePreviewBackend {
        async fn start(
            &self,
            launch: PreviewLaunch,
            sinks: PreviewSinks,
            _live: Arc<std::sync::atomic::AtomicBool>,
        ) -> Result<Box<dyn PreviewSessionHandle>, AppError> {
            self.calls.lock().await.push(launch);
            *self.sinks.lock().await = Some(sinks);
            Ok(Box::new(FakePreviewSession {
                stop_count: self.stop_count.clone(),
            }))
        }
    }

    impl FakeRunner {
        fn with_outputs(outputs: Vec<CommandOutput>) -> Self {
            Self::with_results(outputs.into_iter().map(Ok).collect())
        }

        fn with_results(outputs: Vec<Result<CommandOutput, AppError>>) -> Self {
            Self {
                capture_reply: Mutex::new(None),
                swipe_reply: Mutex::new(()),
                outputs: Mutex::new(outputs.into()),
                calls: Mutex::new(Vec::new()),
            }
        }

        async fn calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().await.clone()
        }
    }

    struct FakeServerProbe {
        identities: Mutex<VecDeque<Result<AdbServerIdentity, AppError>>>,
        ports: Mutex<Vec<u16>>,
    }

    struct FakeEmulatorDiscovery {
        result: Result<Vec<DiscoveredMuMuInstance>, String>,
    }

    #[async_trait]
    impl LocalEmulatorDiscovery for FakeEmulatorDiscovery {
        async fn discover_mumu_instances(&self) -> Result<MuMuDiscovery, String> {
            self.result.clone().map(|instances| MuMuDiscovery {
                instances,
                warnings: Vec::new(),
            })
        }
    }

    impl FakeServerProbe {
        fn with_identities(identities: Vec<AdbServerIdentity>) -> Self {
            Self {
                identities: Mutex::new(identities.into_iter().map(Ok).collect()),
                ports: Mutex::new(Vec::new()),
            }
        }

        fn empty() -> Self {
            Self::with_identities(Vec::new())
        }

        async fn ports(&self) -> Vec<u16> {
            self.ports.lock().await.clone()
        }
    }

    #[async_trait]
    impl AdbServerProbe for FakeServerProbe {
        async fn identity(
            &self,
            port: u16,
            _limit: Duration,
        ) -> Result<AdbServerIdentity, AppError> {
            self.ports.lock().await.push(port);
            self.identities
                .lock()
                .await
                .pop_front()
                .expect("queued server identity")
        }
    }

    #[async_trait]
    impl CommandRunner for FakeRunner {
        async fn run(
            &self,
            _program: &Path,
            args: &[String],
            _timeout: Duration,
        ) -> Result<CommandOutput, AppError> {
            self.calls.lock().await.push(args.to_vec());
            if args.iter().any(|arg| arg == "swipe") {
                drop(self.swipe_reply.lock().await);
            }
            let output = self
                .outputs
                .lock()
                .await
                .pop_front()
                .expect("queued output");
            if args.iter().any(|arg| arg == "screencap") {
                let reply = self.capture_reply.lock().await.take();
                if let Some(reply) = reply {
                    reply.await.unwrap();
                }
            }
            output
        }
    }

    fn success(stdout: &str) -> CommandOutput {
        CommandOutput {
            success: true,
            stdout: stdout.as_bytes().to_vec(),
            stderr: Vec::new(),
        }
    }

    fn success_bytes(stdout: &[u8]) -> CommandOutput {
        CommandOutput {
            success: true,
            stdout: stdout.to_vec(),
            stderr: Vec::new(),
        }
    }

    fn solid_png(color: [u8; 3]) -> Vec<u8> {
        sized_png(16, 16, color)
    }

    fn sized_png(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
        encode_png(ImageBuffer::from_pixel(width, height, Rgb(color)))
    }

    fn encode_png(buffer: ImageBuffer<Rgb<u8>, Vec<u8>>) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(buffer)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    /// A 1280×720 night scene: almost all near-black, with `lit` bright pixels of UI text.
    fn dark_scene_png(lit: u32) -> Vec<u8> {
        let mut buffer = ImageBuffer::from_pixel(1280, 720, Rgb([6, 6, 8]));
        for index in 0..lit {
            buffer.put_pixel(index % 1280, index / 1280, Rgb([230, 220, 180]));
        }
        encode_png(buffer)
    }

    fn activity_config(pages: &[(PageState, Vec<u8>)]) -> ActivityConfig {
        let mut config = ActivityConfig::example_for_test();
        config.frame = FrameSpec {
            width: 16,
            height: 16,
            orientation: Orientation::Landscape,
        };
        config.click_delay = TimingRange {
            minimum_ms: 0,
            maximum_ms: 0,
        };
        config.press_duration = TimingRange {
            minimum_ms: 1,
            maximum_ms: 1,
        };
        for profile in &mut config.states {
            let png = &pages
                .iter()
                .find(|(state, _)| *state == profile.state)
                .unwrap()
                .1;
            profile.features = vec![
                extract_feature(
                    png,
                    Rect {
                        left: 0,
                        top: 0,
                        width: 16,
                        height: 16,
                    },
                )
                .unwrap(),
            ];
            profile.action = (profile.state != PageState::Battling).then_some(Rect {
                left: 1,
                top: 1,
                width: 14,
                height: 14,
            });
        }
        config
    }

    fn realm_raid_config(pages: &[(PageState, Vec<u8>)]) -> ActivityConfig {
        let mut config = ActivityConfig::example_for_test();
        config.kind = ActivityKind::RealmRaid;
        config.frame = FrameSpec {
            width: 16,
            height: 16,
            orientation: Orientation::Landscape,
        };
        config.click_delay = TimingRange {
            minimum_ms: 0,
            maximum_ms: 0,
        };
        config.press_duration = TimingRange {
            minimum_ms: 1,
            maximum_ms: 1,
        };
        config.states = pages
            .iter()
            .enumerate()
            .map(|(index, (state, png))| StateProfile {
                state: *state,
                features: vec![
                    extract_feature(
                        png,
                        Rect {
                            left: 0,
                            top: 0,
                            width: 16,
                            height: 16,
                        },
                    )
                    .unwrap(),
                ],
                action: (*state != PageState::Battling && *state != PageState::Challenge)
                    .then_some(Rect {
                        left: index as u32 + 1,
                        top: 1,
                        width: 1,
                        height: 1,
                    }),
                click_delay: None,
                press_duration: None,
                require_stable: false,
            })
            .collect();
        config.realm_raid = Some(RealmRaidConfig {
            opponents: (0..9)
                .map(|index| RealmRaidOpponent {
                    available_features: config
                        .states
                        .iter()
                        .find(|profile| profile.state == PageState::Challenge)
                        .unwrap()
                        .features
                        .clone(),
                    action: Rect {
                        left: index + 1,
                        top: 2,
                        width: 1,
                        height: 1,
                    },
                    detail: Some(FeatureAction {
                        features: vec![
                            config
                                .states
                                .iter()
                                .find(|profile| profile.state == PageState::Opponent)
                                .unwrap()
                                .features[0]
                                .clone();
                            2
                        ],
                        action: Some(Rect {
                            left: index + 1,
                            top: 4,
                            width: 1,
                            height: 1,
                        }),
                    }),
                })
                .collect(),
            refresh: FeatureAction {
                features: config
                    .states
                    .iter()
                    .find(|profile| profile.state == PageState::Challenge)
                    .unwrap()
                    .features
                    .clone(),
                action: Some(Rect {
                    left: 12,
                    top: 12,
                    width: 1,
                    height: 1,
                }),
            },
            progress_rewards: [
                PageState::ActivityEntry,
                PageState::StageEntry,
                PageState::Reward,
            ]
            .into_iter()
            .enumerate()
            .map(|(index, state)| FeatureAction {
                features: config
                    .states
                    .iter()
                    .find(|profile| profile.state == state)
                    .unwrap()
                    .features
                    .clone(),
                action: Some(Rect {
                    left: index as u32 + 1,
                    top: 10,
                    width: 1,
                    height: 1,
                }),
            })
            .collect(),
            failure_limit: 3,
            pause_conditions: vec![],
        });
        config
    }

    fn exploration_pages() -> Vec<(PageState, Vec<u8>)> {
        vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::ChapterEntry, solid_png([10, 10, 240])),
            (PageState::ChapterMap, solid_png([240, 120, 10])),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
        ]
    }

    /// Hard exploration config whose gates and both target slots match their own pages.
    fn exploration_config(pages: &[(PageState, Vec<u8>)]) -> ActivityConfig {
        let mut config = ActivityConfig::example_for_test();
        config.kind = ActivityKind::HardExploration;
        config.frame = FrameSpec {
            width: 16,
            height: 16,
            orientation: Orientation::Landscape,
        };
        config.click_delay = TimingRange {
            minimum_ms: 0,
            maximum_ms: 0,
        };
        config.press_duration = TimingRange {
            minimum_ms: 1,
            maximum_ms: 1,
        };
        config.states = pages
            .iter()
            .enumerate()
            .map(|(index, (state, png))| StateProfile {
                state: *state,
                features: vec![
                    extract_feature(
                        png,
                        Rect {
                            left: 0,
                            top: 0,
                            width: 16,
                            height: 16,
                        },
                    )
                    .unwrap(),
                ],
                action: (!matches!(state, PageState::Battling | PageState::ChapterMap)).then_some(
                    Rect {
                        left: index as u32 + 1,
                        top: 1,
                        width: 1,
                        height: 1,
                    },
                ),
                click_delay: None,
                press_duration: None,
                require_stable: false,
            })
            .collect();
        let features = |state: PageState| {
            config
                .states
                .iter()
                .find(|profile| profile.state == state)
                .unwrap()
                .features
                .clone()
        };
        config.exploration = Some(ExplorationConfig {
            chapter_entry: features(PageState::StageEntry),
            chapter_requirements: [
                features(PageState::ChapterEntry),
                features(PageState::ChapterEntry),
            ]
            .concat(),
            targets: (0..2)
                .map(|index| ExplorationTarget {
                    features: vec![
                        extract_feature(
                            &pages
                                .iter()
                                .find(|(state, _)| *state == PageState::ChapterMap)
                                .unwrap()
                                .1,
                            Rect {
                                left: index * 8,
                                top: 0,
                                width: 8,
                                height: 16,
                            },
                        )
                        .unwrap(),
                    ],
                    action: Rect {
                        left: 10 + index * 2,
                        top: 8,
                        width: 1,
                        height: 1,
                    },
                })
                .collect(),
            pause_conditions: vec![],
            markers: vec![],
            search_area: None,
            chapter_end: None,
            failure_limit: 3,
        });
        config
    }

    fn swipes(calls: &[Vec<String>]) -> Vec<Vec<String>> {
        calls
            .iter()
            .filter(|args| args.iter().any(|arg| arg == "swipe"))
            .cloned()
            .collect()
    }

    fn bundled_server_identity(adb_path: &Path) -> AdbServerIdentity {
        AdbServerIdentity {
            version: "37.0.1".to_owned(),
            executable_absolute_path: adb_path.to_owned(),
        }
    }

    #[tokio::test]
    async fn reads_server_identity_directly_from_the_adb_smart_socket() {
        use prost::Message;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let expected_path = PathBuf::from(r"C:\Program Files\OnmyojiSupportTools\adb\adb.exe");
        let payload = AdbServerStatusProto {
            version: "37.0.1".to_owned(),
            build: "14129643".to_owned(),
            executable_absolute_path: expected_path.to_string_lossy().into_owned(),
        }
        .encode_to_vec();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut length = [0_u8; 4];
            stream.read_exact(&mut length).await.unwrap();
            let length = usize::from_str_radix(std::str::from_utf8(&length).unwrap(), 16).unwrap();
            let mut request = vec![0_u8; length];
            stream.read_exact(&mut request).await.unwrap();
            assert_eq!(request, b"host:server-status");
            stream.write_all(b"OKAY").await.unwrap();
            stream
                .write_all(format!("{:04x}", payload.len()).as_bytes())
                .await
                .unwrap();
            stream.write_all(&payload).await.unwrap();
        });

        let identity = query_adb_server_identity(port, Duration::from_secs(1))
            .await
            .unwrap();

        assert_eq!(identity.version, "37.0.1");
        assert_eq!(identity.executable_absolute_path, expected_path);
        server.await.unwrap();
    }

    #[test]
    fn parses_devices_with_online_and_unavailable_states() {
        let output = "List of devices attached\n127.0.0.1:16384 device product:MuMu model:MuMu_12 transport_id:1\nemulator-5554 offline transport_id:2\nusb-device unauthorized usb:1-2 transport_id:3\n";

        let devices = parse_devices(output);

        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0].serial, "127.0.0.1:16384");
        assert_eq!(devices[0].model.as_deref(), Some("MuMu 12"));
        assert_eq!(devices[0].display_name, "MuMu 12 · 127.0.0.1:16384");
        assert_eq!(devices[0].status.as_str(), "online");
        assert_eq!(devices[1].status.as_str(), "offline");
        assert_eq!(devices[2].status.as_str(), "unauthorized");
    }

    #[test]
    fn device_enrichment_deduplicates_entries_and_applies_mumu_names_without_hiding_diagnostics() {
        let devices = vec![
            DeviceSummary {
                serial: "127.0.0.1:16384".to_owned(),
                display_name: "HBP AL00 · 127.0.0.1:16384".to_owned(),
                model: Some("HBP AL00".to_owned()),
                status: DeviceStatus::Online,
                transport: Some("1".to_owned()),
            },
            DeviceSummary {
                serial: "127.0.0.1:16384".to_owned(),
                display_name: "duplicate".to_owned(),
                model: Some("HBP AL00".to_owned()),
                status: DeviceStatus::Online,
                transport: Some("2".to_owned()),
            },
            DeviceSummary {
                serial: "127.0.0.1:16416".to_owned(),
                display_name: "LGE AN10 · 127.0.0.1:16416".to_owned(),
                model: Some("HBP AL00".to_owned()),
                status: DeviceStatus::Online,
                transport: Some("3".to_owned()),
            },
            DeviceSummary {
                serial: "127.0.0.1:24576".to_owned(),
                display_name: "127.0.0.1:24576".to_owned(),
                model: None,
                status: DeviceStatus::Offline,
                transport: Some("4".to_owned()),
            },
        ];
        let instances = vec![
            DiscoveredMuMuInstance::new(16384, Some("MuMu安卓设备".to_owned())),
            DiscoveredMuMuInstance::new(16416, None),
        ];

        let enriched = enrich_devices(devices, &instances);

        assert_eq!(enriched.len(), 3);
        assert_eq!(enriched[0].display_name, "MuMu安卓设备");
        assert_eq!(enriched[1].display_name, "MuMu · 127.0.0.1:16416");
        assert_eq!(enriched[2].status, DeviceStatus::Offline);
    }

    #[test]
    fn device_enrichment_appends_serials_when_instance_names_collide() {
        let device = |serial: &str| DeviceSummary {
            serial: serial.to_owned(),
            display_name: format!("LGE AN10 · {serial}"),
            model: Some("LGE AN10".to_owned()),
            status: DeviceStatus::Online,
            transport: None,
        };
        let devices = vec![
            device("127.0.0.1:16384"),
            device("127.0.0.1:16416"),
            device("127.0.0.1:16448"),
        ];
        let instances = vec![
            DiscoveredMuMuInstance::new(16384, Some("MuMu安卓设备".to_owned())),
            DiscoveredMuMuInstance::new(16416, Some("MuMu安卓设备".to_owned())),
            DiscoveredMuMuInstance::new(16448, Some("猫猫火鸡面01".to_owned())),
        ];

        let enriched = enrich_devices(devices, &instances);

        assert_eq!(enriched[0].display_name, "MuMu安卓设备 · 127.0.0.1:16384");
        assert_eq!(enriched[1].display_name, "MuMu安卓设备 · 127.0.0.1:16416");
        assert_eq!(enriched[2].display_name, "猫猫火鸡面01");
    }

    #[test]
    fn accepts_ip_endpoints_and_rejects_command_text() {
        let endpoint = ConnectEndpoint {
            host: "127.0.0.1".to_owned(),
            port: 16384,
        };
        assert_eq!(parse_endpoint(&endpoint).unwrap(), "127.0.0.1:16384");

        let invalid = ConnectEndpoint {
            host: "127.0.0.1 && calc.exe".to_owned(),
            port: 16384,
        };
        assert_eq!(
            parse_endpoint(&invalid).unwrap_err().code,
            "INVALID_ENDPOINT"
        );
    }

    #[test]
    fn reads_dimensions_from_a_png_header() {
        let png = [
            0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0,
            0, 5, 0, 0, 0, 2, 208,
        ];

        assert_eq!(validate_png(&png).unwrap(), (1280, 720));
        assert_eq!(
            validate_png(b"not a png").unwrap_err().code,
            "INVALID_FRAME"
        );
    }

    #[test]
    fn maps_process_failures_to_a_stable_recoverable_error() {
        let error = ensure_success(
            false,
            b"",
            b"device offline",
            "DEVICE_LIST_FAILED",
            "无法读取设备列表",
            "请刷新设备",
        )
        .unwrap_err();

        assert_eq!(error.code, "DEVICE_LIST_FAILED");
        assert!(error.message.contains("device offline"));
        assert_eq!(error.recovery.as_deref(), Some("请刷新设备"));
    }

    #[test]
    fn selects_a_saved_then_bundled_then_only_adb_candidate() {
        let first = AdbCandidate {
            path: "first-adb.exe".to_owned(),
            source: AdbSource::Manual,
            version: "35.0.1".to_owned(),
        };
        let second = AdbCandidate {
            path: "second-adb.exe".to_owned(),
            source: AdbSource::Path,
            version: "35.0.2".to_owned(),
        };
        let bundled = AdbCandidate {
            path: "bundled-adb.exe".to_owned(),
            source: AdbSource::Bundled,
            version: "37.0.1".to_owned(),
        };

        assert_eq!(
            select_initial_adb(std::slice::from_ref(&first), None)
                .unwrap()
                .path,
            first.path
        );
        assert!(select_initial_adb(&[first.clone(), second.clone()], None).is_none());
        assert_eq!(
            select_initial_adb(&[first.clone(), bundled.clone(), second.clone()], None)
                .unwrap()
                .path,
            bundled.path
        );
        assert_eq!(
            select_initial_adb(
                &[first, bundled, second.clone()],
                Some(Path::new("second-adb.exe")),
            )
            .unwrap()
            .path,
            second.path
        );
    }

    #[test]
    fn refuses_to_claim_a_bundled_adb_port_that_another_process_owns() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();

        let error = ensure_bundled_server_port_available(port).unwrap_err();

        assert_eq!(error.code, "BUNDLED_ADB_PORT_UNAVAILABLE");
    }

    #[test]
    fn rejects_a_tampered_bundled_adb_file_at_runtime() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, b"tampered").unwrap();
        let distribution = BundledAdbDistribution {
            version: "37.0.1".to_owned(),
            files: vec![BundledAdbFile {
                name: "adb.exe".to_owned(),
                sha256: "0000000000000000000000000000000000000000000000000000000000000000"
                    .to_owned(),
            }],
        };

        let error = validate_bundled_adb_files(&adb_path, &distribution).unwrap_err();

        assert_eq!(error.code, "ADB_INVALID");
        assert!(error.message.contains("校验失败"));
    }

    #[tokio::test]
    async fn rejects_an_invalid_adb_path_without_starting_a_process() {
        let directory = tempfile::tempdir().unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(Vec::new()));
        let manager =
            DeviceManager::with_runner(directory.path().join("config.json"), runner.clone());

        let error = manager
            .set_adb_path(directory.path().join("missing-adb.exe"))
            .await
            .unwrap_err();

        assert_eq!(error.code, "ADB_INVALID");
        assert!(runner.calls().await.is_empty());
    }

    #[tokio::test]
    async fn reports_a_missing_bundled_adb_as_a_recoverable_error() {
        let directory = tempfile::tempdir().unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(Vec::new()));
        let manager = DeviceManager::with_runner_and_bundled_adb(
            directory.path().join("config.json"),
            directory.path().join("missing-adb.exe"),
            runner.clone(),
            Arc::new(FakeServerProbe::empty()),
        );

        let error = manager.initialize().await.unwrap_err();

        assert_eq!(error.code, "BUNDLED_ADB_INVALID");
        assert!(error.recovery.as_deref().unwrap().contains("外部 adb.exe"));
        assert!(runner.calls().await.is_empty());
    }

    #[tokio::test]
    async fn rejects_a_bundled_adb_with_an_unexpected_version() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2-12147458"),
            success(""),
            success("List of devices attached\n"),
        ]));
        let manager = DeviceManager::with_runner_and_bundled_adb(
            directory.path().join("config.json"),
            adb_path,
            runner,
            Arc::new(FakeServerProbe::empty()),
        );

        let error = manager.initialize().await.unwrap_err();

        assert_eq!(error.code, "BUNDLED_ADB_INVALID");
        assert!(error.message.contains("37.0.1"));
    }

    #[tokio::test]
    async fn initializes_with_the_bundled_adb_when_no_selection_is_saved() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 37.0.1-14129643"),
            success(""),
            success("List of devices attached\n"),
            success(""),
        ]));
        let server_probe = Arc::new(FakeServerProbe::with_identities(vec![
            bundled_server_identity(&adb_path),
            bundled_server_identity(&adb_path),
        ]));
        let manager = DeviceManager::with_runner_and_bundled_adb(
            directory.path().join("config.json"),
            adb_path.clone(),
            runner.clone(),
            server_probe.clone(),
        );

        let state = manager.initialize().await.unwrap();
        let selected = state.selected_adb.unwrap();

        assert_eq!(selected.path, adb_path.to_string_lossy());
        assert_eq!(selected.source, AdbSource::Bundled);
        assert_eq!(selected.version, "37.0.1-14129643");
        assert_eq!(runner.calls().await[0], strings(&["-P", "5038", "version"]));
        assert_eq!(
            runner.calls().await[1],
            strings(&["-P", "5038", "start-server"])
        );
        assert_eq!(
            runner.calls().await[2],
            strings(&["-P", "5038", "devices", "-l"])
        );
        manager.shutdown().await.unwrap();
        assert_eq!(
            runner.calls().await[3],
            strings(&["-P", "5038", "kill-server"])
        );
        assert_eq!(server_probe.ports().await, vec![5038, 5038]);
    }

    #[tokio::test]
    async fn reclaims_a_stale_server_started_from_the_same_bundled_adb() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let port_text = port.to_string();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 37.0.1-14129643"),
            success("List of devices attached\n"),
            success(""),
        ]));
        let server_probe = Arc::new(FakeServerProbe::with_identities(vec![
            bundled_server_identity(&adb_path),
            bundled_server_identity(&adb_path),
        ]));
        let manager = DeviceManager::with_runner_and_bundled_adb_on_port(
            directory.path().join("config.json"),
            adb_path,
            port,
            runner.clone(),
            server_probe.clone(),
        );

        manager.initialize().await.unwrap();
        manager.shutdown().await.unwrap();

        let calls = runner.calls().await;
        assert_eq!(calls[1], strings(&["-P", &port_text, "devices", "-l"]));
        assert!(
            !calls
                .iter()
                .any(|call| call.last().unwrap() == "start-server")
        );
        assert_eq!(calls[2], strings(&["-P", &port_text, "kill-server"]));
        assert_eq!(server_probe.ports().await, vec![port, port]);
    }

    #[tokio::test]
    async fn refuses_to_adopt_or_stop_a_server_started_from_another_adb() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        let other_adb_path = directory.path().join("other-adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let runner = Arc::new(FakeRunner::with_outputs(vec![success(
            "Android Debug Bridge version 1.0.41\nVersion 37.0.1-14129643",
        )]));
        let server_probe = Arc::new(FakeServerProbe::with_identities(vec![
            bundled_server_identity(&other_adb_path),
        ]));
        let manager = DeviceManager::with_runner_and_bundled_adb_on_port(
            directory.path().join("config.json"),
            adb_path,
            port,
            runner.clone(),
            server_probe,
        );

        let error = manager.initialize().await.unwrap_err();
        manager.shutdown().await.unwrap();

        assert_eq!(error.code, "BUNDLED_ADB_PORT_UNAVAILABLE");
        let calls = runner.calls().await;
        assert!(
            !calls
                .iter()
                .any(|call| call.last().unwrap() == "start-server")
        );
        assert!(
            !calls
                .iter()
                .any(|call| call.last().unwrap() == "kill-server")
        );
    }

    #[tokio::test]
    async fn refuses_to_adopt_an_old_server_from_the_bundled_path() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let runner = Arc::new(FakeRunner::with_outputs(vec![success(
            "Android Debug Bridge version 1.0.41\nVersion 37.0.1-14129643",
        )]));
        let server_probe = Arc::new(FakeServerProbe::with_identities(vec![AdbServerIdentity {
            version: "36.0.0".to_owned(),
            executable_absolute_path: adb_path.clone(),
        }]));
        let manager = DeviceManager::with_runner_and_bundled_adb_on_port(
            directory.path().join("config.json"),
            adb_path,
            port,
            runner.clone(),
            server_probe,
        );

        let error = manager.initialize().await.unwrap_err();
        manager.shutdown().await.unwrap();

        assert_eq!(error.code, "BUNDLED_ADB_PORT_UNAVAILABLE");
        assert_eq!(runner.calls().await.len(), 1);
    }

    #[tokio::test]
    async fn preserves_timeout_errors_from_the_command_adapter() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_results(vec![Err(AppError::new(
            "ADB_TIMEOUT",
            "ADB 操作超时",
            "请重试",
        ))]));
        let manager = DeviceManager::with_runner(directory.path().join("config.json"), runner);

        assert_eq!(
            manager.set_adb_path(adb_path).await.unwrap_err().code,
            "ADB_TIMEOUT"
        );
    }

    #[tokio::test]
    async fn selecting_adb_refreshes_devices_and_selects_the_only_online_device() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2-12147458"),
            success(
                "List of devices attached\n127.0.0.1:16384 device model:MuMu_12 transport_id:1\n",
            ),
        ]));
        let manager = DeviceManager::with_runner(directory.path().join("config.json"), runner);

        let state = manager.set_adb_path(adb_path).await.unwrap();

        assert_eq!(state.selected_adb.unwrap().version, "35.0.2-12147458");
        assert_eq!(
            state.active_device_serial.as_deref(),
            Some("127.0.0.1:16384")
        );
    }

    #[tokio::test]
    async fn refresh_connects_all_discovered_mumu_ports_and_tolerates_one_failure() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, b"fake adb").unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 37.0.1-14129643\n"),
            success("List of devices attached\n"),
            success("connected to 127.0.0.1:16384\n"),
            success("MuMu 12\n"),
            CommandOutput {
                success: false,
                stdout: b"failed to connect to 127.0.0.1:16416\n".to_vec(),
                stderr: Vec::new(),
            },
            success(
                "List of devices attached\n127.0.0.1:16384 device model:MuMu_12 transport_id:1\n",
            ),
        ]));
        let discovery = Arc::new(FakeEmulatorDiscovery {
            result: Ok(vec![
                DiscoveredMuMuInstance::new(16384, Some("猫猫火鸡面01".to_owned())),
                DiscoveredMuMuInstance::new(16384, Some("猫猫火鸡面01".to_owned())),
                DiscoveredMuMuInstance::new(16416, Some("MuMu安卓设备".to_owned())),
            ]),
        });
        let manager = DeviceManager::with_runner_and_emulator_discovery(
            directory.path().join("config.json"),
            runner.clone(),
            discovery,
        );

        manager.set_adb_path(adb_path).await.unwrap();
        let state = manager.snapshot().await;

        assert_eq!(state.devices.len(), 1);
        assert_eq!(state.devices[0].display_name, "猫猫火鸡面01");
        assert_eq!(
            state.active_device_serial.as_deref(),
            Some("127.0.0.1:16384")
        );
        assert_eq!(state.device_discovery_warnings.len(), 1);
        assert!(state.device_discovery_warnings[0].contains("16416"));
        assert_eq!(
            runner.calls().await,
            vec![
                strings(&["version"]),
                strings(&["devices", "-l"]),
                strings(&["connect", "127.0.0.1:16384"]),
                strings(&[
                    "-s",
                    "127.0.0.1:16384",
                    "shell",
                    "getprop",
                    "ro.product.model",
                ]),
                strings(&["connect", "127.0.0.1:16416"]),
                strings(&["devices", "-l"]),
            ]
        );
    }

    #[tokio::test]
    async fn refresh_keeps_adb_devices_when_local_discovery_fails() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, b"fake adb").unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 37.0.1-14129643\n"),
            success("List of devices attached\nemulator-5554 device model:Android\n"),
        ]));
        let discovery = Arc::new(FakeEmulatorDiscovery {
            result: Err("无法读取本机 TCP 监听端口".to_owned()),
        });
        let manager = DeviceManager::with_runner_and_emulator_discovery(
            directory.path().join("config.json"),
            runner,
            discovery,
        );

        let state = manager.set_adb_path(adb_path).await.unwrap();

        assert_eq!(state.devices.len(), 1);
        assert_eq!(state.active_device_serial.as_deref(), Some("emulator-5554"));
        assert_eq!(
            state.device_discovery_warnings,
            vec!["MuMu 自动发现失败：无法读取本机 TCP 监听端口"]
        );
    }

    #[tokio::test]
    async fn refresh_disconnects_a_discovered_port_that_is_not_an_android_device() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, b"fake adb").unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 37.0.1-14129643\n"),
            success("List of devices attached\n"),
            success("connected to 127.0.0.1:16384\n"),
            success("\n"),
            success("disconnected 127.0.0.1:16384\n"),
            success("List of devices attached\n"),
        ]));
        let manager = DeviceManager::with_runner_and_emulator_discovery(
            directory.path().join("config.json"),
            runner.clone(),
            Arc::new(FakeEmulatorDiscovery {
                result: Ok(vec![DiscoveredMuMuInstance::new(16384, None)]),
            }),
        );

        let state = manager.set_adb_path(adb_path).await.unwrap();

        assert!(state.devices.is_empty());
        assert!(state.device_discovery_warnings[0].contains("未返回 Android 设备型号"));
        assert!(
            runner
                .calls()
                .await
                .contains(&strings(&["disconnect", "127.0.0.1:16384"]))
        );
    }

    #[tokio::test]
    async fn refresh_preserves_the_selected_device_when_multiple_devices_stay_online() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, b"fake adb").unwrap();
        let devices =
            "List of devices attached\nfirst device model:MuMu_12\nsecond device model:MuMu_12\n";
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 37.0.1-14129643\n"),
            success(devices),
            success("boot-first\n"),
            success("boot-second\n"),
            success(devices),
            success("boot-first\n"),
            success("boot-second\n"),
        ]));
        let manager = DeviceManager::with_runner_and_emulator_discovery(
            directory.path().join("config.json"),
            runner,
            Arc::new(FakeEmulatorDiscovery { result: Ok(vec![]) }),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager.select_device("second".to_owned()).await.unwrap();

        let state = manager.refresh_devices().await.unwrap();

        assert_eq!(state.devices.len(), 2);
        assert_eq!(state.active_device_serial.as_deref(), Some("second"));
    }

    /// 16×16 frame: page marker top-left, ticket icon top-right, counter digits along the bottom.
    fn ticket_frame(icon: [u8; 3], digits: [u8; 3]) -> Vec<u8> {
        let image = ImageBuffer::from_fn(16, 16, |x, y| {
            Rgb(if y >= 8 {
                if x < 8 {
                    digits
                } else {
                    digits.map(|value| 255 - value)
                }
            } else if x < 8 {
                [30, 120, 30]
            } else {
                icon
            })
        });
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    const TICKET_ICON: [u8; 3] = [220, 160, 40];
    const TICKETS_AT_CAP: [u8; 3] = [200, 200, 200];
    const TICKETS_ONE_BELOW: [u8; 3] = [100, 100, 100];

    fn ticket_gauge_config() -> ActivityConfig {
        let rect = |left, top, width, height| Rect {
            left,
            top,
            width,
            height,
        };
        let at_cap = ticket_frame(TICKET_ICON, TICKETS_AT_CAP);
        let one_below = ticket_frame(TICKET_ICON, TICKETS_ONE_BELOW);
        let mut config = activity_config(&[
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ]);
        config.ticket_gauge = Some(TicketGaugeConfig {
            sources: vec![TicketGaugeSource {
                name: "探索地图".into(),
                page_features: vec![extract_feature(&at_cap, rect(0, 0, 8, 8)).unwrap()],
                anchor_features: vec![extract_feature(&at_cap, rect(8, 0, 8, 8)).unwrap()],
                full: Some(extract_feature(&at_cap, rect(0, 8, 16, 8)).unwrap()),
                one_below_full: Some(extract_feature(&one_below, rect(0, 8, 16, 8)).unwrap()),
                other_counts: vec![],
            }],
        });
        config
    }

    #[tokio::test]
    async fn ticket_gauge_confirms_full_only_on_two_recent_agreeing_frames() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let full = ticket_frame(TICKET_ICON, TICKETS_AT_CAP);
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&ticket_frame(TICKET_ICON, TICKETS_ONE_BELOW)),
            success_bytes(&ticket_frame(TICKET_ICON, TICKETS_ONE_BELOW)),
            success_bytes(&full),
            success_bytes(&full),
            success_bytes(&full),
            success_bytes(&ticket_frame([10, 10, 60], TICKETS_AT_CAP)),
            success("List of devices attached\n"),
        ]));
        let runtime = Arc::new(FakeActivityRuntime::new(1));
        let manager = DeviceManager::with_runner_and_activity_runtime(
            directory.path().join("config.json"),
            runner.clone(),
            runtime.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(ticket_gauge_config())
            .await
            .unwrap();
        let read = || manager.read_ticket_gauge("config");
        let verdict = |reading: &super::TicketGaugeReading| {
            (reading.evaluation.verdict, reading.evaluation.reason)
        };

        manager.capture_screen().await.unwrap();
        let first = read().await.unwrap();
        assert_eq!(
            verdict(&first),
            (
                TicketVerdict::Unknown,
                Some(TicketUnknownReason::AwaitingConfirmation)
            )
        );
        assert_eq!(first.device_serial, "emulator-5554");
        assert_eq!(first.expires_at, first.frame_captured_at + 10_000);
        // Reading the same frame again is not a second, confirming frame.
        assert_eq!(verdict(&read().await.unwrap()), verdict(&first));

        manager.capture_screen().await.unwrap();
        let one_below = read().await.unwrap();
        assert_eq!(verdict(&one_below), (TicketVerdict::NotFull, None));
        assert!(one_below.evaluation.matches_one_below_full);

        // The counter changed between frames: one below, then at the cap.
        manager.capture_screen().await.unwrap();
        assert_eq!(
            verdict(&read().await.unwrap()),
            (TicketVerdict::Unknown, Some(TicketUnknownReason::Unstable))
        );
        manager.capture_screen().await.unwrap();
        let full = read().await.unwrap();
        assert_eq!(verdict(&full), (TicketVerdict::Full, None));
        assert!(full.switch_allowed);
        assert!(!full.allows_switch(full.expires_at + 1));
        assert!(!first.switch_allowed);

        // A previous frame older than the confirmation window does not confirm.
        runtime.advance(Duration::from_secs(6));
        manager.capture_screen().await.unwrap();
        assert_eq!(
            verdict(&read().await.unwrap()),
            (
                TicketVerdict::Unknown,
                Some(TicketUnknownReason::AwaitingConfirmation)
            )
        );

        manager.capture_screen().await.unwrap();
        assert_eq!(
            verdict(&read().await.unwrap()),
            (TicketVerdict::Unknown, Some(TicketUnknownReason::Occluded))
        );

        manager.refresh_devices().await.unwrap();
        assert_eq!(read().await.unwrap_err().code, "FRAME_REQUIRED");
        assert!(
            !runner
                .calls()
                .await
                .iter()
                .any(|args| args.iter().any(|arg| arg == "input")),
            "reading the ticket gauge never sends input"
        );
    }

    #[tokio::test]
    async fn ticket_gauge_confirms_only_consecutive_captures_under_the_same_configuration() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let full = ticket_frame(TICKET_ICON, TICKETS_AT_CAP);
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&full),
            success_bytes(&full),
            success_bytes(&full),
            success_bytes(&full),
            success_bytes(&full),
            success_bytes(&full),
            success_bytes(&full),
        ]));
        let runtime = Arc::new(FakeActivityRuntime::new(1));
        let manager = DeviceManager::with_runner_and_activity_runtime(
            directory.path().join("config.json"),
            runner,
            runtime.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(ticket_gauge_config())
            .await
            .unwrap();
        let reason = || async {
            manager
                .read_ticket_gauge("config")
                .await
                .unwrap()
                .evaluation
                .reason
        };
        let awaiting = Some(TicketUnknownReason::AwaitingConfirmation);

        // A capture nobody read sits between the two reads: they are not consecutive frames.
        manager.capture_screen().await.unwrap();
        assert_eq!(reason().await, awaiting);
        manager.capture_screen().await.unwrap();
        manager.capture_screen().await.unwrap();
        assert_eq!(reason().await, awaiting);

        // The window counts from capture, not from the read: a late read of the first frame does
        // not let a frame captured six seconds later confirm it.
        manager.capture_screen().await.unwrap();
        assert_eq!(reason().await, None);
        manager.capture_screen().await.unwrap();
        runtime.advance(Duration::from_secs(4));
        assert_eq!(reason().await, None);
        runtime.advance(Duration::from_secs(2));
        manager.capture_screen().await.unwrap();
        assert_eq!(reason().await, awaiting);

        // Saving the configuration discards evidence gathered under the old one.
        manager
            .save_activity_config(ticket_gauge_config())
            .await
            .unwrap();
        manager.capture_screen().await.unwrap();
        assert_eq!(reason().await, awaiting);
    }

    #[tokio::test]
    async fn refresh_invalidates_the_frame_when_the_active_device_disappears() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, b"fake adb").unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 37.0.1-14129643\n"),
            success("List of devices attached\nfirst device model:MuMu_12\n"),
            success_bytes(&solid_png([20, 30, 40])),
            success("List of devices attached\n"),
        ]));
        let manager = DeviceManager::with_runner_and_emulator_discovery(
            directory.path().join("config.json"),
            runner,
            Arc::new(FakeEmulatorDiscovery { result: Ok(vec![]) }),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager.capture_screen().await.unwrap();

        let state = manager.refresh_devices().await.unwrap();

        assert!(state.active_device_serial.is_none());
        assert!(state.last_frame.is_none());
    }

    #[tokio::test]
    async fn preview_uses_the_selected_adb_and_stops_when_the_device_changes() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nfirst device\nsecond device\n"),
        ]));
        let stop_count = Arc::new(AtomicUsize::new(0));
        let preview = Arc::new(FakePreviewBackend::new(stop_count.clone()));
        let manager = DeviceManager::with_runner_and_preview_backend(
            directory.path().join("config.json"),
            runner,
            preview.clone(),
        );
        manager.set_adb_path(adb_path.clone()).await.unwrap();
        manager.select_device("first".to_owned()).await.unwrap();

        let frames = Arc::new(std::sync::Mutex::new(Vec::new()));
        let frames_for_sink = frames.clone();
        let state = manager
            .start_preview(
                Arc::new(|_| {}),
                Arc::new(move |frame| frames_for_sink.lock().unwrap().push(frame)),
                Arc::new(|_| {}),
            )
            .await
            .unwrap();

        assert_eq!(state.preview_device_serial.as_deref(), Some("first"));
        assert!(
            state.last_frame.is_none(),
            "no frame surface before the first session"
        );
        let launch = preview.calls.lock().await[0].clone();
        assert_eq!(launch.adb, adb_path);
        assert!(launch.adb_prefix.is_empty());
        assert_eq!(launch.serial, "first");
        assert_eq!(launch.server, PathBuf::from("scrcpy-server"));

        let sinks = preview.sinks.lock().await.clone().unwrap();
        (sinks.session)(1920, 1080).await;
        let frame = manager.snapshot().await.last_frame.unwrap();
        assert_eq!(
            (frame.width, frame.height, frame.device_serial.as_str()),
            (1920, 1080, "first")
        );
        assert_eq!(frames.lock().unwrap().len(), 1);
        (sinks.session)(1080, 1920).await;
        let rotated = manager.snapshot().await.last_frame.unwrap();
        assert_eq!((rotated.width, rotated.height), (1080, 1920));
        assert_eq!(frames.lock().unwrap().len(), 2);

        manager.select_device("second".to_owned()).await.unwrap();
        assert_eq!(stop_count.load(Ordering::SeqCst), 1);
        let state = manager.snapshot().await;
        assert!(state.preview_device_serial.is_none());
        assert!(state.last_frame.is_none());

        // A late session from the old device must not recreate a frame for the new one.
        (sinks.session)(1280, 720).await;
        assert!(manager.snapshot().await.last_frame.is_none());
        assert_eq!(frames.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn stopping_preview_invalidates_coordinates_and_allows_restart() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nfirst device\n"),
        ]));
        let stop_count = Arc::new(AtomicUsize::new(0));
        let preview = Arc::new(FakePreviewBackend::new(stop_count.clone()));
        let manager = DeviceManager::with_runner_and_preview_backend(
            directory.path().join("config.json"),
            runner,
            preview,
        );
        manager.set_adb_path(adb_path).await.unwrap();

        manager
            .start_preview(Arc::new(|_| {}), Arc::new(|_| {}), Arc::new(|_| {}))
            .await
            .unwrap();
        let stopped = manager.stop_preview().await.unwrap();
        assert!(stopped.preview_device_serial.is_none());
        assert!(stopped.last_frame.is_none());
        assert_eq!(stop_count.load(Ordering::SeqCst), 1);

        let restarted = manager
            .start_preview(Arc::new(|_| {}), Arc::new(|_| {}), Arc::new(|_| {}))
            .await
            .unwrap();
        assert_eq!(restarted.preview_device_serial.as_deref(), Some("first"));
    }

    #[tokio::test]
    async fn capture_is_required_and_bounds_are_checked_before_tapping() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let screenshot = sized_png(1280, 720, [60, 60, 60]);
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:LDPlayer_9\n"),
            success_bytes(&screenshot),
            success(""),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("config.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();

        assert_eq!(
            manager
                .tap_screen(Point { x: 1, y: 1 })
                .await
                .unwrap_err()
                .code,
            "FRAME_REQUIRED"
        );
        assert_eq!(manager.capture_screen().await.unwrap(), screenshot);
        assert_eq!(
            manager
                .tap_screen(Point { x: 1280, y: 1 })
                .await
                .unwrap_err()
                .code,
            "CLICK_TARGET_INVALID"
        );
        let receipt = manager.tap_screen(Point { x: 1279, y: 719 }).await.unwrap();
        assert_eq!(receipt.device_serial, "emulator-5554");
        assert!(receipt.final_point.x < 1280 && receipt.final_point.y < 720);
        assert_eq!(
            runner.calls().await[2],
            strings(&["-s", "emulator-5554", "exec-out", "screencap", "-p"])
        );
        let calls = runner.calls().await;
        assert_eq!(
            &calls[3][..5],
            strings(&["-s", "emulator-5554", "shell", "input", "swipe"])
        );
        assert_eq!(calls[3].len(), 10);
    }

    #[tokio::test]
    async fn same_model_devices_keep_distinct_labels_and_capture_from_the_selected_serial() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let first_png = solid_png([10, 20, 30]);
        let second_png = solid_png([200, 100, 50]);
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 36.0.0-13206524"),
            success(
                "List of devices attached\n127.0.0.1:16384 device model:LGE_AN10\n127.0.0.1:16416 device model:LGE_AN10\n",
            ),
            success("boot-a\n"),
            success("boot-b\n"),
            success_bytes(&first_png),
            success_bytes(&second_png),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("config.json"), runner.clone());
        let state = manager.set_adb_path(adb_path).await.unwrap();
        assert_ne!(state.devices[0].display_name, state.devices[1].display_name);

        manager
            .select_device("127.0.0.1:16384".to_owned())
            .await
            .unwrap();
        assert_eq!(manager.capture_screen().await.unwrap(), first_png);
        assert_eq!(
            runner.calls().await[4],
            strings(&["-s", "127.0.0.1:16384", "exec-out", "screencap", "-p"])
        );

        let state = manager
            .select_device("127.0.0.1:16416".to_owned())
            .await
            .unwrap();
        assert!(state.last_frame.is_none());

        assert_eq!(manager.capture_screen().await.unwrap(), second_png);
        assert_eq!(
            runner.calls().await[5],
            strings(&["-s", "127.0.0.1:16416", "exec-out", "screencap", "-p"])
        );
        let frame = manager.snapshot().await.last_frame.unwrap();
        assert_eq!(frame.device_serial, "127.0.0.1:16416");
    }

    #[tokio::test]
    async fn refresh_collapses_serials_that_reach_the_same_emulator_instance() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 37.0.1-15733141"),
            success(
                "List of devices attached\nemulator-5554 device model:V2364A\n127.0.0.1:16384 device model:V2364A\n127.0.0.1:16416 device model:SDY_AN00\n",
            ),
            success("c0ee6b2e-2c20-4444-8cf7-d9d639edff2d\n"),
            success("c0ee6b2e-2c20-4444-8cf7-d9d639edff2d\n"),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("config.json"), runner.clone());

        let state = manager.set_adb_path(adb_path).await.unwrap();

        let serials: Vec<_> = state.devices.iter().map(|d| d.serial.as_str()).collect();
        assert_eq!(serials, ["127.0.0.1:16384", "127.0.0.1:16416"]);
        let calls = runner.calls().await;
        assert_eq!(
            calls[2],
            strings(&[
                "-s",
                "emulator-5554",
                "shell",
                "cat",
                "/proc/sys/kernel/random/boot_id"
            ])
        );
        assert_eq!(calls.len(), 4, "a unique model needs no identity probe");
    }

    #[tokio::test]
    async fn refresh_moves_a_selected_alias_to_the_kept_serial() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let unique = "List of devices attached\nemulator-5554 device model:V2364A\n127.0.0.1:16416 device model:SDY_AN00\n";
        let aliased = "List of devices attached\nemulator-5554 device model:V2364A\n127.0.0.1:16384 device model:V2364A\n127.0.0.1:16416 device model:SDY_AN00\n";
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 37.0.1-15733141"),
            success(unique),
            success(aliased),
            success("same-instance\n"),
            success("same-instance\n"),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("config.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .select_device("emulator-5554".to_owned())
            .await
            .unwrap();

        let state = manager.refresh_devices().await.unwrap();

        assert_eq!(
            state.active_device_serial.as_deref(),
            Some("127.0.0.1:16384")
        );
    }

    #[tokio::test]
    async fn switching_devices_invalidates_the_previous_frame() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let screenshot = sized_png(2, 1, [60, 60, 60]);
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success(
                "List of devices attached\nfirst device model:MuMu_12\nsecond device model:LDPlayer_9\n",
            ),
            success_bytes(&screenshot),
        ]));
        let manager = DeviceManager::with_runner(directory.path().join("config.json"), runner);
        manager.set_adb_path(adb_path).await.unwrap();
        manager.select_device("first".to_owned()).await.unwrap();
        manager.capture_screen().await.unwrap();
        manager.select_device("second".to_owned()).await.unwrap();

        assert_eq!(
            manager
                .tap_screen(Point { x: 10, y: 10 })
                .await
                .unwrap_err()
                .code,
            "FRAME_REQUIRED"
        );
    }

    #[tokio::test]
    async fn treats_adb_connect_failure_text_as_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\n"),
            success("failed to connect to 127.0.0.1:16384: cannot connect"),
        ]));
        let manager = DeviceManager::with_runner(directory.path().join("config.json"), runner);
        manager.set_adb_path(adb_path).await.unwrap();

        assert_eq!(
            manager
                .connect_device(ConnectEndpoint {
                    host: "127.0.0.1".to_owned(),
                    port: 16384,
                })
                .await
                .unwrap_err()
                .code,
            "DEVICE_CONNECT_FAILED"
        );
    }

    #[tokio::test]
    async fn activity_flow_counts_only_the_settled_run_and_never_taps_during_battle() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        for (state, png) in &pages {
            outputs.push(success_bytes(png));
            if *state != PageState::Battling && *state != PageState::ReturnChallenge {
                outputs.push(success(""));
            }
        }
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager =
            DeviceManager::with_runner(directory.path().join("config.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();

        for _ in 0..pages.len() {
            manager.advance_activity().await.unwrap();
        }

        let session = manager.state.read().await.activity_session.clone();
        assert_eq!(session.completed_runs, 1);
        assert_eq!(session.status, TaskStatus::Completed);
        let calls = runner.calls().await;
        assert_eq!(
            calls
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            4
        );
    }

    #[tokio::test]
    async fn activity_flow_completes_multiple_runs_and_never_counts_a_failed_partial_run() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let sequence = [
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::Challenge,
            PageState::Battling,
            PageState::Reward,
            PageState::ReturnChallenge,
            PageState::Battling,
            PageState::Reward,
            PageState::ReturnChallenge,
        ];
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        let sequence_len = sequence.len();
        for (index, state) in sequence.into_iter().enumerate() {
            let png = &pages.iter().find(|(page, _)| *page == state).unwrap().1;
            outputs.push(success_bytes(png));
            if state != PageState::Battling
                && !(state == PageState::ReturnChallenge && index + 1 == sequence_len)
            {
                outputs.push(success(""));
            }
        }
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager = DeviceManager::with_runner(directory.path().join("config.json"), runner);
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), 2).await.unwrap();

        for index in 0..sequence_len {
            let session = manager.advance_activity().await.unwrap();
            if index < 5 {
                assert_eq!(session.completed_runs, 0, "partial run must not count");
            }
        }

        let session = manager.state.read().await.activity_session.clone();
        assert_eq!(session.completed_runs, 2);
        assert_eq!(session.status, TaskStatus::Completed);
    }

    #[tokio::test]
    async fn deterministic_runtime_recovers_after_two_transient_capture_failures() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let runner = Arc::new(FakeRunner::with_results(vec![
            Ok(success(
                "Android Debug Bridge version 1.0.41\nVersion 35.0.2",
            )),
            Ok(success(
                "List of devices attached\nemulator-5554 device model:MuMu_12\n",
            )),
            Err(AppError::new("CAPTURE_FAILED", "瞬时失败一", "重试")),
            Err(AppError::new("CAPTURE_FAILED", "瞬时失败二", "重试")),
            Ok(success_bytes(&pages[0].1)),
            Ok(success("")),
        ]));
        let runtime = Arc::new(FakeActivityRuntime::new(7));
        let manager = DeviceManager::with_runner_and_activity_runtime(
            directory.path().join("config.json"),
            runner.clone(),
            runtime.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();

        assert_eq!(manager.advance_activity().await.unwrap().retry_count, 1);
        assert_eq!(manager.advance_activity().await.unwrap().retry_count, 2);
        let recovered = manager.advance_activity().await.unwrap();
        assert_eq!(recovered.retry_count, 0);
        assert_eq!(recovered.current_state, Some(PageState::ActivityEntry));
        let sleeps = runtime.sleeps();
        assert_eq!(sleeps.len(), 3); // two backoffs and the zero-delay safe action
        assert!(sleeps[0] >= Duration::from_secs(1));
        assert!(sleeps[0] < Duration::from_millis(1251));
        assert!(sleeps[1] >= Duration::from_secs(2));
        assert!(sleeps[1] < Duration::from_millis(2251));
        assert_eq!(
            runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn deterministic_runtime_recovers_after_two_transient_action_failures() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let runner = Arc::new(FakeRunner::with_results(vec![
            Ok(success(
                "Android Debug Bridge version 1.0.41\nVersion 35.0.2",
            )),
            Ok(success(
                "List of devices attached\nemulator-5554 device model:MuMu_12\n",
            )),
            Ok(success_bytes(&pages[0].1)),
            Err(AppError::new("TAP_FAILED", "动作失败一", "重试")),
            Ok(success_bytes(&pages[0].1)),
            Err(AppError::new("TAP_FAILED", "动作失败二", "重试")),
            Ok(success_bytes(&pages[0].1)),
            Ok(success("")),
        ]));
        let runtime = Arc::new(FakeActivityRuntime::new(19));
        let manager = DeviceManager::with_runner_and_activity_runtime(
            directory.path().join("config.json"),
            runner.clone(),
            runtime.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();

        assert_eq!(manager.advance_activity().await.unwrap().retry_count, 1);
        assert_eq!(manager.advance_activity().await.unwrap().retry_count, 2);
        let recovered = manager.advance_activity().await.unwrap();
        assert_eq!(recovered.retry_count, 0);
        assert_eq!(
            recovered.last_safe_action,
            Some(SafeAction::Page(PageState::ActivityEntry))
        );
        assert_eq!(
            runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            3
        );
        assert_eq!(runtime.sleeps().len(), 5); // three click delays and two backoffs
    }

    #[tokio::test]
    async fn realm_raid_cycles_nine_opponents_before_refresh() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Opponent, solid_png([240, 120, 10])),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::Defeat, solid_png([10, 240, 240])),
        ];
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        for page in [&pages[0].1, &pages[1].1] {
            outputs.push(success_bytes(page));
            outputs.push(success(""));
        }
        for _ in 0..10 {
            outputs.push(success_bytes(&pages[2].1));
            outputs.push(success(""));
        }
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager =
            DeviceManager::with_runner(directory.path().join("realm-raid.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(realm_raid_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), 30).await.unwrap();

        for _ in 0..12 {
            manager.advance_activity().await.unwrap();
        }

        let session = manager.state.read().await.activity_session.clone();
        assert_eq!(session.next_opponent_index, 0);
        assert_eq!(session.last_safe_action, Some(SafeAction::RealmRaidRefresh));
        let taps: Vec<_> = runner
            .calls()
            .await
            .into_iter()
            .filter(|args| args.iter().any(|arg| arg == "swipe"))
            .collect();
        assert_eq!(taps.len(), 12);
        for (index, tap) in taps[2..11].iter().enumerate() {
            assert!(
                tap.windows(2)
                    .any(|pair| pair == ["swipe", &(index + 1).to_string()])
            );
        }
        assert!(taps[11].iter().any(|value| value == "12"));
    }

    #[tokio::test]
    async fn realm_raid_collects_a_progress_reward_after_exhausting_opponents() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Opponent, solid_png([240, 120, 10])),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::Defeat, solid_png([10, 240, 240])),
        ];
        let mut config = realm_raid_config(&pages);
        config.realm_raid.as_mut().unwrap().progress_rewards[0].features = config
            .states
            .iter()
            .find(|profile| profile.state == PageState::Challenge)
            .unwrap()
            .features
            .clone();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&pages[0].1),
            success(""),
            success_bytes(&pages[1].1),
            success(""),
            success_bytes(&pages[2].1),
            success(""),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("realm-reward.json"), runner);
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();

        for _ in 0..2 {
            manager.advance_activity().await.unwrap();
        }
        manager
            .state
            .write()
            .await
            .activity_session
            .attempted_opponents = (0..9).collect();
        manager.advance_activity().await.unwrap();
        let session = manager.state.read().await.activity_session.clone();
        assert_eq!(session.attempted_opponents, (0..9).collect::<Vec<_>>());
        assert_eq!(
            session.last_safe_action,
            Some(SafeAction::RealmRaidProgressReward(0))
        );
    }

    #[test]
    fn a_popup_dimming_the_screen_is_not_recognized_as_the_opponent_detail_page() {
        // Left half: the dimmed grid that identifies the page. Right half: the detail panel
        // with the attack gates. Another popup also dims the screen and leaves dark regions
        // close to the calibrated ones, but shows no opponent panel.
        let frame = |dimmed: [[u8; 3]; 2], panel: [u8; 3]| {
            encode_png(ImageBuffer::from_fn(16, 16, |x, y| {
                Rgb(if x >= 8 {
                    panel
                } else {
                    dimmed[((x / 4 + y / 4) % 2) as usize]
                })
            }))
        };
        let opponent = frame([[60, 48, 36], [28, 22, 16]], [230, 200, 150]);
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Opponent, opponent.clone()),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::Defeat, solid_png([10, 240, 240])),
        ];
        let mut config = realm_raid_config(&pages);
        let half = |left| Rect {
            left,
            top: 0,
            width: 8,
            height: 16,
        };
        config
            .states
            .iter_mut()
            .find(|profile| profile.state == PageState::Opponent)
            .unwrap()
            .features = vec![extract_feature(&opponent, half(0)).unwrap()];
        for raid_opponent in &mut config.realm_raid.as_mut().unwrap().opponents {
            raid_opponent.detail.as_mut().unwrap().features =
                vec![extract_feature(&opponent, half(8)).unwrap(); 2];
        }
        assert_eq!(
            crate::activity::recognize(&opponent, &config)
                .unwrap()
                .matched_state,
            Some(PageState::Opponent)
        );

        // The dimmed grid alone, with a panel that matches no opponent's gates, is not enough.
        let wrong_panel = frame([[60, 48, 36], [28, 22, 16]], [150, 110, 70]);
        let result = crate::activity::recognize(&wrong_panel, &config).unwrap();
        assert_eq!(result.matched_state, None, "scores: {:?}", result.scores);

        let other_popup = frame([[40, 38, 44], [40, 38, 44]], [150, 110, 70]);
        let result = crate::activity::recognize(&other_popup, &config).unwrap();
        assert_eq!(result.matched_state, None, "scores: {:?}", result.scores);
        assert_eq!(result.reason.as_deref(), Some("lowConfidence"));
    }

    #[tokio::test]
    async fn realm_raid_refuses_attack_without_cost_and_target_requirements() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Opponent, solid_png([240, 120, 10])),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::Defeat, solid_png([10, 240, 240])),
        ];
        let mut config = realm_raid_config(&pages);
        config.matching.minimum_margin = 0.08;
        // The panel is open (target detail matches) but "cost 1" falls just short.
        let wrong_cost = extract_feature(
            &solid_png([212, 92, 38]),
            Rect {
                left: 0,
                top: 0,
                width: 16,
                height: 16,
            },
        )
        .unwrap();
        for opponent in &mut config.realm_raid.as_mut().unwrap().opponents {
            opponent.detail.as_mut().unwrap().features[1] = wrong_cost.clone();
        }
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&pages[0].1),
            success(""),
            success_bytes(&pages[1].1),
            success(""),
            success_bytes(&pages[2].1),
            success(""),
            success_bytes(&pages[3].1),
            success_bytes(&pages[3].1),
        ]));
        let manager = DeviceManager::with_runner(
            directory.path().join("realm-attack-gate.json"),
            runner.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();

        for _ in 0..4 {
            manager.advance_activity().await.unwrap();
        }
        let session = manager.state.read().await.activity_session.clone();
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("消耗 1"));
        // The open panel may belong to a card the user tapped while paused.
        let error = manager.resume_activity().await.unwrap_err();
        assert_eq!(error.code, "ACTIVITY_RESUME_INVALID");
        assert!(error.message.contains("对手详情"));
        assert_eq!(
            runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            3
        );
    }

    #[tokio::test]
    async fn realm_raid_attacks_the_selected_opponent_once_and_waits_for_panel_fade() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Opponent, solid_png([240, 120, 10])),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::Defeat, solid_png([10, 240, 240])),
        ];
        // The panel fades in one corner while the page as a whole still matches.
        let mut config = realm_raid_config(&pages);
        let cost = Rect {
            left: 0,
            top: 0,
            width: 4,
            height: 4,
        };
        let detail = config.realm_raid.as_mut().unwrap().opponents[4]
            .detail
            .as_mut()
            .unwrap();
        detail.features[1] = extract_feature(&pages[3].1, cost).unwrap();
        let mut fading = ImageBuffer::from_pixel(16, 16, Rgb([240, 120, 10]));
        for y in 0..4 {
            for x in 0..4 {
                fading.put_pixel(x, y, Rgb([0, 0, 0]));
            }
        }
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&pages[0].1),
            success(""),
            success_bytes(&pages[1].1),
            success(""),
            success_bytes(&pages[2].1),
            success(""),
            success_bytes(&pages[3].1),
            success(""),
            success_bytes(&encode_png(fading)),
            success_bytes(&pages[4].1),
            success(""),
        ]));
        let manager = DeviceManager::with_runner(
            directory.path().join("realm-opponent-detail.json"),
            runner.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
        for _ in 0..2 {
            manager.advance_activity().await.unwrap();
        }
        manager
            .state
            .write()
            .await
            .activity_session
            .attempted_opponents = vec![0, 1, 2, 3];

        for _ in 0..2 {
            manager.advance_activity().await.unwrap();
        }

        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.current_state, Some(PageState::Opponent));
        assert_ne!(session.status, TaskStatus::Paused);
        let taps: Vec<_> = runner
            .calls()
            .await
            .into_iter()
            .filter(|args| args.iter().any(|arg| arg == "swipe"))
            .collect();
        assert_eq!(taps.len(), 4);
        // Opponent 5's card, then the attack button of opponent 5's own detail panel.
        assert!(taps[2].windows(3).any(|items| items == ["swipe", "5", "2"]));
        assert!(taps[3].windows(3).any(|items| items == ["swipe", "5", "4"]));
        let ready = manager.advance_activity().await.unwrap();
        assert_eq!(
            ready.last_safe_action,
            Some(SafeAction::Page(PageState::BattleReady))
        );
    }

    #[tokio::test]
    async fn realm_raid_pauses_before_tapping_when_a_configured_condition_matches() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Opponent, solid_png([240, 120, 10])),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::Defeat, solid_png([10, 240, 240])),
        ];
        let mut config = realm_raid_config(&pages);
        config
            .realm_raid
            .as_mut()
            .unwrap()
            .pause_conditions
            .push(RealmRaidPauseCondition {
                name: "突破券不足".into(),
                features: config.states[0].features.clone(),
            });
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&pages[0].1),
        ]));
        let manager = DeviceManager::with_runner(
            directory.path().join("realm-pause-condition.json"),
            runner.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();

        let session = manager.advance_activity().await.unwrap();

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("突破券不足"));
        assert_eq!(
            runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            0
        );
    }

    #[tokio::test]
    async fn realm_raid_pauses_when_the_consecutive_failure_limit_is_reached() {
        check_raid_failure_limit(false).await;
        check_raid_failure_limit(true).await;
    }

    async fn check_raid_failure_limit(pause_during_battle: bool) {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Opponent, solid_png([240, 120, 10])),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::Defeat, solid_png([10, 240, 240])),
        ];
        let mut config = realm_raid_config(&pages);
        config.realm_raid.as_mut().unwrap().failure_limit = 1;
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        for page in [
            &pages[0].1,
            &pages[1].1,
            &pages[2].1,
            &pages[3].1,
            &pages[4].1,
        ] {
            outputs.push(success_bytes(page));
            outputs.push(success(""));
        }
        outputs.push(success_bytes(&pages[5].1));
        outputs.push(success_bytes(&pages[7].1));
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager = DeviceManager::with_runner(
            directory.path().join("realm-failure-limit.json"),
            runner.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();

        for _ in 0..6 {
            manager.advance_activity().await.unwrap();
        }
        let session = if pause_during_battle {
            manager.pause_activity("用户暂停").await;
            manager.resume_activity().await.unwrap()
        } else {
            manager.advance_activity().await.unwrap()
        };

        assert_eq!(session.status, TaskStatus::Paused);
        assert_eq!(session.completed_runs, 0);
        assert_eq!(session.consecutive_failures, 1);
        assert!(session.pause_reason.unwrap().message.contains("连续失败"));
        assert_eq!(
            runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            5
        );
    }

    #[tokio::test]
    async fn realm_raid_pauses_when_every_available_opponent_in_the_round_failed() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Opponent, solid_png([240, 120, 10])),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::Defeat, solid_png([10, 240, 240])),
        ];
        let mut config = realm_raid_config(&pages);
        let unavailable = config.states[0].features.clone();
        for opponent in config
            .realm_raid
            .as_mut()
            .unwrap()
            .opponents
            .iter_mut()
            .skip(1)
        {
            opponent.available_features = unavailable.clone();
        }
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&pages[0].1),
            success(""),
            success_bytes(&pages[1].1),
            success(""),
            success_bytes(&pages[2].1),
        ]));
        let manager = DeviceManager::with_runner(
            directory.path().join("realm-round-failed.json"),
            runner.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
        for _ in 0..2 {
            manager.advance_activity().await.unwrap();
        }
        {
            let mut state = manager.state.write().await;
            state.activity_session.attempted_opponents = vec![0];
            state.activity_session.failed_opponents = vec![0];
        }

        let session = manager.advance_activity().await.unwrap();

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("本轮所有"));
        assert_eq!(
            runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            2
        );
    }

    #[tokio::test]
    async fn hard_exploration_settles_once_and_never_taps_a_second_target_or_during_battle() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = exploration_pages();
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        // The chapter map is captured twice after the target tap (character still walking) and
        // once more after the reward returns to it.
        for (state, tap) in [
            (PageState::ActivityEntry, true),
            (PageState::StageEntry, true),
            (PageState::ChapterEntry, true),
            (PageState::ChapterMap, true),
            (PageState::ChapterMap, false),
            (PageState::BattleReady, true),
            (PageState::Battling, false),
            (PageState::Battling, false),
            (PageState::Reward, true),
            (PageState::Reward, false),
            (PageState::ChapterMap, false),
        ] {
            outputs.push(success_bytes(&page(state)));
            if tap {
                outputs.push(success(""));
            }
        }
        let steps = outputs.len();
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager =
            DeviceManager::with_runner(directory.path().join("exploration.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(exploration_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();

        let mut completed_before_return = 0;
        for _ in 0..11 {
            let session = manager.advance_activity().await.unwrap();
            if session.current_state == Some(PageState::Reward) {
                completed_before_return = completed_before_return.max(session.completed_runs);
            }
        }

        let session = manager.state.read().await.activity_session.clone();
        assert_eq!(completed_before_return, 0);
        assert_eq!(session.completed_runs, 1);
        assert_eq!(session.status, TaskStatus::Completed);
        let calls = runner.calls().await;
        assert_eq!(calls.len(), steps);
        let taps = swipes(&calls);
        assert_eq!(taps.len(), 6);
        // The fourth tap is the first calibrated normal target; no other target is ever tapped.
        let point = |args: &Vec<String>| {
            let swipe = args.iter().position(|arg| arg == "swipe").unwrap();
            args[swipe + 1..swipe + 3].to_vec()
        };
        assert_eq!(point(&taps[3]), strings(&["10", "8"]));
        assert!(!taps.iter().any(|args| point(args) == strings(&["12", "8"])));
    }

    #[tokio::test]
    async fn hard_exploration_waits_after_a_target_tap_and_retries_only_after_resume() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let mark = [200, 30, 30];
        let two_tone = |top_right: [u8; 3]| {
            let image = DynamicImage::ImageRgb8(ImageBuffer::from_fn(16, 16, |x, y| {
                Rgb(match (x < 8, y < 8) {
                    (true, _) => [240, 120, 10],
                    (false, true) => top_right,
                    (false, false) => mark,
                })
            }));
            let mut bytes = Cursor::new(Vec::new());
            image.write_to(&mut bytes, ImageFormat::Png).unwrap();
            bytes.into_inner()
        };
        // Both target markers visible, then only slot 1's while the character walks over slot 0.
        let both = two_tone(mark);
        let walking = two_tone([30, 30, 200]);
        let mut pages = exploration_pages();
        pages[3].1 = both.clone();
        let mut config = exploration_config(&pages);
        let half = |left, top, width, height| {
            extract_feature(
                &both,
                Rect {
                    left,
                    top,
                    width,
                    height,
                },
            )
            .unwrap()
        };
        config.states[3].features = vec![half(0, 0, 8, 16)];
        let exploration = config.exploration.as_mut().unwrap();
        exploration.targets[0].features = vec![half(8, 0, 8, 8)];
        // Two legal pixels: a retried tap must land on a different final point than the last one.
        exploration.targets[0].action = Rect {
            left: 9,
            top: 8,
            width: 2,
            height: 1,
        };
        exploration.targets[1].features = vec![half(8, 8, 8, 8)];
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&pages[0].1),
            success(""),
            success_bytes(&pages[1].1),
            success(""),
            success_bytes(&pages[2].1),
            success(""),
            success_bytes(&both),
            success(""),
            success_bytes(&walking),
            success_bytes(&both),
            success_bytes(&both),
            success(""),
        ]));
        let manager = DeviceManager::with_runner(
            directory.path().join("exploration-walk.json"),
            runner.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
        for _ in 0..5 {
            manager.advance_activity().await.unwrap();
        }
        let point = |args: &Vec<String>| {
            let swipe = args.iter().position(|arg| arg == "swipe").unwrap();
            args[swipe + 1..swipe + 3].to_vec()
        };
        let taps = swipes(&runner.calls().await);
        assert_eq!(taps.len(), 4);
        assert!(!taps.iter().any(|args| point(args) == strings(&["12", "8"])));

        // A missed tap is only retried after the user pauses and confirms the chapter map again.
        manager.pause_activity("用户暂停").await;
        manager.resume_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        let taps = swipes(&runner.calls().await);
        assert_eq!(taps.len(), 5);
        assert_ne!(point(&taps[4]), point(&taps[3]));
        assert!(
            [strings(&["9", "8"]), strings(&["10", "8"])].contains(&point(&taps[4])),
            "the retry stays inside the first target's click area"
        );
    }

    async fn run_exploration_until_pause(
        name: &str,
        config: ActivityConfig,
        frames: &[Vec<u8>],
    ) -> (ActivitySession, usize) {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        for (index, frame) in frames.iter().enumerate() {
            outputs.push(success_bytes(frame));
            if index + 1 < frames.len() {
                outputs.push(success(""));
            }
        }
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager = DeviceManager::with_runner(directory.path().join(name), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
        let mut session = manager.state.read().await.activity_session.clone();
        for _ in frames {
            session = manager.advance_activity().await.unwrap();
        }
        (session, swipes(&runner.calls().await).len())
    }

    /// A 16x16 chapter map with optional 4x4 squares: a white target marker and a dark chest.
    fn chapter_map(marker: Option<(u32, u32)>, chest: bool) -> Vec<u8> {
        let mut image = ImageBuffer::from_pixel(16, 16, Rgb([240, 120, 10]));
        let mut square = |left: u32, top: u32, color: [u8; 3]| {
            for y in top..top + 4 {
                for x in left..left + 4 {
                    image.put_pixel(x, y, Rgb(color));
                }
            }
        };
        if let Some((left, top)) = marker {
            square(left, top, [250, 250, 250]);
        }
        if chest {
            square(12, 12, [20, 20, 20]);
        }
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    /// Exploration config that finds targets by marker search instead of fixed slots.
    fn marker_exploration_config(pages: &[(PageState, Vec<u8>)]) -> ActivityConfig {
        let mut config = exploration_config(pages);
        let exploration = config.exploration.as_mut().unwrap();
        exploration.targets.clear();
        exploration.markers = vec![TargetMarker {
            name: "普通目标".into(),
            feature: extract_feature(
                &chapter_map(Some((2, 2)), false),
                Rect {
                    left: 2,
                    top: 2,
                    width: 4,
                    height: 4,
                },
            )
            .unwrap(),
        }];
        exploration.search_area = Some(Rect {
            left: 0,
            top: 0,
            width: 16,
            height: 16,
        });
        let chest = Rect {
            left: 12,
            top: 12,
            width: 4,
            height: 4,
        };
        exploration.chapter_end = Some(FeatureAction {
            features: vec![extract_feature(&chapter_map(None, true), chest).unwrap()],
            action: Some(chest),
        });
        config
    }

    async fn run_exploration_script(
        name: &str,
        config: ActivityConfig,
        target_runs: u32,
        script: &[(Vec<u8>, bool)],
    ) -> (ActivitySession, Vec<Vec<String>>) {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        for (frame, tap) in script {
            outputs.push(success_bytes(frame));
            if *tap {
                outputs.push(success(""));
            }
        }
        let steps = outputs.len();
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager = DeviceManager::with_runner(directory.path().join(name), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager
            .start_activity("config".into(), target_runs)
            .await
            .unwrap();
        for _ in script {
            manager.advance_activity().await.unwrap();
        }
        let calls = runner.calls().await;
        assert_eq!(calls.len(), steps, "every queued output is consumed");
        (
            manager.state.read().await.activity_session.clone(),
            swipes(&calls),
        )
    }

    fn tap_point(args: &[String]) -> (u32, u32) {
        let swipe = args.iter().position(|arg| arg == "swipe").unwrap();
        (
            args[swipe + 1].parse().unwrap(),
            args[swipe + 2].parse().unwrap(),
        )
    }

    fn inside(point: (u32, u32), left: u32, top: u32) -> bool {
        (left..left + 4).contains(&point.0) && (top..top + 4).contains(&point.1)
    }

    #[tokio::test]
    async fn hard_exploration_follows_a_moving_marker_and_re_enters_after_the_chapter_end() {
        let pages = exploration_pages();
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let script = vec![
            (page(PageState::ActivityEntry), true),
            (page(PageState::StageEntry), true),
            (page(PageState::ChapterEntry), true),
            (chapter_map(Some((2, 2)), false), true),
            // Still walking: the marker moved but no second tap is sent.
            (chapter_map(Some((3, 2)), false), false),
            (page(PageState::BattleReady), true),
            (page(PageState::Battling), false),
            (page(PageState::Reward), true),
            // Settled once; the map scrolled so the next target sits elsewhere.
            (chapter_map(Some((9, 6)), false), true),
            (page(PageState::BattleReady), true),
            (page(PageState::Battling), false),
            (page(PageState::Reward), true),
            // No target left: tap the chest, then enter the chapter again.
            (chapter_map(None, true), true),
            (chapter_map(None, true), false),
            (page(PageState::ChapterEntry), true),
            (chapter_map(Some((5, 8)), false), true),
            (page(PageState::BattleReady), true),
            (page(PageState::Battling), false),
            (page(PageState::Reward), true),
            (chapter_map(Some((1, 1)), false), false),
        ];

        let (session, taps) = run_exploration_script(
            "exploration-markers.json",
            marker_exploration_config(&pages),
            3,
            &script,
        )
        .await;

        assert_eq!(session.completed_runs, 3);
        assert_eq!(session.status, TaskStatus::Completed);
        assert_eq!(taps.len(), 14);
        assert!(inside(tap_point(&taps[3]), 2, 2));
        assert!(inside(tap_point(&taps[6]), 9, 6));
        assert!(inside(tap_point(&taps[9]), 12, 12));
        assert!(inside(tap_point(&taps[11]), 5, 8));
    }

    #[tokio::test]
    async fn hard_exploration_pauses_without_input_when_two_markers_claim_one_target() {
        let pages = exploration_pages();
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let mut config = marker_exploration_config(&pages);
        let exploration = config.exploration.as_mut().unwrap();
        let mut boss = exploration.markers[0].clone();
        boss.name = "首领".into();
        exploration.markers.push(boss);
        let script = vec![
            (page(PageState::ActivityEntry), true),
            (page(PageState::StageEntry), true),
            (page(PageState::ChapterEntry), true),
            (chapter_map(Some((6, 6)), false), false),
        ];

        let (session, taps) =
            run_exploration_script("exploration-ambiguous.json", config, 1, &script).await;

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("不唯一"));
        assert_eq!(taps.len(), 3);
    }

    #[tokio::test]
    async fn hard_exploration_never_counts_defeats_and_pauses_at_the_failure_limit() {
        let mut pages = exploration_pages();
        pages.push((PageState::Defeat, solid_png([10, 240, 240])));
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let mut config = marker_exploration_config(&pages);
        config.exploration.as_mut().unwrap().failure_limit = 2;
        let script = vec![
            (page(PageState::ActivityEntry), true),
            (page(PageState::StageEntry), true),
            (page(PageState::ChapterEntry), true),
            (chapter_map(Some((2, 2)), false), true),
            (page(PageState::BattleReady), true),
            (page(PageState::Battling), false),
            (page(PageState::Defeat), true),
            (chapter_map(Some((2, 2)), false), true),
            (page(PageState::BattleReady), true),
            (page(PageState::Battling), false),
            // Second consecutive defeat reaches the limit: paused before tapping.
            (page(PageState::Defeat), false),
        ];

        let (session, taps) =
            run_exploration_script("exploration-defeat.json", config, 5, &script).await;

        assert_eq!(session.completed_runs, 0);
        assert_eq!(session.consecutive_failures, 2);
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("连续失败"));
        assert_eq!(taps.len(), 8);
    }

    #[tokio::test]
    async fn hard_exploration_pauses_when_neither_a_marker_nor_the_chest_is_trusted() {
        let pages = exploration_pages();
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let script = vec![
            (page(PageState::ActivityEntry), true),
            (page(PageState::StageEntry), true),
            (page(PageState::ChapterEntry), true),
            (chapter_map(None, false), false),
        ];

        let (session, taps) = run_exploration_script(
            "exploration-empty.json",
            marker_exploration_config(&pages),
            1,
            &script,
        )
        .await;

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(
            session
                .pause_reason
                .unwrap()
                .message
                .contains("章节结束宝箱")
        );
        assert_eq!(taps.len(), 3);
    }

    #[tokio::test]
    async fn hard_exploration_leaves_an_empty_chapter_map_and_enters_the_chapter_again() {
        let pages = exploration_pages();
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let mut config = marker_exploration_config(&pages);
        config.exploration.as_mut().unwrap().chapter_end = None;
        let leave = Rect {
            left: 0,
            top: 12,
            width: 4,
            height: 4,
        };
        config.navigation.edges.push(NavigationEdge {
            from: PageRef::State(PageState::ChapterMap),
            to: PageRef::State(PageState::ChapterEntry),
            action: leave,
            click_delay: None,
            press_duration: None,
        });
        // The exit confirmation only belongs to the chapter map.
        let confirm = solid_png([90, 30, 160]);
        config.known_popups.push(KnownPopup {
            name: "退出确认".into(),
            features: vec![whole_frame_feature(&confirm)],
            close_action: Rect {
                left: 8,
                top: 8,
                width: 4,
                height: 4,
            },
            click_delay: None,
            press_duration: None,
            page: Some(PopupScope::Page(PageRef::State(PageState::ChapterMap))),
        });
        let script = vec![
            (page(PageState::ActivityEntry), true),
            (page(PageState::StageEntry), true),
            (page(PageState::ChapterEntry), true),
            (chapter_map(Some((2, 2)), false), true),
            (page(PageState::BattleReady), true),
            (page(PageState::Battling), false),
            (page(PageState::Reward), true),
            // Nothing left in view: tap the calibrated exit and confirm it.
            (chapter_map(None, false), true),
            (confirm.clone(), false),
            (confirm.clone(), true),
            (page(PageState::ChapterEntry), true),
            (chapter_map(Some((5, 8)), false), true),
            (page(PageState::BattleReady), true),
            (page(PageState::Battling), false),
            (page(PageState::Reward), true),
            (chapter_map(Some((1, 1)), false), false),
        ];

        let (session, taps) =
            run_exploration_script("exploration-leave.json", config, 2, &script).await;

        assert_eq!(session.completed_runs, 2);
        assert_eq!(session.status, TaskStatus::Completed);
        assert_eq!(taps.len(), 12);
        assert!(inside(tap_point(&taps[6]), 0, 12));
        assert!(inside(tap_point(&taps[7]), 8, 8));
        assert!(inside(tap_point(&taps[9]), 5, 8));
    }

    #[tokio::test]
    async fn hard_exploration_waits_after_leaving_instead_of_tapping_the_exit_again() {
        let pages = exploration_pages();
        let mut config = marker_exploration_config(&pages);
        config.exploration.as_mut().unwrap().chapter_end = None;
        config.navigation.edges.push(NavigationEdge {
            from: PageRef::State(PageState::ChapterMap),
            to: PageRef::State(PageState::ChapterEntry),
            action: Rect {
                left: 0,
                top: 12,
                width: 4,
                height: 4,
            },
            click_delay: None,
            press_duration: None,
        });
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let script = vec![
            (page(PageState::ActivityEntry), true),
            (page(PageState::StageEntry), true),
            (page(PageState::ChapterEntry), true),
            (chapter_map(None, false), true),
            // Still on the map while the exit animates: no second tap.
            (chapter_map(None, false), false),
            (chapter_map(Some((2, 2)), false), false),
        ];

        let (session, taps) =
            run_exploration_script("exploration-leave-wait.json", config, 1, &script).await;

        assert_ne!(session.status, TaskStatus::Paused);
        assert_eq!(taps.len(), 4);
        assert!(inside(tap_point(&taps[3]), 0, 12));
    }

    #[tokio::test]
    async fn hard_exploration_pauses_when_the_chapter_is_still_empty_after_re_entering() {
        let pages = exploration_pages();
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let mut config = marker_exploration_config(&pages);
        config.exploration.as_mut().unwrap().chapter_end = None;
        config.navigation.edges.push(NavigationEdge {
            from: PageRef::State(PageState::ChapterMap),
            to: PageRef::State(PageState::ChapterEntry),
            action: Rect {
                left: 0,
                top: 12,
                width: 4,
                height: 4,
            },
            click_delay: None,
            press_duration: None,
        });
        let script = vec![
            (page(PageState::ActivityEntry), true),
            (page(PageState::StageEntry), true),
            (page(PageState::ChapterEntry), true),
            (chapter_map(None, false), true),
            (page(PageState::ChapterEntry), true),
            // Entered again and still nothing to fight: pause before leaving a second time.
            (chapter_map(None, false), false),
        ];

        let (session, taps) =
            run_exploration_script("exploration-leave-empty.json", config, 1, &script).await;

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("重新进入"));
        assert_eq!(taps.len(), 5);
    }

    #[tokio::test]
    async fn hard_exploration_completes_the_last_run_on_a_map_with_nothing_left_to_tap() {
        let pages = exploration_pages();
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let mut config = marker_exploration_config(&pages);
        config.exploration.as_mut().unwrap().chapter_end = None;
        let script = vec![
            (page(PageState::ActivityEntry), true),
            (page(PageState::StageEntry), true),
            (page(PageState::ChapterEntry), true),
            (chapter_map(Some((2, 2)), false), true),
            (page(PageState::BattleReady), true),
            (page(PageState::Battling), false),
            (page(PageState::Reward), true),
            (chapter_map(None, false), false),
        ];

        let (session, taps) =
            run_exploration_script("exploration-last-run.json", config, 1, &script).await;

        assert_eq!(session.completed_runs, 1);
        assert_eq!(session.status, TaskStatus::Completed);
        assert_eq!(taps.len(), 6);
    }

    #[tokio::test]
    async fn hard_exploration_accepts_up_to_two_hundred_runs_but_realm_raid_stays_at_thirty() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("exploration-runs.json"), runner);
        manager.set_adb_path(adb_path).await.unwrap();
        let pages = exploration_pages();
        manager
            .save_activity_config(exploration_config(&pages))
            .await
            .unwrap();
        assert_eq!(
            manager
                .start_activity("config".into(), 201)
                .await
                .unwrap_err()
                .code,
            "ACTIVITY_TARGET_RUNS_INVALID"
        );
        assert_eq!(
            manager
                .start_activity("config".into(), 200)
                .await
                .unwrap()
                .target_runs,
            200
        );
    }

    #[tokio::test]
    async fn hard_exploration_pauses_without_input_on_the_wrong_chapter_or_difficulty() {
        let pages = exploration_pages();
        let mut config = exploration_config(&pages);
        // The hard-difficulty gate was calibrated on a different frame than the popup shown now.
        config.exploration.as_mut().unwrap().chapter_requirements[1] =
            config.states[0].features[0].clone();
        let frames: Vec<_> = pages[..3].iter().map(|(_, png)| png.clone()).collect();

        let (session, taps) =
            run_exploration_until_pause("exploration-difficulty.json", config, &frames).await;

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(
            session
                .pause_reason
                .unwrap()
                .message
                .contains("困难第 28 章")
        );
        assert_eq!(taps, 2);
    }

    #[tokio::test]
    async fn hard_exploration_pauses_without_input_when_chapter_28_entry_is_missing() {
        let pages = exploration_pages();
        let mut config = exploration_config(&pages);
        config.exploration.as_mut().unwrap().chapter_entry = config.states[0].features.clone();
        let frames: Vec<_> = pages[..2].iter().map(|(_, png)| png.clone()).collect();

        let (session, taps) =
            run_exploration_until_pause("exploration-entry.json", config, &frames).await;

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(
            session
                .pause_reason
                .unwrap()
                .message
                .contains("第 28 章入口")
        );
        assert_eq!(taps, 1);
    }

    #[tokio::test]
    async fn hard_exploration_pauses_without_input_when_no_target_is_trusted() {
        let pages = exploration_pages();
        let mut config = exploration_config(&pages);
        for target in &mut config.exploration.as_mut().unwrap().targets {
            target.features[0].signature = config.states[0].features[0].signature.clone();
        }
        let frames: Vec<_> = pages[..4].iter().map(|(_, png)| png.clone()).collect();

        let (session, taps) =
            run_exploration_until_pause("exploration-target.json", config, &frames).await;

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("可信目标"));
        assert_eq!(taps, 3);
    }

    #[tokio::test]
    async fn hard_exploration_pauses_before_tapping_when_stamina_runs_out() {
        let pages = exploration_pages();
        let mut config = exploration_config(&pages);
        let chapter_map = config.exploration.as_ref().unwrap().targets[0]
            .features
            .clone();
        config
            .exploration
            .as_mut()
            .unwrap()
            .pause_conditions
            .push(RealmRaidPauseCondition {
                name: "体力不足".into(),
                features: chapter_map,
            });
        let frames: Vec<_> = pages[..4].iter().map(|(_, png)| png.clone()).collect();

        let (session, taps) =
            run_exploration_until_pause("exploration-stamina.json", config, &frames).await;

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("体力不足"));
        assert_eq!(taps, 3);
    }

    /// Starts a hard exploration task on a fake clock; `frames` pairs each capture with
    /// whether a tap follows it.
    async fn exploration_on_fake_clock(
        directory: &tempfile::TempDir,
        frames: &[(Vec<u8>, bool)],
    ) -> (DeviceManager, Arc<FakeRunner>, Arc<FakeActivityRuntime>) {
        let pages = exploration_pages();
        let mut outputs = Vec::new();
        for (frame, tapped) in frames {
            outputs.push(success_bytes(frame));
            if *tapped {
                outputs.push(success(""));
            }
        }
        let runtime = Arc::new(FakeActivityRuntime::new(5));
        let (manager, runner) = navigation_session(
            directory,
            exploration_config(&pages),
            outputs,
            Some(runtime.clone()),
        )
        .await;
        (manager, runner, runtime)
    }

    #[tokio::test]
    async fn hard_exploration_retries_a_missed_target_once_after_the_character_stops() {
        let directory = tempfile::tempdir().unwrap();
        let pages = exploration_pages();
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let map = page(PageState::ChapterMap);
        let frames = [
            (page(PageState::ActivityEntry), true),
            (page(PageState::StageEntry), true),
            (page(PageState::ChapterEntry), true),
            (map.clone(), true),
            (map.clone(), false),
            (map.clone(), true),
            (map.clone(), false),
            (page(PageState::BattleReady), true),
        ];
        let mut outputs = Vec::new();
        for (frame, tapped) in &frames {
            outputs.push(success_bytes(frame));
            if *tapped {
                outputs.push(success(""));
            }
        }
        // A tap area wide enough for the retry to land on a different final point.
        let mut config = exploration_config(&pages);
        config.exploration.as_mut().unwrap().targets[0].action = Rect {
            left: 8,
            top: 8,
            width: 4,
            height: 4,
        };
        let runtime = Arc::new(FakeActivityRuntime::new(5));
        let (manager, runner) =
            navigation_session(&directory, config, outputs, Some(runtime.clone())).await;
        for _ in 0..4 {
            manager.advance_activity().await.unwrap();
        }
        assert_eq!(swipe_count(&runner).await, 4);

        // Still walking: no second tap before the retry delay.
        runtime.advance(CHAPTER_MAP_RETRY_AFTER - Duration::from_millis(1));
        manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 4);

        // Still on the map once the character has stopped: search and tap once more.
        runtime.advance(Duration::from_millis(1));
        manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 5);

        // Only one retry per map arrival.
        runtime.advance(CHAPTER_MAP_RETRY_AFTER * 2);
        let waiting = manager.advance_activity().await.unwrap();
        assert_ne!(waiting.status, TaskStatus::Paused);
        assert_eq!(swipe_count(&runner).await, 5);

        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.current_state, Some(PageState::BattleReady));
        assert_eq!(swipe_count(&runner).await, 6);
    }

    #[tokio::test]
    async fn hard_exploration_leaves_and_re_enters_when_the_retry_starts_no_battle_either() {
        let directory = tempfile::tempdir().unwrap();
        let pages = exploration_pages();
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let mut config = marker_exploration_config(&pages);
        config.exploration.as_mut().unwrap().chapter_end = None;
        config.navigation.edges.push(NavigationEdge {
            from: PageRef::State(PageState::ChapterMap),
            to: PageRef::State(PageState::ChapterEntry),
            action: Rect {
                left: 0,
                top: 12,
                width: 4,
                height: 4,
            },
            click_delay: None,
            press_duration: None,
        });
        // A marker that never starts a battle, like a false match on an empty map.
        let map = chapter_map(Some((2, 2)), false);
        let frames = [
            (page(PageState::ActivityEntry), true),
            (page(PageState::StageEntry), true),
            (page(PageState::ChapterEntry), true),
            (map.clone(), true),
            (map.clone(), true),
            (map.clone(), true),
            (page(PageState::ChapterEntry), true),
            (map.clone(), true),
            (map.clone(), true),
            (map.clone(), false),
        ];
        let mut outputs = Vec::new();
        for (frame, tapped) in &frames {
            outputs.push(success_bytes(frame));
            if *tapped {
                outputs.push(success(""));
            }
        }
        let runtime = Arc::new(FakeActivityRuntime::new(5));
        let (manager, runner) =
            navigation_session(&directory, config, outputs, Some(runtime.clone())).await;
        for _ in 0..4 {
            manager.advance_activity().await.unwrap();
        }
        // The retry 15 s after the first tap.
        runtime.advance(CHAPTER_MAP_RETRY_AFTER);
        manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 5);

        // The retry started no battle either: leave the chapter instead of waiting to time out.
        runtime.advance(CHAPTER_MAP_RETRY_AFTER);
        let leaving = manager.advance_activity().await.unwrap();
        assert_eq!(leaving.last_safe_action, Some(SafeAction::ExplorationLeave));
        let calls = swipes(&runner.calls().await);
        assert_eq!(calls.len(), 6);
        assert!(inside(tap_point(&calls[5]), 0, 12));

        // Enter again; the same miss after re-entering pauses instead of leaving again.
        manager.advance_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        runtime.advance(CHAPTER_MAP_RETRY_AFTER);
        manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 9);
        runtime.advance(CHAPTER_MAP_RETRY_AFTER);
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("重新进入"));
        assert_eq!(swipe_count(&runner).await, 9);
    }

    #[tokio::test]
    async fn hard_exploration_never_retries_leaving_the_chapter() {
        let directory = tempfile::tempdir().unwrap();
        let pages = exploration_pages();
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        let mut config = marker_exploration_config(&pages);
        config.exploration.as_mut().unwrap().chapter_end = None;
        config.navigation.edges.push(NavigationEdge {
            from: PageRef::State(PageState::ChapterMap),
            to: PageRef::State(PageState::ChapterEntry),
            action: Rect {
                left: 0,
                top: 12,
                width: 4,
                height: 4,
            },
            click_delay: None,
            press_duration: None,
        });
        let frames = [
            (page(PageState::ActivityEntry), true),
            (page(PageState::StageEntry), true),
            (page(PageState::ChapterEntry), true),
            (chapter_map(None, false), true),
            (chapter_map(None, false), false),
        ];
        let mut outputs = Vec::new();
        for (frame, tapped) in &frames {
            outputs.push(success_bytes(frame));
            if *tapped {
                outputs.push(success(""));
            }
        }
        let runtime = Arc::new(FakeActivityRuntime::new(5));
        let (manager, runner) =
            navigation_session(&directory, config, outputs, Some(runtime.clone())).await;
        for _ in 0..4 {
            manager.advance_activity().await.unwrap();
        }
        runtime.advance(CHAPTER_MAP_RETRY_AFTER * 2);
        let session = manager.advance_activity().await.unwrap();
        assert_ne!(session.status, TaskStatus::Paused);
        assert_eq!(swipe_count(&runner).await, 4);
    }

    fn battle_flicker_frames(tail: &[(PageState, bool)]) -> Vec<(Vec<u8>, bool)> {
        let pages = exploration_pages();
        let page = |state: PageState| {
            pages
                .iter()
                .find(|(candidate, _)| *candidate == state)
                .unwrap()
                .1
                .clone()
        };
        [
            (PageState::ActivityEntry, true),
            (PageState::StageEntry, true),
            (PageState::ChapterEntry, true),
            (PageState::ChapterMap, true),
            (PageState::BattleReady, true),
            (PageState::Battling, false),
        ]
        .iter()
        .chain(tail)
        .map(|(state, tapped)| (page(*state), *tapped))
        .collect()
    }

    #[tokio::test]
    async fn an_out_of_flow_page_during_a_battle_waits_without_input_within_the_grace() {
        let directory = tempfile::tempdir().unwrap();
        // A battle effect briefly recognized as the explore map, then the battle ends normally.
        let frames = battle_flicker_frames(&[
            (PageState::StageEntry, false),
            (PageState::StageEntry, false),
            (PageState::Battling, false),
            (PageState::StageEntry, false),
            (PageState::Reward, true),
        ]);
        let (manager, runner, runtime) = exploration_on_fake_clock(&directory, &frames).await;
        for _ in 0..6 {
            manager.advance_activity().await.unwrap();
        }
        assert_eq!(swipe_count(&runner).await, 5);

        let waiting = manager.advance_activity().await.unwrap();
        assert_ne!(waiting.status, TaskStatus::Paused);
        assert_eq!(
            waiting.last_event.map(|event| event.kind),
            Some("waitingForTransition".to_owned())
        );
        runtime.advance(TRANSITION_GRACE - Duration::from_millis(1));
        let still_waiting = manager.advance_activity().await.unwrap();
        assert_ne!(still_waiting.status, TaskStatus::Paused);

        // Back in the battle: the grace restarts for the next flicker.
        manager.advance_activity().await.unwrap();
        runtime.advance(Duration::from_millis(1));
        let flicker = manager.advance_activity().await.unwrap();
        assert_ne!(flicker.status, TaskStatus::Paused);
        assert_eq!(swipe_count(&runner).await, 5);

        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.current_state, Some(PageState::Reward));
        assert_eq!(swipe_count(&runner).await, 6);
    }

    #[tokio::test]
    async fn an_out_of_flow_page_that_outlasts_the_grace_is_handled_as_before() {
        let directory = tempfile::tempdir().unwrap();
        let frames = battle_flicker_frames(&[
            (PageState::StageEntry, false),
            (PageState::StageEntry, false),
        ]);
        let (manager, runner, runtime) = exploration_on_fake_clock(&directory, &frames).await;
        for _ in 0..7 {
            manager.advance_activity().await.unwrap();
        }
        assert_eq!(swipe_count(&runner).await, 5);
        runtime.advance(TRANSITION_GRACE);
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert_eq!(
            session.pause_reason.unwrap().message,
            "当前页面没有通往任务所需页面的跳转"
        );
        assert_eq!(swipe_count(&runner).await, 5);
    }

    #[tokio::test]
    async fn hard_exploration_pauses_without_input_on_an_unknown_frame() {
        let directory = tempfile::tempdir().unwrap();
        let pages = exploration_pages();
        let unknown = solid_png([128, 128, 128]);
        let mut frames: Vec<_> = pages[..4]
            .iter()
            .map(|(_, png)| (png.clone(), true))
            .collect();
        frames.push((unknown.clone(), false));
        frames.push((unknown.clone(), false));
        frames.push((unknown, false));
        let (manager, runner, runtime) = exploration_on_fake_clock(&directory, &frames).await;
        for _ in 0..4 {
            manager.advance_activity().await.unwrap();
        }

        // After a tap, an unknown frame is a transition: wait without input.
        let waiting = manager.advance_activity().await.unwrap();
        assert_ne!(waiting.status, TaskStatus::Paused);
        assert_eq!(
            waiting.last_event.map(|event| event.kind),
            Some("waitingForTransition".to_owned())
        );

        runtime.advance(TRANSITION_GRACE - Duration::from_millis(1));
        let still_waiting = manager.advance_activity().await.unwrap();
        assert_ne!(still_waiting.status, TaskStatus::Paused);

        // Still unknown once the grace window has passed: pause, still without input.
        runtime.advance(Duration::from_millis(1));
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert_eq!(session.pause_reason.unwrap().message, "lowConfidence");
        assert_eq!(swipe_count(&runner).await, 4);
    }

    #[tokio::test]
    async fn an_unknown_frame_pauses_at_once_before_any_tap_and_right_after_resume() {
        let directory = tempfile::tempdir().unwrap();
        let unknown = solid_png([128, 128, 128]);
        let (manager, runner, _) =
            exploration_on_fake_clock(&directory, &[(unknown.clone(), false)]).await;
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert_eq!(session.pause_reason.unwrap().message, "lowConfidence");
        assert_eq!(swipe_count(&runner).await, 0);

        let directory = tempfile::tempdir().unwrap();
        let pages = exploration_pages();
        let frames = [
            (pages[0].1.clone(), true),
            (pages[1].1.clone(), false),
            (unknown, false),
        ];
        let (manager, runner, _) = exploration_on_fake_clock(&directory, &frames).await;
        manager.advance_activity().await.unwrap();
        manager.pause_activity("用户暂停").await;
        manager.resume_activity().await.unwrap();
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert_eq!(session.pause_reason.unwrap().message, "lowConfidence");
        assert_eq!(swipe_count(&runner).await, 1);
    }

    #[tokio::test]
    async fn hard_exploration_continues_when_a_page_follows_the_transition_frame() {
        let directory = tempfile::tempdir().unwrap();
        let pages = exploration_pages();
        let unknown = solid_png([128, 128, 128]);
        let mut frames: Vec<_> = pages[..4]
            .iter()
            .map(|(_, png)| (png.clone(), true))
            .collect();
        frames.push((unknown.clone(), false));
        frames.push((pages[4].1.clone(), true));
        frames.push((unknown, false));
        let (manager, runner, runtime) = exploration_on_fake_clock(&directory, &frames).await;
        for _ in 0..5 {
            manager.advance_activity().await.unwrap();
        }
        runtime.advance(TRANSITION_GRACE - Duration::from_secs(1));

        let ready = manager.advance_activity().await.unwrap();
        assert_ne!(ready.status, TaskStatus::Paused);
        assert_eq!(ready.current_state, Some(PageState::BattleReady));
        assert_ne!(
            ready.last_event.map(|event| event.kind),
            Some("waitingForTransition".to_owned())
        );
        assert_eq!(swipe_count(&runner).await, 5);

        // A recognized page restarts the window, so the next transition gets a full one.
        runtime.advance(Duration::from_secs(5));
        let next = manager.advance_activity().await.unwrap();
        assert_ne!(next.status, TaskStatus::Paused);
        assert_eq!(swipe_count(&runner).await, 5);
    }

    #[tokio::test]
    async fn resume_requires_a_fresh_uniquely_recognized_frame() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&pages[0].1),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("resume.json"), runner.clone());
        manager.set_adb_path(adb_path.clone()).await.unwrap();
        manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
        manager.pause_activity("用户暂停").await;
        let resumed = manager.resume_activity().await.unwrap();
        assert_eq!(resumed.status, TaskStatus::Navigating);
        assert_eq!(resumed.current_state, Some(PageState::ActivityEntry));
        assert_eq!(
            runner.calls().await[2],
            strings(&["-s", "emulator-5554", "exec-out", "screencap", "-p"])
        );

        let unknown = solid_png([60, 60, 60]);
        let unsafe_runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&unknown),
        ]));
        let unsafe_manager =
            DeviceManager::with_runner(directory.path().join("unsafe-resume.json"), unsafe_runner);
        unsafe_manager.set_adb_path(adb_path).await.unwrap();
        unsafe_manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        unsafe_manager
            .start_activity("config".into(), 1)
            .await
            .unwrap();
        unsafe_manager.pause_activity("用户暂停").await;
        assert_eq!(
            unsafe_manager.resume_activity().await.unwrap_err().code,
            "ACTIVITY_RESUME_UNSAFE"
        );
        assert_eq!(
            unsafe_manager.state.read().await.activity_session.status,
            TaskStatus::Paused
        );
    }

    #[tokio::test]
    async fn fake_clock_expires_the_activity_deadline_without_waiting_or_input() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ]));
        let runtime = Arc::new(FakeActivityRuntime::new(11));
        let manager = DeviceManager::with_runner_and_activity_runtime(
            directory.path().join("config.json"),
            runner.clone(),
            runtime.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
        runtime.advance(Duration::from_secs(61));

        assert_eq!(
            manager.advance_activity().await.unwrap().status,
            TaskStatus::Paused
        );
        assert_eq!(runner.calls().await.len(), 2);
    }

    struct StableWaitFixture {
        directory: tempfile::TempDir,
        runner: Arc<FakeRunner>,
        runtime: Arc<FakeActivityRuntime>,
        manager: DeviceManager,
        pages: Vec<(PageState, Vec<u8>)>,
    }

    fn stable_wait_manager(tail: Vec<CommandOutput>) -> StableWaitFixture {
        let directory = tempfile::tempdir().unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        outputs.extend(tail);
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let runtime = Arc::new(FakeActivityRuntime::new(17));
        let manager = DeviceManager::with_runner_and_activity_runtime(
            directory.path().join("config.json"),
            runner.clone(),
            runtime.clone(),
        );
        StableWaitFixture {
            directory,
            runner,
            runtime,
            manager,
            pages,
        }
    }

    async fn start_stable_wait_session(
        directory: &tempfile::TempDir,
        manager: &DeviceManager,
        pages: &[(PageState, Vec<u8>)],
        popup: Option<&[u8]>,
    ) {
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        manager.set_adb_path(adb_path).await.unwrap();
        let mut config = activity_config(pages);
        config.states[0].require_stable = true;
        if let Some(popup) = popup {
            let region = Rect {
                left: 0,
                top: 0,
                width: 16,
                height: 16,
            };
            config.known_popups.push(KnownPopup {
                name: "popup".into(),
                features: vec![extract_feature(popup, region).unwrap()],
                close_action: Rect {
                    left: 1,
                    top: 1,
                    width: 4,
                    height: 4,
                },
                click_delay: None,
                press_duration: None,
                page: None,
            });
        }
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
    }

    #[tokio::test]
    async fn a_black_frame_breaks_popup_confirmation() {
        let popup = solid_png([120, 120, 120]);
        let fixture = stable_wait_manager(vec![
            success_bytes(&popup),
            success_bytes(&solid_png([0, 0, 0])),
            success_bytes(&popup),
            success_bytes(&popup),
            success(""),
        ]);
        let manager = &fixture.manager;
        start_stable_wait_session(&fixture.directory, manager, &fixture.pages, Some(&popup)).await;

        for _ in 0..3 {
            manager.advance_activity().await.unwrap();
            assert_eq!(swipe_count(&fixture.runner).await, 0);
        }
        manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&fixture.runner).await, 1);
    }

    #[tokio::test]
    async fn loading_frames_after_a_page_tap_never_close_a_global_popup() {
        let popup = solid_png([120, 120, 120]);
        let entry = solid_png([240, 10, 10]);
        let StableWaitFixture {
            directory,
            runner,
            runtime,
            manager,
            pages,
        } = stable_wait_manager(vec![
            success_bytes(&entry),
            success_bytes(&entry),
            success(""),
            // The next page is still loading and looks like the popup on consecutive frames.
            success_bytes(&popup),
            success_bytes(&popup),
            success_bytes(&popup),
            success_bytes(&popup),
            success(""),
        ]);
        start_stable_wait_session(&directory, &manager, &pages, Some(&popup)).await;

        manager.advance_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 1, "the page action was tapped");

        for _ in 0..2 {
            let session = manager.advance_activity().await.unwrap();
            assert_ne!(session.status, TaskStatus::Paused);
        }
        assert_eq!(swipe_count(&runner).await, 1, "no popup tap while loading");

        // A popup still shown after the loading window is closed as usual.
        runtime.advance(super::POPUP_AFTER_TAP_DELAY);
        manager.advance_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        let calls = runner.calls().await;
        let taps: Vec<_> = calls
            .iter()
            .filter(|args| args.iter().any(|arg| arg == "swipe"))
            .collect();
        assert_eq!(taps.len(), 2);
        assert!(inside(tap_point(taps[1]), 1, 1));
    }

    #[tokio::test]
    async fn a_page_requiring_stability_acts_only_after_two_matching_frames() {
        let StableWaitFixture {
            directory,
            runner,
            manager,
            pages,
            ..
        } = stable_wait_manager(vec![
            success_bytes(&solid_png([240, 10, 10])),
            success_bytes(&solid_png([200, 10, 10])),
            success_bytes(&solid_png([200, 10, 10])),
            success(""),
        ]);
        start_stable_wait_session(&directory, &manager, &pages, None).await;

        let first = manager.advance_activity().await.unwrap();
        assert_eq!(first.current_state, Some(PageState::ActivityEntry));
        assert_eq!(
            first.last_event.as_ref().map(|event| event.kind.as_str()),
            Some("waitingForStableFrame")
        );
        assert_eq!(swipe_count(&runner).await, 0);

        // Still recognized as the same page, but the region keeps changing.
        manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 0);

        let settled = manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 1);
        assert_eq!(
            settled.last_safe_action,
            Some(SafeAction::Page(PageState::ActivityEntry))
        );
        assert_eq!(
            settled.last_event.map(|event| event.kind),
            Some("stableFrame".to_owned())
        );
        assert!(manager.state.read().await.stable_wait.is_none());
    }

    #[tokio::test]
    async fn an_interrupted_wait_never_compares_non_consecutive_frames() {
        let popup = solid_png([120, 120, 120]);
        let StableWaitFixture {
            directory,
            runner,
            manager,
            pages,
            ..
        } = stable_wait_manager(vec![
            success_bytes(&solid_png([240, 10, 10])),
            success_bytes(&popup),
            success_bytes(&popup),
            success(""),
            success_bytes(&solid_png([240, 10, 10])),
            success_bytes(&solid_png([240, 10, 10])),
            success(""),
        ]);
        start_stable_wait_session(&directory, &manager, &pages, Some(&popup)).await;

        manager.advance_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 1, "only the popup was closed");

        // The frame before the popup must not count as the previous frame.
        let after_popup = manager.advance_activity().await.unwrap();
        assert_eq!(
            after_popup.last_event.map(|event| event.kind),
            Some("waitingForStableFrame".to_owned())
        );
        assert_eq!(swipe_count(&runner).await, 1);

        manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 2);
    }

    #[tokio::test]
    async fn a_frame_that_matches_only_after_the_wait_limit_still_pauses() {
        let StableWaitFixture {
            directory,
            runner,
            runtime,
            manager,
            pages,
        } = stable_wait_manager(vec![
            success_bytes(&solid_png([240, 10, 10])),
            success_bytes(&solid_png([200, 10, 10])),
            success_bytes(&solid_png([240, 10, 10])),
            success_bytes(&solid_png([240, 10, 10])),
        ]);
        start_stable_wait_session(&directory, &manager, &pages, None).await;

        for _ in 0..3 {
            manager.advance_activity().await.unwrap();
            runtime.advance(Duration::from_secs(4));
        }
        // This frame matches the previous one, but it arrives 12 s into a 10 s wait.
        let paused = manager.advance_activity().await.unwrap();
        assert_eq!(paused.status, TaskStatus::Paused);
        assert_eq!(
            paused.pause_reason.map(|reason| reason.message),
            Some("等待画面稳定超时".to_owned())
        );
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn waiting_for_a_stable_frame_times_out_into_a_pause_without_input() {
        let StableWaitFixture {
            directory,
            runner,
            runtime,
            manager,
            pages,
        } = stable_wait_manager(vec![
            success_bytes(&solid_png([240, 10, 10])),
            success_bytes(&solid_png([200, 10, 10])),
            success_bytes(&solid_png([240, 10, 10])),
            success_bytes(&solid_png([200, 10, 10])),
        ]);
        start_stable_wait_session(&directory, &manager, &pages, None).await;

        for _ in 0..3 {
            assert_ne!(
                manager.advance_activity().await.unwrap().status,
                TaskStatus::Paused
            );
            runtime.advance(Duration::from_secs(4));
        }
        let paused = manager.advance_activity().await.unwrap();
        assert_eq!(paused.status, TaskStatus::Paused);
        assert_eq!(
            paused.pause_reason.map(|reason| reason.message),
            Some("等待画面稳定超时".to_owned())
        );
        assert_eq!(swipe_count(&runner).await, 0);
        assert!(manager.state.read().await.stable_wait.is_none());
    }

    #[tokio::test]
    async fn changing_the_active_activity_config_pauses_the_session() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ]));
        let manager = DeviceManager::with_runner(directory.path().join("config.json"), runner);
        manager.set_adb_path(adb_path).await.unwrap();
        let colors = [
            (PageState::ActivityEntry, [240, 10, 10]),
            (PageState::StageEntry, [10, 240, 10]),
            (PageState::Challenge, [10, 10, 240]),
            (PageState::Battling, [240, 240, 10]),
            (PageState::Reward, [240, 10, 240]),
            (PageState::ReturnChallenge, [10, 240, 240]),
        ];
        let pages: Vec<_> = colors
            .into_iter()
            .map(|(state, color)| (state, solid_png(color)))
            .collect();
        let config = activity_config(&pages);
        manager.save_activity_config(config.clone()).await.unwrap();
        manager.start_activity("config".into(), 2).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        assert_eq!(
            manager.state.read().await.activity_session.status,
            TaskStatus::Paused
        );
    }

    #[tokio::test]
    async fn activity_timeout_and_retry_exhaustion_pause_without_input() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let colors = [
            (PageState::ActivityEntry, [240, 10, 10]),
            (PageState::StageEntry, [10, 240, 10]),
            (PageState::Challenge, [10, 10, 240]),
            (PageState::Battling, [240, 240, 10]),
            (PageState::Reward, [240, 10, 240]),
            (PageState::ReturnChallenge, [10, 240, 240]),
        ];
        let pages: Vec<_> = colors
            .into_iter()
            .map(|(state, color)| (state, solid_png(color)))
            .collect();
        let timeout_runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ]));
        let timeout_manager = DeviceManager::with_runner(
            directory.path().join("timeout.json"),
            timeout_runner.clone(),
        );
        timeout_manager
            .set_adb_path(adb_path.clone())
            .await
            .unwrap();
        timeout_manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        timeout_manager
            .start_activity("config".into(), 1)
            .await
            .unwrap();
        timeout_manager.state.write().await.activity_deadline = Some(tokio::time::Instant::now());
        assert_eq!(
            timeout_manager.advance_activity().await.unwrap().status,
            TaskStatus::Paused
        );
        assert_eq!(timeout_runner.calls().await.len(), 2);

        let retry_runner = Arc::new(FakeRunner::with_results(vec![
            Ok(success(
                "Android Debug Bridge version 1.0.41\nVersion 35.0.2",
            )),
            Ok(success(
                "List of devices attached\nemulator-5554 device model:MuMu_12\n",
            )),
            Err(AppError::new("CAPTURE_FAILED", "瞬时失败", "重试")),
        ]));
        let retry_manager =
            DeviceManager::with_runner(directory.path().join("retry.json"), retry_runner.clone());
        retry_manager.set_adb_path(adb_path).await.unwrap();
        retry_manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        retry_manager
            .start_activity("config".into(), 1)
            .await
            .unwrap();
        retry_manager.state.write().await.capture_failures = 2;
        assert_eq!(
            retry_manager.advance_activity().await.unwrap().status,
            TaskStatus::Paused
        );
        assert_eq!(
            retry_runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            0
        );
    }

    #[tokio::test]
    async fn a_known_popup_is_closed_before_the_underlying_page_action() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let colors = [
            (PageState::ActivityEntry, [240, 10, 10]),
            (PageState::StageEntry, [10, 240, 10]),
            (PageState::Challenge, [10, 10, 240]),
            (PageState::Battling, [240, 240, 10]),
            (PageState::Reward, [240, 10, 240]),
            (PageState::ReturnChallenge, [10, 240, 240]),
        ];
        let pages: Vec<_> = colors
            .into_iter()
            .map(|(state, color)| (state, solid_png(color)))
            .collect();
        let popup_png = solid_png([120, 120, 120]);
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&popup_png),
            success_bytes(&popup_png),
            success(""),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("config.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        let mut config = activity_config(&pages);
        config.known_popups.push(KnownPopup {
            name: "popup".into(),
            features: vec![
                extract_feature(
                    &popup_png,
                    Rect {
                        left: 0,
                        top: 0,
                        width: 16,
                        height: 16,
                    },
                )
                .unwrap(),
            ],
            close_action: Rect {
                left: 1,
                top: 1,
                width: 4,
                height: 4,
            },
            click_delay: None,
            press_duration: None,
            page: None,
        });
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.current_state, None);
        let swipes = |calls: Vec<Vec<String>>| {
            calls
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count()
        };
        // The first frame showing the popup only marks it; the next capture confirms it.
        assert_eq!(swipes(runner.calls().await), 0);
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.current_state, None);
        assert_eq!(swipes(runner.calls().await), 1);
    }

    #[tokio::test]
    async fn a_known_popup_is_closed_only_when_two_consecutive_frames_match_it() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let first_png = solid_png([120, 120, 120]);
        let second_png = solid_png([60, 120, 60]);
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            // A transition frame looks like one popup, then a different popup shows up.
            success_bytes(&first_png),
            success_bytes(&second_png),
            success_bytes(&second_png),
            success(""),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("config.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        let mut config = activity_config(&pages);
        // Different popup rules can share a display name.
        for (png, close) in [(&first_png, 1), (&second_png, 8)] {
            config.known_popups.push(KnownPopup {
                name: "confirm".into(),
                features: vec![whole_frame_feature(png)],
                close_action: Rect {
                    left: close,
                    top: close,
                    width: 4,
                    height: 4,
                },
                click_delay: None,
                press_duration: None,
                page: None,
            });
        }
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();

        for _ in 0..2 {
            let session = manager.advance_activity().await.unwrap();
            assert_ne!(session.status, TaskStatus::Paused);
            assert_eq!(swipe_count(&runner).await, 0);
        }
        manager.advance_activity().await.unwrap();
        let calls = runner.calls().await;
        let taps: Vec<_> = calls
            .iter()
            .filter(|args| args.iter().any(|arg| arg == "swipe"))
            .collect();
        assert_eq!(taps.len(), 1);
        assert!(inside(tap_point(taps[0]), 8, 8));
    }

    #[tokio::test]
    async fn repeated_known_popup_pauses_at_the_limit_and_unknown_frame_never_taps() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let popup_png = solid_png([120, 120, 120]);
        let unknown_png = solid_png([60, 60, 60]);
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        for _ in 0..3 {
            outputs.push(success_bytes(&popup_png));
            outputs.push(success_bytes(&popup_png));
            outputs.push(success(""));
        }
        outputs.push(success_bytes(&popup_png));
        outputs.push(success_bytes(&popup_png));
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager =
            DeviceManager::with_runner(directory.path().join("popup.json"), runner.clone());
        manager.set_adb_path(adb_path.clone()).await.unwrap();
        let mut config = activity_config(&pages);
        config.known_popups.push(KnownPopup {
            name: "popup".into(),
            features: vec![
                extract_feature(
                    &popup_png,
                    Rect {
                        left: 0,
                        top: 0,
                        width: 16,
                        height: 16,
                    },
                )
                .unwrap(),
            ],
            close_action: Rect {
                left: 1,
                top: 1,
                width: 4,
                height: 4,
            },
            click_delay: None,
            press_duration: None,
            page: None,
        });
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
        for _ in 0..7 {
            assert_ne!(
                manager.advance_activity().await.unwrap().status,
                TaskStatus::Paused
            );
        }
        assert_eq!(
            manager.advance_activity().await.unwrap().status,
            TaskStatus::Paused
        );
        assert_eq!(
            runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            3
        );

        let unknown_runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&unknown_png),
        ]));
        let unknown_manager = DeviceManager::with_runner(
            directory.path().join("unknown.json"),
            unknown_runner.clone(),
        );
        unknown_manager.set_adb_path(adb_path).await.unwrap();
        unknown_manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        unknown_manager
            .start_activity("config".into(), 1)
            .await
            .unwrap();
        assert_eq!(
            unknown_manager.advance_activity().await.unwrap().status,
            TaskStatus::Paused
        );
        assert_eq!(
            unknown_runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            0
        );
    }

    #[tokio::test]
    async fn paused_session_and_device_change_send_no_activity_input() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success(
                "List of devices attached\nfirst device model:MuMu_12\nsecond device model:MuMu_12\n",
            ),
            success("boot-first\n"),
            success("boot-second\n"),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("config.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager.select_device("first".into()).await.unwrap();
        manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
        manager.pause_activity("用户暂停").await;
        assert_eq!(
            manager.advance_activity().await.unwrap_err().code,
            "ACTIVITY_NOT_RUNNING"
        );
        manager.select_device("second".into()).await.unwrap();
        assert_eq!(
            manager.state.read().await.activity_session.status,
            TaskStatus::Paused
        );
        assert_eq!(
            runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            0
        );
    }

    #[tokio::test]
    async fn realm_raid_pauses_a_refresh_and_opponent_ping_pong_before_tapping() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Opponent, solid_png([240, 120, 10])),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::Defeat, solid_png([10, 240, 240])),
        ];
        let mut config = realm_raid_config(&pages);
        // Only the first opponent looks available, and tapping it never opens the details page.
        let unavailable = config.states[0].features.clone();
        for opponent in &mut config.realm_raid.as_mut().unwrap().opponents[1..] {
            opponent.available_features = unavailable.clone();
        }
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        for page in [&pages[0].1, &pages[1].1] {
            outputs.push(success_bytes(page));
            outputs.push(success(""));
        }
        for _ in 0..11 {
            outputs.push(success_bytes(&pages[2].1));
            outputs.push(success(""));
        }
        outputs.push(success_bytes(&pages[2].1));
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager =
            DeviceManager::with_runner(directory.path().join("ping-pong.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 30).await.unwrap();

        for _ in 0..14 {
            manager.advance_activity().await.unwrap();
        }

        let session = manager.state.read().await.activity_session.clone();
        assert_eq!(session.status, TaskStatus::Paused);
        assert_eq!(
            session.pause_reason.as_ref().unwrap().message,
            "重复点击：结界刷新/结界对手 1"
        );
        assert_eq!(
            session.last_safe_action,
            Some(SafeAction::RealmRaidOpponent(0))
        );
        let taps = runner
            .calls()
            .await
            .into_iter()
            .filter(|args| args.iter().any(|arg| arg == "swipe"))
            .count();
        assert_eq!(taps, 2 + 11, "the click that closes the loop is never sent");
        assert_eq!(
            session.repeated_click(&ClickRecord::Safe(SafeAction::RealmRaidRefresh)),
            None,
            "pausing clears the history so a confirmed resume starts fresh"
        );
    }

    #[tokio::test]
    async fn many_settled_runs_never_trigger_the_repeated_click_guard() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let runs = 10;
        let mut sequence = vec![
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::Challenge,
        ];
        for _ in 0..runs {
            sequence.extend([
                PageState::Battling,
                PageState::Reward,
                PageState::ReturnChallenge,
            ]);
        }
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        let sequence_len = sequence.len();
        for (index, state) in sequence.into_iter().enumerate() {
            let png = &pages.iter().find(|(page, _)| *page == state).unwrap().1;
            outputs.push(success_bytes(png));
            if state != PageState::Battling
                && !(state == PageState::ReturnChallenge && index + 1 == sequence_len)
            {
                outputs.push(success(""));
            }
        }
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager =
            DeviceManager::with_runner(directory.path().join("config.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), runs).await.unwrap();

        for _ in 0..sequence_len {
            manager.advance_activity().await.unwrap();
        }

        let session = manager.state.read().await.activity_session.clone();
        assert!(session.pause_reason.is_none());
        assert_eq!(session.completed_runs, runs);
        assert_eq!(session.status, TaskStatus::Completed);
        // Reward and return-to-challenge alternate every run; settlement keeps them from piling up.
        assert_eq!(
            runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            3 + 2 * runs as usize - 1
        );
    }

    #[tokio::test]
    async fn stop_and_device_adb_or_config_changes_clear_the_click_history() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ]));
        let manager = DeviceManager::with_runner(directory.path().join("config.json"), runner);
        manager.set_adb_path(adb_path).await.unwrap();
        let config = activity_config(&pages);
        manager.save_activity_config(config.clone()).await.unwrap();
        let click = ClickRecord::Safe(SafeAction::Page(PageState::Reward));
        let fill_history = async || {
            manager.start_activity("config".into(), 1).await.unwrap();
            let mut state = manager.state.write().await;
            for _ in 0..7 {
                state.activity_session.record_click(click.clone());
            }
            assert!(state.activity_session.repeated_click(&click).is_some());
        };
        let history_cleared = async || {
            manager
                .state
                .read()
                .await
                .activity_session
                .repeated_click(&click)
                .is_none()
        };

        fill_history().await;
        manager.stop_activity().await;
        assert!(history_cleared().await, "stop");

        fill_history().await;
        manager
            .state
            .write()
            .await
            .invalidate_device_context("活动设备已切换");
        assert!(history_cleared().await, "device or ADB change");

        fill_history().await;
        manager.save_activity_config(config).await.unwrap();
        assert!(history_cleared().await, "config change");
    }

    #[tokio::test]
    async fn realm_raid_defeats_refresh_and_rewards_never_trigger_the_repeated_click_guard() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Opponent, solid_png([240, 120, 10])),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::Defeat, solid_png([10, 240, 240])),
        ];
        // The board is recognized by its left half; a claimable progress reward shows on the right.
        let left = Rect {
            left: 0,
            top: 0,
            width: 8,
            height: 16,
        };
        let right = Rect { left: 8, ..left };
        let challenge = pages[2].1.clone();
        let challenge_with_reward = {
            let image = ImageBuffer::from_fn(16, 16, |x, _| {
                if x < 8 {
                    Rgb([10, 10, 240])
                } else {
                    Rgb([200, 200, 200])
                }
            });
            let mut bytes = Cursor::new(Vec::new());
            DynamicImage::ImageRgb8(image)
                .write_to(&mut bytes, ImageFormat::Png)
                .unwrap();
            bytes.into_inner()
        };
        let mut config = realm_raid_config(&pages);
        let board = vec![extract_feature(&challenge, left).unwrap()];
        config
            .states
            .iter_mut()
            .find(|profile| profile.state == PageState::Challenge)
            .unwrap()
            .features = board.clone();
        let realm_raid = config.realm_raid.as_mut().unwrap();
        for opponent in &mut realm_raid.opponents {
            opponent.available_features = board.clone();
        }
        realm_raid.refresh.features = board;
        realm_raid.progress_rewards[0].features =
            vec![extract_feature(&challenge_with_reward, right).unwrap()];
        realm_raid.failure_limit = 9;

        let round = |result: PageState| {
            [
                PageState::Challenge,
                PageState::Opponent,
                PageState::BattleReady,
                PageState::Battling,
                result,
            ]
        };
        let mut frames = vec![PageState::ActivityEntry, PageState::StageEntry];
        for _ in 0..8 {
            frames.extend(round(PageState::Defeat));
        }
        frames.extend(round(PageState::Reward));
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        let mut push = |png: &[u8], tap: bool| {
            outputs.push(success_bytes(png));
            if tap {
                outputs.push(success(""));
            }
        };
        for state in &frames {
            let png = &pages.iter().find(|(page, _)| page == state).unwrap().1;
            push(png, *state != PageState::Battling);
        }
        push(&challenge_with_reward, true); // first win settles, then claim the progress reward
        push(&challenge, true); // every opponent was attempted, so refresh
        for state in round(PageState::Reward) {
            let png = &pages.iter().find(|(page, _)| *page == state).unwrap().1;
            push(png, state != PageState::Battling);
        }
        push(&challenge, false); // second win settles and completes the task
        let ticks = frames.len() + 2 + 5 + 1;
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager =
            DeviceManager::with_runner(directory.path().join("realm-normal.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 2).await.unwrap();

        let mut actions = Vec::new();
        for _ in 0..ticks {
            let session = manager.advance_activity().await.unwrap();
            assert!(session.pause_reason.is_none(), "{:?}", session.pause_reason);
            actions.push(session.last_safe_action);
        }

        let session = manager.state.read().await.activity_session.clone();
        assert_eq!(session.status, TaskStatus::Completed);
        assert_eq!(session.completed_runs, 2);
        assert!(actions.contains(&Some(SafeAction::RealmRaidProgressReward(0))));
        assert!(actions.contains(&Some(SafeAction::RealmRaidRefresh)));
        assert_eq!(
            runner
                .calls()
                .await
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            2 + 4 * 9 + 2 + 4
        );
    }

    fn read_timeline(directory: &Path) -> serde_json::Value {
        let text = std::fs::read_to_string(directory.join(crate::timeline::TIMELINE_FILE)).unwrap();
        assert_eq!(text.lines().count(), 1);
        serde_json::from_str(&text).unwrap()
    }

    fn timeline_steps(snapshot: &serde_json::Value) -> Vec<String> {
        snapshot["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["step"].as_str().unwrap().to_owned())
            .collect()
    }

    #[tokio::test]
    async fn activity_timeline_is_saved_on_pause_without_private_values() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let log_dir = directory.path().join("log");
        std::fs::create_dir(&log_dir).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let private = "emulator-5554 192.168.1.9 C:\\Users\\private";
        let mut results = vec![
            Ok(success(
                "Android Debug Bridge version 1.0.41\nVersion 35.0.2",
            )),
            Ok(success(
                "List of devices attached\nemulator-5554 device model:MuMu_12\n",
            )),
            Ok(success_bytes(&pages[0].1)),
            Ok(success("")),
        ];
        for _ in 0..3 {
            results.push(Err(AppError::new("CAPTURE_FAILED", private, "重试")));
        }
        let runner = Arc::new(FakeRunner::with_results(results));
        let manager = DeviceManager::with_runner_and_activity_runtime(
            directory.path().join("config.json"),
            runner,
            Arc::new(FakeActivityRuntime::new(3)),
        )
        .with_timeline_directory(Some(log_dir.clone()));
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();

        manager.advance_activity().await.unwrap();
        assert!(!log_dir.join(crate::timeline::TIMELINE_FILE).exists());
        for _ in 0..3 {
            manager.advance_activity().await.unwrap();
        }
        assert_eq!(
            manager.state.read().await.activity_session.status,
            TaskStatus::Paused
        );

        let snapshot = read_timeline(&log_dir);
        assert_eq!(snapshot["step"], "paused");
        assert_eq!(
            timeline_steps(&snapshot),
            ["recognized", "action", "retry", "retry", "retry", "paused"]
        );
        let entries = snapshot["entries"].as_array().unwrap();
        assert_eq!(entries[0]["recognizedState"], "activityEntry");
        assert!(entries[0]["scores"][0]["score"].is_number());
        assert_eq!(entries[1]["action"]["kind"], "page");
        assert_eq!(entries[4]["code"], "CAPTURE_FAILED");
        assert_eq!(entries[4]["retryCount"], 3);
        assert_eq!(entries[5]["reason"], "截图连续失败");
        let text = std::fs::read_to_string(log_dir.join(crate::timeline::TIMELINE_FILE)).unwrap();
        for secret in ["emulator-5554", "192.168.1.9", "private", "config.json"] {
            assert!(!text.contains(secret), "{secret}");
        }

        manager.start_activity("config".into(), 1).await.unwrap();
        assert!(
            manager
                .state
                .read()
                .await
                .activity_timeline
                .entries()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn activity_failure_saves_timeline_and_write_errors_do_not_block_the_session() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let blocked = directory.path().join("blocked");
        std::fs::write(&blocked, "x").unwrap();
        let log_dir = directory.path().join("log");
        std::fs::create_dir(&log_dir).unwrap();

        for (name, timeline_dir) in [("ok", log_dir.clone()), ("blocked", blocked.join("log"))] {
            let runner = Arc::new(FakeRunner::with_results(vec![
                Ok(success(
                    "Android Debug Bridge version 1.0.41\nVersion 35.0.2",
                )),
                Ok(success(
                    "List of devices attached\nemulator-5554 device model:MuMu_12\n",
                )),
            ]));
            let manager = DeviceManager::with_runner_and_activity_runtime(
                directory.path().join(format!("{name}.json")),
                runner,
                Arc::new(FakeActivityRuntime::new(5)),
            )
            .with_timeline_directory(Some(timeline_dir));
            manager.set_adb_path(adb_path.clone()).await.unwrap();
            manager
                .save_activity_config(activity_config(&pages))
                .await
                .unwrap();
            manager.start_activity("config".into(), 1).await.unwrap();
            // Invalid frames are retried (#47), so fail the step through a config
            // that disappears while the session is still running.
            manager.state.write().await.config.activity_configs.clear();

            let error = manager.advance_activity().await.unwrap_err();
            assert_eq!(error.code, "ACTIVITY_CONFIG_NOT_FOUND");
            assert_eq!(
                manager.pause_activity("用户暂停").await.status,
                TaskStatus::Paused
            );
            let steps: Vec<_> = manager
                .state
                .read()
                .await
                .activity_timeline
                .entries()
                .iter()
                .map(|entry| entry.step)
                .collect();
            assert_eq!(steps, [TimelineStep::Failed, TimelineStep::Paused]);
            assert_eq!(
                manager.advance_activity().await.unwrap_err().code,
                "ACTIVITY_NOT_RUNNING"
            );
        }

        let snapshot = read_timeline(&log_dir);
        assert_eq!(timeline_steps(&snapshot), ["failed", "paused"]);
        assert!(snapshot["entries"][0]["code"].is_string());
        assert_eq!(snapshot["entries"][1]["reason"], "用户暂停");
        assert!(!blocked.join("log").exists());
    }

    #[test]
    fn black_frame_threshold_rejects_blank_screens_but_keeps_dark_scenes() {
        assert_eq!(
            ensure_visible_frame(&sized_png(1280, 720, [0, 0, 0]))
                .unwrap_err()
                .code,
            "FRAME_BLACK"
        );
        // Renderer noise just above zero is still blank.
        assert_eq!(
            ensure_visible_frame(&sized_png(1280, 720, [16, 16, 16]))
                .unwrap_err()
                .code,
            "FRAME_BLACK"
        );
        // 921 lit pixels is just under 1 in 1000 of 921600.
        assert_eq!(
            ensure_visible_frame(&dark_scene_png(921)).unwrap_err().code,
            "FRAME_BLACK"
        );
        ensure_visible_frame(&dark_scene_png(922)).unwrap();
        // A uniformly dark but tinted night background is a real frame.
        ensure_visible_frame(&sized_png(1280, 720, [10, 14, 28])).unwrap();
        ensure_visible_frame(&sized_png(1280, 720, [17, 17, 17])).unwrap();
        assert_eq!(
            ensure_visible_frame(&sized_png(16, 16, [0, 0, 0])[..60])
                .unwrap_err()
                .code,
            "INVALID_FRAME"
        );
    }

    #[tokio::test]
    async fn black_capture_is_rejected_without_replacing_the_last_valid_frame() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let valid = sized_png(16, 16, [240, 10, 10]);
        let black = sized_png(16, 16, [0, 0, 0]);
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&black),
            success_bytes(&valid),
            success_bytes(&black),
        ]));
        let manager = DeviceManager::with_runner(directory.path().join("config.json"), runner);
        manager.set_adb_path(adb_path).await.unwrap();
        let region = Rect {
            left: 0,
            top: 0,
            width: 16,
            height: 16,
        };

        let error = manager.capture_screen().await.unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            ("FRAME_BLACK", "截图画面全黑")
        );
        assert!(manager.snapshot().await.last_frame.is_none());
        assert_eq!(
            manager
                .calibrate_activity_feature(region)
                .await
                .unwrap_err()
                .code,
            "FRAME_REQUIRED"
        );

        manager.capture_screen().await.unwrap();
        let frame = manager.snapshot().await.last_frame.unwrap();
        assert_eq!(
            manager.capture_screen().await.unwrap_err().code,
            "FRAME_BLACK"
        );
        let kept = manager.snapshot().await.last_frame.unwrap();
        assert_eq!(
            (kept.width, kept.height, kept.captured_at),
            (frame.width, frame.height, frame.captured_at)
        );
        // Calibration still reads the last valid frame, never the black one.
        let feature = manager.calibrate_activity_feature(region).await.unwrap();
        assert_eq!(&feature.signature[..3], &[240, 10, 10]);
    }

    async fn run_session_with_invalid_captures(
        captures: Vec<Vec<u8>>,
    ) -> (ActivitySession, Vec<Vec<String>>) {
        let advances = captures.len();
        run_session_with_outputs(
            captures.iter().map(|bytes| success_bytes(bytes)).collect(),
            advances,
        )
        .await
    }

    async fn run_session_with_outputs(
        commands: Vec<CommandOutput>,
        advances: usize,
    ) -> (ActivitySession, Vec<Vec<String>>) {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let pages = vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ];
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        outputs.extend(commands);
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let runtime = Arc::new(FakeActivityRuntime::new(7));
        let manager = DeviceManager::with_runner_and_activity_runtime(
            directory.path().join("config.json"),
            runner.clone(),
            runtime,
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(activity_config(&pages))
            .await
            .unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
        let mut session = manager.snapshot().await.activity_session;
        for _ in 0..advances {
            session = manager.advance_activity().await.unwrap();
        }
        (session, runner.calls().await)
    }

    #[tokio::test]
    async fn black_frames_retry_then_pause_without_input() {
        let black = solid_png([0, 0, 0]);
        let (session, calls) = run_session_with_invalid_captures(vec![black; 3]).await;
        assert_eq!(session.status, TaskStatus::Paused);
        assert_eq!(session.retry_count, 3);
        assert_eq!(
            session.pause_reason.unwrap().message,
            "截图连续失败：截图画面全黑"
        );
        assert!(
            calls
                .iter()
                .all(|args| !args.iter().any(|arg| arg == "swipe"))
        );
    }

    #[tokio::test]
    async fn mismatched_frames_pause_with_a_size_reason_instead_of_unknown_page() {
        let rotated = sized_png(16, 32, [240, 10, 10]);
        let (session, calls) = run_session_with_invalid_captures(vec![rotated; 3]).await;
        assert_eq!(session.status, TaskStatus::Paused);
        let reason = session.pause_reason.unwrap().message;
        assert_eq!(
            reason,
            "截图连续失败：截图尺寸或方向与活动配置不符：当前 16×32（竖屏），配置 16×16（横屏）"
        );
        assert!(
            calls
                .iter()
                .all(|args| !args.iter().any(|arg| arg == "swipe"))
        );
    }

    #[tokio::test]
    async fn isolated_black_frames_between_valid_captures_do_not_pause() {
        // After the entry tap the session waits on the same page; those valid captures
        // leave the shared retry count alone but still end each black-frame streak.
        let black = solid_png([0, 0, 0]);
        let entry = solid_png([240, 10, 10]);
        let (session, calls) = run_session_with_outputs(
            vec![
                success_bytes(&entry),
                success(""),
                success_bytes(&black),
                success_bytes(&entry),
                success_bytes(&black),
                success_bytes(&entry),
                success_bytes(&black),
            ],
            6,
        )
        .await;
        assert_eq!(session.status, TaskStatus::Navigating);
        assert_eq!(session.retry_count, 3);
        assert!(session.pause_reason.is_none());
        assert_eq!(
            calls
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "swipe"))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn an_invalid_frame_is_retried_before_the_page_is_recognized() {
        let (session, calls) = run_session_with_invalid_captures(vec![
            solid_png([0, 0, 0]),
            sized_png(16, 32, [240, 10, 10]),
        ])
        .await;
        assert_eq!(session.status, TaskStatus::Navigating);
        assert_eq!(session.retry_count, 2);
        assert!(session.current_state.is_none());
        assert!(
            calls
                .iter()
                .all(|args| !args.iter().any(|arg| arg == "swipe"))
        );
    }

    fn generic_pages() -> Vec<(PageState, Vec<u8>)> {
        vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::ReturnChallenge, solid_png([10, 240, 240])),
        ]
    }

    fn page_png(state: PageState) -> Vec<u8> {
        generic_pages()
            .into_iter()
            .find(|(page, _)| *page == state)
            .unwrap()
            .1
    }

    fn gray_png(level: u8) -> Vec<u8> {
        solid_png([level, level, level])
    }

    fn whole_frame_feature(png: &[u8]) -> super::VisualFeature {
        extract_feature(
            png,
            Rect {
                left: 0,
                top: 0,
                width: 16,
                height: 16,
            },
        )
        .unwrap()
    }

    fn navigation_page(id: &str, png: &[u8]) -> NavigationPage {
        NavigationPage {
            id: id.into(),
            name: id.into(),
            features: vec![whole_frame_feature(png)],
        }
    }

    fn navigation_jump(from: PageRef, to: PageRef) -> NavigationEdge {
        NavigationEdge {
            from,
            to,
            action: Rect {
                left: 2,
                top: 2,
                width: 6,
                height: 6,
            },
            click_delay: None,
            press_duration: None,
        }
    }

    fn custom(id: &str) -> PageRef {
        PageRef::Custom(id.into())
    }

    fn entry() -> PageRef {
        PageRef::State(PageState::ActivityEntry)
    }

    /// A generic config with the given navigation-only pages (gray levels) and jumps.
    fn navigation_config(pages: &[(&str, u8)], jumps: Vec<NavigationEdge>) -> ActivityConfig {
        let mut config = activity_config(&generic_pages());
        config.navigation.pages = pages
            .iter()
            .map(|(id, level)| navigation_page(id, &gray_png(*level)))
            .collect();
        config.navigation.edges = jumps;
        config
    }

    fn frame(png: Vec<u8>) -> CommandOutput {
        success_bytes(&png)
    }

    fn tap() -> CommandOutput {
        success("")
    }

    async fn navigation_session(
        directory: &tempfile::TempDir,
        config: ActivityConfig,
        outputs: Vec<CommandOutput>,
        runtime: Option<Arc<FakeActivityRuntime>>,
    ) -> (DeviceManager, Arc<FakeRunner>) {
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let mut queued = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        queued.extend(outputs);
        let runner = Arc::new(FakeRunner::with_outputs(queued));
        let config_path = directory.path().join("config.json");
        let manager = match runtime {
            Some(runtime) => DeviceManager::with_runner_and_activity_runtime(
                config_path,
                runner.clone(),
                runtime,
            ),
            None => DeviceManager::with_runner(config_path, runner.clone()),
        };
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("config".into(), 1).await.unwrap();
        (manager, runner)
    }

    async fn swipe_count(runner: &FakeRunner) -> usize {
        runner
            .calls()
            .await
            .iter()
            .filter(|args| args.iter().any(|arg| arg == "swipe"))
            .count()
    }

    #[tokio::test]
    async fn a_session_kicked_back_to_the_entry_page_navigates_to_the_challenge_page() {
        let directory = tempfile::tempdir().unwrap();
        let mut outputs = Vec::new();
        for state in [
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::Challenge,
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::Challenge,
        ] {
            outputs.push(frame(page_png(state)));
            outputs.push(tap());
        }
        let (manager, runner) =
            navigation_session(&directory, activity_config(&generic_pages()), outputs, None).await;
        for _ in 0..3 {
            manager.advance_activity().await.unwrap();
        }
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Navigating);
        assert_eq!(session.current_state, Some(PageState::Challenge));
        let progress = session.navigation.unwrap();
        assert_eq!(
            (progress.from, progress.expected, progress.steps),
            (entry(), PageRef::State(PageState::StageEntry), 1)
        );
        manager.advance_activity().await.unwrap();
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.navigation, None);
        assert_eq!(session.current_state, Some(PageState::Challenge));
        assert_eq!(
            session.last_safe_action,
            Some(SafeAction::Page(PageState::Challenge))
        );
        assert_eq!(session.status, TaskStatus::Starting);
        assert_eq!(session.completed_runs, 0);
        assert_eq!(swipe_count(&runner).await, 6);
    }

    #[tokio::test]
    async fn a_page_requiring_stability_also_waits_before_its_navigation_jump() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = activity_config(&generic_pages());
        config
            .states
            .iter_mut()
            .find(|profile| profile.state == PageState::ActivityEntry)
            .unwrap()
            .require_stable = true;
        let entry_png = page_png(PageState::ActivityEntry);
        let outputs = vec![
            frame(entry_png.clone()),
            frame(entry_png.clone()),
            tap(),
            frame(page_png(PageState::StageEntry)),
            tap(),
            frame(page_png(PageState::Challenge)),
            tap(),
            // Kicked back to the entry page: the jump waits for a second matching frame too.
            frame(entry_png.clone()),
            frame(entry_png),
            tap(),
        ];
        let (manager, runner) = navigation_session(&directory, config, outputs, None).await;
        for _ in 0..4 {
            manager.advance_activity().await.unwrap();
        }
        assert_eq!(swipe_count(&runner).await, 3);

        let waiting = manager.advance_activity().await.unwrap();
        assert_eq!(waiting.navigation, None);
        assert_eq!(
            waiting.last_event.map(|event| event.kind),
            Some("waitingForStableFrame".to_owned())
        );
        assert_eq!(swipe_count(&runner).await, 3);

        let jumped = manager.advance_activity().await.unwrap();
        assert_eq!(
            jumped.navigation.map(|progress| progress.from),
            Some(entry())
        );
        assert_eq!(swipe_count(&runner).await, 4);
    }

    #[tokio::test]
    async fn a_calibrated_navigation_page_jumps_back_into_the_activity_flow() {
        let directory = tempfile::tempdir().unwrap();
        let config = navigation_config(
            &[("town", 120)],
            vec![navigation_jump(custom("town"), entry())],
        );
        let outputs = vec![
            frame(gray_png(120)),
            tap(),
            frame(page_png(PageState::ActivityEntry)),
            tap(),
        ];
        let (manager, runner) = navigation_session(&directory, config, outputs, None).await;
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.current_page, Some(custom("town")));
        assert_eq!(session.current_state, None);
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.current_state, Some(PageState::ActivityEntry));
        assert_eq!(session.navigation, None);
        assert_eq!(swipe_count(&runner).await, 2);
        let calls = runner.calls().await;
        let jump = calls
            .iter()
            .find(|args| args.iter().any(|arg| arg == "swipe"));
        let x: u32 = jump.unwrap()[jump.unwrap().len() - 5].parse().unwrap();
        assert!((2..8).contains(&x), "jump taps inside its action rect");
    }

    #[tokio::test]
    async fn arriving_at_an_unexpected_page_pauses_without_input() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = navigation_config(
            &[("town", 120)],
            vec![navigation_jump(custom("town"), entry())],
        );
        // A popup calibrated on the wrong destination must not hide the failed jump.
        config.known_popups.push(KnownPopup {
            name: "wrong destination".into(),
            features: vec![whole_frame_feature(&page_png(PageState::StageEntry))],
            close_action: loop_rect(0, 1, 4, 4),
            click_delay: None,
            press_duration: None,
            page: Some(PopupScope::Page(PageRef::State(PageState::StageEntry))),
        });
        let outputs = vec![
            frame(gray_png(120)),
            tap(),
            frame(page_png(PageState::StageEntry)),
        ];
        let (manager, runner) = navigation_session(&directory, config, outputs, None).await;
        manager.advance_activity().await.unwrap();
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("非预期"));
        assert_eq!(swipe_count(&runner).await, 1);
    }

    #[tokio::test]
    async fn a_jump_that_has_not_taken_effect_waits_without_repeating_input() {
        let directory = tempfile::tempdir().unwrap();
        let config = navigation_config(
            &[("town", 120)],
            vec![navigation_jump(custom("town"), entry())],
        );
        let outputs = vec![frame(gray_png(120)), tap(), frame(gray_png(120))];
        let (manager, runner) = navigation_session(&directory, config, outputs, None).await;
        manager.advance_activity().await.unwrap();
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Navigating);
        assert_eq!(swipe_count(&runner).await, 1);
    }

    #[tokio::test]
    async fn a_calibrated_page_without_a_path_pauses_without_input() {
        let directory = tempfile::tempdir().unwrap();
        let config = navigation_config(&[("town", 120)], vec![]);
        let outputs = vec![frame(gray_png(120))];
        let (manager, runner) = navigation_session(&directory, config, outputs, None).await;
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn navigation_pauses_at_the_step_limit() {
        let directory = tempfile::tempdir().unwrap();
        let ids: Vec<String> = (0..9).map(|index| format!("page-{index}")).collect();
        let pages: Vec<(&str, u8)> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| (id.as_str(), (index * 28 + 24) as u8))
            .collect();
        let mut jumps: Vec<_> = ids
            .windows(2)
            .map(|pair| navigation_jump(custom(&pair[0]), custom(&pair[1])))
            .collect();
        jumps.push(navigation_jump(custom(&ids[8]), entry()));
        let config = navigation_config(&pages, jumps);
        let mut outputs = Vec::new();
        for (_, level) in &pages[..8] {
            outputs.push(frame(gray_png(*level)));
            outputs.push(tap());
        }
        outputs.push(frame(gray_png(pages[8].1)));
        let (manager, runner) = navigation_session(&directory, config, outputs, None).await;
        for _ in 0..8 {
            assert_eq!(
                manager.advance_activity().await.unwrap().status,
                TaskStatus::Navigating
            );
        }
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("步数"));
        assert_eq!(swipe_count(&runner).await, 8);
    }

    #[tokio::test]
    async fn navigation_pauses_when_the_total_time_limit_expires() {
        let directory = tempfile::tempdir().unwrap();
        let config = navigation_config(
            &[("town", 30), ("shop", 90), ("map", 150)],
            vec![
                navigation_jump(custom("town"), custom("shop")),
                navigation_jump(custom("shop"), custom("map")),
                navigation_jump(custom("map"), entry()),
            ],
        );
        let outputs = vec![
            frame(gray_png(30)),
            tap(),
            frame(gray_png(90)),
            tap(),
            frame(gray_png(150)),
            tap(),
        ];
        let runtime = Arc::new(FakeActivityRuntime::new(5));
        let (manager, runner) =
            navigation_session(&directory, config, outputs, Some(runtime.clone())).await;
        for _ in 0..3 {
            manager.advance_activity().await.unwrap();
            runtime.advance(Duration::from_secs(50));
        }
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("总耗时"));
        assert_eq!(swipe_count(&runner).await, 3);
        assert_eq!(runner.calls().await.len(), 2 + 6);
    }

    #[tokio::test]
    async fn a_page_scoped_popup_is_only_closed_on_its_page() {
        for (scope, closed) in [
            (custom("town"), true),
            (PageRef::State(PageState::StageEntry), false),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let popup_png = gray_png(200);
            let mut config = navigation_config(
                &[("town", 120)],
                vec![navigation_jump(custom("town"), entry())],
            );
            config.known_popups.push(KnownPopup {
                name: "popup".into(),
                features: vec![whole_frame_feature(&popup_png)],
                close_action: Rect {
                    left: 1,
                    top: 1,
                    width: 4,
                    height: 4,
                },
                click_delay: None,
                press_duration: None,
                page: Some(PopupScope::Page(scope)),
            });
            let mut outputs = vec![frame(gray_png(120)), tap(), frame(popup_png.clone())];
            outputs.push(frame(popup_png));
            if closed {
                outputs.push(tap());
            }
            let runtime = Arc::new(FakeActivityRuntime::new(5));
            let (manager, runner) =
                navigation_session(&directory, config, outputs, Some(runtime.clone())).await;
            manager.advance_activity().await.unwrap();
            let session = manager.advance_activity().await.unwrap();
            assert_ne!(session.status, TaskStatus::Paused);
            if closed {
                let session = manager.advance_activity().await.unwrap();
                assert_ne!(session.status, TaskStatus::Paused);
            } else {
                // Out of scope the popup is an unknown frame: it outlasts the transition
                // window and pauses without closing it.
                runtime.advance(TRANSITION_GRACE);
                let session = manager.advance_activity().await.unwrap();
                assert_eq!(session.status, TaskStatus::Paused);
                assert_eq!(session.pause_reason.unwrap().message, "lowConfidence");
            }
            assert_eq!(swipe_count(&runner).await, if closed { 2 } else { 1 });
        }
    }

    #[tokio::test]
    async fn resume_accepts_a_calibrated_page_only_when_a_path_exists() {
        let directory = tempfile::tempdir().unwrap();
        let config = navigation_config(
            &[("town", 120)],
            vec![navigation_jump(custom("town"), entry())],
        );
        let outputs = vec![
            frame(page_png(PageState::StageEntry)),
            frame(page_png(PageState::StageEntry)),
            frame(gray_png(120)),
        ];
        let (manager, runner) = navigation_session(&directory, config, outputs, None).await;
        assert_eq!(
            manager.advance_activity().await.unwrap().status,
            TaskStatus::Paused
        );
        assert_eq!(
            manager.resume_activity().await.unwrap_err().code,
            "ACTIVITY_TRANSITION_INVALID"
        );
        let session = manager.resume_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Navigating);
        assert_eq!(session.current_page, Some(custom("town")));
        assert_eq!(session.current_state, None);
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn stored_version_one_activity_configs_load_as_the_current_version() {
        let directory = tempfile::tempdir().unwrap();
        let mut legacy = serde_json::to_value(activity_config(&generic_pages())).unwrap();
        legacy["version"] = 1.into();
        legacy.as_object_mut().unwrap().remove("navigation");
        let path = directory.path().join("config.json");
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({ "activityConfigs": [legacy] })).unwrap(),
        )
        .unwrap();
        let manager =
            DeviceManager::with_runner(path, Arc::new(FakeRunner::with_outputs(Vec::new())));
        let stored = manager.load_config().unwrap();
        assert_eq!(
            stored.activity_configs[0].version,
            crate::activity::ACTIVITY_CONFIG_VERSION
        );
        stored.activity_configs[0].validate().unwrap();
    }

    #[tokio::test]
    async fn restarted_activity_keeps_new_frame_when_old_capture_finishes_last() {
        let directory = tempfile::tempdir().unwrap();
        let fresh = gray_png(160);
        let (manager, runner) = navigation_session(
            &directory,
            navigation_config(&[], vec![]),
            vec![frame(gray_png(120)), frame(fresh.clone())],
            None,
        )
        .await;
        let (release, reply) = tokio::sync::oneshot::channel();
        *runner.capture_reply.lock().await = Some(reply);
        let (advanced, ()) = tokio::join!(biased;
            manager.advance_activity(),
            async {
                manager.stop_activity().await;
                manager.start_activity("config".into(), 2).await.unwrap();
                assert_eq!(manager.capture_screen().await.unwrap(), fresh);
                release.send(()).unwrap();
            },
        );
        assert_eq!(advanced.unwrap().retry_count, 0);
        assert_eq!(
            manager.state.read().await.last_frame_bytes.as_ref(),
            Some(&fresh)
        );
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn shutdown_ignores_a_late_third_capture_failure() {
        let directory = tempfile::tempdir().unwrap();
        let (manager, runner) = navigation_session(
            &directory,
            navigation_config(&[], vec![]),
            (0..3).map(|_| frame(gray_png(0))).collect(),
            Some(Arc::new(FakeActivityRuntime::new(42))),
        )
        .await;
        for retry in 1..=2 {
            assert_eq!(manager.advance_activity().await.unwrap().retry_count, retry);
        }
        let reply = runner.outputs.lock().await;
        let (advanced, shutdown) = tokio::join!(biased;
            manager.advance_activity(),
            async {
                let result = manager.shutdown().await;
                drop(reply);
                result
            },
        );
        shutdown.unwrap();
        assert_eq!(advanced.unwrap().status, TaskStatus::Idle);
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn shutdown_during_popup_delay_keeps_the_session_idle() {
        let popup = gray_png(120);
        let mut fixture =
            stable_wait_manager(vec![frame(popup.clone()), frame(popup.clone()), tap()]);
        fixture.manager.activity_runtime = Arc::new(super::SystemActivityRuntime);
        let manager = &fixture.manager;
        start_stable_wait_session(&fixture.directory, manager, &fixture.pages, Some(&popup)).await;
        manager.advance_activity().await.unwrap();
        let (advanced, shutdown) = tokio::join!(biased;
            manager.advance_activity(),
            manager.shutdown(),
        );
        shutdown.unwrap();
        assert_eq!(advanced.unwrap().status, TaskStatus::Idle);
        assert_eq!(swipe_count(&fixture.runner).await, 0);
    }

    #[tokio::test]
    async fn shutdown_waits_for_dispatched_input() {
        let directory = tempfile::tempdir().unwrap();
        let (manager, runner) = navigation_session(
            &directory,
            navigation_config(&[], vec![]),
            vec![
                frame(page_png(PageState::ActivityEntry)),
                tap(),
                frame(page_png(PageState::StageEntry)),
                tap(),
                frame(page_png(PageState::Challenge)),
                tap(),
            ],
            Some(Arc::new(FakeActivityRuntime::new(42))),
        )
        .await;
        manager.advance_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 2);
        // Poll the action until the swipe is dispatched, then hold its reply across shutdown.
        let reply = runner.swipe_reply.lock().await;
        let click = manager.advance_activity();
        let shutdown = manager.shutdown();
        tokio::pin!(click, shutdown);
        tokio::select! {
            biased;
            _ = &mut click => panic!("input finished without its reply"),
            _ = &mut shutdown => panic!("shutdown returned before input completed"),
            () = std::future::ready(()) => {}
        }
        assert_eq!(swipe_count(&runner).await, 3);
        drop(reply);
        assert_eq!(click.await.unwrap().status, TaskStatus::Idle);
        shutdown.await.unwrap();
        assert_eq!(swipe_count(&runner).await, 3);
    }

    #[tokio::test]
    async fn refreshing_after_dispatch_keeps_the_acknowledged_navigation() {
        let directory = tempfile::tempdir().unwrap();
        let config = navigation_config(
            &[("town", 120)],
            vec![navigation_jump(custom("town"), entry())],
        );
        // The fake runner consumes the swipe output only after its reply lock is released.
        let outputs = vec![frame(gray_png(120)), frame(gray_png(120)), tap()];
        let (manager, runner) = navigation_session(
            &directory,
            config,
            outputs,
            Some(Arc::new(FakeActivityRuntime::new(42))),
        )
        .await;
        let reply = runner.swipe_reply.lock().await;
        let click = manager.advance_activity();
        tokio::pin!(click);
        tokio::select! {
            biased;
            _ = &mut click => panic!("input finished without its reply"),
            () = std::future::ready(()) => {}
        }
        assert_eq!(swipe_count(&runner).await, 1);
        manager.capture_screen().await.unwrap();
        drop(reply);
        let session = click.await.unwrap();
        assert_eq!(
            session.navigation.map(|progress| progress.expected),
            Some(entry())
        );
        assert_eq!(swipe_count(&runner).await, 1);
    }

    #[tokio::test]
    async fn refreshing_the_screenshot_invalidates_a_recognized_action_before_its_delay() {
        let directory = tempfile::tempdir().unwrap();
        let jump = navigation_jump(custom("town"), entry());
        let action = jump.action;
        let config = navigation_config(&[("town", 120)], vec![jump]);
        let outputs = vec![frame(gray_png(120)), frame(gray_png(120)), tap()];
        let (manager, runner) = navigation_session(
            &directory,
            config,
            outputs,
            Some(Arc::new(FakeActivityRuntime::new(42))),
        )
        .await;
        let (_, generation) = manager.capture_frame(None).await.unwrap();
        manager.capture_screen().await.unwrap();

        let error = manager
            .tap_activity_rect(action, generation)
            .await
            .unwrap_err();
        assert_eq!(error.code, "CLICK_CANCELLED");
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn shutdown_cancels_a_pending_navigation_click() {
        let directory = tempfile::tempdir().unwrap();
        let mut jump = navigation_jump(custom("town"), entry());
        jump.click_delay = Some(TimingRange {
            minimum_ms: 300,
            maximum_ms: 300,
        });
        let config = navigation_config(&[("town", 120)], vec![jump]);
        let (manager, runner) =
            navigation_session(&directory, config, vec![frame(gray_png(120)), tap()], None).await;
        let (advanced, shutdown) = tokio::join!(biased;
            manager.advance_activity(),
            manager.shutdown(),
        );
        shutdown.unwrap();
        assert_eq!(swipe_count(&runner).await, 0);
        assert_eq!(advanced.unwrap().status, TaskStatus::Idle);
    }

    #[tokio::test]
    async fn shutdown_rejects_new_manual_clicks_even_with_a_valid_frame() {
        let directory = tempfile::tempdir().unwrap();
        let config = navigation_config(
            &[("town", 120)],
            vec![navigation_jump(custom("town"), entry())],
        );
        let (manager, runner) = navigation_session(
            &directory,
            config,
            vec![frame(gray_png(120)), tap()],
            Some(Arc::new(FakeActivityRuntime::new(42))),
        )
        .await;
        manager.capture_screen().await.unwrap();
        manager.shutdown().await.unwrap();
        let error = manager.tap_screen(Point { x: 1, y: 1 }).await.unwrap_err();
        assert_eq!(error.code, "CLICK_CANCELLED");
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn stopping_while_a_jump_is_pending_keeps_the_session_idle() {
        let directory = tempfile::tempdir().unwrap();
        let mut jump = navigation_jump(custom("town"), entry());
        jump.click_delay = Some(TimingRange {
            minimum_ms: 300,
            maximum_ms: 300,
        });
        let config = navigation_config(&[("town", 120)], vec![jump]);
        let (manager, runner) =
            navigation_session(&directory, config, vec![frame(gray_png(120))], None).await;
        let (advanced, _) = tokio::join!(manager.advance_activity(), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            manager.stop_activity().await
        });
        assert_eq!(advanced.unwrap().status, TaskStatus::Idle);
        let session = manager.state.read().await.activity_session.clone();
        assert_eq!(session.status, TaskStatus::Idle);
        assert_eq!(session.navigation, None);
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn a_popup_scoped_to_the_jump_destination_is_closed_while_navigating() {
        let directory = tempfile::tempdir().unwrap();
        let popup_png = gray_png(200);
        let mut config = navigation_config(
            &[("town", 120)],
            vec![navigation_jump(custom("town"), entry())],
        );
        config.known_popups.push(KnownPopup {
            name: "announcement".into(),
            features: vec![whole_frame_feature(&popup_png)],
            close_action: Rect {
                left: 1,
                top: 1,
                width: 4,
                height: 4,
            },
            click_delay: None,
            press_duration: None,
            page: Some(PopupScope::Page(entry())),
        });
        let outputs = vec![
            frame(gray_png(120)),
            tap(),
            frame(popup_png.clone()),
            frame(popup_png),
            tap(),
        ];
        let (manager, runner) = navigation_session(&directory, config, outputs, None).await;
        manager.advance_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Navigating);
        assert_eq!(swipe_count(&runner).await, 2);
    }

    #[tokio::test]
    async fn a_jump_landing_on_another_flow_page_pauses_without_input() {
        let directory = tempfile::tempdir().unwrap();
        let mut outputs = Vec::new();
        for state in [
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::Challenge,
            PageState::ActivityEntry,
        ] {
            outputs.push(frame(page_png(state)));
            outputs.push(tap());
        }
        // The jump from the entry page expects the stage page, but the challenge page
        // (the session's own page) appears instead.
        outputs.push(frame(page_png(PageState::Challenge)));
        let (manager, runner) =
            navigation_session(&directory, activity_config(&generic_pages()), outputs, None).await;
        for _ in 0..4 {
            manager.advance_activity().await.unwrap();
        }
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("非预期"));
        assert_eq!(swipe_count(&runner).await, 4);
    }

    async fn kicked_exploration_session(
        directory: &tempfile::TempDir,
        kicked: &[PageState],
    ) -> (DeviceManager, Arc<FakeRunner>) {
        let pages = exploration_pages();
        let page = |state: PageState| pages.iter().find(|(s, _)| *s == state).unwrap().1.clone();
        let mut outputs = Vec::new();
        for state in [
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::ChapterEntry,
            PageState::ChapterMap,
        ]
        .iter()
        .chain(kicked)
        {
            outputs.push(success_bytes(&page(*state)));
            outputs.push(success(""));
        }
        let (manager, runner) =
            navigation_session(directory, exploration_config(&pages), outputs, None).await;
        for _ in 0..4 {
            manager.advance_activity().await.unwrap();
        }
        (manager, runner)
    }

    #[tokio::test]
    async fn hard_exploration_navigates_back_through_the_gated_chapter_28_entry() {
        let directory = tempfile::tempdir().unwrap();
        let kicked = [
            PageState::StageEntry,
            PageState::ChapterEntry,
            PageState::ChapterMap,
        ];
        let (manager, runner) = kicked_exploration_session(&directory, &kicked).await;
        let mut session = manager.state.read().await.activity_session.clone();
        for _ in kicked {
            session = manager.advance_activity().await.unwrap();
        }

        assert_eq!(session.current_state, Some(PageState::ChapterMap));
        assert!(session.navigation.is_none());
        // Four flow taps, two gated jumps, then one target tap back on the chapter map.
        assert_eq!(swipe_count(&runner).await, 7);
        assert!(matches!(
            session.last_safe_action,
            Some(SafeAction::ExplorationTarget(0))
        ));
    }

    #[tokio::test]
    async fn hard_exploration_navigation_pauses_without_input_when_the_chapter_28_gate_fails() {
        let directory = tempfile::tempdir().unwrap();
        let (manager, runner) =
            kicked_exploration_session(&directory, &[PageState::StageEntry]).await;
        {
            // The chapter 28 entry is no longer on the exploration map.
            let mut state = manager.state.write().await;
            let config = &mut state.config.activity_configs[0];
            let other = config.states[0].features.clone();
            config.exploration.as_mut().unwrap().chapter_entry = other;
        }

        let session = manager.advance_activity().await.unwrap();

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(
            session
                .pause_reason
                .unwrap()
                .message
                .contains("第 28 章入口")
        );
        assert_eq!(swipe_count(&runner).await, 4);
    }

    fn explore_map(tickets: [u8; 3]) -> Vec<u8> {
        ticket_frame(TICKET_ICON, tickets)
    }

    fn loop_rect(left: u32, top: u32, width: u32, height: u32) -> Rect {
        Rect {
            left,
            top,
            width,
            height,
        }
    }

    /// Recognizes the explore map by its ticket-independent upper-left corner in `config`.
    fn use_explore_map(config: &mut ActivityConfig) {
        let feature = extract_feature(&explore_map(TICKETS_AT_CAP), loop_rect(0, 0, 8, 8)).unwrap();
        config
            .states
            .iter_mut()
            .find(|profile| profile.state == PageState::StageEntry)
            .unwrap()
            .features = vec![feature.clone()];
        if let Some(exploration) = config.exploration.as_mut() {
            exploration.chapter_entry = vec![feature];
        }
    }

    fn return_edge(from: PageState, action: Rect) -> NavigationEdge {
        NavigationEdge {
            from: PageRef::State(from),
            to: PageRef::State(PageState::StageEntry),
            action,
            click_delay: None,
            press_duration: None,
        }
    }

    fn loop_exploration_config() -> ActivityConfig {
        let mut config = marker_exploration_config(&exploration_pages());
        config.id = "exploration".into();
        use_explore_map(&mut config);
        config.ticket_gauge = ticket_gauge_config().ticket_gauge;
        config.navigation.edges.push(return_edge(
            PageState::ChapterEntry,
            loop_rect(14, 14, 2, 2),
        ));
        config
    }

    fn loop_raid_pages() -> Vec<(PageState, Vec<u8>)> {
        vec![
            (PageState::ActivityEntry, solid_png([240, 10, 10])),
            (PageState::StageEntry, solid_png([10, 240, 10])),
            (PageState::Challenge, solid_png([10, 10, 240])),
            (PageState::Opponent, solid_png([240, 120, 10])),
            (PageState::BattleReady, solid_png([120, 240, 10])),
            (PageState::Battling, solid_png([240, 240, 10])),
            (PageState::Reward, solid_png([240, 10, 240])),
            (PageState::Defeat, solid_png([10, 240, 240])),
        ]
    }

    fn loop_raid_config() -> ActivityConfig {
        let mut config = realm_raid_config(&loop_raid_pages());
        config.id = "raid".into();
        use_explore_map(&mut config);
        // After one loss and one win the grid has no opponent or refresh. The round must
        // still settle and return to the explore map without needing a third target.
        let raid = config.realm_raid.as_mut().unwrap();
        let unavailable = raid.progress_rewards[0].features.clone();
        for opponent in &mut raid.opponents[2..] {
            opponent.available_features = unavailable.clone();
        }
        raid.refresh.features = unavailable;
        config
            .navigation
            .edges
            .push(return_edge(PageState::Challenge, loop_rect(14, 0, 2, 2)));
        config
    }

    fn raid_page(state: PageState) -> Vec<u8> {
        loop_raid_pages()
            .into_iter()
            .find(|(candidate, _)| *candidate == state)
            .unwrap()
            .1
    }

    fn exploration_page(state: PageState) -> Vec<u8> {
        exploration_pages()
            .into_iter()
            .find(|(candidate, _)| *candidate == state)
            .unwrap()
            .1
    }

    /// Runs a farming loop over `script` (frame, whether a tap is expected after it) and checks
    /// that exactly the expected captures and taps were sent.
    async fn run_loop_script(
        exploration_runs: u32,
        raid_runs_per_round: u32,
        script: &[(Vec<u8>, bool)],
    ) -> ActivitySession {
        run_loop_with_config(
            loop_exploration_config(),
            exploration_runs,
            raid_runs_per_round,
            script,
        )
        .await
    }

    async fn run_loop_with_config(
        exploration: ActivityConfig,
        exploration_runs: u32,
        raid_runs_per_round: u32,
        script: &[(Vec<u8>, bool)],
    ) -> ActivitySession {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        for (frame, tap) in script {
            outputs.push(success_bytes(frame));
            if *tap {
                outputs.push(success(""));
            }
        }
        let steps = outputs.len();
        let expected_taps = script.iter().filter(|(_, tap)| *tap).count();
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager =
            DeviceManager::with_runner(directory.path().join("loop.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager.save_activity_config(exploration).await.unwrap();
        manager
            .save_activity_config(loop_raid_config())
            .await
            .unwrap();
        manager
            .start_farming_loop(
                "exploration".into(),
                "raid".into(),
                exploration_runs,
                raid_runs_per_round,
                60,
            )
            .await
            .unwrap();
        for _ in script {
            manager.advance_activity().await.unwrap();
        }
        let calls = runner.calls().await;
        assert_eq!(calls.len(), steps, "every queued output is consumed");
        assert_eq!(swipes(&calls).len(), expected_taps);
        manager.state.read().await.activity_session.clone()
    }

    #[tokio::test]
    async fn farming_loop_switches_to_raid_on_full_tickets_and_back_after_the_round() {
        let full = || explore_map(TICKETS_AT_CAP);
        let below = || explore_map(TICKETS_ONE_BELOW);
        let script = vec![
            // Two agreeing full readings at the explore map switch to realm raid, untapped.
            (full(), false),
            (full(), false),
            (full(), true),
            (raid_page(PageState::Challenge), true),
            (raid_page(PageState::Opponent), true),
            (raid_page(PageState::BattleReady), true),
            (raid_page(PageState::Battling), false),
            // A defeat is not counted.
            (raid_page(PageState::Defeat), true),
            (raid_page(PageState::Challenge), true),
            (raid_page(PageState::Opponent), true),
            (raid_page(PageState::BattleReady), true),
            (raid_page(PageState::Battling), false),
            (raid_page(PageState::Reward), true),
            // The round's win settles at the challenge page; no opponent is tapped.
            (raid_page(PageState::Challenge), false),
            (raid_page(PageState::Challenge), true),
            // Back at the explore map: switch to exploration, then read two non-full frames.
            (below(), false),
            (below(), false),
            (below(), false),
            (below(), true),
            (exploration_page(PageState::ChapterEntry), true),
            (chapter_map(Some((2, 2)), false), true),
            (exploration_page(PageState::BattleReady), true),
            (exploration_page(PageState::Battling), false),
            (exploration_page(PageState::Reward), true),
            (chapter_map(None, true), true),
            // The chapter is done: return to the explore map instead of re-entering.
            (exploration_page(PageState::ChapterEntry), false),
            (exploration_page(PageState::ChapterEntry), true),
            (below(), false),
            (below(), false),
            (below(), true),
            (exploration_page(PageState::ChapterEntry), true),
            (chapter_map(Some((5, 8)), false), true),
            (exploration_page(PageState::BattleReady), true),
            (exploration_page(PageState::Battling), false),
            (exploration_page(PageState::Reward), true),
            (chapter_map(Some((1, 1)), false), false),
        ];

        let session = run_loop_script(2, 1, &script).await;

        let farming_loop = session.farming_loop.clone().unwrap();
        assert_eq!(session.status, TaskStatus::Completed);
        assert_eq!(session.config_id, "exploration");
        assert_eq!(session.completed_runs, 2);
        assert_eq!(farming_loop.phase, LoopPhase::Exploration);
        assert_eq!(farming_loop.raid_rounds, 1);
        assert_eq!(farming_loop.raid_runs, 1);
        assert_eq!(farming_loop.ticket_verdict, Some(TicketVerdict::NotFull));
    }

    #[tokio::test]
    async fn farming_loop_does_not_count_a_reward_that_disappeared_before_the_tap() {
        let mut config = loop_exploration_config();
        config
            .states
            .iter_mut()
            .find(|profile| profile.state == PageState::Reward)
            .unwrap()
            .require_stable = true;
        let below = || explore_map(TICKETS_ONE_BELOW);
        let frames = [
            (below(), false),
            (below(), false),
            (below(), true),
            (exploration_page(PageState::ChapterEntry), true),
            (chapter_map(Some((2, 2)), false), true),
            (exploration_page(PageState::BattleReady), true),
            (exploration_page(PageState::Battling), false),
            (exploration_page(PageState::Reward), false),
            (chapter_map(Some((2, 2)), false), false),
        ];

        let session = run_loop_with_config(config, 1, 1, &frames).await;
        assert_eq!(session.completed_runs, 0);
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("领取"));
    }

    #[tokio::test]
    async fn farming_loop_cannot_skip_settlement_to_read_full_tickets() {
        let below = || explore_map(TICKETS_ONE_BELOW);
        let frames = [
            (below(), false),
            (below(), false),
            (below(), true),
            (exploration_page(PageState::ChapterEntry), true),
            (chapter_map(Some((2, 2)), false), true),
            (exploration_page(PageState::BattleReady), true),
            (exploration_page(PageState::Battling), false),
            (exploration_page(PageState::Reward), true),
            (explore_map(TICKETS_AT_CAP), false),
        ];
        let session = run_loop_script(2, 1, &frames).await;
        assert_eq!(session.status, TaskStatus::Paused);
        assert_eq!(session.completed_runs, 0);
        assert_eq!(session.return_to, None);
        assert_eq!(
            session.farming_loop.unwrap().ticket_verdict,
            Some(TicketVerdict::NotFull)
        );
    }

    #[tokio::test]
    async fn farming_loop_rechecks_a_non_full_map_after_a_pause_before_entry() {
        let below = || explore_map(TICKETS_ONE_BELOW);
        let full = || explore_map(TICKETS_AT_CAP);
        let (manager, runner) = loop_manager(&[
            (below(), false),
            (below(), false),
            (full(), false),
            (full(), false),
            (full(), false),
        ])
        .await;
        manager.advance_activity().await.unwrap();
        let ready = manager.advance_activity().await.unwrap();
        assert_eq!(ready.return_to, None);
        manager.pause_activity("用户暂停").await;

        let resumed = manager.resume_activity().await.unwrap();
        assert_eq!(resumed.return_to, Some(PageState::StageEntry));
        assert_eq!(
            manager.advance_activity().await.unwrap().config_id,
            "exploration"
        );
        assert_eq!(manager.advance_activity().await.unwrap().config_id, "raid");
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn an_ongoing_battle_only_closes_a_unique_confirmed_popup() {
        let mut config = loop_exploration_config();
        let battle = exploration_page(PageState::Battling);
        let mut overlay = image::load_from_memory(&battle).unwrap().to_rgb8();
        for y in 0..4 {
            for x in 0..4 {
                overlay.put_pixel(x, y, Rgb([60, 60, 60]));
            }
        }
        let overlay = encode_png(overlay);
        assert_eq!(
            crate::activity::recognize(&overlay, &config)
                .unwrap()
                .matched_state,
            Some(PageState::Battling)
        );
        for left in [0, 8] {
            config.known_popups.push(KnownPopup {
                name: format!("global-{left}"),
                features: vec![extract_feature(&overlay, loop_rect(0, 0, 4, 4)).unwrap()],
                close_action: loop_rect(left, 1, 4, 4),
                click_delay: None,
                press_duration: None,
                page: None,
            });
        }
        let below = || explore_map(TICKETS_ONE_BELOW);
        let script = [
            (below(), false),
            (below(), false),
            (below(), true),
            (exploration_page(PageState::ChapterEntry), true),
            (chapter_map(Some((2, 2)), false), true),
            (exploration_page(PageState::BattleReady), true),
            (battle, false),
            (overlay.clone(), false),
        ];
        let session = run_loop_with_config(config.clone(), 2, 1, &script).await;
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("弹窗"));

        config.known_popups.pop();
        for scope in [None, Some(PageRef::State(PageState::Battling))] {
            config.known_popups[0].page = scope.map(PopupScope::Page);
            let pending = run_loop_with_config(config.clone(), 2, 1, &script).await;
            assert_eq!(pending.status, TaskStatus::Battling);
            let mut confirmed = script.to_vec();
            confirmed.push((overlay.clone(), true));
            let closed = run_loop_with_config(config.clone(), 2, 1, &confirmed).await;
            assert_eq!(closed.status, TaskStatus::Battling);
        }
    }

    #[tokio::test]
    async fn farming_loop_keeps_exploring_when_a_battle_frame_looks_like_the_explore_map() {
        let below = || explore_map(TICKETS_ONE_BELOW);
        let full = explore_map(TICKETS_AT_CAP);
        let mut config = loop_exploration_config();
        config.known_popups.push(KnownPopup {
            name: "map-only".into(),
            features: vec![extract_feature(&full, loop_rect(0, 8, 16, 8)).unwrap()],
            close_action: loop_rect(0, 1, 4, 4),
            click_delay: None,
            press_duration: None,
            page: Some(PopupScope::Page(PageRef::State(PageState::StageEntry))),
        });
        let script = vec![
            (below(), false),
            (below(), false),
            (below(), true),
            (exploration_page(PageState::ChapterEntry), true),
            (chapter_map(Some((2, 2)), false), true),
            (exploration_page(PageState::BattleReady), true),
            (exploration_page(PageState::Battling), false),
            // Two matching overlays on a false map must not trigger a popup tap in battle.
            (full.clone(), false),
            (full, false),
            (exploration_page(PageState::Battling), false),
            (exploration_page(PageState::Reward), true),
        ];

        let session = run_loop_with_config(config, 2, 1, &script).await;

        assert_ne!(session.status, TaskStatus::Paused);
        assert_eq!(session.return_to, None);
        assert_eq!(session.current_state, Some(PageState::Reward));
    }

    #[tokio::test]
    async fn farming_loop_returns_to_an_explore_map_that_outlasts_the_battle_grace() {
        let directory = tempfile::tempdir().unwrap();
        let below = || explore_map(TICKETS_ONE_BELOW);
        let mut frames = vec![
            (below(), false),
            (below(), false),
            (below(), true),
            (exploration_page(PageState::ChapterEntry), true),
            (chapter_map(Some((2, 2)), false), true),
            (exploration_page(PageState::BattleReady), true),
            (exploration_page(PageState::Battling), false),
        ];
        frames.extend(std::iter::repeat_with(|| (below(), false)).take(4));
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        for (frame, tapped) in &frames {
            outputs.push(success_bytes(frame));
            if *tapped {
                outputs.push(success(""));
            }
        }
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let runtime = Arc::new(FakeActivityRuntime::new(5));
        let manager = DeviceManager::with_runner_and_activity_runtime(
            directory.path().join("loop.json"),
            runner.clone(),
            runtime.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(loop_exploration_config())
            .await
            .unwrap();
        manager
            .save_activity_config(loop_raid_config())
            .await
            .unwrap();
        manager
            .start_farming_loop("exploration".into(), "raid".into(), 2, 1, 60)
            .await
            .unwrap();
        for _ in 0..8 {
            manager.advance_activity().await.unwrap();
        }
        assert_eq!(swipe_count(&runner).await, 4);
        let waiting = manager.state.read().await.activity_session.clone();
        assert_eq!(waiting.return_to, None);

        runtime.advance(TRANSITION_GRACE);
        let session = manager.advance_activity().await.unwrap();

        assert_ne!(session.status, TaskStatus::Paused);
        assert_eq!(
            session.return_to,
            Some(PageState::StageEntry),
            "a lasting explore map is a return to it"
        );
        assert_eq!(swipe_count(&runner).await, 4);
    }

    #[tokio::test]
    async fn farming_loop_low_confidence_breaks_the_full_streak_before_switching() {
        let full = || explore_map(TICKETS_AT_CAP);
        let script = [
            (full(), false),
            (explore_map([150; 3]), false),
            (full(), false),
        ];
        let pending = run_loop_script(2, 1, &script).await;
        assert_eq!(pending.status, TaskStatus::Navigating);
        let pending_loop = pending.farming_loop.unwrap();
        assert_eq!(pending_loop.phase, LoopPhase::Exploration);
        assert_eq!(pending_loop.ticket_verdict, Some(TicketVerdict::Unknown));

        let mut recovered = script.to_vec();
        recovered.push((full(), false));
        let session = run_loop_script(2, 1, &recovered).await;
        assert_eq!(session.farming_loop.unwrap().phase, LoopPhase::RealmRaid);
    }

    #[tokio::test]
    async fn farming_loop_low_confidence_pauses_without_input_after_bounded_retries() {
        let script = vec![(explore_map([150; 3]), false); 5];
        let session = run_loop_script(2, 1, &script).await;
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(
            session
                .pause_reason
                .unwrap()
                .message
                .contains("读数置信度不足")
        );
    }

    #[tokio::test]
    async fn farming_loop_blocks_overlapping_popups_instead_of_using_the_map_beneath() {
        let full = explore_map(TICKETS_AT_CAP);
        let mut config = loop_exploration_config();
        // One rule is global, the other belongs to the page first seen in this capture.
        for (left, page) in [(0, None), (8, Some(PageRef::State(PageState::StageEntry)))] {
            config.known_popups.push(KnownPopup {
                name: format!("popup-{left}"),
                features: vec![extract_feature(&full, loop_rect(0, 0, 8, 8)).unwrap()],
                close_action: loop_rect(left, 1, 4, 4),
                click_delay: None,
                press_duration: None,
                page: page.map(PopupScope::Page),
            });
        }
        let (manager, runner) = loop_manager(&[(full.clone(), false), (full, false)]).await;
        manager.stop_activity().await;
        manager.save_activity_config(config).await.unwrap();
        manager
            .start_farming_loop("exploration".into(), "raid".into(), 2, 1, 60)
            .await
            .unwrap();
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("弹窗"));
        assert_eq!(session.farming_loop.unwrap().ticket_verdict, None);
        let preview = manager
            .preview_activity_recognition("exploration")
            .await
            .unwrap();
        assert!(preview.matched_page.is_none());
        assert!(preview.reason.unwrap().contains("弹窗"));
        let error = manager.resume_activity().await.unwrap_err();
        assert!(error.message.contains("弹窗"));
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn farming_loop_checks_the_destination_for_popups_before_switching() {
        let full = explore_map(TICKETS_AT_CAP);
        let mut raid = loop_raid_config();
        raid.known_popups.push(KnownPopup {
            name: "raid overlay".into(),
            features: vec![extract_feature(&full, loop_rect(0, 0, 8, 8)).unwrap()],
            close_action: loop_rect(0, 1, 4, 4),
            click_delay: None,
            press_duration: None,
            page: Some(PopupScope::Page(PageRef::State(PageState::StageEntry))),
        });
        let (manager, runner) = loop_manager(&[(full.clone(), false), (full, false)]).await;
        manager.stop_activity().await;
        manager.save_activity_config(raid).await.unwrap();
        manager
            .start_farming_loop("exploration".into(), "raid".into(), 2, 1, 60)
            .await
            .unwrap();
        manager.advance_activity().await.unwrap();
        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("弹窗"));
        assert_eq!(session.config_id, "exploration");
        assert_eq!(session.farming_loop.unwrap().raid_rounds, 0);
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn farming_loop_ticket_retry_never_navigates_or_closes_a_popup() {
        let chapter = exploration_page(PageState::ChapterEntry);
        let script = [(explore_map([150; 3]), false), (chapter.clone(), false)];
        let session = run_loop_script(2, 1, &script).await;
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("探索地图"));

        let mut config = loop_exploration_config();
        config.known_popups.push(KnownPopup {
            name: "popup".into(),
            features: vec![extract_feature(&chapter, loop_rect(0, 0, 16, 16)).unwrap()],
            close_action: loop_rect(1, 1, 4, 4),
            click_delay: None,
            press_duration: None,
            page: None,
        });
        let session = run_loop_with_config(config, 2, 1, &script).await;
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("弹窗"));
    }

    #[tokio::test]
    async fn farming_loop_pauses_without_input_when_only_the_ticket_digits_are_covered() {
        let full = explore_map(TICKETS_AT_CAP);
        let mut covered = image::load_from_memory(&full).unwrap().to_rgb8();
        for y in 8..16 {
            for x in 0..16 {
                covered.put_pixel(x, y, Rgb([20, 40, 60]));
            }
        }
        let session = run_loop_script(2, 1, &[(full, false), (encode_png(covered), false)]).await;
        assert_eq!(session.status, TaskStatus::Paused);
        assert_eq!(session.config_id, "exploration");
        assert_eq!(
            session.farming_loop.unwrap().ticket_verdict,
            Some(TicketVerdict::Unknown)
        );
        assert!(session.pause_reason.unwrap().message.contains("遮挡"));
    }

    #[tokio::test]
    async fn farming_loop_pauses_without_input_when_the_ticket_count_is_unknown() {
        let session =
            run_loop_script(2, 1, &[(ticket_frame([10, 10, 60], TICKETS_AT_CAP), false)]).await;

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(
            session
                .pause_reason
                .unwrap()
                .message
                .contains("无法确定挑战券张数")
        );
    }

    #[tokio::test]
    async fn farming_loop_pauses_without_input_when_readings_keep_disagreeing() {
        let full = || explore_map(TICKETS_AT_CAP);
        let below = || explore_map(TICKETS_ONE_BELOW);
        let session = run_loop_script(
            2,
            1,
            &[
                (full(), false),
                (below(), false),
                (full(), false),
                (below(), false),
                (full(), false),
            ],
        )
        .await;

        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("不一致"));
    }

    #[tokio::test]
    async fn farming_loop_requires_both_ticket_samples_on_the_same_source_to_start() {
        let (manager, runner) = loop_manager(&[]).await;
        manager.stop_activity().await;
        let mut exploration = loop_exploration_config();
        let sources = &mut exploration.ticket_gauge.as_mut().unwrap().sources;
        let mut second = sources[0].clone();
        second.name = "章节弹窗".into();
        second.one_below_full = None;
        sources[0].full = None;
        sources.push(second);
        manager.save_activity_config(exploration).await.unwrap();

        let error = manager
            .start_farming_loop("exploration".into(), "raid".into(), 2, 1, 60)
            .await
            .unwrap_err();
        assert_eq!(error.code, "FARMING_LOOP_CONFIG_INVALID");
        assert!(error.message.contains("挑战券"));
        assert_eq!(
            manager.snapshot().await.activity_session.status,
            TaskStatus::Idle
        );
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn farming_loop_rejects_configs_that_cannot_return_and_unbounded_budgets() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("loop.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        let mut raid = loop_raid_config();
        raid.navigation.edges.clear();
        let mut exploration = loop_exploration_config();
        exploration.ticket_gauge = None;
        manager.save_activity_config(exploration).await.unwrap();
        manager.save_activity_config(raid).await.unwrap();
        let start = |runs, raids, minutes| {
            manager.start_farming_loop("exploration".into(), "raid".into(), runs, raids, minutes)
        };
        assert_eq!(
            start(2, 1, 60).await.unwrap_err().code,
            "FARMING_LOOP_CONFIG_INVALID"
        );

        manager
            .save_activity_config(loop_exploration_config())
            .await
            .unwrap();
        let error = start(2, 1, 60).await.unwrap_err();
        assert_eq!(error.code, "FARMING_LOOP_CONFIG_INVALID");
        assert!(error.message.contains("九宫格"));

        manager
            .save_activity_config(loop_raid_config())
            .await
            .unwrap();
        for (runs, raids, minutes) in [(0, 1, 60), (2, 31, 60), (2, 1, 0), (201, 1, 60)] {
            assert_eq!(
                start(runs, raids, minutes).await.unwrap_err().code,
                "FARMING_LOOP_BUDGET_INVALID"
            );
        }
        assert!(start(2, 30, 600).await.is_ok());
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn farming_loop_pauses_at_its_time_limit_and_stays_idle_after_stop() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ]));
        let runtime = Arc::new(FakeActivityRuntime::new(3));
        let manager = DeviceManager::with_runner_and_activity_runtime(
            directory.path().join("loop.json"),
            runner.clone(),
            runtime.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(loop_exploration_config())
            .await
            .unwrap();
        manager
            .save_activity_config(loop_raid_config())
            .await
            .unwrap();
        manager
            .start_farming_loop("exploration".into(), "raid".into(), 2, 1, 1)
            .await
            .unwrap();
        runtime.advance(Duration::from_secs(61));

        let session = manager.advance_activity().await.unwrap();
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains("总时长"));

        manager.stop_activity().await;
        assert_eq!(
            manager.advance_activity().await.unwrap_err().code,
            "ACTIVITY_NOT_RUNNING"
        );
        assert_eq!(
            runner.calls().await.len(),
            2,
            "no capture or tap after the limit"
        );
    }

    #[tokio::test]
    async fn farming_loop_cancels_a_tap_delayed_past_the_time_limit() {
        check_delayed_loop_click(1, "总时长").await;
        check_delayed_loop_click(2, "页面状态转换超时").await;
    }

    async fn check_delayed_loop_click(max_minutes: u32, reason: &str) {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let below = explore_map(TICKETS_ONE_BELOW);
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&below),
            success_bytes(&below),
            success_bytes(&below),
            tap(),
        ]));
        let runtime = Arc::new(FakeActivityRuntime::new(3));
        let manager = DeviceManager::with_runner_and_activity_runtime(
            directory.path().join("loop.json"),
            runner.clone(),
            runtime.clone(),
        );
        manager.set_adb_path(adb_path).await.unwrap();
        let mut exploration = loop_exploration_config();
        exploration.click_delay = TimingRange {
            minimum_ms: 1000,
            maximum_ms: 1000,
        };
        manager.save_activity_config(exploration).await.unwrap();
        manager
            .save_activity_config(loop_raid_config())
            .await
            .unwrap();
        manager
            .start_farming_loop("exploration".into(), "raid".into(), 2, 1, max_minutes)
            .await
            .unwrap();
        manager.advance_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        runtime.advance(Duration::from_millis(59_500));

        let session = manager.advance_activity().await.unwrap();
        assert_eq!(runtime.sleeps(), [Duration::from_secs(1)]);
        assert_eq!(swipe_count(&runner).await, 0);
        assert_eq!(session.status, TaskStatus::Paused);
        assert!(session.pause_reason.unwrap().message.contains(reason));

        // The expired loop must not block an explicit manual tap while paused.
        manager.tap_screen(Point { x: 8, y: 8 }).await.unwrap();
        assert_eq!(swipe_count(&runner).await, 1);
    }

    #[tokio::test]
    async fn farming_loop_resumes_after_a_user_pause_at_the_explore_map_checkpoint() {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let full = explore_map(TICKETS_AT_CAP);
        let runner = Arc::new(FakeRunner::with_outputs(vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            success_bytes(&full),
            success_bytes(&full),
            success_bytes(&full),
        ]));
        let manager =
            DeviceManager::with_runner(directory.path().join("loop.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(loop_exploration_config())
            .await
            .unwrap();
        manager
            .save_activity_config(loop_raid_config())
            .await
            .unwrap();
        manager
            .start_farming_loop("exploration".into(), "raid".into(), 2, 1, 60)
            .await
            .unwrap();
        assert_eq!(
            manager.pause_activity("用户暂停").await.status,
            TaskStatus::Paused
        );

        let resumed = manager.resume_activity().await.unwrap();
        assert_eq!(resumed.return_to, Some(PageState::StageEntry));
        manager.advance_activity().await.unwrap();
        let session = manager.advance_activity().await.unwrap();

        assert_eq!(session.config_id, "raid");
        assert_eq!(session.farming_loop.unwrap().phase, LoopPhase::RealmRaid);
        assert_eq!(swipe_count(&runner).await, 0);

        // Editing the idle exploration phase's configuration also pauses the loop.
        manager
            .save_activity_config(loop_exploration_config())
            .await
            .unwrap();
        let paused = manager.state.read().await.activity_session.clone();
        assert_eq!(paused.status, TaskStatus::Paused);
        assert!(paused.pause_reason.unwrap().message.contains("已修改"));
    }

    /// A started farming loop whose runner answers captures with `frames` in order, each followed
    /// by a tap reply when its flag is set.
    async fn loop_manager(frames: &[(Vec<u8>, bool)]) -> (DeviceManager, Arc<FakeRunner>) {
        let directory = tempfile::tempdir().unwrap();
        let adb_path = directory.path().join("adb.exe");
        std::fs::write(&adb_path, []).unwrap();
        let mut outputs = vec![
            success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
            success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
        ];
        for (frame, tap) in frames {
            outputs.push(success_bytes(frame));
            if *tap {
                outputs.push(success(""));
            }
        }
        let runner = Arc::new(FakeRunner::with_outputs(outputs));
        let manager =
            DeviceManager::with_runner(directory.keep().join("loop.json"), runner.clone());
        manager.set_adb_path(adb_path).await.unwrap();
        manager
            .save_activity_config(loop_exploration_config())
            .await
            .unwrap();
        manager
            .save_activity_config(loop_raid_config())
            .await
            .unwrap();
        manager
            .start_farming_loop("exploration".into(), "raid".into(), 2, 1, 60)
            .await
            .unwrap();
        (manager, runner)
    }

    #[tokio::test]
    async fn hard_exploration_preview_shows_only_trusted_actions_without_tapping() {
        let marker = chapter_map(Some((6, 6)), false);
        let (manager, runner) = loop_manager(&[
            (marker.clone(), false),
            (marker, false),
            (exploration_page(PageState::ChapterEntry), false),
        ])
        .await;
        manager.stop_activity().await;
        let preview = || async {
            manager.capture_screen().await.unwrap();
            let result = manager
                .preview_activity_recognition("exploration")
                .await
                .unwrap();
            serde_json::to_value(result).unwrap()["explorationPreview"].clone()
        };
        let found = preview().await;
        assert_eq!(
            found["region"],
            serde_json::json!({"left":6,"top":6,"width":4,"height":4})
        );
        assert!(found["label"].as_str().unwrap().contains("普通目标"));

        let mut config = loop_exploration_config();
        let exploration = config.exploration.as_mut().unwrap();
        let mut boss = exploration.markers[0].clone();
        boss.name = "首领".into();
        exploration.markers.push(boss);
        exploration.chapter_requirements[0] = exploration.chapter_entry[0].clone();
        manager.save_activity_config(config).await.unwrap();
        let ambiguous = preview().await;
        assert!(ambiguous["region"].is_null());
        assert!(ambiguous["label"].as_str().unwrap().contains("不唯一"));
        let wrong_chapter = preview().await;
        assert!(wrong_chapter["region"].is_null());
        assert!(
            wrong_chapter["label"]
                .as_str()
                .unwrap()
                .contains("困难第 28 章")
        );
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn farming_loop_resumes_at_the_chapter_popup_by_returning_to_read_tickets() {
        let below = || explore_map(TICKETS_ONE_BELOW);
        let chapter = || exploration_page(PageState::ChapterEntry);
        let frames = [
            (below(), false),
            (below(), false),
            (below(), true),
            (chapter(), true),
            (chapter_map(None, true), true),
            (chapter(), false),
            (chapter(), true),
            (explore_map(TICKETS_AT_CAP), false),
            (explore_map(TICKETS_AT_CAP), false),
        ];
        let (manager, runner) = loop_manager(&frames).await;
        for _ in 0..5 {
            manager.advance_activity().await.unwrap();
        }
        manager.pause_activity("用户暂停").await;

        let resumed = manager.resume_activity().await.unwrap();
        assert_eq!(resumed.return_to, Some(PageState::StageEntry));
        manager.advance_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        let session = manager.advance_activity().await.unwrap();
        let progress = session.farming_loop.unwrap();
        assert_eq!(progress.phase, LoopPhase::RealmRaid);
        assert_eq!(progress.exploration_runs, 0);
        assert_eq!(swipe_count(&runner).await, 4);
    }

    fn grid_with_popup_patch(color: [u8; 3]) -> Vec<u8> {
        let grid = raid_page(PageState::Challenge);
        let mut image = image::load_from_memory(&grid).unwrap().to_rgb8();
        for y in 12..16 {
            for x in 0..4 {
                image.put_pixel(x, y, Rgb(color));
            }
        }
        encode_png(image)
    }

    #[tokio::test]
    async fn raid_return_never_closes_a_popup_on_top_of_an_opponent() {
        check_popup_on_return(false).await;
        check_popup_on_return(true).await;
    }

    async fn check_popup_on_return(ambiguous: bool) {
        let full = || explore_map(TICKETS_AT_CAP);
        let grid = raid_page(PageState::Challenge);
        // A patch of the settled grid now looks like the sole global popup rule.
        let changed = grid_with_popup_patch([255; 3]);
        let mut raid = loop_raid_config();
        raid.known_popups.push(KnownPopup {
            name: "overlay".into(),
            features: vec![extract_feature(&changed, loop_rect(0, 12, 4, 4)).unwrap()],
            close_action: raid.realm_raid.as_ref().unwrap().opponents[7].action,
            click_delay: None,
            press_duration: None,
            page: None,
        });
        if ambiguous {
            raid.navigation.pages.push(NavigationPage {
                id: "other".into(),
                name: "other".into(),
                features: raid.known_popups[0].features.clone(),
            });
            let result = crate::activity::recognize(&changed, &raid).unwrap();
            assert_eq!(result.reason.as_deref(), Some("ambiguous"));
            // An idle preview must detect the risk without relying on session history.
            let preview = raid.preview_recognition(&changed, None).unwrap();
            assert!(preview.reason.unwrap().contains("对手"));
        }
        let frames = [
            (full(), false),
            (full(), false),
            (full(), true),
            (grid.clone(), true),
            (raid_page(PageState::Opponent), true),
            (raid_page(PageState::BattleReady), true),
            (raid_page(PageState::Battling), false),
            (raid_page(PageState::Reward), true),
            (grid, false),
            (changed.clone(), false),
            (changed.clone(), false),
            (changed.clone(), false), // resume after calibration
            (changed, true),          // the return jump
            (explore_map(TICKETS_ONE_BELOW), false),
        ];
        let (manager, runner) = loop_manager(&frames).await;
        manager.stop_activity().await;
        manager.save_activity_config(raid.clone()).await.unwrap();
        manager
            .start_farming_loop("exploration".into(), "raid".into(), 2, 1, 60)
            .await
            .unwrap();
        for _ in 0..9 {
            manager.advance_activity().await.unwrap();
        }
        let settled = manager.snapshot().await.activity_session;
        assert_eq!(settled.completed_runs, 1);
        assert_eq!(settled.return_to, Some(PageState::StageEntry));
        assert_eq!(swipe_count(&runner).await, 5);
        let paused = manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 5, "no tap on the eighth card");
        assert_eq!(paused.status, TaskStatus::Paused);
        let reason = paused.pause_reason.unwrap().message;
        assert!(reason.contains("对手"));
        let preview = manager.preview_activity_recognition("raid").await.unwrap();
        assert_eq!(preview.matched_page, None);
        assert_eq!(preview.reason.as_ref(), Some(&reason));
        assert_eq!(manager.resume_activity().await.unwrap_err().message, reason);
        assert_eq!(swipe_count(&runner).await, 5);

        if ambiguous {
            // Narrowing a popup rule must never resolve ambiguity between two pages.
            raid.known_popups[0].page = Some(PopupScope::AfterRaidRefresh);
            manager.save_activity_config(raid).await.unwrap();
            let preview = manager.preview_activity_recognition("raid").await.unwrap();
            assert_eq!(preview.reason.as_deref(), Some("ambiguous"));
            assert!(manager.resume_activity().await.is_err());
            assert_eq!(swipe_count(&runner).await, 5);
            return;
        }

        // Narrowing just this rule makes the same normal grid safe for the pending jump.
        raid.known_popups[0].page = Some(PopupScope::AfterRaidRefresh);
        manager.save_activity_config(raid).await.unwrap();
        let preview = manager.preview_activity_recognition("raid").await.unwrap();
        assert_eq!(preview.matched_state, Some(PageState::Challenge));
        let resumed = manager.resume_activity().await.unwrap();
        assert_eq!(resumed.completed_runs, 1);
        assert_eq!(resumed.return_to, Some(PageState::StageEntry));
        manager.advance_activity().await.unwrap();
        let returned = manager.advance_activity().await.unwrap();
        let progress = returned.farming_loop.unwrap();
        assert_eq!(progress.phase, LoopPhase::Exploration);
        assert_eq!((progress.raid_rounds, progress.raid_runs), (1, 1));
        let taps = swipes(&runner.calls().await);
        assert_eq!(taps.len(), 6);
        let (x, y) = tap_point(&taps[5]);
        assert!(x >= 14 && y < 2, "only the return button may be tapped");
    }

    async fn prepare_raid_refresh(
        modal: &[u8],
        after_refresh: &[(Vec<u8>, bool)],
    ) -> (DeviceManager, Arc<FakeRunner>) {
        let feature = extract_feature(modal, loop_rect(0, 12, 4, 4)).unwrap();
        let mut config = loop_raid_config();
        let raid = config.realm_raid.as_mut().unwrap();
        raid.refresh.features = raid.opponents[0].available_features.clone();
        for opponent in &mut raid.opponents {
            opponent.available_features = raid.progress_rewards[0].features.clone();
        }
        // The fading prompt can also look like a newly available opponent.
        raid.opponents[0].available_features = vec![feature.clone()];
        config.known_popups.push(KnownPopup {
            name: "confirmation".into(),
            features: vec![feature],
            close_action: raid.opponents[7].action,
            click_delay: None,
            press_duration: None,
            page: Some(PopupScope::AfterRaidRefresh),
        });
        let mut frames = vec![
            (raid_page(PageState::ActivityEntry), true),
            (explore_map(TICKETS_ONE_BELOW), true),
            (raid_page(PageState::Challenge), true),
        ];
        frames.extend_from_slice(after_refresh);
        let (manager, runner) = loop_manager(&frames).await;
        manager.stop_activity().await;
        manager.save_activity_config(config).await.unwrap();
        manager.start_activity("raid".into(), 1).await.unwrap();
        manager.advance_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        (manager, runner)
    }

    #[tokio::test]
    async fn a_manual_tap_cancels_pending_raid_refresh_confirmation() {
        let modal = solid_png([120; 3]);
        let (manager, runner) = prepare_raid_refresh(
            &modal,
            &[
                (modal.clone(), true), // the user taps while the first match is pending
                (modal.clone(), false),
                (modal.clone(), false),
            ],
        )
        .await;
        manager.advance_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        assert_eq!(swipe_count(&runner).await, 3);
        manager.tap_screen(Point { x: 8, y: 8 }).await.unwrap();
        for _ in 0..2 {
            manager.advance_activity().await.unwrap();
            assert_eq!(
                swipe_count(&runner).await,
                4,
                "only the manual tap was sent"
            );
        }
    }

    #[tokio::test]
    async fn manual_capture_breaks_raid_popup_confirmation() {
        let modal = solid_png([120; 3]);
        for invalid in [false, true] {
            let intervening = if invalid {
                solid_png([0; 3])
            } else {
                raid_page(PageState::Challenge)
            };
            let (manager, runner) = prepare_raid_refresh(
                &modal,
                &[
                    (modal.clone(), false),
                    (intervening, false),
                    (modal.clone(), false),
                    (modal.clone(), true),
                ],
            )
            .await;
            manager.advance_activity().await.unwrap();
            manager.advance_activity().await.unwrap();
            assert_eq!(manager.capture_screen().await.is_err(), invalid);
            manager.advance_activity().await.unwrap();
            assert_eq!(swipe_count(&runner).await, 3);
            manager.advance_activity().await.unwrap();
            assert_eq!(swipe_count(&runner).await, 4);
        }
    }

    #[tokio::test]
    async fn raid_refresh_confirmation_requires_a_refresh_and_two_fresh_matches() {
        let modal = solid_png([120; 3]);
        let fading = grid_with_popup_patch([120; 3]);
        let (manager, runner) = prepare_raid_refresh(
            &modal,
            &[
                (modal.clone(), false),
                (modal.clone(), true),
                (modal.clone(), false),
                (modal.clone(), false),
                (fading.clone(), false),
                (fading, false),
            ],
        )
        .await;
        let refreshed = manager.advance_activity().await.unwrap();
        assert_eq!(
            refreshed.last_safe_action,
            Some(SafeAction::RealmRaidRefresh)
        );
        for expected in [3, 4, 4, 4] {
            manager.advance_activity().await.unwrap();
            assert_eq!(swipe_count(&runner).await, expected);
        }
        let paused = manager.advance_activity().await.unwrap();
        assert_eq!(paused.status, TaskStatus::Paused);
        assert!(paused.pause_reason.unwrap().message.contains("对手"));
        assert!(
            manager
                .resume_activity()
                .await
                .unwrap_err()
                .message
                .contains("对手")
        );
        let taps = swipes(&runner.calls().await);
        assert_eq!(taps.len(), 4);
        assert_eq!(tap_point(&taps[2]), (12, 12));
        assert_eq!(tap_point(&taps[3]), (8, 2));
    }

    async fn manual_tap_before_action_reply(
        manager: &mut DeviceManager,
        runner: &FakeRunner,
    ) -> ActivitySession {
        manager.activity_runtime = Arc::new(FakeActivityRuntime::new(42));
        let sent = swipe_count(runner).await;
        // Queue a manual swipe reply immediately after the capture and task tap.
        runner.outputs.lock().await.insert(2, Ok(tap()));
        let replies = runner.swipe_reply.lock().await;
        let action = manager.advance_activity();
        let manual = manager.tap_screen(Point { x: 8, y: 8 });
        tokio::pin!(action, manual);
        tokio::select! {
            biased;
            _ = &mut action => panic!("task tap finished without its reply"),
            _ = &mut manual => panic!("manual tap finished without its reply"),
            () = std::future::ready(()) => {}
        }
        assert_eq!(swipe_count(runner).await, sent + 2);
        drop(replies);
        let session = action.await.unwrap();
        manual.await.unwrap();
        session
    }

    #[tokio::test]
    async fn a_manual_tap_before_the_raid_refresh_reply_prevents_automatic_confirmation() {
        let modal = solid_png([120; 3]);
        let (mut manager, runner) =
            prepare_raid_refresh(&modal, &[(modal.clone(), false), (modal.clone(), false)]).await;
        let refreshed = manual_tap_before_action_reply(&mut manager, &runner).await;
        assert_eq!(
            refreshed.last_safe_action,
            Some(SafeAction::RealmRaidRefresh)
        );
        for _ in 0..2 {
            let step = manager.advance_activity().await.unwrap();
            assert_eq!(step.last_event.unwrap().kind, "waitingForTransition");
        }
        assert_eq!(swipe_count(&runner).await, 4);
    }

    fn raid_through_ready() -> Vec<(Vec<u8>, bool)> {
        vec![
            (explore_map(TICKETS_AT_CAP), false),
            (explore_map(TICKETS_AT_CAP), false),
            (explore_map(TICKETS_AT_CAP), true),
            (raid_page(PageState::Challenge), true),
            (raid_page(PageState::Opponent), true),
            (raid_page(PageState::BattleReady), true),
        ]
    }

    #[tokio::test]
    async fn raid_result_without_battle_waits_for_fresh_stable_frames_and_returns_once() {
        let mut frames = raid_through_ready();
        // The field trace went from an acknowledged ready tap through seven unknown
        // frames straight to the reward. A transient result must not commit the state.
        frames.extend(vec![(solid_png([120; 3]), false); 7]);
        frames.extend([
            (raid_page(PageState::Defeat), false),
            (raid_page(PageState::Reward), false),
            (solid_png([120; 3]), false),
            // Still a unique reward, but the sampled regions change by more than 2%.
            (solid_png([230, 20, 230]), false),
            (raid_page(PageState::Reward), false),
            (raid_page(PageState::Reward), true),
            (raid_page(PageState::Reward), false),
            (raid_page(PageState::Challenge), false),
            (raid_page(PageState::Challenge), true),
            (explore_map(TICKETS_ONE_BELOW), false),
        ]);
        let (manager, runner) = loop_manager(&frames).await;
        for _ in 0..6 {
            manager.advance_activity().await.unwrap();
        }
        for _ in 0..12 {
            let pending = manager.advance_activity().await.unwrap();
            assert_eq!(pending.status, TaskStatus::Starting);
            assert_eq!(pending.current_state, Some(PageState::BattleReady));
            // An unconfirmed result must not grant that page's popup scope.
            assert_eq!(
                pending.current_page,
                Some(PageRef::State(PageState::BattleReady))
            );
            assert_eq!(pending.consecutive_failures, 0);
            assert_eq!(swipe_count(&runner).await, 4);
        }
        for _ in 0..2 {
            let claimed = manager.advance_activity().await.unwrap();
            assert_eq!(claimed.status, TaskStatus::Rewarding);
            assert_eq!(claimed.completed_runs, 0);
            assert_eq!(swipe_count(&runner).await, 5);
        }
        let settled = manager.advance_activity().await.unwrap();
        assert_eq!(settled.completed_runs, 1);
        assert_eq!(settled.return_to, Some(PageState::StageEntry));
        manager.advance_activity().await.unwrap();
        let progress = manager
            .advance_activity()
            .await
            .unwrap()
            .farming_loop
            .unwrap();
        assert_eq!(progress.phase, LoopPhase::Exploration);
        assert_eq!((progress.raid_rounds, progress.raid_runs), (1, 1));
        assert_eq!(swipe_count(&runner).await, 6);
    }

    #[tokio::test]
    async fn raid_result_without_battle_rejects_failed_and_interrupted_ready_replies() {
        for manual in [false, true] {
            let mut frames = raid_through_ready();
            frames.push((raid_page(PageState::Reward), false));
            let (mut manager, runner) = loop_manager(&frames).await;
            for _ in 0..5 {
                manager.advance_activity().await.unwrap();
            }
            if manual {
                let ready = manual_tap_before_action_reply(&mut manager, &runner).await;
                assert_eq!(
                    ready.last_safe_action,
                    Some(SafeAction::Page(PageState::BattleReady))
                );
            } else {
                manager.activity_runtime = Arc::new(FakeActivityRuntime::new(42));
                runner.outputs.lock().await[1] = Ok(CommandOutput {
                    success: false,
                    ..tap()
                });
                let retry = manager.advance_activity().await.unwrap();
                assert_eq!(retry.retry_count, 1);
            }
            let paused = manager.advance_activity().await.unwrap();
            assert_eq!(paused.status, TaskStatus::Paused);
            assert_eq!(paused.completed_runs, 0);
            assert_eq!(swipe_count(&runner).await, if manual { 5 } else { 4 });
        }
    }

    #[tokio::test]
    async fn raid_result_without_battle_rejects_a_popup_on_the_unconfirmed_result() {
        let mut frames = raid_through_ready();
        frames.extend([
            (solid_png([230, 20, 230]), false),
            (raid_page(PageState::Reward), false),
        ]);
        let (manager, runner) = loop_manager(&frames).await;
        manager.stop_activity().await;
        let mut raid = loop_raid_config();
        let result = raid
            .states
            .iter()
            .find(|p| p.state == PageState::Reward)
            .unwrap();
        raid.known_popups.push(KnownPopup {
            name: "overlay".into(),
            features: result.features.clone(),
            close_action: result.action.unwrap(),
            click_delay: None,
            press_duration: None,
            page: Some(PopupScope::Page(PageRef::State(PageState::Reward))),
        });
        manager.save_activity_config(raid).await.unwrap();
        manager
            .start_farming_loop("exploration".into(), "raid".into(), 2, 1, 60)
            .await
            .unwrap();
        for _ in 0..6 {
            manager.advance_activity().await.unwrap();
        }
        let paused = manager.advance_activity().await.unwrap();
        assert_eq!(paused.status, TaskStatus::Paused);
        assert!(paused.pause_reason.unwrap().message.contains("弹窗"));
        assert_eq!(paused.current_state, Some(PageState::BattleReady));
        assert_eq!(swipe_count(&runner).await, 4);
    }

    #[tokio::test]
    async fn manual_capture_breaks_raid_result_confirmation() {
        let mut frames = raid_through_ready();
        frames.extend([
            (raid_page(PageState::Reward), false),
            (raid_page(PageState::Defeat), false),
            (raid_page(PageState::Reward), false),
            (raid_page(PageState::Reward), true),
        ]);
        let (manager, runner) = loop_manager(&frames).await;
        for _ in 0..7 {
            manager.advance_activity().await.unwrap();
        }
        manager.capture_screen().await.unwrap();
        let preview = manager.preview_activity_recognition("raid").await.unwrap();
        assert_eq!(preview.matched_state, Some(PageState::Defeat));
        let waiting = manager.advance_activity().await.unwrap();
        assert_eq!(waiting.current_state, Some(PageState::BattleReady));
        assert_eq!(swipe_count(&runner).await, 4);
        let claimed = manager.advance_activity().await.unwrap();
        assert_eq!(claimed.current_state, Some(PageState::Reward));
        assert_eq!(swipe_count(&runner).await, 5);
    }

    #[tokio::test]
    async fn raid_result_without_battle_counts_a_stable_loss_only_once() {
        let mut frames = raid_through_ready();
        frames.extend([
            (raid_page(PageState::Defeat), false),
            (raid_page(PageState::Defeat), true),
            (raid_page(PageState::Defeat), false),
        ]);
        let (manager, runner) = loop_manager(&frames).await;
        for _ in 0..7 {
            manager.advance_activity().await.unwrap();
        }
        assert_eq!(swipe_count(&runner).await, 4);
        for _ in 0..2 {
            let lost = manager.advance_activity().await.unwrap();
            assert_eq!(lost.current_state, Some(PageState::Defeat));
            assert_eq!(lost.completed_runs, 0);
            assert_eq!(lost.consecutive_failures, 1);
            assert_eq!(lost.failed_opponents, vec![0]);
            assert_eq!(swipe_count(&runner).await, 5);
        }
    }

    #[tokio::test]
    async fn raid_result_without_battle_requires_uninterrupted_ready_evidence() {
        for manual in [false, true] {
            let mut frames = raid_through_ready();
            frames.extend([
                (raid_page(PageState::Reward), manual),
                (raid_page(PageState::Reward), false),
            ]);
            let (manager, runner) = loop_manager(&frames).await;
            for _ in 0..7 {
                manager.advance_activity().await.unwrap();
            }
            if manual {
                manager.tap_screen(Point { x: 8, y: 8 }).await.unwrap();
                let paused = manager.advance_activity().await.unwrap();
                assert_eq!(paused.status, TaskStatus::Paused);
            } else {
                manager.pause_activity("用户暂停").await;
                assert!(manager.resume_activity().await.is_err());
            }
            assert_eq!(swipe_count(&runner).await, if manual { 5 } else { 4 });
            assert_eq!(manager.snapshot().await.activity_session.completed_runs, 0);
        }
    }

    #[tokio::test]
    async fn farming_loop_resumes_on_the_grid_after_claiming_the_rounds_last_reward() {
        let full = || explore_map(TICKETS_AT_CAP);
        let frames = [
            (full(), false),
            (full(), false),
            (full(), true),
            (raid_page(PageState::Challenge), true),
            (raid_page(PageState::Opponent), true),
            (raid_page(PageState::BattleReady), true),
            (raid_page(PageState::Battling), false),
            (raid_page(PageState::Reward), true),
            (raid_page(PageState::Challenge), false),
            (raid_page(PageState::Challenge), true),
            (explore_map(TICKETS_ONE_BELOW), false),
        ];
        let (manager, runner) = loop_manager(&frames).await;
        for _ in 0..8 {
            manager.advance_activity().await.unwrap();
        }
        manager.pause_activity("用户暂停").await;

        let resumed = manager.resume_activity().await.unwrap();
        assert_eq!(resumed.completed_runs, 1);
        assert_eq!(resumed.status, TaskStatus::Navigating);
        assert_eq!(resumed.return_to, Some(PageState::StageEntry));
        manager.advance_activity().await.unwrap();
        let session = manager.advance_activity().await.unwrap();
        let progress = session.farming_loop.unwrap();
        assert_eq!(progress.phase, LoopPhase::Exploration);
        assert_eq!(progress.raid_runs, 1);
        assert_eq!(swipe_count(&runner).await, 6);
    }

    #[tokio::test]
    async fn manual_ticket_readings_cannot_confirm_a_farming_loop_checkpoint() {
        let full = || explore_map(TICKETS_AT_CAP);
        let (manager, runner) = loop_manager(&[
            (explore_map(TICKETS_ONE_BELOW), false),
            (full(), false),
            (full(), false),
            (full(), false),
            (full(), false),
        ])
        .await;
        manager.advance_activity().await.unwrap();
        for _ in 0..2 {
            manager.capture_screen().await.unwrap();
            manager.read_ticket_gauge("exploration").await.unwrap();
        }
        let first = manager.advance_activity().await.unwrap();
        assert_eq!(first.config_id, "exploration");
        assert_eq!(
            first.farming_loop.unwrap().ticket_verdict,
            Some(TicketVerdict::Unknown)
        );
        assert_eq!(manager.advance_activity().await.unwrap().config_id, "raid");
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn saving_a_config_cannot_reopen_a_completed_farming_loop() {
        let below = || explore_map(TICKETS_ONE_BELOW);
        let frames = [
            (below(), false),
            (below(), false),
            (below(), true),
            (exploration_page(PageState::ChapterEntry), true),
            (chapter_map(Some((2, 2)), false), true),
            (exploration_page(PageState::BattleReady), true),
            (exploration_page(PageState::Battling), false),
            (exploration_page(PageState::Reward), true),
            (chapter_map(Some((2, 2)), false), false),
        ];
        let (manager, runner) = loop_manager(&frames).await;
        manager.stop_activity().await;
        manager
            .start_farming_loop("exploration".into(), "raid".into(), 1, 1, 60)
            .await
            .unwrap();
        for _ in frames {
            manager.advance_activity().await.unwrap();
        }
        assert_eq!(
            manager.snapshot().await.activity_session.status,
            TaskStatus::Completed
        );
        manager
            .save_activity_config(loop_raid_config())
            .await
            .unwrap();
        assert_eq!(
            manager.snapshot().await.activity_session.status,
            TaskStatus::Completed
        );
        manager.delete_activity_config("exploration").await.unwrap();
        assert_eq!(
            manager.pause_activity("用户暂停").await.status,
            TaskStatus::Completed
        );
        assert_eq!(
            manager.resume_activity().await.unwrap_err().code,
            "ACTIVITY_RESUME_INVALID"
        );
        assert_eq!(swipe_count(&runner).await, 5);
    }

    #[tokio::test]
    async fn farming_loop_revalidates_the_other_phase_before_resuming() {
        let frames = [(); 4].map(|_| (explore_map(TICKETS_AT_CAP), false));
        let (manager, runner) = loop_manager(&frames).await;
        manager.delete_activity_config("raid").await.unwrap();
        assert_eq!(
            manager.resume_activity().await.unwrap_err().code,
            "ACTIVITY_CONFIG_NOT_FOUND"
        );

        let mut no_return = loop_raid_config();
        no_return.navigation.edges.clear();
        let mut mismatched = loop_raid_config();
        mismatched.frame.width += 1;
        for raid in [no_return, mismatched] {
            manager.save_activity_config(raid).await.unwrap();
            assert_eq!(
                manager.resume_activity().await.unwrap_err().code,
                "FARMING_LOOP_CONFIG_INVALID"
            );
            assert_eq!(
                manager.snapshot().await.activity_session.status,
                TaskStatus::Paused
            );
        }

        manager
            .save_activity_config(loop_raid_config())
            .await
            .unwrap();
        let resumed = manager.resume_activity().await.unwrap();
        assert_eq!(resumed.status, TaskStatus::Navigating);
        assert_eq!(resumed.config_id, "exploration");

        manager.advance_activity().await.unwrap();
        let switched = manager.advance_activity().await.unwrap();
        assert_eq!(switched.config_id, "raid");
        let mut exploration = loop_exploration_config();
        exploration.ticket_gauge.as_mut().unwrap().sources[0].full = None;
        manager.save_activity_config(exploration).await.unwrap();
        assert_eq!(
            manager.resume_activity().await.unwrap_err().code,
            "FARMING_LOOP_CONFIG_INVALID"
        );
        let paused = manager.snapshot().await.activity_session;
        assert_eq!(paused.status, TaskStatus::Paused);
        assert_eq!(paused.farming_loop.unwrap().raid_rounds, 1);
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn farming_loop_needs_two_new_ticket_frames_after_restart() {
        let frames = [(); 3].map(|_| (explore_map(TICKETS_AT_CAP), false));
        let (manager, runner) = loop_manager(&frames).await;
        manager.advance_activity().await.unwrap();
        manager.stop_activity().await;
        manager
            .start_farming_loop("exploration".into(), "raid".into(), 2, 1, 60)
            .await
            .unwrap();

        let first = manager.advance_activity().await.unwrap();
        assert_eq!(first.config_id, "exploration");
        assert_eq!(first.return_to, Some(PageState::StageEntry));
        let confirmed = manager.advance_activity().await.unwrap();
        assert_eq!(confirmed.config_id, "raid");
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn farming_loop_can_resume_after_an_unconfirmed_ticket_pause() {
        let full = || explore_map(TICKETS_AT_CAP);
        let below = || explore_map(TICKETS_ONE_BELOW);
        let frames = [
            full(),
            below(),
            full(),
            below(),
            full(),
            full(),
            full(),
            full(),
        ];
        let (manager, runner) = loop_manager(&frames.map(|frame| (frame, false))).await;
        for _ in 0..5 {
            manager.advance_activity().await.unwrap();
        }
        assert_eq!(
            manager.state.read().await.activity_session.status,
            TaskStatus::Paused
        );

        manager.resume_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        let session = manager.advance_activity().await.unwrap();

        assert_eq!(session.config_id, "raid");
        assert_eq!(swipe_count(&runner).await, 0);
    }

    #[tokio::test]
    async fn farming_loop_reads_tickets_again_when_resumed_on_the_explore_map_mid_chapter() {
        let below = || explore_map(TICKETS_ONE_BELOW);
        let chapter = exploration_page(PageState::ChapterEntry);
        // Continue, tap the chapter 28 entry and the chapter popup's explore button, then the
        // user pauses, closes the popup and resumes on the explore map.
        let frames = [
            (below(), false),
            (below(), false),
            (below(), true),
            (chapter, true),
            (below(), false),
            (below(), false),
            (below(), false),
        ];
        let (manager, runner) = loop_manager(&frames).await;
        for _ in 0..4 {
            manager.advance_activity().await.unwrap();
        }
        assert_eq!(swipe_count(&runner).await, 2);
        manager.pause_activity("用户暂停").await;

        manager.resume_activity().await.unwrap();
        manager.advance_activity().await.unwrap();
        let session = manager.advance_activity().await.unwrap();

        assert_eq!(
            swipe_count(&runner).await,
            2,
            "no tap before the tickets are read"
        );
        assert_eq!(session.return_to, None);
        assert_eq!(session.current_state, Some(PageState::StageEntry));
        assert_eq!(
            session.farming_loop.unwrap().ticket_verdict,
            Some(TicketVerdict::NotFull)
        );
    }

    fn config_manager(directory: &tempfile::TempDir) -> DeviceManager {
        DeviceManager::with_runner(
            directory.path().join("config.json"),
            Arc::new(FakeRunner::with_outputs(Vec::new())),
        )
    }

    #[tokio::test]
    async fn exported_activity_config_holds_only_the_config_and_imports_unchanged() {
        let source_dir = tempfile::tempdir().unwrap();
        let source = config_manager(&source_dir);
        let original = ActivityConfig::example_for_test();
        source.save_activity_config(original.clone()).await.unwrap();
        let file = source_dir.path().join("export.json");
        source
            .export_activity_config("config", &file)
            .await
            .unwrap();

        let exported: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let mut keys: Vec<_> = exported.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "clickDelay",
                "exploration",
                "frame",
                "id",
                "kind",
                "knownPopups",
                "matching",
                "name",
                "navigation",
                "pressDuration",
                "realmRaid",
                "states",
                "ticketGauge",
                "version",
            ]
        );
        let text = exported.to_string().to_lowercase();
        for private in ["adb", "serial", "endpoint", "127.0.0.1", "png"] {
            assert!(!text.contains(private), "export contains {private}");
        }

        let target_dir = tempfile::tempdir().unwrap();
        let target = config_manager(&target_dir);
        let configs = target.import_activity_config(&file).await.unwrap();
        assert_eq!(configs.len(), 1);
        assert_eq!(
            serde_json::to_value(&configs[0]).unwrap(),
            serde_json::to_value(&original).unwrap()
        );
        let stored = config_manager(&target_dir).load_config().unwrap();
        assert_eq!(stored.activity_configs.len(), 1);
    }

    #[tokio::test]
    async fn imports_and_copies_get_new_ids_and_never_replace_saved_configs() {
        let directory = tempfile::tempdir().unwrap();
        let manager = config_manager(&directory);
        manager
            .save_activity_config(ActivityConfig::example_for_test())
            .await
            .unwrap();
        let file = directory.path().join("export.json");
        manager
            .export_activity_config("config", &file)
            .await
            .unwrap();

        manager.import_activity_config(&file).await.unwrap();
        manager.import_activity_config(&file).await.unwrap();
        manager.duplicate_activity_config("config").await.unwrap();
        let configs = manager.duplicate_activity_config("config").await.unwrap();

        let names: Vec<_> = configs.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "test",
                "test（导入）",
                "test（导入） 2",
                "test 副本",
                "test 副本 2"
            ]
        );
        let ids: std::collections::HashSet<_> =
            configs.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids.len(), 5);
        assert_eq!(configs[0].id, "config");

        // Either an id or a name clash alone is enough to get a new id and a suffix.
        let exported: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        for (name, id, field, value) in [
            ("same-id", "config", "name", "另一个名称"),
            ("same-name", "other-id", "id", "other-id"),
        ] {
            let mut variant = exported.clone();
            variant[field] = value.into();
            let path = directory.path().join(format!("{name}.json"));
            std::fs::write(&path, variant.to_string()).unwrap();
            let configs = manager.import_activity_config(&path).await.unwrap();
            let added = configs.last().unwrap();
            assert_ne!(added.id, id, "{name}");
            assert!(added.name.contains("（导入）"), "{name}: {}", added.name);
        }
        assert!(
            manager
                .duplicate_activity_config("missing")
                .await
                .is_err_and(|error| error.code == "ACTIVITY_CONFIG_NOT_FOUND")
        );
    }

    #[tokio::test]
    async fn importing_during_a_running_session_leaves_the_session_alone() {
        let directory = tempfile::tempdir().unwrap();
        let manager = config_manager(&directory);
        manager
            .save_activity_config(ActivityConfig::example_for_test())
            .await
            .unwrap();
        let file = directory.path().join("export.json");
        manager
            .export_activity_config("config", &file)
            .await
            .unwrap();
        let session = ActivitySession::start("config".into(), 1).unwrap();
        let revision = {
            let mut state = manager.state.write().await;
            state.activity_session = session.clone();
            state.config_revision
        };

        manager.import_activity_config(&file).await.unwrap();
        manager.duplicate_activity_config("config").await.unwrap();

        let state = manager.state.read().await;
        assert_eq!(state.activity_session.status, session.status);
        assert_eq!(state.activity_session.config_id, "config");
        assert_eq!(state.config_revision, revision);
    }

    #[tokio::test]
    async fn rejected_imports_explain_why_and_keep_saved_configs() {
        let directory = tempfile::tempdir().unwrap();
        let manager = config_manager(&directory);
        manager
            .save_activity_config(ActivityConfig::example_for_test())
            .await
            .unwrap();
        let saved = std::fs::read(directory.path().join("config.json")).unwrap();
        let valid = serde_json::to_value(ActivityConfig::example_for_test()).unwrap();
        let mut unknown_version = valid.clone();
        unknown_version["version"] = (crate::activity::ACTIVITY_CONFIG_VERSION + 1).into();
        let mut missing_version = valid.clone();
        missing_version.as_object_mut().unwrap().remove("version");
        let mut missing_field = valid.clone();
        missing_field.as_object_mut().unwrap().remove("states");
        let mut out_of_bounds = valid.clone();
        out_of_bounds["states"][0]["features"][0]["region"]["left"] = 5000.into();

        let cases: [(&str, Vec<u8>, &str); 5] = [
            ("broken", b"{not json".to_vec(), "ACTIVITY_IMPORT_INVALID"),
            (
                "unknown",
                unknown_version.to_string().into_bytes(),
                "ACTIVITY_CONFIG_VERSION",
            ),
            (
                "no-version",
                missing_version.to_string().into_bytes(),
                "ACTIVITY_IMPORT_INVALID",
            ),
            (
                "no-states",
                missing_field.to_string().into_bytes(),
                "ACTIVITY_IMPORT_INVALID",
            ),
            (
                "bounds",
                out_of_bounds.to_string().into_bytes(),
                "ACTIVITY_REGION_INVALID",
            ),
        ];
        for (name, bytes, code) in cases {
            let file = directory.path().join(format!("{name}.json"));
            std::fs::write(&file, bytes).unwrap();
            let error = manager.import_activity_config(&file).await.unwrap_err();
            assert_eq!(error.code, code, "{name}: {}", error.message);
            assert!(!error.message.is_empty());
        }
        let missing = manager
            .import_activity_config(&directory.path().join("absent.json"))
            .await
            .unwrap_err();
        assert_eq!(missing.code, "ACTIVITY_IMPORT_FAILED");
        assert_eq!(manager.state.read().await.config.activity_configs.len(), 1);
        assert_eq!(
            std::fs::read(directory.path().join("config.json")).unwrap(),
            saved
        );
    }

    #[tokio::test]
    async fn version_one_files_are_upgraded_on_import() {
        let directory = tempfile::tempdir().unwrap();
        let manager = config_manager(&directory);
        let mut legacy = serde_json::to_value(ActivityConfig::example_for_test()).unwrap();
        legacy["version"] = 1.into();
        legacy.as_object_mut().unwrap().remove("navigation");
        let file = directory.path().join("legacy.json");
        std::fs::write(&file, legacy.to_string()).unwrap();

        let configs = manager.import_activity_config(&file).await.unwrap();
        assert_eq!(configs[0].version, crate::activity::ACTIVITY_CONFIG_VERSION);
    }

    mod pause_notification {
        use super::*;
        use crate::notification::{
            MemorySecretStore, NotificationMessage, NotificationSettings, Notifier, SecretStore,
        };

        #[derive(Default)]
        struct FakeNotifier {
            sent: std::sync::Mutex<Vec<(String, NotificationMessage)>>,
            attempts: AtomicUsize,
            fail: std::sync::atomic::AtomicBool,
            /// When set, each delivery waits for `release` after signalling `started`.
            gated: std::sync::atomic::AtomicBool,
            started: tokio::sync::Notify,
            release: tokio::sync::Notify,
        }

        impl FakeNotifier {
            fn sent(&self) -> Vec<(String, NotificationMessage)> {
                self.sent.lock().unwrap().clone()
            }
        }

        #[async_trait]
        impl Notifier for FakeNotifier {
            async fn send(
                &self,
                _settings: &NotificationSettings,
                password: &str,
                message: &NotificationMessage,
            ) -> Result<(), AppError> {
                self.attempts.fetch_add(1, Ordering::SeqCst);
                if self.gated.load(Ordering::SeqCst) {
                    self.started.notify_one();
                    self.release.notified().await;
                }
                if self.fail.load(Ordering::SeqCst) {
                    return Err(AppError::new(
                        "NOTIFICATION_SEND_FAILED",
                        "连接超时",
                        "重试",
                    ));
                }
                self.sent
                    .lock()
                    .unwrap()
                    .push((password.to_owned(), message.clone()));
                Ok(())
            }
        }

        struct Harness {
            _directory: tempfile::TempDir,
            config_path: PathBuf,
            manager: DeviceManager,
            runtime: Arc<FakeActivityRuntime>,
            notifier: Arc<FakeNotifier>,
            store: Arc<MemorySecretStore>,
        }

        fn enabled_settings() -> NotificationSettings {
            NotificationSettings {
                enabled: true,
                smtp_host: "smtp.example.com".into(),
                username: "sender@example.com".into(),
                recipient: "me@example.com".into(),
                delay_minutes: 3,
                ..NotificationSettings::default()
            }
        }

        async fn running_session() -> Harness {
            let directory = tempfile::tempdir().unwrap();
            let adb_path = directory.path().join("adb.exe");
            std::fs::write(&adb_path, []).unwrap();
            let runner = Arc::new(FakeRunner::with_outputs(vec![
                success("Android Debug Bridge version 1.0.41\nVersion 35.0.2"),
                success("List of devices attached\nemulator-5554 device model:MuMu_12\n"),
            ]));
            let runtime = Arc::new(FakeActivityRuntime::new(1));
            let config_path = directory.path().join("config.json");
            let mut manager = DeviceManager::with_runner_and_activity_runtime(
                config_path.clone(),
                runner,
                runtime.clone(),
            );
            let notifier = Arc::new(FakeNotifier::default());
            let store = Arc::new(MemorySecretStore::default());
            manager.notifier = notifier.clone();
            manager.secret_store = store.clone();
            manager.set_adb_path(adb_path).await.unwrap();
            let pages: Vec<_> = [
                (PageState::ActivityEntry, [240, 10, 10]),
                (PageState::StageEntry, [10, 240, 10]),
                (PageState::Challenge, [10, 10, 240]),
                (PageState::Battling, [240, 240, 10]),
                (PageState::Reward, [240, 10, 240]),
                (PageState::ReturnChallenge, [10, 240, 240]),
            ]
            .into_iter()
            .map(|(state, color)| (state, solid_png(color)))
            .collect();
            manager
                .save_activity_config(activity_config(&pages))
                .await
                .unwrap();
            manager.start_activity("config".into(), 5).await.unwrap();
            Harness {
                _directory: directory,
                config_path,
                manager,
                runtime,
                notifier,
                store,
            }
        }

        /// The step deadline passes, as when a page never changes: a safety pause.
        async fn time_out(harness: &Harness) {
            harness.manager.state.write().await.activity_deadline = Some(harness.runtime.now());
            let session = harness.manager.advance_activity().await.unwrap();
            assert_eq!(session.status, TaskStatus::Paused);
        }

        async fn enable(harness: &Harness) {
            harness
                .manager
                .set_notification_settings(enabled_settings(), Some("auth-code".into()))
                .await
                .unwrap();
        }

        #[tokio::test]
        async fn a_safety_pause_sends_one_mail_once_the_delay_has_passed() {
            let harness = running_session().await;
            enable(&harness).await;
            time_out(&harness).await;

            harness.manager.dispatch_pause_notification().await;
            harness.runtime.advance(Duration::from_secs(179));
            harness.manager.dispatch_pause_notification().await;
            assert!(harness.notifier.sent().is_empty());

            harness.runtime.advance(Duration::from_secs(1));
            harness.manager.dispatch_pause_notification().await;
            harness.runtime.advance(Duration::from_secs(600));
            harness.manager.dispatch_pause_notification().await;

            let sent = harness.notifier.sent();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].0, "auth-code");
            assert!(sent[0].1.body.contains("暂停原因：等待页面状态转换超时"));
            assert!(sent[0].1.body.contains("完成次数：0 / 5"));
        }

        #[tokio::test]
        async fn the_notification_state_reports_a_pause_mail_without_a_full_refresh() {
            let harness = running_session().await;
            enable(&harness).await;
            time_out(&harness).await;
            harness.manager.dispatch_pause_notification().await;
            assert!(
                harness
                    .manager
                    .notification_state()
                    .await
                    .last_result
                    .is_none()
            );

            harness.runtime.advance(Duration::from_secs(180));
            harness.manager.dispatch_pause_notification().await;

            let state = harness.manager.notification_state().await;
            let result = state.last_result.unwrap();
            assert!(result.success);
            assert_eq!(result.message, "暂停通知邮件已发送");
            assert!(state.has_password);
        }

        #[tokio::test]
        async fn the_mail_drops_device_details_from_the_pause_reason() {
            let harness = running_session().await;
            enable(&harness).await;
            harness
                .manager
                .state
                .write()
                .await
                .pause_activity_session("截图连续失败：emulator-5554 192.168.1.9");
            harness.manager.dispatch_pause_notification().await;
            harness.runtime.advance(Duration::from_secs(180));
            harness.manager.dispatch_pause_notification().await;
            let body = &harness.notifier.sent()[0].1.body;
            assert!(body.contains("暂停原因：截图连续失败"));
            assert!(!body.contains("emulator-5554"));
            assert!(!body.contains("192.168.1.9"));
            let state = harness.manager.snapshot().await;
            assert!(state.notification.last_result.unwrap().success);
        }

        #[tokio::test]
        async fn manual_pauses_stopped_sessions_and_disabled_settings_send_nothing() {
            let harness = running_session().await;
            enable(&harness).await;
            harness.manager.pause_activity_by_user().await;
            harness.manager.dispatch_pause_notification().await;
            harness.runtime.advance(Duration::from_secs(3600));
            harness.manager.dispatch_pause_notification().await;

            let harness = running_session().await;
            enable(&harness).await;
            time_out(&harness).await;
            harness.manager.dispatch_pause_notification().await;
            harness.manager.stop_activity().await;
            harness.runtime.advance(Duration::from_secs(3600));
            harness.manager.dispatch_pause_notification().await;
            assert!(harness.notifier.sent().is_empty());

            let harness = running_session().await;
            harness
                .manager
                .set_notification_settings(
                    NotificationSettings {
                        enabled: false,
                        ..enabled_settings()
                    },
                    Some("auth-code".into()),
                )
                .await
                .unwrap();
            time_out(&harness).await;
            harness.manager.dispatch_pause_notification().await;
            harness.runtime.advance(Duration::from_secs(3600));
            harness.manager.dispatch_pause_notification().await;
            assert!(harness.notifier.sent().is_empty());
        }

        #[tokio::test]
        async fn a_safety_pause_raised_inside_the_runtime_also_sends_a_mail() {
            let harness = running_session().await;
            enable(&harness).await;
            harness
                .manager
                .pause_activity("当前页面没有通往任务所需页面的跳转")
                .await;
            harness.manager.dispatch_pause_notification().await;
            harness.runtime.advance(Duration::from_secs(180));
            harness.manager.dispatch_pause_notification().await;
            let sent = harness.notifier.sent();
            assert_eq!(sent.len(), 1);
            assert!(
                sent[0]
                    .1
                    .body
                    .contains("当前页面没有通往任务所需页面的跳转")
            );
        }

        #[tokio::test]
        async fn a_retry_waits_a_minute_and_reports_the_whole_pause() {
            let harness = running_session().await;
            enable(&harness).await;
            harness.notifier.fail.store(true, Ordering::SeqCst);
            time_out(&harness).await;
            harness.manager.dispatch_pause_notification().await;
            harness.runtime.advance(Duration::from_secs(180));
            harness.manager.dispatch_pause_notification().await;
            assert_eq!(harness.notifier.attempts.load(Ordering::SeqCst), 1);

            harness.notifier.fail.store(false, Ordering::SeqCst);
            harness.runtime.advance(Duration::from_secs(30));
            harness.manager.dispatch_pause_notification().await;
            assert_eq!(harness.notifier.attempts.load(Ordering::SeqCst), 1);
            harness.runtime.advance(Duration::from_secs(30));
            harness.manager.dispatch_pause_notification().await;
            let sent = harness.notifier.sent();
            assert_eq!(sent.len(), 1);
            assert!(sent[0].1.body.contains("已暂停：约 4 分钟"));
        }

        #[tokio::test]
        async fn a_user_pause_during_a_failing_delivery_is_never_retried() {
            let harness = running_session().await;
            enable(&harness).await;
            harness.notifier.fail.store(true, Ordering::SeqCst);
            harness.notifier.gated.store(true, Ordering::SeqCst);
            time_out(&harness).await;
            harness.manager.dispatch_pause_notification().await;
            harness.runtime.advance(Duration::from_secs(180));
            tokio::join!(harness.manager.dispatch_pause_notification(), async {
                harness.notifier.started.notified().await;
                harness.manager.pause_activity_by_user().await;
                harness.notifier.release.notify_one();
            });
            assert!(harness.manager.state.read().await.pause_notice.is_none());

            harness.notifier.gated.store(false, Ordering::SeqCst);
            harness.notifier.fail.store(false, Ordering::SeqCst);
            harness.runtime.advance(Duration::from_secs(3600));
            harness.manager.dispatch_pause_notification().await;
            assert!(harness.notifier.sent().is_empty());
        }

        #[tokio::test]
        async fn a_failed_delivery_is_retried_a_bounded_number_of_times() {
            let harness = running_session().await;
            enable(&harness).await;
            harness.notifier.fail.store(true, Ordering::SeqCst);
            time_out(&harness).await;
            harness.manager.dispatch_pause_notification().await;
            harness.runtime.advance(Duration::from_secs(180));
            for _ in 0..10 {
                harness.manager.dispatch_pause_notification().await;
                harness.runtime.advance(Duration::from_secs(180));
            }
            let state = harness.manager.snapshot().await;
            let result = state.notification.last_result.unwrap();
            assert!(!result.success);
            assert_eq!(result.message, "连接超时");
            assert_eq!(harness.notifier.attempts.load(Ordering::SeqCst), 3);
            assert!(harness.manager.state.read().await.pause_notice.is_none());

            harness.notifier.fail.store(false, Ordering::SeqCst);
            harness.manager.dispatch_pause_notification().await;
            assert!(harness.notifier.sent().is_empty());
        }

        #[tokio::test]
        async fn the_authorization_code_stays_out_of_config_and_app_state() {
            let harness = running_session().await;
            let error = harness
                .manager
                .set_notification_settings(enabled_settings(), None)
                .await
                .unwrap_err();
            assert_eq!(error.code, "NOTIFICATION_SETTINGS_INVALID");

            let state = harness
                .manager
                .set_notification_settings(enabled_settings(), Some("secret-code".into()))
                .await
                .unwrap();
            assert!(state.notification.has_password);
            assert_eq!(
                harness.store.read().unwrap().as_deref(),
                Some("secret-code")
            );
            let config = std::fs::read_to_string(&harness.config_path).unwrap();
            assert!(config.contains("smtp.example.com"));
            assert!(!config.contains("secret-code"));
            assert!(
                !serde_json::to_string(&state)
                    .unwrap()
                    .contains("secret-code")
            );

            // `None` keeps the stored code, an empty string deletes it.
            let state = harness
                .manager
                .set_notification_settings(enabled_settings(), None)
                .await
                .unwrap();
            assert!(state.notification.has_password);
            let state = harness
                .manager
                .set_notification_settings(
                    NotificationSettings {
                        enabled: false,
                        ..enabled_settings()
                    },
                    Some(String::new()),
                )
                .await
                .unwrap();
            assert!(!state.notification.has_password);
            assert_eq!(harness.store.read().unwrap(), None);
        }

        #[tokio::test]
        async fn a_test_mail_reports_success_and_failure() {
            let harness = running_session().await;
            enable(&harness).await;
            let state = harness.manager.send_test_notification().await.unwrap();
            assert!(state.notification.last_result.unwrap().success);
            assert_eq!(
                harness.notifier.sent()[0].1.subject,
                "OnmyojiSupportTools：测试邮件"
            );

            harness.notifier.fail.store(true, Ordering::SeqCst);
            let error = harness.manager.send_test_notification().await.unwrap_err();
            assert_eq!(error.code, "NOTIFICATION_SEND_FAILED");
            let state = harness.manager.snapshot().await;
            assert!(!state.notification.last_result.unwrap().success);
        }
    }
}
