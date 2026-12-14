<script setup lang="ts">
import { MousePointerClick } from '@lucide/vue'

import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { useAppContext } from '../composables/appContext'

const { core, screen, device } = useAppContext()
const { appState, busy } = core
const { imageSize, selectedPoint, selectedTarget, hasVisualFrame, canTap, tapCountdown, createRectFromPoint, normalizeKeyboardRect, handleTap, handleCancelTap } = screen
const { saveClickConfiguration } = device
</script>

<template>
  <aside aria-labelledby="coordinate-title">
    <Card class="gap-3 py-4">
      <CardHeader class="px-4">
        <CardTitle id="coordinate-title" class="text-sm">坐标检查器</CardTitle>
        <CardDescription class="text-xs">选中后再明确执行点击</CardDescription>
      </CardHeader>
      <CardContent class="grid gap-3 px-4">
        <dl class="m-0 grid grid-cols-2 gap-x-4 gap-y-2.5 rounded-lg bg-muted p-3">
          <div>
            <dt class="text-xs text-muted-foreground">截图尺寸</dt>
            <dd class="m-0 text-sm font-medium">{{ imageSize.width ? `${imageSize.width} × ${imageSize.height}` : '—' }}</dd>
          </div>
          <div>
            <dt class="text-xs text-muted-foreground">设备状态</dt>
            <dd class="m-0 text-sm font-medium" :class="{ 'text-success': appState.activeDeviceSerial }">
              {{ appState.activeDeviceSerial ? '在线' : '未选择' }}
            </dd>
          </div>
        </dl>

        <div class="grid grid-cols-2 gap-2">
          <div class="grid gap-1.5">
            <Label for="coordinate-x">X 坐标</Label>
            <Input
              id="coordinate-x"
              v-model.number="selectedPoint.x"
              type="number"
              min="0"
              :max="Math.max(0, imageSize.width - 1)"
              :disabled="!imageSize.width || Boolean(busy) || selectedTarget?.kind === 'rect'"
            />
          </div>
          <div class="grid gap-1.5">
            <Label for="coordinate-y">Y 坐标</Label>
            <Input
              id="coordinate-y"
              v-model.number="selectedPoint.y"
              type="number"
              min="0"
              :max="Math.max(0, imageSize.height - 1)"
              :disabled="!imageSize.height || Boolean(busy) || selectedTarget?.kind === 'rect'"
            />
          </div>
        </div>
        <p v-if="selectedTarget?.kind === 'rect'" data-testid="selection-size" class="m-0 text-xs leading-relaxed text-muted-foreground">点击区域：{{ selectedTarget.width }} × {{ selectedTarget.height }} px</p>
        <Button v-if="hasVisualFrame && selectedTarget?.kind !== 'rect'" variant="outline" class="w-full" type="button" :disabled="Boolean(busy)" @click="createRectFromPoint">从当前点创建可编辑区域</Button>
        <div v-if="selectedTarget?.kind === 'rect'" class="grid grid-cols-2 gap-2" aria-label="点击区域像素边界">
          <label class="grid gap-1.5 text-xs text-muted-foreground">Left<Input v-model.number="selectedTarget.left" class="text-foreground" type="number" min="0" @input="normalizeKeyboardRect" /></label>
          <label class="grid gap-1.5 text-xs text-muted-foreground">Top<Input v-model.number="selectedTarget.top" class="text-foreground" type="number" min="0" @input="normalizeKeyboardRect" /></label>
          <label class="grid gap-1.5 text-xs text-muted-foreground">Width<Input v-model.number="selectedTarget.width" class="text-foreground" type="number" min="1" @input="normalizeKeyboardRect" /></label>
          <label class="grid gap-1.5 text-xs text-muted-foreground">Height<Input v-model.number="selectedTarget.height" class="text-foreground" type="number" min="1" @input="normalizeKeyboardRect" /></label>
        </div>

        <section class="grid gap-2 border-t border-border pt-3">
          <h4 class="m-0 text-xs font-semibold text-muted-foreground">随机点击</h4>
          <div class="grid grid-cols-2 gap-2">
            <label class="grid gap-1.5 text-xs text-muted-foreground">延时下限<Input v-model.number="appState.clickSettings.delayMinimumMs" class="text-foreground" type="number" min="0" /></label>
            <label class="grid gap-1.5 text-xs text-muted-foreground">延时上限<Input v-model.number="appState.clickSettings.delayMaximumMs" class="text-foreground" type="number" min="0" /></label>
            <label class="grid gap-1.5 text-xs text-muted-foreground">点偏移半径<Input v-model.number="appState.clickSettings.pointRadius" class="text-foreground" type="number" min="1" /></label>
            <label class="grid gap-1.5 text-xs text-muted-foreground">按压下限<Input v-model.number="appState.clickSettings.pressMinimumMs" class="text-foreground" type="number" min="1" /></label>
            <label class="grid gap-1.5 text-xs text-muted-foreground">按压上限<Input v-model.number="appState.clickSettings.pressMaximumMs" class="text-foreground" type="number" min="1" /></label>
          </div>
          <Button variant="outline" class="w-full" type="button" :disabled="Boolean(busy)" @click="saveClickConfiguration">保存随机点击配置</Button>
        </section>

        <section class="grid gap-2 border-t border-border pt-3">
          <Button
            data-testid="tap-button"
            class="w-full"
            type="button"
            :disabled="!canTap"
            @click="handleTap"
          >
            <MousePointerClick aria-hidden="true" />
            {{ busy === 'tap' ? '正在执行…' : '执行点击' }}
          </Button>
          <Button v-if="busy === 'tap'" variant="outline" class="w-full" type="button" @click="handleCancelTap">取消点击（最多 {{ tapCountdown }} ms）</Button>
          <p class="m-0 text-xs leading-relaxed text-muted-foreground">
            点击截图只会选择坐标；只有按下此按钮后才会操作设备。
          </p>
        </section>
      </CardContent>
    </Card>
  </aside>
</template>
