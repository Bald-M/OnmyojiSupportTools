import { flushPromises, mount } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { confirm, open, save } from '@tauri-apps/plugin-dialog'

import App from './App.vue'
import type { ActivityConfig, AppState, ChecklistItem, FrameSummary, PageState } from './types/device'

const device = vi.hoisted(() => ({
  getAppAppState: vi.fn(),
  getPreviewFault: vi.fn(),
  setAdbPath: vi.fn(),
  refreshDevices: vi.fn(),
  connectDevice: vi.fn(),
  selectDevice: vi.fn(),
  captureScreen: vi.fn(),
  tapScreen: vi.fn(),
  startPreview: vi.fn(),
  stopPreview: vi.fn(),
  diagnosticsStatus: vi.fn(), openDiagnosticsDirectory: vi.fn(), exportDiagnostics: vi.fn(), reportPreviewError: vi.fn(),
  setClickSettings: vi.fn(), setNotificationSettings: vi.fn(), sendTestNotification: vi.fn(), getNotificationState: vi.fn(), cancelPendingClick: vi.fn(), saveActivityConfig: vi.fn(), deleteActivityConfig: vi.fn(), duplicateActivityConfig: vi.fn(), exportActivityConfig: vi.fn(), importActivityConfig: vi.fn(), calibrateActivityFeature: vi.fn(), previewActivityRecognition: vi.fn(), startActivity: vi.fn(), startFarmingLoop: vi.fn(), activityCalibrationChecklist: vi.fn(), pauseActivity: vi.fn(), resumeActivity: vi.fn(), stopActivity: vi.fn(), advanceActivity: vi.fn(), readTicketGauge: vi.fn(),
}))

vi.mock('./lib/device', () => device)
vi.mock('@tauri-apps/plugin-dialog', () => ({ confirm: vi.fn(), open: vi.fn(), save: vi.fn() }))

