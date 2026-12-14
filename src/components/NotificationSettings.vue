<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'

import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { NativeSelect } from '@/components/ui/native-select'
import type { NotificationSettings, NotificationState } from '@/types/device'

const props = defineProps<{ notification: NotificationState; disabled: boolean }>()
const emit = defineEmits<{
  save: [settings: NotificationSettings, password: string | null]
  test: []
}>()

const draft = reactive<NotificationSettings>({ ...props.notification.settings })
const password = ref('')
const formError = ref<string | null>(null)

// Reset the draft only when the saved values change, so unrelated state refreshes keep edits.
watch(() => JSON.stringify(props.notification.settings), () => {
  Object.assign(draft, props.notification.settings)
  password.value = ''
})

const lastResultText = computed(() => {
  const result = props.notification.lastResult
  if (!result) return null
  return `${new Date(result.atMs).toLocaleString()} · ${result.message}`
})

function onSecurityChange() {
  draft.smtpPort = draft.security === 'tls' ? 465 : 587
}

function inRange(value: unknown, minimum: number, maximum: number) {
  return typeof value === 'number' && Number.isInteger(value) && value >= minimum && value <= maximum
}

function save() {
  if (!inRange(draft.smtpPort, 1, 65535)) { formError.value = 'SMTP 端口必须是 1 到 65535 的整数'; return }
  if (!inRange(draft.delayMinutes, 0, 60)) { formError.value = '等待时间必须是 0 到 60 的整数分钟'; return }
  formError.value = null
  emit('save', { ...draft }, password.value === '' ? null : password.value)
}

function clearPassword() {
  emit('save', { ...draft, enabled: false }, '')
}
</script>

<template>
  <Card class="gap-3 py-4" data-testid="notification-settings">
    <CardHeader class="px-4">
      <CardTitle class="text-sm">暂停通知</CardTitle>
    </CardHeader>
    <CardContent class="grid gap-3 px-4">
      <p class="m-0 text-xs leading-relaxed text-muted-foreground">
        任务因超时、未知页面等安全原因暂停，并在等待时间内没有恢复或停止时，发送一封邮件。手动暂停不发送。切换设备同样不发送。邮件只包含暂停原因、配置名称、当前页面、完成次数和已暂停时长。
      </p>
      <label class="flex items-center gap-2 text-sm"><input v-model="draft.enabled" data-slot="checkbox" class="size-4 shrink-0 accent-primary" type="checkbox" />启用邮件通知</label>
      <div class="grid grid-cols-2 gap-2">
        <label class="grid gap-1.5 text-xs text-muted-foreground">SMTP 服务器<Input v-model="draft.smtpHost" class="text-foreground" placeholder="例如 smtp.qq.com" autocomplete="off" /></label>
        <label class="grid gap-1.5 text-xs text-muted-foreground">端口<Input v-model.number="draft.smtpPort" class="text-foreground" type="number" min="1" max="65535" /></label>
        <label class="grid gap-1.5 text-xs text-muted-foreground">加密方式
          <NativeSelect v-model="draft.security" class="text-foreground" @change="onSecurityChange">
            <option value="tls">SSL/TLS</option>
            <option value="startTls">STARTTLS</option>
          </NativeSelect>
        </label>
        <label class="grid gap-1.5 text-xs text-muted-foreground">暂停后等待（分钟）<Input v-model.number="draft.delayMinutes" class="text-foreground" type="number" min="0" max="60" step="1" /></label>
        <label class="grid gap-1.5 text-xs text-muted-foreground">登录账号（发件人）<Input v-model="draft.username" class="text-foreground" type="email" autocomplete="off" /></label>
        <label class="grid gap-1.5 text-xs text-muted-foreground">收件邮箱<Input v-model="draft.recipient" class="text-foreground" type="email" autocomplete="off" /></label>
        <label class="grid gap-1.5 text-xs text-muted-foreground">授权码
          <Input
            v-model="password"
            class="text-foreground"
            data-testid="notification-password"
            type="password"
            autocomplete="new-password"
            :placeholder="notification.hasPassword ? '已保存，留空不修改' : '邮箱 SMTP 授权码'"
          />
        </label>
      </div>
      <p v-if="formError" class="m-0 text-xs text-destructive" role="alert">{{ formError }}</p>
      <p class="m-0 text-xs leading-relaxed text-muted-foreground">授权码保存在 Windows 凭据管理器，不写入配置文件。测试邮件使用已保存的设置。</p>
      <div class="flex flex-wrap gap-2">
        <Button data-testid="notification-save" type="button" :disabled="disabled" @click="save">保存通知设置</Button>
        <Button data-testid="notification-test" variant="outline" type="button" :disabled="disabled || !notification.hasPassword" @click="emit('test')">发送测试邮件</Button>
        <Button v-if="notification.hasPassword" variant="outline" type="button" :disabled="disabled" @click="clearPassword">清除授权码</Button>
      </div>
      <p v-if="lastResultText" :class="notification.lastResult?.success ? 'm-0 text-xs leading-relaxed text-muted-foreground' : 'm-0 text-xs text-destructive'" role="status">
        最近一次发送：{{ lastResultText }}
      </p>
    </CardContent>
  </Card>
</template>
