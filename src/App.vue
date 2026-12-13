<script setup lang="ts">
import {
  Camera,
  CheckCircle2,
  CircleAlert,
  FolderOpen,
  MonitorSmartphone,
  MousePointerClick,
  PlugZap,
  RefreshCw,
  Video,
  Square,
  Move,
} from '@lucide/vue'
import { confirm, open, save } from '@tauri-apps/plugin-dialog'
import { computed, onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from 'vue'

import { pageCalibrationHint, ticketGaugeHint } from './lib/calibration-hints'
import { calibrationGroups, formatRect, type CalibrationItem } from './lib/calibration-items'
import { calculateContainedImageRect, mapClientPointToImage } from './lib/coordinates'
import {
  captureScreen,
  connectDevice,
  getAppAppState,
  getNotificationState,
  getPreviewFault,
  refreshDevices,
  selectDevice,
  setAdbPath,
  startPreview,
  stopPreview,
  tapScreen,
  cancelPendingClick,
  activityCalibrationChecklist,
  advanceActivity,
  calibrateActivityFeature,
  pauseActivity,
  previewActivityRecognition,
  readTicketGauge,
  resumeActivity,
  saveActivityConfig,
  startActivity,
  startFarmingLoop,
  stopActivity,
  setClickSettings,
  setNotificationSettings,
  sendTestNotification,
  deleteActivityConfig,
  duplicateActivityConfig,
  exportActivityConfig,
  importActivityConfig,
  diagnosticsStatus,
  openDiagnosticsDirectory,
  exportDiagnostics,
  reportPreviewError,
  type PreviewEnd,
} from './lib/device'
import { H264CanvasDecoder } from './lib/h264'
import NotificationSettingsCard from './components/NotificationSettings.vue'
import type { ActivityConfig, ActivityKind, ChecklistGroup, ChecklistItem, ActivityRect, AdbSource, AppError, AppState, ClickTarget, DeviceStatus, FrameSummary, NotificationSettings, PageRef, PageState, PopupScope, PreviewFault, RecognitionResult, TaskStatus, TicketGaugeReading, TicketGaugeSource, TicketUnknownReason } from './types/device'

type Operation = 'initialize' | 'adb' | 'devices' | 'connect' | 'capture' | 'preview' | 'tap' | 'activity'
type StatusTone = 'neutral' | 'success' | 'error'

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
const diagnosticsBusy = ref(false)
const screenshotUrl = shallowRef<string | null>(null)
const screenshotStage = ref<HTMLElement | null>(null)
const previewCanvas = ref<HTMLCanvasElement | null>(null)
const imageSize = reactive({ width: 0, height: 0 })
const stageSize = reactive({ width: 0, height: 0 })
const selectedPoint = reactive<{ x: number | null; y: number | null }>({
  x: null,
  y: null,
})
const selectedTarget = ref<ClickTarget | null>(null)
type ResizeHandle = 'n' | 'ne' | 'e' | 'se' | 's' | 'sw' | 'w' | 'nw'
const resizeHandles: ResizeHandle[] = ['n', 'ne', 'e', 'se', 's', 'sw', 'w', 'nw']
const selectionMode = ref<'point' | 'rect'>('point')
let edit: { pointerId: number; start: { x: number; y: number }; original: Extract<ClickTarget, { kind: 'rect' }> | null; handle: ResizeHandle | 'move' | 'create'; clientStart: { x: number; y: number } } | null = null
let suppressStageClick = false
const endpointHost = ref('127.0.0.1')
const endpointPort = ref('')
const status = reactive<{ tone: StatusTone; message: string; recovery: string | null }>({
  tone: 'neutral',
  message: '正在初始化设备环境…',
  recovery: null,
})
let stageResizeObserver: ResizeObserver | null = null
let previewDecoder: H264CanvasDecoder | null = null
let previewFault: PreviewFault | null = null
const previewAverageFps = ref<number | null>(null)
const previewFrameCount = ref(0)
let previewFailurePending = false
// Frame events can still be queued after a stop; only the session being started or shown may set the surface.
let previewSessionOpen = false
let activityTimer: number | null = null
let tapCountdownTimer: number | null = null
const tapCountdown = ref(0)
const activityName = ref('结界突破')
const newConfigKind = ref<'realmRaid' | 'hardExploration'>('realmRaid')
const popupName = ref('悬赏邀请')
const markerName = ref('普通目标')
const newPopupScopeKey = shallowRef('')
const navigationPageName = ref('町中')
const jumpFromKey = ref('')
const jumpToKey = ref('')
const selectedConfigId = ref('')
const selectedCalibrationState = ref<PageState>('activityEntry')
const detailOpponentIndex = ref(0)
const targetRuns = ref(1)
const resumePreview = ref<RecognitionResult | null>(null)
const recognitionPreview = ref<RecognitionResult | null>(null)
const explorationPreview = computed(() => recognitionPreview.value?.explorationPreview)
const overrideDelayMinimum = ref<number | null>(null)
const overrideDelayMaximum = ref<number | null>(null)
const overridePressMinimum = ref<number | null>(null)
const overridePressMaximum = ref<number | null>(null)
const draftConfig = ref<ActivityConfig | null>(null)
watch(() => [draftConfig.value?.id, draftConfig.value?.realmRaid?.opponents.length ?? 0] as const, ([, count], previous) => {
  if (draftConfig.value?.id !== previous?.[0] || detailOpponentIndex.value >= count) detailOpponentIndex.value = 0
})
// Same rules as the save check: the backend derives the checklist from the draft.
const checklist = ref<ChecklistItem[]>([])
let checklistRequest = 0
watch(draftConfig, (draft) => {
  const request = ++checklistRequest
  if (!draft) { checklist.value = []; return }
  activityCalibrationChecklist(draft).then(
    (items) => { if (request === checklistRequest) checklist.value = items },
    () => { if (request === checklistRequest) checklist.value = [] },
  )
}, { deep: true, immediate: true })
const checklistGroupLabels: Record<ChecklistGroup, string> = { required: '必需（保存前完成）', optional: '可选', farmingLoop: '绘卷循环需要（不影响保存）' }
const checklistGroups = computed(() => (Object.keys(checklistGroupLabels) as ChecklistGroup[])
  .map((key) => ({ key, label: checklistGroupLabels[key], items: checklist.value.filter((item) => item.group === key) }))
  .filter((group) => group.items.length))
const checklistProgress = computed(() => {
  const required = checklist.value.filter((item) => item.group === 'required')
  return `${required.filter((item) => item.status === 'done').length} / ${required.length} 项必需已完成`
})
// Required and started optional items block saving, so they come before farming-loop items.
// Items without a page (the ticket gauge) are calibrated in their own card and cannot be jumped to.
const nextChecklistItem = computed(() => {
  const missing = checklist.value.filter((item) => item.status === 'missing' && item.page)
  return missing.find((item) => item.group !== 'farmingLoop') ?? missing[0] ?? null
})
function checklistStatusText(item: ChecklistItem): string {
  if (item.status === 'missing') return `缺 ${item.missing.join('、')}`
  if (item.status === 'notSet') return `可选 · ${item.note ?? ''}`
  return item.group === 'required' ? '已完成' : '已设置'
}
function isCurrentChecklistItem(item: ChecklistItem): boolean {
  return item.page === selectedCalibrationState.value && (item.opponent === null || item.opponent === detailOpponentIndex.value)
}
function selectChecklistItem(item: ChecklistItem) {
  if (!item.page || !calibrationStates.value.includes(item.page)) return
  const opponents = draftConfig.value?.realmRaid?.opponents.length ?? 0
  // An opponent that is not on the grid yet is added on the grid page first.
  if (item.opponent !== null && item.opponent >= opponents) { selectedCalibrationState.value = 'challenge'; return }
  selectedCalibrationState.value = item.page
  if (item.opponent !== null) detailOpponentIndex.value = item.opponent
}
const gaugeSourceName = ref('探索地图')
const ticketReading = ref<TicketGaugeReading | null>(null)
const nowMs = ref(Date.now())
let clockTimer: number | null = null
const ticketReasonLabels: Record<TicketUnknownReason, string> = {
  frameMismatch: '截图尺寸或方向与配置不符',
  pageUnknown: '当前页面不是已校准的来源页面',
  pageAmbiguous: '多个来源页面同时匹配',
  notCalibrated: '该来源页面缺少满额或满额前一张读数',
  occluded: '券数显示被遮挡',
  lowConfidence: '读数置信度不足',
  unstable: '连续两帧读数不一致（可能在播放动画）',
  awaitingConfirmation: '只读到一帧，等待第二帧确认',
}
const ticketVerdictText = computed(() => {
  const reading = ticketReading.value
  if (!reading) return ''
  if (reading.verdict === 'full') return '已满（30/30）'
  if (reading.verdict === 'notFull') return reading.matchesOneBelowFull ? '未满（与 29/30 读数一致）' : '未满'
  return `无法确定：${reading.reason ? ticketReasonLabels[reading.reason] : '未知原因'}`
})
const ticketReadingExpired = computed(() => {
  const reading = ticketReading.value
  return !reading || nowMs.value > reading.expiresAt || reading.deviceSerial !== appState.value.activeDeviceSerial
})
const ticketSwitchAllowed = computed(() => Boolean(ticketReading.value?.switchAllowed) && !ticketReadingExpired.value)
const pageLabels: Record<PageState, string> = {
  activityEntry: '庭院探索入口',
  stageEntry: '探索地图结界突破入口',
  challenge: '结界突破九宫格',
  opponent: '对手详情',
  battleReady: '战斗准备',
  battling: '战斗中',
  reward: '胜利奖励',
  defeat: '失败结算',
  returnChallenge: '返回挑战页',
  chapterEntry: '困难第 28 章弹窗',
  chapterMap: '章节内地图',
}
const realmRaidStates: PageState[] = ['activityEntry', 'stageEntry', 'challenge', 'opponent', 'battleReady', 'battling', 'reward', 'defeat']
const genericStates: PageState[] = ['activityEntry', 'stageEntry', 'challenge', 'battling', 'reward', 'returnChallenge']
const explorationStates: PageState[] = ['activityEntry', 'stageEntry', 'chapterEntry', 'chapterMap', 'battleReady', 'battling', 'reward', 'defeat']
const draftKind = computed(() => draftConfig.value?.kind ?? newConfigKind.value)
const calibrationStates = computed(() => ({ generic: genericStates, realmRaid: realmRaidStates, hardExploration: explorationStates })[draftKind.value])
const labelsFor = (kind: ActivityKind | undefined): Record<PageState, string> => kind === 'hardExploration' ? { ...pageLabels, stageEntry: '探索地图第 28 章入口' } : pageLabels
const currentPageLabels = computed(() => labelsFor(draftKind.value))
const currentPageHint = computed(() => pageCalibrationHint(draftKind.value, selectedCalibrationState.value))
const pageRefKey = (page: PageRef) => `${page.kind}:${page.value}`
// Every calibrated page of the draft: flow page states first, then navigation-only pages.
const pageOptions = computed(() => {
  const draft = draftConfig.value
  if (!draft) return []
  const pages: PageRef[] = [
    ...draft.states.map((profile): PageRef => ({ kind: 'state', value: profile.state })),
    ...draft.navigation.pages.map((page): PageRef => ({ kind: 'custom', value: page.id })),
  ]
  return pages.map((page) => ({ key: pageRefKey(page), page, label: pageRefLabel(page, draft) }))
})
const selectedConfig = computed(() => appState.value.activityConfigs.find((item) => item.id === selectedConfigId.value) ?? null)
const sessionConfig = computed(() => appState.value.activityConfigs.find((item) => item.id === (appState.value.activitySession.configId || selectedConfigId.value)) ?? null)
function pageRefLabel(page: PageRef | null | undefined, config: ActivityConfig | null = sessionConfig.value): string {
  if (!page) return '—'
  if (page.kind === 'state') return labelsFor(config?.kind)[page.value]
  return config?.navigation.pages.find((item) => item.id === page.value)?.name ?? page.value
}
// Jumps never start at or lead to battle and settlement pages.
const jumpOptions = computed(() => pageOptions.value.filter((option) => option.page.kind === 'custom' || !['battling', 'reward', 'defeat'].includes(option.page.value)))
// Existing rules edit the draft directly. A new rule has no owner until its first region is set.
const editingPopup = computed(() => draftConfig.value?.knownPopups.find((item) => item.name === popupName.value.trim()))
const refreshScopeLabel = '仅点击结界刷新后'
watch([popupName, draftConfig], () => { newPopupScopeKey.value = '' })
function popupScopeFromKey(key: string): PopupScope | null {
  return key === 'afterRaidRefresh' ? { kind: 'afterRaidRefresh' } : pageFromKey(key)
}
function popupScopeLabel(scope: PopupScope | null, config: ActivityConfig): string {
  if (!scope) return '全局'
  return scope.kind === 'afterRaidRefresh' ? refreshScopeLabel : pageRefLabel(scope, config)
}
const popupScopeKey = computed({
  get() {
    const popup = editingPopup.value
    if (!popup) return newPopupScopeKey.value
    if (!popup.page) return ''
    return popup.page.kind === 'afterRaidRefresh' ? popup.page.kind : pageRefKey(popup.page)
  },
  set(key: string) {
    if (editingPopup.value) editingPopup.value.page = popupScopeFromKey(key)
    else newPopupScopeKey.value = key
  },
})
function pageFromKey(key: string): PageRef | null {
  return pageOptions.value.find((option) => option.key === key)?.page ?? null
}
// Hard exploration spends no raid tickets, so its run budget is larger than realm raid's 30.
const maxTargetRuns = computed(() => selectedConfig.value?.kind === 'hardExploration' ? 200 : 30)
const loopExplorationConfigId = ref('')
const loopRaidConfigId = ref('')
const loopExplorationRuns = ref(30)
const loopRaidRunsPerRound = ref(30)
const loopMaxMinutes = ref(120)
const loopSettingsLocked = computed(() => appState.value.activitySession.status !== 'idle' || Boolean(busy.value))
const loopExplorationConfigs = computed(() => appState.value.activityConfigs.filter((item) => item.kind === 'hardExploration'))
const loopRaidConfigs = computed(() => appState.value.activityConfigs.filter((item) => item.kind === 'realmRaid'))
const loopBudgetError = computed(() => {
  const inRange = (value: number, maximum: number) => Number.isInteger(value) && value >= 1 && value <= maximum
  return inRange(Number(loopExplorationRuns.value), 200) && inRange(Number(loopRaidRunsPerRound.value), 30) && inRange(Number(loopMaxMinutes.value), 600)
    ? null
    : '探索次数须为 1–200，每轮突破次数须为 1–30，总时长须为 1–600 分钟的整数。'
})
const farmingLoop = computed(() => appState.value.activitySession.farmingLoop ?? null)
const loopTicketText = computed(() => {
  const verdict = farmingLoop.value?.ticketVerdict
  if (verdict === 'full') return '已满'
  if (verdict === 'notFull') return '未满'
  return verdict === 'unknown' ? '确认中或无法确定' : '—'
})
const loopTotals = computed(() => {
  const loop = farmingLoop.value
  if (!loop) return null
  const current = appState.value.activitySession.completedRuns
  return {
    exploration: loop.explorationRuns + (loop.phase === 'exploration' ? current : 0),
    raid: loop.raidRuns + (loop.phase === 'realmRaid' ? current : 0),
  }
})
const targetRunsError = computed(() => {
  const value = Number(targetRuns.value)
  return Number.isInteger(value) && value >= 1 && value <= maxTargetRuns.value ? null : `请输入 1 到 ${maxTargetRuns.value} 的整数。`
})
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
const taskStatusLabels: Record<TaskStatus, string> = {
  idle: '空闲',
  navigating: '导航中',
  ready: '准备',
  starting: '启动中',
  battling: '战斗中',
  rewarding: '领取奖励',
  paused: '已暂停',
  completed: '已完成',
  failed: '失败',
}

const onlineDevices = computed(() =>
  appState.value.devices.filter((device) => device.status === 'online'),
)
const canCapture = computed(
  () => Boolean(appState.value.selectedAdb && appState.value.activeDeviceSerial) && !appState.value.previewDeviceSerial && !busy.value,
)
const hasVisualFrame = computed(() => Boolean(screenshotUrl.value || appState.value.previewDeviceSerial))
const hasSelectedPoint = computed(
  () =>
    Boolean(hasVisualFrame.value && appState.value.activeDeviceSerial) &&
    imageSize.width > 0 &&
    Number.isInteger(selectedPoint.x) &&
    Number.isInteger(selectedPoint.y) &&
    Number(selectedPoint.x) >= 0 &&
    Number(selectedPoint.y) >= 0 &&
    Number(selectedPoint.x) < imageSize.width &&
    Number(selectedPoint.y) < imageSize.height,
)
const canTap = computed(() => Boolean((hasSelectedPoint.value || selectedTarget.value?.kind === 'rect') && !busy.value))
const markerStyle = computed(() => {
  if (!hasSelectedPoint.value || stageSize.width <= 0 || stageSize.height <= 0) {
    return { display: 'none' }
  }
  const fitted = calculateContainedImageRect(
    { left: 0, top: 0, width: stageSize.width, height: stageSize.height },
    imageSize,
  )
  const xRatio = imageSize.width <= 1 ? 0 : Number(selectedPoint.x) / (imageSize.width - 1)
  const yRatio = imageSize.height <= 1 ? 0 : Number(selectedPoint.y) / (imageSize.height - 1)
  return {
    left: `${fitted.left + fitted.width * xRatio}px`,
    top: `${fitted.top + fitted.height * yRatio}px`,
  }
})
const selectionStyle = computed(() => {
  if (selectedTarget.value?.kind !== 'rect' || !stageSize.width || !stageSize.height) return { display: 'none' }
  const fitted = calculateContainedImageRect({ left: 0, top: 0, width: stageSize.width, height: stageSize.height }, imageSize)
  const target = selectedTarget.value
  return { left: `${fitted.left + target.left / imageSize.width * fitted.width}px`, top: `${fitted.top + target.top / imageSize.height * fitted.height}px`, width: `${target.width / imageSize.width * fitted.width}px`, height: `${target.height / imageSize.height * fitted.height}px` }
})

// Calibrated regions of the draft, listed so a wrong or outdated one can be removed or replaced alone.
const editableGroups = computed(() => draftConfig.value ? calibrationGroups(draftConfig.value, currentPageLabels.value, (page) => pageRefLabel(page, draftConfig.value)) : [])
const highlightedItemKey = ref<string | null>(null)
const highlightedItem = computed(() => editableGroups.value.flatMap((group) => group.items).find((item) => item.key === highlightedItemKey.value) ?? null)
watch(() => draftConfig.value?.id, () => { highlightedItemKey.value = null })
const highlightStyle = computed(() => {
  const region = highlightedItem.value?.region
  if (!region || !imageSize.width || !imageSize.height || !stageSize.width || !stageSize.height) return { display: 'none' }
  const fitted = calculateContainedImageRect({ left: 0, top: 0, width: stageSize.width, height: stageSize.height }, imageSize)
  return { left: `${fitted.left + region.left / imageSize.width * fitted.width}px`, top: `${fitted.top + region.top / imageSize.height * fitted.height}px`, width: `${region.width / imageSize.width * fitted.width}px`, height: `${region.height / imageSize.height * fitted.height}px` }
})

const selectionControlsStyle = computed(() => {
  if (selectedTarget.value?.kind !== 'rect' || !stageSize.width || !stageSize.height) return { display: 'none' }
  const fitted = calculateContainedImageRect({ left: 0, top: 0, width: stageSize.width, height: stageSize.height }, imageSize)
  const target = selectedTarget.value
  const width = Math.min(stageSize.width, Math.max(96, target.width / imageSize.width * fitted.width))
  const height = Math.min(stageSize.height, Math.max(96, target.height / imageSize.height * fitted.height))
  const left = Math.max(0, Math.min(stageSize.width - width, fitted.left + (target.left + target.width / 2) / imageSize.width * fitted.width - width / 2))
  const top = Math.max(0, Math.min(stageSize.height - height, fitted.top + (target.top + target.height / 2) / imageSize.height * fitted.height - height / 2))
  return { left: `${left}px`, top: `${top}px`, width: `${width}px`, height: `${height}px` }
})

function setStatus(tone: StatusTone, message: string, recovery: string | null = null) {
  status.tone = tone
  status.message = message
  status.recovery = recovery
}

function normalizeError(error: unknown): AppError {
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

function clearScreenshot() {
  endSelectionEdit()
  resumePreview.value = null
  recognitionPreview.value = null
  if (screenshotUrl.value) {
    URL.revokeObjectURL(screenshotUrl.value)
  }
  screenshotUrl.value = null
  imageSize.width = 0
  imageSize.height = 0
  selectedPoint.x = null
  selectedPoint.y = null
  selectedTarget.value = null
}

function ensureDraft(): ActivityConfig | null {
  if (draftConfig.value) return draftConfig.value
  if (!imageSize.width || !imageSize.height) return null
  const exploration = newConfigKind.value === 'hardExploration'
  draftConfig.value = {
    version: 2, id: window.crypto.randomUUID(), name: activityName.value, kind: newConfigKind.value,
    frame: { width: imageSize.width, height: imageSize.height, orientation: imageSize.width >= imageSize.height ? 'landscape' : 'portrait' },
    states: (exploration ? explorationStates : realmRaidStates).map((state) => ({ state, features: [], action: null, clickDelay: null, pressDuration: null, requireStable: false })),
    knownPopups: [], matching: { threshold: 0.9, minimumMargin: 0.08 },
    clickDelay: { minimumMs: 300, maximumMs: 900 }, pressDuration: { minimumMs: 45, maximumMs: 120 },
    realmRaid: exploration ? null : {
      opponents: [],
      refresh: { features: [], action: null },
      progressRewards: [],
      failureLimit: 3,
      pauseConditions: [],
    },
    exploration: exploration ? { chapterEntry: [], chapterRequirements: [], targets: [], pauseConditions: [], markers: [], searchArea: null, chapterEnd: null, failureLimit: 3 } : null,
    ticketGauge: null,
    navigation: { pages: [], edges: [] },
  }
  return draftConfig.value
}

function selectedRect() {
  return selectedTarget.value?.kind === 'rect' ? { left: selectedTarget.value.left, top: selectedTarget.value.top, width: selectedTarget.value.width, height: selectedTarget.value.height } : null
}

function createRectFromPoint() {
  endSelectionEdit()
  if (!imageSize.width || !imageSize.height) return
  const x = Math.max(0, Math.min(imageSize.width - 1, Number.isInteger(selectedPoint.x) ? Number(selectedPoint.x) : 0))
  const y = Math.max(0, Math.min(imageSize.height - 1, Number.isInteger(selectedPoint.y) ? Number(selectedPoint.y) : 0))
  selectedTarget.value = { kind: 'rect', left: x, top: y, width: Math.min(40, imageSize.width - x), height: Math.min(40, imageSize.height - y) }
  selectedPoint.x = null; selectedPoint.y = null
}

function normalizeKeyboardRect() {
  endSelectionEdit()
  const target = selectedTarget.value
  if (target?.kind !== 'rect') return
  target.left = Math.max(0, Math.min(Math.trunc(Number(target.left) || 0), imageSize.width - 1))
  target.top = Math.max(0, Math.min(Math.trunc(Number(target.top) || 0), imageSize.height - 1))
  target.width = Math.max(1, Math.min(Math.trunc(Number(target.width) || 1), imageSize.width - target.left))
  target.height = Math.max(1, Math.min(Math.trunc(Number(target.height) || 1), imageSize.height - target.top))
}

function addCalibrationFeature() {
  const rect = selectedRect(); const draft = ensureDraft()
  if (!rect || !draft) { setStatus('error', '请先在当前截图上框选识别区域。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    draft.states.find((item) => item.state === selectedCalibrationState.value)?.features.push(feature)
    setStatus('success', `已为${currentPageLabels.value[selectedCalibrationState.value]}添加不可逆视觉特征。`)
  })
}

function setCalibrationAction() {
  const rect = selectedRect(); const draft = ensureDraft()
  if (!rect || !draft) { setStatus('error', '请先框选安全动作区域。'); return }
  const profile = draft.states.find((item) => item.state === selectedCalibrationState.value)
  if (profile) profile.action = rect
  setStatus('success', `已设置${currentPageLabels.value[selectedCalibrationState.value]}动作区域。`)
}

function addRealmRaidOpponentAction() {
  const rect = selectedRect(); const draft = ensureDraft()
  if (!rect || draft?.kind !== 'realmRaid' || !draft.realmRaid) { setStatus('error', '请先框选九宫格中的对手区域。'); return }
  if (draft.realmRaid.opponents.length >= 9) { setStatus('error', '九个对手区域已经全部设置。'); return }
  draft.realmRaid.opponents.push({ action: rect, availableFeatures: [] })
  setStatus('success', `已添加第 ${draft.realmRaid.opponents.length} 个对手区域；请继续添加它的可挑战特征。`)
}

function setRealmRaidRefreshAction() {
  const rect = selectedRect(); const draft = ensureDraft()
  if (!rect || draft?.kind !== 'realmRaid' || !draft.realmRaid) { setStatus('error', '请先框选刷新按钮。'); return }
  draft.realmRaid.refresh.action = rect
  setStatus('success', '已设置九宫格刷新区域。')
}

function addOpponentAvailabilityFeature() {
  const rect = selectedRect(); const draft = ensureDraft(); const opponents = draft?.realmRaid?.opponents
  if (!rect || draft?.kind !== 'realmRaid' || !opponents?.length) { setStatus('error', '请先添加一个对手区域，再框选其可挑战标志。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    opponents[opponents.length - 1]!.availableFeatures.push(feature)
    setStatus('success', `已为第 ${opponents.length} 个对手添加可挑战特征。`)
  })
}

function addRefreshAvailabilityFeature() {
  const rect = selectedRect(); const draft = ensureDraft()
  if (!rect || draft?.kind !== 'realmRaid' || !draft.realmRaid) { setStatus('error', '请在刷新可用时框选稳定标志。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    draft.realmRaid!.refresh.features.push(feature)
    setStatus('success', '已添加刷新可用特征。')
  })
}

function addProgressRewardAction() {
  const rect = selectedRect(); const draft = ensureDraft(); const rewards = draft?.realmRaid?.progressRewards
  if (!rect || draft?.kind !== 'realmRaid' || !rewards) { setStatus('error', '请先框选进度奖励区域。'); return }
  if (rewards.length >= 3) { setStatus('error', '3/6/9 三个奖励区域已经全部设置。'); return }
  rewards.push({ action: rect, features: [] })
  setStatus('success', `已添加第 ${rewards.length} 个进度奖励；请继续添加其可领取特征。`)
}

function addProgressRewardFeature() {
  const rect = selectedRect(); const draft = ensureDraft(); const rewards = draft?.realmRaid?.progressRewards
  if (!rect || draft?.kind !== 'realmRaid' || !rewards?.length) { setStatus('error', '请先添加一个进度奖励区域。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    rewards[rewards.length - 1]!.features.push(feature)
    setStatus('success', `已为第 ${rewards.length} 个进度奖励添加可领取特征。`)
  })
}

function detailOpponent() {
  const draft = ensureDraft()
  const opponent = draft?.kind === 'realmRaid' ? draft.realmRaid?.opponents[detailOpponentIndex.value] : undefined
  if (!opponent) return null
  opponent.detail ??= { features: [], action: null }
  return opponent.detail
}

function setOpponentAttackAction() {
  const rect = selectedRect(); const detail = rect ? detailOpponent() : null
  if (!rect || !detail) { setStatus('error', '请先在九宫格添加对手区域，再在该对手的详情面板框选进攻按钮。'); return }
  detail.action = rect
  setStatus('success', `已设置第 ${detailOpponentIndex.value + 1} 个对手的进攻区域。`)
}

function addAttackRequirement() {
  const rect = selectedRect(); const detail = rect ? detailOpponent() : null
  if (!rect || !detail) { setStatus('error', '请先在九宫格添加对手区域，再在该对手的详情面板框选进攻门禁特征。'); return }
  const index = detailOpponentIndex.value
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    detail.features.push(feature)
    setStatus('success', `已为第 ${index + 1} 个对手添加第 ${detail.features.length} 项进攻门禁特征。`)
  })
}

