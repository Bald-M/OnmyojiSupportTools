<script setup lang="ts">
import { onMounted } from 'vue'

import NotificationSettingsCard from './components/NotificationSettings.vue'
import AppHeader from './components/AppHeader.vue'
import DeviceToolbar from './components/DeviceToolbar.vue'
import ScreenPanel from './components/ScreenPanel.vue'
import InspectorPanel from './components/InspectorPanel.vue'
import CalibrationCard from './components/CalibrationCard.vue'
import TaskControlCard from './components/TaskControlCard.vue'
import FarmingLoopCard from './components/FarmingLoopCard.vue'
import TicketGaugeCard from './components/TicketGaugeCard.vue'
import StatusBar from './components/StatusBar.vue'
import { provideAppContext } from './composables/appContext'

const { core, device } = provideAppContext()
const { appState, busy } = core
const { saveNotificationSettings, handleTestNotification } = device

onMounted(() => {
  void device.initialize()
})
</script>

<template>
  <main class="app-shell">
    <AppHeader />

    <DeviceToolbar />

    <section class="workspace" :aria-busy="Boolean(busy)">
      <ScreenPanel />

      <InspectorPanel />
    </section>

    <section class="panel activity-panel" aria-labelledby="activity-title">
      <div class="panel-header">
        <div><h2 id="activity-title">活动校准与自动挑战</h2><p>支持结界突破与困难第 28 章探索；按成功结算计数（突破最多 30 次，探索最多 200 次），失败不会增加完成次数。</p></div>
        <span class="version-badge">配置 v2</span>
      </div>
      <div class="activity-grid">
        <CalibrationCard />
        <TaskControlCard />
        <FarmingLoopCard />
        <TicketGaugeCard />
        <NotificationSettingsCard
          :notification="appState.notification"
          :disabled="Boolean(busy)"
          @save="saveNotificationSettings"
          @test="handleTestNotification"
        />
      </div>
    </section>

    <StatusBar />
  </main>
</template>
