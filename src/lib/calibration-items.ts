import type { ActivityConfig, ActivityRect, PageRef, PageState, VisualFeature } from '../types/device'

// One calibrated region of a draft that can be removed, and, for single-value action regions, replaced.
export interface CalibrationItem {
  key: string
  label: string
  region: ActivityRect
  removeLabel: string
  remove: () => void
  replace?: (rect: ActivityRect) => void
}

export interface CalibrationGroup { key: string; title: string; items: CalibrationItem[] }

export function formatRect(rect: ActivityRect): string {
  return `(${rect.left}, ${rect.top}) ${rect.width}×${rect.height}`
}

function featureItems(key: string, name: string, features: VisualFeature[], afterRemove?: () => void): CalibrationItem[] {
  return features.map((feature, index) => ({
    key: `${key}.${index}`,
    label: `${name} ${index + 1}`,
    region: feature.region,
    removeLabel: '删除',
    remove: () => { features.splice(index, 1); afterRemove?.() },
  }))
}

// Every item mutates the draft passed in, so callers pass the reactive draft.
export function calibrationGroups(draft: ActivityConfig, pageLabels: Record<PageState, string>, pageName: (page: PageRef) => string): CalibrationGroup[] {
  const groups: CalibrationGroup[] = []
  const add = (key: string, title: string, items: CalibrationItem[]) => { if (items.length) groups.push({ key, title, items }) }

  for (const profile of draft.states) {
    const items = featureItems(`state.${profile.state}.feature`, '识别区域', profile.features)
    if (profile.action) items.push({
      key: `state.${profile.state}.action`, label: '动作区域', region: profile.action, removeLabel: '删除',
      remove: () => { profile.action = null }, replace: (rect) => { profile.action = rect },
    })
    add(`state.${profile.state}`, pageLabels[profile.state], items)
  }

  const raid = draft.realmRaid
  if (raid) {
    raid.opponents.forEach((opponent, index) => {
      const key = `opponent.${index}`
      const items: CalibrationItem[] = [{
        key: `${key}.action`, label: '对手区域', region: opponent.action, removeLabel: '删除对手',
        remove: () => { raid.opponents.splice(index, 1) }, replace: (rect) => { opponent.action = rect },
      }, ...featureItems(`${key}.available`, '可挑战特征', opponent.availableFeatures)]
      const detail = opponent.detail
      if (detail) {
        items.push(...featureItems(`${key}.detail`, '进攻门禁', detail.features))
        if (detail.action) items.push({
          key: `${key}.attack`, label: '进攻区域', region: detail.action, removeLabel: '删除',
          remove: () => { detail.action = null }, replace: (rect) => { detail.action = rect },
        })
      }
      add(key, `第 ${index + 1} 个对手`, items)
    })
    const refresh = raid.refresh
    const refreshItems = featureItems('refresh.feature', '刷新可用特征', refresh.features)
    if (refresh.action) refreshItems.push({
      key: 'refresh.action', label: '刷新区域', region: refresh.action, removeLabel: '删除',
      remove: () => { refresh.action = null }, replace: (rect) => { refresh.action = rect },
    })
    add('refresh', '九宫格刷新', refreshItems)
    raid.progressRewards.forEach((reward, index) => {
      const items: CalibrationItem[] = featureItems(`reward.${index}.feature`, '可领取特征', reward.features)
      if (reward.action) items.unshift({
        key: `reward.${index}.action`, label: '奖励区域', region: reward.action, removeLabel: '删除奖励',
        remove: () => { raid.progressRewards.splice(index, 1) }, replace: (rect) => { reward.action = rect },
      })
      add(`reward.${index}`, `第 ${index + 1} 个进度奖励`, items)
    })
  }

  const exploration = draft.exploration
  if (exploration) {
    add('chapterEntry', '第 28 章入口特征', featureItems('chapterEntry', '入口特征', exploration.chapterEntry))
    add('chapterRequirements', '章节门禁特征', featureItems('chapterRequirements', '门禁特征', exploration.chapterRequirements))
    exploration.targets.forEach((target, index) => {
      add(`target.${index}`, `第 ${index + 1} 个普通目标`, [{
        key: `target.${index}.action`, label: '目标区域', region: target.action, removeLabel: '删除目标',
        remove: () => { exploration.targets.splice(index, 1) }, replace: (rect) => { target.action = rect },
      }, ...featureItems(`target.${index}.feature`, '识别特征', target.features)])
    })
    add('markers', '目标标志', exploration.markers.map((marker, index) => ({
      key: `marker.${index}`, label: `“${marker.name}”（优先级 ${index + 1}）`, region: marker.feature.region, removeLabel: '删除',
      remove: () => { exploration.markers.splice(index, 1) },
    })))
    if (exploration.searchArea) add('searchArea', '目标搜索区域', [{
      key: 'searchArea', label: '搜索区域', region: exploration.searchArea, removeLabel: '删除',
      remove: () => { exploration.searchArea = null }, replace: (rect) => { exploration.searchArea = rect },
    }])
    const chest = exploration.chapterEnd
    if (chest) {
      const dropEmpty = () => { if (!chest.features.length && !chest.action) exploration.chapterEnd = null }
      const items = featureItems('chest.feature', '宝箱特征', chest.features, dropEmpty)
      if (chest.action) items.push({
        key: 'chest.action', label: '宝箱动作区域', region: chest.action, removeLabel: '删除',
        remove: () => { chest.action = null; dropEmpty() }, replace: (rect) => { chest.action = rect },
      })
      add('chest', '章节结束宝箱', items)
    }
  }

  const conditions = raid?.pauseConditions ?? exploration?.pauseConditions ?? []
  conditions.forEach((condition, index) => {
    add(`pause.${index}`, `安全暂停条件“${condition.name}”`, featureItems(`pause.${index}`, '条件特征', condition.features, () => {
      if (!condition.features.length) conditions.splice(conditions.indexOf(condition), 1)
    }))
  })

  draft.knownPopups.forEach((popup, index) => {
    add(`popup.${index}`, `弹窗“${popup.name}”`, [
      ...featureItems(`popup.${index}.feature`, '识别区域', popup.features),
      {
        key: `popup.${index}.close`, label: '关闭区域', region: popup.closeAction, removeLabel: '删除弹窗',
        remove: () => { draft.knownPopups.splice(index, 1) }, replace: (rect) => { popup.closeAction = rect },
      },
    ])
  })

  for (const page of draft.navigation.pages) add(`page.${page.id}`, `导航页面“${page.name}”`, featureItems(`page.${page.id}`, '识别区域', page.features))
  draft.navigation.edges.forEach((edge, index) => {
    add(`edge.${index}`, `跳转：${pageName(edge.from)} → ${pageName(edge.to)}`, [{
      key: `edge.${index}`, label: '跳转动作区域', region: edge.action, removeLabel: '删除跳转',
      remove: () => { draft.navigation.edges.splice(index, 1) }, replace: (rect) => { edge.action = rect },
    }])
  })

  return groups
}
