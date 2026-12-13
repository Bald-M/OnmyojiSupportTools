<script setup lang="ts">
import { useAppContext } from '../composables/appContext'
import { pageRefKey } from '../composables/useActivityTask'

const { core, task, calibration } = useAppContext()
const { appState, busy } = core
const { selectedConfigId, targetRuns, resumePreview, recognitionPreview, explorationPreview, selectedConfig, sessionConfig, pageRefLabel, maxTargetRuns, targetRunsError, taskStatusLabels, previewCalibration, handleStartActivity, handlePauseActivity, handleStopActivity, handleResumePreview, handleResumeConfirm } = task
const { handleConfigSelection, deleteCalibration, duplicateCalibration, exportCalibration, importCalibration } = calibration
</script>

<template>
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
</template>
