import type { ActivityKind, PageState } from '../types/device'

// Short, in-place calibration guidance. README only gives a step overview and points here,
// so these strings are the single source for "what to box / what to avoid" on each page.
export interface CalibrationHint {
  /** At most three short points, always visible. */
  points: string[]
  /** Longer explanation, collapsed by default. */
  details?: string
}

const activityEntry: CalibrationHint = {
  points: ['识别区域：庭院中位置固定的界面元素。', '动作区域：探索入口，自动视为跳转到探索地图。'],
}

const battleReady: CalibrationHint = {
  points: ['动作区域：“准备”按钮。', '过场动画容易误判时，勾选“动作前等待画面稳定”。'],
}

const realmRaidHints: Partial<Record<PageState, CalibrationHint>> = {
  activityEntry,
  stageEntry: {
    points: ['识别区域：探索地图上位置固定的界面元素。', '动作区域：结界突破入口，自动视为跳转到九宫格。'],
  },
  challenge: {
    points: [
      '按顺序框选九个对手区域，并分别添加“可挑战”特征。',
      '设置刷新区域并添加“刷新可用”特征。',
      '框选 3/6/9 奖励区域并分别添加“可领取”特征。',
    ],
    details: '程序只尝试通过可挑战门禁的未尝试对手；没有可信目标且刷新可用时才刷新。若某个弹窗只在点击结界刷新后出现，可把它的“弹窗适用范围”设为“仅点击结界刷新后”。',
  },
  opponent: {
    points: [
      '识别区域选与面板位置无关的内容（如被压暗的标题），不要框会跟着对手移动的详情面板。',
      '逐个点开九个对手，在“详情面板所属对手”中选中当前对手。',
      '为每个对手设置进攻区域，并添加目标详情和“消耗 1”两项进攻门禁。',
    ],
    details: '详情面板会贴着被点的对手弹出，位置随对手变化。识别对手详情时还要求某个对手的目标详情和“消耗 1”门禁大体匹配，所以邮箱等其他压暗屏幕的弹窗不会被当作对手详情。点击进攻后若仍识别为对手详情，任务会等待页面切换，不再检查门禁或重复点击；一直未切换会超时暂停。',
  },
  battleReady,
  battling: {
    points: ['只添加识别区域，此页没有动作区域；战斗中不做任何操作。'],
  },
  reward: {
    points: ['动作区域：点击继续领奖。', '胜利后回到九宫格才计一次。'],
  },
  defeat: {
    points: ['动作区域：点击继续返回九宫格。', '失败不计次，切换下一对手；连续失败达到上限会暂停。'],
  },
}

const explorationHints: Partial<Record<PageState, CalibrationHint>> = {
  activityEntry,
  stageEntry: {
    points: [
      '为“第二十八章”入口添加入口特征，并把它设为动作区域。',
      '程序不会滑动查找章节，入口必须在画面内。',
    ],
  },
  chapterEntry: {
    points: [
      '至少添加章节名和“困难”选中两项章节门禁。',
      '把“探索”按钮设为动作区域。',
      '运行时章节或难度不对会暂停，不会点击。',
    ],
  },
  chapterMap: {
    points: [
      '固定目标区域（1–6 个）只适合第一场；各区域的点击区域和识别区域不能互相重叠。',
      '连续刷章节：用“添加目标标志”紧贴目标头顶标志框选，再用“设为目标搜索区域”框出目标可能出现的范围。',
      '清完目标后出现宝箱时，校准宝箱特征和宝箱动作区域。',
    ],
    details: '章节内地图会随角色移动。程序在搜索区域内任意位置查找标志，多个标志按添加顺序优先（不预设首领优先）；另一个标志在同一位置得分相近、无法判断目标类型时暂停且不点击。点击宝箱后回到章节弹窗并重新点“探索”。画面内目标清完、剩余目标不在画面内时，可添加“章节内地图 → 困难第 28 章弹窗”跳转并框选左上角返回箭头，再在“已知弹窗”中校准退出确认框（适用范围选章节内地图，关闭区域框“确认”）；此后没有可信目标也没有宝箱时会退出并重新进入，重新进入后仍没有可信目标则暂停；未校准该跳转时直接暂停。点击一个目标后，进入战斗准备前不会再点其他目标；15 秒后仍停在章节内地图时重新查找并再点一次，重试后 15 秒仍未开战则退出并重新进入（未校准跳转时 60 秒超时暂停）。',
  },
  battleReady,
  battling: {
    points: ['只添加识别区域，此页没有动作区域；战斗中不操作技能、式神或阵容。'],
  },
  reward: {
    points: [
      '识别区域只框胜利结算才出现的内容（如掉落图标）。',
      '不要只框“点击屏幕继续”，否则失败页可能被误认作胜利。',
    ],
  },
  defeat: {
    points: ['可选：校准后失败不计次，连续失败达到上限暂停。', '不校准时，遇到失败页无法识别会暂停。'],
  },
}

export function pageCalibrationHint(kind: ActivityKind, state: PageState): CalibrationHint | undefined {
  if (kind === 'realmRaid') return realmRaidHints[state]
  if (kind === 'hardExploration') return explorationHints[state]
  return undefined
}

export const ticketGaugeHint: CalibrationHint = {
  points: [
    '按页面分别校准；页面特征至少取两处位置固定的界面元素，不要用随地图平移的卷轴标签。',
    '读数区域只框当前张数的两位数字（如“30/30”中的前一个“30”），不要带上“/30”。',
    '在 29/30 和 30/30 时各记录一次读数，完成后点“保存配置”。',
  ],
  details: '只读判定挑战券是否已满（30/30），不读出具体张数，也不切换任务；最多 4 个来源页面。页面特征只取一处时，弹窗压暗画面后可能误认成另一个页面。第二次记录自动沿用第一次的区域，两种读数过于接近时无法保存。20/30、10/30 等与 30/30 只差一位数字的张数在 4×4 特征下可能接近满额，建议在这些张数时各点一次“记录其他张数读数”，满额判定会避开它们。数字区域整块同色按遮挡处理；局部遮挡、渐变或带纹理的覆盖仍可能误判，确认数字完整可见后再读取。',
}
