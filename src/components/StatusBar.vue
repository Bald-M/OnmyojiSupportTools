<script setup lang="ts">
import { CheckCircle2, CircleAlert, RefreshCw } from '@lucide/vue'

import { useAppContext } from '../composables/appContext'

const { core } = useAppContext()
const { busy, status } = core
</script>

<template>
  <footer
    class="status-bar flex min-h-10 items-center gap-2 border-t px-5 py-2 text-xs"
    :class="{
      'bg-(--success-surface) text-success': status.tone === 'success',
      'bg-(--error-surface) text-destructive': status.tone === 'error',
      'bg-card text-muted-foreground': status.tone !== 'success' && status.tone !== 'error',
    }"
    aria-live="polite"
  >
    <CheckCircle2 v-if="status.tone === 'success'" class="shrink-0" :size="17" aria-hidden="true" />
    <CircleAlert v-else-if="status.tone === 'error'" class="shrink-0" :size="17" aria-hidden="true" />
    <RefreshCw v-else-if="busy" :size="17" class="spinning shrink-0" aria-hidden="true" />
    <span class="min-w-0 wrap-anywhere">{{ status.message }}</span>
    <span v-if="status.recovery" class="ml-auto min-w-0 opacity-85 wrap-anywhere">{{ status.recovery }}</span>
  </footer>
</template>
