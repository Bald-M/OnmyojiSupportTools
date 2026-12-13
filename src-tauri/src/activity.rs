use image::{GenericImageView, ImageReader};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    io::Cursor,
};

use crate::checklist::{
    has_full_ticket_pair, needs_fixed_action, required_states, returns_to_explore_map,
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

/// Keep the existing `page` wire format for global (null) and page-scoped rules.
/// The refresh trigger cannot be used as a navigation page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PopupScope {
    AfterRaidRefresh,
    #[serde(untagged)]
    Page(PageRef),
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
    #[serde(default)]
    pub page: Option<PopupScope>,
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
    /// The detail panel the game opens next to this opponent's card: its features are the
    /// attack requirements (target detail, "cost 1") and its action is the attack button.
    #[serde(default)]
    pub detail: Option<FeatureAction>,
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
    pub ticket_gauge: Option<TicketGaugeConfig>,
    #[serde(default)]
    pub navigation: NavigationConfig,
}

/// Most pages a ticket gauge may be calibrated on; the counter sits elsewhere on each page.
const TICKET_GAUGE_MAX_SOURCES: usize = 4;
/// Smallest normalized distance between the full and one-below-full readings that still leaves
/// room for screen noise between the two acceptance bands.
const TICKET_GAUGE_MIN_REFERENCE_GAP: f32 = 0.02;
/// A full reading must also sit this close to the calibrated cap in absolute terms. The cap text
/// renders identically between frames, so a larger distance means a different count (for example
/// 20/30 sharing the trailing digit) even when the 29/30 reference is far away.
const TICKET_GAUGE_FULL_TOLERANCE: f32 = 0.015;

/// Read-only ticket counter gate, calibrated per page because the counter moves between pages.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketGaugeConfig {
    pub sources: Vec<TicketGaugeSource>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketGaugeSource {
    pub name: String,
    /// Identifies the page this counter belongs to.
    pub page_features: Vec<VisualFeature>,
    /// Static parts of the counter (ticket icon, label); a mismatch means it is covered.
    pub anchor_features: Vec<VisualFeature>,
    /// Counter reading at the cap, calibrated while the counter shows the cap.
    #[serde(default)]
    pub full: Option<VisualFeature>,
    /// Counter reading one ticket below the cap, over the same region as `full`.
    #[serde(default)]
    pub one_below_full: Option<VisualFeature>,
    /// Further non-full readings over the same region, such as 20/30, whose digits can average
    /// close to the cap in 4x4 cells. Full must stay clear of every one of them.
    #[serde(default)]
    pub other_counts: Vec<VisualFeature>,
}

