<script setup lang="ts">
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { NativeSelect } from '@/components/ui/native-select'
import { formatRect } from '../lib/calibration-items'
import { useAppContext } from '../composables/appContext'
import { pageRefKey } from '../composables/useActivityTask'

const { core, screen, task, calibration } = useAppContext()
const { busy } = core
const { selectedRect } = screen
const { pageRefLabel } = task
const { activityName, newConfigKind, popupName, markerName, navigationPageName, jumpFromKey, jumpToKey, selectedCalibrationState, detailOpponentIndex, overrideDelayMinimum, overrideDelayMaximum, overridePressMinimum, overridePressMaximum, draftConfig, checklist, checklistGroups, checklistProgress, nextChecklistItem, checklistStatusText, isCurrentChecklistItem, selectChecklistItem, calibrationStates, currentPageLabels, currentPageHint, pageOptions, jumpOptions, refreshScopeLabel, popupScopeLabel, popupScopeKey, editableGroups, highlightedItemKey, addCalibrationFeature, setCalibrationAction, addRealmRaidOpponentAction, setRealmRaidRefreshAction, addOpponentAvailabilityFeature, addRefreshAvailabilityFeature, addProgressRewardAction, addProgressRewardFeature, setOpponentAttackAction, addAttackRequirement, addExplorationChapterEntryFeature, addExplorationChapterRequirement, addExplorationTarget, addExplorationTargetFeature, addExplorationMarker, setExplorationSearchArea, addChapterEndFeature, setChapterEndAction, addPauseCondition, addPopupFeature, setPopupCloseAction, addNavigationPageFeature, removeNavigationPage, setNavigationJump, removeNavigationJump, toggleCalibrationHighlight, removeCalibrationItem, replaceCalibrationItem, saveCalibration, newCalibration, applyActionTimingOverride, setRequireStable, applyPopupTimingOverride } = calibration
</script>

