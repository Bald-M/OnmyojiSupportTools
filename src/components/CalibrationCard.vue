<script setup lang="ts">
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
  <div class="activity-card">
    <h3>本机校准</h3>
    <section v-if="draftConfig && checklist.length" class="calibration-checklist" aria-label="校准清单">
      <div class="checklist-header">
        <strong>校准清单</strong>
        <span>{{ checklistProgress }}</span>
        <button class="button secondary" type="button" :disabled="!nextChecklistItem" @click="nextChecklistItem && selectChecklistItem(nextChecklistItem)">{{ nextChecklistItem ? '下一个未完成项' : '已全部完成' }}</button>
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
    <label for="activity-name">配置名称</label>
    <input id="activity-name" v-model="activityName" type="text" />
    <label for="activity-kind">新建类型</label>
    <select id="activity-kind" v-model="newConfigKind">
      <option value="realmRaid">结界突破</option>
      <option value="hardExploration">困难第 28 章探索</option>
    </select>
    <button class="button secondary" type="button" :disabled="Boolean(busy)" @click="newCalibration">新建配置</button>
    <label for="calibration-state">当前页面</label>
    <select id="calibration-state" v-model="selectedCalibrationState">
      <option v-for="state in calibrationStates" :key="state" :value="state">{{ currentPageLabels[state] }}</option>
    </select>
    <p class="safety-note">先刷新截图并框选稳定区域。特征只有 4×4 色彩统计，无法还原画面。</p>
    <div v-if="currentPageHint" class="calibration-hint" data-testid="page-hint">
      <ul><li v-for="point in currentPageHint.points" :key="point">{{ point }}</li></ul>
      <details v-if="currentPageHint.details"><summary>详细说明</summary><p>{{ currentPageHint.details }}</p></details>
    </div>
    <div class="activity-actions">
      <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addCalibrationFeature">添加识别区域</button>
      <button v-if="!['battling', 'challenge', 'chapterMap'].includes(selectedCalibrationState) && !(selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid')" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setCalibrationAction">设为动作区域</button>
      <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addRealmRaidOpponentAction">添加对手区域</button>
      <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.opponents.length || Boolean(busy)" @click="addOpponentAvailabilityFeature">添加当前对手可挑战特征</button>
      <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setRealmRaidRefreshAction">设为刷新区域</button>
      <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addRefreshAvailabilityFeature">添加刷新可用特征</button>
      <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addProgressRewardAction">添加 3/6/9 奖励区域</button>
      <button v-if="selectedCalibrationState === 'challenge' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.progressRewards.length || Boolean(busy)" @click="addProgressRewardFeature">添加当前奖励可领取特征</button>
      <select v-if="selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid'" id="detail-opponent" v-model.number="detailOpponentIndex" aria-label="详情面板所属对手" :disabled="!draftConfig.realmRaid?.opponents.length || Boolean(busy)">
        <option v-for="(opponent, index) in draftConfig.realmRaid?.opponents" :key="index" :value="index">第 {{ index + 1 }} 个对手{{ opponent.detail?.action && opponent.detail.features.length >= 2 ? '（已校准）' : '' }}</option>
      </select>
      <button v-if="selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.opponents.length || Boolean(busy)" @click="setOpponentAttackAction">设为该对手进攻区域</button>
      <button v-if="selectedCalibrationState === 'opponent' && draftConfig?.kind === 'realmRaid'" class="button secondary" type="button" :disabled="!selectedRect() || !draftConfig.realmRaid?.opponents.length || Boolean(busy)" @click="addAttackRequirement">添加该对手进攻门禁特征</button>
      <button v-if="selectedCalibrationState === 'stageEntry' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationChapterEntryFeature">添加第 28 章入口特征</button>
      <button v-if="selectedCalibrationState === 'chapterEntry' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationChapterRequirement">添加章节与困难门禁特征</button>
      <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationTarget">添加普通目标区域</button>
      <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || !draftConfig.exploration?.targets.length || Boolean(busy)" @click="addExplorationTargetFeature">添加当前目标识别特征</button>
      <label v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" for="marker-name">目标标志名称（按添加顺序优先）</label>
      <input v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" id="marker-name" v-model="markerName" type="text" />
      <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addExplorationMarker">添加目标标志</button>
      <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setExplorationSearchArea">设为目标搜索区域</button>
      <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addChapterEndFeature">添加章节结束宝箱特征</button>
      <button v-if="selectedCalibrationState === 'chapterMap' && draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setChapterEndAction">设为宝箱动作区域</button>
      <button class="button primary" type="button" :disabled="!draftConfig || Boolean(busy)" @click="saveCalibration">保存配置</button>
    </div>
    <div class="click-settings">
      <label>动作延时下限<input v-model.number="overrideDelayMinimum" type="number" min="0" placeholder="继承全局" /></label>
      <label>动作延时上限<input v-model.number="overrideDelayMaximum" type="number" min="0" placeholder="继承全局" /></label>
      <label>动作按压下限<input v-model.number="overridePressMinimum" type="number" min="1" placeholder="继承全局" /></label>
      <label>动作按压上限<input v-model.number="overridePressMaximum" type="number" min="1" placeholder="继承全局" /></label>
    </div>
    <button class="button secondary" type="button" :disabled="!draftConfig || selectedCalibrationState === 'battling'" @click="applyActionTimingOverride">应用逐动作时序覆盖</button>
    <label v-if="draftConfig && selectedCalibrationState !== 'battling'" class="stable-toggle"><input type="checkbox" :checked="draftConfig.states.find((item) => item.state === selectedCalibrationState)?.requireStable ?? false" @change="setRequireStable" />动作前等待画面稳定（连续两帧识别区域不变，最多 10 秒）</label>
    <label for="popup-name">已知弹窗（可选）</label>
    <input id="popup-name" v-model="popupName" type="text" />
    <label for="popup-scope">弹窗适用范围</label>
    <select id="popup-scope" v-model="popupScopeKey" :disabled="Boolean(busy)">
      <option value="">全局（任何页面）</option>
      <option v-if="draftConfig?.kind === 'realmRaid'" value="afterRaidRefresh">{{ refreshScopeLabel }}</option>
      <option v-for="option in pageOptions" :key="option.key" :value="option.key">{{ option.label }}</option>
    </select>
    <div class="activity-actions">
      <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addPopupFeature">添加弹窗识别区域</button>
      <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="setPopupCloseAction">设为弹窗关闭区域</button>
      <button class="button secondary" type="button" :disabled="!draftConfig || Boolean(busy)" @click="applyPopupTimingOverride">应用弹窗时序覆盖</button>
      <button v-if="draftConfig?.kind === 'realmRaid' || draftConfig?.kind === 'hardExploration'" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addPauseCondition">添加同名安全暂停条件</button>
    </div>
    <label for="navigation-page-name">导航页面（可选，例如被弹回的其他页面）</label>
    <input id="navigation-page-name" v-model="navigationPageName" type="text" />
    <button class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="addNavigationPageFeature">添加导航页面识别区域</button>
    <label for="jump-from">跳转起点</label>
    <select id="jump-from" v-model="jumpFromKey">
      <option value="" disabled>选择已校准页面</option>
      <option v-for="option in jumpOptions" :key="option.key" :value="option.key">{{ option.label }}</option>
    </select>
    <label for="jump-to">预期到达页面</label>
    <select id="jump-to" v-model="jumpToKey">
      <option value="" disabled>选择已校准页面</option>
      <option v-for="option in jumpOptions" :key="option.key" :value="option.key">{{ option.label }}</option>
    </select>
    <button class="button secondary" type="button" :disabled="!selectedRect() || !jumpFromKey || !jumpToKey || Boolean(busy)" @click="setNavigationJump">设为跳转动作区域</button>
    <p class="safety-note">庭院入口与探索地图的动作区域自动视为跳转；任务偏离到其他已校准页面时，沿最短跳转逐步返回，每步都需唯一识别到预期页面，最多 8 步、120 秒。</p>
    <div v-if="draftConfig" class="click-settings">
      <label>全局延时下限<input v-model.number="draftConfig.clickDelay.minimumMs" type="number" min="0" /></label>
      <label>全局延时上限<input v-model.number="draftConfig.clickDelay.maximumMs" type="number" min="0" /></label>
      <label>全局按压下限<input v-model.number="draftConfig.pressDuration.minimumMs" type="number" min="1" /></label>
      <label>全局按压上限<input v-model.number="draftConfig.pressDuration.maximumMs" type="number" min="1" /></label>
    </div>
    <label v-if="draftConfig?.kind === 'realmRaid' && draftConfig.realmRaid" for="failure-limit">连续失败暂停上限</label>
    <input v-if="draftConfig?.kind === 'realmRaid' && draftConfig.realmRaid" id="failure-limit" v-model.number="draftConfig.realmRaid.failureLimit" type="number" min="1" max="9" step="1" />
    <label v-if="draftConfig?.kind === 'hardExploration' && draftConfig.exploration" for="exploration-failure-limit">连续失败暂停上限（需校准失败结算）</label>
    <input v-if="draftConfig?.kind === 'hardExploration' && draftConfig.exploration" id="exploration-failure-limit" v-model.number="draftConfig.exploration.failureLimit" type="number" min="1" max="9" step="1" />
    <ul v-if="draftConfig" class="calibration-summary">
      <li v-for="profile in draftConfig.states" :key="profile.state">{{ currentPageLabels[profile.state] }}：{{ profile.features.length }} 个识别区域<span v-if="profile.state === 'challenge' && draftConfig.kind === 'realmRaid'"> · {{ draftConfig.realmRaid?.opponents.length || 0 }} / 9 个对手（{{ draftConfig.realmRaid?.opponents.filter(item => item.availableFeatures.length).length || 0 }} 个已设可挑战特征） · {{ draftConfig.realmRaid?.refresh.features.length ? '刷新门禁已设置' : '缺少刷新门禁' }} · {{ draftConfig.realmRaid?.progressRewards.length || 0 }} / 3 个奖励</span><span v-else-if="profile.state === 'opponent' && draftConfig.kind === 'realmRaid'"> · {{ draftConfig.realmRaid?.opponents.filter(item => item.detail?.action && item.detail.features.length >= 2).length || 0 }} / 9 个对手已校准进攻区域和 2+ 项门禁</span><span v-else-if="profile.state === 'chapterMap' && draftConfig.kind === 'hardExploration'"> · {{ draftConfig.exploration?.targets.length || 0 }} 个固定目标区域（{{ draftConfig.exploration?.targets.filter(item => item.features.length).length || 0 }} 个已设识别特征） · {{ draftConfig.exploration?.markers.length || 0 }} 个目标标志 · {{ draftConfig.exploration?.searchArea ? '搜索区域已设置' : '未设搜索区域' }} · {{ draftConfig.exploration?.chapterEnd?.action && draftConfig.exploration.chapterEnd.features.length ? '章节结束宝箱已设置' : '未设章节结束宝箱' }}</span><span v-else-if="profile.state === 'defeat' && draftConfig.kind === 'hardExploration'"> · 可选 · {{ profile.action ? '动作已设置' : '缺少动作' }}</span><span v-else-if="profile.state !== 'battling'"> · {{ profile.action ? '动作已设置' : '缺少动作' }}<template v-if="draftConfig.kind === 'hardExploration' && profile.state === 'stageEntry'"> · {{ draftConfig.exploration?.chapterEntry.length ? '第 28 章入口门禁已设置' : '缺少第 28 章入口门禁' }}</template><template v-if="draftConfig.kind === 'hardExploration' && profile.state === 'chapterEntry'"> · {{ draftConfig.exploration?.chapterRequirements.length || 0 }} / 2+ 项章节门禁</template></span><span v-if="profile.requireStable"> · 等待稳定</span></li>
      <li v-for="page in draftConfig.navigation.pages" :key="page.id">导航页面“{{ page.name }}”：{{ page.features.length }} 个识别区域 <button class="button secondary" type="button" @click="removeNavigationPage(page.id)">删除</button></li>
      <li v-for="(edge, index) in draftConfig.navigation.edges" :key="`${pageRefKey(edge.from)}>${pageRefKey(edge.to)}`">跳转：{{ pageRefLabel(edge.from, draftConfig) }} → {{ pageRefLabel(edge.to, draftConfig) }} <button class="button secondary" type="button" @click="removeNavigationJump(index)">删除</button></li>
      <li v-for="popup in draftConfig.knownPopups" :key="popup.name">弹窗“{{ popup.name }}”：{{ popupScopeLabel(popup.page, draftConfig) }}</li>
    </ul>
    <details v-if="editableGroups.length" class="calibration-editor" data-testid="calibration-editor">
      <summary>编辑已添加的特征和区域（修改只作用于草稿，保存后生效）</summary>
      <details v-for="group in editableGroups" :key="group.key" class="calibration-group" :data-group="group.key">
        <summary>{{ group.title }}（{{ group.items.length }} 项）</summary>
        <ul>
          <li v-for="item in group.items" :key="item.key" :data-item="item.key" :class="{ highlighted: highlightedItemKey === item.key }">
            <span>{{ item.label }} · {{ formatRect(item.region) }}</span>
            <button class="button secondary" type="button" :aria-pressed="highlightedItemKey === item.key" @click="toggleCalibrationHighlight(item)">高亮</button>
            <button v-if="item.replace" class="button secondary" type="button" :disabled="!selectedRect() || Boolean(busy)" @click="replaceCalibrationItem(group.title, item)">用当前选区替换</button>
            <button class="button secondary" type="button" :disabled="Boolean(busy)" @click="removeCalibrationItem(group.title, item)">{{ item.removeLabel }}</button>
          </li>
        </ul>
      </details>
    </details>
  </div>
</template>