function addExplorationChapterEntryFeature() {
  const rect = selectedRect(); const exploration = ensureDraft()?.exploration
  if (!rect || !exploration) { setStatus('error', '请在探索地图上框选“第二十八章”入口。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    exploration.chapterEntry.push(feature)
    setStatus('success', '已添加第 28 章入口特征。')
  })
}

function addExplorationChapterRequirement() {
  const rect = selectedRect(); const exploration = ensureDraft()?.exploration
  if (!rect || !exploration) { setStatus('error', '请在困难第 28 章弹窗上框选章节名或“困难”选中标志。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    exploration.chapterRequirements.push(feature)
    setStatus('success', `已添加第 ${exploration.chapterRequirements.length} 项章节门禁特征。`)
  })
}

function addExplorationTarget() {
  const rect = selectedRect(); const exploration = ensureDraft()?.exploration
  if (!rect || !exploration) { setStatus('error', '请先框选普通目标的点击区域。'); return }
  if (exploration.targets.length >= 6) { setStatus('error', '最多设置 6 个普通目标区域。'); return }
  exploration.targets.push({ action: rect, features: [] })
  setStatus('success', `已添加第 ${exploration.targets.length} 个普通目标区域；请继续添加它的目标标志特征。`)
}

function addExplorationTargetFeature() {
  const rect = selectedRect(); const targets = ensureDraft()?.exploration?.targets
  if (!rect || !targets?.length) { setStatus('error', '请先添加一个普通目标区域，再框选其交叉刀剑标志。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    targets[targets.length - 1]!.features.push(feature)
    setStatus('success', `已为第 ${targets.length} 个普通目标添加识别特征。`)
  })
}

