<script setup lang="ts">
import { FolderOpen, PlugZap, RefreshCw } from '@lucide/vue'

import { useAppContext } from '../composables/appContext'

const { core, screen, device } = useAppContext()
const { appState, busy } = core
const { tapCountdown, handleCancelTap } = screen
const { endpointHost, endpointPort, adbSourceLabels, deviceStatusLabels, onlineDevices, chooseAdb, handleAdbChange, handleDeviceChange, handleRefreshDevices, handleConnect } = device
</script>

<template>
  <section class="device-toolbar" aria-label="设备连接">
    <div class="toolbar-field toolbar-field-wide">
      <label for="adb-path">ADB</label>
      <select
        id="adb-path"
        :value="appState.selectedAdb?.path ?? ''"
        :disabled="Boolean(busy)"
        @change="handleAdbChange"
      >
        <option value="" disabled>选择检测到的 ADB</option>
        <option v-for="candidate in appState.adbCandidates" :key="candidate.path" :value="candidate.path">
          {{ adbSourceLabels[candidate.source] }} · {{ candidate.version }} · {{ candidate.path }}
        </option>
      </select>
      <button class="button secondary" type="button" :disabled="Boolean(busy)" @click="chooseAdb">
        <FolderOpen :size="17" aria-hidden="true" />
        选择文件
      </button>
    </div>

    <div class="toolbar-field">
      <label for="device-select">活动设备</label>
      <select
        id="device-select"
        :value="appState.activeDeviceSerial ?? ''"
        :disabled="!appState.selectedAdb || Boolean(busy)"
        @change="handleDeviceChange"
      >
        <option value="" disabled>{{ onlineDevices.length ? '选择在线设备' : '没有在线设备' }}</option>
        <option v-for="device in onlineDevices" :key="device.serial" :value="device.serial">
          {{ device.displayName }} · {{ deviceStatusLabels[device.status] }}
        </option>
      </select>
      <button
        class="icon-button"
        type="button"
        aria-label="刷新设备列表"
        :disabled="!appState.selectedAdb || Boolean(busy)"
        @click="handleRefreshDevices"
      >
        <RefreshCw :size="18" :class="{ spinning: busy === 'devices' }" aria-hidden="true" />
      </button>
      <button v-if="busy === 'tap'" class="button secondary tap-button" type="button" @click="handleCancelTap">取消点击（最多 {{ tapCountdown }} ms）</button>
    </div>

    <form class="toolbar-field endpoint-field" @submit.prevent="handleConnect">
      <label for="endpoint-host">手动连接</label>
      <input id="endpoint-host" v-model="endpointHost" type="text" inputmode="decimal" aria-label="设备 IP 地址" />
      <span class="endpoint-separator" aria-hidden="true">:</span>
      <input
        id="endpoint-port"
        v-model="endpointPort"
        class="port-input"
        type="number"
        min="1"
        max="65535"
        placeholder="端口"
        aria-label="设备端口"
      />
      <button class="button secondary" type="submit" :disabled="!appState.selectedAdb || Boolean(busy)">
        <PlugZap :size="17" aria-hidden="true" />
        连接
      </button>
    </form>
  </section>
</template>
