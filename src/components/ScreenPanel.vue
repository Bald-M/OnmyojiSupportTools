<script setup lang="ts">
import { Camera, MonitorSmartphone, Video, Square, Move } from '@lucide/vue'
import { onBeforeUnmount, onMounted } from 'vue'

import { Button } from '@/components/ui/button'
import { useAppContext } from '../composables/appContext'

const { core, screen, calibration, preview } = useAppContext()
const { appState, busy } = core
const { screenshotUrl, screenshotStage, selectedTarget, resizeHandles, selectionMode, canCapture, hasVisualFrame, markerStyle, selectionStyle, selectionControlsStyle, handleCapture, handleImageLoad, syncStageSize, handleStageClick, endSelectionEdit, handleStagePointerDown, handleStagePointerMove, handleStagePointerUp, changeSelectionMode } = screen
const { highlightedItem, highlightStyle } = calibration
const { previewCanvas, previewAverageFps, previewFrameCount, handlePreviewToggle } = preview

let stageResizeObserver: ResizeObserver | null = null

onMounted(() => {
  syncStageSize()
  if (window.ResizeObserver && screenshotStage.value) {
    stageResizeObserver = new ResizeObserver(syncStageSize)
    stageResizeObserver.observe(screenshotStage.value)
  }
})
onBeforeUnmount(() => {
  stageResizeObserver?.disconnect()
})
</script>

<template>
  <article class="screenshot-panel grid min-h-0 min-w-0 grid-rows-[auto_auto_minmax(0,1fr)] overflow-hidden rounded-xl border bg-card shadow-sm">
    <div class="flex min-h-15 items-center justify-between gap-4 border-b px-3.5 py-2.5">
      <div>
        <h2 class="text-sm font-semibold">设备画面</h2>
        <p class="mt-0.5 text-xs text-muted-foreground">{{ appState.activeDeviceSerial || '选择设备后获取截图' }}</p>
        <p v-if="appState.previewDeviceSerial && previewAverageFps !== null" class="mt-0.5 text-xs text-muted-foreground" data-testid="preview-fps">
          已绘制 {{ previewFrameCount }} 帧 · 平均 {{ previewAverageFps.toFixed(1) }} FPS
        </p>
      </div>
      <div class="flex gap-2">
        <Button
          data-testid="preview-button"
          variant="outline"
          type="button"
          :disabled="!appState.activeDeviceSerial || Boolean(busy)"
          @click="handlePreviewToggle"
        >
          <Square v-if="appState.previewDeviceSerial" aria-hidden="true" />
          <Video v-else aria-hidden="true" />
          {{ busy === 'preview' ? '处理中…' : appState.previewDeviceSerial ? '停止预览' : '实时预览' }}
        </Button>
        <Button
          data-testid="capture-button"
          type="button"
          :disabled="!canCapture"
          @click="handleCapture"
        >
          <Camera aria-hidden="true" />
          {{ busy === 'capture' ? '正在截图…' : '刷新截图' }}
        </Button>
      </div>
    </div>

    <div class="flex flex-wrap items-center gap-2 p-2" aria-label="选区编辑模式">
      <Button variant="outline" size="sm" class="aria-pressed:outline-2 aria-pressed:outline-solid aria-pressed:outline-(--accent)" type="button" :aria-pressed="selectionMode === 'point'" :disabled="!hasVisualFrame || Boolean(busy)" @click="changeSelectionMode('point')">选择单点</Button>
      <Button variant="outline" size="sm" class="aria-pressed:outline-2 aria-pressed:outline-solid aria-pressed:outline-(--accent)" type="button" :aria-pressed="selectionMode === 'rect'" :disabled="!hasVisualFrame || Boolean(busy)" @click="changeSelectionMode('rect')">创建区域</Button>
      <span class="text-xs text-muted-foreground">拖动画面框选；拖动区域或中心十字移动，边角手柄缩放。小选区手柄在外围。</span>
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
</template>