function addExplorationMarker() {
  const rect = selectedRect(); const exploration = ensureDraft()?.exploration; const name = markerName.value.trim()
  if (!rect || !exploration || !name) { setStatus('error', '请输入目标标志名称，并紧贴目标头顶标志框选。'); return }
  if (exploration.markers.length >= 6) { setStatus('error', '最多设置 6 个目标标志。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    exploration.markers.push({ name, feature })
    setStatus('success', `已添加目标标志“${name}”（优先级 ${exploration.markers.length}）；它会在搜索区域内任意位置查找。`)
  })
}

function setExplorationSearchArea() {
  const rect = selectedRect(); const exploration = ensureDraft()?.exploration
  if (!rect || !exploration) { setStatus('error', '请框选章节内地图上目标可能出现的范围。'); return }
  exploration.searchArea = rect
  setStatus('success', '已设置目标搜索区域。')
}

function addChapterEndFeature() {
  const rect = selectedRect(); const exploration = ensureDraft()?.exploration
  if (!rect || !exploration) { setStatus('error', '请在章节结束宝箱出现时框选它。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    exploration.chapterEnd ??= { features: [], action: null }
    exploration.chapterEnd.features.push(feature)
    setStatus('success', '已添加章节结束宝箱识别特征。')
  })
}

function setChapterEndAction() {
  const rect = selectedRect(); const exploration = ensureDraft()?.exploration
  if (!rect || !exploration) { setStatus('error', '请框选章节结束宝箱的点击区域。'); return }
  exploration.chapterEnd ??= { features: [], action: null }
  exploration.chapterEnd.action = rect
  setStatus('success', '已设置章节结束宝箱动作区域。')
}

function addPauseCondition() {
  const rect = selectedRect(); const draft = ensureDraft(); const name = popupName.value.trim()
  const conditions = draft?.realmRaid?.pauseConditions ?? draft?.exploration?.pauseConditions
  if (!rect || !conditions || !name) { setStatus('error', '请输入暂停条件名称并框选稳定特征。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    let condition = conditions.find((item) => item.name === name)
    if (!condition) { condition = { name, features: [] }; conditions.push(condition) }
    condition.features.push(feature)
    setStatus('success', `已添加“${name}”安全暂停条件。`)
  })
}

function ensurePopup(draft: ActivityConfig, name: string, rect: ActivityRect, page: PopupScope | null) {
  const existing = draft.knownPopups.find((item) => item.name === name)
  if (existing) return existing
  const popup: ActivityConfig['knownPopups'][number] = {
    name, features: [], closeAction: rect, clickDelay: null, pressDuration: null, page,
  }
  draft.knownPopups.push(popup)
  return popup
}

function addPopupFeature() {
  const rect = selectedRect(); const draft = ensureDraft(); const name = popupName.value.trim()
  if (!rect || !draft || !name) { setStatus('error', '请输入弹窗名称并框选稳定识别区域。'); return }
  const scope = popupScopeFromKey(popupScopeKey.value)
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    ensurePopup(draft, name, rect, scope).features.push(feature)
    setStatus('success', `已为已知弹窗“${name}”添加识别区域。`)
  })
}

function setPopupCloseAction() {
  const rect = selectedRect(); const draft = ensureDraft(); const name = popupName.value.trim()
  if (!rect || !draft || !name) { setStatus('error', '请输入弹窗名称并框选关闭区域。'); return }
  ensurePopup(draft, name, rect, popupScopeFromKey(popupScopeKey.value)).closeAction = rect
  setStatus('success', `已设置“${name}”的唯一关闭区域。`)
}

function gaugeSource(draft: ActivityConfig, name: string): TicketGaugeSource {
  draft.ticketGauge ??= { sources: [] }
  let source = draft.ticketGauge.sources.find((item) => item.name === name)
  if (!source) {
    source = { name, pageFeatures: [], anchorFeatures: [], full: null, oneBelowFull: null, otherCounts: [] }
    draft.ticketGauge.sources.push(source)
  }
  return source
}

function addGaugeFeature(kind: 'pageFeatures' | 'anchorFeatures') {
  const rect = selectedRect(); const draft = ensureDraft(); const name = gaugeSourceName.value.trim()
  if (!rect || !draft || !name) { setStatus('error', '请输入来源页面名称并框选稳定区域。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    gaugeSource(draft, name)[kind].push(feature)
    setStatus('success', kind === 'pageFeatures' ? `已为“${name}”添加页面特征。` : `已为“${name}”添加券图标锚点。`)
  })
}

function recordGaugeReading(kind: 'full' | 'oneBelowFull' | 'otherCounts') {
  const draft = ensureDraft(); const name = gaugeSourceName.value.trim()
  if (!draft || !name) { setStatus('error', '请先输入来源页面名称。'); return }
  const existing = draft.ticketGauge?.sources.find((item) => item.name === name)
  if (kind === 'otherCounts' && !existing?.full) { setStatus('error', '请先在 30/30 时记录满额读数。'); return }
  const other = kind === 'full' ? existing?.oneBelowFull : existing?.full
  const rect = other?.region ?? selectedRect()
  if (!rect) { setStatus('error', '请先框选券数数字区域。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    const source = gaugeSource(draft, name)
    if (kind === 'otherCounts') source.otherCounts.push(feature)
    else source[kind] = feature
    setStatus('success', `已记录“${name}”的${kind === 'full' ? '满额 30/30' : kind === 'oneBelowFull' ? '满额前一张 29/30' : '其他张数'}读数。`)
  })
}

function removeGaugeSource(name: string) {
  const gauge = draftConfig.value?.ticketGauge
  if (!gauge) return
  gauge.sources = gauge.sources.filter((item) => item.name !== name)
  if (!gauge.sources.length) draftConfig.value!.ticketGauge = null
}

function showScreenshot(bytes: Uint8Array) {
  clearScreenshot()
  screenshotUrl.value = URL.createObjectURL(new Blob([bytes.slice().buffer], { type: 'image/png' }))
}

function handleReadTickets() {
  const configId = selectedConfigId.value
  if (!configId) return
  const captureAndRead = async () => { showScreenshot(await captureScreen()); return readTicketGauge(configId) }
  void runOperation('activity', async () => {
    const first = await captureAndRead()
    // An unstable first frame disagreed with an older read; a second frame can still confirm now.
    if (first.reason !== 'awaitingConfirmation' && first.reason !== 'unstable') return first
    await new Promise((resolve) => window.setTimeout(resolve, 600))
    return captureAndRead()
  }, (reading) => {
    ticketReading.value = reading
    nowMs.value = Date.now()
    setStatus(reading.verdict === 'unknown' ? 'error' : 'neutral', `挑战券判定：${ticketVerdictText.value}`)
  })
}

function addNavigationPageFeature() {
  const rect = selectedRect(); const draft = ensureDraft(); const name = navigationPageName.value.trim()
  if (!rect || !draft || !name) { setStatus('error', '请输入导航页面名称并框选稳定识别区域。'); return }
  void runOperation('activity', () => calibrateActivityFeature(rect), (feature) => {
    let page = draft.navigation.pages.find((item) => item.name === name)
    if (!page) { page = { id: window.crypto.randomUUID(), name, features: [] }; draft.navigation.pages.push(page) }
    page.features.push(feature)
    setStatus('success', `已为导航页面“${name}”添加不可逆视觉特征。`)
  })
}

function removeNavigationPage(id: string) {
  const draft = draftConfig.value; if (!draft) return
  const uses = (page: PopupScope | null) => page?.kind === 'custom' && page.value === id
  draft.navigation.pages = draft.navigation.pages.filter((item) => item.id !== id)
  draft.navigation.edges = draft.navigation.edges.filter((edge) => !uses(edge.from) && !uses(edge.to))
  for (const popup of draft.knownPopups) if (uses(popup.page)) popup.page = null
  setStatus('neutral', '已删除导航页面及其跳转；原属该页面的弹窗改为全局。')
}

