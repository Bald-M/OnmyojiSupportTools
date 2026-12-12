import { describe, expect, it } from 'vitest'

import type { ActivityConfig, ActivityRect, PageState, VisualFeature } from '../types/device'
import { calibrationGroups, formatRect, type CalibrationGroup } from './calibration-items'

const rect = (left: number): ActivityRect => ({ left, top: 1, width: 10, height: 20 })
const feature = (left: number): VisualFeature => ({ region: rect(left), signature: [] })
const labels = new Proxy({} as Record<PageState, string>, { get: (_target, key) => `页面${String(key)}` })
const pageName = () => '某页'

function raidDraft(): ActivityConfig {
  return {
    version: 2, id: 'raid', name: '突破', kind: 'realmRaid', frame: { width: 1280, height: 720, orientation: 'landscape' },
    states: [{ state: 'challenge', features: [feature(1), feature(2)], action: rect(3), clickDelay: null, pressDuration: null, requireStable: false }],
    knownPopups: [{ name: '悬赏', features: [feature(4)], closeAction: rect(5), clickDelay: null, pressDuration: null, page: null }],
    matching: { threshold: 0.9, minimumMargin: 0.08 }, clickDelay: { minimumMs: 0, maximumMs: 0 }, pressDuration: { minimumMs: 1, maximumMs: 1 },
    realmRaid: {
      opponents: [
        { action: rect(10), availableFeatures: [feature(11)], detail: { features: [feature(12), feature(13)], action: rect(14) } },
        { action: rect(20), availableFeatures: [feature(21)] },
      ],
      refresh: { features: [feature(30)], action: rect(31) },
      progressRewards: [{ action: rect(40), features: [feature(41)] }],
      failureLimit: 3,
      pauseConditions: [{ name: '满员', features: [feature(50)] }],
    },
    exploration: null,
    navigation: { pages: [{ id: 'town', name: '町中', features: [feature(60), feature(61)] }], edges: [{ from: { kind: 'custom', value: 'town' }, to: { kind: 'state', value: 'challenge' }, action: rect(62), clickDelay: null, pressDuration: null }] },
  }
}

function explorationDraft(): ActivityConfig {
  return {
    ...raidDraft(), id: 'explore', kind: 'hardExploration', realmRaid: null, knownPopups: [], navigation: { pages: [], edges: [] },
    exploration: {
      chapterEntry: [feature(1)], chapterRequirements: [feature(2), feature(3)],
      targets: [{ action: rect(4), features: [feature(5)] }],
      pauseConditions: [{ name: '体力不足', features: [feature(6), feature(7)] }],
      markers: [{ name: '普通', feature: feature(8) }, { name: '经验', feature: feature(9) }],
      searchArea: rect(10), chapterEnd: { features: [feature(11)], action: rect(12) }, failureLimit: 3,
    },
  }
}

function find(groups: CalibrationGroup[], key: string) {
  const item = groups.flatMap((group) => group.items).find((candidate) => candidate.key === key)
  if (!item) throw new Error(`missing ${key}`)
  return item
}
const groupsOf = (draft: ActivityConfig) => calibrationGroups(draft, labels, pageName)

