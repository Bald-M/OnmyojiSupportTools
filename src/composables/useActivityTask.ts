import { confirm } from '@tauri-apps/plugin-dialog'
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'

import { captureScreen, advanceActivity, pauseActivity, previewActivityRecognition, readTicketGauge, resumeActivity, startActivity, startFarmingLoop, stopActivity } from '../lib/device'
import type { ActivityConfig, ActivityKind, PageRef, PageState, RecognitionResult, TaskStatus, TicketGaugeReading, TicketUnknownReason } from '../types/device'
import { normalizeError, type AppCore } from './useAppCore'
import type { Screen } from './useScreen'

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

export const labelsFor = (kind: ActivityKind | undefined): Record<PageState, string> => kind === 'hardExploration' ? { ...pageLabels, stageEntry: '探索地图第 28 章入口' } : pageLabels
export const pageRefKey = (page: PageRef) => `${page.kind}:${page.value}`

export function useActivityTask(core: AppCore, screen: Screen) {
  const { appState, busy, setStatus, runOperation } = core
  const { showScreenshot } = screen
  let activityTimer: number | null = null
  const selectedConfigId = ref('')
  const targetRuns = ref(1)
  const resumePreview = ref<RecognitionResult | null>(null)
  const recognitionPreview = ref<RecognitionResult | null>(null)
  const explorationPreview = computed(() => recognitionPreview.value?.explorationPreview)
  const ticketReading = ref<TicketGaugeReading | null>(null)
  const nowMs = ref(Date.now())
  let clockTimer: number | null = null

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
  const selectedConfig = computed(() => appState.value.activityConfigs.find((item) => item.id === selectedConfigId.value) ?? null)
  const sessionConfig = computed(() => appState.value.activityConfigs.find((item) => item.id === (appState.value.activitySession.configId || selectedConfigId.value)) ?? null)

  function pageRefLabel(page: PageRef | null | undefined, config: ActivityConfig | null = sessionConfig.value): string {
    if (!page) return '—'
    if (page.kind === 'state') return labelsFor(config?.kind)[page.value]
    return config?.navigation.pages.find((item) => item.id === page.value)?.name ?? page.value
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

  function resetRecognition() {
    resumePreview.value = null
    recognitionPreview.value = null
  }

  onMounted(() => {
    clockTimer = window.setInterval(() => { nowMs.value = Date.now() }, 1000)
  })
  onBeforeUnmount(() => {
    if (clockTimer) window.clearInterval(clockTimer)
    cancelActivityStep()
  })

  return {
    selectedConfigId,
    targetRuns,
    resumePreview,
    recognitionPreview,
    explorationPreview,
    ticketReading,
    ticketVerdictText,
    ticketReadingExpired,
    ticketSwitchAllowed,
    selectedConfig,
    sessionConfig,
    pageRefLabel,
    maxTargetRuns,
    loopExplorationConfigId,
    loopRaidConfigId,
    loopExplorationRuns,
    loopRaidRunsPerRound,
    loopMaxMinutes,
    loopSettingsLocked,
    loopExplorationConfigs,
    loopRaidConfigs,
    loopBudgetError,
    farmingLoop,
    loopTicketText,
    loopTotals,
    targetRunsError,
    taskStatusLabels,
    handleReadTickets,
    previewCalibration,
    cancelActivityStep,
    scheduleActivityStep,
    handleStartActivity,
    handleStartFarmingLoop,
    handlePauseActivity,
    handleStopActivity,
    handleResumePreview,
    handleResumeConfirm,
    resetRecognition,
  }
}

export type ActivityTask = ReturnType<typeof useActivityTask>
