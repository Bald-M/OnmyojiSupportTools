mod activity;
mod checklist;
mod click;
mod device;
mod diagnostics;
mod emulator_discovery;
mod notification;
mod preview;
mod process;
mod timeline;

use std::path::{Path, PathBuf};

use activity::{ActivityConfig, ActivitySession, RecognitionResult, Rect, VisualFeature};
use checklist::ChecklistItem;
use click::ClickTarget;
use device::{
    AppError, AppState, ClickSettings, ConnectEndpoint, DeviceManager, FrameSummary,
    NotificationState, TapReceipt, TicketGaugeReading,
};
use notification::NotificationSettings;
use preview::PreviewEnd;
use std::sync::Arc;
use std::time::Duration;

/// How often a safety pause is checked for a due notification mail.
const PAUSE_NOTIFICATION_TICK: Duration = Duration::from_secs(15);

use tauri::{
    Manager, State,
    ipc::{Channel, InvokeResponseBody, Response},
};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
async fn get_app_app_state(
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<AppState, AppError> {
    diagnostics::operation("initialize", trace_id, manager.initialize()).await
}

#[tauri::command]
async fn set_adb_path(
    path: String,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<AppState, AppError> {
    diagnostics::operation(
        "set_adb_path",
        trace_id,
        manager.set_adb_path(PathBuf::from(path)),
    )
    .await
}

#[tauri::command]
async fn refresh_devices(
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<AppState, AppError> {
    diagnostics::operation("refresh_devices", trace_id, manager.refresh_devices()).await
}

#[tauri::command]
async fn connect_device(
    endpoint: ConnectEndpoint,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<AppState, AppError> {
    diagnostics::operation("connect_device", trace_id, manager.connect_device(endpoint)).await
}

#[tauri::command]
async fn select_device(
    serial: String,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<AppState, AppError> {
    diagnostics::operation("select_device", trace_id, manager.select_device(serial)).await
}

#[tauri::command]
async fn capture_screen(
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<Response, AppError> {
    diagnostics::operation("capture_screen", trace_id, async {
        manager.capture_screen().await.map(Response::new)
    })
    .await
}

#[tauri::command]
async fn tap_screen(
    target: ClickTarget,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<TapReceipt, AppError> {
    diagnostics::operation("tap_screen", trace_id, manager.tap_screen(target)).await
}

#[tauri::command]
async fn set_click_settings(
    settings: ClickSettings,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<AppState, AppError> {
    diagnostics::operation(
        "set_click_settings",
        trace_id,
        manager.set_click_settings(settings),
    )
    .await
}

#[tauri::command]
async fn set_notification_settings(
    settings: NotificationSettings,
    password: Option<String>,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<AppState, AppError> {
    diagnostics::operation(
        "set_notification_settings",
        trace_id,
        manager.set_notification_settings(settings, password),
    )
    .await
}

#[tauri::command]
async fn send_test_notification(
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<AppState, AppError> {
    diagnostics::operation(
        "send_test_notification",
        trace_id,
        manager.send_test_notification(),
    )
    .await
}

#[tauri::command]
async fn notification_state(
    manager: State<'_, DeviceManager>,
) -> Result<NotificationState, AppError> {
    Ok(manager.notification_state().await)
}

#[tauri::command]
async fn cancel_pending_click(
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<(), AppError> {
    diagnostics::operation("cancel_pending_click", trace_id, async {
        manager.cancel_pending_click().await;
        Ok(())
    })
    .await
}

#[tauri::command]
async fn save_activity_config(
    config: ActivityConfig,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<Vec<ActivityConfig>, AppError> {
    diagnostics::operation(
        "save_activity_config",
        trace_id,
        manager.save_activity_config(config),
    )
    .await
}

/// Read-only: what the given (possibly unsaved) configuration still needs before it can be saved
/// or used in a farming loop.
#[tauri::command]
fn activity_calibration_checklist(config: ActivityConfig) -> Vec<ChecklistItem> {
    config.calibration_checklist()
}

#[tauri::command]
async fn delete_activity_config(
    id: String,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<Vec<ActivityConfig>, AppError> {
    diagnostics::operation(
        "delete_activity_config",
        trace_id,
        manager.delete_activity_config(&id),
    )
    .await
}

#[tauri::command]
async fn export_activity_config(
    id: String,
    path: String,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<(), AppError> {
    diagnostics::operation(
        "export_activity_config",
        trace_id,
        manager.export_activity_config(&id, Path::new(&path)),
    )
    .await
}

#[tauri::command]
async fn import_activity_config(
    path: String,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<Vec<ActivityConfig>, AppError> {
    diagnostics::operation(
        "import_activity_config",
        trace_id,
        manager.import_activity_config(Path::new(&path)),
    )
    .await
}

#[tauri::command]
async fn duplicate_activity_config(
    id: String,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<Vec<ActivityConfig>, AppError> {
    diagnostics::operation(
        "duplicate_activity_config",
        trace_id,
        manager.duplicate_activity_config(&id),
    )
    .await
}

#[tauri::command]
async fn calibrate_activity_feature(
    region: Rect,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<VisualFeature, AppError> {
    diagnostics::operation(
        "calibrate_activity_feature",
        trace_id,
        manager.calibrate_activity_feature(region),
    )
    .await
}

#[tauri::command]
async fn preview_activity_recognition(
    config_id: String,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<RecognitionResult, AppError> {
    diagnostics::operation(
        "preview_activity_recognition",
        trace_id,
        manager.preview_activity_recognition(&config_id),
    )
    .await
}

#[tauri::command]
async fn read_ticket_gauge(
    config_id: String,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<TicketGaugeReading, AppError> {
    diagnostics::operation(
        "read_ticket_gauge",
        trace_id,
        manager.read_ticket_gauge(&config_id),
    )
    .await
}

#[tauri::command]
async fn start_activity(
    config_id: String,
    target_runs: u32,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<ActivitySession, AppError> {
    diagnostics::operation(
        "start_activity",
        trace_id,
        manager.start_activity(config_id, target_runs),
    )
    .await
}

#[tauri::command]
async fn start_farming_loop(
    exploration_config_id: String,
    raid_config_id: String,
    exploration_runs: u32,
    raid_runs_per_round: u32,
    max_minutes: u32,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<ActivitySession, AppError> {
    diagnostics::operation(
        "start_farming_loop",
        trace_id,
        manager.start_farming_loop(
            exploration_config_id,
            raid_config_id,
            exploration_runs,
            raid_runs_per_round,
            max_minutes,
        ),
    )
    .await
}

#[tauri::command]
async fn pause_activity(
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<ActivitySession, AppError> {
    diagnostics::operation("pause_activity", trace_id, async {
        Ok(manager.pause_activity_by_user().await)
    })
    .await
}

#[tauri::command]
async fn resume_activity(
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<ActivitySession, AppError> {
    diagnostics::operation("resume_activity", trace_id, manager.resume_activity()).await
}

#[tauri::command]
async fn stop_activity(
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<ActivitySession, AppError> {
    diagnostics::operation("stop_activity", trace_id, async {
        Ok(manager.stop_activity().await)
    })
    .await
}

#[tauri::command]
async fn advance_activity(
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<ActivitySession, AppError> {
    diagnostics::operation("advance_activity", trace_id, manager.advance_activity()).await
}

#[tauri::command]
async fn start_preview(
    on_chunk: Channel<InvokeResponseBody>,
    on_frame: Channel<FrameSummary>,
    on_ended: Channel<PreviewEnd>,
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<AppState, AppError> {
    diagnostics::operation(
        "start_preview",
        trace_id,
        manager.start_preview(
            Arc::new(move |bytes| {
                let _ = on_chunk.send(InvokeResponseBody::Raw(bytes));
            }),
            Arc::new(move |frame| {
                let _ = on_frame.send(frame);
            }),
            Arc::new(move |end| {
                let _ = on_ended.send(end);
            }),
        ),
    )
    .await
}

#[tauri::command]
async fn stop_preview(
    trace_id: Option<String>,
    manager: State<'_, DeviceManager>,
) -> Result<AppState, AppError> {
    diagnostics::operation("stop_preview", trace_id, manager.stop_preview()).await
}

#[tauri::command]
fn diagnostics_status() -> bool {
    diagnostics::status()
}

#[tauri::command]
fn report_frontend_error(trace_id: String, code: String) {
    diagnostics::frontend_event(trace_id, &code);
}

#[tauri::command]
fn open_diagnostics_directory(app: tauri::AppHandle) -> Result<(), AppError> {
    app.opener()
        .open_path(
            diagnostics::directory()?.to_string_lossy().into_owned(),
            None::<&str>,
        )
        .map_err(|_| {
            AppError::new(
                "DIAGNOSTICS_OPEN_FAILED",
                "无法打开日志目录",
                "请检查桌面文件管理器后重试",
            )
        })
}

#[tauri::command]
fn export_diagnostics(path: String) -> Result<(), AppError> {
    diagnostics::export(Path::new(&path))
}

/// Test-only preview fault from `ONMYOJI_PREVIEW_FAULT`; unknown values are ignored.
fn parse_preview_fault(value: Option<&str>) -> Option<&'static str> {
    match value? {
        "no-webcodecs" => Some("no-webcodecs"),
        "decode-error" => Some("decode-error"),
        _ => None,
    }
}

#[tauri::command]
fn preview_fault() -> Option<&'static str> {
    parse_preview_fault(std::env::var("ONMYOJI_PREVIEW_FAULT").ok().as_deref())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            if let Ok(executable) = std::env::current_exe()
                && let Some(install_dir) = executable.parent()
            {
                diagnostics::initialize(install_dir.join("log"));
            }
            let config_path = app.path().app_config_dir()?.join("config.json");
            let (bundled_adb_path, scrcpy_server_path) = if cfg!(target_os = "windows") {
                let resources = app.path().resource_dir()?;
                (
                    Some(resources.join("adb").join("adb.exe")),
                    Some(resources.join("scrcpy").join("scrcpy-server")),
                )
            } else {
                (None, None)
            };
            app.manage(
                DeviceManager::new(config_path, bundled_adb_path, scrcpy_server_path)
                    .with_timeline_directory(diagnostics::directory().ok().map(Path::to_path_buf)),
            );
            // Pause notifications run on their own timer: once paused, Vue stops polling.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(PAUSE_NOTIFICATION_TICK);
                loop {
                    ticker.tick().await;
                    handle
                        .state::<DeviceManager>()
                        .dispatch_pause_notification()
                        .await;
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_app_state,
            set_adb_path,
            refresh_devices,
            connect_device,
            select_device,
            capture_screen,
            tap_screen,
            set_click_settings,
            set_notification_settings,
            send_test_notification,
            notification_state,
            cancel_pending_click,
            save_activity_config,
            activity_calibration_checklist,
            delete_activity_config,
            export_activity_config,
            import_activity_config,
            duplicate_activity_config,
            calibrate_activity_feature,
            preview_activity_recognition,
            read_ticket_gauge,
            start_activity,
            start_farming_loop,
            pause_activity,
            resume_activity,
            stop_activity,
            advance_activity,
            start_preview,
            stop_preview,
            preview_fault,
            diagnostics_status,
            report_frontend_error,
            open_diagnostics_directory,
            export_diagnostics
        ])
        .build(tauri::generate_context!())
        .expect("failed to build OnmyojiSupportTools");

    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            let result = tauri::async_runtime::block_on(async {
                let manager = app_handle.state::<DeviceManager>();
                diagnostics::operation("shutdown", None, manager.shutdown()).await
            });
            if let Err(error) = result {
                eprintln!("failed to stop the bundled ADB server: {}", error.code);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::parse_preview_fault;

    #[test]
    fn preview_fault_accepts_only_known_values() {
        assert_eq!(parse_preview_fault(None), None);
        assert_eq!(
            parse_preview_fault(Some("no-webcodecs")),
            Some("no-webcodecs")
        );
        assert_eq!(
            parse_preview_fault(Some("decode-error")),
            Some("decode-error")
        );
        assert_eq!(parse_preview_fault(Some("NO-WEBCODECS")), None);
        assert_eq!(parse_preview_fault(Some("")), None);
    }
}