describe('calibration items', () => {
  it('lists every calibrated region of a realm raid draft with its coordinates', () => {
    const groups = groupsOf(raidDraft())
    expect(groups.map((group) => group.title)).toEqual(['页面challenge', '第 1 个对手', '第 2 个对手', '九宫格刷新', '第 1 个进度奖励', '安全暂停条件“满员”', '弹窗“悬赏”', '导航页面“町中”', '跳转：某页 → 某页'])
    expect(groups[1]!.items.map((item) => item.label)).toEqual(['对手区域', '可挑战特征 1', '进攻门禁 1', '进攻门禁 2', '进攻区域'])
    expect(formatRect(find(groups, 'opponent.0.attack').region)).toBe('(14, 1) 10×20')
  })

  it('removes features one at a time and clears or replaces single-value regions', () => {
    const draft = raidDraft()
    find(groupsOf(draft), 'state.challenge.feature.0').remove()
    expect(draft.states[0]!.features).toEqual([feature(2)])
    find(groupsOf(draft), 'state.challenge.action').replace!(rect(99))
    expect(draft.states[0]!.action).toEqual(rect(99))
    find(groupsOf(draft), 'state.challenge.action').remove()
    expect(draft.states[0]!.action).toBeNull()

    find(groupsOf(draft), 'opponent.0.available.0').remove()
    find(groupsOf(draft), 'opponent.0.detail.1').remove()
    find(groupsOf(draft), 'opponent.0.attack').replace!(rect(98))
    expect(draft.realmRaid!.opponents[0]).toMatchObject({ availableFeatures: [], detail: { features: [feature(12)], action: rect(98) } })
    find(groupsOf(draft), 'opponent.0.attack').remove()
    expect(draft.realmRaid!.opponents[0]!.detail!.action).toBeNull()
    find(groupsOf(draft), 'opponent.1.action').replace!(rect(97))
    expect(draft.realmRaid!.opponents[1]!.action).toEqual(rect(97))
    find(groupsOf(draft), 'opponent.0.action').remove()
    expect(draft.realmRaid!.opponents.map((item) => item.action)).toEqual([rect(97)])

    find(groupsOf(draft), 'refresh.feature.0').remove()
    find(groupsOf(draft), 'refresh.action').replace!(rect(96))
    expect(draft.realmRaid!.refresh).toEqual({ features: [], action: rect(96) })
    find(groupsOf(draft), 'reward.0.feature.0').remove()
    find(groupsOf(draft), 'reward.0.action').replace!(rect(95))
    expect(draft.realmRaid!.progressRewards).toEqual([{ action: rect(95), features: [] }])
    find(groupsOf(draft), 'reward.0.action').remove()
    expect(draft.realmRaid!.progressRewards).toEqual([])

    find(groupsOf(draft), 'pause.0.0').remove()
    expect(draft.realmRaid!.pauseConditions).toEqual([])

    find(groupsOf(draft), 'popup.0.feature.0').remove()
    find(groupsOf(draft), 'popup.0.close').replace!(rect(94))
    expect(draft.knownPopups[0]).toMatchObject({ features: [], closeAction: rect(94) })
    find(groupsOf(draft), 'popup.0.close').remove()
    expect(draft.knownPopups).toEqual([])

    find(groupsOf(draft), 'page.town.1').remove()
    expect(draft.navigation.pages[0]!.features).toEqual([feature(60)])
    find(groupsOf(draft), 'edge.0').replace!(rect(93))
    expect(draft.navigation.edges[0]!.action).toEqual(rect(93))
    find(groupsOf(draft), 'edge.0').remove()
    expect(draft.navigation.edges).toEqual([])
  })

  it('removes and replaces hard exploration gates, targets, markers, search area and chest', () => {
    const draft = explorationDraft()
    const exploration = draft.exploration!
    find(groupsOf(draft), 'chapterEntry.0').remove()
    find(groupsOf(draft), 'chapterRequirements.1').remove()
    expect(exploration).toMatchObject({ chapterEntry: [], chapterRequirements: [feature(2)] })
    find(groupsOf(draft), 'target.0.feature.0').remove()
    find(groupsOf(draft), 'target.0.action').replace!(rect(90))
    expect(exploration.targets).toEqual([{ action: rect(90), features: [] }])
    find(groupsOf(draft), 'target.0.action').remove()
    expect(exploration.targets).toEqual([])
    find(groupsOf(draft), 'marker.0').remove()
    expect(exploration.markers.map((marker) => marker.name)).toEqual(['经验'])
    expect(find(groupsOf(draft), 'marker.0').label).toBe('“经验”（优先级 1）')
    find(groupsOf(draft), 'searchArea').replace!(rect(91))
    expect(exploration.searchArea).toEqual(rect(91))
    find(groupsOf(draft), 'searchArea').remove()
    expect(exploration.searchArea).toBeNull()
    find(groupsOf(draft), 'pause.0.0').remove()
    expect(exploration.pauseConditions).toEqual([{ name: '体力不足', features: [feature(7)] }])
    find(groupsOf(draft), 'chest.action').replace!(rect(92))
    expect(exploration.chapterEnd!.action).toEqual(rect(92))
    find(groupsOf(draft), 'chest.action').remove()
    expect(exploration.chapterEnd).toEqual({ features: [feature(11)], action: null })
    find(groupsOf(draft), 'chest.feature.0').remove()
    expect(exploration.chapterEnd).toBeNull()
  })
})
