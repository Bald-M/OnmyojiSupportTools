import { open } from '@tauri-apps/plugin-dialog'
import { computed, onBeforeUnmount, ref, watch } from 'vue'

import { connectDevice, getAppAppState, getNotificationState, refreshDevices, selectDevice, setAdbPath, setClickSettings, setNotificationSettings, sendTestNotification } from '../lib/device'
import type { AdbSource, AppState, DeviceStatus, NotificationSettings } from '../types/device'
import { firstEmptyNumberField, normalizeError, type AppCore } from './useAppCore'
import type { Screen } from './useScreen'
import type { ActivityTask } from './useActivityTask'
import type { Preview } from './usePreview'

export function useDevice(core: AppCore, screen: Screen, task: ActivityTask, preview: Preview) {
  const { appState, busy, setStatus, refreshDiagnosticsAvailability, runOperation } = core
  const { clearScreenshot } = screen
  const { ticketReading, cancelActivityStep } = task
  const { closePreviewDecoder, loadPreviewFault } = preview
  const endpointHost = ref('127.0.0.1')
  const endpointPort = ref('')

  const adbSourceLabels: Record<AdbSource, string> = {
    bundled: '应用内置',
    saved: '上次使用',
    muMu12: 'MuMu 12',
    ldPlayer9: '雷电 9',
    path: '系统 PATH',
    manual: '手动选择',
  }

  const deviceStatusLabels: Record<DeviceStatus, string> = {
    online: '在线',
    offline: '离线',
    unauthorized: '未授权',
    unknown: '未知',
  }

  const onlineDevices = computed(() =>
    appState.value.devices.filter((device) => device.status === 'online'),
  )

  // The pause notification is sent by a backend timer after the session paused, when Vue no
  // longer polls; this keeps the card's last result current without a full state refresh.
  const notificationWatchActive = computed(() => appState.value.activitySession.status === 'paused' && appState.value.notification.settings.enabled)

  let notificationTimer: number | null = null

  function stopNotificationWatch() {
    if (notificationTimer !== null) window.clearInterval(notificationTimer)
    notificationTimer = null
  }

  watch(notificationWatchActive, (active) => {
    stopNotificationWatch()
    if (!active) return
    notificationTimer = window.setInterval(async () => {
      try {
        const notification = await getNotificationState()
        if (notificationWatchActive.value) appState.value.notification = notification
      } catch { /* The next tick retries; a read failure must not interrupt device work. */ }
    }, 15000)
  }, { immediate: true })

  function applyState(nextState: AppState) {
    const deviceChanged = appState.value.activeDeviceSerial !== nextState.activeDeviceSerial
    const adbChanged = appState.value.selectedAdb?.path !== nextState.selectedAdb?.path
    const previewStopped = Boolean(appState.value.previewDeviceSerial && !nextState.previewDeviceSerial)
    const previewChanged = appState.value.previewDeviceSerial !== nextState.previewDeviceSerial
    appState.value = nextState
    if (nextState.activitySession.status === 'paused') cancelActivityStep()
    // The backend drops its ticket observation for these transitions; the displayed gate follows.
    if (deviceChanged || adbChanged || previewChanged) ticketReading.value = null
    if (deviceChanged || adbChanged || previewStopped) {
      clearScreenshot()
      closePreviewDecoder()
    }
    if (nextState.lastEndpoint) {
      endpointHost.value = nextState.lastEndpoint.host
      endpointPort.value = String(nextState.lastEndpoint.port)
    }
  }

  async function initialize() {
    await refreshDiagnosticsAvailability()
    await loadPreviewFault()
    try {
      const state = await getAppAppState()
      applyState(state)
      setStatus(
        state.deviceDiscoveryWarnings.length ? 'error' : 'neutral',
        state.selectedAdb
          ? state.deviceDiscoveryWarnings[0] ?? '设备环境已就绪。'
          : '未检测到可用的 ADB，请手动选择 adb.exe。',
        state.deviceDiscoveryWarnings.length ? '已保留 ADB 当前可见设备；可重试或使用手动连接。' : null,
      )
    } catch (error) {
      const appError = normalizeError(error)
      setStatus('error', appError.message, appError.recovery ?? null)
    } finally {
      busy.value = null
      void refreshDiagnosticsAvailability()
    }
  }

  async function chooseAdb() {
    let result: string | string[] | null
    try {
      result = await open({
        multiple: false,
        directory: false,
        filters: [{ name: 'Android Debug Bridge', extensions: ['exe'] }],
      })
    } catch (error) {
      const appError = normalizeError(error)
      setStatus('error', appError.message, appError.recovery ?? null)
      return
    }
    if (typeof result !== 'string') return
    await runOperation('adb', () => setAdbPath(result), (state) => {
      applyState(state)
      setStatus('success', 'ADB 已验证，设备列表已刷新。')
    })
  }

  function handleAdbChange(event: Event) {
    const path = (event.target as HTMLSelectElement).value
    if (!path || path === appState.value.selectedAdb?.path) return
    void runOperation('adb', () => setAdbPath(path), (state) => {
      applyState(state)
      setStatus('success', '已切换 ADB。')
    })
  }

  function handleDeviceChange(event: Event) {
    const serial = (event.target as HTMLSelectElement).value
    if (!serial || serial === appState.value.activeDeviceSerial) return
    void runOperation('devices', () => selectDevice(serial), (state) => {
      applyState(state)
      setStatus('success', `已选择设备 ${serial}。`)
    })
  }

  function handleRefreshDevices() {
    void runOperation('devices', refreshDevices, (state) => {
      applyState(state)
      if (state.deviceDiscoveryWarnings.length) {
        setStatus(
          'error',
          `设备列表已刷新，发现 ${state.devices.length} 台设备；${state.deviceDiscoveryWarnings.join('；')}`,
          '其他设备仍可使用；可重试或使用手动连接。',
        )
      } else {
        setStatus('success', `设备列表已刷新，发现 ${state.devices.length} 台设备。`)
      }
    })
  }

  function handleConnect() {
    const port = Number(endpointPort.value)
    if (!endpointHost.value.trim() || !Number.isInteger(port) || port < 1 || port > 65535) {
      setStatus('error', '请输入有效的 IP 地址和端口。', '端口范围为 1 到 65535。')
      return
    }
    void runOperation(
      'connect',
      () => connectDevice({ host: endpointHost.value.trim(), port }),
      (state) => {
        applyState(state)
        setStatus('success', `已请求连接 ${endpointHost.value.trim()}:${port}。`)
      },
    )
  }

  function saveClickConfiguration() {
    const settings = appState.value.clickSettings
    const empty = firstEmptyNumberField([
      ['延时下限', settings.delayMinimumMs], ['延时上限', settings.delayMaximumMs], ['点偏移半径', settings.pointRadius],
      ['按压下限', settings.pressMinimumMs], ['按压上限', settings.pressMaximumMs],
    ])
    if (empty) { setStatus('error', `“${empty}”未填写，随机点击配置没有保存。`, '填入数字后再保存'); return }
    void runOperation('activity', () => setClickSettings(appState.value.clickSettings), (state) => {
      applyState(state); setStatus('success', '随机点击配置已保存。')
    })
  }

  function saveNotificationSettings(settings: NotificationSettings, password: string | null) {
    void runOperation('activity', () => setNotificationSettings(settings, password), (state) => {
      applyState(state); setStatus('success', '暂停通知设置已保存。')
    })
  }

  function handleTestNotification() {
    void runOperation('activity', () => sendTestNotification(), (state) => {
      applyState(state); setStatus('success', '测试邮件已发送，请到收件邮箱查收。')
    })
  }

  onBeforeUnmount(stopNotificationWatch)

  return {
    endpointHost,
    endpointPort,
    adbSourceLabels,
    deviceStatusLabels,
    onlineDevices,
    applyState,
    initialize,
    chooseAdb,
    handleAdbChange,
    handleDeviceChange,
    handleRefreshDevices,
    handleConnect,
    saveClickConfiguration,
    saveNotificationSettings,
    handleTestNotification,
  }
}
