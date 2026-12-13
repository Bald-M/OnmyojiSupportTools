import { describe, expect, it } from 'vitest'

import type { PageState } from '../types/device'
import { pageCalibrationHint, ticketGaugeHint } from './calibration-hints'

const realmRaidStates: PageState[] = ['activityEntry', 'stageEntry', 'challenge', 'opponent', 'battleReady', 'battling', 'reward', 'defeat']
const explorationStates: PageState[] = ['activityEntry', 'stageEntry', 'chapterEntry', 'chapterMap', 'battleReady', 'battling', 'reward', 'defeat']

describe('calibration hints', () => {
  it('gives every calibratable page and the ticket gauge a hint of at most three points', () => {
    const hints = [
      ...realmRaidStates.map((state) => pageCalibrationHint('realmRaid', state)),
      ...explorationStates.map((state) => pageCalibrationHint('hardExploration', state)),
      ticketGaugeHint,
    ]
    for (const hint of hints) {
      expect(hint).toBeDefined()
      expect(hint!.points.length).toBeGreaterThan(0)
      expect(hint!.points.length).toBeLessThanOrEqual(3)
    }
  })

  it('keeps the page-specific must and must-not points', () => {
    expect(pageCalibrationHint('hardExploration', 'reward')!.points.join()).toContain('不要只框“点击屏幕继续”')
    expect(pageCalibrationHint('realmRaid', 'reward')!.points.join()).not.toContain('点击屏幕继续')
    expect(pageCalibrationHint('realmRaid', 'opponent')!.points.join()).toContain('与面板位置无关')
    expect(ticketGaugeHint.points.join()).toContain('不要带上“/30”')
    expect(pageCalibrationHint('generic', 'returnChallenge')).toBeUndefined()
  })
})