function setNavigationJump() {
  const rect = selectedRect(); const draft = ensureDraft()
  const from = pageFromKey(jumpFromKey.value); const to = pageFromKey(jumpToKey.value)
  if (!rect || !draft || !from || !to) { setStatus('error', '请选择跳转起点与预期到达页面，并框选安全动作区域。'); return }
  if (pageRefKey(from) === pageRefKey(to)) { setStatus('error', '跳转起点与预期到达页面不能相同。'); return }
  const existing = draft.navigation.edges.find((edge) => pageRefKey(edge.from) === pageRefKey(from) && pageRefKey(edge.to) === pageRefKey(to))
  if (existing) existing.action = rect
  else draft.navigation.edges.push({ from, to, action: rect, clickDelay: null, pressDuration: null })
  setStatus('success', `已设置跳转：${pageRefLabel(from, draft)} → ${pageRefLabel(to, draft)}。`)
}

function removeNavigationJump(index: number) {
  draftConfig.value?.navigation.edges.splice(index, 1)
}

function toggleCalibrationHighlight(item: CalibrationItem) {
  highlightedItemKey.value = highlightedItemKey.value === item.key ? null : item.key
}

function removeCalibrationItem(group: string, item: CalibrationItem) {
  item.remove()
  highlightedItemKey.value = null
  setStatus('neutral', `已从草稿删除${group}的${item.label}；点“保存配置”后生效。`)
}

function replaceCalibrationItem(group: string, item: CalibrationItem) {
  const rect = selectedRect()
  if (!rect || !item.replace) { setStatus('error', '请先在当前截图上框选新的区域。'); return }
  item.replace(rect)
  highlightedItemKey.value = item.key
  setStatus('neutral', `已用当前选区替换${group}的${item.label}；点“保存配置”后生效。`)
}

function saveCalibration() {
  const draft = ensureDraft(); if (!draft) return
  draft.name = activityName.value.trim()
  // The hard exploration defeat page is optional; an uncalibrated one is left out of the saved
  // copy but stays in the draft so it can still be calibrated later.
  const saved = draft.kind === 'hardExploration' ? { ...draft, states: draft.states.filter((item) => item.state !== 'defeat' || item.features.length > 0) } : draft
  void runOperation('activity', async () => {
    try {
      return await saveActivityConfig(saved)
    } finally {
      // DeviceManager can pause either phase before the config write finishes.
      if (appState.value.activitySession.status !== 'idle') {
        const { activitySession } = await getAppAppState()
        if (activitySession.status === 'paused') {
          appState.value.activitySession = activitySession
          scheduleActivityStep()
        }
      }
    }
  }, (configs) => {
    appState.value.activityConfigs = configs
    selectedConfigId.value = draft.id
    resumePreview.value = null
    recognitionPreview.value = null
    ticketReading.value = null
    const reason = appState.value.activitySession.pauseReason
    if (reason) setStatus('neutral', `活动配置已保存，任务已暂停。${reason.message}`)
    else setStatus('success', '活动配置已保存；原始截图与裁剪图未持久化。')
  })
}

function handleConfigSelection() {
  const config = selectedConfig.value
  if (!config) return
  resumePreview.value = null
  const draft = JSON.parse(JSON.stringify(config)) as ActivityConfig
  // Configs saved without the optional defeat page get an empty one so it can be calibrated.
  if (draft.kind === 'hardExploration' && !draft.states.some((item) => item.state === 'defeat')) draft.states.push({ state: 'defeat', features: [], action: null, clickDelay: null, pressDuration: null, requireStable: false })
  draftConfig.value = draft
  activityName.value = config.name
  selectedCalibrationState.value = 'activityEntry'
  recognitionPreview.value = null
  ticketReading.value = null
}

function newCalibration() {
  draftConfig.value = null
  selectedConfigId.value = ''
  const exploration = newConfigKind.value === 'hardExploration'
  activityName.value = exploration ? '困难第 28 章' : '结界突破'
  selectedCalibrationState.value = 'activityEntry'
  recognitionPreview.value = null
  if (imageSize.width && imageSize.height) ensureDraft()
  setStatus('neutral', exploration
    ? '已开始困难第 28 章配置；请依次校准七个页面状态、第 28 章入口、章节门禁和普通目标区域。'
    : '已开始结界突破配置；请依次校准八个页面状态、九个对手区域和刷新按钮。')
}

function deleteCalibration() {
  if (!selectedConfigId.value) return
  if (!window.confirm('删除此本机活动配置？任务配置和不可逆特征将无法恢复。')) return
  void runOperation('activity', () => deleteActivityConfig(selectedConfigId.value), (configs) => {
    appState.value = { ...appState.value, activityConfigs: configs }
    selectedConfigId.value = ''
    draftConfig.value = null
    recognitionPreview.value = null
    ticketReading.value = null
    setStatus('success', '活动配置已删除。')
  })
}

// Import and copy never replace a saved configuration, so a running session is unaffected.
// The selection and any unsaved draft stay as they are; the user picks the new entry.
function addActivityConfigs(configs: ActivityConfig[], message: string) {
  const known = new Set(appState.value.activityConfigs.map((item) => item.id))
  appState.value = { ...appState.value, activityConfigs: configs }
  const added = configs.find((item) => !known.has(item.id))
  setStatus('success', added ? `${message}“${added.name}”，可在活动配置中选择。` : message)
}

function duplicateCalibration() {
  const id = selectedConfigId.value
  if (!id) return
  void runOperation('activity', () => duplicateActivityConfig(id), (configs) => addActivityConfigs(configs, '已复制活动配置'))
}

async function exportCalibration() {
  const config = selectedConfig.value
  if (!config) return
  let path: string | null
  try {
    // Config names are free text; keep characters Windows rejects in file names out of the default.
    path = await save({ defaultPath: `${config.name.replace(/[\\/:*?"<>|]/g, '_')}.json`, filters: [{ name: '活动配置', extensions: ['json'] }] })
  } catch (error) {
    const appError = normalizeError(error)
    setStatus('error', appError.message, appError.recovery ?? null)
    return
  }
  if (!path) return
  const target = path
  await runOperation('activity', () => exportActivityConfig(config.id, target), () => {
    setStatus('success', '已导出已保存的活动配置（不含未保存的修改）；文件不含 ADB、设备或截图。')
  })
}

async function importCalibration() {
  let result: string | string[] | null
  try {
    result = await open({ multiple: false, directory: false, filters: [{ name: '活动配置', extensions: ['json'] }] })
  } catch (error) {
    const appError = normalizeError(error)
    setStatus('error', appError.message, appError.recovery ?? null)
    return
  }
  if (typeof result !== 'string') return
  const path = result
  await runOperation('activity', () => importActivityConfig(path), (configs) => addActivityConfigs(configs, '已导入活动配置'))
}

function previewCalibration() {
  const configId = selectedConfigId.value
  if (!configId) return
  recognitionPreview.value = null
  void runOperation('activity', () => previewActivityRecognition(configId), (result) => {
    if (configId !== selectedConfigId.value) return
    recognitionPreview.value = result
    setStatus('neutral', result.matchedPage ? `唯一识别：${pageRefLabel(result.matchedPage, selectedConfig.value)}` : `未产生动作建议：${result.reason}`)
  })
}

function applyActionTimingOverride() {
  const draft = ensureDraft(); const profile = draft?.states.find((item) => item.state === selectedCalibrationState.value)
  if (!profile) return
  profile.clickDelay = overrideDelayMinimum.value == null || overrideDelayMaximum.value == null ? null : { minimumMs: overrideDelayMinimum.value, maximumMs: overrideDelayMaximum.value }
  profile.pressDuration = overridePressMinimum.value == null || overridePressMaximum.value == null ? null : { minimumMs: overridePressMinimum.value, maximumMs: overridePressMaximum.value }
  setStatus('success', `已更新${currentPageLabels.value[selectedCalibrationState.value]}的逐动作时序覆盖。`)
}

function setRequireStable(event: Event) {
  const draft = ensureDraft(); const profile = draft?.states.find((item) => item.state === selectedCalibrationState.value)
  if (!profile) return
  profile.requireStable = (event.target as HTMLInputElement).checked
  setStatus('success', `${currentPageLabels.value[selectedCalibrationState.value]}${profile.requireStable ? '将在画面稳定后才执行动作' : '不再等待画面稳定'}。`)
}

function applyPopupTimingOverride() {
  const popup = draftConfig.value?.knownPopups.find((item) => item.name === popupName.value.trim())
  if (!popup) { setStatus('error', '请先添加该已知弹窗。'); return }
  popup.clickDelay = overrideDelayMinimum.value == null || overrideDelayMaximum.value == null ? null : { minimumMs: overrideDelayMinimum.value, maximumMs: overrideDelayMaximum.value }
  popup.pressDuration = overridePressMinimum.value == null || overridePressMaximum.value == null ? null : { minimumMs: overridePressMinimum.value, maximumMs: overridePressMaximum.value }
  setStatus('success', `已更新“${popup.name}”的关闭时序覆盖。`)
}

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

function cancelActivityStep() {
  if (activityTimer !== null) window.clearTimeout(activityTimer)
  activityTimer = null
}

function scheduleActivityStep() {
  recognitionPreview.value = null
  cancelActivityStep()
  const active = !['idle', 'paused', 'completed', 'failed'].includes(appState.value.activitySession.status)
  if (!active) return
  const timer = window.setTimeout(async () => {
    try {
      const session = await advanceActivity()
      // A config save or a user action can supersede an in-flight poll.
      if (activityTimer !== timer) return
      appState.value.activitySession = session
    } catch (error) {
      if (activityTimer !== timer) return
      const appError = normalizeError(error)
      setStatus('error', appError.message, appError.recovery ?? null)
      return
    }
    scheduleActivityStep()
  }, 1200)
  activityTimer = timer
}

function handleStartActivity() {
  if (!selectedConfigId.value) { setStatus('error', '请先选择活动配置。'); return }
  if (targetRunsError.value) {
    setStatus('error', `目标成功次数必须是 1 到 ${maxTargetRuns.value} 的整数。`)
    return
  }
  void runOperation('activity', () => startActivity(selectedConfigId.value, Number(targetRuns.value)), (session) => {
    appState.value.activitySession = session; resumePreview.value = null; scheduleActivityStep(); setStatus('success', '活动任务已开始。')
  })
}

function confirmFarmingEvent() {
  return confirm('是否已在游戏内确认当前绘卷活动仍可获得碎片？无法确认时请取消。', {
    title: '确认绘卷活动', kind: 'warning', okLabel: '已确认', cancelLabel: '取消',
  })
}

function handleStartFarmingLoop() {
  if (!loopExplorationConfigId.value || !loopRaidConfigId.value) { setStatus('error', '请先选择困难第 28 章探索配置和结界突破配置。'); return }
  if (loopBudgetError.value) { setStatus('error', loopBudgetError.value); return }
  const settings: Parameters<typeof startFarmingLoop> = [
    loopExplorationConfigId.value, loopRaidConfigId.value, Number(loopExplorationRuns.value), Number(loopRaidRunsPerRound.value), Number(loopMaxMinutes.value),
  ]
  void runOperation('activity', async () => {
    if (!(await confirmFarmingEvent())) return null
    return startFarmingLoop(...settings)
  }, (session) => {
    if (!session) { setStatus('neutral', '未确认活动仍可获得碎片，未启动绘卷循环。'); return }
    appState.value.activitySession = session; resumePreview.value = null; scheduleActivityStep(); setStatus('success', '绘卷循环已开始。')
  })
}

function handlePauseActivity() { void runOperation('activity', pauseActivity, (session) => { appState.value.activitySession = session; scheduleActivityStep(); setStatus('neutral', '任务已暂停，不会继续发送输入。') }) }
function handleStopActivity() { void runOperation('activity', stopActivity, (session) => { appState.value.activitySession = session; resumePreview.value = null; scheduleActivityStep(); setStatus('neutral', '任务已停止。') }) }
function handleResumePreview() {
  resumePreview.value = null
  void runOperation('activity', async () => {
    showScreenshot(await captureScreen())
    return previewActivityRecognition(appState.value.activitySession.configId)
  }, (result) => {
    resumePreview.value = result
    if (result.matchedPage) {
      setStatus('neutral', `当前识别：${pageRefLabel(result.matchedPage)}。请确认后恢复。`)
      return
    }
    const reason = result.reason === 'lowConfidence' ? '页面识别置信度不足'
      : result.reason === 'ambiguous' ? '多个页面得分接近' : result.reason || '当前页面无法唯一识别'
    setStatus('neutral', `${reason}，不能恢复。`)
  })
}
function handleResumeConfirm() {
  resumePreview.value = null
  void runOperation('activity', async () => {
    if (farmingLoop.value && !(await confirmFarmingEvent())) return null
    return resumeActivity()
  }, (session) => {
    if (!session) { setStatus('neutral', '未确认活动仍可获得碎片，绘卷循环保持暂停。请核实后重新识别。'); return }
    appState.value.activitySession = session
    scheduleActivityStep()
    if (session.status === 'paused') setStatus('error', session.pauseReason?.message || '任务仍处于暂停状态。')
    else setStatus('success', '已确认恢复任务。')
  })
}

