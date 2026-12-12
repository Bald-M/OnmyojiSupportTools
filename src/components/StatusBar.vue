<script setup lang="ts">
import { CheckCircle2, CircleAlert, RefreshCw } from '@lucide/vue'

import { useAppContext } from '../composables/appContext'

const { core } = useAppContext()
const { busy, status } = core
</script>

<template>
  <footer class="status-bar" :class="`status-${status.tone}`" aria-live="polite">
    <CheckCircle2 v-if="status.tone === 'success'" :size="17" aria-hidden="true" />
    <CircleAlert v-else-if="status.tone === 'error'" :size="17" aria-hidden="true" />
    <RefreshCw v-else-if="busy" :size="17" class="spinning" aria-hidden="true" />
    <span>{{ status.message }}</span>
    <span v-if="status.recovery" class="recovery">{{ status.recovery }}</span>
  </footer>
</template>
