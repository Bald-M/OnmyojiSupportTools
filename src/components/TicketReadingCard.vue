<script setup lang="ts">
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { useAppContext } from '../composables/appContext'

const { core, screen, task } = useAppContext()
const { busy } = core
const { canCapture } = screen
const { selectedConfigId, ticketReading, ticketVerdictText, ticketReadingExpired, ticketSwitchAllowed, handleReadTickets } = task
</script>

<template>
  <Card class="gap-3 py-4">
    <CardHeader class="px-4">
      <CardTitle class="text-sm">挑战券</CardTitle>
    </CardHeader>
    <CardContent class="grid gap-3 px-4">
      <p class="m-0 text-xs leading-relaxed text-muted-foreground">按所选活动配置的挑战券门禁读取当前画面，判断是否已满。门禁在“校准”视图中校准。</p>
      <Button data-testid="read-tickets" variant="outline" class="justify-self-start" :disabled="!selectedConfigId || !canCapture || Boolean(busy)" @click="handleReadTickets">读取挑战券</Button>
      <dl v-if="ticketReading" class="m-0 grid grid-cols-2 gap-x-4 gap-y-2.5" data-testid="ticket-reading">
        <div><dt class="text-xs text-muted-foreground">判定</dt><dd class="m-0 text-sm font-medium">{{ ticketVerdictText }}</dd></div>
        <div><dt class="text-xs text-muted-foreground">来源页面</dt><dd class="m-0 text-sm font-medium">{{ ticketReading.source || '—' }}</dd></div>
        <div><dt class="text-xs text-muted-foreground">证据</dt><dd class="m-0 text-sm font-medium">{{ ticketReadingExpired ? '已过期，请重新读取' : `有效至 ${new Date(ticketReading.expiresAt).toLocaleTimeString()}` }}</dd></div>
        <div><dt class="text-xs text-muted-foreground">可切换到结界突破</dt><dd class="m-0 text-sm font-medium">{{ ticketSwitchAllowed ? '是' : '否' }}</dd></div>
        <div v-if="ticketReading.fullDistance != null" class="col-span-2"><dt class="text-xs text-muted-foreground">距满额 / 距 29 / 参考间距</dt><dd class="m-0 text-sm font-medium">{{ (ticketReading.fullDistance * 100).toFixed(1) }}% / {{ (ticketReading.oneBelowDistance! * 100).toFixed(1) }}% / {{ (ticketReading.referenceGap! * 100).toFixed(1) }}%</dd></div>
      </dl>
    </CardContent>
  </Card>
</template>
