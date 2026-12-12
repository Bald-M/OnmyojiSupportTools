<script setup lang="ts">
import { MonitorSmartphone } from '@lucide/vue'
import { confirm, save } from '@tauri-apps/plugin-dialog'
import { ref } from 'vue'

import { exportDiagnostics, openDiagnosticsDirectory } from '../lib/device'
import { normalizeError } from '../composables/useAppCore'
import { useAppContext } from '../composables/appContext'

const { core } = useAppContext()
const { diagnosticsAvailable, setStatus } = core

const diagnosticsBusy = ref(false)

async function handleOpenDiagnostics() {
  try {
    await openDiagnosticsDirectory()
  } catch (error) {
    const appError = normalizeError(error)
    setStatus('error', appError.message, appError.recovery ?? null)
  }
}

async function handleExportDiagnostics() {
  // The dialog plugin replaces window.confirm with an async version, so await the plugin API.
  if (!(await confirm('诊断日志已脱敏，但分享前仍请检查内容。是否继续导出？', { kind: 'warning' }))) return
  diagnosticsBusy.value = true
  try {
    const path = await save({ defaultPath: 'onmyoji-diagnostics.jsonl', filters: [{ name: '诊断日志', extensions: ['jsonl'] }] })
    if (!path) return
    await exportDiagnostics(path)
    setStatus('success', '诊断日志已导出。分享前请再次检查内容。')
  } catch (error) {
    const appError = normalizeError(error)
    setStatus('error', appError.message, appError.recovery ?? null)
  } finally {
    diagnosticsBusy.value = false
  }
}
</script>

<template>
  <header class="app-header">
    <div class="brand-mark" aria-hidden="true">
      <MonitorSmartphone :size="23" :stroke-width="1.8" />
    </div>
    <div>
      <h1>OnmyojiSupportTools</h1>
      <p>Android 模拟器坐标调试工具</p>
    </div>
    <div class="diagnostics-actions" aria-label="诊断日志">
      <span v-if="diagnosticsAvailable === false" role="status">诊断日志不可用；设备功能仍可使用</span>
      <button class="button secondary" type="button" :disabled="!diagnosticsAvailable || diagnosticsBusy" @click="handleOpenDiagnostics">打开日志目录</button>
      <button class="button secondary" type="button" :disabled="!diagnosticsAvailable || diagnosticsBusy" @click="handleExportDiagnostics">导出诊断日志</button>
      <span class="version-badge">0.1.0 · 开发版</span>
    </div>
  </header>
</template>
