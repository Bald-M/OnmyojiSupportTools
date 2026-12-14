import { computed, onBeforeUnmount, reactive, ref, shallowRef } from 'vue'

import { calculateContainedImageRect, mapClientPointToImage } from '../lib/coordinates'
import { captureScreen, tapScreen, cancelPendingClick } from '../lib/device'
import type { ClickTarget } from '../types/device'
import type { AppCore } from './useAppCore'

type ResizeHandle = 'n' | 'ne' | 'e' | 'se' | 's' | 'sw' | 'w' | 'nw'

export function useScreen(core: AppCore, onCleared: () => void) {
  const { appState, busy, setStatus, runOperation } = core
  const screenshotUrl = shallowRef<string | null>(null)
  const screenshotStage = ref<HTMLElement | null>(null)
  const imageSize = reactive({ width: 0, height: 0 })
  const stageSize = reactive({ width: 0, height: 0 })

  const selectedPoint = reactive<{ x: number | null; y: number | null }>({
    x: null,
    y: null,
  })

  const selectedTarget = ref<ClickTarget | null>(null)
  const resizeHandles: ResizeHandle[] = ['n', 'ne', 'e', 'se', 's', 'sw', 'w', 'nw']
  const selectionMode = ref<'point' | 'rect'>('point')
  let edit: { pointerId: number; start: { x: number; y: number }; original: Extract<ClickTarget, { kind: 'rect' }> | null; handle: ResizeHandle | 'move' | 'create'; clientStart: { x: number; y: number } } | null = null
  let suppressStageClick = false
  let tapCountdownTimer: number | null = null
  const tapCountdown = ref(0)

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

  function clearScreenshot() {
    endSelectionEdit()
    onCleared()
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

  function showScreenshot(bytes: Uint8Array) {
    clearScreenshot()
    screenshotUrl.value = URL.createObjectURL(new Blob([bytes.slice().buffer], { type: 'image/png' }))
  }

  function handleCapture() {
    void runOperation('capture', captureScreen, (bytes) => {
      showScreenshot(bytes)
      setStatus('success', '截图已获取，请在画面中选择坐标。')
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
    tapCountdown.value = appState.value.clickSettings.delayMaximumMs ?? 0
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

  function handleCancelTap() {
    void cancelPendingClick()
    setStatus('neutral', '已请求取消待执行点击。')
  }

  onBeforeUnmount(() => {
    if (tapCountdownTimer) window.clearInterval(tapCountdownTimer)
    clearScreenshot()
  })

  return {
    screenshotUrl,
    screenshotStage,
    imageSize,
    stageSize,
    selectedPoint,
    selectedTarget,
    resizeHandles,
    selectionMode,
    tapCountdown,
    canCapture,
    hasVisualFrame,
    canTap,
    markerStyle,
    selectionStyle,
    selectionControlsStyle,
    clearScreenshot,
    selectedRect,
    createRectFromPoint,
    normalizeKeyboardRect,
    showScreenshot,
    handleCapture,
    handleImageLoad,
    syncStageSize,
    handleStageClick,
    endSelectionEdit,
    handleStagePointerDown,
    handleStagePointerMove,
    handleStagePointerUp,
    changeSelectionMode,
    handleTap,
    handleCancelTap,
  }
}

export type Screen = ReturnType<typeof useScreen>
