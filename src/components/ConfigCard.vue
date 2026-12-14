<script setup lang="ts">
import { useAppContext } from '../composables/appContext'
import { pageRefKey } from '../composables/useActivityTask'

const { core, task, calibration } = useAppContext()
const { appState, busy } = core
const { selectedConfigId, recognitionPreview, explorationPreview, selectedConfig, sessionConfig, pageRefLabel, previewCalibration } = task
const { handleConfigSelection, deleteCalibration, duplicateCalibration, exportCalibration, importCalibration } = calibration
</script>

<template>
  <div class="activity-card">
    <h3>活动配置</h3>
    <label for="calibration-config">已保存配置</label>
    <select id="calibration-config" v-model="selectedConfigId" :disabled="Boolean(busy) || !['idle', 'paused'].includes(appState.activitySession.status)" @change="handleConfigSelection">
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
  </div>
</template>
