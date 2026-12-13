import { Channel, invoke } from '@tauri-apps/api/core'

import type { ActivityConfig, ActivityRect, ChecklistItem, ActivitySession, AppState, ClickSettings, NotificationSettings, NotificationState, ClickTarget, ConnectEndpoint, FrameSummary, PreviewFault, RecognitionResult, TapReceipt, TicketGaugeReading, VisualFeature } from '@/types/device'

function newTraceId(): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, '0')).join('')
}

let previewTraceId: string | null = null

export function reportFrontendError(code: string, traceId = newTraceId()): void {
  void invoke('report_frontend_error', { code, traceId }).catch(() => { /* Logging must not interrupt device work. */ })
}

export function reportPreviewError(): void {
  reportFrontendError('PREVIEW_DECODE_FAILED', previewTraceId ?? newTraceId())
}

async function tracedInvoke<T>(command: string, args: Record<string, unknown> = {}, traceId = newTraceId()): Promise<T> {
  try {
    return await invoke<T>(command, { ...args, traceId })
  } catch (error) {
    reportFrontendError('IPC_FAILED', traceId)
    throw error
  }
}

export function diagnosticsStatus(): Promise<boolean> { return invoke('diagnostics_status') }
export function openDiagnosticsDirectory(): Promise<void> { return invoke('open_diagnostics_directory') }
export function exportDiagnostics(path: string): Promise<void> { return invoke('export_diagnostics', { path }) }
export function getPreviewFault(): Promise<PreviewFault | null> { return invoke('preview_fault') }
export function getNotificationState(): Promise<NotificationState> { return invoke('notification_state') }

export type PreviewEndCode = 'PREVIEW_STREAM_EOF' | 'PREVIEW_READ_FAILED' | 'PREVIEW_STREAM_STALLED' | 'PREVIEW_PROCESS_EXITED' | 'PREVIEW_PROTOCOL_ERROR'

export interface PreviewEnd {
  code: PreviewEndCode
  exitCode: number | null
  firstChunkAt: number | null
  lastChunkAt: number | null
  stderr: string | null
}

export function getAppAppState(): Promise<AppState> {
  return tracedInvoke('get_app_app_state')
}

export function setAdbPath(path: string): Promise<AppState> {
  return tracedInvoke('set_adb_path', { path })
}

export function refreshDevices(): Promise<AppState> {
  return tracedInvoke('refresh_devices')
}

export function connectDevice(endpoint: ConnectEndpoint): Promise<AppState> {
  return tracedInvoke('connect_device', { endpoint })
}

export function selectDevice(serial: string): Promise<AppState> {
  return tracedInvoke('select_device', { serial })
}

export async function captureScreen(): Promise<Uint8Array> {
  const payload = await tracedInvoke<ArrayBuffer | Uint8Array>('capture_screen')
  return payload instanceof Uint8Array ? payload : new Uint8Array(payload)
}

export function tapScreen(target: ClickTarget): Promise<TapReceipt> {
  return tracedInvoke('tap_screen', { target })
}

export function setClickSettings(settings: ClickSettings): Promise<AppState> { return tracedInvoke('set_click_settings', { settings }) }
/** `password`: `null` keeps the stored code, `''` deletes it. */
export function setNotificationSettings(settings: NotificationSettings, password: string | null): Promise<AppState> { return tracedInvoke('set_notification_settings', { settings, password }) }
export function sendTestNotification(): Promise<AppState> { return tracedInvoke('send_test_notification') }
export function cancelPendingClick(): Promise<void> { return tracedInvoke('cancel_pending_click') }
export function saveActivityConfig(config: ActivityConfig): Promise<ActivityConfig[]> { return tracedInvoke('save_activity_config', { config }) }
export function activityCalibrationChecklist(config: ActivityConfig): Promise<ChecklistItem[]> { return invoke('activity_calibration_checklist', { config }) }
export function deleteActivityConfig(id: string): Promise<ActivityConfig[]> { return tracedInvoke('delete_activity_config', { id }) }
export function exportActivityConfig(id: string, path: string): Promise<void> { return tracedInvoke('export_activity_config', { id, path }) }
export function importActivityConfig(path: string): Promise<ActivityConfig[]> { return tracedInvoke('import_activity_config', { path }) }
export function duplicateActivityConfig(id: string): Promise<ActivityConfig[]> { return tracedInvoke('duplicate_activity_config', { id }) }
export function calibrateActivityFeature(region: ActivityRect): Promise<VisualFeature> { return tracedInvoke('calibrate_activity_feature', { region }) }
export function previewActivityRecognition(configId: string): Promise<RecognitionResult> { return tracedInvoke('preview_activity_recognition', { configId }) }
export function readTicketGauge(configId: string): Promise<TicketGaugeReading> { return tracedInvoke('read_ticket_gauge', { configId }) }
export function startActivity(configId: string, targetRuns: number): Promise<ActivitySession> { return tracedInvoke('start_activity', { configId, targetRuns }) }
export function startFarmingLoop(explorationConfigId: string, raidConfigId: string, explorationRuns: number, raidRunsPerRound: number, maxMinutes: number): Promise<ActivitySession> {
  return tracedInvoke('start_farming_loop', { explorationConfigId, raidConfigId, explorationRuns, raidRunsPerRound, maxMinutes })
}
export function pauseActivity(): Promise<ActivitySession> { return tracedInvoke('pause_activity') }
export function resumeActivity(): Promise<ActivitySession> { return tracedInvoke('resume_activity') }
export function stopActivity(): Promise<ActivitySession> { return tracedInvoke('stop_activity') }
export function advanceActivity(): Promise<ActivitySession> { return tracedInvoke('advance_activity') }

/**
 * Each chunk is one complete scrcpy media packet (parameter sets or one access unit).
 * `onFrame` fires whenever the device starts a new capture session, e.g. after rotation.
 */
export function startPreview(
  onChunk: (chunk: Uint8Array) => void,
  onFrame: (frame: FrameSummary) => void,
  onEnded: (end: PreviewEnd) => void,
): Promise<AppState> {
  const traceId = newTraceId()
  previewTraceId = traceId
  const channel = new Channel<ArrayBuffer>((payload) => onChunk(new Uint8Array(payload)))
  const frameChannel = new Channel<FrameSummary>((frame) => onFrame(frame))
  const endedChannel = new Channel<PreviewEnd>((end) => onEnded(end))
  return tracedInvoke<AppState>('start_preview', { onChunk: channel, onFrame: frameChannel, onEnded: endedChannel }, traceId)
    .catch((error) => { previewTraceId = null; throw error })
}

export function stopPreview(): Promise<AppState> {
  return tracedInvoke<AppState>('stop_preview').finally(() => { previewTraceId = null })
}