fn validate_ticket_gauge(gauge: &TicketGaugeConfig, frame: FrameSpec) -> Result<(), AppError> {
    let invalid =
        |message: &str, recovery: &str| AppError::new("TICKET_GAUGE_INVALID", message, recovery);
    if gauge.sources.is_empty() || gauge.sources.len() > TICKET_GAUGE_MAX_SOURCES {
        return Err(invalid(
            "挑战券门禁需要 1 到 4 个来源页面",
            "请按页面分别校准挑战券显示",
        ));
    }
    let mut names = HashSet::new();
    for source in &gauge.sources {
        if source.name.trim().is_empty() || !names.insert(source.name.trim()) {
            return Err(invalid(
                "挑战券来源页面名称为空或重复",
                "请为每个来源页面填写不同的名称",
            ));
        }
        if source.page_features.is_empty() || source.anchor_features.is_empty() {
            return Err(invalid(
                "挑战券来源页面缺少页面特征或券图标锚点",
                "请在该页面添加页面特征和券图标锚点",
            ));
        }
        validate_features(&source.page_features, frame)?;
        validate_features(&source.anchor_features, frame)?;
        let references: Vec<_> = [&source.full, &source.one_below_full]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        validate_features(&references, frame)?;
        validate_features(&source.other_counts, frame)?;
        if let Some(full) = &source.full {
            for (index, reading) in source
                .one_below_full
                .iter()
                .chain(&source.other_counts)
                .enumerate()
            {
                if full.region != reading.region {
                    return Err(invalid(
                        "满额与其他张数读数必须使用同一读数区域",
                        "请用同一个框选区域重新记录各张数读数",
                    ));
                }
                if 1.0 - feature_score(reading, full) < TICKET_GAUGE_MIN_REFERENCE_GAP {
                    return Err(AppError::new(
                        "TICKET_GAUGE_INDISTINGUISHABLE",
                        if index == 0 && source.one_below_full.is_some() {
                            "该区域无法区分满额与满额前一张"
                        } else {
                            "该区域无法区分满额与已记录的其他张数"
                        },
                        "请把读数区域缩小到券数数字上再重新记录",
                    ));
                }
            }
        } else if !source.other_counts.is_empty() {
            return Err(invalid(
                "记录其他张数读数前需要先记录满额读数",
                "请在 30/30 时先记录满额读数",
            ));
        }
    }
    Ok(())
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

    /// Reads one exported configuration file: the version is checked before the fields so an
    /// unknown version is reported as such, then the configuration is upgraded and validated.
    pub fn from_export(bytes: &[u8]) -> Result<Self, AppError> {
        let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|error| {
            AppError::new(
                "ACTIVITY_IMPORT_INVALID",
                format!("配置文件不是有效的 JSON：{error}"),
                "请选择本应用导出的活动配置文件",
            )
        })?;
        let version = value.get("version").and_then(serde_json::Value::as_u64);
        match version {
            None => {
                return Err(AppError::new(
                    "ACTIVITY_IMPORT_INVALID",
                    "配置文件缺少有效的版本号",
                    "请选择本应用导出的活动配置文件",
                ));
            }
            Some(version) if version != 1 && version != u64::from(ACTIVITY_CONFIG_VERSION) => {
                return Err(AppError::new(
                    "ACTIVITY_CONFIG_VERSION",
                    format!("不支持活动配置版本 {version}"),
                    "请使用能识别该版本的应用导入，或重新校准",
                ));
            }
            Some(_) => {}
        }
        let config: Self = serde_json::from_value(value).map_err(|error| {
            AppError::new(
                "ACTIVITY_IMPORT_INVALID",
                format!("配置文件缺少必需项或格式错误：{error}"),
                "请选择本应用导出的活动配置文件",
            )
        })?;
        let config = config.migrate();
        config.validate()?;
        Ok(config)
    }

    fn has_page(&self, page: &PageRef) -> bool {
        match page {
            PageRef::State(state) => self.states.iter().any(|profile| profile.state == *state),
            PageRef::Custom(id) => self.navigation.pages.iter().any(|item| item.id == *id),
        }
    }

    fn entry_jumps(&self) -> &'static [(PageState, PageState)] {
        match self.kind {
            ActivityKind::Generic | ActivityKind::RealmRaid => &[
                (PageState::ActivityEntry, PageState::StageEntry),
                (PageState::StageEntry, PageState::Challenge),
            ],
            ActivityKind::HardExploration => &[
                (PageState::ActivityEntry, PageState::StageEntry),
                (PageState::StageEntry, PageState::ChapterEntry),
                (PageState::ChapterEntry, PageState::ChapterMap),
            ],
        }
    }

    /// Every jump the session may take: the entry jumps implied by the activity flow's own
    /// page actions, followed by the user-calibrated jumps.
    pub fn navigation_edges(&self) -> Vec<NavigationEdge> {
        let mut edges = Vec::new();
        for &(from, to) in self.entry_jumps() {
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
        let sections_match = matches!(
            (self.kind, &self.realm_raid, &self.exploration),
            (ActivityKind::Generic, None, None)
                | (ActivityKind::RealmRaid, Some(_), None)
                | (ActivityKind::HardExploration, None, Some(_))
        );
        // The calibration checklist decides what is missing, so the save check and the
        // checklist the user follows cannot disagree; every missing item is listed at once.
        let missing = if sections_match {
            self.blocking_checklist_lines()
        } else {
            Vec::new()
        };
        if !missing.is_empty() {
            return Err(AppError::new(
                "ACTIVITY_CONFIG_INCOMPLETE",
                format!(
                    "还有 {} 项校准未完成：{}",
                    missing.len(),
                    missing.join("；")
                ),
                "请按校准清单补齐缺项后再保存",
            ));
        }
        let required: HashSet<_> = required_states(self.kind).iter().copied().collect();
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
            if needs_fixed_action(self.kind, profile.state) && profile.action.is_none() {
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
            .any(|scope| match scope {
                PopupScope::Page(page) => !self.has_page(page),
                PopupScope::AfterRaidRefresh => self.kind != ActivityKind::RealmRaid,
            })
        {
            return Err(AppError::new(
                "ACTIVITY_NAVIGATION_INVALID",
                "已知弹窗的适用范围无效",
                "请检查弹窗所属页面，只有结界突破可以使用刷新后确认",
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
                for (index, opponent) in realm_raid.opponents.iter().enumerate() {
                    let detail = opponent
                        .detail
                        .as_ref()
                        .filter(|detail| detail.features.len() >= 2 && detail.action.is_some())
                        .ok_or_else(|| {
                            AppError::new(
                                "REALM_RAID_ATTACK_INVALID",
                                format!(
                                    "第 {} 个对手缺少详情面板的进攻区域或两项进攻门禁",
                                    index + 1
                                ),
                                "请点开该对手，在对手详情页为它设置进攻区域并添加目标详情和消耗 1 两项门禁",
                            )
                        })?;
                    detail.action.expect("checked above").validate(self.frame)?;
                    validate_features(&detail.features, self.frame)?;
                }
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
        if let Some(gauge) = &self.ticket_gauge {
            validate_ticket_gauge(gauge, self.frame)?;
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
            ticket_gauge: None,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exploration_preview: Option<ExplorationPreview>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExplorationPreview {
    label: String,
    region: Option<Rect>,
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
    feature_from_image(&decode_png(png)?, region)
}

fn feature_from_image(
    image: &image::DynamicImage,
    region: Rect,
) -> Result<VisualFeature, AppError> {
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

/// The realm raid opponent detail page is calibrated on the dimmed grid around the panel,
/// because the panel moves with the tapped card. Any popup that dims the screen scores high
/// on such dark regions, so the page also needs an open detail panel: this returns the best
/// opponent's mean attack-gate score, or `None` outside realm raid. The gates themselves are
/// still checked one by one before the attack tap.
fn opponent_panel_anchor(
    image: &image::DynamicImage,
    config: &ActivityConfig,
) -> Result<Option<f32>, AppError> {
    let Some(realm_raid) = &config.realm_raid else {
        return Ok(None);
    };
    let mut best = 0.0f32;
    for detail in realm_raid
        .opponents
        .iter()
        .filter_map(|opponent| opponent.detail.as_ref())
    {
        let mut total = 0.0f32;
        for expected in &detail.features {
            let actual = feature_from_image(image, expected.region)?;
            total += feature_score(&actual, expected);
        }
        best = best.max(total / detail.features.len().max(1) as f32);
    }
    Ok(Some(best))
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
    if let Some(anchor) = opponent_panel_anchor(&image, config)? {
        for candidate in &mut scores {
            if candidate.page == PageRef::State(PageState::Opponent) {
                candidate.score = candidate.score.min(anchor);
            }
        }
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
        exploration_preview: None,
    })
}

impl ActivityConfig {
    pub fn chapter_exit(&self) -> Option<(Rect, SafeAction)> {
        self.navigation
            .edges
            .iter()
            .find(|edge| {
                edge.from == PageRef::State(PageState::ChapterMap)
                    && edge.to == PageRef::State(PageState::ChapterEntry)
            })
            .map(|edge| (edge.action, SafeAction::ExplorationLeave))
    }

    /// Shared single-frame choice. Waiting, retries and the decision to send input stay
    /// with the running session, never the calibration preview.
    pub fn exploration_action(
        &self,
        png: &[u8],
        page: PageState,
    ) -> Result<Option<(Rect, SafeAction)>, AppError> {
        let Some(exploration) = &self.exploration else {
            return Ok(None);
        };
        let threshold = self.matching.threshold;
        let unsafe_action =
            |message| AppError::new("EXPLORATION_ACTION_UNSAFE", message, "请检查画面和校准区域");
        if page == PageState::Battling {
            return Ok(None);
        }
        if page != PageState::ChapterMap {
            if let Some(&(_, to)) = self.entry_jumps().iter().find(|(from, _)| *from == page)
                && let Some((features, reason)) =
                    self.navigation_gate(&PageRef::State(page), &PageRef::State(to))
                && !features_match(png, features, threshold)?
            {
                return Err(unsafe_action(reason));
            }
            let key = if page == PageState::StageEntry {
                SafeAction::ExplorationChapter
            } else {
                SafeAction::Page(page)
            };
            return Ok(self
                .states
                .iter()
                .find(|profile| profile.state == page)
                .and_then(|profile| profile.action)
                .map(|rect| (rect, key)));
        }
        for (index, target) in exploration.targets.iter().enumerate() {
            if features_match(png, &target.features, threshold)? {
                return Ok(Some((
                    target.action,
                    SafeAction::ExplorationTarget(index as u8),
                )));
            }
        }
        if let Some(area) = exploration.search_area
            && !exploration.markers.is_empty()
        {
            let search = MarkerSearch::new(png)?;
            let hits = exploration
                .markers
                .iter()
                .map(|marker| search.best(&marker.feature, area, threshold))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some((index, best)) = hits
                .iter()
                .enumerate()
                .find_map(|(index, hit)| hit.map(|hit| (index, hit)))
            {
                // Similar scores at the same position leave the target type uncertain.
                if hits.iter().enumerate().any(|(other, hit)| {
                    other != index
                        && hit.is_some_and(|hit| {
                            hit.region.overlaps(best.region)
                                && best.score - hit.score < self.matching.minimum_margin
                        })
                }) {
                    return Err(unsafe_action(
                        "章节内地图上的目标标志不唯一，无法判断目标类型",
                    ));
                }
                return Ok(Some((
                    best.region,
                    SafeAction::ExplorationMarker(index as u8),
                )));
            }
        }
        if let Some(end) = &exploration.chapter_end
            && let Some(action) = end.action
            && features_match(png, &end.features, threshold)?
        {
            return Ok(Some((action, SafeAction::ExplorationChapterEnd)));
        }
        self.chapter_exit()
            .map(Some)
            .ok_or_else(|| unsafe_action("章节内地图上没有可信目标或章节结束宝箱"))
    }

    pub fn preview_recognition(
        &self,
        png: &[u8],
        session: Option<&ActivitySession>,
    ) -> Result<RecognitionResult, AppError> {
        let mut result = recognize(png, self)?;
        let context = self.popup_context(Some(&result), session);
        if let Some(reason) = recognize_popup(png, self, &context)?.block_reason() {
            result.matched_page = None;
            result.matched_state = None;
            result.reason = Some(reason.into());
            return Ok(result);
        }
        let (Some(exploration), Some(page)) = (&self.exploration, result.matched_state) else {
            return Ok(result);
        };
        let blocked = |reason: &str| ExplorationPreview {
            label: reason.into(),
            region: None,
        };
        for condition in &exploration.pause_conditions {
            if features_match(png, &condition.features, self.matching.threshold)? {
                result.exploration_preview = Some(blocked("检测到安全暂停条件"));
                return Ok(result);
            }
        }
        result.exploration_preview = Some(match self.exploration_action(png, page) {
            Ok(Some((region, action))) => {
                let label = match action {
                    SafeAction::ExplorationMarker(index) => format!(
                        "目标标志「{}」",
                        exploration.markers[usize::from(index)].name
                    ),
                    _ => ClickRecord::Safe(action).label(),
                };
                ExplorationPreview {
                    label,
                    region: Some(region),
                }
            }
            Ok(None) => blocked("战斗中，无操作"),
            Err(error) => blocked(&error.message),
        });
        Ok(result)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupMatch {
    Clear,
    Unique(usize),
    Ambiguous,
    OpponentConflict,
    SettlementConflict,
    AwaitingRefreshDismissal,
}

impl PopupMatch {
    pub fn block_reason(self) -> Option<&'static str> {
        match self {
            Self::Clear => None,
            Self::Unique(_) => Some("检测到已知弹窗"),
            Self::Ambiguous => Some("多个已知弹窗同时匹配，无法安全选择"),
            Self::OpponentConflict => {
                Some("九宫格上的弹窗关闭区域与对手重叠，请检查弹窗范围和识别区域")
            }
            Self::SettlementConflict => Some("突破结算尚未确认且检测到弹窗，请核对画面和弹窗范围"),
            Self::AwaitingRefreshDismissal => Some("仍检测到刷新确认，请先处理弹窗"),
        }
    }
}

/// An overlay may obscure the last page or appear at a jump destination.
pub struct PopupContext {
    scopes: Vec<PopupScope>,
    protect_opponents: bool,
    protect_raid_result: bool,
    can_confirm_refresh: bool,
}

impl ActivityConfig {
    pub fn popup_context(
        &self,
        frame: Option<&RecognitionResult>,
        session: Option<&ActivitySession>,
    ) -> PopupContext {
        let detected = frame.and_then(|result| result.matched_page.as_ref());
        // A close action cannot rely on a near tie hiding a high-scoring grid.
        // On the return trip an unknown frame is not proof that we left the grid.
        let protect_opponents = frame.is_some_and(|result| {
            result.scores.iter().any(|candidate| {
                candidate.page == PageRef::State(PageState::Challenge)
                    && candidate.score >= self.matching.threshold
            }) || (detected.is_none()
                && session.is_some_and(|s| {
                    s.current_state == Some(PageState::Challenge)
                        && s.return_to == Some(PageState::StageEntry)
                }))
        });
        // A popup must not bypass the stability check for a result seen directly
        // after ready, even when the result lost a near tie with another page.
        let protect_raid_result = self.kind == ActivityKind::RealmRaid
            && session.is_some_and(|s| s.current_state == Some(PageState::BattleReady))
            && frame.is_some_and(|result| {
                result.scores.iter().any(|candidate| {
                    matches!(
                        candidate.page,
                        PageRef::State(PageState::Reward | PageState::Defeat)
                    ) && candidate.score >= self.matching.threshold
                })
            });
        let mut scopes: Vec<_> = detected
            .into_iter()
            .chain(session.and_then(|s| s.current_page.as_ref()))
            .chain(
                session
                    .and_then(|s| s.navigation.as_ref())
                    .map(|n| &n.expected),
            )
            .cloned()
            .map(PopupScope::Page)
            .collect();
        // Closing or pausing consumes permission to click, but the overlay can still
        // obscure the grid. Keep checking it until the next safe page action.
        let mut can_confirm_refresh = false;
        if let Some(session) = session
            && session.current_state == Some(PageState::Challenge)
            && session.last_safe_action == Some(SafeAction::RealmRaidRefresh)
        {
            scopes.push(PopupScope::AfterRaidRefresh);
            can_confirm_refresh = session.can_confirm_refresh();
        }
        PopupContext {
            scopes,
            protect_opponents,
            protect_raid_result,
            can_confirm_refresh,
        }
    }
}

pub fn recognize_popup(
    png: &[u8],
    config: &ActivityConfig,
    context: &PopupContext,
) -> Result<PopupMatch, AppError> {
    let mut matched = PopupMatch::Clear;
    for (index, popup) in config.known_popups.iter().enumerate().filter(|(_, popup)| {
        popup
            .page
            .as_ref()
            .is_none_or(|scope| context.scopes.contains(scope))
    }) {
        if score_features(png, &popup.features)? >= config.matching.threshold {
            if matched != PopupMatch::Clear {
                return Ok(PopupMatch::Ambiguous);
            }
            matched = PopupMatch::Unique(index);
        }
    }
    let PopupMatch::Unique(index) = matched else {
        return Ok(matched);
    };
    if context.protect_raid_result {
        return Ok(PopupMatch::SettlementConflict);
    }
    let popup = &config.known_popups[index];
    if context.protect_opponents
        && let Some(raid) = &config.realm_raid
        && raid
            .opponents
            .iter()
            .any(|opponent| opponent.action.overlaps(popup.close_action))
    {
        return Ok(PopupMatch::OpponentConflict);
    }
    if popup.page == Some(PopupScope::AfterRaidRefresh) && !context.can_confirm_refresh {
        return Ok(PopupMatch::AwaitingRefreshDismissal);
    }
    Ok(matched)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TicketVerdict {
    NotFull,
    Full,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TicketUnknownReason {
    /// Frame size or orientation differs from the calibrated frame.
    FrameMismatch,
    /// No calibrated source page matched.
    PageUnknown,
    /// More than one calibrated source page matched.
    PageAmbiguous,
    /// The matched page lacks the full or one-below-full reading.
    NotCalibrated,
    /// The counter's static anchor is missing or the digit area has no visible contrast.
    Occluded,
    /// The reading is neither close to a reference nor clearly away from the full one.
    LowConfidence,
    /// Two consecutive frames disagreed, e.g. during an animation.
    Unstable,
    /// Only one frame has been read; a second frame must agree.
    AwaitingConfirmation,
}

impl TicketUnknownReason {
    pub fn message(self) -> &'static str {
        match self {
            Self::FrameMismatch => "截图尺寸或方向与配置不符",
            Self::PageUnknown => "当前页面不是已校准的来源页面",
            Self::PageAmbiguous => "多个来源页面同时匹配",
            Self::NotCalibrated => "该来源页面缺少满额或满额前一张读数",
            Self::Occluded => "券数显示被遮挡",
            Self::LowConfidence => "读数置信度不足",
            Self::Unstable => "连续两帧读数不一致",
            Self::AwaitingConfirmation => "只读到一帧，等待第二帧确认",
        }
    }
}

/// One frame's ticket counter judgement. Distances are normalized 4×4 feature distances.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketGaugeEvaluation {
    pub verdict: TicketVerdict,
    pub reason: Option<TicketUnknownReason>,
    pub source: Option<String>,
    /// The counter matches the one-below-full reading (the cap minus one).
    pub matches_one_below_full: bool,
    pub full_distance: Option<f32>,
    pub one_below_distance: Option<f32>,
    pub reference_gap: Option<f32>,
}

impl TicketGaugeEvaluation {
    fn unknown(reason: TicketUnknownReason, source: Option<String>) -> Self {
        Self {
            verdict: TicketVerdict::Unknown,
            reason: Some(reason),
            source,
            matches_one_below_full: false,
            full_distance: None,
            one_below_distance: None,
            reference_gap: None,
        }
    }
}

/// Judges one frame against the configured ticket gauge. Never returns a count; only whether the
/// counter is at the cap, below it, or cannot be determined.
pub fn evaluate_ticket_gauge(
    png: &[u8],
    config: &ActivityConfig,
) -> Result<TicketGaugeEvaluation, AppError> {
    config.validate()?;
    let gauge = config.ticket_gauge.as_ref().ok_or_else(|| {
        AppError::new(
            "TICKET_GAUGE_NOT_CONFIGURED",
            "该活动配置尚未校准挑战券显示",
            "请先在挑战券门禁中校准来源页面并保存配置",
        )
    })?;
    let image = decode_png(png)?;
    if ensure_frame_matches(image.width(), image.height(), config.frame).is_err() {
        return Ok(TicketGaugeEvaluation::unknown(
            TicketUnknownReason::FrameMismatch,
            None,
        ));
    }
    let threshold = config.matching.threshold;
    let mut pages = Vec::new();
    for source in &gauge.sources {
        if features_match(png, &source.page_features, threshold)? {
            pages.push(source);
        }
    }
    let source = match pages.as_slice() {
        [] => {
            return Ok(TicketGaugeEvaluation::unknown(
                TicketUnknownReason::PageUnknown,
                None,
            ));
        }
        [source] => *source,
        _ => {
            return Ok(TicketGaugeEvaluation::unknown(
                TicketUnknownReason::PageAmbiguous,
                None,
            ));
        }
    };
    let name = Some(source.name.clone());
    let (Some(full), Some(one_below)) = (&source.full, &source.one_below_full) else {
        return Ok(TicketGaugeEvaluation::unknown(
            TicketUnknownReason::NotCalibrated,
            name,
        ));
    };
    // A solid cover can leave the icon visible and even resemble a low-contrast
    // full reference after averaging. Check the pixels before reducing them to 4x4.
    let digits = full.region;
    let counter = image.view(digits.left, digits.top, digits.width, digits.height);
    let first = counter.get_pixel(0, 0);
    if !features_match(png, &source.anchor_features, threshold)?
        || counter
            .pixels()
            .all(|(_, _, pixel)| pixel.0[..3] == first.0[..3])
    {
        return Ok(TicketGaugeEvaluation::unknown(
            TicketUnknownReason::Occluded,
            name,
        ));
    }
    let actual = extract_feature(png, full.region)?;
    let full_distance = 1.0 - feature_score(&actual, full);
    let one_below_distance = 1.0 - feature_score(&actual, one_below);
    // Every calibrated non-full reading: its distance to the cap reference and to this frame.
    let negatives: Vec<(f32, f32)> = std::iter::once(one_below)
        .chain(&source.other_counts)
        .map(|reading| {
            (
                1.0 - feature_score(reading, full),
                1.0 - feature_score(&actual, reading),
            )
        })
        .collect();
    // The closest non-full reference bounds how close to the cap a reading must be.
    let gap = negatives
        .iter()
        .map(|(gap, _)| *gap)
        .fold(f32::INFINITY, f32::min);
    // A reading inside a quarter of a reference's gap belongs to that reference; bands cannot
    // overlap. Full additionally needs the absolute tolerance. Anything at least as far from full
    // as the closest non-full reference is not full.
    let near_negative = negatives
        .iter()
        .any(|(reference_gap, distance)| *distance <= reference_gap / 4.0);
    let (verdict, reason, matches_one_below_full) =
        if full_distance <= (gap / 4.0).min(TICKET_GAUGE_FULL_TOLERANCE) {
            (TicketVerdict::Full, None, false)
        } else if near_negative {
            (
                TicketVerdict::NotFull,
                None,
                one_below_distance <= negatives[0].0 / 4.0,
            )
        } else if full_distance >= gap {
            (TicketVerdict::NotFull, None, false)
        } else {
            (
                TicketVerdict::Unknown,
                Some(TicketUnknownReason::LowConfidence),
                false,
            )
        };
    Ok(TicketGaugeEvaluation {
        verdict,
        reason,
        source: name,
        matches_one_below_full,
        full_distance: Some(full_distance),
        one_below_distance: Some(one_below_distance),
        reference_gap: Some(gap),
    })
}

/// A definite verdict needs the previous consecutive frame to agree on verdict and source page.
pub fn confirm_ticket_gauge(
    previous: Option<&TicketGaugeEvaluation>,
    current: TicketGaugeEvaluation,
) -> TicketGaugeEvaluation {
    if current.verdict == TicketVerdict::Unknown {
        return current;
    }
    let reason = match previous {
        None => TicketUnknownReason::AwaitingConfirmation,
        Some(previous)
            if previous.verdict == current.verdict && previous.source == current.source =>
        {
            return current;
        }
        Some(_) => TicketUnknownReason::Unstable,
    };
    TicketGaugeEvaluation {
        verdict: TicketVerdict::Unknown,
        reason: Some(reason),
        ..current
    }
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
    /// The calibrated jump from an empty chapter map back to the chapter popup.
    ExplorationLeave,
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

pub(crate) fn page_state_label(state: PageState) -> &'static str {
    match state {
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
}

/// A click sent by the activity session: only the action category, never screenshot data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClickRecord {
    Safe(SafeAction),
    ClosePopup(String),
    Manual,
}

impl ClickRecord {
    fn label(&self) -> String {
        match self {
            Self::Safe(SafeAction::Page(state)) => page_state_label(*state).into(),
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
            Self::Safe(SafeAction::ExplorationLeave) => "退出章节".into(),
            Self::Safe(SafeAction::Navigation(page)) => match page {
                PageRef::State(state) => {
                    format!("跳转到{}", Self::Safe(SafeAction::Page(*state)).label())
                }
                PageRef::Custom(_) => "跳转到导航页面".into(),
            },
            Self::ClosePopup(name) => format!("关闭弹窗 {name}"),
            Self::Manual => "手动点击".into(),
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
    /// While set, only this page belongs to the flow: every other page navigates toward it.
    #[serde(default)]
    pub return_to: Option<PageState>,
    #[serde(default)]
    pub farming_loop: Option<FarmingLoop>,
    #[serde(skip)]
    recent_clicks: VecDeque<ClickRecord>,
}

/// Longest total run time of a farming loop, in minutes.
pub const FARMING_LOOP_MAX_MINUTES: u32 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LoopPhase {
    Exploration,
    RealmRaid,
}

/// Hard exploration alternating with realm raid inside one activity session. The session's own
/// counters belong to the current phase; finished phases are added here.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FarmingLoop {
    pub exploration_config_id: String,
    pub raid_config_id: String,
    pub phase: LoopPhase,
    pub exploration_target: u32,
    pub raid_runs_per_round: u32,
    pub max_minutes: u32,
    pub exploration_runs: u32,
    pub raid_runs: u32,
    pub raid_rounds: u32,
    /// The last confirmed or pending ticket verdict read at the explore map.
    #[serde(default)]
    pub ticket_verdict: Option<TicketVerdict>,
}

impl FarmingLoop {
    pub fn new(
        exploration_config_id: String,
        raid_config_id: String,
        exploration_target: u32,
        raid_runs_per_round: u32,
        max_minutes: u32,
    ) -> Result<Self, AppError> {
        if !(1..=EXPLORATION_MAX_TARGET_RUNS).contains(&exploration_target)
            || !(1..=30).contains(&raid_runs_per_round)
            || !(1..=FARMING_LOOP_MAX_MINUTES).contains(&max_minutes)
        {
            return Err(AppError::new(
                "FARMING_LOOP_BUDGET_INVALID",
                format!(
                    "探索次数须为 1–{EXPLORATION_MAX_TARGET_RUNS}，每轮突破次数须为 1–30，总时长须为 1–{FARMING_LOOP_MAX_MINUTES} 分钟"
                ),
                "请设置有限的运行预算",
            ));
        }
        Ok(Self {
            exploration_config_id,
            raid_config_id,
            phase: LoopPhase::Exploration,
            exploration_target,
            raid_runs_per_round,
            max_minutes,
            exploration_runs: 0,
            raid_runs: 0,
            raid_rounds: 0,
            ticket_verdict: None,
        })
    }
}

/// Checks that two configurations can form a farming loop: both calibrated on the same frame,
/// the exploration one with a ticket gauge, and each able to return to the explore map from the
/// page where its phase ends.
pub fn validate_farming_loop(
    exploration: &ActivityConfig,
    raid: &ActivityConfig,
) -> Result<(), AppError> {
    exploration.validate()?;
    raid.validate()?;
    let invalid = |message: &str, recovery: &str| {
        Err(AppError::new(
            "FARMING_LOOP_CONFIG_INVALID",
            message,
            recovery,
        ))
    };
    if exploration.kind != ActivityKind::HardExploration || raid.kind != ActivityKind::RealmRaid {
        return invalid(
            "绘卷循环需要一个困难第 28 章探索配置和一个结界突破配置",
            "请分别选择两种类型的配置",
        );
    }
    if exploration.frame != raid.frame {
        return invalid(
            "两份配置的截图尺寸或方向不同",
            "请在同一模拟器分辨率下校准两份配置",
        );
    }
    // Partial references can be saved between calibrations, but a loop needs one complete pair.
    if !has_full_ticket_pair(exploration) {
        return invalid(
            "探索配置尚未完整校准挑战券门禁",
            "请在探索地图同一来源下记录 29/30 和 30/30 读数",
        );
    }
    let has_explore_map = |config: &ActivityConfig| {
        config
            .states
            .iter()
            .any(|profile| profile.state == PageState::StageEntry)
    };
    if !has_explore_map(exploration) || !has_explore_map(raid) {
        return invalid(
            "两份配置都需要校准探索地图页面",
            "请在两份配置中校准探索地图",
        );
    }
    if !returns_to_explore_map(exploration, PageState::ChapterEntry) {
        return invalid(
            "探索配置缺少从章节弹窗回到探索地图的跳转",
            "请在探索配置中添加跳转：章节弹窗 → 探索地图（框选关闭按钮）",
        );
    }
    if !returns_to_explore_map(raid, PageState::Challenge) {
        return invalid(
            "结界突破配置缺少从九宫格回到探索地图的跳转",
            "请在结界突破配置中添加跳转：结界突破九宫格 → 探索地图（框选返回按钮）",
        );
    }
    Ok(())
}

/// Pages the session must reach next: the return page while one is set, otherwise the pages
/// the activity flow allows after the current one.
pub fn session_targets(kind: ActivityKind, session: &ActivitySession) -> Vec<PageState> {
    match session.return_to {
        Some(page) => vec![page],
        None => navigation_targets(kind, session.current_state),
    }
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
            return_to: None,
            farming_loop: None,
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
            return_to: None,
            farming_loop: None,
            recent_clicks: VecDeque::new(),
        })
    }

    fn awaiting_raid_result(&self) -> bool {
        self.current_state == Some(PageState::BattleReady)
            && !self.attempted_opponents.is_empty()
            && self.recent_clicks.back()
                == Some(&ClickRecord::Safe(SafeAction::Page(PageState::BattleReady)))
    }

    /// A short raid can finish between captures. Only an acknowledged ready tap
    /// on this attempt permits checking a result without a battle frame.
    pub fn pending_raid_result(&self, kind: ActivityKind, next: PageState) -> bool {
        kind == ActivityKind::RealmRaid
            && matches!(next, PageState::Reward | PageState::Defeat)
            && self.return_to.is_none()
            && self.navigation.is_none()
            && self.awaiting_raid_result()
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
        if !transition_allowed(kind, previous, state) && !self.pending_raid_result(kind, state) {
            return Err(AppError::new(
                "ACTIVITY_TRANSITION_INVALID",
                "识别到的页面不符合安全状态转换",
                "任务已停止输入，请检查当前页面",
            ));
        }
        let settled = previous == Some(PageState::Reward)
            && matches!(
                (kind, state),
                (ActivityKind::Generic, PageState::ReturnChallenge)
                    | (ActivityKind::RealmRaid, PageState::Challenge)
                    | (ActivityKind::HardExploration, PageState::ChapterMap)
            );
        if settled && self.last_safe_action != Some(SafeAction::Page(PageState::Reward)) {
            return Err(AppError::new(
                "ACTIVITY_TRANSITION_INVALID",
                "未确认执行领取奖励，无法计为成功结算",
                "请检查游戏内结算结果并重新开始任务",
            ));
        }
        self.status = status_for(state);
        if settled {
            self.recent_clicks.clear();
            self.completed_runs += 1;
            self.consecutive_failures = 0;
            if self.completed_runs >= self.target_runs {
                self.status = TaskStatus::Completed;
            }
        } else if state == PageState::Defeat {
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
        // Resuming on the first frame after a chapter or raid round must take the same
        // return path as an uninterrupted step, before selecting another target.
        let phase_ended = match self.farming_loop.as_ref().map(|progress| progress.phase) {
            Some(LoopPhase::RealmRaid) => self.status == TaskStatus::Completed,
            Some(LoopPhase::Exploration) => {
                state == PageState::ChapterEntry
                    && matches!(
                        self.last_safe_action,
                        Some(SafeAction::ExplorationChapterEnd | SafeAction::ExplorationLeave)
                    )
            }
            None => false,
        };
        if phase_ended {
            self.status = TaskStatus::Navigating;
            self.return_to = Some(PageState::StageEntry);
            self.last_event = Some(TaskEvent {
                kind: "loopReturning".into(),
                detail: "返回探索地图读取挑战券".into(),
            });
        }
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

    /// Whether the session runs on `config_id`, including the other phase of a farming loop.
    pub fn uses_config(&self, config_id: &str) -> bool {
        self.config_id == config_id
            || self.farming_loop.as_ref().is_some_and(|farming_loop| {
                farming_loop.exploration_config_id == config_id
                    || farming_loop.raid_config_id == config_id
            })
    }

    /// Whether the chapter was left since the last battle was started: leaving again would
    /// re-enter an empty chapter forever.
    pub fn left_chapter_without_battle(&self) -> bool {
        self.recent_clicks
            .iter()
            .rev()
            .take_while(|click| {
                **click != ClickRecord::Safe(SafeAction::Page(PageState::BattleReady))
            })
            .any(|click| *click == ClickRecord::Safe(SafeAction::ExplorationLeave))
    }

    pub fn can_confirm_refresh(&self) -> bool {
        self.recent_clicks.back() == Some(&ClickRecord::Safe(SafeAction::RealmRaidRefresh))
    }

    pub fn interrupt_raid_confirmation(&mut self) {
        if self.can_confirm_refresh() || self.awaiting_raid_result() {
            self.record_click(ClickRecord::Manual);
        }
    }

    pub fn record_click(&mut self, click: ClickRecord) {
        if let ClickRecord::Safe(action) = &click {
            self.last_safe_action = Some(action.clone());
        }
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
        session.record_click(ClickRecord::Safe(SafeAction::Page(PageState::Reward)));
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
        session.record_click(ClickRecord::Safe(SafeAction::Page(PageState::Reward)));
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
                    detail: Some(FeatureAction {
                        features: vec![config.states[0].features[0].clone(); 2],
                        action: Some(config.states[0].features[0].region),
                    }),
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
            failure_limit: 3,
            pause_conditions: vec![],
        });

        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_CONFIG_INCOMPLETE"
        );
        config
            .realm_raid
            .as_mut()
            .unwrap()
            .opponents
            .push(RealmRaidOpponent {
                available_features: config.states[0].features.clone(),
                action: config.states[0].features[0].region,
                detail: None,
            });
        let error = config.validate().unwrap_err();
        assert_eq!(error.code, "ACTIVITY_CONFIG_INCOMPLETE");
        assert!(error.message.contains("对手 9 详情：缺进攻区域"));
        config.realm_raid.as_mut().unwrap().opponents[8].detail = Some(FeatureAction {
            features: vec![config.states[0].features[0].clone()],
            action: Some(config.states[0].features[0].region),
        });
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_CONFIG_INCOMPLETE"
        );
        config.realm_raid.as_mut().unwrap().opponents[8]
            .detail
            .as_mut()
            .unwrap()
            .features
            .push(config.states[0].features[0].clone());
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
            "ACTIVITY_CONFIG_INCOMPLETE"
        );

        let mut config = exploration_config();
        config.exploration.as_mut().unwrap().chapter_entry.clear();
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_CONFIG_INCOMPLETE"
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
            "ACTIVITY_CONFIG_INCOMPLETE"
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
        session.record_click(ClickRecord::Safe(SafeAction::Page(PageState::Reward)));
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
            "ACTIVITY_CONFIG_INCOMPLETE",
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
            "ACTIVITY_CONFIG_INCOMPLETE"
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
        session.record_click(ClickRecord::Safe(SafeAction::Page(PageState::Reward)));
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

    const PAGE: Rect = Rect {
        left: 0,
        top: 0,
        width: 8,
        height: 8,
    };
    const ANCHOR: Rect = Rect {
        left: 8,
        top: 0,
        width: 8,
        height: 8,
    };
    const DIGITS: Rect = Rect {
        left: 0,
        top: 8,
        width: 16,
        height: 8,
    };
    const MAP: [u8; 3] = [30, 120, 30];
    const ICON: [u8; 3] = [220, 160, 40];
    const AT_CAP: [u8; 3] = [200, 200, 200];
    const ONE_BELOW: [u8; 3] = [100, 100, 100];

    /// 16×16 frame: page marker top-left, ticket icon top-right, counter digits along the bottom.
    fn gauge_frame(page: [u8; 3], icon: [u8; 3], digits: [u8; 3]) -> Vec<u8> {
        let image = ImageBuffer::from_fn(16, 16, |x, y| {
            Rgb(if y >= 8 {
                // The two halves preserve the distances between readings but have visible contrast.
                if x < 8 {
                    digits
                } else {
                    digits.map(|value| 255 - value)
                }
            } else if x < 8 {
                page
            } else {
                icon
            })
        });
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    fn gauge_source(name: &str, page: [u8; 3]) -> TicketGaugeSource {
        let at_cap = gauge_frame(page, ICON, AT_CAP);
        let one_below = gauge_frame(page, ICON, ONE_BELOW);
        TicketGaugeSource {
            name: name.into(),
            page_features: vec![extract_feature(&at_cap, PAGE).unwrap()],
            anchor_features: vec![extract_feature(&at_cap, ANCHOR).unwrap()],
            full: Some(extract_feature(&at_cap, DIGITS).unwrap()),
            one_below_full: Some(extract_feature(&one_below, DIGITS).unwrap()),
            other_counts: vec![],
        }
    }

    fn gauge_config(sources: Vec<TicketGaugeSource>) -> ActivityConfig {
        let mut config = ActivityConfig::example_for_test();
        config.frame = FrameSpec {
            width: 16,
            height: 16,
            orientation: Orientation::Landscape,
        };
        config.ticket_gauge = Some(TicketGaugeConfig { sources });
        config
    }

    fn evaluate(
        png: &[u8],
        config: &ActivityConfig,
    ) -> (TicketVerdict, Option<TicketUnknownReason>) {
        let result = evaluate_ticket_gauge(png, config).unwrap();
        (result.verdict, result.reason)
    }

    #[test]
    fn ticket_gauge_separates_full_from_one_below_and_other_counts() {
        let config = gauge_config(vec![gauge_source("探索地图", MAP)]);

        let full = evaluate_ticket_gauge(&gauge_frame(MAP, ICON, AT_CAP), &config).unwrap();
        assert_eq!(full.verdict, TicketVerdict::Full);
        assert_eq!(full.source.as_deref(), Some("探索地图"));
        // Slight screen noise still reads as full.
        assert_eq!(
            evaluate(&gauge_frame(MAP, ICON, [197, 197, 197]), &config),
            (TicketVerdict::Full, None)
        );
        // Close to the cap relative to the 29/30 gap, but too far in absolute terms (a count
        // sharing digits with 30/30, such as 20/30) is never full.
        assert_eq!(
            evaluate(&gauge_frame(MAP, ICON, [185, 185, 185]), &config),
            (
                TicketVerdict::Unknown,
                Some(TicketUnknownReason::LowConfidence)
            )
        );

        let one_below = evaluate_ticket_gauge(&gauge_frame(MAP, ICON, ONE_BELOW), &config).unwrap();
        assert_eq!(one_below.verdict, TicketVerdict::NotFull);
        assert!(one_below.matches_one_below_full);

        let far = evaluate_ticket_gauge(&gauge_frame(MAP, ICON, [20, 20, 20]), &config).unwrap();
        assert_eq!(far.verdict, TicketVerdict::NotFull);
        assert!(!far.matches_one_below_full);

        assert_eq!(
            evaluate(&gauge_frame(MAP, ICON, [160, 160, 160]), &config),
            (
                TicketVerdict::Unknown,
                Some(TicketUnknownReason::LowConfidence)
            )
        );
    }

    #[test]
    fn ticket_gauge_rejects_a_solid_mask_over_only_the_digits() {
        let mut source = gauge_source("探索地图", MAP);
        // A uniform cover can even fall inside the full band of a low-contrast reference.
        let full = gauge_frame(MAP, ICON, [126; 3]);
        source.full = Some(extract_feature(&full, DIGITS).unwrap());
        let config = gauge_config(vec![source]);
        assert_eq!(evaluate(&full, &config), (TicketVerdict::Full, None));
        for color in [[127; 3], [20, 40, 60]] {
            let mut masked = image::load_from_memory(&full).unwrap().to_rgb8();
            for y in DIGITS.top..DIGITS.top + DIGITS.height {
                for x in DIGITS.left..DIGITS.left + DIGITS.width {
                    masked.put_pixel(x, y, Rgb(color));
                }
            }
            let mut bytes = Cursor::new(Vec::new());
            DynamicImage::ImageRgb8(masked)
                .write_to(&mut bytes, ImageFormat::Png)
                .unwrap();
            assert_eq!(
                evaluate(&bytes.into_inner(), &config),
                (TicketVerdict::Unknown, Some(TicketUnknownReason::Occluded))
            );
        }
    }

    #[test]
    fn ticket_gauge_is_unknown_when_page_counter_or_frame_cannot_be_trusted() {
        let config = gauge_config(vec![gauge_source("探索地图", MAP)]);
        let unknown = |reason| (TicketVerdict::Unknown, Some(reason));

        assert_eq!(
            evaluate(&gauge_frame([200, 30, 200], ICON, AT_CAP), &config),
            unknown(TicketUnknownReason::PageUnknown)
        );
        assert_eq!(
            evaluate(&gauge_frame(MAP, [10, 10, 60], AT_CAP), &config),
            unknown(TicketUnknownReason::Occluded)
        );
        let small = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(8, 8, Rgb(MAP)));
        let mut bytes = Cursor::new(Vec::new());
        small.write_to(&mut bytes, ImageFormat::Png).unwrap();
        assert_eq!(
            evaluate(&bytes.into_inner(), &config),
            unknown(TicketUnknownReason::FrameMismatch)
        );

        let ambiguous = gauge_config(vec![
            gauge_source("探索地图", MAP),
            gauge_source("章节弹窗", MAP),
        ]);
        assert_eq!(
            evaluate(&gauge_frame(MAP, ICON, AT_CAP), &ambiguous),
            unknown(TicketUnknownReason::PageAmbiguous)
        );

        let mut partial = gauge_source("探索地图", MAP);
        partial.full = None;
        let partial = gauge_config(vec![partial]);
        assert!(partial.validate().is_ok());
        assert_eq!(
            evaluate(&gauge_frame(MAP, ICON, AT_CAP), &partial),
            unknown(TicketUnknownReason::NotCalibrated)
        );

        assert_eq!(
            evaluate_ticket_gauge(
                &gauge_frame(MAP, ICON, AT_CAP),
                &ActivityConfig::example_for_test()
            )
            .unwrap_err()
            .code,
            "TICKET_GAUGE_NOT_CONFIGURED"
        );
    }

    #[test]
    fn ticket_gauge_rejects_references_it_cannot_tell_apart() {
        let mut source = gauge_source("探索地图", MAP);
        source.one_below_full =
            Some(extract_feature(&gauge_frame(MAP, ICON, [198, 198, 198]), DIGITS).unwrap());
        assert_eq!(
            gauge_config(vec![source]).validate().unwrap_err().code,
            "TICKET_GAUGE_INDISTINGUISHABLE"
        );

        let mut source = gauge_source("探索地图", MAP);
        source.one_below_full.as_mut().unwrap().region = ANCHOR;
        assert_eq!(
            gauge_config(vec![source]).validate().unwrap_err().code,
            "TICKET_GAUGE_INVALID"
        );

        assert_eq!(
            gauge_config(vec![]).validate().unwrap_err().code,
            "TICKET_GAUGE_INVALID"
        );
        assert_eq!(
            gauge_config(vec![gauge_source("同名", MAP), gauge_source("同名", ICON)])
                .validate()
                .unwrap_err()
                .code,
            "TICKET_GAUGE_INVALID"
        );
    }

    #[test]
    fn ticket_gauge_other_count_references_narrow_the_full_band() {
        // Like 20/30 against 30/30: only one digit differs, so the reading sits close to the cap
        // even though the one-below reference is far away.
        let near_cap = gauge_frame(MAP, ICON, [197, 197, 197]);
        let without = gauge_config(vec![gauge_source("探索地图", MAP)]);
        assert_eq!(evaluate(&near_cap, &without), (TicketVerdict::Full, None));

        let mut source = gauge_source("探索地图", MAP);
        source.other_counts =
            vec![extract_feature(&gauge_frame(MAP, ICON, [194, 194, 194]), DIGITS).unwrap()];
        let config = gauge_config(vec![source]);
        config.validate().unwrap();
        assert_eq!(
            evaluate(&near_cap, &config),
            (
                TicketVerdict::Unknown,
                Some(TicketUnknownReason::LowConfidence)
            )
        );
        let other =
            evaluate_ticket_gauge(&gauge_frame(MAP, ICON, [194, 194, 194]), &config).unwrap();
        assert_eq!(other.verdict, TicketVerdict::NotFull);
        assert!(!other.matches_one_below_full);
        assert_eq!(
            evaluate(&gauge_frame(MAP, ICON, AT_CAP), &config),
            (TicketVerdict::Full, None)
        );

        let mut source = gauge_source("探索地图", MAP);
        source.other_counts =
            vec![extract_feature(&gauge_frame(MAP, ICON, [198, 198, 198]), DIGITS).unwrap()];
        assert_eq!(
            gauge_config(vec![source]).validate().unwrap_err().code,
            "TICKET_GAUGE_INDISTINGUISHABLE"
        );
        let mut source = gauge_source("探索地图", MAP);
        source.full = None;
        source.other_counts =
            vec![extract_feature(&gauge_frame(MAP, ICON, [20, 20, 20]), DIGITS).unwrap()];
        assert_eq!(
            gauge_config(vec![source]).validate().unwrap_err().code,
            "TICKET_GAUGE_INVALID"
        );
    }

    #[test]
    fn ticket_gauge_needs_two_agreeing_frames() {
        let config = gauge_config(vec![gauge_source("探索地图", MAP)]);
        let full = evaluate_ticket_gauge(&gauge_frame(MAP, ICON, AT_CAP), &config).unwrap();
        let one_below = evaluate_ticket_gauge(&gauge_frame(MAP, ICON, ONE_BELOW), &config).unwrap();
        let occluded =
            evaluate_ticket_gauge(&gauge_frame(MAP, [0, 0, 0], AT_CAP), &config).unwrap();

        let first = confirm_ticket_gauge(None, full.clone());
        assert_eq!(first.verdict, TicketVerdict::Unknown);
        assert_eq!(
            first.reason,
            Some(TicketUnknownReason::AwaitingConfirmation)
        );
        assert_eq!(
            confirm_ticket_gauge(Some(&full), full.clone()).verdict,
            TicketVerdict::Full
        );
        // Counter changed between frames (a ticket dropping in, an animation).
        assert_eq!(
            confirm_ticket_gauge(Some(&one_below), full.clone()).reason,
            Some(TicketUnknownReason::Unstable)
        );
        assert_eq!(
            confirm_ticket_gauge(Some(&occluded), full).reason,
            Some(TicketUnknownReason::Unstable)
        );
        assert_eq!(
            confirm_ticket_gauge(Some(&one_below), occluded).reason,
            Some(TicketUnknownReason::Occluded)
        );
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
            page: Some(PopupScope::Page(custom("missing"))),
        });
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_NAVIGATION_INVALID"
        );
        config.known_popups[0].page = Some(PopupScope::Page(custom("map")));
        config.validate().unwrap();
        config.known_popups[0].page = Some(PopupScope::AfterRaidRefresh);
        assert_eq!(
            config.validate().unwrap_err().code,
            "ACTIVITY_NAVIGATION_INVALID"
        );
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
    fn popup_scopes_preserve_saved_pages_and_reject_unknown_triggers() {
        for value in [
            serde_json::Value::Null,
            serde_json::json!({"kind":"state", "value":"challenge"}),
            serde_json::json!({"kind":"custom", "value":"map"}),
            serde_json::json!({"kind":"afterRaidRefresh"}),
        ] {
            let scope: Option<PopupScope> = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(scope).unwrap(), value);
        }
        assert!(
            serde_json::from_value::<PopupScope>(serde_json::json!({"kind":"unknown"})).is_err()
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
            page: Some(PopupScope::Page(PageRef::State(PageState::Challenge))),
        });
        let frame = |page| RecognitionResult {
            matched_page: Some(PageRef::State(page)),
            matched_state: Some(page),
            scores: vec![],
            reason: None,
            exploration_preview: None,
        };
        let challenge = frame(PageState::Challenge);
        let stage = frame(PageState::StageEntry);
        assert_eq!(
            recognize_popup(&gray, &config, &config.popup_context(None, None)).unwrap(),
            PopupMatch::Clear
        );
        assert_eq!(
            recognize_popup(&gray, &config, &config.popup_context(Some(&stage), None)).unwrap(),
            PopupMatch::Clear
        );
        assert_eq!(
            recognize_popup(
                &gray,
                &config,
                &config.popup_context(Some(&challenge), None)
            )
            .unwrap(),
            PopupMatch::Unique(0)
        );
        config.known_popups[0].page = None;
        assert_eq!(
            recognize_popup(&gray, &config, &config.popup_context(Some(&stage), None)).unwrap(),
            PopupMatch::Unique(0)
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
