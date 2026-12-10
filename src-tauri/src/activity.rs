use image::{GenericImageView, ImageReader};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    io::Cursor,
};

use crate::device::AppError;

pub const ACTIVITY_CONFIG_VERSION: u32 = 2;
/// Upper bound on page jumps taken while navigating back to a page the session needs.
pub const MAX_NAVIGATION_STEPS: u8 = 8;
/// Upper bound on the total time spent navigating before the session pauses.
pub const MAX_NAVIGATION_SECONDS: u64 = 120;

/// Recent clicks kept per activity session for loop detection, including the candidate click.
const CLICK_HISTORY_WINDOW: usize = 15;
/// Consecutive identical page actions are already suppressed, so a page action can occupy at most
/// eight of fifteen slots (A,B,A,C,...); reaching that is treated as running in place.
const SAME_CLICK_LIMIT: usize = 8;
/// Two actions each reaching this count inside the window form a ping-pong loop.
const PING_PONG_CLICK_LIMIT: usize = 6;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ActivityKind {
    #[default]
    Generic,
    RealmRaid,
    HardExploration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameSpec {
    pub width: u32,
    pub height: u32,
    pub orientation: Orientation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Orientation {
    Landscape,
    Portrait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn validate(self, frame: FrameSpec) -> Result<(), AppError> {
        let right = self.left.checked_add(self.width);
        let bottom = self.top.checked_add(self.height);
        if self.width == 0
            || self.height == 0
            || right.is_none_or(|v| v > frame.width)
            || bottom.is_none_or(|v| v > frame.height)
        {
            return Err(AppError::new(
                "ACTIVITY_REGION_INVALID",
                "活动区域无效或超出截图范围",
                "请重新框选截图内的区域",
            ));
        }
        Ok(())
    }

    pub fn overlaps(self, other: Rect) -> bool {
        self.left < other.left + other.width
            && other.left < self.left + self.width
            && self.top < other.top + other.height
            && other.top < self.top + self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PageState {
    ActivityEntry,
    StageEntry,
    Challenge,
    Opponent,
    BattleReady,
    Battling,
    Reward,
    Defeat,
    ReturnChallenge,
    ChapterEntry,
    ChapterMap,
}

/// A calibrated page: either a page state of the activity flow or a user-calibrated
/// navigation-only page.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum PageRef {
    State(PageState),
    Custom(String),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualFeature {
    pub region: Rect,
    /// Quantized 4x4 RGB means. These statistics cannot reconstruct the source pixels.
    pub signature: Vec<u8>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateProfile {
    pub state: PageState,
    pub features: Vec<VisualFeature>,
    pub action: Option<Rect>,
    #[serde(default)]
    pub click_delay: Option<TimingRange>,
    #[serde(default)]
    pub press_duration: Option<TimingRange>,
    /// Act only after the recognized page's regions match across two consecutive frames.
    #[serde(default)]
    pub require_stable: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchPolicy {
    pub threshold: f32,
    pub minimum_margin: f32,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimingRange {
    pub minimum_ms: u64,
    pub maximum_ms: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownPopup {
    pub name: String,
    pub features: Vec<VisualFeature>,
    pub close_action: Rect,
    #[serde(default)]
    pub click_delay: Option<TimingRange>,
    #[serde(default)]
    pub press_duration: Option<TimingRange>,
    /// The page this popup belongs to. `None` keeps the popup global.
    #[serde(default)]
    pub page: Option<PageRef>,
}

/// A user-calibrated page that only takes part in navigation.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationPage {
    pub id: String,
    pub name: String,
    pub features: Vec<VisualFeature>,
}

/// A page jump: tapping `action` on `from` is expected to arrive at `to`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationEdge {
    pub from: PageRef,
    pub to: PageRef,
    pub action: Rect,
    #[serde(default)]
    pub click_delay: Option<TimingRange>,
    #[serde(default)]
    pub press_duration: Option<TimingRange>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationConfig {
    #[serde(default)]
    pub pages: Vec<NavigationPage>,
    #[serde(default)]
    pub edges: Vec<NavigationEdge>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureAction {
    pub features: Vec<VisualFeature>,
    pub action: Option<Rect>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RealmRaidOpponent {
    pub available_features: Vec<VisualFeature>,
    pub action: Rect,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RealmRaidPauseCondition {
    pub name: String,
    pub features: Vec<VisualFeature>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RealmRaidConfig {
    pub opponents: Vec<RealmRaidOpponent>,
    pub refresh: FeatureAction,
    pub progress_rewards: Vec<FeatureAction>,
    pub attack_requirements: Vec<VisualFeature>,
    pub failure_limit: u8,
    #[serde(default)]
    pub pause_conditions: Vec<RealmRaidPauseCondition>,
}

/// One calibrated slot on the chapter map where a normal (non-boss) target can appear.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplorationTarget {
    pub features: Vec<VisualFeature>,
    pub action: Rect,
}

/// Maximum calibrated normal-target slots on the chapter map.
pub const EXPLORATION_TARGET_LIMIT: usize = 6;
/// Maximum calibrated target markers (normal targets, bosses) searched on the chapter map.
pub const EXPLORATION_MARKER_LIMIT: usize = 6;
/// Hard exploration does not spend raid tickets, so its run budget is larger than realm raid's.
pub const EXPLORATION_MAX_TARGET_RUNS: u32 = 200;

/// A target marker (for example the crossed-swords icon above a normal target or a boss) that is
/// searched anywhere inside the chapter map search area. Its region only defines the window size.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetMarker {
    pub name: String,
    pub feature: VisualFeature,
}

fn default_failure_limit() -> u8 {
    3
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplorationConfig {
    /// Must match on the exploration map before the chapter 28 entry is tapped.
    pub chapter_entry: Vec<VisualFeature>,
    /// Must all match on the chapter popup (chapter 28 title and selected hard difficulty).
    pub chapter_requirements: Vec<VisualFeature>,
    pub targets: Vec<ExplorationTarget>,
    #[serde(default)]
    pub pause_conditions: Vec<RealmRaidPauseCondition>,
    /// Searched in priority order after the fixed target slots.
    #[serde(default)]
    pub markers: Vec<TargetMarker>,
    #[serde(default)]
    pub search_area: Option<Rect>,
    /// The chapter-end reward (chest) shown once no target is left; tapping it returns to the
    /// chapter popup so the chapter can be entered again.
    #[serde(default)]
    pub chapter_end: Option<FeatureAction>,
    #[serde(default = "default_failure_limit")]
    pub failure_limit: u8,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityConfig {
    pub version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: ActivityKind,
    pub frame: FrameSpec,
    pub states: Vec<StateProfile>,
    pub known_popups: Vec<KnownPopup>,
    pub matching: MatchPolicy,
    pub click_delay: TimingRange,
    pub press_duration: TimingRange,
    #[serde(default)]
    pub realm_raid: Option<RealmRaidConfig>,
    #[serde(default)]
    pub exploration: Option<ExplorationConfig>,
    #[serde(default)]
    pub navigation: NavigationConfig,
}

fn validate_timing_override(timing: Option<TimingRange>) -> Result<(), AppError> {
    if timing.is_some_and(|timing| timing.minimum_ms > timing.maximum_ms || timing.maximum_ms == 0)
    {
        return Err(AppError::new(
            "ACTIVITY_CONFIG_INVALID",
            "逐动作时序覆盖无效",
            "请修正该动作的时序范围",
        ));
    }
    Ok(())
}

fn validate_features(features: &[VisualFeature], frame: FrameSpec) -> Result<(), AppError> {
    for feature in features {
        feature.region.validate(frame)?;
        if feature.signature.len() != 48 {
            return Err(AppError::new(
                "ACTIVITY_FEATURE_INVALID",
                "视觉特征格式无效",
                "请重新校准该区域",
            ));
        }
    }
    Ok(())
}

impl ActivityConfig {
    /// Upgrades a stored configuration to the current version. Version 1 has no navigation
    /// pages, jumps or page-scoped popups, so its behavior is unchanged after the upgrade.
    /// Unknown versions are left untouched and rejected by [`Self::validate`].
    pub fn migrate(mut self) -> Self {
        if self.version == 1 {
            self.version = ACTIVITY_CONFIG_VERSION;
        }
        self
    }

    fn has_page(&self, page: &PageRef) -> bool {
        match page {
            PageRef::State(state) => self.states.iter().any(|profile| profile.state == *state),
            PageRef::Custom(id) => self.navigation.pages.iter().any(|item| item.id == *id),
        }
    }

    /// Every jump the session may take: the entry jumps implied by the activity flow's own
    /// page actions, followed by the user-calibrated jumps.
    pub fn navigation_edges(&self) -> Vec<NavigationEdge> {
        let entry_jumps: &[(PageState, PageState)] = match self.kind {
            ActivityKind::Generic | ActivityKind::RealmRaid => &[
                (PageState::ActivityEntry, PageState::StageEntry),
                (PageState::StageEntry, PageState::Challenge),
            ],
            ActivityKind::HardExploration => &[
                (PageState::ActivityEntry, PageState::StageEntry),
                (PageState::StageEntry, PageState::ChapterEntry),
                (PageState::ChapterEntry, PageState::ChapterMap),
            ],
        };
        let mut edges = Vec::new();
        for &(from, to) in entry_jumps {
            if let Some(profile) = self.states.iter().find(|profile| profile.state == from)
                && let Some(action) = profile.action
            {
                edges.push(NavigationEdge {
                    from: PageRef::State(from),
                    to: PageRef::State(to),
                    action,
                    click_delay: profile.click_delay,
                    press_duration: profile.press_duration,
                });
            }
        }
        edges.extend(self.navigation.edges.iter().cloned());
        edges
    }

    /// Features that must all match before a jump from `from` to `to` may be tapped, with the
    /// pause reason when they do not. These are the same gates the activity flow applies to
    /// that page action, so navigation can never tap past a check the flow would refuse.
    pub fn navigation_gate(
        &self,
        from: &PageRef,
        to: &PageRef,
    ) -> Option<(&[VisualFeature], &'static str)> {
        let exploration = self.exploration.as_ref()?;
        match (from, to) {
            (PageRef::State(PageState::StageEntry), PageRef::State(PageState::ChapterEntry)) => {
                Some((
                    &exploration.chapter_entry,
                    "探索地图上未找到已校准的第 28 章入口",
                ))
            }
            (PageRef::State(PageState::ChapterEntry), PageRef::State(PageState::ChapterMap)) => {
                Some((
                    &exploration.chapter_requirements,
                    "章节弹窗不是困难第 28 章，未发送输入",
                ))
            }
            _ => None,
        }
    }

    pub fn validate(&self) -> Result<(), AppError> {
        if self.version != ACTIVITY_CONFIG_VERSION {
            return Err(AppError::new(
                "ACTIVITY_CONFIG_VERSION",
                "不支持此活动配置版本",
                "请删除或重新校准该配置",
            ));
        }
        if self.id.trim().is_empty()
            || self.name.trim().is_empty()
            || self.frame.width == 0
            || self.frame.height == 0
        {
            return Err(AppError::new(
                "ACTIVITY_CONFIG_INVALID",
                "活动配置名称或画面尺寸无效",
                "请重新填写配置",
            ));
        }
        if !(0.0..=1.0).contains(&self.matching.threshold)
            || !(0.0..=1.0).contains(&self.matching.minimum_margin)
            || self.click_delay.minimum_ms > self.click_delay.maximum_ms
            || self.press_duration.minimum_ms == 0
            || self.press_duration.minimum_ms > self.press_duration.maximum_ms
        {
            return Err(AppError::new(
                "ACTIVITY_CONFIG_INVALID",
                "活动阈值或时序范围无效",
                "请修正配置范围",
            ));
        }
        let required: HashSet<_> = match self.kind {
            ActivityKind::Generic => vec![
                PageState::ActivityEntry,
                PageState::StageEntry,
                PageState::Challenge,
                PageState::Battling,
                PageState::Reward,
                PageState::ReturnChallenge,
            ],
            ActivityKind::RealmRaid => vec![
                PageState::ActivityEntry,
                PageState::StageEntry,
                PageState::Challenge,
                PageState::Opponent,
                PageState::BattleReady,
                PageState::Battling,
                PageState::Reward,
                PageState::Defeat,
            ],
            ActivityKind::HardExploration => vec![
                PageState::ActivityEntry,
                PageState::StageEntry,
                PageState::ChapterEntry,
                PageState::ChapterMap,
                PageState::BattleReady,
                PageState::Battling,
                PageState::Reward,
            ],
        }
        .into_iter()
        .collect();
        let mut present: HashSet<_> = self.states.iter().map(|profile| profile.state).collect();
        let mut expected_len = required.len();
        // The hard exploration defeat page is optional; without it a defeat stays unrecognized
        // and pauses the session.
        if self.kind == ActivityKind::HardExploration && present.remove(&PageState::Defeat) {
            expected_len += 1;
        }
        if present != required || self.states.len() != expected_len {
            return Err(AppError::new(
                "ACTIVITY_CONFIG_INCOMPLETE",
                "活动配置必须完整且不重复地校准所有页面状态",
                "请完成当前活动类型要求的全部页面校准",
            ));
        }
        for profile in &self.states {
            if profile.features.is_empty() {
                return Err(AppError::new(
                    "ACTIVITY_CONFIG_INVALID",
                    "每个页面状态至少需要一个识别区域",
                    "请完成页面校准",
                ));
            }
            for feature in &profile.features {
                feature.region.validate(self.frame)?;
                if feature.signature.len() != 48 {
                    return Err(AppError::new(
                        "ACTIVITY_FEATURE_INVALID",
                        "视觉特征格式无效",
                        "请重新校准该区域",
                    ));
                }
            }
            if let Some(action) = profile.action {
                action.validate(self.frame)?;
            }
            let uses_dynamic_action = matches!(
                (self.kind, profile.state),
                (ActivityKind::RealmRaid, PageState::Challenge)
                    | (ActivityKind::HardExploration, PageState::ChapterMap)
            );
            if profile.state != PageState::Battling
                && !uses_dynamic_action
                && profile.action.is_none()
            {
                return Err(AppError::new(
                    "ACTIVITY_CONFIG_INCOMPLETE",
                    "可操作页面缺少安全动作区域",
                    "请为当前活动中的每个可操作页面设置动作区域",
                ));
            }
            for timing in [profile.click_delay, profile.press_duration]
                .into_iter()
                .flatten()
            {
                if timing.minimum_ms > timing.maximum_ms || timing.maximum_ms == 0 {
                    return Err(AppError::new(
                        "ACTIVITY_CONFIG_INVALID",
                        "逐动作时序覆盖无效",
                        "请修正该页面动作的时序范围",
                    ));
                }
            }
        }
        for popup in &self.known_popups {
            if popup.features.is_empty() {
                return Err(AppError::new(
                    "ACTIVITY_CONFIG_INVALID",
                    "已知弹窗缺少识别区域",
                    "请重新校准弹窗",
                ));
            }
            popup.close_action.validate(self.frame)?;
            for feature in &popup.features {
                feature.region.validate(self.frame)?;
            }
            for timing in [popup.click_delay, popup.press_duration]
                .into_iter()
                .flatten()
            {
                if timing.minimum_ms > timing.maximum_ms || timing.maximum_ms == 0 {
                    return Err(AppError::new(
                        "ACTIVITY_CONFIG_INVALID",
                        "弹窗关闭时序覆盖无效",
                        "请修正弹窗动作时序范围",
                    ));
                }
            }
        }
        let mut page_ids = HashSet::new();
        for page in &self.navigation.pages {
            if page.id.trim().is_empty()
                || page.name.trim().is_empty()
                || page.features.is_empty()
                || !page_ids.insert(page.id.as_str())
            {
                return Err(AppError::new(
                    "ACTIVITY_NAVIGATION_INVALID",
                    "导航页面缺少名称、识别区域或标识重复",
                    "请重新校准该导航页面",
                ));
            }
            validate_features(&page.features, self.frame)?;
        }
        let mut jumps = HashSet::new();
        for edge in &self.navigation.edges {
            let touches_battle = [&edge.from, &edge.to].into_iter().any(
                |page| matches!(page, PageRef::State(state) if is_battle_or_settlement(*state)),
            );
            if edge.from == edge.to
                || touches_battle
                || !self.has_page(&edge.from)
                || !self.has_page(&edge.to)
                || !jumps.insert((&edge.from, &edge.to))
            {
                return Err(AppError::new(
                    "ACTIVITY_NAVIGATION_INVALID",
                    "页面跳转引用了不存在的页面、指向自身、重复，或涉及战斗与结算页面",
                    "请检查跳转的起点与预期到达页面",
                ));
            }
            edge.action.validate(self.frame)?;
            validate_timing_override(edge.click_delay)?;
            validate_timing_override(edge.press_duration)?;
        }
        if self
            .known_popups
            .iter()
            .filter_map(|popup| popup.page.as_ref())
            .any(|page| !self.has_page(page))
        {
            return Err(AppError::new(
                "ACTIVITY_NAVIGATION_INVALID",
                "已知弹窗所属页面不存在",
                "请重新选择弹窗所属页面或设为全局",
            ));
        }
        match (&self.kind, &self.realm_raid, &self.exploration) {
            (ActivityKind::Generic, None, None) => {}
            (ActivityKind::HardExploration, None, Some(exploration)) => {
                exploration.validate(self.frame)?;
            }
            (ActivityKind::RealmRaid, Some(realm_raid), None) => {
                if realm_raid.opponents.len() != 9 {
                    return Err(AppError::new(
                        "REALM_RAID_OPPONENTS_INVALID",
                        "结界突破必须配置九个对手区域",
                        "请按九宫格顺序依次框选全部对手",
                    ));
                }
                for opponent in &realm_raid.opponents {
                    if opponent.available_features.is_empty() {
                        return Err(AppError::new(
                            "REALM_RAID_OPPONENTS_INVALID",
                            "每个对手区域都需要可挑战视觉特征",
                            "请为九个对手分别添加可挑战特征",
                        ));
                    }
                    opponent.action.validate(self.frame)?;
                    validate_features(&opponent.available_features, self.frame)?;
                }
                if realm_raid.refresh.features.is_empty() {
                    return Err(AppError::new(
                        "REALM_RAID_REFRESH_INVALID",
                        "结界突破缺少可用刷新特征",
                        "请在刷新可用时添加识别区域",
                    ));
                }
                let refresh_action = realm_raid.refresh.action.ok_or_else(|| {
                    AppError::new(
                        "REALM_RAID_REFRESH_INVALID",
                        "结界突破缺少刷新动作区域",
                        "请框选刷新按钮",
                    )
                })?;
                refresh_action.validate(self.frame)?;
                validate_features(&realm_raid.refresh.features, self.frame)?;
                if realm_raid.progress_rewards.len() != 3 {
                    return Err(AppError::new(
                        "REALM_RAID_REWARDS_INVALID",
                        "结界突破必须配置 3/6/9 三个进度奖励",
                        "请依次配置三个可领取奖励区域",
                    ));
                }
                for reward in &realm_raid.progress_rewards {
                    if reward.features.is_empty() {
                        return Err(AppError::new(
                            "REALM_RAID_REWARDS_INVALID",
                            "进度奖励缺少可领取视觉特征",
                            "请在奖励可领取时添加识别区域",
                        ));
                    }
                    let reward_action = reward.action.ok_or_else(|| {
                        AppError::new(
                            "REALM_RAID_REWARDS_INVALID",
                            "进度奖励缺少动作区域",
                            "请重新框选奖励区域",
                        )
                    })?;
                    reward_action.validate(self.frame)?;
                    validate_features(&reward.features, self.frame)?;
                }
                if realm_raid.attack_requirements.len() < 2 {
                    return Err(AppError::new(
                        "REALM_RAID_ATTACK_INVALID",
                        "进攻前至少需要目标详情和消耗 1 两项特征",
                        "请在对手详情页添加两项进攻门禁特征",
                    ));
                }
                validate_features(&realm_raid.attack_requirements, self.frame)?;
                if !(1..=9).contains(&realm_raid.failure_limit) {
                    return Err(AppError::new(
                        "REALM_RAID_FAILURE_LIMIT_INVALID",
                        "连续失败上限必须在 1 到 9 之间",
                        "请修正安全暂停上限",
                    ));
                }
                for condition in &realm_raid.pause_conditions {
                    if condition.name.trim().is_empty() || condition.features.is_empty() {
                        return Err(AppError::new(
                            "REALM_RAID_PAUSE_CONDITION_INVALID",
                            "安全暂停条件缺少名称或视觉特征",
                            "请重新校准无票等暂停条件",
                        ));
                    }
                    validate_features(&condition.features, self.frame)?;
                }
            }
            _ => {
                return Err(AppError::new(
                    "ACTIVITY_KIND_CONFIG_INVALID",
                    "活动类型与专用配置不一致",
                    "请重新创建活动配置",
                ));
            }
        }
        Ok(())
    }

    /// Pause conditions configured for the activity kind; empty for generic activities.
    pub fn pause_conditions(&self) -> &[RealmRaidPauseCondition] {
        if let Some(realm_raid) = &self.realm_raid {
            &realm_raid.pause_conditions
        } else if let Some(exploration) = &self.exploration {
            &exploration.pause_conditions
        } else {
            &[]
        }
    }

    #[cfg(test)]
    pub(crate) fn example_for_test() -> Self {
        let frame = FrameSpec {
            width: 1280,
            height: 720,
            orientation: Orientation::Landscape,
        };
        let feature = VisualFeature {
            region: Rect {
                left: 0,
                top: 0,
                width: 16,
                height: 16,
            },
            signature: vec![0; 48],
        };
        let states = [
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::Challenge,
            PageState::Battling,
            PageState::Reward,
            PageState::ReturnChallenge,
        ]
        .into_iter()
        .map(|state| StateProfile {
            state,
            features: vec![feature.clone()],
            action: (state != PageState::Battling).then_some(feature.region),
            click_delay: None,
            press_duration: None,
            require_stable: false,
        })
        .collect();
        Self {
            version: ACTIVITY_CONFIG_VERSION,
            id: "config".into(),
            name: "test".into(),
            kind: ActivityKind::Generic,
            frame,
            states,
            known_popups: vec![],
            matching: MatchPolicy {
                threshold: 0.9,
                minimum_margin: 0.1,
            },
            click_delay: TimingRange {
                minimum_ms: 300,
                maximum_ms: 900,
            },
            press_duration: TimingRange {
                minimum_ms: 45,
                maximum_ms: 120,
            },
            realm_raid: None,
            exploration: None,
            navigation: NavigationConfig::default(),
        }
    }
}

impl ExplorationConfig {
    fn validate(&self, frame: FrameSpec) -> Result<(), AppError> {
        if self.chapter_entry.is_empty() {
            return Err(AppError::new(
                "EXPLORATION_CHAPTER_INVALID",
                "缺少第 28 章入口识别特征",
                "请在探索地图上框选“第二十八章”入口添加特征",
            ));
        }
        validate_features(&self.chapter_entry, frame)?;
        if self.chapter_requirements.len() < 2 {
            return Err(AppError::new(
                "EXPLORATION_CHAPTER_INVALID",
                "章节弹窗至少需要章节名与“困难”选中两项门禁特征",
                "请在困难第 28 章弹窗上添加两项章节门禁特征",
            ));
        }
        validate_features(&self.chapter_requirements, frame)?;
        if self.targets.len() > EXPLORATION_TARGET_LIMIT
            || (self.targets.is_empty() && self.markers.is_empty())
        {
            return Err(AppError::new(
                "EXPLORATION_TARGETS_INVALID",
                "需要 1 到 6 个普通目标区域，或至少一个目标标志",
                "请在章节内地图上框选普通目标位置或目标标志",
            ));
        }
        if self.markers.len() > EXPLORATION_MARKER_LIMIT {
            return Err(AppError::new(
                "EXPLORATION_MARKERS_INVALID",
                "目标标志最多 6 个",
                "请删除多余的目标标志",
            ));
        }
        if !self.markers.is_empty() {
            let area = self.search_area.ok_or_else(|| {
                AppError::new(
                    "EXPLORATION_MARKERS_INVALID",
                    "使用目标标志时需要设置目标搜索区域",
                    "请在章节内地图上框选目标可能出现的范围",
                )
            })?;
            area.validate(frame)?;
            for marker in &self.markers {
                validate_features(std::slice::from_ref(&marker.feature), frame)?;
                if marker.name.trim().is_empty()
                    || marker.feature.region.width > area.width
                    || marker.feature.region.height > area.height
                {
                    return Err(AppError::new(
                        "EXPLORATION_MARKERS_INVALID",
                        "目标标志缺少名称或比搜索区域还大",
                        "请命名目标标志并扩大搜索区域",
                    ));
                }
            }
        }
        if let Some(chapter_end) = &self.chapter_end {
            let action = chapter_end.action.ok_or_else(|| {
                AppError::new(
                    "EXPLORATION_CHAPTER_END_INVALID",
                    "章节结束宝箱缺少动作区域",
                    "请框选宝箱的点击区域",
                )
            })?;
            if chapter_end.features.is_empty() {
                return Err(AppError::new(
                    "EXPLORATION_CHAPTER_END_INVALID",
                    "章节结束宝箱缺少识别特征",
                    "请在宝箱出现时添加识别区域",
                ));
            }
            action.validate(frame)?;
            validate_features(&chapter_end.features, frame)?;
        }
        if !(1..=9).contains(&self.failure_limit) {
            return Err(AppError::new(
                "EXPLORATION_FAILURE_LIMIT_INVALID",
                "连续失败上限必须在 1 到 9 之间",
                "请修正安全暂停上限",
            ));
        }
        for (index, target) in self.targets.iter().enumerate() {
            if target.features.is_empty() {
                return Err(AppError::new(
                    "EXPLORATION_TARGETS_INVALID",
                    "每个普通目标区域都需要识别特征",
                    "请为每个目标区域添加普通目标标志特征",
                ));
            }
            target.action.validate(frame)?;
            validate_features(&target.features, frame)?;
            // Overlapping click or feature areas let one real target match two slots, so the
            // chosen slot (and where it taps) would be ambiguous.
            let overlaps = |other: &ExplorationTarget| {
                rects_overlap(other.action, target.action)
                    || other.features.iter().any(|a| {
                        target
                            .features
                            .iter()
                            .any(|b| rects_overlap(a.region, b.region))
                    })
            };
            if self.targets[..index].iter().any(overlaps) {
                return Err(AppError::new(
                    "EXPLORATION_TARGETS_INVALID",
                    "普通目标的点击区域或识别区域不能互相重叠",
                    "请重新框选互不重叠的目标区域",
                ));
            }
        }
        for condition in &self.pause_conditions {
            if condition.name.trim().is_empty() || condition.features.is_empty() {
                return Err(AppError::new(
                    "EXPLORATION_PAUSE_CONDITION_INVALID",
                    "安全暂停条件缺少名称或视觉特征",
                    "请重新校准体力不足等暂停条件",
                ));
            }
            validate_features(&condition.features, frame)?;
        }
        Ok(())
    }
}

fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.left < b.left + b.width
        && b.left < a.left + a.width
        && a.top < b.top + b.height
        && b.top < a.top + a.height
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateScore {
    pub page: PageRef,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecognitionResult {
    pub matched_page: Option<PageRef>,
    pub matched_state: Option<PageState>,
    pub scores: Vec<CandidateScore>,
    pub reason: Option<String>,
}

fn decode_png(bytes: &[u8]) -> Result<image::DynamicImage, AppError> {
    ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| {
            AppError::new(
                "ACTIVITY_IMAGE_INVALID",
                "无法读取校准画面",
                "请刷新截图后重试",
            )
        })?
        .decode()
        .map_err(|_| {
            AppError::new(
                "ACTIVITY_IMAGE_INVALID",
                "校准画面不是有效 PNG",
                "请刷新截图后重试",
            )
        })
}

pub fn extract_feature(png: &[u8], region: Rect) -> Result<VisualFeature, AppError> {
    let image = decode_png(png)?;
    let frame = FrameSpec {
        width: image.width(),
        height: image.height(),
        orientation: orientation(image.width(), image.height()),
    };
    region.validate(frame)?;
    let mut signature = Vec::with_capacity(48);
    for grid_y in 0..4 {
        for grid_x in 0..4 {
            let x0 = region.left + region.width * grid_x / 4;
            let x1 = region.left + region.width * (grid_x + 1) / 4;
            let y0 = region.top + region.height * grid_y / 4;
            let y1 = region.top + region.height * (grid_y + 1) / 4;
            let mut sums = [0u64; 3];
            let mut count = 0u64;
            for y in y0..y1.max(y0 + 1).min(region.top + region.height) {
                for x in x0..x1.max(x0 + 1).min(region.left + region.width) {
                    let pixel = image.get_pixel(x, y).0;
                    for channel in 0..3 {
                        sums[channel] += u64::from(pixel[channel]);
                    }
                    count += 1;
                }
            }
            for sum in sums {
                signature.push((sum / count.max(1)) as u8);
            }
        }
    }
    Ok(VisualFeature { region, signature })
}

/// Rejects a frame whose size or orientation differs from the calibrated frame,
/// naming both so the pause reason is not confused with an unknown page.
pub fn ensure_frame_matches(width: u32, height: u32, frame: FrameSpec) -> Result<(), AppError> {
    if width == frame.width
        && height == frame.height
        && orientation(width, height) == frame.orientation
    {
        return Ok(());
    }
    Err(AppError::new(
        "ACTIVITY_FRAME_MISMATCH",
        format!(
            "截图尺寸或方向与活动配置不符：当前 {width}×{height}（{}），配置 {}×{}（{}）",
            orientation_label(orientation(width, height)),
            frame.width,
            frame.height,
            orientation_label(frame.orientation),
        ),
        "请切回校准时的模拟器分辨率和方向，或重新校准",
    ))
}

fn orientation_label(orientation: Orientation) -> &'static str {
    match orientation {
        Orientation::Landscape => "横屏",
        Orientation::Portrait => "竖屏",
    }
}

fn orientation(width: u32, height: u32) -> Orientation {
    if width >= height {
        Orientation::Landscape
    } else {
        Orientation::Portrait
    }
}

fn feature_score(actual: &VisualFeature, expected: &VisualFeature) -> f32 {
    let difference: u32 = actual
        .signature
        .iter()
        .zip(&expected.signature)
        .map(|(a, b)| u32::from(a.abs_diff(*b)))
        .sum();
    1.0 - difference as f32 / (expected.signature.len() as f32 * 255.0)
}

fn score_features(png: &[u8], features: &[VisualFeature]) -> Result<f32, AppError> {
    let total: f32 = features
        .iter()
        .map(|expected| {
            extract_feature(png, expected.region).map(|actual| feature_score(&actual, expected))
        })
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .sum();
    Ok(total / features.len() as f32)
}

pub fn features_match(
    png: &[u8],
    features: &[VisualFeature],
    threshold: f32,
) -> Result<bool, AppError> {
    if features.is_empty() {
        return Ok(false);
    }
    features.iter().try_fold(true, |matched, expected| {
        if !matched {
            return Ok(false);
        }
        let actual = extract_feature(png, expected.region)?;
        Ok(feature_score(&actual, expected) >= threshold)
    })
}

/// A place inside the search area whose 4x4 signature matches a target marker.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkerMatch {
    pub region: Rect,
    pub score: f32,
}

/// Summed-area table of RGB channels so any window's 4x4 cell means cost O(1). A 1920x1080
/// frame sums to at most 255 * 1920 * 1080, which fits `u32`.
struct IntegralImage {
    width: u32,
    sums: Vec<[u32; 3]>,
}

impl IntegralImage {
    fn new(image: &image::DynamicImage) -> Self {
        let width = image.width();
        let height = image.height();
        let stride = width as usize + 1;
        let mut sums = vec![[0u32; 3]; stride * (height as usize + 1)];
        let rgb = image.to_rgb8();
        for y in 0..height as usize {
            let mut row = [0u32; 3];
            for x in 0..width as usize {
                let pixel = rgb.get_pixel(x as u32, y as u32).0;
                for channel in 0..3 {
                    row[channel] += u32::from(pixel[channel]);
                    sums[(y + 1) * stride + x + 1][channel] =
                        sums[y * stride + x + 1][channel] + row[channel];
                }
            }
        }
        Self { width, sums }
    }

    fn cell_mean(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> [u8; 3] {
        let stride = self.width as usize + 1;
        let at = |x: u32, y: u32| self.sums[y as usize * stride + x as usize];
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        let count = ((x1 - x0) * (y1 - y0)).max(1);
        let mut mean = [0u8; 3];
        for channel in 0..3 {
            mean[channel] = ((d[channel] + a[channel] - b[channel] - c[channel]) / count) as u8;
        }
        mean
    }

    /// Same cell layout as `extract_feature`, so scores equal a fresh calibration at `region`.
    fn signature(&self, region: Rect) -> [u8; 48] {
        let mut signature = [0u8; 48];
        for grid_y in 0..4 {
            for grid_x in 0..4 {
                let x0 = region.left + region.width * grid_x / 4;
                let x1 = (region.left + region.width * (grid_x + 1) / 4)
                    .max(x0 + 1)
                    .min(region.left + region.width);
                let y0 = region.top + region.height * grid_y / 4;
                let y1 = (region.top + region.height * (grid_y + 1) / 4)
                    .max(y0 + 1)
                    .min(region.top + region.height);
                let offset = ((grid_y * 4 + grid_x) * 3) as usize;
                signature[offset..offset + 3].copy_from_slice(&self.cell_mean(x0, y0, x1, y1));
            }
        }
        signature
    }
}

fn signature_score(actual: &[u8], expected: &[u8]) -> f32 {
    let difference: u32 = actual
        .iter()
        .zip(expected)
        .map(|(a, b)| u32::from(a.abs_diff(*b)))
        .sum();
    1.0 - difference as f32 / (expected.len() as f32 * 255.0)
}

/// One decoded frame prepared for target marker search; build it once per frame and reuse it
/// for every marker.
pub struct MarkerSearch {
    frame: FrameSpec,
    integral: IntegralImage,
}

impl MarkerSearch {
    pub fn new(png: &[u8]) -> Result<Self, AppError> {
        let image = decode_png(png)?;
        Ok(Self {
            frame: FrameSpec {
                width: image.width(),
                height: image.height(),
                orientation: orientation(image.width(), image.height()),
            },
            integral: IntegralImage::new(&image),
        })
    }

    /// The best-scoring window inside `area` whose 4x4 signature matches `marker` at least at
    /// `threshold`, or `None`. The marker's calibrated region only supplies the window size.
    pub fn best(
        &self,
        marker: &VisualFeature,
        area: Rect,
        threshold: f32,
    ) -> Result<Option<MarkerMatch>, AppError> {
        area.validate(self.frame)?;
        let (width, height) = (marker.region.width, marker.region.height);
        if width == 0 || height == 0 || width > area.width || height > area.height {
            return Ok(None);
        }
        let step = (width.min(height) / 8).max(1);
        let mut best: Option<MarkerMatch> = None;
        let mut top = area.top;
        while top + height <= area.top + area.height {
            let mut left = area.left;
            while left + width <= area.left + area.width {
                let region = Rect {
                    left,
                    top,
                    width,
                    height,
                };
                let score = signature_score(&self.integral.signature(region), &marker.signature);
                if score >= threshold && best.is_none_or(|kept| score > kept.score) {
                    best = Some(MarkerMatch { region, score });
                }
                left += step;
            }
            top += step;
        }
        Ok(best)
    }
}

/// Minimum per-region similarity between two consecutive frames for the screen to count as stable.
pub const STABLE_FRAME_THRESHOLD: f32 = 0.98;

/// Re-samples the regions of `features` from `png`; only the irreversible signatures are kept.
pub fn sample_regions(
    png: &[u8],
    features: &[VisualFeature],
) -> Result<Vec<VisualFeature>, AppError> {
    features
        .iter()
        .map(|feature| extract_feature(png, feature.region))
        .collect()
}

/// Two samples of the same regions are stable when every region stays at or above `threshold`.
pub fn regions_stable(
    previous: &[VisualFeature],
    current: &[VisualFeature],
    threshold: f32,
) -> bool {
    !current.is_empty()
        && previous.len() == current.len()
        && previous.iter().zip(current).all(|(before, after)| {
            before.region == after.region && feature_score(after, before) >= threshold
        })
}

pub fn recognize(png: &[u8], config: &ActivityConfig) -> Result<RecognitionResult, AppError> {
    config.validate()?;
    let image = decode_png(png)?;
    ensure_frame_matches(image.width(), image.height(), config.frame)?;
    let mut scores = Vec::with_capacity(config.states.len() + config.navigation.pages.len());
    for profile in &config.states {
        scores.push(CandidateScore {
            page: PageRef::State(profile.state),
            score: score_features(png, &profile.features)?,
        });
    }
    for page in &config.navigation.pages {
        scores.push(CandidateScore {
            page: PageRef::Custom(page.id.clone()),
            score: score_features(png, &page.features)?,
        });
    }
    scores.sort_by(|a, b| b.score.total_cmp(&a.score));
    let best = scores.first();
    let second = scores.get(1).map_or(0.0, |score| score.score);
    let matched_page = best
        .filter(|score| {
            score.score >= config.matching.threshold
                && score.score - second >= config.matching.minimum_margin
        })
        .map(|score| score.page.clone());
    let matched_state = match matched_page {
        Some(PageRef::State(state)) => Some(state),
        _ => None,
    };
    let reason = matched_page.is_none().then(|| {
        if best.is_none_or(|score| score.score < config.matching.threshold) {
            "lowConfidence".to_owned()
        } else {
            "ambiguous".to_owned()
        }
    });
    Ok(RecognitionResult {
        matched_page,
        matched_state,
        scores,
        reason,
    })
}

/// Finds the unique known popup on the frame. Global popups always apply; a page-scoped
/// popup applies only when its page is one of `pages` (the page last recognized and the
/// destination of a pending jump).
pub fn recognize_popup<'a>(
    png: &[u8],
    config: &'a ActivityConfig,
    pages: &[PageRef],
) -> Result<Option<&'a KnownPopup>, AppError> {
    let mut matches = Vec::new();
    for popup in config
        .known_popups
        .iter()
        .filter(|popup| popup.page.as_ref().is_none_or(|page| pages.contains(page)))
    {
        if score_features(png, &popup.features)? >= config.matching.threshold {
            matches.push(popup);
        }
    }
    Ok((matches.len() == 1).then(|| matches[0]))
}

/// Whether the activity flow allows moving from `previous` to `next`.
pub fn transition_allowed(
    kind: ActivityKind,
    previous: Option<PageState>,
    next: PageState,
) -> bool {
    match kind {
        ActivityKind::Generic => matches!(
            (previous, next),
            (None, PageState::ActivityEntry)
                | (Some(PageState::ActivityEntry), PageState::StageEntry)
                | (Some(PageState::StageEntry), PageState::Challenge)
                | (Some(PageState::Challenge), PageState::Battling)
                | (Some(PageState::Battling), PageState::Reward)
                | (Some(PageState::Reward), PageState::ReturnChallenge)
                | (Some(PageState::ReturnChallenge), PageState::Battling)
        ),
        ActivityKind::RealmRaid => matches!(
            (previous, next),
            (None, PageState::ActivityEntry)
                | (Some(PageState::ActivityEntry), PageState::StageEntry)
                | (Some(PageState::StageEntry), PageState::Challenge)
                | (Some(PageState::Challenge), PageState::Opponent)
                | (Some(PageState::Opponent), PageState::BattleReady)
                | (Some(PageState::BattleReady), PageState::Battling)
                | (Some(PageState::Battling), PageState::Reward)
                | (Some(PageState::Battling), PageState::Defeat)
                | (Some(PageState::Reward), PageState::Challenge)
                | (Some(PageState::Defeat), PageState::Challenge)
        ),
        ActivityKind::HardExploration => matches!(
            (previous, next),
            (None, PageState::ActivityEntry)
                | (Some(PageState::ActivityEntry), PageState::StageEntry)
                | (Some(PageState::StageEntry), PageState::ChapterEntry)
                | (Some(PageState::ChapterEntry), PageState::ChapterMap)
                | (Some(PageState::ChapterMap), PageState::BattleReady)
                | (Some(PageState::BattleReady), PageState::Battling)
                | (Some(PageState::Battling), PageState::Reward)
                | (Some(PageState::Reward), PageState::ChapterMap)
                | (Some(PageState::Battling), PageState::Defeat)
                | (Some(PageState::Defeat), PageState::ChapterMap)
                | (Some(PageState::ChapterMap), PageState::ChapterEntry)
        ),
    }
}

fn status_for(state: PageState) -> TaskStatus {
    match state {
        PageState::ActivityEntry | PageState::StageEntry | PageState::ChapterEntry => {
            TaskStatus::Navigating
        }
        PageState::Challenge
        | PageState::ReturnChallenge
        | PageState::Opponent
        | PageState::ChapterMap => TaskStatus::Ready,
        PageState::BattleReady => TaskStatus::Starting,
        PageState::Battling => TaskStatus::Battling,
        PageState::Reward | PageState::Defeat => TaskStatus::Rewarding,
    }
}

/// Battle and settlement pages: navigation never targets them, enters them, or leaves them,
/// so a battle can never be started, skipped or counted by navigating.
fn is_battle_or_settlement(state: PageState) -> bool {
    matches!(
        state,
        PageState::Battling | PageState::Reward | PageState::Defeat
    )
}

/// Pages the session needs next: the page it was last on, or a page the flow allows next.
pub fn navigation_targets(kind: ActivityKind, current: Option<PageState>) -> Vec<PageState> {
    if current.is_some_and(is_battle_or_settlement) {
        return Vec::new();
    }
    let all = [
        PageState::ActivityEntry,
        PageState::StageEntry,
        PageState::Challenge,
        PageState::Opponent,
        PageState::BattleReady,
        PageState::ReturnChallenge,
        PageState::ChapterEntry,
        PageState::ChapterMap,
    ];
    all.into_iter()
        .filter(|state| current == Some(*state) || transition_allowed(kind, current, *state))
        .collect()
}

/// The first jump of a shortest path from `from` to any of `targets`, or `None` when
/// `from` is a target or no path exists.
pub fn next_navigation_step(
    config: &ActivityConfig,
    from: &PageRef,
    targets: &[PageState],
) -> Option<NavigationEdge> {
    let is_target =
        |page: &PageRef| matches!(page, PageRef::State(state) if targets.contains(state));
    if is_target(from) {
        return None;
    }
    let edges = config.navigation_edges();
    let mut visited = HashSet::from([from.clone()]);
    let mut queue = VecDeque::new();
    for edge in edges.iter().filter(|edge| edge.from == *from) {
        if visited.insert(edge.to.clone()) {
            queue.push_back((edge.to.clone(), edge));
        }
    }
    while let Some((page, first)) = queue.pop_front() {
        if is_target(&page) {
            return Some(first.clone());
        }
        for edge in edges.iter().filter(|edge| edge.from == page) {
            if visited.insert(edge.to.clone()) {
                queue.push_back((edge.to.clone(), first));
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    Idle,
    Navigating,
    Ready,
    Starting,
    Battling,
    Rewarding,
    Paused,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum SafeAction {
    Page(PageState),
    RealmRaidOpponent(u8),
    RealmRaidRefresh,
    RealmRaidProgressReward(u8),
    ExplorationChapter,
    ExplorationTarget(u8),
    ExplorationMarker(u8),
    ExplorationChapterEnd,
    /// A page jump taken while navigating; the value is the expected destination.
    Navigation(PageRef),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationProgress {
    /// The page the last jump was taken from.
    pub from: PageRef,
    /// The page the last jump must arrive at.
    pub expected: PageRef,
    pub steps: u8,
}

/// A click sent by the activity session: only the action category, never screenshot data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClickRecord {
    Safe(SafeAction),
    ClosePopup(String),
}

impl ClickRecord {
    fn label(&self) -> String {
        match self {
            Self::Safe(SafeAction::Page(state)) => match state {
                PageState::ActivityEntry => "庭院探索入口",
                PageState::StageEntry => "探索地图结界突破入口",
                PageState::Challenge => "结界突破九宫格",
                PageState::Opponent => "对手详情",
                PageState::BattleReady => "战斗准备",
                PageState::Battling => "战斗中",
                PageState::Reward => "胜利奖励",
                PageState::Defeat => "失败结算",
                PageState::ReturnChallenge => "返回挑战页",
                PageState::ChapterEntry => "困难第 28 章探索",
                PageState::ChapterMap => "章节内地图",
            }
            .into(),
            Self::Safe(SafeAction::RealmRaidOpponent(index)) => {
                format!("结界对手 {}", u32::from(*index) + 1)
            }
            Self::Safe(SafeAction::RealmRaidRefresh) => "结界刷新".into(),
            Self::Safe(SafeAction::RealmRaidProgressReward(index)) => {
                format!("进度奖励 {}", u32::from(*index) + 1)
            }
            Self::Safe(SafeAction::ExplorationChapter) => "第 28 章入口".into(),
            Self::Safe(SafeAction::ExplorationTarget(index)) => {
                format!("普通目标 {}", u32::from(*index) + 1)
            }
            Self::Safe(SafeAction::ExplorationMarker(index)) => {
                format!("目标标志 {}", u32::from(*index) + 1)
            }
            Self::Safe(SafeAction::ExplorationChapterEnd) => "章节结束宝箱".into(),
            Self::Safe(SafeAction::Navigation(page)) => match page {
                PageRef::State(state) => {
                    format!("跳转到{}", Self::Safe(SafeAction::Page(*state)).label())
                }
                PageRef::Custom(_) => "跳转到导航页面".into(),
            },
            Self::ClosePopup(name) => format!("关闭弹窗 {name}"),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivitySession {
    pub config_id: String,
    pub status: TaskStatus,
    pub current_state: Option<PageState>,
    /// The page most recently recognized, including navigation-only pages.
    #[serde(default)]
    pub current_page: Option<PageRef>,
    #[serde(default)]
    pub navigation: Option<NavigationProgress>,
    pub target_runs: u32,
    pub completed_runs: u32,
    #[serde(default)]
    pub next_opponent_index: u8,
    #[serde(default)]
    pub attempted_opponents: Vec<u8>,
    #[serde(default)]
    pub failed_opponents: Vec<u8>,
    #[serde(default)]
    pub consecutive_failures: u8,
    pub retry_count: u8,
    pub pause_reason: Option<PauseReason>,
    pub last_safe_action: Option<SafeAction>,
    pub last_event: Option<TaskEvent>,
    #[serde(skip)]
    recent_clicks: VecDeque<ClickRecord>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PauseReason {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskEvent {
    pub kind: String,
    pub detail: String,
}

impl ActivitySession {
    pub fn idle() -> Self {
        Self {
            config_id: String::new(),
            status: TaskStatus::Idle,
            current_state: None,
            current_page: None,
            navigation: None,
            target_runs: 0,
            completed_runs: 0,
            next_opponent_index: 0,
            attempted_opponents: Vec::new(),
            failed_opponents: Vec::new(),
            consecutive_failures: 0,
            retry_count: 0,
            pause_reason: None,
            last_safe_action: None,
            last_event: None,
            recent_clicks: VecDeque::new(),
        }
    }

    #[cfg(test)]
    pub fn start(config_id: String, target_runs: u32) -> Result<Self, AppError> {
        Self::start_for(ActivityKind::RealmRaid, config_id, target_runs)
    }

    /// Starts a session whose run budget is bounded by the activity kind: realm raid and generic
    /// tasks by the 30-ticket capacity, hard exploration by `EXPLORATION_MAX_TARGET_RUNS`.
    pub fn start_for(
        kind: ActivityKind,
        config_id: String,
        target_runs: u32,
    ) -> Result<Self, AppError> {
        let maximum = if kind == ActivityKind::HardExploration {
            EXPLORATION_MAX_TARGET_RUNS
        } else {
            30
        };
        if config_id.trim().is_empty() || !(1..=maximum).contains(&target_runs) {
            return Err(AppError::new(
                "ACTIVITY_TARGET_RUNS_INVALID",
                format!("目标成功次数必须在 1 到 {maximum} 之间"),
                if kind == ActivityKind::HardExploration {
                    "请输入有限的探索成功次数"
                } else {
                    "请输入不超过挑战券持有上限的整数"
                },
            ));
        }
        Ok(Self {
            config_id,
            status: TaskStatus::Navigating,
            current_state: None,
            current_page: None,
            navigation: None,
            target_runs,
            completed_runs: 0,
            next_opponent_index: 0,
            attempted_opponents: Vec::new(),
            failed_opponents: Vec::new(),
            consecutive_failures: 0,
            retry_count: 0,
            pause_reason: None,
            last_safe_action: None,
            last_event: Some(TaskEvent {
                kind: "started".into(),
                detail: "activity session started".into(),
            }),
            recent_clicks: VecDeque::new(),
        })
    }

    pub fn observe_for(&mut self, kind: ActivityKind, state: PageState) -> Result<(), AppError> {
        if matches!(
            self.status,
            TaskStatus::Paused | TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Idle
        ) {
            return Err(AppError::new(
                "ACTIVITY_TRANSITION_INVALID",
                "当前任务状态不能继续转换",
                "请开始新任务或确认恢复",
            ));
        }
        let previous = self.current_state;
        if !transition_allowed(kind, previous, state) {
            return Err(AppError::new(
                "ACTIVITY_TRANSITION_INVALID",
                "识别到的页面不符合安全状态转换",
                "任务已停止输入，请检查当前页面",
            ));
        }
        self.status = status_for(state);
        let settled = previous == Some(PageState::Reward)
            && matches!(
                (kind, state),
                (ActivityKind::Generic, PageState::ReturnChallenge)
                    | (ActivityKind::RealmRaid, PageState::Challenge)
                    | (ActivityKind::HardExploration, PageState::ChapterMap)
            );
        if settled {
            self.recent_clicks.clear();
            self.completed_runs += 1;
            self.consecutive_failures = 0;
            if self.completed_runs >= self.target_runs {
                self.status = TaskStatus::Completed;
            }
        } else if previous == Some(PageState::Battling) && state == PageState::Defeat {
            self.consecutive_failures = self.consecutive_failures.saturating_add(1);
            if let Some(index) = self.attempted_opponents.last().copied()
                && !self.failed_opponents.contains(&index)
            {
                self.failed_opponents.push(index);
            }
        }
        self.current_state = Some(state);
        self.current_page = Some(PageRef::State(state));
        self.retry_count = 0;
        self.last_event = Some(TaskEvent {
            kind: "stateObserved".into(),
            detail: format!("{:?}", state),
        });
        Ok(())
    }

    /// Returns the pause message when sending `click` would repeat one action or ping-pong
    /// between two actions inside the recent click window.
    pub fn repeated_click(&self, click: &ClickRecord) -> Option<String> {
        let skip = self
            .recent_clicks
            .len()
            .saturating_sub(CLICK_HISTORY_WINDOW - 1);
        let window: Vec<&ClickRecord> = self
            .recent_clicks
            .iter()
            .skip(skip)
            .chain(std::iter::once(click))
            .collect();
        let count = |target: &ClickRecord| window.iter().filter(|item| **item == target).count();
        let repeats = count(click);
        if repeats >= SAME_CLICK_LIMIT {
            return Some(format!("重复点击：{}", click.label()));
        }
        if repeats >= PING_PONG_CLICK_LIMIT
            && let Some(other) = window
                .iter()
                .find(|item| **item != click && count(item) >= PING_PONG_CLICK_LIMIT)
        {
            return Some(format!("重复点击：{}/{}", click.label(), other.label()));
        }
        None
    }

    pub fn record_click(&mut self, click: ClickRecord) {
        self.recent_clicks.push_back(click);
        while self.recent_clicks.len() > CLICK_HISTORY_WINDOW {
            self.recent_clicks.pop_front();
        }
    }

    /// Restores the page status after navigation arrived back at the page the session was on.
    pub fn arrive_at_current(&mut self, state: PageState) {
        self.status = status_for(state);
        self.last_event = Some(TaskEvent {
            kind: "navigationArrived".into(),
            detail: format!("{:?}", state),
        });
    }

    pub fn pause(&mut self, reason: impl Into<String>) {
        let message = reason.into();
        self.recent_clicks.clear();
        self.status = TaskStatus::Paused;
        self.pause_reason = Some(PauseReason {
            code: "safetyPause".into(),
            message: message.clone(),
        });
        self.last_event = Some(TaskEvent {
            kind: "paused".into(),
            detail: message,
        });
    }
}

impl Default for ActivitySession {
    fn default() -> Self {
        Self::idle()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageBuffer, ImageFormat, Rgb};
    use std::io::Cursor;

    fn solid_png(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
        let image = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(width, height, Rgb(color)));
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn rejects_unknown_versions_and_out_of_bounds_regions() {
        let mut config = ActivityConfig::example_for_test();
        config.version = ACTIVITY_CONFIG_VERSION + 1;
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_CONFIG_VERSION"
        );

        config.version = ACTIVITY_CONFIG_VERSION;
        config.states[0].features[0].region.left = config.frame.width;
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_REGION_INVALID"
        );
    }

    #[test]
    fn counts_only_after_reward_returns_to_challenge() {
        let mut session = ActivitySession::start("config".into(), 1).unwrap();
        session
            .observe_for(ActivityKind::Generic, PageState::ActivityEntry)
            .unwrap();
        session
            .observe_for(ActivityKind::Generic, PageState::StageEntry)
            .unwrap();
        session
            .observe_for(ActivityKind::Generic, PageState::Challenge)
            .unwrap();
        session
            .observe_for(ActivityKind::Generic, PageState::Battling)
            .unwrap();
        session
            .observe_for(ActivityKind::Generic, PageState::Reward)
            .unwrap();
        assert_eq!(session.completed_runs, 0);
        session
            .observe_for(ActivityKind::Generic, PageState::ReturnChallenge)
            .unwrap();
        assert_eq!(session.completed_runs, 1);
        assert_eq!(session.status, TaskStatus::Completed);
    }

    #[test]
    fn limits_a_task_to_the_thirty_ticket_capacity() {
        assert!(ActivitySession::start("config".into(), 30).is_ok());
        assert_eq!(
            ActivitySession::start("config".into(), 31)
                .unwrap_err()
                .code,
            "ACTIVITY_TARGET_RUNS_INVALID"
        );
    }

    #[test]
    fn realm_raid_counts_wins_but_not_defeats() {
        let mut session = ActivitySession::start("config".into(), 2).unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::ActivityEntry)
            .unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::StageEntry)
            .unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::Challenge)
            .unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::Opponent)
            .unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::BattleReady)
            .unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::Battling)
            .unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::Defeat)
            .unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::Challenge)
            .unwrap();
        assert_eq!(session.completed_runs, 0);
        assert_eq!(session.consecutive_failures, 1);

        session
            .observe_for(ActivityKind::RealmRaid, PageState::Opponent)
            .unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::BattleReady)
            .unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::Battling)
            .unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::Reward)
            .unwrap();
        session
            .observe_for(ActivityKind::RealmRaid, PageState::Challenge)
            .unwrap();
        assert_eq!(session.completed_runs, 1);
        assert_eq!(session.consecutive_failures, 0);
        assert_ne!(session.status, TaskStatus::Completed);
    }

    #[test]
    fn realm_raid_requires_nine_opponents_and_a_refresh_action() {
        let mut config = ActivityConfig::example_for_test();
        config.kind = ActivityKind::RealmRaid;
        config.states = [
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::Challenge,
            PageState::Opponent,
            PageState::BattleReady,
            PageState::Battling,
            PageState::Reward,
            PageState::Defeat,
        ]
        .into_iter()
        .map(|state| StateProfile {
            state,
            features: config.states[0].features.clone(),
            action: (state != PageState::Battling).then_some(config.states[0].features[0].region),
            click_delay: None,
            press_duration: None,
            require_stable: false,
        })
        .collect();
        config.realm_raid = Some(RealmRaidConfig {
            opponents: vec![
                RealmRaidOpponent {
                    available_features: config.states[0].features.clone(),
                    action: config.states[0].features[0].region,
                };
                8
            ],
            refresh: FeatureAction {
                features: config.states[0].features.clone(),
                action: Some(config.states[0].features[0].region),
            },
            progress_rewards: vec![
                FeatureAction {
                    features: config.states[0].features.clone(),
                    action: Some(config.states[0].features[0].region),
                };
                3
            ],
            attack_requirements: vec![config.states[0].features[0].clone(); 2],
            failure_limit: 3,
            pause_conditions: vec![],
        });

        assert_eq!(
            config.validate().unwrap_err().code,
            "REALM_RAID_OPPONENTS_INVALID"
        );
        config
            .realm_raid
            .as_mut()
            .unwrap()
            .opponents
            .push(RealmRaidOpponent {
                available_features: config.states[0].features.clone(),
                action: config.states[0].features[0].region,
            });
        assert!(config.validate().is_ok());
    }

    #[test]
    fn recognizes_one_state_and_refuses_ambiguity_or_wrong_dimensions() {
        let red = solid_png(16, 16, [240, 10, 10]);
        let blue = solid_png(16, 16, [10, 10, 240]);
        let region = Rect {
            left: 0,
            top: 0,
            width: 16,
            height: 16,
        };
        let red_feature = extract_feature(&red, region).unwrap();
        let blue_feature = extract_feature(&blue, region).unwrap();
        assert_eq!(red_feature.signature.len(), 48);

        let mut config = ActivityConfig::example_for_test();
        config.frame = FrameSpec {
            width: 16,
            height: 16,
            orientation: Orientation::Landscape,
        };
        config.matching = MatchPolicy {
            threshold: 0.95,
            minimum_margin: 0.1,
        };
        config.states[0].features = vec![red_feature.clone()];
        for profile in &mut config.states[1..] {
            profile.features = vec![blue_feature.clone()];
        }
        assert_eq!(
            recognize(&red, &config).unwrap().matched_state,
            Some(PageState::ActivityEntry)
        );

        config.states[1].features = vec![red_feature];
        assert_eq!(recognize(&red, &config).unwrap().matched_state, None);
        assert_eq!(
            recognize(&solid_png(8, 8, [240, 10, 10]), &config)
                .unwrap_err()
                .code,
            "ACTIVITY_FRAME_MISMATCH"
        );
    }

    fn exploration_config() -> ActivityConfig {
        let mut config = ActivityConfig::example_for_test();
        let feature = config.states[0].features[0].clone();
        config.kind = ActivityKind::HardExploration;
        config.states = [
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::ChapterEntry,
            PageState::ChapterMap,
            PageState::BattleReady,
            PageState::Battling,
            PageState::Reward,
        ]
        .into_iter()
        .map(|state| StateProfile {
            state,
            features: vec![feature.clone()],
            action: (!matches!(state, PageState::Battling | PageState::ChapterMap))
                .then_some(feature.region),
            click_delay: None,
            press_duration: None,
            require_stable: false,
        })
        .collect();
        config.exploration = Some(ExplorationConfig {
            chapter_entry: vec![feature.clone()],
            chapter_requirements: vec![feature.clone(); 2],
            targets: (0..2)
                .map(|index| ExplorationTarget {
                    features: vec![VisualFeature {
                        region: Rect {
                            left: 100 * index,
                            top: 200,
                            width: 16,
                            height: 16,
                        },
                        signature: feature.signature.clone(),
                    }],
                    action: Rect {
                        left: 100 * index,
                        top: 100,
                        width: 50,
                        height: 50,
                    },
                })
                .collect(),
            pause_conditions: vec![],
            markers: vec![],
            search_area: None,
            chapter_end: None,
            failure_limit: 3,
        });
        config
    }

    #[test]
    fn hard_exploration_validates_chapter_gates_and_non_overlapping_targets() {
        assert!(exploration_config().validate().is_ok());

        let mut config = exploration_config();
        config
            .exploration
            .as_mut()
            .unwrap()
            .chapter_requirements
            .pop();
        assert_eq!(
            config.validate().unwrap_err().code,
            "EXPLORATION_CHAPTER_INVALID"
        );

        let mut config = exploration_config();
        config.exploration.as_mut().unwrap().chapter_entry.clear();
        assert_eq!(
            config.validate().unwrap_err().code,
            "EXPLORATION_CHAPTER_INVALID"
        );

        let mut config = exploration_config();
        config.exploration.as_mut().unwrap().targets[1].action.left = 25;
        assert_eq!(
            config.validate().unwrap_err().code,
            "EXPLORATION_TARGETS_INVALID"
        );

        let mut config = exploration_config();
        config.exploration.as_mut().unwrap().targets[1].features[0]
            .region
            .left = 8;
        assert_eq!(
            config.validate().unwrap_err().code,
            "EXPLORATION_TARGETS_INVALID"
        );

        let mut config = exploration_config();
        config.exploration.as_mut().unwrap().targets.clear();
        assert_eq!(
            config.validate().unwrap_err().code,
            "EXPLORATION_TARGETS_INVALID"
        );

        let mut config = exploration_config();
        config.exploration = None;
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_KIND_CONFIG_INVALID"
        );
    }

    #[test]
    fn stored_configs_without_an_exploration_section_still_load() {
        let mut stored = serde_json::to_value(ActivityConfig::example_for_test()).unwrap();
        stored.as_object_mut().unwrap().remove("exploration");
        let config: ActivityConfig = serde_json::from_value(stored).unwrap();
        assert!(config.exploration.is_none());
        assert!(config.validate().is_ok());
    }

    #[test]
    fn hard_exploration_counts_once_after_reward_returns_to_the_chapter_map() {
        let mut session = ActivitySession::start("config".into(), 2).unwrap();
        for state in [
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::ChapterEntry,
            PageState::ChapterMap,
            PageState::BattleReady,
            PageState::Battling,
            PageState::Reward,
        ] {
            session
                .observe_for(ActivityKind::HardExploration, state)
                .unwrap();
            assert_eq!(session.completed_runs, 0);
        }
        session
            .observe_for(ActivityKind::HardExploration, PageState::ChapterMap)
            .unwrap();
        assert_eq!(session.completed_runs, 1);
        assert_eq!(session.status, TaskStatus::Ready);

        assert_eq!(
            session
                .observe_for(ActivityKind::HardExploration, PageState::StageEntry)
                .unwrap_err()
                .code,
            "ACTIVITY_TRANSITION_INVALID"
        );
    }

    fn map_with_square(left: u32, top: u32) -> Vec<u8> {
        let mut image = ImageBuffer::from_pixel(32, 16, Rgb([240, 120, 10]));
        for y in top..top + 4 {
            for x in left..left + 4 {
                image.put_pixel(x, y, Rgb([250, 250, 250]));
            }
        }
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn marker_search_matches_a_fresh_calibration_anywhere_in_the_area() {
        let square = Rect {
            left: 3,
            top: 5,
            width: 4,
            height: 4,
        };
        let marker = extract_feature(&map_with_square(3, 5), square).unwrap();
        let area = Rect {
            left: 0,
            top: 0,
            width: 32,
            height: 16,
        };
        let frame = map_with_square(21, 9);
        let search = MarkerSearch::new(&frame).unwrap();

        let hit = search.best(&marker, area, 0.95).unwrap().unwrap();

        assert_eq!(
            (hit.region.left, hit.region.top, hit.score),
            (21, 9, 1.0),
            "integral-image score equals a fresh 4x4 calibration"
        );
        let calibrated = extract_feature(&frame, hit.region).unwrap();
        assert_eq!(calibrated.signature, marker.signature);
        // Outside the search area the same marker is not reported.
        let left_half = Rect { width: 16, ..area };
        assert!(search.best(&marker, left_half, 0.95).unwrap().is_none());
        let too_large = Rect { width: 33, ..area };
        assert!(search.best(&marker, too_large, 0.95).is_err());
    }

    #[test]
    fn hard_exploration_validates_markers_chest_failure_limit_and_optional_defeat() {
        let mut config = exploration_config();
        let feature = config.states[0].features[0].clone();
        {
            let exploration = config.exploration.as_mut().unwrap();
            exploration.targets.clear();
            exploration.markers = vec![TargetMarker {
                name: "首领".into(),
                feature: feature.clone(),
            }];
        }
        assert_eq!(
            config.validate().unwrap_err().code,
            "EXPLORATION_MARKERS_INVALID",
            "markers need a search area"
        );
        config.exploration.as_mut().unwrap().search_area = Some(Rect {
            left: 0,
            top: 0,
            width: 8,
            height: 8,
        });
        assert_eq!(
            config.validate().unwrap_err().code,
            "EXPLORATION_MARKERS_INVALID",
            "a 16x16 marker cannot fit an 8x8 search area"
        );
        config.exploration.as_mut().unwrap().search_area = Some(Rect {
            left: 0,
            top: 0,
            width: 640,
            height: 360,
        });
        assert!(config.validate().is_ok());

        config.exploration.as_mut().unwrap().chapter_end = Some(FeatureAction {
            features: vec![feature.clone()],
            action: None,
        });
        assert_eq!(
            config.validate().unwrap_err().code,
            "EXPLORATION_CHAPTER_END_INVALID"
        );
        config.exploration.as_mut().unwrap().chapter_end = Some(FeatureAction {
            features: vec![feature.clone()],
            action: Some(feature.region),
        });
        assert!(config.validate().is_ok());

        config.exploration.as_mut().unwrap().failure_limit = 0;
        assert_eq!(
            config.validate().unwrap_err().code,
            "EXPLORATION_FAILURE_LIMIT_INVALID"
        );
        config.exploration.as_mut().unwrap().failure_limit = 3;

        config.states.push(StateProfile {
            state: PageState::Defeat,
            features: vec![feature.clone()],
            action: Some(feature.region),
            click_delay: None,
            press_duration: None,
            require_stable: false,
        });
        assert!(config.validate().is_ok(), "the defeat page is optional");
        config.states.push(config.states.last().unwrap().clone());
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_CONFIG_INCOMPLETE"
        );
    }

    #[test]
    fn hard_exploration_settles_after_defeat_retry_and_re_enters_from_the_chapter_end() {
        let mut session =
            ActivitySession::start_for(ActivityKind::HardExploration, "config".into(), 2).unwrap();
        for state in [
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::ChapterEntry,
            PageState::ChapterMap,
            PageState::BattleReady,
            PageState::Battling,
            PageState::Defeat,
            PageState::ChapterMap,
            PageState::BattleReady,
            PageState::Battling,
            PageState::Reward,
        ] {
            session
                .observe_for(ActivityKind::HardExploration, state)
                .unwrap();
        }
        assert_eq!(session.completed_runs, 0);
        assert_eq!(session.consecutive_failures, 1);
        for state in [
            PageState::ChapterMap,
            PageState::ChapterEntry,
            PageState::ChapterMap,
        ] {
            session
                .observe_for(ActivityKind::HardExploration, state)
                .unwrap();
        }
        assert_eq!(session.completed_runs, 1);
        assert_eq!(session.consecutive_failures, 0);
    }

    #[test]
    fn run_budget_depends_on_the_activity_kind() {
        let start = |kind, runs| ActivitySession::start_for(kind, "config".into(), runs);
        assert!(start(ActivityKind::HardExploration, EXPLORATION_MAX_TARGET_RUNS).is_ok());
        assert!(
            start(
                ActivityKind::HardExploration,
                EXPLORATION_MAX_TARGET_RUNS + 1
            )
            .is_err()
        );
        assert!(start(ActivityKind::HardExploration, 0).is_err());
        assert!(start(ActivityKind::RealmRaid, 31).is_err());
        assert!(start(ActivityKind::Generic, 31).is_err());
    }

    fn refresh() -> ClickRecord {
        ClickRecord::Safe(SafeAction::RealmRaidRefresh)
    }

    fn opponent(index: u8) -> ClickRecord {
        ClickRecord::Safe(SafeAction::RealmRaidOpponent(index))
    }

    #[test]
    fn pauses_when_one_click_repeats_in_the_window() {
        let mut session = ActivitySession::start("config".into(), 1).unwrap();
        for index in 0..7 {
            assert_eq!(session.repeated_click(&refresh()), None);
            session.record_click(refresh());
            session.record_click(ClickRecord::Safe(SafeAction::RealmRaidProgressReward(
                index % 3,
            )));
        }

        assert_eq!(
            session.repeated_click(&refresh()).as_deref(),
            Some("重复点击：结界刷新")
        );
        assert_eq!(session.repeated_click(&opponent(0)), None);
    }

    #[test]
    fn pauses_when_two_clicks_ping_pong() {
        let mut session = ActivitySession::start("config".into(), 1).unwrap();
        for _ in 0..5 {
            session.record_click(opponent(0));
            session.record_click(refresh());
        }
        assert_eq!(session.repeated_click(&opponent(0)), None);
        session.record_click(opponent(0));

        assert_eq!(
            session.repeated_click(&refresh()).as_deref(),
            Some("重复点击：结界刷新/结界对手 1")
        );
        assert_eq!(session.repeated_click(&opponent(1)), None);
    }

    #[test]
    fn old_clicks_leave_the_window() {
        let mut session = ActivitySession::start("config".into(), 1).unwrap();
        for _ in 0..5 {
            session.record_click(ClickRecord::ClosePopup("公告".into()));
            session.record_click(refresh());
        }
        for index in 0..9 {
            session.record_click(opponent(index));
        }

        assert_eq!(
            session.repeated_click(&ClickRecord::ClosePopup("公告".into())),
            None
        );
        assert_eq!(session.repeated_click(&refresh()), None);
    }

    #[test]
    fn settlement_and_pause_clear_the_click_history() {
        let mut session = ActivitySession::start("config".into(), 2).unwrap();
        for state in [
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::Challenge,
            PageState::Battling,
            PageState::Reward,
        ] {
            session.observe_for(ActivityKind::Generic, state).unwrap();
        }
        let reward = ClickRecord::Safe(SafeAction::Page(PageState::Reward));
        for _ in 0..7 {
            session.record_click(reward.clone());
        }
        assert!(session.repeated_click(&reward).is_some());

        session
            .observe_for(ActivityKind::Generic, PageState::ReturnChallenge)
            .unwrap();
        assert_eq!(session.completed_runs, 1);
        assert_eq!(session.repeated_click(&reward), None);

        for _ in 0..7 {
            session.record_click(reward.clone());
        }
        session.pause("用户暂停");
        assert_eq!(session.repeated_click(&reward), None);
    }

    fn custom_page(id: &str) -> NavigationPage {
        NavigationPage {
            id: id.into(),
            name: id.into(),
            features: ActivityConfig::example_for_test().states[0]
                .features
                .clone(),
        }
    }

    fn jump(from: PageRef, to: PageRef) -> NavigationEdge {
        NavigationEdge {
            from,
            to,
            action: Rect {
                left: 2,
                top: 2,
                width: 4,
                height: 4,
            },
            click_delay: None,
            press_duration: None,
        }
    }

    fn custom(id: &str) -> PageRef {
        PageRef::Custom(id.into())
    }

    #[test]
    fn navigation_takes_the_first_jump_of_a_shortest_path() {
        let mut config = ActivityConfig::example_for_test();
        config.navigation.pages = ["town", "shop", "map"].map(custom_page).to_vec();
        config.navigation.edges = vec![
            jump(custom("town"), custom("shop")),
            jump(custom("shop"), custom("map")),
            jump(custom("map"), PageRef::State(PageState::ActivityEntry)),
            jump(custom("town"), PageRef::State(PageState::ActivityEntry)),
        ];
        config.validate().unwrap();
        let targets = navigation_targets(ActivityKind::Generic, None);
        assert_eq!(targets, vec![PageState::ActivityEntry]);
        let step = next_navigation_step(&config, &custom("town"), &targets).unwrap();
        assert_eq!(step.to, PageRef::State(PageState::ActivityEntry));
        assert_eq!(
            next_navigation_step(&config, &custom("shop"), &targets)
                .unwrap()
                .to,
            custom("map")
        );
        assert!(
            next_navigation_step(&config, &PageRef::State(PageState::ActivityEntry), &targets)
                .is_none()
        );
    }

    #[test]
    fn entry_page_actions_are_implicit_jumps_back_to_the_challenge_page() {
        let config = ActivityConfig::example_for_test();
        let targets = navigation_targets(ActivityKind::Generic, Some(PageState::Challenge));
        assert!(targets.contains(&PageState::Challenge));
        let step =
            next_navigation_step(&config, &PageRef::State(PageState::ActivityEntry), &targets)
                .unwrap();
        assert_eq!(step.to, PageRef::State(PageState::StageEntry));
        assert_eq!(step.action, config.states[0].action.unwrap());
    }

    #[test]
    fn battle_and_settlement_pages_are_never_navigation_targets() {
        for state in [PageState::Battling, PageState::Reward, PageState::Defeat] {
            assert!(navigation_targets(ActivityKind::RealmRaid, Some(state)).is_empty());
        }
        assert_eq!(
            navigation_targets(ActivityKind::Generic, Some(PageState::Challenge)),
            vec![PageState::Challenge]
        );
        assert_eq!(
            navigation_targets(ActivityKind::RealmRaid, Some(PageState::BattleReady)),
            vec![PageState::BattleReady]
        );
        let config = ActivityConfig::example_for_test();
        assert!(
            next_navigation_step(
                &config,
                &PageRef::State(PageState::ActivityEntry),
                &navigation_targets(ActivityKind::Generic, Some(PageState::Reward)),
            )
            .is_none()
        );
    }

    #[test]
    fn rejects_jumps_and_popups_that_reference_missing_pages() {
        let mut config = ActivityConfig::example_for_test();
        config.navigation.edges = vec![jump(custom("town"), custom("map"))];
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_NAVIGATION_INVALID"
        );
        config.navigation.pages = ["town", "map"].map(custom_page).to_vec();
        config.validate().unwrap();
        config
            .navigation
            .edges
            .push(jump(custom("town"), custom("map")));
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_NAVIGATION_INVALID"
        );
        config.navigation.edges.pop();
        config
            .navigation
            .edges
            .push(jump(custom("map"), custom("map")));
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_NAVIGATION_INVALID"
        );
        config.navigation.edges.pop();
        config
            .navigation
            .edges
            .push(jump(custom("map"), PageRef::State(PageState::Battling)));
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_NAVIGATION_INVALID"
        );
        config.navigation.edges.pop();
        config.known_popups.push(KnownPopup {
            name: "popup".into(),
            features: config.states[0].features.clone(),
            close_action: config.states[0].features[0].region,
            click_delay: None,
            press_duration: None,
            page: Some(custom("missing")),
        });
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_NAVIGATION_INVALID"
        );
        config.known_popups[0].page = Some(custom("map"));
        config.validate().unwrap();
    }

    #[test]
    fn version_one_configs_migrate_and_unknown_versions_stay_rejected() {
        let mut json = serde_json::to_value(ActivityConfig::example_for_test()).unwrap();
        let object = json.as_object_mut().unwrap();
        object.insert("version".into(), 1.into());
        object.remove("navigation");
        let legacy: ActivityConfig = serde_json::from_value(json.clone()).unwrap();
        let migrated = legacy.migrate();
        assert_eq!(migrated.version, ACTIVITY_CONFIG_VERSION);
        assert!(migrated.navigation.pages.is_empty() && migrated.navigation.edges.is_empty());
        migrated.validate().unwrap();

        json["version"] = (ACTIVITY_CONFIG_VERSION + 1).into();
        let future: ActivityConfig = serde_json::from_value(json).unwrap();
        assert_eq!(
            future.migrate().validate().unwrap_err().code,
            "ACTIVITY_CONFIG_VERSION"
        );
    }

    #[test]
    fn page_scoped_popups_only_apply_on_their_page() {
        let gray = solid_png(16, 16, [120, 120, 120]);
        let region = Rect {
            left: 0,
            top: 0,
            width: 16,
            height: 16,
        };
        let mut config = ActivityConfig::example_for_test();
        config.frame = FrameSpec {
            width: 16,
            height: 16,
            orientation: Orientation::Landscape,
        };
        config.known_popups.push(KnownPopup {
            name: "scoped".into(),
            features: vec![extract_feature(&gray, region).unwrap()],
            close_action: region,
            click_delay: None,
            press_duration: None,
            page: Some(PageRef::State(PageState::Challenge)),
        });
        let challenge = PageRef::State(PageState::Challenge);
        let stage = PageRef::State(PageState::StageEntry);
        assert!(recognize_popup(&gray, &config, &[]).unwrap().is_none());
        assert!(
            recognize_popup(&gray, &config, std::slice::from_ref(&stage))
                .unwrap()
                .is_none()
        );
        assert!(
            recognize_popup(&gray, &config, &[stage.clone(), challenge])
                .unwrap()
                .is_some()
        );
        config.known_popups[0].page = None;
        assert!(
            recognize_popup(&gray, &config, std::slice::from_ref(&stage))
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn consecutive_frames_are_stable_only_within_the_threshold() {
        let region = Rect {
            left: 0,
            top: 0,
            width: 16,
            height: 16,
        };
        let calibrated =
            vec![extract_feature(&solid_png(16, 16, [100, 100, 100]), region).unwrap()];
        let sample = |color| sample_regions(&solid_png(16, 16, color), &calibrated).unwrap();
        let previous = sample([100, 100, 100]);

        assert!(regions_stable(
            &previous,
            &sample([100, 100, 100]),
            STABLE_FRAME_THRESHOLD
        ));
        // Shifting every channel by 5 keeps the score at 1 - 5/255 ≈ 0.980, just above the threshold.
        assert!(regions_stable(
            &previous,
            &sample([105, 105, 105]),
            STABLE_FRAME_THRESHOLD
        ));
        // Shifting every channel by 6 drops it to ≈ 0.976, so the frame is still changing.
        assert!(!regions_stable(
            &previous,
            &sample([106, 106, 106]),
            STABLE_FRAME_THRESHOLD
        ));
        assert!(!regions_stable(
            &previous,
            &sample([200, 30, 30]),
            STABLE_FRAME_THRESHOLD
        ));
        assert!(!regions_stable(&[], &[], STABLE_FRAME_THRESHOLD));

        let mut moved = sample([100, 100, 100]);
        moved[0].region.left = 1;
        assert!(!regions_stable(&previous, &moved, STABLE_FRAME_THRESHOLD));
    }
}
