<script setup lang="ts">
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { NativeSelect } from '@/components/ui/native-select'
import { useAppContext } from '../composables/appContext'

const { core, task } = useAppContext()
const { appState } = core
const { loopExplorationConfigId, loopRaidConfigId, loopExplorationRuns, loopRaidRunsPerRound, loopMaxMinutes, loopSettingsLocked, loopExplorationConfigs, loopRaidConfigs, loopBudgetError, farmingLoop, loopTicketText, loopTotals, handleStartFarmingLoop } = task
</script>

<template>
  <Card class="gap-3 py-4">
    <CardHeader class="px-4">
      <CardTitle class="text-sm">绘卷循环</CardTitle>
    </CardHeader>
    <CardContent class="grid gap-3 px-4">
      <div class="grid gap-1.5 text-xs leading-relaxed text-muted-foreground">
        <p class="m-0"><strong class="text-foreground">本机 ADB 活动设备</strong> {{ appState.activeDeviceSerial || '未选择' }}<br />使用 UU 远程时，请在被控 Windows 上同时运行本工具和 MuMu。UU 只用于查看和操作桌面。</p>
        <p class="m-0">每刷完一章回到探索地图，连续两帧确认挑战券已满才切到结界突破。本轮突破完成后返回探索地图继续探索。券数无法确定、页面不明或达到时限时暂停。不会购买体力或挑战券。</p>
        <p class="m-0">请在游戏内确认活动仍可获取碎片。成功次数只表示流程进度，绘卷碎片掉落未知，请在游戏内核对并手动捐献。</p>
      </div>
      <div class="grid gap-1.5">
        <Label for="loop-exploration-config">困难第 28 章探索配置</Label>
        <NativeSelect id="loop-exploration-config" v-model="loopExplorationConfigId" :disabled="loopSettingsLocked">
          <option value="" disabled>选择探索配置</option>
          <option v-for="config in loopExplorationConfigs" :key="config.id" :value="config.id">{{ config.name }}</option>
        </NativeSelect>
      </div>
      <div class="grid gap-1.5">
        <Label for="loop-raid-config">结界突破配置</Label>
        <NativeSelect id="loop-raid-config" v-model="loopRaidConfigId" :disabled="loopSettingsLocked">
          <option value="" disabled>选择结界突破配置</option>
          <option v-for="config in loopRaidConfigs" :key="config.id" :value="config.id">{{ config.name }}</option>
        </NativeSelect>
      </div>
      <div class="grid grid-cols-3 items-end gap-2">
        <div class="grid gap-1.5">
          <Label for="loop-exploration-runs" class="text-xs leading-snug">探索成功次数上限</Label>
          <Input id="loop-exploration-runs" v-model="loopExplorationRuns" :disabled="loopSettingsLocked" type="number" min="1" max="200" step="1" />
        </div>
        <div class="grid gap-1.5">
          <Label for="loop-raid-runs" class="text-xs leading-snug">每轮突破成功次数</Label>
          <Input id="loop-raid-runs" v-model="loopRaidRunsPerRound" :disabled="loopSettingsLocked" type="number" min="1" max="30" step="1" />
        </div>
        <div class="grid gap-1.5">
          <Label for="loop-max-minutes" class="text-xs leading-snug">总时长上限（分钟）</Label>
          <Input id="loop-max-minutes" v-model="loopMaxMinutes" :disabled="loopSettingsLocked" type="number" min="1" max="600" step="1" />
        </div>
      </div>
      <p v-if="loopBudgetError" class="m-0 text-xs text-destructive" role="alert">{{ loopBudgetError }}</p>
      <dl v-if="farmingLoop && loopTotals" class="m-0 grid grid-cols-2 gap-x-4 gap-y-2.5 rounded-lg bg-muted p-3">
        <div><dt class="text-xs text-muted-foreground">当前阶段</dt><dd class="m-0 text-sm font-medium">{{ farmingLoop.phase === 'exploration' ? '困难第 28 章探索' : '结界突破' }}</dd></div>
        <div><dt class="text-xs text-muted-foreground">探索成功</dt><dd class="m-0 text-sm font-medium">{{ loopTotals.exploration }} / {{ farmingLoop.explorationTarget }}</dd></div>
        <div><dt class="text-xs text-muted-foreground">突破成功</dt><dd class="m-0 text-sm font-medium">{{ loopTotals.raid }}（第 {{ farmingLoop.raidRounds }} 轮）</dd></div>
        <div><dt class="text-xs text-muted-foreground">上次读券（探索地图）</dt><dd class="m-0 text-sm font-medium">{{ loopTicketText }}</dd></div>
      </dl>
      <Button data-testid="farming-loop-start" class="justify-self-start" :disabled="loopSettingsLocked" @click="handleStartFarmingLoop">开始循环</Button>
      <p class="m-0 text-xs leading-relaxed text-muted-foreground">暂停、恢复和停止使用上方“任务控制”中的按钮。</p>
    </CardContent>
  </Card>
</template>
