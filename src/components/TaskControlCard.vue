<script setup lang="ts">
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { NativeSelect } from '@/components/ui/native-select'
import { useAppContext } from '../composables/appContext'

const { core, task, calibration } = useAppContext()
const { appState, busy } = core
const { selectedConfigId, targetRuns, resumePreview, sessionConfig, pageRefLabel, maxTargetRuns, targetRunsError, taskStatusLabels, handleStartActivity, handlePauseActivity, handleStopActivity, handleResumePreview, handleResumeConfirm } = task
const { handleConfigSelection } = calibration
</script>

<template>
  <Card class="gap-3 py-4">
    <CardHeader class="px-4">
      <CardTitle class="text-sm">任务控制</CardTitle>
    </CardHeader>
    <CardContent class="grid gap-3 px-4">
      <div class="grid gap-1.5">
        <Label for="activity-config">活动配置</Label>
        <NativeSelect id="activity-config" v-model="selectedConfigId" :disabled="Boolean(busy) || !['idle', 'paused'].includes(appState.activitySession.status)" @change="handleConfigSelection">
          <option value="" disabled>选择已保存配置</option>
          <option v-for="config in appState.activityConfigs" :key="config.id" :value="config.id">{{ config.name }}</option>
        </NativeSelect>
        <p v-if="appState.activitySession.status === 'paused' && sessionConfig" class="m-0 text-xs leading-relaxed text-muted-foreground">
          暂停时选择配置只用于校准。重新识别和恢复仍使用“{{ sessionConfig.name }}”。
        </p>
      </div>
      <div class="grid gap-1.5">
        <Label for="target-runs">目标成功次数</Label>
        <Input id="target-runs" v-model="targetRuns" type="number" min="1" :max="maxTargetRuns" step="1" aria-describedby="target-runs-help target-runs-error" :aria-invalid="Boolean(targetRunsError)" />
        <p id="target-runs-help" class="m-0 text-xs leading-relaxed text-muted-foreground">按成功结算计数；失败不计次。结界突破受挑战券持有上限 30 限制，困难第 28 章探索最多 200 次。</p>
        <p v-if="targetRunsError" id="target-runs-error" class="m-0 text-xs text-destructive" role="alert">{{ targetRunsError }}</p>
      </div>
      <dl class="m-0 grid grid-cols-2 gap-x-4 gap-y-2.5 rounded-lg bg-muted p-3">
        <div><dt class="text-xs text-muted-foreground">任务状态</dt><dd class="m-0 text-sm font-medium">{{ taskStatusLabels[appState.activitySession.status] }}</dd></div>
        <div><dt class="text-xs text-muted-foreground">完成次数</dt><dd class="m-0 text-sm font-medium">{{ appState.activitySession.completedRuns }} / {{ appState.activitySession.targetRuns || targetRuns }}</dd></div>
        <div><dt class="text-xs text-muted-foreground">当前页面</dt><dd class="m-0 text-sm font-medium">{{ pageRefLabel(appState.activitySession.currentPage) }}</dd></div>
        <div><dt class="text-xs text-muted-foreground">页面跳转</dt><dd class="m-0 text-sm font-medium">{{ appState.activitySession.navigation ? `第 ${appState.activitySession.navigation.steps} 步 → ${pageRefLabel(appState.activitySession.navigation.expected)}` : '—' }}</dd></div>
        <div><dt class="text-xs text-muted-foreground">重试</dt><dd class="m-0 text-sm font-medium">{{ appState.activitySession.retryCount }} / 3</dd></div>
        <div><dt class="text-xs text-muted-foreground">画面</dt><dd class="m-0 text-sm font-medium">{{ appState.activitySession.lastEvent?.kind === 'waitingForStableFrame' ? '等待稳定' : appState.activitySession.lastEvent?.kind === 'waitingForTransition' ? '等待过场' : '—' }}</dd></div>
        <div class="col-span-2"><dt class="text-xs text-muted-foreground">暂停原因</dt><dd class="m-0 text-sm font-medium">{{ appState.activitySession.pauseReason?.message || '—' }}</dd></div>
      </dl>
      <div class="flex flex-wrap gap-2">
        <Button data-testid="activity-start" :disabled="appState.activitySession.status !== 'idle' || Boolean(busy)" @click="handleStartActivity">开始</Button>
        <Button variant="outline" :disabled="['idle','paused','completed','failed'].includes(appState.activitySession.status) || Boolean(busy)" @click="handlePauseActivity">暂停</Button>
        <Button v-if="appState.activitySession.status === 'paused'" variant="outline" :disabled="Boolean(busy)" @click="handleResumePreview">重新识别</Button>
        <Button v-if="appState.activitySession.status === 'paused' && resumePreview?.matchedPage" :disabled="Boolean(busy)" @click="handleResumeConfirm">确认恢复</Button>
        <Button variant="outline" :disabled="appState.activitySession.status === 'idle' || Boolean(busy)" @click="handleStopActivity">停止</Button>
      </div>
      <p class="m-0 text-xs leading-relaxed text-muted-foreground">本工具不承诺规避或绕过游戏检测、风控或服务条款；请遵守适用规则。</p>
    </CardContent>
  </Card>
</template>