<template>
  <Card class="gap-3 py-4">
    <CardHeader class="px-4">
      <CardTitle class="text-sm">本机校准</CardTitle>
    </CardHeader>
    <CardContent class="grid gap-3 px-4">
      <section v-if="draftConfig && checklist.length" class="calibration-checklist" aria-label="校准清单">
        <div class="checklist-header">
          <strong>校准清单</strong>
          <span>{{ checklistProgress }}</span>
          <Button variant="outline" size="sm" class="ml-auto" type="button" :disabled="!nextChecklistItem" @click="nextChecklistItem && selectChecklistItem(nextChecklistItem)">{{ nextChecklistItem ? '下一个未完成项' : '已全部完成' }}</Button>
        </div>
        <template v-for="group in checklistGroups" :key="group.key">
          <p class="checklist-group">{{ group.label }}</p>
          <ul>
            <li v-for="item in group.items" :key="item.title">
              <button type="button" class="checklist-item" :data-status="item.status" :aria-current="isCurrentChecklistItem(item) ? 'step' : undefined" :disabled="!item.page" @click="selectChecklistItem(item)">
                <span class="checklist-title">{{ item.title }}</span>
                <span class="checklist-state">{{ checklistStatusText(item) }}</span>
              </button>
            </li>
          </ul>
        </template>
      </section>
      <section class="grid gap-2 border-t border-border pt-3 first:border-t-0 first:pt-0 [&>button]:justify-self-start">
        <h4 class="m-0 text-xs font-semibold text-muted-foreground">配置</h4>
        <Label for="activity-name">配置名称</Label>
        <Input id="activity-name" v-model="activityName" type="text" />
        <Label for="activity-kind">新建类型</Label>
        <NativeSelect id="activity-kind" v-model="newConfigKind">
          <option value="realmRaid">结界突破</option>
          <option value="hardExploration">困难第 28 章探索</option>
        </NativeSelect>
        <Button variant="outline" size="sm" type="button" :disabled="Boolean(busy)" @click="newCalibration">新建配置</Button>
      </section>
      <section class="grid gap-2 border-t border-border pt-3 first:border-t-0 first:pt-0 [&>button]:justify-self-start">
        <h4 class="m-0 text-xs font-semibold text-muted-foreground">页面与区域</h4>
        <Label for="calibration-state">当前页面</Label>
        <NativeSelect id="calibration-state" v-model="selectedCalibrationState">
          <option v-for="state in calibrationStates" :key="state" :value="state">{{ currentPageLabels[state] }}</option>
        </NativeSelect>
        <p class="m-0 text-xs leading-relaxed text-muted-foreground">先刷新截图并框选稳定区域。特征只有 4×4 色彩统计，无法还原画面。</p>
        <div v-if="currentPageHint" class="calibration-hint" data-testid="page-hint">
          <ul><li v-for="point in currentPageHint.points" :key="point">{{ point }}</li></ul>
          <details v-if="currentPageHint.details"><summary>详细说明</summary><p>{{ currentPageHint.details }}</p></details>
        </div>
        <div class="flex flex-wrap gap-2">
          <Button variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addCalibrationFeature">添加识别区域</Button>
          <Button v-if="!['battling', 'challenge', 'chapterMap'].includes(selectedCalibrationState) && !(selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid')" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setCalibrationAction">设为动作区域</Button>
          <Button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addRealmRaidOpponentAction">添加对手区域</Button>
          <Button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.opponents.length || Boolean(busy)" @click="addOpponentAvailabilityFeature">添加当前对手可挑战特征</Button>
          <Button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setRealmRaidRefreshAction">设为刷新区域</Button>
          <Button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addRefreshAvailabilityFeature">添加刷新可用特征</Button>
          <Button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addProgressRewardAction">添加 3/6/9 奖励区域</Button>
          <Button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.progressRewards.length || Boolean(busy)" @click="addProgressRewardFeature">添加当前奖励可领取特征</Button>
          <NativeSelect v-if="selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid'" id="detail-opponent" v-model.number="detailOpponentIndex" aria-label="详情面板所属对手" :disabled="!draftConfig.realmRaid?.opponents.length || Boolean(busy)">
            <option v-for="(opponent, index) in draftConfig.realmRaid?.opponents" :key="index" :value="index">第 {{ index + 1 }} 个对手{{ opponent.detail?.action && opponent.detail.features.length >= 2 ? '（已校准）' : '' }}</option>
          </NativeSelect>
          <Button v-if="selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.opponents.length || Boolean(busy)" @click="setOpponentAttackAction">设为该对手进攻区域</Button>
          <Button v-if="selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.opponents.length || Boolean(busy)" @click="addAttackRequirement">添加该对手进攻门禁特征</Button>
          <Button v-if="selectedCalibrationState === 'stageEntry' && draftConfig?.kind === 'hardExploration'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationChapterEntryFeature">添加第 28 章入口特征</Button>
          <Button v-if="selectedCalibrationState === 'chapterEntry' && draftConfig?.kind === 'hardExploration'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationChapterRequirement">添加章节与困难门禁特征</Button>
          <Button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationTarget">添加普通目标区域</Button>
          <Button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || !draftConfig.exploration?.targets.length || Boolean(busy)" @click="addExplorationTargetFeature">添加当前目标识别特征</Button>
          <Label v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" for="marker-name">目标标志名称（按添加顺序优先）</Label>
          <Input v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" id="marker-name" v-model="markerName" type="text" />
          <Button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationMarker">添加目标标志</Button>
          <Button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setExplorationSearchArea">设为目标搜索区域</Button>
          <Button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addChapterEndFeature">添加章节结束宝箱特征</Button>
          <Button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setChapterEndAction">设为宝箱动作区域</Button>
          <Button size="sm" type="button" :disabled="!draftConfig || Boolean(busy)" @click="saveCalibration">保存配置</Button>
        </div>
      </section>
      <section class="grid gap-2 border-t border-border pt-3 first:border-t-0 first:pt-0 [&>button]:justify-self-start">
        <h4 class="m-0 text-xs font-semibold text-muted-foreground">逐动作时序</h4>
        <div class="grid grid-cols-2 gap-2">
          <label class="grid gap-1.5 text-xs text-muted-foreground">动作延时下限<Input class="text-foreground" v-model.number="overrideDelayMinimum" type="number" min="0" placeholder="继承全局" /></label>
          <label class="grid gap-1.5 text-xs text-muted-foreground">动作延时上限<Input class="text-foreground" v-model.number="overrideDelayMaximum" type="number" min="0" placeholder="继承全局" /></label>
          <label class="grid gap-1.5 text-xs text-muted-foreground">动作按压下限<Input class="text-foreground" v-model.number="overridePressMinimum" type="number" min="1" placeholder="继承全局" /></label>
          <label class="grid gap-1.5 text-xs text-muted-foreground">动作按压上限<Input class="text-foreground" v-model.number="overridePressMaximum" type="number" min="1" placeholder="继承全局" /></label>
        </div>
        <Button variant="outline" size="sm" type="button" :disabled="!draftConfig || selectedCalibrationState === 'battling'" @click="applyActionTimingOverride">应用逐动作时序覆盖</Button>
        <label v-if="draftConfig && selectedCalibrationState !== 'battling'" class="stable-toggle"><input data-slot="checkbox" class="size-4 shrink-0 accent-primary" type="checkbox" :checked="draftConfig.states.find((item) => item.state === selectedCalibrationState)?.requireStable ?? false" @change="setRequireStable" />动作前等待画面稳定（连续两帧识别区域不变，最多 10 秒）</label>
      </section>
      <section class="grid gap-2 border-t border-border pt-3 first:border-t-0 first:pt-0 [&>button]:justify-self-start">
        <h4 class="m-0 text-xs font-semibold text-muted-foreground">已知弹窗</h4>
        <Label for="popup-name">已知弹窗（可选）</Label>
        <Input id="popup-name" v-model="popupName" type="text" />
        <Label for="popup-scope">弹窗适用范围</Label>
        <NativeSelect id="popup-scope" v-model="popupScopeKey" :disabled="Boolean(busy)">
          <option value="">全局（任何页面）</option>
          <option v-if="draftConfig?.kind === 'realmRaid'" value="afterRaidRefresh">{{ refreshScopeLabel }}</option>
          <option v-for="option in pageOptions" :key="option.key" :value="option.key">{{ option.label }}</option>
        </NativeSelect>
        <div class="flex flex-wrap gap-2">
          <Button variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addPopupFeature">添加弹窗识别区域</Button>
          <Button variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setPopupCloseAction">设为弹窗关闭区域</Button>
          <Button variant="outline" size="sm" type="button" :disabled="!draftConfig || Boolean(busy)" @click="applyPopupTimingOverride">应用弹窗时序覆盖</Button>
          <Button v-if="draftConfig?.kind === 'realmRaid' || draftConfig?.kind === 'hardExploration'" variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addPauseCondition">添加同名安全暂停条件</Button>
        </div>
      </section>
      <section class="grid gap-2 border-t border-border pt-3 first:border-t-0 first:pt-0 [&>button]:justify-self-start">
        <h4 class="m-0 text-xs font-semibold text-muted-foreground">页面跳转</h4>
        <Label for="navigation-page-name">导航页面（可选，例如被弹回的其他页面）</Label>
        <Input id="navigation-page-name" v-model="navigationPageName" type="text" />
        <Button variant="outline" size="sm" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addNavigationPageFeature">添加导航页面识别区域</Button>
        <Label for="jump-from">跳转起点</Label>
        <NativeSelect id="jump-from" v-model="jumpFromKey">
          <option value="" disabled>选择已校准页面</option>
          <option v-for="option in jumpOptions" :key="option.key" :value="option.key">{{ option.label }}</option>
        </NativeSelect>
        <Label for="jump-to">预期到达页面</Label>
        <NativeSelect id="jump-to" v-model="jumpToKey">
          <option value="" disabled>选择已校准页面</option>
          <option v-for="option in jumpOptions" :key="option.key" :value="option.key">{{ option.label }}</option>
        </NativeSelect>
        <Button variant="outline" size="sm" type="button" :disabled="!selectedRect() || !jumpFromKey || !jumpToKey || Boolean(busy)" @click="setNavigationJump">设为跳转动作区域</Button>
        <p class="m-0 text-xs leading-relaxed text-muted-foreground">庭院入口与探索地图的动作区域自动视为跳转；任务偏离到其他已校准页面时，沿最短跳转逐步返回，每步都需唯一识别到预期页面，最多 8 步、120 秒。</p>
      </section>
      <section v-if="draftConfig" class="grid gap-2 border-t border-border pt-3 first:border-t-0 first:pt-0 [&>button]:justify-self-start">
        <h4 class="m-0 text-xs font-semibold text-muted-foreground">全局时序与失败上限</h4>
        <div v-if="draftConfig" class="grid grid-cols-2 gap-2">
          <label class="grid gap-1.5 text-xs text-muted-foreground">全局延时下限<Input class="text-foreground" v-model.number="draftConfig.clickDelay.minimumMs" type="number" min="0" /></label>
          <label class="grid gap-1.5 text-xs text-muted-foreground">全局延时上限<Input class="text-foreground" v-model.number="draftConfig.clickDelay.maximumMs" type="number" min="0" /></label>
          <label class="grid gap-1.5 text-xs text-muted-foreground">全局按压下限<Input class="text-foreground" v-model.number="draftConfig.pressDuration.minimumMs" type="number" min="1" /></label>
          <label class="grid gap-1.5 text-xs text-muted-foreground">全局按压上限<Input class="text-foreground" v-model.number="draftConfig.pressDuration.maximumMs" type="number" min="1" /></label>
        </div>
        <Label v-if="draftConfig?.kind === 'realmRaid' && draftConfig.realmRaid" for="failure-limit">连续失败暂停上限</Label>
        <Input v-if="draftConfig?.kind === 'realmRaid' && draftConfig.realmRaid" id="failure-limit" v-model.number="draftConfig.realmRaid.failureLimit" type="number" min="1" max="9" step="1" />
        <Label v-if="draftConfig?.kind === 'hardExploration' && draftConfig.exploration" for="exploration-failure-limit">连续失败暂停上限（需校准失败结算）</Label>
        <Input v-if="draftConfig?.kind === 'hardExploration' && draftConfig.exploration" id="exploration-failure-limit" v-model.number="draftConfig.exploration.failureLimit" type="number" min="1" max="9" step="1" />
      </section>
      <section v-if="draftConfig" class="grid gap-2 border-t border-border pt-3 first:border-t-0 first:pt-0 [&>button]:justify-self-start">
        <h4 class="m-0 text-xs font-semibold text-muted-foreground">已校准内容</h4>
        <ul v-if="draftConfig" class="calibration-summary">
          <li v-for="profile in draftConfig.states" :key="profile.state">{{ currentPageLabels[profile.state] }}：{{ profile.features.length }} 个识别区域<span v-if="profile.state === 'challenge' && draftConfig.kind === 'realmRaid'"> · {{ draftConfig.realmRaid?.opponents.length || 0 }} / 9 个对手（{{ draftConfig.realmRaid?.opponents.filter(item => item.availableFeatures.length).length || 0 }} 个已设可挑战特征） · {{ draftConfig.realmRaid?.refresh.features.length ? '刷新门禁已设置' : '缺少刷新门禁' }} · {{ draftConfig.realmRaid?.progressRewards.length || 0 }} / 3 个奖励</span><span v-else-if="profile.state === 'opponent' && draftConfig.kind === 'realmRaid'"> · {{ draftConfig.realmRaid?.opponents.filter(item => item.detail?.action && item.detail.features.length >= 2).length || 0 }} / 9 个对手已校准进攻区域和 2+ 项门禁</span><span v-else-if="profile.state === 'chapterMap' && draftConfig.kind === 'hardExploration'"> · {{ draftConfig.exploration?.targets.length || 0 }} 个固定目标区域（{{ draftConfig.exploration?.targets.filter(item => item.features.length).length || 0 }} 个已设识别特征） · {{ draftConfig.exploration?.markers.length || 0 }} 个目标标志 · {{ draftConfig.exploration?.searchArea ? '搜索区域已设置' : '未设搜索区域' }} · {{ draftConfig.exploration?.chapterEnd?.action && draftConfig.exploration.chapterEnd.features.length ? '章节结束宝箱已设置' : '未设章节结束宝箱' }}</span><span v-else-if="profile.state === 'defeat' && draftConfig.kind === 'hardExploration'"> · 可选 · {{ profile.action ? '动作已设置' : '缺少动作' }}</span><span v-else-if="profile.state !== 'battling'"> · {{ profile.action ? '动作已设置' : '缺少动作' }}<template v-if="draftConfig.kind === 'hardExploration' && profile.state === 'stageEntry'"> · {{ draftConfig.exploration?.chapterEntry.length ? '第 28 章入口门禁已设置' : '缺少第 28 章入口门禁' }}</template><template v-if="draftConfig.kind === 'hardExploration' && profile.state === 'chapterEntry'"> · {{ draftConfig.exploration?.chapterRequirements.length || 0 }} / 2+ 项章节门禁</template></span><span v-if="profile.requireStable"> · 等待稳定</span></li>
          <li v-for="page in draftConfig.navigation.pages" :key="page.id">导航页面“{{ page.name }}”：{{ page.features.length }} 个识别区域 <Button variant="outline" size="xs" type="button" @click="removeNavigationPage(page.id)">删除</Button></li>
          <li v-for="(edge, index) in draftConfig.navigation.edges" :key="`${pageRefKey(edge.from)}>${pageRefKey(edge.to)}`">跳转：{{ pageRefLabel(edge.from, draftConfig) }} → {{ pageRefLabel(edge.to, draftConfig) }} <Button variant="outline" size="xs" type="button" @click="removeNavigationJump(index)">删除</Button></li>
          <li v-for="popup in draftConfig.knownPopups" :key="popup.name">弹窗“{{ popup.name }}”：{{ popupScopeLabel(popup.page, draftConfig) }}</li>
        </ul>
        <details v-if="editableGroups.length" class="calibration-editor" data-testid="calibration-editor">
          <summary>编辑已添加的特征和区域（修改只作用于草稿，保存后生效）</summary>
          <details v-for="group in editableGroups" :key="group.key" class="calibration-group" :data-group="group.key">
            <summary>{{ group.title }}（{{ group.items.length }} 项）</summary>
            <ul>
              <li v-for="item in group.items" :key="item.key" :data-item="item.key" :class="{ highlighted: highlightedItemKey === item.key }">
                <span>{{ item.label }} · {{ formatRect(item.region) }}</span>
                <Button variant="outline" size="xs" type="button" :aria-pressed="highlightedItemKey === item.key" @click="toggleCalibrationHighlight(item)">高亮</Button>
                <Button v-if="item.replace" variant="outline" size="xs" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="replaceCalibrationItem(group.title, item)">用当前选区替换</Button>
                <Button variant="outline" size="xs" type="button" :disabled="Boolean(busy)" @click="removeCalibrationItem(group.title, item)">{{ item.removeLabel }}</Button>
              </li>
            </ul>
          </details>
        </details>
      </section>
    </CardContent>
  </Card>
</template>
