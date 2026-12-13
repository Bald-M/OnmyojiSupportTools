import { onBeforeUnmount, ref } from 'vue'

import { getPreviewFault, startPreview, stopPreview, reportPreviewError, type PreviewEnd } from '../lib/device'
import { H264CanvasDecoder } from '../lib/h264'
import type { AppState, FrameSummary, PreviewFault } from '../types/device'
import type { AppCore } from './useAppCore'
import type { Screen } from './useScreen'

export function usePreview(core: AppCore, screen: Screen, applyState: (state: AppState) => void) {
  const { appState, setStatus, runOperation } = core
  const { imageSize, clearScreenshot, syncStageSize } = screen
  const previewCanvas = ref<HTMLCanvasElement | null>(null)
  let previewDecoder: H264CanvasDecoder | null = null
  let previewFault: PreviewFault | null = null
  const previewAverageFps = ref<number | null>(null)
  const previewFrameCount = ref(0)
  let previewFailurePending = false

  // Frame events can still be queued after a stop; only the session being started or shown may set the surface.
  let previewSessionOpen = false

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

  async function loadPreviewFault() {
    previewFault = await getPreviewFault().catch(() => null)
  }

  onBeforeUnmount(closePreviewDecoder)

  return {
    previewCanvas,
    previewAverageFps,
    previewFrameCount,
    closePreviewDecoder,
    handlePreviewToggle,
    loadPreviewFault,
  }
}

export type Preview = ReturnType<typeof usePreview>
