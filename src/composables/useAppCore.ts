import { reactive, ref } from 'vue'

import { diagnosticsStatus } from '../lib/device'
import type { AppError, AppState } from '../types/device'

type Operation = 'initialize' | 'adb' | 'devices' | 'connect' | 'capture' | 'preview' | 'tap' | 'activity'
type StatusTone = 'neutral' | 'success' | 'error'
/** The label of the first field that does not hold a number, e.g. one the user emptied. */
export function firstEmptyNumberField(fields: [label: string, value: unknown][]): string | null {
  return fields.find(([, value]) => typeof value !== 'number' || !Number.isFinite(value))?.[0] ?? null
}

export function normalizeError(error: unknown): AppError {
  if (error && typeof error === 'object' && 'message' in error) {
    const candidate = error as Partial<AppError>
    return {
      code: candidate.code ?? 'UNKNOWN',
      message: String(candidate.message),
      recovery: candidate.recovery ?? '请重试；如果问题持续，请在 Issue 中附上环境信息。',
    }
  }
  return {
    code: 'UNKNOWN',
    message: typeof error === 'string' ? error : '发生未知错误',
    recovery: '请重试；如果问题持续，请在 Issue 中附上环境信息。',
  }
}

export function useAppCore() {
  const emptyState: AppState = {
    adbCandidates: [],
    selectedAdb: null,
    devices: [],
    activeDeviceSerial: null,
    lastFrame: null,
    lastEndpoint: null,
    previewDeviceSerial: null,
    clickSettings: { delayMinimumMs: 300, delayMaximumMs: 900, pointRadius: 6, pressMinimumMs: 45, pressMaximumMs: 120 },
    activityConfigs: [],
    activitySession: { configId: '', status: 'idle', currentState: null, currentPage: null, navigation: null, targetRuns: 0, completedRuns: 0, nextOpponentIndex: 0, attemptedOpponents: [], failedOpponents: [], consecutiveFailures: 0, retryCount: 0, pauseReason: null, lastSafeAction: null, lastEvent: null },
    deviceDiscoveryWarnings: [],
    notification: {
      settings: { enabled: false, smtpHost: '', smtpPort: 465, security: 'tls', username: '', recipient: '', delayMinutes: 3 },
      hasPassword: false,
      lastResult: null,
    },
  }

  const appState = ref<AppState>(emptyState)
  const busy = ref<Operation | null>('initialize')
  const diagnosticsAvailable = ref<boolean | null>(null)

  const status = reactive<{ tone: StatusTone; message: string; recovery: string | null }>({
    tone: 'neutral',
    message: '正在初始化设备环境…',
    recovery: null,
  })

  function setStatus(tone: StatusTone, message: string, recovery: string | null = null) {
    status.tone = tone
    status.message = message
    status.recovery = recovery
  }

  async function refreshDiagnosticsAvailability() {
    try {
      diagnosticsAvailable.value = await diagnosticsStatus()
    } catch {
      diagnosticsAvailable.value = false
    }
  }

  async function runOperation<T>(
    operation: Operation,
    task: () => Promise<T>,
    onSuccess: (result: T) => void,
  ) {
    if (busy.value) return
    busy.value = operation
    try {
      onSuccess(await task())
    } catch (error) {
      const appError = normalizeError(error)
      setStatus('error', appError.message, appError.recovery ?? null)
    } finally {
      busy.value = null
      void refreshDiagnosticsAvailability()
    }
  }

  return {
    appState,
    busy,
    diagnosticsAvailable,
    status,
    setStatus,
    refreshDiagnosticsAvailability,
    runOperation,
  }
}

export type AppCore = ReturnType<typeof useAppCore>
