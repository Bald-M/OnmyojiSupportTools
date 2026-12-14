<script setup lang="ts">
import { ticketGaugeHint } from '../lib/calibration-hints'
import { useAppContext } from '../composables/appContext'

const { core, screen, calibration } = useAppContext()
const { busy } = core
const { hasVisualFrame, selectedRect } = screen
const { draftConfig, gaugeSourceName, addGaugeFeature, recordGaugeReading, removeGaugeSource } = calibration
</script>

<template>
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
  </div>
</template>
