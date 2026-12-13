<script setup lang="ts">
import { MonitorSmartphone, OctagonX } from '@lucide/vue'
import { computed } from 'vue'

import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { useAppContext } from '../composables/appContext'

const emit = defineEmits<{ openSettings: [] }>()

const { core, task } = useAppContext()
const { appState, busy } = core
const { taskStatusLabels, handleStopActivity } = task

const activeDevice = computed(() => appState.value.devices.find((device) => device.serial === appState.value.activeDeviceSerial))
const session = computed(() => appState.value.activitySession)
</script>

<template>
  <header class="col-span-2 flex items-center gap-3 border-b border-border bg-card px-5 py-2.5" data-testid="top-bar">
    <MonitorSmartphone class="text-primary" :size="22" :stroke-width="1.8" aria-hidden="true" />
    <h1 class="m-0 text-base font-semibold tracking-tight">OnmyojiSupportTools</h1>
    <Badge variant="outline" class="text-muted-foreground">0.1.0 · 开发版</Badge>
    <div class="ml-auto flex items-center gap-3 text-sm">
      <span v-if="activeDevice" data-testid="top-bar-device">{{ activeDevice.displayName }}</span>
      <Button v-else variant="outline" size="sm" data-testid="top-bar-device" @click="emit('openSettings')">未选择设备</Button>
      <Badge :variant="session.status === 'idle' ? 'secondary' : 'default'" data-testid="top-bar-task">
        {{ taskStatusLabels[session.status] }}<template v-if="session.status !== 'idle'"> · {{ session.completedRuns }} / {{ session.targetRuns }}</template>
      </Badge>
      <Button
        variant="destructive"
        size="sm"
        class="dark:bg-destructive dark:text-background"
        data-testid="emergency-stop"
        :disabled="session.status === 'idle' || Boolean(busy)"
        @click="handleStopActivity"
      >
        <OctagonX aria-hidden="true" />
        紧急停止
      </Button>
    </div>
  </header>
</template>
