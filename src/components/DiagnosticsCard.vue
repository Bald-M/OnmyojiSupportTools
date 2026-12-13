<script setup lang="ts">
import { confirm, save } from '@tauri-apps/plugin-dialog'
import { ref } from 'vue'

import { openDiagnosticsDirectory, exportDiagnostics } from '../lib/device'
import { useAppContext } from '../composables/appContext'
import { normalizeError } from '../composables/useAppCore'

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
  <div class="activity-card">
    <h3>诊断日志</h3>
    <p v-if="diagnosticsAvailable === false" class="field-error" role="status">诊断日志不可用；设备功能仍可使用</p>
    <div class="activity-actions">
      <button class="button secondary" type="button" :disabled="!diagnosticsAvailable || diagnosticsBusy" @click="handleOpenDiagnostics">打开日志目录</button>
      <button class="button secondary" type="button" :disabled="!diagnosticsAvailable || diagnosticsBusy" @click="handleExportDiagnostics">导出诊断日志</button>
    </div>
  </div>
</template>
