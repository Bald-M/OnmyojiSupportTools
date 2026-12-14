<script setup lang="ts">
import { confirm, save } from '@tauri-apps/plugin-dialog'
import { ref } from 'vue'

import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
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
  <Card class="gap-3 py-4">
    <CardHeader class="px-4">
      <CardTitle class="text-sm">诊断日志</CardTitle>
    </CardHeader>
    <CardContent class="grid gap-3 px-4">
      <p v-if="diagnosticsAvailable === false" class="m-0 text-xs text-destructive" role="status">诊断日志不可用；设备功能仍可使用</p>
      <div class="flex flex-wrap gap-2">
        <Button variant="outline" type="button" :disabled="!diagnosticsAvailable || diagnosticsBusy" @click="handleOpenDiagnostics">打开日志目录</Button>
        <Button variant="outline" type="button" :disabled="!diagnosticsAvailable || diagnosticsBusy" @click="handleExportDiagnostics">导出诊断日志</Button>
      </div>
    </CardContent>
  </Card>
</template>
