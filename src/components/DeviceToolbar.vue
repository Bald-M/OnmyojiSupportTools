<script setup lang="ts">
import { FolderOpen, PlugZap, RefreshCw } from '@lucide/vue'
import { nextTick, useTemplateRef, watch } from 'vue'

import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { NativeSelect } from '@/components/ui/native-select'
import { useAppContext } from '../composables/appContext'

const { core, device } = useAppContext()
const { appState, busy } = core
const { endpointHost, endpointPort, adbSourceLabels, deviceStatusLabels, onlineDevices, chooseAdb, handleAdbChange, handleDeviceChange, handleRefreshDevices, handleConnect } = device

// A choice the backend rejected leaves the state unchanged, so nothing re-renders the selects:
// put them back on the real ADB and active device once the operation ends.
const root = useTemplateRef<HTMLElement>('root')
watch(busy, async (operation) => {
  if (operation) return
  await nextTick()
  const adb = root.value?.querySelector<HTMLSelectElement>('#adb-path')
  const active = root.value?.querySelector<HTMLSelectElement>('#device-select')
  if (adb) adb.value = appState.value.selectedAdb?.path ?? ''
  if (active) active.value = appState.value.activeDeviceSerial ?? ''
})
</script>

<template>
  <section ref="root" aria-label="设备连接">
    <Card class="gap-3 py-4">
      <CardHeader class="px-4">
        <CardTitle class="text-sm">ADB 与设备</CardTitle>
      </CardHeader>
      <CardContent class="grid gap-3 px-4">
        <div class="grid grid-cols-[5rem_minmax(0,1fr)_auto] items-center gap-2">
          <Label for="adb-path">ADB</Label>
          <NativeSelect
            id="adb-path"
            :model-value="appState.selectedAdb?.path ?? ''"
            :disabled="Boolean(busy)"
            @change="handleAdbChange"
          >
            <option value="" disabled>选择检测到的 ADB</option>
            <option v-for="candidate in appState.adbCandidates" :key="candidate.path" :value="candidate.path">
              {{ adbSourceLabels[candidate.source] }} · {{ candidate.version }} · {{ candidate.path }}
            </option>
          </NativeSelect>
          <Button variant="outline" type="button" :disabled="Boolean(busy)" @click="chooseAdb">
            <FolderOpen aria-hidden="true" />
            选择文件
          </Button>
        </div>

        <div class="grid grid-cols-[5rem_minmax(0,1fr)_auto] items-center gap-2">
          <Label for="device-select">活动设备</Label>
          <NativeSelect
            id="device-select"
            :model-value="appState.activeDeviceSerial ?? ''"
            :disabled="!appState.selectedAdb || Boolean(busy)"
            @change="handleDeviceChange"
          >
            <option value="" disabled>{{ onlineDevices.length ? '选择在线设备' : '没有在线设备' }}</option>
            <option v-for="device in onlineDevices" :key="device.serial" :value="device.serial">
              {{ device.displayName }} · {{ deviceStatusLabels[device.status] }}
            </option>
          </NativeSelect>
          <Button
            variant="outline"
            size="icon"
            type="button"
            aria-label="刷新设备列表"
            :disabled="!appState.selectedAdb || Boolean(busy)"
            @click="handleRefreshDevices"
          >
            <RefreshCw :class="{ spinning: busy === 'devices' }" aria-hidden="true" />
          </Button>
        </div>

        <form class="grid grid-cols-[5rem_minmax(0,1fr)_auto_6rem_auto] items-center gap-2" @submit.prevent="handleConnect">
          <Label for="endpoint-host">手动连接</Label>
          <Input id="endpoint-host" v-model="endpointHost" type="text" inputmode="decimal" aria-label="设备 IP 地址" />
          <span class="text-muted-foreground" aria-hidden="true">:</span>
          <Input
            id="endpoint-port"
            v-model="endpointPort"
            type="number"
            min="1"
            max="65535"
            placeholder="端口"
            aria-label="设备端口"
          />
          <Button variant="outline" type="submit" :disabled="!appState.selectedAdb || Boolean(busy)">
            <PlugZap aria-hidden="true" />
            连接
          </Button>
        </form>
      </CardContent>
    </Card>
  </section>
</template>
