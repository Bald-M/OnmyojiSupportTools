<script setup lang="ts">
import { useAppContext } from '../composables/appContext'

const { core, task } = useAppContext()
const { appState } = core
const { loopExplorationConfigId, loopRaidConfigId, loopExplorationRuns, loopRaidRunsPerRound, loopMaxMinutes, loopSettingsLocked, loopExplorationConfigs, loopRaidConfigs, loopBudgetError, farmingLoop, loopTicketText, loopTotals, handleStartFarmingLoop } = task
</script>

<template>
  <div class="activity-card">
    <h3>绘卷循环</h3>
    <p class="safety-note"><strong>本机 ADB 活动设备</strong> {{ appState.activeDeviceSerial || '未选择' }}<br />使用 UU 远程时，请在被控 Windows 上同时运行本工具和 MuMu。UU 只用于查看和操作桌面。</p>
    <p class="safety-note">每刷完一章回到探索地图，连续两帧确认挑战券已满才切到结界突破。本轮突破完成后返回探索地图继续探索。券数无法确定、页面不明或达到时限时暂停。不会购买体力或挑战券。</p>
    <p class="safety-note">请在游戏内确认活动仍可获取碎片。成功次数只表示流程进度，绘卷碎片掉落未知，请在游戏内核对并手动捐献。</p>
    <label for="loop-exploration-config">困难第 28 章探索配置</label>
    <select id="loop-exploration-config" v-model="loopExplorationConfigId" :disabled="loopSettingsLocked">
      <option value="" disabled>选择探索配置</option>
      <option v-for="config in loopExplorationConfigs" :key="config.id" :value="config.id">{{ config.name }}</option>
    </select>
    <label for="loop-raid-config">结界突破配置</label>
    <select id="loop-raid-config" v-model="loopRaidConfigId" :disabled="loopSettingsLocked">
      <option value="" disabled>选择结界突破配置</option>
      <option v-for="config in loopRaidConfigs" :key="config.id" :value="config.id">{{ config.name }}</option>
    </select>
    <label for="loop-exploration-runs">探索成功次数上限</label>
    <input id="loop-exploration-runs" v-model.number="loopExplorationRuns" :disabled="loopSettingsLocked" type="number" min="1" max="200" step="1" />
    <label for="loop-raid-runs">每轮突破成功次数</label>
    <input id="loop-raid-runs" v-model.number="loopRaidRunsPerRound" :disabled="loopSettingsLocked" type="number" min="1" max="30" step="1" />
    <label for="loop-max-minutes">总时长上限（分钟）</label>
    <input id="loop-max-minutes" v-model.number="loopMaxMinutes" :disabled="loopSettingsLocked" type="number" min="1" max="600" step="1" />
    <p v-if="loopBudgetError" class="field-error" role="alert">{{ loopBudgetError }}</p>
    <dl v-if="farmingLoop && loopTotals" class="frame-meta">
      <div><dt>当前阶段</dt><dd>{{ farmingLoop.phase === 'exploration' ? '困难第 28 章探索' : '结界突破' }}</dd></div>
      <div><dt>探索成功</dt><dd>{{ loopTotals.exploration }} / {{ farmingLoop.explorationTarget }}</dd></div>
      <div><dt>突破成功</dt><dd>{{ loopTotals.raid }}（第 {{ farmingLoop.raidRounds }} 轮）</dd></div>
      <div><dt>上次读券（探索地图）</dt><dd>{{ loopTicketText }}</dd></div>
    </dl>
    <div class="activity-actions">
      <button data-testid="farming-loop-start" class="button primary" type="button" :disabled="loopSettingsLocked" @click="handleStartFarmingLoop">开始循环</button>
    </div>
    <p class="safety-note">暂停、恢复和停止使用上方“任务控制”中的按钮。</p>
  </div>
</template>
