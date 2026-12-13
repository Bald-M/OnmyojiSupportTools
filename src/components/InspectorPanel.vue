<script setup lang="ts">
import { MousePointerClick } from '@lucide/vue'

import { useAppContext } from '../composables/appContext'

const { core, screen, device } = useAppContext()
const { appState, busy } = core
const { imageSize, selectedPoint, selectedTarget, hasVisualFrame, canTap, tapCountdown, createRectFromPoint, normalizeKeyboardRect, handleTap, handleCancelTap } = screen
const { saveClickConfiguration } = device
</script>

<template>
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
    <button v-if="busy === 'tap'" class="button secondary tap-button" type="button" @click="handleCancelTap">取消点击（最多 {{ tapCountdown }} ms）</button>

    <p class="safety-note">
      点击截图只会选择坐标；只有按下此按钮后才会操作设备。
    </p>
  </aside>
</template>
