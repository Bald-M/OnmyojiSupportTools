import { open, save } from '@tauri-apps/plugin-dialog'
import { computed, ref, shallowRef, watch } from 'vue'

import { pageCalibrationHint } from '../lib/calibration-hints'
import { calibrationGroups, type CalibrationItem } from '../lib/calibration-items'
import { calculateContainedImageRect } from '../lib/coordinates'
import { getAppAppState, activityCalibrationChecklist, calibrateActivityFeature, saveActivityConfig, deleteActivityConfig, duplicateActivityConfig, exportActivityConfig, importActivityConfig } from '../lib/device'
import type { ActivityConfig, ChecklistGroup, ChecklistItem, ActivityRect, PageRef, PageState, PopupScope, TicketGaugeSource } from '../types/device'
import { firstEmptyNumberField, normalizeError, type AppCore } from './useAppCore'
import type { Screen } from './useScreen'
import { labelsFor, pageRefKey, type ActivityTask } from './useActivityTask'

const realmRaidStates: PageState[] = ['activityEntry', 'stageEntry', 'challenge', 'opponent', 'battleReady', 'battling', 'reward', 'defeat']
const genericStates: PageState[] = ['activityEntry', 'stageEntry', 'challenge', 'battling', 'reward', 'returnChallenge']
const explorationStates: PageState[] = ['activityEntry', 'stageEntry', 'chapterEntry', 'chapterMap', 'battleReady', 'battling', 'reward', 'defeat']

export function useCalibration(core: AppCore, screen: Screen, task: ActivityTask) {
  const { appState, setStatus, runOperation } = core
  const { imageSize, stageSize, selectedRect } = screen
  const { selectedConfigId, resumePreview, recognitionPreview, ticketReading, selectedConfig, pageRefLabel, scheduleActivityStep } = task
  const activityName = ref('结界突破')
  const newConfigKind = ref<'realmRaid' | 'hardExploration'>('realmRaid')
  const popupName = ref('悬赏邀请')
  const markerName = ref('普通目标')
  const newPopupScopeKey = shallowRef('')
  const navigationPageName = ref('町中')
  const jumpFromKey = ref('')
  const jumpToKey = ref('')
  const selectedCalibrationState = ref<PageState>('activityEntry')
  const detailOpponentIndex = ref(0)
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
  const draftKind = computed(() => draftConfig.value?.kind ?? newConfigKind.value)
  const calibrationStates = computed(() => ({ generic: genericStates, realmRaid: realmRaidStates, hardExploration: explorationStates })[draftKind.value])
  const currentPageLabels = computed(() => labelsFor(draftKind.value))
  const currentPageHint = computed(() => pageCalibrationHint(draftKind.value, selectedCalibrationState.value))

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
    const empty = firstEmptyNumberField([
      ['全局延时下限', draft.clickDelay.minimumMs], ['全局延时上限', draft.clickDelay.maximumMs],
      ['全局按压下限', draft.pressDuration.minimumMs], ['全局按压上限', draft.pressDuration.maximumMs],
      ...(draft.kind === 'realmRaid' && draft.realmRaid ? [['连续失败暂停上限', draft.realmRaid.failureLimit] as [string, unknown]] : []),
      ...(draft.kind === 'hardExploration' && draft.exploration ? [['连续失败暂停上限', draft.exploration.failureLimit] as [string, unknown]] : []),
    ])
    if (empty) { setStatus('error', `“${empty}”未填写，配置没有保存。`, '填入数字后再保存'); return }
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

  return {
    activityName,
    newConfigKind,
    popupName,
    markerName,
    navigationPageName,
    jumpFromKey,
    jumpToKey,
    selectedCalibrationState,
    detailOpponentIndex,
    overrideDelayMinimum,
    overrideDelayMaximum,
    overridePressMinimum,
    overridePressMaximum,
    draftConfig,
    checklist,
    checklistGroups,
    checklistProgress,
    nextChecklistItem,
    checklistStatusText,
    isCurrentChecklistItem,
    selectChecklistItem,
    gaugeSourceName,
    calibrationStates,
    currentPageLabels,
    currentPageHint,
    pageOptions,
    jumpOptions,
    refreshScopeLabel,
    popupScopeLabel,
    popupScopeKey,
    editableGroups,
    highlightedItemKey,
    highlightedItem,
    highlightStyle,
    addCalibrationFeature,
    setCalibrationAction,
    addRealmRaidOpponentAction,
    setRealmRaidRefreshAction,
    addOpponentAvailabilityFeature,
    addRefreshAvailabilityFeature,
    addProgressRewardAction,
    addProgressRewardFeature,
    setOpponentAttackAction,
    addAttackRequirement,
    addExplorationChapterEntryFeature,
    addExplorationChapterRequirement,
    addExplorationTarget,
    addExplorationTargetFeature,
    addExplorationMarker,
    setExplorationSearchArea,
    addChapterEndFeature,
    setChapterEndAction,
    addPauseCondition,
    addPopupFeature,
    setPopupCloseAction,
    addGaugeFeature,
    recordGaugeReading,
    removeGaugeSource,
    addNavigationPageFeature,
    removeNavigationPage,
    setNavigationJump,
    removeNavigationJump,
    toggleCalibrationHighlight,
    removeCalibrationItem,
    replaceCalibrationItem,
    saveCalibration,
    handleConfigSelection,
    newCalibration,
    deleteCalibration,
    duplicateCalibration,
    exportCalibration,
    importCalibration,
    applyActionTimingOverride,
    setRequireStable,
    applyPopupTimingOverride,
  }
}