const readyState: AppState = {
  adbCandidates: [{ path: 'C:\\adb.exe', source: 'manual', version: '35.0.2' }],
  selectedAdb: { path: 'C:\\adb.exe', source: 'manual', version: '35.0.2' },
  devices: [
    {
      serial: '127.0.0.1:16384',
      displayName: 'MuMu安卓设备',
      model: 'MuMu 12',
      status: 'online',
      transport: '1',
    },
  ],
  activeDeviceSerial: '127.0.0.1:16384',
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

async function pointer(element: Element, type: string, x: number, y: number) {
  const event = new MouseEvent(type, { bubbles: true, clientX: x, clientY: y, button: 0 })
  Object.defineProperty(event, 'pointerId', { value: 1 })
  element.dispatchEvent(event)
  await flushPromises()
}

const pageStates: PageState[] = ['activityEntry', 'stageEntry', 'challenge', 'battling', 'reward', 'returnChallenge']
const realmRaidStates: PageState[] = ['activityEntry', 'stageEntry', 'challenge', 'opponent', 'battleReady', 'battling', 'reward', 'defeat']
const activityConfig: ActivityConfig = {
  version: 2, id: 'activity-1', name: '测试活动', kind: 'generic', frame: { width: 1280, height: 720, orientation: 'landscape' },
  states: pageStates.map((state) => ({ state, features: [], action: null, clickDelay: null, pressDuration: null, requireStable: false })),
  knownPopups: [], matching: { threshold: 0.9, minimumMargin: 0.08 }, clickDelay: { minimumMs: 0, maximumMs: 0 }, pressDuration: { minimumMs: 1, maximumMs: 1 }, realmRaid: null, exploration: null,
  navigation: { pages: [], edges: [] },
}

describe('desktop device workflow', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    device.getAppAppState.mockResolvedValue(readyState)
    device.getPreviewFault.mockResolvedValue(null)
    device.diagnosticsStatus.mockResolvedValue(true)
    device.activityCalibrationChecklist.mockResolvedValue([])
    device.captureScreen.mockResolvedValue(new Uint8Array([137, 80, 78, 71]))
    device.tapScreen.mockResolvedValue({
      deviceSerial: '127.0.0.1:16384',
      target: { kind: 'point', x: 640, y: 360 }, delayMs: 300, finalPoint: { x: 641, y: 360 }, pressDurationMs: 60,
      completedAt: 1,
    })
    device.startPreview.mockImplementation((_onChunk: unknown, onFrame: (frame: FrameSummary) => void) => {
      onFrame({ width: 1280, height: 720, deviceSerial: readyState.activeDeviceSerial!, capturedAt: 1 })
      return Promise.resolve({ ...readyState, previewDeviceSerial: readyState.activeDeviceSerial })
    })
    device.stopPreview.mockResolvedValue(readyState)
    device.startActivity.mockResolvedValue({ ...readyState.activitySession, configId: 'activity-1', status: 'completed', targetRuns: 1, completedRuns: 1 })
    device.pauseActivity.mockResolvedValue({ ...readyState.activitySession, configId: 'activity-1', status: 'paused', pauseReason: { code: 'user', message: '用户暂停' } })
    device.resumeActivity.mockResolvedValue({ ...readyState.activitySession, configId: 'activity-1', status: 'completed', targetRuns: 1, completedRuns: 1 })
    device.previewActivityRecognition.mockResolvedValue({ matchedPage: { kind: 'state', value: 'challenge' }, matchedState: 'challenge', scores: [{ page: { kind: 'state', value: 'challenge' }, score: 0.99 }], reason: null })
    device.saveActivityConfig.mockResolvedValue([activityConfig])
    device.deleteActivityConfig.mockResolvedValue([])
    device.pauseActivity.mockResolvedValue({ ...readyState.activitySession, configId: 'activity-1', status: 'paused', targetRuns: 1, pauseReason: { code: 'user', message: '用户暂停' } })
    device.stopActivity.mockResolvedValue(readyState.activitySession)
    device.advanceActivity.mockResolvedValue({ ...readyState.activitySession, configId: 'activity-1', status: 'completed', targetRuns: 1, completedRuns: 1 })
  })

  it('requires an explicit action after choosing a screenshot coordinate', async () => {
    const wrapper = mount(App)
    await flushPromises()

    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()

    const image = wrapper.get('img').element as HTMLImageElement
    Object.defineProperties(image, {
      naturalWidth: { configurable: true, value: 1280 },
      naturalHeight: { configurable: true, value: 720 },
    })
    await wrapper.get('img').trigger('load')

    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      top: 0,
      width: 1000,
      height: 700,
      right: 1000,
      bottom: 700,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    })
    await stage.trigger('click', { clientX: 500, clientY: 350 })

    expect((wrapper.get('#coordinate-x').element as HTMLInputElement).value).toBe('640')
    expect((wrapper.get('#coordinate-y').element as HTMLInputElement).value).toBe('360')
    expect(device.tapScreen).not.toHaveBeenCalled()

    await wrapper.get('[data-testid="tap-button"]').trigger('click')
    await flushPromises()
    expect(device.tapScreen).toHaveBeenCalledWith({ kind: 'point', x: 640, y: 360 })
  })

  it('accepts keyboard coordinates and releases replaced screenshot URLs', async () => {
    const wrapper = mount(App)
    await flushPromises()

    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    const image = wrapper.get('img').element as HTMLImageElement
    Object.defineProperties(image, {
      naturalWidth: { configurable: true, value: 1280 },
      naturalHeight: { configurable: true, value: 720 },
    })
    await wrapper.get('img').trigger('load')
    await wrapper.get('#coordinate-x').setValue('32')
    await wrapper.get('#coordinate-y').setValue('48')
    await wrapper.get('[data-testid="tap-button"]').trigger('click')
    await flushPromises()

    expect(device.tapScreen).toHaveBeenCalledWith({ kind: 'point', x: 32, y: 48 })

    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    expect(URL.revokeObjectURL).toHaveBeenCalledWith('blob:test-screenshot')

    wrapper.unmount()
    expect(URL.revokeObjectURL).toHaveBeenCalledTimes(2)
  })

  it('normalizes a dragged region and submits it as the click target', async () => {
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    const image = wrapper.get('img').element as HTMLImageElement
    Object.defineProperties(image, { naturalWidth: { configurable: true, value: 1000 }, naturalHeight: { configurable: true, value: 500 } })
    await wrapper.get('img').trigger('load')
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1000, height: 750, right: 1000, bottom: 750, x: 0, y: 0, toJSON: () => ({}) })
    await pointer(stage.element, 'pointerdown', 750, 500)
    await stage.trigger('mousedown', { clientX: 750, clientY: 500 })
    await pointer(stage.element, 'pointermove', 250, 250)
    expect(wrapper.get('[data-testid="selection-size"]').text()).toContain('500 × 250')
    await pointer(stage.element, 'pointerup', 250, 250)
    await stage.trigger('mouseup', { clientX: 250, clientY: 250 })
    await stage.trigger('click', { clientX: 250, clientY: 250 })

    expect(wrapper.get('[data-testid="selection-size"]').text()).toContain('500 × 250')
    await wrapper.get('[data-testid="tap-button"]').trigger('click')
    await flushPromises()
    expect(device.tapScreen).toHaveBeenCalledWith({ kind: 'rect', left: 250, top: 125, width: 500, height: 250 })
  })

  it('creates, moves and resizes a scaled region without device input, and synchronizes numeric edits', async () => {
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    Object.defineProperties(wrapper.get('img').element, { naturalWidth: { value: 1000 }, naturalHeight: { value: 500 } })
    await wrapper.get('img').trigger('load')
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 500, height: 500, right: 500, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    const capture = vi.fn()
    const release = vi.fn()
    Object.assign(stage.element, { setPointerCapture: capture, hasPointerCapture: () => true, releasePointerCapture: release })
    await wrapper.findAll('button').find(button => button.text() === '创建区域')!.trigger('click')
    await pointer(stage.element, 'pointerdown', 50, 50)
    await pointer(stage.element, 'pointerup', 100, 100)
    expect(wrapper.find('[data-testid="selection-size"]').exists()).toBe(false)
    await pointer(stage.element, 'pointerdown', 200, 300)
    await pointer(stage.element, 'pointermove', 50, 150)
    await pointer(stage.element, 'pointerup', 50, 150)
    await stage.trigger('click', { clientX: 50, clientY: 150 })
    const fields = () => wrapper.findAll('[aria-label="点击区域像素边界"] input')
    const values = () => fields().map(field => (field.element as HTMLInputElement).value)
    expect(values()).toEqual(['100', '50', '300', '300'])
    await pointer(wrapper.get('.selection-rect').element, 'pointerdown', 100, 200)
    await pointer(stage.element, 'pointermove', 900, 900)
    await pointer(stage.element, 'pointerup', 900, 900)
    expect(values()).toEqual(['700', '200', '300', '300'])
    expect(capture).toHaveBeenCalledWith(1)
    expect(release).toHaveBeenCalledWith(1)
    await pointer(stage.element, 'pointermove', 10, 130)
    expect(values()).toEqual(['700', '200', '300', '300'])
    await pointer(wrapper.get('[data-resize-handle="nw"]').element, 'pointerdown', 350, 225)
    await pointer(stage.element, 'pointerup', 900, 900)
    expect(values()).toEqual(['999', '499', '1', '1'])
    await fields()[0]!.setValue('20')
    await fields()[1]!.setValue('30')
    await fields()[2]!.setValue('100')
    await fields()[3]!.setValue('80')
    expect(wrapper.get('.selection-rect').attributes('style')).toContain('width: 50px')
    await pointer(wrapper.get('[data-resize-handle="se"]').element, 'pointerdown', 60, 180)
    await pointer(stage.element, 'pointerup', 100, 200)
    expect(values()).toEqual(['20', '30', '180', '120'])
    expect(device.tapScreen).not.toHaveBeenCalled()
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('.selection-rect').exists()).toBe(false)
    wrapper.unmount()
  })

  it.each(['n', 'ne', 'e', 'se', 's', 'sw', 'w', 'nw'])('resizes the %s edge with legal boundaries', async (handle) => {
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="preview-button"]').trigger('click')
    await flushPromises()
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1280, height: 720, right: 1280, bottom: 720, x: 0, y: 0, toJSON: () => ({}) })
    await pointer(stage.element, 'pointerdown', 100, 100)
    await pointer(stage.element, 'pointerup', 200, 200)
    await pointer(wrapper.get(`[data-resize-handle="${handle}"]`).element, 'pointerdown', 150, 150)
    await pointer(stage.element, 'pointerup', handle.includes('w') ? 0 : 250, handle.includes('n') ? 0 : 250)
    const values = wrapper.findAll('[aria-label="点击区域像素边界"] input').map(field => Number((field.element as HTMLInputElement).value))
    expect(values).toEqual([handle.includes('w') ? 0 : 100, handle.includes('n') ? 0 : 100, handle.includes('w') || handle.includes('e') ? 200 : 100, handle.includes('n') || handle.includes('s') ? 200 : 100])
    expect(device.tapScreen).not.toHaveBeenCalled()
    await stage.trigger('pointercancel')
    wrapper.unmount()
  })

  it('clears a captured edit on device changes and allows a fresh selection after cancellation', async () => {
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="preview-button"]').trigger('click')
    await flushPromises()
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1280, height: 720, right: 1280, bottom: 720, x: 0, y: 0, toJSON: () => ({}) })
    await pointer(stage.element, 'pointerdown', 100, 100)
    await pointer(stage.element, 'pointermove', 200, 200)
    await stage.trigger('pointercancel')
    await pointer(stage.element, 'pointermove', 400, 400)
    expect(wrapper.get('[data-testid="selection-size"]').text()).toContain('100 × 100')
    await pointer(stage.element, 'pointerdown', 300, 300)
    await pointer(stage.element, 'pointermove', 500, 500)
    device.refreshDevices.mockResolvedValueOnce({ ...readyState, activeDeviceSerial: null, devices: [] })
    await wrapper.get('[aria-label="刷新设备列表"]').trigger('click')
    await flushPromises()
    await pointer(stage.element, 'pointerup', 600, 600)
    expect(wrapper.find('.selection-rect').exists()).toBe(false)
    expect(device.tapScreen).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('keeps tiny rectangles legal, clamps numeric input immediately and returns explicitly to point selection', async () => {
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="preview-button"]').trigger('click')
    await flushPromises()
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1280, height: 720, right: 1280, bottom: 720, x: 0, y: 0, toJSON: () => ({}) })
    await wrapper.findAll('button').find(button => button.text() === '创建区域')!.trigger('click')
    await pointer(stage.element, 'pointerdown', 1280, 720)
    await pointer(stage.element, 'pointerup', 1280, 720)
    await stage.trigger('click', { clientX: 1280, clientY: 720 })
    const fields = wrapper.findAll('[aria-label="点击区域像素边界"] input')
    const values = () => fields.map(field => (field.element as HTMLInputElement).value)
    expect(values()).toEqual(['1279', '719', '1', '1'])
    expect(wrapper.get('#coordinate-x').attributes('disabled')).toBeDefined()
    await fields[0]!.setValue('-10')
    await fields[1]!.setValue('3.8')
    await fields[2]!.setValue('9999')
    await fields[3]!.setValue('0')
    expect(values()).toEqual(['0', '3', '1280', '1'])
    await wrapper.findAll('button').find(button => button.text() === '选择单点')!.trigger('click')
    await pointer(stage.element, 'pointerdown', 30, 40)
    await pointer(stage.element, 'pointerup', 30, 40)
    await stage.trigger('click', { clientX: 30, clientY: 40 })
    expect(wrapper.find('.selection-rect').exists()).toBe(false)
    expect((wrapper.get('#coordinate-x').element as HTMLInputElement).value).toBe('30')
    expect((wrapper.get('#coordinate-y').element as HTMLInputElement).value).toBe('40')
    expect(device.tapScreen).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('shows a recoverable backend error without hiding the controls', async () => {
    device.getAppAppState.mockRejectedValueOnce({
      code: 'ADB_NOT_FOUND',
      message: '未检测到 ADB',
      recovery: '请选择 adb.exe',
    })

    const wrapper = mount(App)
    await flushPromises()

    expect(wrapper.get('.status-bar').text()).toContain('未检测到 ADB')
    expect(wrapper.get('.status-bar').text()).toContain('请选择 adb.exe')
    expect(wrapper.find('main').exists()).toBe(true)
  })

  it('puts the device selector back on the active device when the switch fails', async () => {
    const other = { ...readyState.devices[0]!, serial: 'second-device' }
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, devices: [readyState.devices[0]!, other] })
    device.selectDevice.mockRejectedValueOnce({ code: 'DEVICE_OFFLINE', message: '设备已离线', recovery: '刷新设备列表' })
    const wrapper = mount(App)
    await flushPromises()
    const select = wrapper.get('#device-select')

    await select.setValue(other.serial)
    await flushPromises()

    expect(device.selectDevice).toHaveBeenCalledWith(other.serial)
    expect((select.element as HTMLSelectElement).value).toBe(readyState.activeDeviceSerial)
    wrapper.unmount()
  })

  it('does not show unavailable devices in the active-device selector', async () => {
    device.getAppAppState.mockResolvedValueOnce({
      ...readyState,
      activeDeviceSerial: null,
      devices: [
        { serial: 'offline-device', displayName: 'offline-device', model: null, status: 'offline', transport: '2' },
        {
          serial: 'unauthorized-device',
          displayName: 'unauthorized-device',
          model: null,
          status: 'unauthorized',
          transport: '3',
        },
      ],
    } satisfies AppState)

    const wrapper = mount(App)
    await flushPromises()

    const options = wrapper.findAll('#device-select option')
    expect(options).toHaveLength(1)
    expect(wrapper.get('[data-testid="capture-button"]').attributes('disabled')).toBeDefined()
  })

  it('shows distinct MuMu instance names instead of duplicate Android models', async () => {
    device.getAppAppState.mockResolvedValueOnce({
      ...readyState,
      devices: [
        { ...readyState.devices[0]!, displayName: 'MuMu安卓设备' },
        { ...readyState.devices[0]!, serial: '127.0.0.1:16416', displayName: '猫猫火鸡面01', transport: '2' },
      ],
    } satisfies AppState)

    const wrapper = mount(App)
    await flushPromises()

    const options = wrapper.findAll('#device-select option').slice(1).map((option) => option.text())
    expect(options).toEqual(['MuMu安卓设备 · 在线', '猫猫火鸡面01 · 在线'])
  })

  it('reports partial MuMu discovery failures without hiding discovered devices', async () => {
    device.refreshDevices.mockResolvedValueOnce({
      ...readyState,
      deviceDiscoveryWarnings: ['MuMu 127.0.0.1:16416 自动连接失败：连接被拒绝'],
    })
    const wrapper = mount(App)
    await flushPromises()

    await wrapper.get('[aria-label="刷新设备列表"]').trigger('click')
    await flushPromises()

    expect(wrapper.get('.status-bar').text()).toContain('发现 1 台设备')
    expect(wrapper.get('.status-bar').text()).toContain('16416')
    expect(wrapper.findAll('#device-select option')).toHaveLength(2)
  })

  it.each([
    { label: 'zero', devices: [], activeDeviceSerial: null, expectedOptions: 1 },
    { label: 'one', devices: readyState.devices, activeDeviceSerial: readyState.devices[0]!.serial, expectedOptions: 2 },
    { label: 'multiple', devices: [readyState.devices[0]!, { ...readyState.devices[0]!, serial: '127.0.0.1:16416', displayName: 'MuMu · 127.0.0.1:16416', transport: '2' }], activeDeviceSerial: readyState.devices[0]!.serial, expectedOptions: 3 },
  ])('renders $label devices returned by refresh', async ({ devices, activeDeviceSerial, expectedOptions }) => {
    device.refreshDevices.mockResolvedValueOnce({ ...readyState, devices, activeDeviceSerial })
    const wrapper = mount(App)
    await flushPromises()

    await wrapper.get('[aria-label="刷新设备列表"]').trigger('click')
    await flushPromises()

    expect(wrapper.findAll('#device-select option')).toHaveLength(expectedOptions)
    expect(wrapper.get('.status-bar').text()).toContain(`发现 ${devices.length} 台设备`)
  })

  it('starts and stops preview explicitly without tapping the device', async () => {
    const wrapper = mount(App)
    await flushPromises()

    await wrapper.get('[data-testid="preview-button"]').trigger('click')
    await flushPromises()
    expect(device.startPreview).toHaveBeenCalledOnce()
    expect(device.tapScreen).not.toHaveBeenCalled()

    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      top: 0,
      width: 1280,
      height: 720,
      right: 1280,
      bottom: 720,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    })
    await stage.trigger('click', { clientX: 320, clientY: 180 })
    expect((wrapper.get('#coordinate-x').element as HTMLInputElement).value).toBe('320')
    expect((wrapper.get('#coordinate-y').element as HTMLInputElement).value).toBe('180')
    expect(device.tapScreen).not.toHaveBeenCalled()

    await pointer(stage.element, 'pointerdown', 100, 100)
    await pointer(stage.element, 'pointermove', 200, 200)
    expect(wrapper.find('.selection-rect').exists()).toBe(true)
    await wrapper.get('[data-testid="preview-button"]').trigger('click')
    await flushPromises()
    expect(device.stopPreview).toHaveBeenCalledOnce()
    expect(wrapper.find('.selection-rect').exists()).toBe(false)
    expect((wrapper.get('#coordinate-x').element as HTMLInputElement).value).toBe('')
    await pointer(stage.element, 'pointermove', 100, 100)
    expect(wrapper.find('.selection-rect').exists()).toBe(false)
    wrapper.unmount()
  })

  it('returns to static capture when the preview stream ends', async () => {
    let endPreview: (end: import('./lib/device').PreviewEnd) => void = () => {}
    device.startPreview.mockImplementationOnce(
      (_onChunk: (chunk: Uint8Array) => void, _onFrame: unknown, onEnded: (end: import('./lib/device').PreviewEnd) => void) => {
        endPreview = onEnded
        return Promise.resolve({ ...readyState, previewDeviceSerial: readyState.activeDeviceSerial })
      },
    )
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="preview-button"]').trigger('click')
    await flushPromises()

    endPreview({ code: 'PREVIEW_STREAM_STALLED', exitCode: null, firstChunkAt: 1, lastChunkAt: 2, stderr: null })
    await flushPromises()

    expect(device.stopPreview).toHaveBeenCalledOnce()
    expect(wrapper.get('[data-testid="capture-button"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.get('.status-bar').text()).toContain('刷新截图')
    expect(wrapper.get('.status-bar').text()).toContain('连续 8 秒没有数据')
  })

  it('stops preview and falls back to static capture when the no-webcodecs fault is injected', async () => {
    vi.stubGlobal('VideoDecoder', class { close() {} })
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({} as CanvasRenderingContext2D)
    device.getPreviewFault.mockResolvedValue('no-webcodecs')
    let pushChunk: (chunk: Uint8Array) => void = () => {}
    device.startPreview.mockImplementationOnce((onChunk: (chunk: Uint8Array) => void) => {
      pushChunk = onChunk
      return Promise.resolve({ ...readyState, previewDeviceSerial: readyState.activeDeviceSerial })
    })
    try {
      const wrapper = mount(App)
      await flushPromises()
      await wrapper.get('[data-testid="preview-button"]').trigger('click')
      await flushPromises()

      pushChunk(new Uint8Array([0, 0, 0, 1, 0x65, 0x80, 1]))
      await flushPromises()

      expect(device.reportPreviewError).toHaveBeenCalledOnce()
      expect(device.stopPreview).toHaveBeenCalledOnce()
      expect(wrapper.get('[data-testid="capture-button"]').attributes('disabled')).toBeUndefined()
      expect(wrapper.get('.status-bar').text()).toContain('不支持 H.264 WebCodecs 解码')
      expect(wrapper.get('.status-bar').text()).toContain('刷新截图')
    } finally {
      vi.unstubAllGlobals()
      vi.restoreAllMocks()
    }
  })

  it('uses each preview session size as the coordinate surface and clears coordinates when it changes', async () => {
    let emitFrame: (frame: FrameSummary) => void = () => {}
    device.startPreview.mockImplementationOnce((_onChunk: unknown, onFrame: (frame: FrameSummary) => void) => {
      emitFrame = onFrame
      return Promise.resolve({ ...readyState, previewDeviceSerial: readyState.activeDeviceSerial })
    })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="preview-button"]').trigger('click')
    await flushPromises()
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1920, height: 1080, right: 1920, bottom: 1080, x: 0, y: 0, toJSON: () => ({}) })

    await stage.trigger('click', { clientX: 960, clientY: 540 })
    expect((wrapper.get('#coordinate-x').element as HTMLInputElement).value).toBe('')

    emitFrame({ width: 1920, height: 1080, deviceSerial: readyState.activeDeviceSerial!, capturedAt: 1 })
    await flushPromises()
    await stage.trigger('click', { clientX: 1919, clientY: 1079 })
    expect((wrapper.get('#coordinate-x').element as HTMLInputElement).value).toBe('1919')
    expect((wrapper.get('#coordinate-y').element as HTMLInputElement).value).toBe('1079')

    emitFrame({ width: 1920, height: 1080, deviceSerial: readyState.activeDeviceSerial!, capturedAt: 2 })
    await flushPromises()
    expect((wrapper.get('#coordinate-x').element as HTMLInputElement).value).toBe('1919')

    emitFrame({ width: 1080, height: 1920, deviceSerial: readyState.activeDeviceSerial!, capturedAt: 3 })
    await flushPromises()
    expect((wrapper.get('#coordinate-x').element as HTMLInputElement).value).toBe('')
    expect(wrapper.get('.status-bar').text()).toContain('1080 × 1920')

    await wrapper.get('[data-testid="preview-button"]').trigger('click')
    await flushPromises()
    emitFrame({ width: 1920, height: 1080, deviceSerial: readyState.activeDeviceSerial!, capturedAt: 4 })
    await flushPromises()
    await stage.trigger('click', { clientX: 960, clientY: 540 })
    expect((wrapper.get('#coordinate-x').element as HTMLInputElement).value).toBe('')
    expect(device.tapScreen).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('shows the preview process exit code and stderr', async () => {
    let endPreview: (end: import('./lib/device').PreviewEnd) => void = () => {}
    device.startPreview.mockImplementationOnce(
      (_onChunk: (chunk: Uint8Array) => void, _onFrame: unknown, onEnded: (end: import('./lib/device').PreviewEnd) => void) => {
        endPreview = onEnded
        return Promise.resolve({ ...readyState, previewDeviceSerial: readyState.activeDeviceSerial })
      },
    )
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="preview-button"]').trigger('click')
    await flushPromises()

    endPreview({ code: 'PREVIEW_PROCESS_EXITED', exitCode: 1, firstChunkAt: 1, lastChunkAt: 2, stderr: 'encoder failed' })
    await flushPromises()

    expect(wrapper.get('.status-bar').text()).toContain('退出码 1')
    expect(wrapper.get('.status-bar').text()).toContain('encoder failed')
  })

  it('starts a saved activity and requires recognition before resume confirmation', async () => {
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [activityConfig] })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('#activity-config').setValue('activity-1')
    await wrapper.get('#activity-config').trigger('change')
    await wrapper.get('[data-testid="activity-start"]').trigger('click')
    await flushPromises()
    expect(device.startActivity).toHaveBeenCalledWith('activity-1', 1)
    expect(wrapper.text()).toContain('任务状态已完成')
    expect(wrapper.text()).not.toContain('completed')

    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [activityConfig], activitySession: { ...readyState.activitySession, configId: 'activity-1', status: 'paused', pauseReason: { code: 'timeout', message: '超时' } } })
    const paused = mount(App)
    await flushPromises()
    const resumeButtons = paused.findAll('button').filter((button) => button.text().includes('重新识别'))
    await resumeButtons[0]!.trigger('click')
    await flushPromises()
    expect(device.previewActivityRecognition).toHaveBeenCalledWith('activity-1')
    const resume = paused.findAll('button').find((button) => button.text().includes('确认恢复'))
    expect(resume).toBeDefined()
    await resume!.trigger('click')
    await flushPromises()
    expect(confirm).not.toHaveBeenCalled()
    expect(device.resumeActivity).toHaveBeenCalledOnce()
  })

  it('shows why a paused task cannot resume without offering confirmation', async () => {
    device.getAppAppState.mockResolvedValueOnce({
      ...readyState, activityConfigs: [activityConfig],
      activitySession: { ...readyState.activitySession, configId: activityConfig.id, status: 'paused' },
    })
    const wrapper = mount(App)
    await flushPromises()
    for (const [reason, label] of [
      ['检测到已知弹窗', '检测到已知弹窗'],
      ['多个已知弹窗同时匹配，无法安全选择', '多个已知弹窗同时匹配'],
      ['九宫格上的弹窗关闭区域与对手重叠', '关闭区域与对手重叠'],
      ['lowConfidence', '页面识别置信度不足'],
      ['ambiguous', '多个页面得分接近'],
    ] as const) {
      device.previewActivityRecognition.mockResolvedValueOnce({ matchedPage: null, matchedState: null, scores: [], reason })
      await wrapper.findAll('button').find((item) => item.text() === '重新识别')!.trigger('click')
      await flushPromises()
      expect(wrapper.text()).toContain(label)
      expect(wrapper.text()).not.toContain('确认恢复')
    }
    expect(device.resumeActivity).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('discards resume confirmation when recognition fails, the frame or device changes, or the task stops', async () => {
    const other = { ...readyState.devices[0]!, serial: 'second-device' }
    const state = {
      ...readyState, devices: [...readyState.devices, other], activityConfigs: [activityConfig],
      activitySession: { ...readyState.activitySession, configId: activityConfig.id, status: 'paused' as const },
    }
    device.getAppAppState.mockResolvedValueOnce(state)
    device.selectDevice.mockResolvedValueOnce({ ...state, activeDeviceSerial: other.serial })
    const wrapper = mount(App)
    await flushPromises()
    const button = (text: string) => wrapper.findAll('button').find((item) => item.text() === text)
    const recognize = async () => {
      await button('重新识别')!.trigger('click')
      await flushPromises()
      expect(button('确认恢复')).toBeDefined()
    }

    await recognize()
    device.captureScreen.mockRejectedValueOnce(new Error('截图失败'))
    await button('重新识别')!.trigger('click')
    await flushPromises()
    expect(button('确认恢复')).toBeUndefined()

    await recognize()
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    expect(button('确认恢复')).toBeUndefined()

    await recognize()
    await wrapper.get('#device-select').setValue(other.serial)
    await flushPromises()
    expect(button('确认恢复')).toBeUndefined()

    await recognize()
    await button('停止')!.trigger('click')
    await flushPromises()
    expect(button('确认恢复')).toBeUndefined()
    expect(device.resumeActivity).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('starts a bounded farming loop from an exploration and a realm raid config and shows its phase', async () => {
    const exploration = { ...activityConfig, id: 'exploration-1', name: '困28', kind: 'hardExploration' as const }
    const raid = { ...activityConfig, id: 'raid-1', name: '突破', kind: 'realmRaid' as const }
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [exploration, raid] })
    device.startFarmingLoop.mockResolvedValue({
      ...readyState.activitySession, configId: 'raid-1', status: 'paused', completedRuns: 2, targetRuns: 30,
      pauseReason: { code: 'safetyPause', message: '用户暂停' },
      farmingLoop: { explorationConfigId: 'exploration-1', raidConfigId: 'raid-1', phase: 'realmRaid', explorationTarget: 40, raidRunsPerRound: 30, maxMinutes: 90, explorationRuns: 12, raidRuns: 0, raidRounds: 1, ticketVerdict: 'full' },
    })
    const wrapper = mount(App)
    await flushPromises()
    expect(wrapper.text()).toContain(`本机 ADB 活动设备 ${readyState.activeDeviceSerial}`)
    expect(wrapper.text()).toContain('使用 UU 远程时，请在被控 Windows 上同时运行本工具和 MuMu')
    expect(wrapper.text()).toContain('请在游戏内确认活动仍可获取碎片')
    await wrapper.get('#loop-exploration-config').setValue('exploration-1')
    await wrapper.get('#loop-raid-config').setValue('raid-1')
    await wrapper.get('#loop-raid-runs').setValue(31)
    const start = wrapper.get('[data-testid="farming-loop-start"]')
    await start.trigger('click')
    await flushPromises()
    expect(confirm).not.toHaveBeenCalled()
    expect(device.startFarmingLoop).not.toHaveBeenCalled()
    expect(wrapper.get('.status-bar').text()).toContain('每轮突破次数须为 1–30')

    await wrapper.get('#loop-exploration-runs').setValue(40)
    await wrapper.get('#loop-raid-runs').setValue(30)
    await wrapper.get('#loop-max-minutes').setValue(90)
    vi.mocked(confirm).mockResolvedValueOnce(false)
    await start.trigger('click')
    await flushPromises()
    expect(confirm).toHaveBeenCalledWith(expect.stringContaining('当前绘卷活动仍可获得碎片'), expect.any(Object))
    expect(device.startFarmingLoop).not.toHaveBeenCalled()
    expect(wrapper.get('.status-bar').text()).toContain('未启动绘卷循环')

    let approve!: (confirmed: boolean) => void
    vi.mocked(confirm).mockReturnValueOnce(new Promise((resolve) => { approve = resolve }))
    await start.trigger('click')
    expect(start.attributes('disabled')).toBeDefined()
    expect(device.startFarmingLoop).not.toHaveBeenCalled()
    await wrapper.get('#loop-max-minutes').setValue(120)
    approve(true)
    await flushPromises()

    expect(device.startFarmingLoop).toHaveBeenCalledOnce()
    expect(device.startFarmingLoop).toHaveBeenCalledWith('exploration-1', 'raid-1', 40, 30, 90)
    const text = wrapper.text()
    expect(text).toContain('当前阶段结界突破')
    expect(text).toContain('12 / 40')
    expect(text).toContain('2（第 1 轮）')
    expect(text).toContain('上次读券（探索地图）已满')
    expect(text).toContain('绘卷碎片掉落未知')
    expect(text).toContain('手动捐献')
  })

  it.each(['exploration-1', 'raid-1', 'activity-1'])('syncs the farming loop after saving %s between polls', async (configId) => {
    vi.useFakeTimers()
    try {
      const exploration = { ...activityConfig, id: 'exploration-1', kind: 'hardExploration' as const }
      const raid = { ...activityConfig, id: 'raid-1', kind: 'realmRaid' as const }
      const configs = [exploration, raid, activityConfig]
      const running = {
        ...readyState.activitySession, configId: exploration.id, status: 'navigating', targetRuns: 30,
        farmingLoop: { explorationConfigId: exploration.id, raidConfigId: raid.id, phase: 'exploration', explorationTarget: 30, raidRunsPerRound: 1, maxMinutes: 90, explorationRuns: 0, raidRuns: 0, raidRounds: 0, ticketVerdict: null },
      }
      device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: configs })
      device.startFarmingLoop.mockResolvedValueOnce(running)
      vi.mocked(confirm).mockResolvedValueOnce(true)
      const wrapper = mount(App)
      await flushPromises()
      await wrapper.get('#activity-config').setValue(configId)
      await wrapper.get('#loop-exploration-config').setValue(exploration.id)
      await wrapper.get('#loop-raid-config').setValue(raid.id)
      await wrapper.get('[data-testid="farming-loop-start"]').trigger('click')
      await flushPromises()
      expect(wrapper.text()).toContain('任务状态导航中')

      const bound = configId !== activityConfig.id
      const pauseReason = { code: 'safetyPause', message: '正在使用的活动配置已修改' }
      device.saveActivityConfig.mockResolvedValueOnce(configs)
      device.getAppAppState.mockResolvedValue({ ...readyState, activityConfigs: configs, activitySession: bound ? { ...running, status: 'paused', pauseReason } : running })
      await wrapper.findAll('button').find((button) => button.text() === '保存配置')!.trigger('click')
      await flushPromises()
      expect(device.saveActivityConfig).toHaveBeenCalledWith(expect.objectContaining({ id: configId }))
      expect(device.pauseActivity).not.toHaveBeenCalled()
      if (bound) {
        expect(wrapper.text()).toContain('任务状态已暂停')
        expect(wrapper.text()).toContain(`暂停原因${pauseReason.message}`)
        await wrapper.findAll('button').find((button) => button.text() === '重新识别')!.trigger('click')
        await flushPromises()
        expect(device.previewActivityRecognition).toHaveBeenCalledWith(exploration.id)
        expect(wrapper.text()).toContain('确认恢复')
      } else {
        expect(wrapper.text()).toContain('任务状态导航中')
      }
      await vi.advanceTimersByTimeAsync(2400)
      expect(device.advanceActivity).toHaveBeenCalledTimes(bound ? 0 : 1)
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('keeps a farming loop paused until the event is confirmed again on resume', async () => {
    const loop = { explorationConfigId: 'exploration-1', raidConfigId: 'raid-1', phase: 'realmRaid', explorationTarget: 40, raidRunsPerRound: 30, maxMinutes: 90, explorationRuns: 12, raidRuns: 0, raidRounds: 1, ticketVerdict: 'full' }
    const session = { ...readyState.activitySession, configId: loop.raidConfigId, status: 'paused', farmingLoop: loop }
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activitySession: session })
    device.resumeActivity.mockResolvedValueOnce({ ...session, pauseReason: { code: 'safetyPause', message: '连续失败达到安全上限' } })
    vi.mocked(confirm).mockResolvedValueOnce(false).mockResolvedValueOnce(true)
    const wrapper = mount(App)
    await flushPromises()
    const resume = async () => {
      await wrapper.findAll('button').find((button) => button.text() === '重新识别')!.trigger('click')
      await flushPromises()
      await wrapper.findAll('button').find((button) => button.text() === '确认恢复')!.trigger('click')
      await flushPromises()
    }
    await resume()
    expect(device.resumeActivity).not.toHaveBeenCalled()
    expect(wrapper.get('.status-bar').text()).toContain('保持暂停')
    await resume()
    expect(confirm).toHaveBeenCalledTimes(2)
    expect(device.resumeActivity).toHaveBeenCalledOnce()
    expect(wrapper.get('.status-bar').text()).toContain('连续失败达到安全上限')
    expect(wrapper.get('.status-bar').text()).not.toContain('已确认恢复任务')
    wrapper.unmount()
  })

  it('rejects a target above the thirty-ticket capacity before invoking Tauri', async () => {
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [activityConfig] })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('#activity-config').setValue('activity-1')
    await wrapper.get('#target-runs').setValue(31)
    await wrapper.get('[data-testid="activity-start"]').trigger('click')
    await flushPromises()

    expect(device.startActivity).not.toHaveBeenCalled()
    expect(wrapper.get('.status-bar').text()).toContain('1 到 30')
  })

  it('allows up to 200 hard exploration runs and calibrates the optional defeat page on a saved config', async () => {
    const explorationConfig: ActivityConfig = {
      ...activityConfig, id: 'exploration-1', kind: 'hardExploration',
      states: (['activityEntry', 'stageEntry', 'chapterEntry', 'chapterMap', 'battleReady', 'battling', 'reward'] as PageState[]).map((state) => ({ state, features: [], action: null, clickDelay: null, pressDuration: null, requireStable: false })),
      exploration: { chapterEntry: [], chapterRequirements: [], targets: [], pauseConditions: [], markers: [], searchArea: null, chapterEnd: null, failureLimit: 3 },
    }
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [explorationConfig] })
    device.calibrateActivityFeature.mockResolvedValue({ region: { left: 100, top: 50, width: 200, height: 100 }, signature: Array(48).fill(7) })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('#activity-config').setValue('exploration-1')
    await wrapper.get('#activity-config').trigger('change')
    await wrapper.get('#target-runs').setValue(200)
    expect(wrapper.find('#target-runs-error').exists()).toBe(false)
    await wrapper.get('#target-runs').setValue(201)
    expect(wrapper.get('#target-runs-error').text()).toContain('1 到 200')

    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    const image = wrapper.get('img').element as HTMLImageElement
    Object.defineProperties(image, { naturalWidth: { configurable: true, value: 1000 }, naturalHeight: { configurable: true, value: 500 } })
    await wrapper.get('img').trigger('load')
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    await pointer(stage.element, 'pointerdown', 100, 50)
    await pointer(stage.element, 'pointerup', 300, 150)
    await wrapper.get('#calibration-state').setValue('defeat')
    const button = (text: string) => wrapper.findAll('button').find((item) => item.text() === text)!
    await button('添加识别区域').trigger('click')
    await flushPromises()
    await button('设为动作区域').trigger('click')
    await button('保存配置').trigger('click')
    await flushPromises()

    const saved = device.saveActivityConfig.mock.calls[0]![0] as ActivityConfig
    expect(saved.states.find((profile) => profile.state === 'defeat')).toEqual(expect.objectContaining({ action: { left: 100, top: 50, width: 200, height: 100 }, features: [expect.objectContaining({ signature: Array(48).fill(7) })] }))
    wrapper.unmount()
  })

  it('previews an exploration target without tapping and clears stale single-frame results', async () => {
    const exploration = { ...activityConfig, id: 'exploration-1', kind: 'hardExploration' as const }
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [exploration, activityConfig] })
    const page = { matchedPage: { kind: 'state', value: 'chapterMap' }, matchedState: 'chapterMap', scores: [], reason: null }
    const target = { label: '目标标志“首领”', region: { left: 10, top: 20, width: 30, height: 40 } }
    device.previewActivityRecognition
      .mockResolvedValueOnce({ ...page, explorationPreview: target })
      .mockRejectedValueOnce(new Error('无法读取当前帧'))
      .mockResolvedValueOnce({ ...page, explorationPreview: { label: '未找到可信目标', region: null } })
      .mockResolvedValueOnce({ ...page, explorationPreview: target })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('#activity-config').setValue(exploration.id)
    const preview = wrapper.findAll('button').find((button) => button.text() === '预览识别评分')!
    await preview.trigger('click')
    await flushPromises()
    expect(device.previewActivityRecognition).toHaveBeenCalledWith(exploration.id)
    expect(wrapper.text()).toContain('单帧预览（不会点击）')
    expect(wrapper.text()).toContain(target.label)
    expect(wrapper.text()).toContain('左上角 (10, 20)，尺寸 30 × 40 像素')

    await preview.trigger('click')
    await flushPromises()
    expect(wrapper.text()).not.toContain(target.label)
    await preview.trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('未找到可信目标')
    expect(wrapper.text()).not.toContain('左上角 (10, 20)')
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).not.toContain('单帧预览')
    await preview.trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain(target.label)
    await wrapper.get('#activity-config').setValue(activityConfig.id)
    expect(wrapper.text()).not.toContain('单帧预览')
    expect(device.tapScreen).not.toHaveBeenCalled()
    expect(device.startActivity).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('shows the calibration hint for the current page and switches it with the page and activity kind', async () => {
    const wrapper = mount(App)
    await flushPromises()
    const hint = () => wrapper.get('[data-testid="page-hint"]')

    await wrapper.get('#calibration-state').setValue('opponent')
    expect(hint().text()).toContain('被压暗的标题')
    expect(hint().text()).toContain('“消耗 1”')
    expect(hint().find('details').exists()).toBe(true)
    await wrapper.get('#calibration-state').setValue('challenge')
    expect(hint().text()).toContain('“可挑战”')
    expect(hint().text()).not.toContain('被压暗的标题')

    await wrapper.get('#activity-kind').setValue('hardExploration')
    await wrapper.get('#calibration-state').setValue('reward')
    expect(hint().text()).toContain('不要只框“点击屏幕继续”')
    await wrapper.get('#calibration-state').setValue('chapterMap')
    expect(hint().text()).toContain('添加目标标志')
    expect(hint().findAll('li').length).toBeLessThanOrEqual(3)

    expect(wrapper.get('[data-testid="ticket-gauge-hint"]').text()).toContain('不要带上“/30”')
    wrapper.unmount()
  })

  it('starts new calibration with all eight realm-raid states, then loads and manages a generic config', async () => {
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [activityConfig] })
    device.previewActivityRecognition.mockResolvedValueOnce({ matchedPage: null, matchedState: null, scores: pageStates.map((state) => ({ page: { kind: 'state' as const, value: state }, score: 0.5 })), reason: 'ambiguous' })
    vi.spyOn(window, 'confirm').mockReturnValueOnce(true)
    const wrapper = mount(App)
    await flushPromises()

    expect(wrapper.findAll('#calibration-state option').map((option) => option.attributes('value'))).toEqual(realmRaidStates)
    await wrapper.get('#activity-config').setValue('activity-1')
    await wrapper.get('#activity-config').trigger('change')
    expect(wrapper.findAll('#calibration-state option').map((option) => option.attributes('value'))).toEqual(pageStates)
    await wrapper.get('#activity-name').setValue('重命名活动')
    const save = wrapper.findAll('button').find((button) => button.text() === '保存配置')!
    expect((wrapper.get('#activity-config').element as HTMLSelectElement).value).toBe('activity-1')
    expect(save.attributes('disabled')).toBeUndefined()
    await save.trigger('click')
    await flushPromises()
    expect(device.saveActivityConfig).toHaveBeenCalledWith(expect.objectContaining({ id: 'activity-1', name: '重命名活动' }))

    const preview = wrapper.findAll('button').find((button) => button.text() === '预览识别评分')!
    await preview.trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('ambiguous')

    const remove = wrapper.findAll('button').find((button) => button.text() === '删除配置')!
    await remove.trigger('click')
    await flushPromises()
    expect(device.deleteActivityConfig).toHaveBeenCalledWith('activity-1')
  })

  it('shows the backend calibration checklist and jumps to the page and opponent of an item', async () => {
    const rect = { left: 0, top: 0, width: 10, height: 10 }
    const raid: ActivityConfig = {
      ...activityConfig, id: 'raid', kind: 'realmRaid', states: realmRaidStates.map((state) => ({ state, features: [], action: null, clickDelay: null, pressDuration: null, requireStable: false })),
      realmRaid: { opponents: [0, 1, 2].map(() => ({ action: rect, availableFeatures: [] })), refresh: { features: [], action: null }, progressRewards: [], failureLimit: 3, pauseConditions: [] },
    }
    const item = (overrides: Partial<ChecklistItem>): ChecklistItem => ({ group: 'required', status: 'done', title: '', page: null, opponent: null, missing: [], note: null, ...overrides })
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [raid] })
    device.activityCalibrationChecklist.mockResolvedValue([
      item({ group: 'optional', title: '挑战券门禁', status: 'missing', missing: ['“探索地图”的页面特征'] }),
      item({ title: '庭院探索入口', page: 'activityEntry' }),
      item({ title: '结界突破九宫格', page: 'challenge', status: 'missing', missing: ['对手 4–9 的可挑战特征', '刷新区域'] }),
      item({ title: '对手 2 详情', page: 'opponent', opponent: 1, status: 'missing', missing: ['进攻区域'] }),
      item({ title: '对手 5 详情', page: 'opponent', opponent: 4, status: 'missing', missing: ['先在九宫格添加该对手区域'] }),
      item({ group: 'optional', title: '导航页面与跳转', status: 'notSet', note: '只读判断挑战券是否已满' }),
      item({ group: 'farmingLoop', title: '返回探索地图', page: 'challenge', status: 'missing', missing: ['跳转：结界突破九宫格 → 探索地图'] }),
    ])
    const wrapper = mount(App)
    await flushPromises()
    expect(wrapper.find('.calibration-checklist').exists()).toBe(false)
    await wrapper.get('#activity-config').setValue(raid.id)
    await wrapper.get('#activity-config').trigger('change')
    await flushPromises()

    expect(device.activityCalibrationChecklist).toHaveBeenLastCalledWith(expect.objectContaining({ id: 'raid' }))
    const checklist = wrapper.get('.calibration-checklist')
    expect(checklist.text()).toContain('1 / 4 项必需已完成')
    expect(checklist.text()).toContain('结界突破九宫格缺 对手 4–9 的可挑战特征、刷新区域')
    expect(checklist.text()).toContain('导航页面与跳转可选 · 只读判断挑战券是否已满')
    expect(checklist.text()).toContain('绘卷循环需要（不影响保存）')
    const row = (title: string) => checklist.findAll('.checklist-item').find((button) => button.text().startsWith(title))!
    expect(row('挑战券门禁').attributes('disabled')).toBeDefined()

    await row('对手 2 详情').trigger('click')
    expect((wrapper.get('#calibration-state').element as HTMLSelectElement).value).toBe('opponent')
    expect((wrapper.get('#detail-opponent').element as HTMLSelectElement).value).toBe('1')
    expect(row('对手 2 详情').attributes('aria-current')).toBe('step')
    // An opponent that is not on the grid yet is added on the grid page first.
    await row('对手 5 详情').trigger('click')
    expect((wrapper.get('#calibration-state').element as HTMLSelectElement).value).toBe('challenge')

    await wrapper.get('#calibration-state').setValue('battling')
    await checklist.findAll('button').find((button) => button.text() === '下一个未完成项')!.trigger('click')
    expect((wrapper.get('#calibration-state').element as HTMLSelectElement).value).toBe('challenge')

    // Editing the draft asks the backend again so the checklist stays current.
    const calls = device.activityCalibrationChecklist.mock.calls.length
    await wrapper.get('#failure-limit').setValue('4')
    await flushPromises()
    expect(device.activityCalibrationChecklist.mock.calls.length).toBeGreaterThan(calls)
  })

  it('copies, exports and imports activity configs without replacing saved ones', async () => {
    const copy = { ...activityConfig, id: 'activity-2', name: '测试活动 副本' }
    const imported = { ...activityConfig, id: 'activity-3', name: '测试活动（导入）' }
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [activityConfig] })
    device.duplicateActivityConfig.mockResolvedValueOnce([activityConfig, copy])
    device.importActivityConfig.mockResolvedValueOnce([activityConfig, copy, imported])
    vi.mocked(save).mockResolvedValueOnce('D:\\backup\\测试活动.json')
    vi.mocked(open).mockResolvedValueOnce('D:\\backup\\测试活动.json')
    const wrapper = mount(App)
    await flushPromises()
    const button = (text: string) => wrapper.findAll('button').find((item) => item.text() === text)!

    expect(button('复制配置').attributes('disabled')).toBeDefined()
    expect(button('导出配置').attributes('disabled')).toBeDefined()
    expect(button('导入配置').attributes('disabled')).toBeUndefined()
    await wrapper.get('#activity-config').setValue('activity-1')
    await wrapper.get('#activity-config').trigger('change')
    expect(button('复制配置').attributes('disabled')).toBeUndefined()
    expect(button('导出配置').attributes('disabled')).toBeUndefined()

    await button('复制配置').trigger('click')
    await flushPromises()
    expect(device.duplicateActivityConfig).toHaveBeenCalledWith('activity-1')
    expect((wrapper.get('#activity-config').element as HTMLSelectElement).value).toBe('activity-1')
    expect(wrapper.text()).toContain('已复制活动配置“测试活动 副本”')

    await button('导出配置').trigger('click')
    await flushPromises()
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: '测试活动.json' }))
    expect(device.exportActivityConfig).toHaveBeenCalledWith('activity-1', 'D:\\backup\\测试活动.json')

    await button('导入配置').trigger('click')
    await flushPromises()
    expect(device.importActivityConfig).toHaveBeenCalledWith('D:\\backup\\测试活动.json')
    expect((wrapper.get('#activity-config').element as HTMLSelectElement).value).toBe('activity-1')
    expect(wrapper.findAll('#activity-config option').map((option) => option.text())).toContain('测试活动（导入）')
  })

  it('keeps the running selection when a config is imported during a task', async () => {
    const imported = { ...activityConfig, id: 'activity-3', name: '测试活动（导入）' }
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [activityConfig], activitySession: { ...readyState.activitySession, configId: 'activity-1', status: 'running' } })
    device.importActivityConfig.mockResolvedValueOnce([activityConfig, imported])
    vi.mocked(open).mockResolvedValueOnce('D:\\backup\\测试活动.json')
    const wrapper = mount(App)
    await flushPromises()
    const importButton = wrapper.findAll('button').find((item) => item.text() === '导入配置')!
    expect(importButton.attributes('disabled')).toBeUndefined()

    await importButton.trigger('click')
    await flushPromises()
    expect(device.importActivityConfig).toHaveBeenCalled()
    expect((wrapper.get('#activity-config').element as HTMLSelectElement).value).not.toBe('activity-3')
    expect(device.pauseActivity).not.toHaveBeenCalled()
  })

  it('calibrates a navigation page, a page jump and a page-scoped popup', async () => {
    device.calibrateActivityFeature.mockResolvedValue({ region: { left: 100, top: 50, width: 200, height: 100 }, signature: Array(48).fill(12) })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    const image = wrapper.get('img').element as HTMLImageElement
    Object.defineProperties(image, { naturalWidth: { configurable: true, value: 1000 }, naturalHeight: { configurable: true, value: 500 } })
    await wrapper.get('img').trigger('load')
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    await pointer(stage.element, 'pointerdown', 100, 50)
    await pointer(stage.element, 'pointerup', 300, 150)
    await wrapper.findAll('button').find((button) => button.text() === '新建配置')!.trigger('click')
    const button = (text: string) => wrapper.findAll('button').find((item) => item.text() === text)!

    await wrapper.get('#navigation-page-name').setValue('町中')
    await button('添加导航页面识别区域').trigger('click')
    await flushPromises()
    const townKey = wrapper.findAll('#jump-from option').find((option) => option.text() === '町中')!.attributes('value')!
    await wrapper.get('#jump-from').setValue(townKey)
    await wrapper.get('#jump-to').setValue('state:activityEntry')
    await button('设为跳转动作区域').trigger('click')
    await wrapper.get('#popup-scope').setValue(townKey)
    let finishCalibration!: () => void
    device.calibrateActivityFeature.mockImplementationOnce(() => new Promise((resolve) => {
      finishCalibration = () => resolve({ region: { left: 100, top: 50, width: 200, height: 100 }, signature: Array(48).fill(12) })
    }))
    await button('添加弹窗识别区域').trigger('click')
    await wrapper.get('#popup-name').setValue('另一条规则')
    finishCalibration()
    await flushPromises()
    expect(wrapper.get('.calibration-summary').text()).toContain('跳转：町中 → 庭院探索入口')
    await button('保存配置').trigger('click')
    await flushPromises()

    const saved = device.saveActivityConfig.mock.calls[0]![0] as ActivityConfig
    expect(saved.version).toBe(2)
    const town = saved.navigation.pages[0]!
    expect(town).toMatchObject({ name: '町中' })
    expect(town.features).toHaveLength(1)
    expect(saved.navigation.edges).toEqual([{ from: { kind: 'custom', value: town.id }, to: { kind: 'state', value: 'activityEntry' }, action: { left: 100, top: 50, width: 200, height: 100 }, clickDelay: null, pressDuration: null }])
    expect(saved.knownPopups[0]?.page).toEqual({ kind: 'custom', value: town.id })
    expect(device.tapScreen).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('removes or replaces single calibrated regions in the draft, highlights them, and saves only on request', async () => {
    const region = (left: number) => ({ left, top: 10, width: 40, height: 20 })
    const saved: ActivityConfig = {
      ...activityConfig, id: 'raid-1', name: '突破', kind: 'realmRaid',
      frame: { width: 1000, height: 500, orientation: 'landscape' },
      states: realmRaidStates.map((state) => ({ state, features: state === 'challenge' ? [{ region: region(1), signature: [1] }, { region: region(2), signature: [2] }] : [], action: null, clickDelay: null, pressDuration: null, requireStable: false })),
      realmRaid: { opponents: [{ action: region(100), availableFeatures: [{ region: region(101), signature: [3] }], detail: { features: [], action: region(102) } }], refresh: { features: [], action: null }, progressRewards: [], failureLimit: 3, pauseConditions: [] },
    }
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [saved] })
    device.saveActivityConfig.mockRejectedValueOnce({ code: 'ACTIVITY_CONFIG_INVALID', message: '第 1 个对手缺少可挑战特征', recovery: '重新添加特征后保存' })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    const image = wrapper.get('img').element as HTMLImageElement
    Object.defineProperties(image, { naturalWidth: { configurable: true, value: 1000 }, naturalHeight: { configurable: true, value: 500 } })
    await wrapper.get('img').trigger('load')
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    await wrapper.get('#activity-config').setValue('raid-1')
    await wrapper.get('#activity-config').trigger('change')
    const item = (key: string) => wrapper.get(`[data-item="${key}"]`)
    const itemButton = (key: string, text: string) => item(key).findAll('button').find((button) => button.text() === text)!

    expect(item('opponent.0.attack').text()).toContain('进攻区域 · (102, 10) 40×20')
    await itemButton('state.challenge.feature.1', '高亮').trigger('click')
    expect(wrapper.get('[data-testid="calibration-highlight"]').text()).toBe('识别区域 2')
    expect(itemButton('opponent.0.attack', '用当前选区替换').attributes('disabled')).toBeDefined()
    await pointer(stage.element, 'pointerdown', 300, 200)
    await pointer(stage.element, 'pointerup', 360, 240)
    await itemButton('opponent.0.attack', '用当前选区替换').trigger('click')
    expect(wrapper.get('[data-testid="calibration-highlight"]').text()).toBe('进攻区域')
    await itemButton('state.challenge.feature.0', '删除').trigger('click')
    expect(wrapper.find('[data-testid="calibration-highlight"]').exists()).toBe(false)
    await itemButton('opponent.0.available.0', '删除').trigger('click')
    expect(device.saveActivityConfig).not.toHaveBeenCalled()

    const save = () => wrapper.findAll('button').find((button) => button.text() === '保存配置')!.trigger('click')
    await save()
    await flushPromises()
    expect(wrapper.get('.status-bar').text()).toContain('第 1 个对手缺少可挑战特征')
    const draft = device.saveActivityConfig.mock.calls[0]![0] as ActivityConfig
    expect(draft.states.find((profile) => profile.state === 'challenge')!.features).toEqual([{ region: region(2), signature: [2] }])
    expect(draft.realmRaid!.opponents[0]).toEqual({ action: region(100), availableFeatures: [], detail: { features: [], action: { left: 300, top: 200, width: 60, height: 40 } } })

    // Choosing the saved config again discards the unsaved draft edits.
    await wrapper.get('#activity-config').trigger('change')
    expect(item('state.challenge.feature.1').text()).toContain('(2, 10) 40×20')
    expect(item('opponent.0.available.0').text()).toContain('可挑战特征 1')
    expect(item('opponent.0.attack').text()).toContain('(102, 10) 40×20')
    wrapper.unmount()
  })

  it('uses the selected config for calibration previews and the paused config for resume', async () => {
    const exploration: ActivityConfig = { ...activityConfig, id: 'exploration', kind: 'hardExploration' }
    const raid: ActivityConfig = { ...activityConfig, id: 'raid', kind: 'realmRaid' }
    device.getAppAppState.mockResolvedValueOnce({
      ...readyState, activityConfigs: [exploration, raid],
      activitySession: { ...readyState.activitySession, status: 'paused', configId: exploration.id },
    })
    const page = { kind: 'state', value: 'stageEntry' }
    device.previewActivityRecognition.mockResolvedValue({ matchedPage: page, matchedState: page.value, scores: [{ page, score: 1 }], reason: null })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('#activity-config').setValue(raid.id)
    const click = async (name: string) => {
      await wrapper.findAll('button').find((item) => item.text() === name)!.trigger('click')
      await flushPromises()
    }
    await click('预览识别评分')
    expect(device.previewActivityRecognition).toHaveBeenLastCalledWith(raid.id)
    expect(wrapper.get('.status-bar').text()).toContain('探索地图结界突破入口')
    expect(wrapper.text()).toContain('结果：探索地图结界突破入口')
    await click('重新识别')
    expect(device.previewActivityRecognition).toHaveBeenLastCalledWith(exploration.id)
    expect(wrapper.get('.status-bar').text()).toContain('探索地图第 28 章入口')
    wrapper.unmount()
  })

  it('limits an existing refresh confirmation to a raid refresh without redrawing its regions', async () => {
    const popup = { name: '刷新确认', features: [], closeAction: { left: 1, top: 1, width: 4, height: 4 }, clickDelay: null, pressDuration: null, page: null }
    const raid: ActivityConfig = { ...activityConfig, kind: 'realmRaid', knownPopups: [popup] }
    const paused = {
      ...readyState, activityConfigs: [raid],
      activitySession: { ...readyState.activitySession, status: 'paused' as const, configId: raid.id },
    }
    device.getAppAppState.mockResolvedValue(paused)
    const wrapper = mount(App)
    await flushPromises()
    const recognize = wrapper.findAll('button').find((item) => item.text() === '重新识别')!
    await recognize.trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('确认恢复')
    expect(wrapper.get('#activity-config').attributes('disabled')).toBeUndefined()
    await wrapper.get('#activity-config').setValue(raid.id)
    expect(wrapper.text()).not.toContain('确认恢复')
    await wrapper.get('#popup-name').setValue(popup.name)
    expect((wrapper.get('#popup-scope').element as HTMLSelectElement).value).toBe('')
    await wrapper.get('#popup-scope').setValue('afterRaidRefresh')
    await wrapper.get('#popup-name').setValue('公告')
    await wrapper.get('#popup-name').setValue(popup.name)
    expect((wrapper.get('#popup-scope').element as HTMLSelectElement).value).toBe('afterRaidRefresh')
    expect(wrapper.get('.calibration-summary').text()).toContain('仅点击结界刷新后')
    await wrapper.findAll('button').find((item) => item.text() === '保存配置')!.trigger('click')
    await flushPromises()
    const saved = device.saveActivityConfig.mock.calls[0]![0] as ActivityConfig
    expect(saved.knownPopups).toEqual([{ ...popup, page: { kind: 'afterRaidRefresh' } }])
    expect(popup.page).toBeNull()
    expect(device.tapScreen).not.toHaveBeenCalled()
    expect(device.resumeActivity).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('keeps a loaded popup scoped to its page when its close area is edited again', async () => {
    const scoped: ActivityConfig = {
      ...activityConfig,
      knownPopups: [{ name: '公告', features: [], closeAction: { left: 1, top: 1, width: 4, height: 4 }, clickDelay: null, pressDuration: null, page: { kind: 'state', value: 'challenge' } }],
    }
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [scoped] })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    const image = wrapper.get('img').element as HTMLImageElement
    Object.defineProperties(image, { naturalWidth: { configurable: true, value: 1000 }, naturalHeight: { configurable: true, value: 500 } })
    await wrapper.get('img').trigger('load')
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    await pointer(stage.element, 'pointerdown', 100, 50)
    await pointer(stage.element, 'pointerup', 300, 150)
    await wrapper.get('#activity-config').setValue('activity-1')
    await wrapper.get('#activity-config').trigger('change')
    await wrapper.get('#popup-name').setValue('公告')
    expect((wrapper.get('#popup-scope').element as HTMLSelectElement).value).toBe('state:challenge')
    expect(wrapper.findAll('#jump-to option').map((option) => option.attributes('value'))).not.toContain('state:battling')
    await wrapper.findAll('button').find((item) => item.text() === '设为弹窗关闭区域')!.trigger('click')
    await wrapper.findAll('button').find((item) => item.text() === '保存配置')!.trigger('click')
    await flushPromises()

    const saved = device.saveActivityConfig.mock.calls[0]![0] as ActivityConfig
    expect(saved.knownPopups[0]?.closeAction).toEqual({ left: 100, top: 50, width: 200, height: 100 })
    expect(saved.knownPopups[0]?.page).toEqual({ kind: 'state', value: 'challenge' })
    wrapper.unmount()
  })

  it('calibrates recognition and safe actions for every required page state', async () => {
    device.calibrateActivityFeature.mockResolvedValue({ region: { left: 100, top: 50, width: 200, height: 100 }, signature: Array(48).fill(12) })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    const image = wrapper.get('img').element as HTMLImageElement
    Object.defineProperties(image, { naturalWidth: { configurable: true, value: 1000 }, naturalHeight: { configurable: true, value: 500 } })
    await wrapper.get('img').trigger('load')
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    await pointer(stage.element, 'pointerdown', 100, 50)
    await pointer(stage.element, 'pointerup', 300, 150)
    await wrapper.findAll('button').find((button) => button.text() === '新建配置')!.trigger('click')

    for (const state of realmRaidStates) {
      await wrapper.get('#calibration-state').setValue(state)
      await wrapper.findAll('button').find((button) => button.text() === '添加识别区域')!.trigger('click')
      await flushPromises()
      if (state === 'challenge') {
        const addOpponent = wrapper.findAll('button').find((button) => button.text() === '添加对手区域')!
        for (let index = 0; index < 9; index += 1) {
          await addOpponent.trigger('click')
          await wrapper.findAll('button').find((button) => button.text() === '添加当前对手可挑战特征')!.trigger('click')
          await flushPromises()
        }
        await wrapper.findAll('button').find((button) => button.text() === '设为刷新区域')!.trigger('click')
        await wrapper.findAll('button').find((button) => button.text() === '添加刷新可用特征')!.trigger('click')
        await flushPromises()
        for (let index = 0; index < 3; index += 1) {
          await wrapper.findAll('button').find((button) => button.text() === '添加 3/6/9 奖励区域')!.trigger('click')
          await wrapper.findAll('button').find((button) => button.text() === '添加当前奖励可领取特征')!.trigger('click')
          await flushPromises()
        }
      } else if (state === 'opponent') {
        expect(wrapper.findAll('button').some((button) => button.text() === '设为动作区域')).toBe(false)
        for (let index = 0; index < 9; index += 1) {
          await wrapper.get('#detail-opponent').setValue(String(index))
          await wrapper.findAll('button').find((button) => button.text() === '设为该对手进攻区域')!.trigger('click')
          await wrapper.findAll('button').find((button) => button.text() === '添加该对手进攻门禁特征')!.trigger('click')
          await wrapper.findAll('button').find((button) => button.text() === '添加该对手进攻门禁特征')!.trigger('click')
          await flushPromises()
        }
      } else if (state !== 'battling') {
        await wrapper.findAll('button').find((button) => button.text() === '设为动作区域')!.trigger('click')
      }
    }
    await wrapper.findAll('button').find(button => button.text() === '添加弹窗识别区域')!.trigger('click')
    await flushPromises()
    await wrapper.findAll('button').find(button => button.text() === '设为弹窗关闭区域')!.trigger('click')
    await wrapper.findAll('button').find((button) => button.text() === '保存配置')!.trigger('click')
    await flushPromises()

    const saved = device.saveActivityConfig.mock.calls[0]![0] as ActivityConfig
    expect(saved.kind).toBe('realmRaid')
    expect(saved.states).toHaveLength(8)
    expect(saved.states.every((profile) => profile.features.length === 1)).toBe(true)
    expect(saved.states.filter((profile) => !['battling', 'challenge', 'opponent'].includes(profile.state)).every((profile) => profile.action)).toBe(true)
    expect(saved.states.find((profile) => profile.state === 'opponent')?.action).toBeNull()
    expect(saved.states.find((profile) => profile.state === 'battling')?.action).toBeNull()
    expect(saved.realmRaid?.opponents).toHaveLength(9)
    expect(saved.realmRaid?.opponents.every((opponent) => opponent.availableFeatures.length === 1)).toBe(true)
    expect(saved.realmRaid?.refresh.action).toEqual({ left: 100, top: 50, width: 200, height: 100 })
    expect(saved.realmRaid?.refresh.features).toHaveLength(1)
    expect(saved.realmRaid?.progressRewards).toHaveLength(3)
    expect(saved.realmRaid?.opponents.every((opponent) => opponent.detail?.action && opponent.detail.features.length === 2)).toBe(true)
    expect(saved.knownPopups[0]?.closeAction).toEqual({ left: 100, top: 50, width: 200, height: 100 })
    expect(saved.knownPopups[0]?.features).toHaveLength(1)
    expect(device.calibrateActivityFeature).toHaveBeenLastCalledWith({ left: 100, top: 50, width: 200, height: 100 })
    expect(device.tapScreen).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('calibrates the hard chapter 28 exploration gates, targets, markers and chest without tapping', async () => {
    device.calibrateActivityFeature.mockResolvedValue({ region: { left: 100, top: 50, width: 200, height: 100 }, signature: Array(48).fill(12) })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    const image = wrapper.get('img').element as HTMLImageElement
    Object.defineProperties(image, { naturalWidth: { configurable: true, value: 1000 }, naturalHeight: { configurable: true, value: 500 } })
    await wrapper.get('img').trigger('load')
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    await pointer(stage.element, 'pointerdown', 100, 50)
    await pointer(stage.element, 'pointerup', 300, 150)
    await wrapper.get('#activity-kind').setValue('hardExploration')
    await wrapper.findAll('button').find((button) => button.text() === '新建配置')!.trigger('click')
    const button = (text: string) => wrapper.findAll('button').find((item) => item.text() === text)!

    const explorationStates: PageState[] = ['activityEntry', 'stageEntry', 'chapterEntry', 'chapterMap', 'battleReady', 'battling', 'reward']
    // The defeat page is offered but optional; left uncalibrated it is not saved.
    expect(wrapper.findAll('#calibration-state option').map((option) => option.attributes('value'))).toEqual([...explorationStates, 'defeat'])
    expect((wrapper.get('#activity-name').element as HTMLInputElement).value).toBe('困难第 28 章')
    for (const state of explorationStates) {
      await wrapper.get('#calibration-state').setValue(state)
      await button('添加识别区域').trigger('click')
      await flushPromises()
      if (state === 'chapterMap') {
        expect(wrapper.findAll('button').some((item) => item.text() === '设为动作区域')).toBe(false)
        await button('添加普通目标区域').trigger('click')
        await button('添加当前目标识别特征').trigger('click')
        await flushPromises()
        await wrapper.get('#marker-name').setValue('首领')
        await button('添加目标标志').trigger('click')
        await flushPromises()
        await button('设为目标搜索区域').trigger('click')
        await button('添加章节结束宝箱特征').trigger('click')
        await flushPromises()
        await button('设为宝箱动作区域').trigger('click')
      } else if (state !== 'battling') {
        await button('设为动作区域').trigger('click')
      }
      if (state === 'stageEntry') {
        await button('添加第 28 章入口特征').trigger('click')
        await flushPromises()
      }
      if (state === 'chapterEntry') {
        await button('添加章节与困难门禁特征').trigger('click')
        await button('添加章节与困难门禁特征').trigger('click')
        await flushPromises()
      }
    }
    await wrapper.get('#popup-name').setValue('体力不足')
    await button('添加同名安全暂停条件').trigger('click')
    await flushPromises()
    await button('保存配置').trigger('click')
    await flushPromises()

    const saved = device.saveActivityConfig.mock.calls[0]![0] as ActivityConfig
    expect(saved.kind).toBe('hardExploration')
    expect(saved.realmRaid).toBeNull()
    expect(saved.states.map((profile) => profile.state)).toEqual(explorationStates)
    expect(saved.states.filter((profile) => !['battling', 'chapterMap'].includes(profile.state)).every((profile) => profile.action)).toBe(true)
    expect(saved.exploration?.chapterEntry).toHaveLength(1)
    expect(saved.exploration?.chapterRequirements).toHaveLength(2)
    expect(saved.exploration?.targets).toEqual([{ action: { left: 100, top: 50, width: 200, height: 100 }, features: [expect.objectContaining({ signature: Array(48).fill(12) })] }])
    expect(saved.exploration?.pauseConditions.map((condition) => condition.name)).toEqual(['体力不足'])
    const rect = { left: 100, top: 50, width: 200, height: 100 }
    expect(saved.exploration?.markers).toEqual([{ name: '首领', feature: expect.objectContaining({ signature: Array(48).fill(12) }) }])
    expect(saved.exploration?.searchArea).toEqual(rect)
    expect(saved.exploration?.chapterEnd).toEqual({ action: rect, features: [expect.objectContaining({ signature: Array(48).fill(12) })] })
    expect(saved.exploration?.failureLimit).toBe(3)
    expect(device.tapScreen).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('surfaces config validation and prevents duplicate pause or stop submissions', async () => {
    device.getAppAppState.mockResolvedValueOnce({
      ...readyState,
      activityConfigs: [activityConfig],
      activitySession: { ...readyState.activitySession, configId: 'activity-1', status: 'navigating', targetRuns: 1 },
    })
    let resolvePause!: (value: AppState['activitySession']) => void
    device.pauseActivity.mockReturnValueOnce(new Promise((resolve) => { resolvePause = resolve }))
    const wrapper = mount(App)
    await flushPromises()
    const pause = wrapper.findAll('button').find((button) => button.text() === '暂停')!
    await pause.trigger('click')
    await pause.trigger('click')
    expect(device.pauseActivity).toHaveBeenCalledOnce()
    resolvePause({ ...readyState.activitySession, configId: 'activity-1', status: 'paused', targetRuns: 1, pauseReason: { code: 'user', message: '用户暂停' } })
    await flushPromises()

    let resolveStop!: (value: AppState['activitySession']) => void
    device.stopActivity.mockReturnValueOnce(new Promise((resolve) => { resolveStop = resolve }))
    const stop = wrapper.findAll('button').find((button) => button.text() === '停止')!
    await stop.trigger('click')
    await stop.trigger('click')
    expect(device.stopActivity).toHaveBeenCalledOnce()
    resolveStop(readyState.activitySession)
    await flushPromises()

    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [activityConfig] })
    device.saveActivityConfig.mockRejectedValueOnce({ code: 'ACTIVITY_CONFIG_INVALID', message: '配置时序无效', recovery: '修正范围' })
    const editor = mount(App)
    await flushPromises()
    await editor.get('#activity-config').setValue('activity-1')
    await editor.get('#activity-config').trigger('change')
    await editor.findAll('button').find((button) => button.text() === '保存配置')!.trigger('click')
    await flushPromises()
    expect(editor.get('.status-bar').text()).toContain('配置时序无效')
    expect(editor.get('.status-bar').text()).toContain('修正范围')
  })

  it('treats a cleared number field as not filled in instead of sending an empty string', async () => {
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [activityConfig] })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('#activity-config').setValue('activity-1')
    await wrapper.get('#activity-config').trigger('change')
    const field = (label: string) => wrapper.findAll('label').find((item) => item.text() === label)!.get('input')
    const button = (text: string) => wrapper.findAll('button').find((item) => item.text() === text)!

    // A cleared required field is named before anything is sent.
    await field('全局延时上限').setValue('')
    await button('保存配置').trigger('click')
    await flushPromises()
    expect(device.saveActivityConfig).not.toHaveBeenCalled()
    expect(wrapper.get('.status-bar').text()).toContain('全局延时上限')
    await field('全局延时上限').setValue('900')

    await field('延时下限').setValue('')
    await button('保存随机点击配置').trigger('click')
    await flushPromises()
    expect(device.setClickSettings).not.toHaveBeenCalled()
    expect(wrapper.get('.status-bar').text()).toContain('延时下限')

    // Clearing an override goes back to inheriting the global timing.
    await field('动作延时下限').setValue('200')
    await field('动作延时上限').setValue('400')
    await button('应用逐动作时序覆盖').trigger('click')
    await field('动作延时下限').setValue('')
    await field('动作延时上限').setValue('')
    await button('应用逐动作时序覆盖').trigger('click')
    device.saveActivityConfig.mockResolvedValueOnce([activityConfig])
    await button('保存配置').trigger('click')
    await flushPromises()
    const saved = device.saveActivityConfig.mock.calls[0]![0] as ActivityConfig
    expect(saved.states.every((profile) => profile.clickDelay == null)).toBe(true)
    expect(saved.clickDelay).toEqual({ minimumMs: 0, maximumMs: 900 })
    wrapper.unmount()
  })

  it('keeps the configuration pause when an earlier activity poll reports ACTIVITY_NOT_RUNNING late', async () => {
    vi.useFakeTimers()
    try {
      const state = { ...readyState, activityConfigs: [activityConfig] }
      const running = { ...readyState.activitySession, configId: activityConfig.id, status: 'navigating' as const }
      device.getAppAppState.mockResolvedValueOnce(state)
      device.startActivity.mockResolvedValueOnce(running)
      let rejectPoll!: (error: unknown) => void
      device.advanceActivity.mockReturnValueOnce(new Promise((_, reject) => { rejectPoll = reject }))
      const wrapper = mount(App)
      await flushPromises()
      await wrapper.get('#activity-config').setValue(activityConfig.id)
      await wrapper.get('[data-testid="activity-start"]').trigger('click')
      await flushPromises()
      await vi.advanceTimersByTimeAsync(1200)

      const pauseReason = { code: 'safetyPause', message: '正在使用的活动配置已修改' }
      device.getAppAppState.mockResolvedValueOnce({ ...state, activitySession: { ...running, status: 'paused', pauseReason } })
      await wrapper.findAll('button').find((button) => button.text() === '保存配置')!.trigger('click')
      await flushPromises()
      expect(wrapper.text()).toContain('任务状态已暂停')
      rejectPoll({ code: 'ACTIVITY_NOT_RUNNING', message: '活动任务当前未运行' })
      await flushPromises()
      expect(wrapper.get('.status-bar').text()).toContain(pauseReason.message)
      await vi.advanceTimersByTimeAsync(2400)
      expect(device.advanceActivity).toHaveBeenCalledOnce()
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('automatically advances a running task once and stops scheduling after completion', async () => {
    vi.useFakeTimers()
    try {
      device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [activityConfig] })
      device.startActivity.mockResolvedValueOnce({ ...readyState.activitySession, configId: 'activity-1', status: 'navigating', targetRuns: 1 })
      const wrapper = mount(App)
      await flushPromises()
      await wrapper.get('#activity-config').setValue('activity-1')
      await wrapper.get('[data-testid="activity-start"]').trigger('click')
      await flushPromises()

      await vi.advanceTimersByTimeAsync(1200)
      await flushPromises()
      expect(device.advanceActivity).toHaveBeenCalledOnce()
      await vi.advanceTimersByTimeAsync(2400)
      expect(device.advanceActivity).toHaveBeenCalledOnce()
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('opens the diagnostics directory and exports only after a privacy prompt', async () => {
    vi.mocked(confirm).mockResolvedValue(true)
    vi.mocked(save).mockResolvedValue('C:\\safe\\diagnostics.jsonl')
    device.openDiagnosticsDirectory.mockResolvedValue(undefined)
    device.exportDiagnostics.mockResolvedValue(undefined)
    const wrapper = mount(App)
    await flushPromises()

    await wrapper.findAll('button').find((button) => button.text() === '打开日志目录')!.trigger('click')
    expect(device.openDiagnosticsDirectory).toHaveBeenCalledOnce()
    await wrapper.findAll('button').find((button) => button.text() === '导出诊断日志')!.trigger('click')
    await flushPromises()
    expect(confirm).toHaveBeenCalledWith(expect.stringContaining('分享前仍请检查'), { kind: 'warning' })
    expect(device.exportDiagnostics).toHaveBeenCalledWith('C:\\safe\\diagnostics.jsonl')
    expect(wrapper.get('.status-bar').text()).toContain('已导出')
  })

  it('does not open the save dialog when the privacy prompt is declined', async () => {
    vi.mocked(confirm).mockResolvedValue(false)
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.findAll('button').find((button) => button.text() === '导出诊断日志')!.trigger('click')
    await flushPromises()
    expect(confirm).toHaveBeenCalledOnce()
    expect(save).not.toHaveBeenCalled()
    expect(device.exportDiagnostics).not.toHaveBeenCalled()
  })

  it('keeps diagnostics unchanged when export is cancelled', async () => {
    vi.mocked(confirm).mockResolvedValue(true)
    vi.mocked(save).mockResolvedValue(null)
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.findAll('button').find((button) => button.text() === '导出诊断日志')!.trigger('click')
    await flushPromises()
    expect(device.exportDiagnostics).not.toHaveBeenCalled()
    expect(wrapper.get('.status-bar').text()).toContain('设备环境已就绪')
  })

  it('shows a safe fallback when the log directory is unavailable', async () => {
    device.diagnosticsStatus.mockResolvedValue(false)
    const wrapper = mount(App)
    await flushPromises()
    expect(wrapper.text()).toContain('诊断日志不可用；设备功能仍可使用')
    expect(wrapper.findAll('button').find((button) => button.text() === '导出诊断日志')!.attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-testid="capture-button"]').attributes('disabled')).toBeUndefined()
  })

  it('records other ticket counts over the full reading region only after the full reading', async () => {
    device.calibrateActivityFeature.mockResolvedValue({ region: { left: 100, top: 50, width: 200, height: 100 }, signature: Array(48).fill(12) })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    const image = wrapper.get('img').element as HTMLImageElement
    Object.defineProperties(image, { naturalWidth: { configurable: true, value: 1000 }, naturalHeight: { configurable: true, value: 500 } })
    await wrapper.get('img').trigger('load')
    const stage = wrapper.get('[data-testid="screenshot-stage"]')
    vi.spyOn(stage.element, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
    await pointer(stage.element, 'pointerdown', 100, 50)
    await pointer(stage.element, 'pointerup', 300, 150)
    await wrapper.findAll('button').find((button) => button.text() === '新建配置')!.trigger('click')
    await wrapper.get('#gauge-source').setValue('探索地图')
    const button = (text: string) => wrapper.findAll('button').find((item) => item.text() === text)!

    await button('记录其他张数读数').trigger('click')
    await flushPromises()
    expect(wrapper.get('.status-bar').text()).toContain('请先在 30/30 时记录满额读数')
    expect(device.calibrateActivityFeature).not.toHaveBeenCalled()

    await button('记录 30/30 读数').trigger('click')
    await flushPromises()
    await pointer(stage.element, 'pointerdown', 400, 300)
    await pointer(stage.element, 'pointerup', 500, 400)
    await button('记录其他张数读数').trigger('click')
    await flushPromises()
    expect(device.calibrateActivityFeature).toHaveBeenLastCalledWith({ left: 100, top: 50, width: 200, height: 100 })
    expect(wrapper.text()).toContain('其他张数 1 个')
    wrapper.unmount()
  })

  it('takes a confirming frame after an unstable first reading and drops the reading when preview starts', async () => {
    const reading = { source: '探索地图', matchesOneBelowFull: false, fullDistance: 0.01, oneBelowDistance: 0.3, referenceGap: 0.3, deviceSerial: readyState.activeDeviceSerial!, frameCapturedAt: Date.now(), expiresAt: Date.now() + 10_000 }
    device.readTicketGauge
      .mockResolvedValueOnce({ ...reading, verdict: 'unknown', reason: 'unstable', switchAllowed: false })
      .mockResolvedValueOnce({ ...reading, verdict: 'full', reason: null, switchAllowed: true })
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [activityConfig] })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('#activity-config').setValue('activity-1')
    await wrapper.get('#activity-config').trigger('change')

    await wrapper.get('[data-testid="read-tickets"]').trigger('click')
    await flushPromises()
    await new Promise((resolve) => setTimeout(resolve, 650))
    await flushPromises()
    expect(device.captureScreen).toHaveBeenCalledTimes(2)
    expect(wrapper.get('[data-testid="ticket-reading"]').text()).toContain('可切换到结界突破是')

    await wrapper.get('[data-testid="preview-button"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="ticket-reading"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('reads the ticket gauge on a second frame and marks stale evidence', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'setInterval', 'Date'] })
    try {
    vi.setSystemTime(1_000_000)
    const reading = { source: '探索地图', matchesOneBelowFull: false, fullDistance: 0.01, oneBelowDistance: 0.3, referenceGap: 0.3, deviceSerial: '127.0.0.1:16384', frameCapturedAt: 1_000_000, expiresAt: 1_010_000 }
    device.readTicketGauge
      .mockResolvedValueOnce({ ...reading, verdict: 'unknown', reason: 'awaitingConfirmation', switchAllowed: false })
      .mockResolvedValueOnce({ ...reading, verdict: 'full', reason: null, switchAllowed: true })
    device.getAppAppState.mockResolvedValueOnce({ ...readyState, activityConfigs: [activityConfig] })
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('#activity-config').setValue('activity-1')
    await wrapper.get('#activity-config').trigger('change')

    await wrapper.get('[data-testid="read-tickets"]').trigger('click')
    await flushPromises()
    await vi.advanceTimersByTimeAsync(600)
    await flushPromises()

    expect(device.captureScreen).toHaveBeenCalledTimes(2)
    expect(device.readTicketGauge).toHaveBeenCalledWith('activity-1')
    const panel = wrapper.get('[data-testid="ticket-reading"]')
    expect(panel.text()).toContain('已满（30/30）')
    expect(panel.text()).toContain('可切换到结界突破是')

    await vi.advanceTimersByTimeAsync(11_000)
    expect(panel.text()).toContain('已过期，请重新读取')
    expect(panel.text()).toContain('可切换到结界突破否')
    expect(device.tapScreen).not.toHaveBeenCalled()
    } finally {
      vi.useRealTimers()
    }
  })

  it('saves pause notification settings without echoing a stored authorization code', async () => {
    const saved: AppState = {
      ...readyState,
      notification: {
        settings: { enabled: true, smtpHost: 'smtp.example.com', smtpPort: 587, security: 'startTls', username: 'sender@example.com', recipient: 'me@example.com', delayMinutes: 5 },
        hasPassword: true,
        lastResult: null,
      },
    }
    device.setNotificationSettings.mockResolvedValue(saved)
    device.sendTestNotification.mockResolvedValue({ ...saved, notification: { ...saved.notification, lastResult: { success: true, message: '测试邮件已发送', atMs: 1 } } })
    const wrapper = mount(App)
    await flushPromises()
    const card = wrapper.get('[data-testid="notification-settings"]')
    expect(card.get('[data-testid="notification-test"]').attributes('disabled')).toBeDefined()

    await card.get('input[type="checkbox"]').setValue(true)
    await card.get('select').setValue('startTls')
    const inputs = card.findAll('input:not([type="checkbox"]):not([type="password"])')
    const field = (index: number) => inputs[index]!
    expect((field(1).element as HTMLInputElement).value).toBe('587')
    await field(0).setValue('smtp.example.com')
    await field(2).setValue(5)
    await field(3).setValue('sender@example.com')
    await field(4).setValue('me@example.com')
    await field(1).setValue('')
    await card.get('[data-testid="notification-save"]').trigger('click')
    expect(card.get('[role="alert"]').text()).toContain('SMTP 端口')
    expect(device.setNotificationSettings).not.toHaveBeenCalled()
    await field(1).setValue(587)
    await card.get('[data-testid="notification-password"]').setValue('auth-code')
    await card.get('[data-testid="notification-save"]').trigger('click')
    await flushPromises()

    expect(device.setNotificationSettings).toHaveBeenCalledWith(saved.notification.settings, 'auth-code')
    expect((card.get('[data-testid="notification-password"]').element as HTMLInputElement).value).toBe('')
    expect(card.get('[data-testid="notification-password"]').attributes('placeholder')).toContain('已保存')

    await card.get('[data-testid="notification-save"]').trigger('click')
    await flushPromises()
    expect(device.setNotificationSettings).toHaveBeenLastCalledWith(saved.notification.settings, null)

    await card.get('[data-testid="notification-test"]').trigger('click')
    await flushPromises()
    expect(device.sendTestNotification).toHaveBeenCalledOnce()
    expect(card.text()).toContain('测试邮件已发送')
  })

  it('shows a pause mail sent after the task paused, and stops checking once it resumes', async () => {
    vi.useFakeTimers()
    try {
      const notification = { ...readyState.notification, settings: { ...readyState.notification.settings, enabled: true }, hasPassword: true }
      const paused: AppState = {
        ...readyState,
        notification,
        activitySession: { ...readyState.activitySession, configId: 'activity-1', status: 'paused', pauseReason: { code: 'lowConfidence', message: 'lowConfidence' } },
      }
      device.getAppAppState.mockResolvedValue(paused)
      device.getNotificationState.mockResolvedValue({ ...notification, lastResult: { success: true, message: '暂停通知邮件已发送', atMs: 1 } })
      const wrapper = mount(App)
      await flushPromises()
      expect(wrapper.get('[data-testid="notification-settings"]').text()).not.toContain('暂停通知邮件已发送')

      await vi.advanceTimersByTimeAsync(15000)
      expect(device.getNotificationState).toHaveBeenCalledOnce()
      expect(wrapper.get('[data-testid="notification-settings"]').text()).toContain('暂停通知邮件已发送')

      device.stopActivity.mockResolvedValue({ ...paused.activitySession, status: 'idle', pauseReason: null })
      const stop = wrapper.findAll('button').find((button) => button.text() === '停止')!
      await stop.trigger('click')
      await flushPromises()
      await vi.advanceTimersByTimeAsync(30000)
      expect(device.getNotificationState).toHaveBeenCalledOnce()
    } finally {
      vi.useRealTimers()
    }
  })

  it('opens on the run view and switches views without unmounting the device screen', async () => {
    const wrapper = mount(App)
    await flushPromises()
    const tab = (label: string) => wrapper.findAll('[role="tab"]').find((item) => item.text() === label)!
    const panelOf = (selector: string) => wrapper.get(selector).element.closest('[role="tabpanel"]')!

    expect(tab('运行').attributes('aria-selected')).toBe('true')
    expect(panelOf('[data-testid="activity-start"]').getAttribute('data-state')).toBe('active')
    expect(panelOf('#calibration-state').getAttribute('data-state')).toBe('inactive')
    expect(panelOf('[data-testid="tap-button"]').getAttribute('data-state')).toBe('inactive')
    expect(panelOf('#device-select').getAttribute('data-state')).toBe('inactive')
    // Every view stays mounted; only this class hides the inactive ones.
    for (const panel of wrapper.findAll('[role="tabpanel"]')) expect(panel.classes()).toContain('data-[state=inactive]:hidden')

    await tab('设置').trigger('mousedown', { button: 0 })
    expect(tab('设置').attributes('aria-selected')).toBe('true')
    expect(panelOf('#device-select').getAttribute('data-state')).toBe('active')
    expect(panelOf('[data-testid="notification-settings"]').getAttribute('data-state')).toBe('active')
    expect(panelOf('[data-testid="activity-start"]').getAttribute('data-state')).toBe('inactive')
    const stage = wrapper.get('[data-testid="screenshot-stage"]').element
    expect((stage.closest('.screenshot-panel') as HTMLElement).style.display).toBe('none')

    await tab('调试').trigger('mousedown', { button: 0 })
    expect(panelOf('[data-testid="tap-button"]').getAttribute('data-state')).toBe('active')
    expect(wrapper.get('[data-testid="screenshot-stage"]').element).toBe(stage)
    expect((stage.closest('.screenshot-panel') as HTMLElement).style.display).toBe('')
  })

  it('shows the active device and task state in the top bar and stops the task from there', async () => {
    const battling = { ...readyState.activitySession, configId: 'activity-1', status: 'battling' as const, targetRuns: 5, completedRuns: 2 }
    device.getAppAppState.mockResolvedValue({ ...readyState, activitySession: battling })
    device.advanceActivity.mockResolvedValue(battling)
    const wrapper = mount(App)
    await flushPromises()

    expect(wrapper.get('[data-testid="top-bar-device"]').text()).toBe('MuMu安卓设备')
    expect(wrapper.get('[data-testid="top-bar-task"]').text()).toBe('战斗中 · 2 / 5')

    await wrapper.get('[data-testid="emergency-stop"]').trigger('click')
    await flushPromises()
    expect(device.stopActivity).toHaveBeenCalledOnce()
    expect(wrapper.get('[data-testid="top-bar-task"]').text()).toBe('空闲')
    expect(wrapper.get('[data-testid="emergency-stop"]').attributes('disabled')).toBeDefined()
    wrapper.unmount()
  })

  it('leads to the settings view from the top bar when no device is selected', async () => {
    device.getAppAppState.mockResolvedValue({ ...readyState, devices: [], activeDeviceSerial: null })
    const wrapper = mount(App)
    await flushPromises()

    await wrapper.get('[data-testid="top-bar-device"]').trigger('click')
    expect(wrapper.findAll('[role="tab"]').find((item) => item.text() === '设置')!.attributes('aria-selected')).toBe('true')
  })

  it('offers to cancel a pending tap next to the tap button', async () => {
    device.tapScreen.mockReturnValue(new Promise(() => {}))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-testid="capture-button"]').trigger('click')
    await flushPromises()
    Object.defineProperties(wrapper.get('img').element, { naturalWidth: { configurable: true, value: 1280 }, naturalHeight: { configurable: true, value: 720 } })
    await wrapper.get('img').trigger('load')
    await wrapper.get('#coordinate-x').setValue(640)
    await wrapper.get('#coordinate-y').setValue(360)
    await wrapper.get('[data-testid="tap-button"]').trigger('click')

    const cancel = wrapper.findAll('button').find((button) => button.text().startsWith('取消点击'))!
    expect(cancel.element.closest('[role="tabpanel"]')).toBe(wrapper.get('[data-testid="tap-button"]').element.closest('[role="tabpanel"]'))
    wrapper.unmount()
  })

  it('keeps running in the run view and configuration management in the calibration view', async () => {
    device.getAppAppState.mockResolvedValue({ ...readyState, activityConfigs: [activityConfig] })
    const wrapper = mount(App)
    await flushPromises()
    const viewOf = (element: Element) => element.closest('[role="tabpanel"]')
    const button = (label: string) => wrapper.findAll('button').find((item) => item.text() === label)!
    const runView = viewOf(wrapper.get('[data-testid="activity-start"]').element)
    const calibrationView = viewOf(wrapper.get('#calibration-state').element)

    expect(viewOf(wrapper.get('[data-testid="read-tickets"]').element)).toBe(runView)
    expect(viewOf(wrapper.get('#activity-config').element)).toBe(runView)
    for (const label of ['预览识别评分', '删除配置', '复制配置', '导出配置', '导入配置']) expect(viewOf(button(label).element)).toBe(calibrationView)
    expect(viewOf(wrapper.get('#gauge-source').element)).toBe(calibrationView)

    await wrapper.get('#calibration-config').setValue('activity-1')
    await flushPromises()
    expect((wrapper.get('#activity-config').element as HTMLSelectElement).value).toBe('activity-1')
    expect((wrapper.get('#activity-name').element as HTMLInputElement).value).toBe('测试活动')
    expect(wrapper.get('[data-testid="read-tickets"]').attributes('disabled')).toBeUndefined()
  })

  it('loads the configuration chosen in the run view on a single change event', async () => {
    const other = { ...activityConfig, id: 'activity-2', name: '另一个活动' }
    device.getAppAppState.mockResolvedValue({ ...readyState, activityConfigs: [activityConfig, other] })
    const wrapper = mount(App)
    await flushPromises()

    // One change event only: the handler must already see the new selection.
    await wrapper.get('#activity-config').setValue('activity-2')
    await flushPromises()
    expect((wrapper.get('#calibration-config').element as HTMLSelectElement).value).toBe('activity-2')
    expect((wrapper.get('#activity-name').element as HTMLInputElement).value).toBe('另一个活动')
  })
})
