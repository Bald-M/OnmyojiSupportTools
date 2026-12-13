<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'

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
  <div class="activity-card" data-testid="notification-settings">
    <h3>暂停通知</h3>
    <p class="safety-note">
      任务因超时、未知页面等安全原因暂停，并在等待时间内没有恢复或停止时，发送一封邮件。手动暂停不发送。切换设备同样不发送。邮件只包含暂停原因、配置名称、当前页面、完成次数和已暂停时长。
    </p>
    <label class="stable-toggle notification-toggle"><input v-model="draft.enabled" type="checkbox" />启用邮件通知</label>
    <div class="click-settings">
      <label>SMTP 服务器<input v-model="draft.smtpHost" placeholder="例如 smtp.qq.com" autocomplete="off" /></label>
      <label>端口<input v-model.number="draft.smtpPort" type="number" min="1" max="65535" /></label>
      <label>加密方式
        <select v-model="draft.security" @change="onSecurityChange">
          <option value="tls">SSL/TLS</option>
          <option value="startTls">STARTTLS</option>
        </select>
      </label>
      <label>暂停后等待（分钟）<input v-model.number="draft.delayMinutes" type="number" min="0" max="60" step="1" /></label>
      <label>登录账号（发件人）<input v-model="draft.username" type="email" autocomplete="off" /></label>
      <label>收件邮箱<input v-model="draft.recipient" type="email" autocomplete="off" /></label>
      <label>授权码
        <input
          v-model="password"
          data-testid="notification-password"
          type="password"
          autocomplete="new-password"
          :placeholder="notification.hasPassword ? '已保存，留空不修改' : '邮箱 SMTP 授权码'"
        />
      </label>
    </div>
    <p v-if="formError" class="field-error" role="alert">{{ formError }}</p>
    <p class="safety-note">授权码保存在 Windows 凭据管理器，不写入配置文件。测试邮件使用已保存的设置。</p>
    <div class="activity-actions">
      <button data-testid="notification-save" class="button primary" type="button" :disabled="disabled" @click="save">保存通知设置</button>
      <button data-testid="notification-test" class="button secondary" type="button" :disabled="disabled || !notification.hasPassword" @click="emit('test')">发送测试邮件</button>
      <button v-if="notification.hasPassword" class="button secondary" type="button" :disabled="disabled" @click="clearPassword">清除授权码</button>
    </div>
    <p v-if="lastResultText" :class="notification.lastResult?.success ? 'safety-note' : 'field-error'" role="status">
      最近一次发送：{{ lastResultText }}
    </p>
  </div>
</template>

<style scoped>
.notification-toggle input { width: auto; height: auto; }
.click-settings select { margin-top: 4px; }
</style>
