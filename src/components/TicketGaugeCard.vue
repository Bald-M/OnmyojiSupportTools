<script setup lang="ts">
import { useAppContext } from '../composables/appContext'

const { core, screen, task, calibration } = useAppContext()
const { busy } = core
const { canCapture, hasVisualFrame, selectedRect } = screen
const { selectedConfigId, ticketReading, ticketVerdictText, ticketReadingExpired, ticketSwitchAllowed, handleReadTickets } = task
const { draftConfig, gaugeSourceName, addGaugeFeature, recordGaugeReading, removeGaugeSource } = calibration
</script>

<template>
  <div class="activity-card">
    <h3>挑战券门禁</h3>
    <p class="safety-note">只读判定挑战券是否已满（30/30），不读出具体张数，也不切换任务。券数显示在不同页面位置不同，请按页面分别校准；每个页面都要在 29/30 和 30/30 时各记录一次读数。</p>
    <label for="gauge-source">来源页面</label>
    <input id="gauge-source" v-model="gaugeSourceName" type="text" />
    <div class="activity-actions">
      <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addGaugeFeature('pageFeatures')">添加页面特征</button>
      <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addGaugeFeature('anchorFeatures')">添加券图标锚点</button>
      <button class="button secondary" type="button" :disabled="!hasVisualFrame || Boolean(busy)" @click="recordGaugeReading('oneBelowFull')">记录 29/30 读数</button>
      <button class="button secondary" type="button" :disabled="!hasVisualFrame || Boolean(busy)" @click="recordGaugeReading('full')">记录 30/30 读数</button>
      <button class="button secondary" type="button" :disabled="!hasVisualFrame || Boolean(busy)" @click="recordGaugeReading('otherCounts')">记录其他张数读数</button>
    </div>
    <p class="safety-note">读数区域只框券数数字；第二次记录自动沿用第一次的区域。20/30、10/30 等与 30/30 只差一位数字的张数在 4×4 特征下可能接近满额，建议在这些张数时各点一次“记录其他张数读数”，满额判定会避开它们。校准后点“保存配置”。</p>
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
</template>