function closePreviewDecoder() {
  previewSessionOpen = false
  previewDecoder?.close()
  previewDecoder = null
  previewAverageFps.value = null
  previewFrameCount.value = 0
}

async function recoverFromPreviewFailure(message: string) {
  if (previewFailurePending) return
  previewFailurePending = true
  try {
    applyState(await stopPreview())
  } catch {
    appState.value = { ...appState.value, previewDeviceSerial: null, lastFrame: null }
  } finally {
    closePreviewDecoder()
    clearScreenshot()
    previewFailurePending = false
    setStatus('error', message, '实时预览已停止，请继续使用“刷新截图”。')
  }
}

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
  previewFault = await getPreviewFault().catch(() => null)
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

async function handleOpenDiagnostics() {
  try {
    await openDiagnosticsDirectory()
  } catch (error) {
    const appError = normalizeError(error)
    setStatus('error', appError.message, appError.recovery ?? null)
  }
}

async function handleExportDiagnostics() {
  // The dialog plugin replaces window.confirm with an async version, so await the plugin API.
  if (!(await confirm('诊断日志已脱敏，但分享前仍请检查内容。是否继续导出？', { kind: 'warning' }))) return
  diagnosticsBusy.value = true
  try {
    const path = await save({ defaultPath: 'onmyoji-diagnostics.jsonl', filters: [{ name: '诊断日志', extensions: ['jsonl'] }] })
    if (!path) return
    await exportDiagnostics(path)
    setStatus('success', '诊断日志已导出。分享前请再次检查内容。')
  } catch (error) {
    const appError = normalizeError(error)
    setStatus('error', appError.message, appError.recovery ?? null)
  } finally {
    diagnosticsBusy.value = false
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

function handleCapture() {
  void runOperation('capture', captureScreen, (bytes) => {
    showScreenshot(bytes)
    setStatus('success', '截图已获取，请在画面中选择坐标。')
  })
}

function handlePreviewChunk(chunk: Uint8Array) {
  if (!previewCanvas.value) return
  try {
    previewDecoder ??= new H264CanvasDecoder(
      previewCanvas.value,
      (error) => { reportPreviewError(); void recoverFromPreviewFailure(`实时预览解码失败：${error.message}`) },
      (averageFps, frameCount) => {
        previewAverageFps.value = averageFps
        previewFrameCount.value = frameCount
      },
      previewFault,
    )
    previewDecoder.push(chunk)
  } catch (error) {
    reportPreviewError()
    const message = error instanceof Error ? error.message : '实时预览解码失败'
    void recoverFromPreviewFailure(message)
  }
}

function handlePreviewFrame(frame: FrameSummary) {
  if (!previewSessionOpen || frame.deviceSerial !== appState.value.activeDeviceSerial) return
  const previous = { width: imageSize.width, height: imageSize.height }
  if (previous.width === frame.width && previous.height === frame.height) return
  clearScreenshot()
  imageSize.width = frame.width
  imageSize.height = frame.height
  syncStageSize()
  if (previous.width && previous.height) {
    setStatus('neutral', `设备画面已变为 ${frame.width} × ${frame.height}，原坐标已清除。`)
  }
}

function previewEndMessage(end: PreviewEnd): string {
  const detail = end.stderr ? `：${end.stderr}` : ''
  switch (end.code) {
    case 'PREVIEW_STREAM_STALLED': return '实时预览码流已连续 8 秒没有数据。'
    case 'PREVIEW_READ_FAILED': return `读取实时预览码流失败${detail}`
    case 'PREVIEW_PROCESS_EXITED': return `实时预览进程异常退出${end.exitCode === null ? '' : `（退出码 ${end.exitCode}）`}${detail}`
    case 'PREVIEW_STREAM_EOF': return `实时预览码流已结束${detail}`
    case 'PREVIEW_PROTOCOL_ERROR': return `实时预览码流格式无法识别${detail}`
  }
}

function handlePreviewToggle() {
  if (appState.value.previewDeviceSerial) {
    void runOperation('preview', stopPreview, (state) => {
      applyState(state)
      closePreviewDecoder()
      clearScreenshot()
      setStatus('neutral', '实时预览已停止，可继续使用静态截图。')
    })
    return
  }
  clearScreenshot()
  previewSessionOpen = true
  void runOperation('preview', () => startPreview(handlePreviewChunk, handlePreviewFrame, (end) => {
    void recoverFromPreviewFailure(previewEndMessage(end))
  }), (state) => {
    applyState(state)
    syncStageSize()
    setStatus('success', '实时预览已启动；点击画面只会选择坐标。')
  })
}

function handleImageLoad(event: Event) {
  const image = event.target as HTMLImageElement
  imageSize.width = image.naturalWidth
  imageSize.height = image.naturalHeight
  syncStageSize()
}

function syncStageSize() {
  if (!screenshotStage.value) return
  const rect = screenshotStage.value.getBoundingClientRect()
  stageSize.width = rect.width
  stageSize.height = rect.height
}

function selectPoint(event: MouseEvent) {
  if (!hasVisualFrame.value || busy.value || !screenshotStage.value) return
  const point = mapClientPointToImage({ x: event.clientX, y: event.clientY }, screenshotStage.value.getBoundingClientRect(), imageSize)
  if (!point) return
  selectedPoint.x = point.x
  selectedPoint.y = point.y
  selectedTarget.value = { kind: 'point', ...point }
  syncStageSize()
}

function handleStageClick(event: MouseEvent) {
  if (suppressStageClick) { suppressStageClick = false; return }
  if (selectionMode.value === 'point' && selectedTarget.value?.kind !== 'rect') selectPoint(event)
}

function endSelectionEdit() {
  const pointerId = edit?.pointerId
  edit = null
  if (pointerId !== undefined && screenshotStage.value?.hasPointerCapture?.(pointerId)) screenshotStage.value.releasePointerCapture(pointerId)
}

function handleStagePointerDown(event: PointerEvent) {
  if (event.button !== 0 || busy.value || edit || !hasVisualFrame.value || !screenshotStage.value || !imageSize.width) return
  const container = screenshotStage.value.getBoundingClientRect()
  const targetElement = event.target as HTMLElement
  const handle = targetElement.closest<HTMLElement>('[data-resize-handle]')?.dataset.resizeHandle as ResizeHandle | undefined
  const moving = Boolean(targetElement.closest('.selection-rect, [data-selection-move]'))
  if (!mapClientPointToImage({ x: event.clientX, y: event.clientY }, container, imageSize) && !handle) return
  const fitted = calculateContainedImageRect(container, imageSize)
  const start = { x: (event.clientX - fitted.left) / fitted.width * imageSize.width, y: (event.clientY - fitted.top) / fitted.height * imageSize.height }
  const original = selectedTarget.value?.kind === 'rect' ? { ...selectedTarget.value } : null
  edit = { pointerId: event.pointerId, start, original, handle: handle ?? (moving && original ? 'move' : 'create'), clientStart: { x: event.clientX, y: event.clientY } }
  suppressStageClick = false
  screenshotStage.value.setPointerCapture?.(event.pointerId)
  event.preventDefault()
  if (selectionMode.value === 'rect' && edit.handle === 'create') handleStagePointerMove(event)
}

function handleStagePointerMove(event: PointerEvent) {
  if (!edit || edit.pointerId !== event.pointerId || busy.value || !screenshotStage.value) return
  const fitted = calculateContainedImageRect(screenshotStage.value.getBoundingClientRect(), imageSize)
  if (!fitted.width || !fitted.height) return
  const x = (event.clientX - fitted.left) / fitted.width * imageSize.width
  const y = (event.clientY - fitted.top) / fitted.height * imageSize.height
  const clamp = (value: number, maximum: number) => Math.max(0, Math.min(value, maximum))
  const original = edit.original
  let left: number, top: number, right: number, bottom: number
  if (original && edit.handle === 'move') {
    left = clamp(original.left + Math.round(x - edit.start.x), imageSize.width - original.width)
    top = clamp(original.top + Math.round(y - edit.start.y), imageSize.height - original.height)
    right = left + original.width; bottom = top + original.height
  } else if (original && edit.handle !== 'create') {
    left = original.left; top = original.top; right = left + original.width; bottom = top + original.height
    if (edit.handle.includes('w')) left = clamp(original.left + Math.round(x - edit.start.x), right - 1)
    if (edit.handle.includes('e')) right = Math.max(left + 1, clamp(original.left + original.width + Math.round(x - edit.start.x), imageSize.width))
    if (edit.handle.includes('n')) top = clamp(original.top + Math.round(y - edit.start.y), bottom - 1)
    if (edit.handle.includes('s')) bottom = Math.max(top + 1, clamp(original.top + original.height + Math.round(y - edit.start.y), imageSize.height))
  } else {
    if (selectionMode.value === 'point' && Math.hypot(event.clientX - edit.clientStart.x, event.clientY - edit.clientStart.y) < 5) return
    const startX = clamp(Math.round(edit.start.x), imageSize.width)
    const startY = clamp(Math.round(edit.start.y), imageSize.height)
    left = Math.min(startX, clamp(Math.round(x), imageSize.width)); top = Math.min(startY, clamp(Math.round(y), imageSize.height))
    right = Math.max(startX, clamp(Math.round(x), imageSize.width)); bottom = Math.max(startY, clamp(Math.round(y), imageSize.height))
    left = Math.min(left, imageSize.width - 1); top = Math.min(top, imageSize.height - 1)
    right = Math.max(right, left + 1); bottom = Math.max(bottom, top + 1)
  }
  selectedTarget.value = { kind: 'rect', left, top, width: right - left, height: bottom - top }
  selectedPoint.x = null; selectedPoint.y = null
  syncStageSize()
}

function handleStagePointerUp(event: PointerEvent) {
  if (!edit || edit.pointerId !== event.pointerId) return
  handleStagePointerMove(event)
  if (edit.handle === 'create' && selectionMode.value === 'point' && Math.hypot(event.clientX - edit.clientStart.x, event.clientY - edit.clientStart.y) < 5) selectPoint(event)
  suppressStageClick = true
  endSelectionEdit()
}

function changeSelectionMode(mode: 'point' | 'rect') {
  endSelectionEdit()
  selectionMode.value = mode
  if (mode === 'point') { selectedTarget.value = null; selectedPoint.x = null; selectedPoint.y = null }
}

function handleTap() {
  if (!canTap.value) return
  const target = selectedTarget.value?.kind === 'rect'
    ? selectedTarget.value
    : { kind: 'point' as const, x: Number(selectedPoint.x), y: Number(selectedPoint.y) }
  tapCountdown.value = appState.value.clickSettings.delayMaximumMs
  tapCountdownTimer = window.setInterval(() => { tapCountdown.value = Math.max(0, tapCountdown.value - 100) }, 100)
  void runOperation('tap', async () => {
    try { return await tapScreen(target) }
    finally { if (tapCountdownTimer) window.clearInterval(tapCountdownTimer); tapCountdownTimer = null; tapCountdown.value = 0 }
  }, (receipt) => {
    setStatus(
      'success',
      `已在 ${receipt.deviceSerial} 执行点击 (${receipt.finalPoint.x}, ${receipt.finalPoint.y})，等待 ${receipt.delayMs} ms，按压 ${receipt.pressDurationMs} ms。`,
    )
  })
}

function saveClickConfiguration() {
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

function handleCancelTap() {
  void cancelPendingClick()
  setStatus('neutral', '已请求取消待执行点击。')
}

onMounted(() => {
  clockTimer = window.setInterval(() => { nowMs.value = Date.now() }, 1000)
  void initialize()
  syncStageSize()
  if (window.ResizeObserver && screenshotStage.value) {
    stageResizeObserver = new ResizeObserver(syncStageSize)
    stageResizeObserver.observe(screenshotStage.value)
  }
})
onBeforeUnmount(() => {
  if (clockTimer) window.clearInterval(clockTimer)
  cancelActivityStep()
  stopNotificationWatch()
  if (tapCountdownTimer) window.clearInterval(tapCountdownTimer)
  stageResizeObserver?.disconnect()
  clearScreenshot()
  closePreviewDecoder()
})
</script>

<template>
  <main class="app-shell">
    <header class="app-header">
      <div class="brand-mark" aria-hidden="true">
        <MonitorSmartphone :size="23" :stroke-width="1.8" />
      </div>
      <div>
        <h1>OnmyojiSupportTools</h1>
        <p>Android 模拟器坐标调试工具</p>
      </div>
      <div class="diagnostics-actions" aria-label="诊断日志">
        <span v-if="diagnosticsAvailable === false" role="status">诊断日志不可用；设备功能仍可使用</span>
        <button class="button secondary" type="button" :disabled="!diagnosticsAvailable || diagnosticsBusy" @click="handleOpenDiagnostics">打开日志目录</button>
        <button class="button secondary" type="button" :disabled="!diagnosticsAvailable || diagnosticsBusy" @click="handleExportDiagnostics">导出诊断日志</button>
        <span class="version-badge">0.1.0 · 开发版</span>
      </div>
    </header>

    <section class="device-toolbar" aria-label="设备连接">
      <div class="toolbar-field toolbar-field-wide">
        <label for="adb-path">ADB</label>
        <select
          id="adb-path"
          :value="appState.selectedAdb?.path ?? ''"
          :disabled="Boolean(busy)"
          @change="handleAdbChange"
        >
          <option value="" disabled>选择检测到的 ADB</option>
          <option v-for="candidate in appState.adbCandidates" :key="candidate.path" :value="candidate.path">
            {{ adbSourceLabels[candidate.source] }} · {{ candidate.version }} · {{ candidate.path }}
          </option>
        </select>
        <button class="button secondary" type="button" :disabled="Boolean(busy)" @click="chooseAdb">
          <FolderOpen :size="17" aria-hidden="true" />
          选择文件
        </button>
      </div>

      <div class="toolbar-field">
        <label for="device-select">活动设备</label>
        <select
          id="device-select"
          :value="appState.activeDeviceSerial ?? ''"
          :disabled="!appState.selectedAdb || Boolean(busy)"
          @change="handleDeviceChange"
        >
          <option value="" disabled>{{ onlineDevices.length ? '选择在线设备' : '没有在线设备' }}</option>
          <option v-for="device in onlineDevices" :key="device.serial" :value="device.serial">
            {{ device.displayName }} · {{ deviceStatusLabels[device.status] }}
          </option>
        </select>
        <button
          class="icon-button"
          type="button"
          aria-label="刷新设备列表"
          :disabled="!appState.selectedAdb || Boolean(busy)"
          @click="handleRefreshDevices"
        >
          <RefreshCw :size="18" :class="{ spinning: busy === 'devices' }" aria-hidden="true" />
        </button>
        <button v-if="busy === 'tap'" class="button secondary tap-button" type="button" @click="handleCancelTap">取消点击（最多 {{ tapCountdown }} ms）</button>
      </div>

      <form class="toolbar-field endpoint-field" @submit.prevent="handleConnect">
        <label for="endpoint-host">手动连接</label>
        <input id="endpoint-host" v-model="endpointHost" type="text" inputmode="decimal" aria-label="设备 IP 地址" />
        <span class="endpoint-separator" aria-hidden="true">:</span>
        <input
          id="endpoint-port"
          v-model="endpointPort"
          class="port-input"
          type="number"
          min="1"
          max="65535"
          placeholder="端口"
          aria-label="设备端口"
        />
        <button class="button secondary" type="submit" :disabled="!appState.selectedAdb || Boolean(busy)">
          <PlugZap :size="17" aria-hidden="true" />
          连接
        </button>
      </form>
    </section>

    <section class="workspace" :aria-busy="Boolean(busy)">
      <article class="panel screenshot-panel">
        <div class="panel-header">
          <div>
            <h2>设备画面</h2>
            <p>{{ appState.activeDeviceSerial || '选择设备后获取截图' }}</p>
            <p v-if="appState.previewDeviceSerial && previewAverageFps !== null" data-testid="preview-fps">
              已绘制 {{ previewFrameCount }} 帧 · 平均 {{ previewAverageFps.toFixed(1) }} FPS
            </p>
          </div>
          <div class="frame-actions">
            <button
              data-testid="preview-button"
              class="button secondary"
              type="button"
              :disabled="!appState.activeDeviceSerial || Boolean(busy)"
              @click="handlePreviewToggle"
            >
              <Square v-if="appState.previewDeviceSerial" :size="16" aria-hidden="true" />
              <Video v-else :size="18" aria-hidden="true" />
              {{ busy === 'preview' ? '处理中…' : appState.previewDeviceSerial ? '停止预览' : '实时预览' }}
            </button>
            <button
              data-testid="capture-button"
              class="button primary"
              type="button"
              :disabled="!canCapture"
              @click="handleCapture"
            >
              <Camera :size="18" aria-hidden="true" />
              {{ busy === 'capture' ? '正在截图…' : '刷新截图' }}
            </button>
          </div>
        </div>

        <div class="selection-tools" aria-label="选区编辑模式">
          <button class="button secondary" type="button" :aria-pressed="selectionMode === 'point'" :disabled="!hasVisualFrame || Boolean(busy)" @click="changeSelectionMode('point')">选择单点</button>
          <button class="button secondary" type="button" :aria-pressed="selectionMode === 'rect'" :disabled="!hasVisualFrame || Boolean(busy)" @click="changeSelectionMode('rect')">创建区域</button>
          <span>拖动画面框选；拖动区域或中心十字移动，边角手柄缩放。小选区手柄在外围。</span>
        </div>
        <div
          ref="screenshotStage"
          data-testid="screenshot-stage"
          class="screenshot-stage"
          :class="{ interactive: hasVisualFrame && !busy }"
          @click="handleStageClick"
          @pointerdown="handleStagePointerDown"
          @pointermove="handleStagePointerMove"
          @pointerup="handleStagePointerUp"
          @pointercancel="endSelectionEdit"
          @lostpointercapture="endSelectionEdit"
        >
          <img
            v-if="screenshotUrl"
            :src="screenshotUrl"
            :alt="`${appState.activeDeviceSerial || '活动设备'} 的当前截图`"
            draggable="false"
            @load="handleImageLoad"
          />
          <canvas
            ref="previewCanvas"
            class="preview-canvas"
            :class="{ visible: appState.previewDeviceSerial }"
            width="1280"
            height="720"
            aria-label="活动设备实时预览"
          />
          <div v-if="!screenshotUrl && !appState.previewDeviceSerial" class="empty-state">
            <MonitorSmartphone :size="42" :stroke-width="1.4" aria-hidden="true" />
            <strong>尚无设备截图</strong>
            <span>选择在线设备，然后点击“刷新截图”。</span>
          </div>
          <span class="coordinate-marker" :style="markerStyle" aria-hidden="true" />
          <span v-if="highlightedItem" class="highlight-rect" data-testid="calibration-highlight" :style="highlightStyle" aria-hidden="true">
            <span class="selection-label">{{ highlightedItem.label }}</span>
          </span>
          <span v-if="selectedTarget?.kind === 'rect'" class="selection-rect" :style="selectionStyle" aria-hidden="true">
            <span class="selection-label">{{ selectedTarget.width }} × {{ selectedTarget.height }} px</span>
          </span>
          <span v-if="selectedTarget?.kind === 'rect'" class="selection-controls" :style="selectionControlsStyle" aria-hidden="true">
            <span v-for="handle in resizeHandles" :key="handle" class="selection-handle" :class="`handle-${handle}`" :data-resize-handle="handle" />
            <span class="selection-move" data-selection-move title="移动区域"><Move :size="14" /></span>
          </span>
        </div>
      </article>

      <aside class="panel inspector-panel" aria-labelledby="coordinate-title">
        <div class="inspector-heading">
          <div class="icon-tile" aria-hidden="true">
            <MousePointerClick :size="19" />
          </div>
          <div>
            <h2 id="coordinate-title">坐标检查器</h2>
            <p>选中后再明确执行点击</p>
          </div>
        </div>

        <dl class="frame-meta">
          <div>
            <dt>截图尺寸</dt>
            <dd>{{ imageSize.width ? `${imageSize.width} × ${imageSize.height}` : '—' }}</dd>
          </div>
          <div>
            <dt>设备状态</dt>
            <dd :class="{ online: appState.activeDeviceSerial }">
              {{ appState.activeDeviceSerial ? '在线' : '未选择' }}
            </dd>
          </div>
        </dl>

        <div class="coordinate-fields">
          <div>
            <label for="coordinate-x">X 坐标</label>
            <input
              id="coordinate-x"
              v-model.number="selectedPoint.x"
              type="number"
              min="0"
              :max="Math.max(0, imageSize.width - 1)"
              :disabled="!imageSize.width || Boolean(busy) || selectedTarget?.kind === 'rect'"
            />
          </div>
          <div>
            <label for="coordinate-y">Y 坐标</label>
            <input
              id="coordinate-y"
              v-model.number="selectedPoint.y"
              type="number"
              min="0"
              :max="Math.max(0, imageSize.height - 1)"
              :disabled="!imageSize.height || Boolean(busy) || selectedTarget?.kind === 'rect'"
            />
          </div>
        </div>
        <div class="target-editor">
          <p v-if="selectedTarget?.kind === 'rect'" data-testid="selection-size" class="safety-note">点击区域：{{ selectedTarget.width }} × {{ selectedTarget.height }} px</p>
          <button v-if="hasVisualFrame && selectedTarget?.kind !== 'rect'" class="button secondary tap-button" type="button" :disabled="Boolean(busy)" @click="createRectFromPoint">从当前点创建可编辑区域</button>
          <div v-if="selectedTarget?.kind === 'rect'" class="click-settings" aria-label="点击区域像素边界">
            <label>Left<input v-model.number="selectedTarget.left" type="number" min="0" @input="normalizeKeyboardRect" /></label>
            <label>Top<input v-model.number="selectedTarget.top" type="number" min="0" @input="normalizeKeyboardRect" /></label>
            <label>Width<input v-model.number="selectedTarget.width" type="number" min="1" @input="normalizeKeyboardRect" /></label>
            <label>Height<input v-model.number="selectedTarget.height" type="number" min="1" @input="normalizeKeyboardRect" /></label>
          </div>
        </div>
        <div class="click-settings">
          <label>延时下限<input v-model.number="appState.clickSettings.delayMinimumMs" type="number" min="0" /></label>
          <label>延时上限<input v-model.number="appState.clickSettings.delayMaximumMs" type="number" min="0" /></label>
          <label>点偏移半径<input v-model.number="appState.clickSettings.pointRadius" type="number" min="1" /></label>
          <label>按压下限<input v-model.number="appState.clickSettings.pressMinimumMs" type="number" min="1" /></label>
          <label>按压上限<input v-model.number="appState.clickSettings.pressMaximumMs" type="number" min="1" /></label>
        </div>
        <button class="button secondary tap-button" type="button" :disabled="Boolean(busy)" @click="saveClickConfiguration">保存随机点击配置</button>

        <button
          data-testid="tap-button"
          class="button primary tap-button"
          type="button"
          :disabled="!canTap"
          @click="handleTap"
        >
          <MousePointerClick :size="18" aria-hidden="true" />
          {{ busy === 'tap' ? '正在执行…' : '执行点击' }}
        </button>

        <p class="safety-note">
          点击截图只会选择坐标；只有按下此按钮后才会操作设备。
        </p>
      </aside>
    </section>

    <section class="panel activity-panel" aria-labelledby="activity-title">
      <div class="panel-header">
        <div><h2 id="activity-title">活动校准与自动挑战</h2><p>支持结界突破与困难第 28 章探索；按成功结算计数（突破最多 30 次，探索最多 200 次），失败不会增加完成次数。</p></div>
        <span class="version-badge">配置 v2</span>
      </div>
      <div class="activity-grid">
        <div class="activity-card">
          <h3>本机校准</h3>
          <section v-if="draftConfig && checklist.length" class="calibration-checklist" aria-label="校准清单">
            <div class="checklist-header">
              <strong>校准清单</strong>
              <span>{{ checklistProgress }}</span>
              <button class="button secondary" type="button" :disabled="!nextChecklistItem" @click="nextChecklistItem && selectChecklistItem(nextChecklistItem)">{{ nextChecklistItem ? '下一个未完成项' : '已全部完成' }}</button>
            </div>
            <template v-for="group in checklistGroups" :key="group.key">
              <p class="checklist-group">{{ group.label }}</p>
              <ul>
                <li v-for="item in group.items" :key="item.title">
                  <button type="button" class="checklist-item" :data-status="item.status" :aria-current="isCurrentChecklistItem(item) ? 'step' : undefined" :disabled="!item.page" @click="selectChecklistItem(item)">
                    <span class="checklist-title">{{ item.title }}</span>
                    <span class="checklist-state">{{ checklistStatusText(item) }}</span>
                  </button>
                </li>
              </ul>
            </template>
          </section>
          <label for="activity-name">配置名称</label>
          <input id="activity-name" v-model="activityName" type="text" />
          <label for="activity-kind">新建类型</label>
          <select id="activity-kind" v-model="newConfigKind">
            <option value="realmRaid">结界突破</option>
            <option value="hardExploration">困难第 28 章探索</option>
          </select>
          <button class="button secondary" type="button" :disabled="Boolean(busy)" @click="newCalibration">新建配置</button>
          <label for="calibration-state">当前页面</label>
          <select id="calibration-state" v-model="selectedCalibrationState">
            <option v-for="state in calibrationStates" :key="state" :value="state">{{ currentPageLabels[state] }}</option>
          </select>
          <p class="safety-note">先刷新截图并框选稳定区域。特征只有 4×4 色彩统计，无法还原画面。</p>
          <div v-if="currentPageHint" class="calibration-hint" data-testid="page-hint">
            <ul><li v-for="point in currentPageHint.points" :key="point">{{ point }}</li></ul>
            <details v-if="currentPageHint.details"><summary>详细说明</summary><p>{{ currentPageHint.details }}</p></details>
          </div>
          <div class="activity-actions">
            <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addCalibrationFeature">添加识别区域</button>
            <button v-if="!['battling', 'challenge', 'chapterMap'].includes(selectedCalibrationState) && !(selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid')" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setCalibrationAction">设为动作区域</button>
            <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addRealmRaidOpponentAction">添加对手区域</button>
            <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.opponents.length || Boolean(busy)" @click="addOpponentAvailabilityFeature">添加当前对手可挑战特征</button>
            <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setRealmRaidRefreshAction">设为刷新区域</button>
            <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addRefreshAvailabilityFeature">添加刷新可用特征</button>
            <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addProgressRewardAction">添加 3/6/9 奖励区域</button>
            <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.progressRewards.length || Boolean(busy)" @click="addProgressRewardFeature">添加当前奖励可领取特征</button>
            <select v-if="selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid'" id="detail-opponent" v-model.number="detailOpponentIndex" aria-label="详情面板所属对手" :disabled="!draftConfig.realmRaid?.opponents.length || Boolean(busy)">
              <option v-for="(opponent, index) in draftConfig.realmRaid?.opponents" :key="index" :value="index">第 {{ index + 1 }} 个对手{{ opponent.detail?.action && opponent.detail.features.length >= 2 ? '（已校准）' : '' }}</option>
            </select>
            <button v-if="selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.opponents.length || Boolean(busy)" @click="setOpponentAttackAction">设为该对手进攻区域</button>
            <button v-if="selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.opponents.length || Boolean(busy)" @click="addAttackRequirement">添加该对手进攻门禁特征</button>
            <button v-if="selectedCalibrationState === 'stageEntry' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationChapterEntryFeature">添加第 28 章入口特征</button>
            <button v-if="selectedCalibrationState === 'chapterEntry' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationChapterRequirement">添加章节与困难门禁特征</button>
            <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationTarget">添加普通目标区域</button>
            <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || !draftConfig.exploration?.targets.length || Boolean(busy)" @click="addExplorationTargetFeature">添加当前目标识别特征</button>
            <label v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" for="marker-name">目标标志名称（按添加顺序优先）</label>
            <input v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" id="marker-name" v-model="markerName" type="text" />
            <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationMarker">添加目标标志</button>
            <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setExplorationSearchArea">设为目标搜索区域</button>
            <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addChapterEndFeature">添加章节结束宝箱特征</button>
            <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setChapterEndAction">设为宝箱动作区域</button>
            <button class="button primary" type="button" :disabled="!draftConfig || Boolean(busy)" @click="saveCalibration">保存配置</button>
          </div>
          <div class="click-settings">
            <label>动作延时下限<input v-model.number="overrideDelayMinimum" type="number" min="0" placeholder="继承全局" /></label>
            <label>动作延时上限<input v-model.number="overrideDelayMaximum" type="number" min="0" placeholder="继承全局" /></label>
            <label>动作按压下限<input v-model.number="overridePressMinimum" type="number" min="1" placeholder="继承全局" /></label>
            <label>动作按压上限<input v-model.number="overridePressMaximum" type="number" min="1" placeholder="继承全局" /></label>
          </div>
          <button class="button secondary" type="button" :disabled="!draftConfig || selectedCalibrationState === 'battling'" @click="applyActionTimingOverride">应用逐动作时序覆盖</button>
          <label v-if="draftConfig && selectedCalibrationState !== 'battling'" class="stable-toggle"><input type="checkbox" :checked="draftConfig.states.find((item) => item.state === selectedCalibrationState)?.requireStable ?? false" @change="setRequireStable" />动作前等待画面稳定（连续两帧识别区域不变，最多 10 秒）</label>
          <label for="popup-name">已知弹窗（可选）</label>
          <input id="popup-name" v-model="popupName" type="text" />
          <label for="popup-scope">弹窗适用范围</label>
          <select id="popup-scope" v-model="popupScopeKey" :disabled="Boolean(busy)">
            <option value="">全局（任何页面）</option>
            <option v-if="draftConfig?.kind === 'realmRaid'" value="afterRaidRefresh">{{ refreshScopeLabel }}</option>
            <option v-for="option in pageOptions" :key="option.key" :value="option.key">{{ option.label }}</option>
          </select>
          <div class="activity-actions">
            <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addPopupFeature">添加弹窗识别区域</button>
            <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setPopupCloseAction">设为弹窗关闭区域</button>
            <button class="button secondary" type="button" :disabled="!draftConfig || Boolean(busy)" @click="applyPopupTimingOverride">应用弹窗时序覆盖</button>
            <button v-if="draftConfig?.kind === 'realmRaid' || draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addPauseCondition">添加同名安全暂停条件</button>
          </div>
          <label for="navigation-page-name">导航页面（可选，例如被弹回的其他页面）</label>
          <input id="navigation-page-name" v-model="navigationPageName" type="text" />
          <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addNavigationPageFeature">添加导航页面识别区域</button>
          <label for="jump-from">跳转起点</label>
          <select id="jump-from" v-model="jumpFromKey">
            <option value="" disabled>选择已校准页面</option>
            <option v-for="option in jumpOptions" :key="option.key" :value="option.key">{{ option.label }}</option>
          </select>
          <label for="jump-to">预期到达页面</label>
          <select id="jump-to" v-model="jumpToKey">
            <option value="" disabled>选择已校准页面</option>
            <option v-for="option in jumpOptions" :key="option.key" :value="option.key">{{ option.label }}</option>
          </select>
          <button class="button secondary" type="button" :disabled="!selectedRect() || !jumpFromKey || !jumpToKey || Boolean(busy)" @click="setNavigationJump">设为跳转动作区域</button>
          <p class="safety-note">庭院入口与探索地图的动作区域自动视为跳转；任务偏离到其他已校准页面时，沿最短跳转逐步返回，每步都需唯一识别到预期页面，最多 8 步、120 秒。</p>
          <div v-if="draftConfig" class="click-settings">
            <label>全局延时下限<input v-model.number="draftConfig.clickDelay.minimumMs" type="number" min="0" /></label>
            <label>全局延时上限<input v-model.number="draftConfig.clickDelay.maximumMs" type="number" min="0" /></label>
            <label>全局按压下限<input v-model.number="draftConfig.pressDuration.minimumMs" type="number" min="1" /></label>
            <label>全局按压上限<input v-model.number="draftConfig.pressDuration.maximumMs" type="number" min="1" /></label>
          </div>
          <label v-if="draftConfig?.kind === 'realmRaid' && draftConfig.realmRaid" for="failure-limit">连续失败暂停上限</label>
          <input v-if="draftConfig?.kind === 'realmRaid' && draftConfig.realmRaid" id="failure-limit" v-model.number="draftConfig.realmRaid.failureLimit" type="number" min="1" max="9" step="1" />
          <label v-if="draftConfig?.kind === 'hardExploration' && draftConfig.exploration" for="exploration-failure-limit">连续失败暂停上限（需校准失败结算）</label>
          <input v-if="draftConfig?.kind === 'hardExploration' && draftConfig.exploration" id="exploration-failure-limit" v-model.number="draftConfig.exploration.failureLimit" type="number" min="1" max="9" step="1" />
          <ul v-if="draftConfig" class="calibration-summary">
            <li v-for="profile in draftConfig.states" :key="profile.state">{{ currentPageLabels[profile.state] }}：{{ profile.features.length }} 个识别区域<span v-if="profile.state === 'challenge' && draftConfig.kind === 'realmRaid'"> · {{ draftConfig.realmRaid?.opponents.length || 0 }} / 9 个对手（{{ draftConfig.realmRaid?.opponents.filter(item => item.availableFeatures.length).length || 0 }} 个已设可挑战特征） · {{ draftConfig.realmRaid?.refresh.features.length ? '刷新门禁已设置' : '缺少刷新门禁' }} · {{ draftConfig.realmRaid?.progressRewards.length || 0 }} / 3 个奖励</span><span v-else-if="profile.state === 'opponent' && draftConfig.kind === 'realmRaid'"> · {{ draftConfig.realmRaid?.opponents.filter(item => item.detail?.action && item.detail.features.length >= 2).length || 0 }} / 9 个对手已校准进攻区域和 2+ 项门禁</span><span v-else-if="profile.state === 'chapterMap' && draftConfig.kind === 'hardExploration'"> · {{ draftConfig.exploration?.targets.length || 0 }} 个固定目标区域（{{ draftConfig.exploration?.targets.filter(item => item.features.length).length || 0 }} 个已设识别特征） · {{ draftConfig.exploration?.markers.length || 0 }} 个目标标志 · {{ draftConfig.exploration?.searchArea ? '搜索区域已设置' : '未设搜索区域' }} · {{ draftConfig.exploration?.chapterEnd?.action && draftConfig.exploration.chapterEnd.features.length ? '章节结束宝箱已设置' : '未设章节结束宝箱' }}</span><span v-else-if="profile.state === 'defeat' && draftConfig.kind === 'hardExploration'"> · 可选 · {{ profile.action ? '动作已设置' : '缺少动作' }}</span><span v-else-if="profile.state !== 'battling'"> · {{ profile.action ? '动作已设置' : '缺少动作' }}<template v-if="draftConfig.kind === 'hardExploration' && profile.state === 'stageEntry'"> · {{ draftConfig.exploration?.chapterEntry.length ? '第 28 章入口门禁已设置' : '缺少第 28 章入口门禁' }}</template><template v-if="draftConfig.kind === 'hardExploration' && profile.state === 'chapterEntry'"> · {{ draftConfig.exploration?.chapterRequirements.length || 0 }} / 2+ 项章节门禁</template></span><span v-if="profile.requireStable"> · 等待稳定</span></li>
            <li v-for="page in draftConfig.navigation.pages" :key="page.id">导航页面“{{ page.name }}”：{{ page.features.length }} 个识别区域 <button class="button secondary" type="button" @click="removeNavigationPage(page.id)">删除</button></li>
            <li v-for="(edge, index) in draftConfig.navigation.edges" :key="`${pageRefKey(edge.from)}>${pageRefKey(edge.to)}`">跳转：{{ pageRefLabel(edge.from, draftConfig) }} → {{ pageRefLabel(edge.to, draftConfig) }} <button class="button secondary" type="button" @click="removeNavigationJump(index)">删除</button></li>
            <li v-for="popup in draftConfig.knownPopups" :key="popup.name">弹窗“{{ popup.name }}”：{{ popupScopeLabel(popup.page, draftConfig) }}</li>
          </ul>
          <details v-if="editableGroups.length" class="calibration-editor" data-testid="calibration-editor">
            <summary>编辑已添加的特征和区域（修改只作用于草稿，保存后生效）</summary>
            <details v-for="group in editableGroups" :key="group.key" class="calibration-group" :data-group="group.key">
              <summary>{{ group.title }}（{{ group.items.length }} 项）</summary>
              <ul>
                <li v-for="item in group.items" :key="item.key" :data-item="item.key" :class="{ highlighted: highlightedItemKey === item.key }">
                  <span>{{ item.label }} · {{ formatRect(item.region) }}</span>
                  <button class="button secondary" type="button" :aria-pressed="highlightedItemKey === item.key" @click="toggleCalibrationHighlight(item)">高亮</button>
                  <button v-if="item.replace" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="replaceCalibrationItem(group.title, item)">用当前选区替换</button>
                  <button class="button secondary" type="button" :disabled="Boolean(busy)" @click="removeCalibrationItem(group.title, item)">{{ item.removeLabel }}</button>
                </li>
              </ul>
            </details>
          </details>
        </div>
        <div class="activity-card">
          <h3>任务控制</h3>
          <label for="activity-config">活动配置</label>
          <select id="activity-config" v-model="selectedConfigId" :disabled="Boolean(busy) || !['idle', 'paused'].includes(appState.activitySession.status)" @change="handleConfigSelection">
            <option value="" disabled>选择已保存配置</option>
            <option v-for="config in appState.activityConfigs" :key="config.id" :value="config.id">{{ config.name }}</option>
          </select>
          <p v-if="appState.activitySession.status === 'paused' && sessionConfig" class="safety-note">
            暂停时选择配置只用于校准。重新识别和恢复仍使用“{{ sessionConfig.name }}”。
          </p>
          <div class="activity-actions">
            <button class="button secondary" type="button" :disabled="!selectedConfigId || Boolean(busy)" @click="previewCalibration">预览识别评分</button>
            <button class="button secondary" type="button" :disabled="!selectedConfigId || appState.activitySession.status !== 'idle' || Boolean(busy)" @click="deleteCalibration">删除配置</button>
            <button class="button secondary" type="button" :disabled="!selectedConfigId || Boolean(busy)" @click="duplicateCalibration">复制配置</button>
            <button class="button secondary" type="button" :disabled="!selectedConfigId || Boolean(busy)" @click="exportCalibration">导出配置</button>
            <button class="button secondary" type="button" :disabled="Boolean(busy)" @click="importCalibration">导入配置</button>
          </div>
          <ul v-if="recognitionPreview" class="calibration-summary">
            <li v-for="score in recognitionPreview.scores" :key="pageRefKey(score.page)">{{ pageRefLabel(score.page, selectedConfig) }}：{{ (score.score * 100).toFixed(1) }}%</li>
            <li>结果：{{ recognitionPreview.matchedPage ? pageRefLabel(recognitionPreview.matchedPage, selectedConfig) : recognitionPreview.reason }}</li>
            <li v-if="explorationPreview">
              单帧预览（不会点击） · {{ explorationPreview.label }}
              <span v-if="explorationPreview.region"> · 左上角 ({{ explorationPreview.region.left }}, {{ explorationPreview.region.top }})，尺寸 {{ explorationPreview.region.width }} × {{ explorationPreview.region.height }} 像素</span>
            </li>
          </ul>
          <label for="target-runs">目标成功次数</label>
          <input id="target-runs" v-model.number="targetRuns" type="number" min="1" :max="maxTargetRuns" step="1" aria-describedby="target-runs-help target-runs-error" :aria-invalid="Boolean(targetRunsError)" />
          <p id="target-runs-help" class="safety-note">按成功结算计数；失败不计次。结界突破受挑战券持有上限 30 限制，困难第 28 章探索最多 200 次。</p>
          <p v-if="targetRunsError" id="target-runs-error" class="field-error" role="alert">{{ targetRunsError }}</p>
          <dl class="frame-meta">
            <div><dt>任务状态</dt><dd>{{ taskStatusLabels[appState.activitySession.status] }}</dd></div>
            <div><dt>完成次数</dt><dd>{{ appState.activitySession.completedRuns }} / {{ appState.activitySession.targetRuns || targetRuns }}</dd></div>
            <div><dt>当前页面</dt><dd>{{ pageRefLabel(appState.activitySession.currentPage) }}</dd></div>
            <div><dt>页面跳转</dt><dd>{{ appState.activitySession.navigation ? `第 ${appState.activitySession.navigation.steps} 步 → ${pageRefLabel(appState.activitySession.navigation.expected)}` : '—' }}</dd></div>
            <div><dt>重试</dt><dd>{{ appState.activitySession.retryCount }} / 3</dd></div>
            <div><dt>画面</dt><dd>{{ appState.activitySession.lastEvent?.kind === 'waitingForStableFrame' ? '等待稳定' : appState.activitySession.lastEvent?.kind === 'waitingForTransition' ? '等待过场' : '—' }}</dd></div>
            <div><dt>暂停原因</dt><dd>{{ appState.activitySession.pauseReason?.message || '—' }}</dd></div>
          </dl>
          <div class="activity-actions">
            <button data-testid="activity-start" class="button primary" type="button" :disabled="appState.activitySession.status !== 'idle' || Boolean(busy)" @click="handleStartActivity">开始</button>
            <button class="button secondary" type="button" :disabled="['idle','paused','completed','failed'].includes(appState.activitySession.status) || Boolean(busy)" @click="handlePauseActivity">暂停</button>
            <button v-if="appState.activitySession.status === 'paused'" class="button secondary" type="button" :disabled="Boolean(busy)" @click="handleResumePreview">重新识别</button>
            <button v-if="appState.activitySession.status === 'paused' && resumePreview?.matchedPage" class="button primary" type="button" :disabled="Boolean(busy)" @click="handleResumeConfirm">确认恢复</button>
            <button class="button secondary" type="button" :disabled="appState.activitySession.status === 'idle' || Boolean(busy)" @click="handleStopActivity">停止</button>
          </div>
          <p class="safety-note">本工具不承诺规避或绕过游戏检测、风控或服务条款；请遵守适用规则。</p>
        </div>
        <div class="activity-card">
          <h3>绘卷循环</h3>
          <p class="safety-note"><strong>本机 ADB 活动设备</strong> {{ appState.activeDeviceSerial || '未选择' }}<br />使用 UU 远程时，请在被控 Windows 上同时运行本工具和 MuMu。UU 只用于查看和操作桌面。</p>
          <p class="safety-note">每刷完一章回到探索地图，连续两帧确认挑战券已满才切到结界突破。本轮突破完成后返回探索地图继续探索。券数无法确定、页面不明或达到时限时暂停。不会购买体力或挑战券。</p>
          <p class="safety-note">请在游戏内确认活动仍可获取碎片。成功次数只表示流程进度，绘卷碎片掉落未知，请在游戏内核对并手动捐献。</p>
          <label for="loop-exploration-config">困难第 28 章探索配置</label>
          <select id="loop-exploration-config" v-model="loopExplorationConfigId" :disabled="loopSettingsLocked">
            <option value="" disabled>选择探索配置</option>
            <option v-for="config in loopExplorationConfigs" :key="config.id" :value="config.id">{{ config.name }}</option>
          </select>
          <label for="loop-raid-config">结界突破配置</label>
          <select id="loop-raid-config" v-model="loopRaidConfigId" :disabled="loopSettingsLocked">
            <option value="" disabled>选择结界突破配置</option>
            <option v-for="config in loopRaidConfigs" :key="config.id" :value="config.id">{{ config.name }}</option>
          </select>
          <label for="loop-exploration-runs">探索成功次数上限</label>
          <input id="loop-exploration-runs" v-model.number="loopExplorationRuns" :disabled="loopSettingsLocked" type="number" min="1" max="200" step="1" />
          <label for="loop-raid-runs">每轮突破成功次数</label>
          <input id="loop-raid-runs" v-model.number="loopRaidRunsPerRound" :disabled="loopSettingsLocked" type="number" min="1" max="30" step="1" />
          <label for="loop-max-minutes">总时长上限（分钟）</label>
          <input id="loop-max-minutes" v-model.number="loopMaxMinutes" :disabled="loopSettingsLocked" type="number" min="1" max="600" step="1" />
          <p v-if="loopBudgetError" class="field-error" role="alert">{{ loopBudgetError }}</p>
          <dl v-if="farmingLoop && loopTotals" class="frame-meta">
            <div><dt>当前阶段</dt><dd>{{ farmingLoop.phase === 'exploration' ? '困难第 28 章探索' : '结界突破' }}</dd></div>
            <div><dt>探索成功</dt><dd>{{ loopTotals.exploration }} / {{ farmingLoop.explorationTarget }}</dd></div>
            <div><dt>突破成功</dt><dd>{{ loopTotals.raid }}（第 {{ farmingLoop.raidRounds }} 轮）</dd></div>
            <div><dt>上次读券（探索地图）</dt><dd>{{ loopTicketText }}</dd></div>
          </dl>
          <div class="activity-actions">
            <button data-testid="farming-loop-start" class="button primary" type="button" :disabled="loopSettingsLocked" @click="handleStartFarmingLoop">开始循环</button>
          </div>
          <p class="safety-note">暂停、恢复和停止使用上方“任务控制”中的按钮。</p>
        </div>
        <div class="activity-card">
          <h3>挑战券门禁</h3>
          <div class="calibration-hint" data-testid="ticket-gauge-hint">
            <ul><li v-for="point in ticketGaugeHint.points" :key="point">{{ point }}</li></ul>
            <details><summary>详细说明</summary><p>{{ ticketGaugeHint.details }}</p></details>
          </div>
          <label for="gauge-source">来源页面</label>
          <input id="gauge-source" v-model="gaugeSourceName" type="text" />
          <div class="activity-actions">
            <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addGaugeFeature('pageFeatures')">添加页面特征</button>
            <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addGaugeFeature('anchorFeatures')">添加券图标锚点</button>
            <button class="button secondary" type="button" :disabled="!hasVisualFrame || Boolean(busy)" @click="recordGaugeReading('oneBelowFull')">记录 29/30 读数</button>
            <button class="button secondary" type="button" :disabled="!hasVisualFrame || Boolean(busy)" @click="recordGaugeReading('full')">记录 30/30 读数</button>
            <button class="button secondary" type="button" :disabled="!hasVisualFrame || Boolean(busy)" @click="recordGaugeReading('otherCounts')">记录其他张数读数</button>
          </div>
          <ul v-if="draftConfig?.ticketGauge?.sources.length" class="calibration-summary">
            <li v-for="source in draftConfig.ticketGauge.sources" :key="source.name">
              {{ source.name }}：{{ source.pageFeatures.length }} 个页面特征 · {{ source.anchorFeatures.length }} 个锚点 · 29/30 {{ source.oneBelowFull ? '已记录' : '未记录' }} · 30/30 {{ source.full ? '已记录' : '未记录' }} · 其他张数 {{ source.otherCounts.length }} 个
              <button class="button secondary" type="button" :disabled="Boolean(busy)" @click="removeGaugeSource(source.name)">移除</button>
            </li>
          </ul>
          <button data-testid="read-tickets" class="button primary" type="button" :disabled="!selectedConfigId || !canCapture || Boolean(busy)" @click="handleReadTickets">读取挑战券</button>
          <dl v-if="ticketReading" class="frame-meta" data-testid="ticket-reading">
            <div><dt>判定</dt><dd>{{ ticketVerdictText }}</dd></div>
            <div><dt>来源页面</dt><dd>{{ ticketReading.source || '—' }}</dd></div>
            <div><dt>证据</dt><dd>{{ ticketReadingExpired ? '已过期，请重新读取' : `有效至 ${new Date(ticketReading.expiresAt).toLocaleTimeString()}` }}</dd></div>
            <div><dt>可切换到结界突破</dt><dd>{{ ticketSwitchAllowed ? '是' : '否' }}</dd></div>
            <div v-if="ticketReading.fullDistance != null"><dt>距满额 / 距 29 / 参考间距</dt><dd>{{ (ticketReading.fullDistance * 100).toFixed(1) }}% / {{ (ticketReading.oneBelowDistance! * 100).toFixed(1) }}% / {{ (ticketReading.referenceGap! * 100).toFixed(1) }}%</dd></div>
          </dl>
        </div>
        <NotificationSettingsCard
          :notification="appState.notification"
          :disabled="Boolean(busy)"
          @save="saveNotificationSettings"
          @test="handleTestNotification"
        />
      </div>
    </section>

    <footer class="status-bar" :class="`status-${status.tone}`" aria-live="polite">
      <CheckCircle2 v-if="status.tone === 'success'" :size="17" aria-hidden="true" />
      <CircleAlert v-else-if="status.tone === 'error'" :size="17" aria-hidden="true" />
      <RefreshCw v-else-if="busy" :size="17" class="spinning" aria-hidden="true" />
      <span>{{ status.message }}</span>
      <span v-if="status.recovery" class="recovery">{{ status.recovery }}</span>
    </footer>
  </main>
</template>
