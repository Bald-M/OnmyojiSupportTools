<script setup lang="ts">
import { Crosshair, Play, Settings, SlidersHorizontal } from '@lucide/vue'
import { onMounted, ref } from 'vue'

import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import CalibrationCard from './components/CalibrationCard.vue'
import ConfigCard from './components/ConfigCard.vue'
import DeviceToolbar from './components/DeviceToolbar.vue'
import DiagnosticsCard from './components/DiagnosticsCard.vue'
import FarmingLoopCard from './components/FarmingLoopCard.vue'
import InspectorPanel from './components/InspectorPanel.vue'
import NotificationSettingsCard from './components/NotificationSettings.vue'
import ScreenPanel from './components/ScreenPanel.vue'
import StatusBar from './components/StatusBar.vue'
import TaskControlCard from './components/TaskControlCard.vue'
import TicketGaugeCard from './components/TicketGaugeCard.vue'
import TicketReadingCard from './components/TicketReadingCard.vue'
import TopBar from './components/TopBar.vue'
import { provideAppContext } from './composables/appContext'

const { core, device } = provideAppContext()
const { appState, busy } = core
const { saveNotificationSettings, handleTestNotification } = device

const views = [
  { value: 'run', label: '运行', icon: Play },
  { value: 'calibration', label: '校准', icon: SlidersHorizontal },
  { value: 'debug', label: '调试', icon: Crosshair },
  { value: 'settings', label: '设置', icon: Settings },
]
const view = ref('run')
const sidePanel = 'grid min-h-0 auto-rows-max content-start gap-3.5 overflow-y-auto data-[state=inactive]:hidden'

onMounted(() => {
  void device.initialize()
})
</script>

<template>
  <Tabs
    v-model="view"
    orientation="vertical"
    class="grid h-screen min-h-[620px] grid-cols-[auto_minmax(0,1fr)] grid-rows-[auto_minmax(0,1fr)_auto] gap-0 bg-background text-foreground"
  >
    <TopBar @open-settings="view = 'settings'" />

    <TabsList aria-label="视图" class="h-auto w-auto flex-col items-stretch justify-start gap-1 rounded-none border-r border-border bg-card p-2">
      <TabsTrigger
        v-for="item in views"
        :key="item.value"
        :value="item.value"
        class="h-auto flex-none flex-col gap-1 px-3 py-2.5 text-xs data-[state=active]:bg-secondary data-[state=active]:text-primary data-[state=active]:shadow-none dark:data-[state=active]:border-transparent dark:data-[state=active]:bg-secondary dark:data-[state=active]:text-primary"
      >
        <component :is="item.icon" aria-hidden="true" />
        {{ item.label }}
      </TabsTrigger>
    </TabsList>

    <!-- The device screen is shared by three views and stays mounted, so the live preview keeps its canvas. -->
    <main
      class="grid min-h-0 gap-3.5 p-3.5"
      :class="view === 'settings' ? 'grid-cols-1' : 'grid-cols-[minmax(0,1fr)_minmax(340px,400px)]'"
      :aria-busy="Boolean(busy)"
    >
      <ScreenPanel v-show="view !== 'settings'" />

      <TabsContent value="run" force-mount :class="sidePanel">
        <TaskControlCard />
        <FarmingLoopCard />
        <TicketReadingCard />
      </TabsContent>

      <TabsContent value="calibration" force-mount :class="sidePanel">
        <ConfigCard />
        <CalibrationCard />
        <TicketGaugeCard />
      </TabsContent>

      <TabsContent value="debug" force-mount :class="sidePanel">
        <InspectorPanel />
      </TabsContent>

      <TabsContent value="settings" force-mount :class="[sidePanel, 'mx-auto w-full max-w-3xl']">
        <div class="overflow-hidden rounded-xl border border-border">
          <DeviceToolbar />
        </div>
        <NotificationSettingsCard
          :notification="appState.notification"
          :disabled="Boolean(busy)"
          @save="saveNotificationSettings"
          @test="handleTestNotification"
        />
        <DiagnosticsCard />
      </TabsContent>
    </main>

    <StatusBar class="col-span-2" />
  </Tabs>
</template>
