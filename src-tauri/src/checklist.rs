//! Calibration checklist: which parts of an activity configuration are still missing.
//!
//! The checklist is the single source of the "is anything required missing" rules. Saving
//! ([`ActivityConfig::validate`]) refuses a configuration while any required or started
//! optional item is missing, and the farming loop check reuses the farming-loop predicates.

use serde::Serialize;

use crate::activity::{
    ActivityConfig, ActivityKind, FeatureAction, PageRef, PageState, StateProfile,
    next_navigation_step,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChecklistGroup {
    /// Needed before the configuration can be saved.
    Required,
    /// Not needed to save; once started it must be finished.
    Optional,
    /// Needed only to use the configuration in a farming loop; never blocks saving.
    FarmingLoop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChecklistStatus {
    Done,
    Missing,
    /// An optional item that has not been started.
    NotSet,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistItem {
    pub group: ChecklistGroup,
    pub status: ChecklistStatus,
    pub title: String,
    /// The page to calibrate this item on.
    pub page: Option<PageState>,
    /// Zero-based realm raid opponent the item belongs to.
    pub opponent: Option<u8>,
    pub missing: Vec<String>,
    /// What an optional or farming-loop item is for.
    pub note: Option<String>,
}

impl ChecklistItem {
    fn new(group: ChecklistGroup, title: impl Into<String>, missing: Vec<String>) -> Self {
        Self {
            group,
            status: if missing.is_empty() {
                ChecklistStatus::Done
            } else {
                ChecklistStatus::Missing
            },
            title: title.into(),
            page: None,
            opponent: None,
            missing,
            note: None,
        }
    }

    fn on(mut self, page: PageState) -> Self {
        self.page = Some(page);
        self
    }

    fn note(mut self, note: &str) -> Self {
        self.note = Some(note.into());
        self
    }

    /// An optional item that was never started is "not set" rather than missing.
    fn unless_untouched(mut self, untouched: bool) -> Self {
        if untouched {
            self.status = ChecklistStatus::NotSet;
            self.missing.clear();
        }
        self
    }

    /// Whether this item stops the configuration from being saved.
    pub fn blocks_saving(&self) -> bool {
        self.status == ChecklistStatus::Missing && self.group != ChecklistGroup::FarmingLoop
    }
}

/// Page states each activity kind must calibrate.
pub(crate) fn required_states(kind: ActivityKind) -> &'static [PageState] {
    match kind {
        ActivityKind::Generic => &[
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::Challenge,
            PageState::Battling,
            PageState::Reward,
            PageState::ReturnChallenge,
        ],
        ActivityKind::RealmRaid => &[
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::Challenge,
            PageState::Opponent,
            PageState::BattleReady,
            PageState::Battling,
            PageState::Reward,
            PageState::Defeat,
        ],
        ActivityKind::HardExploration => &[
            PageState::ActivityEntry,
            PageState::StageEntry,
            PageState::ChapterEntry,
            PageState::ChapterMap,
            PageState::BattleReady,
            PageState::Battling,
            PageState::Reward,
        ],
    }
}

/// Pages whose action is chosen at run time (opponents, targets) instead of a fixed region.
pub(crate) fn needs_fixed_action(kind: ActivityKind, state: PageState) -> bool {
    let dynamic = matches!(
        (kind, state),
        (
            ActivityKind::RealmRaid,
            PageState::Challenge | PageState::Opponent
        ) | (ActivityKind::HardExploration, PageState::ChapterMap)
    );
    state != PageState::Battling && !dynamic
}

pub(crate) fn page_label(kind: ActivityKind, state: PageState) -> &'static str {
    match state {
        PageState::ActivityEntry => "庭院探索入口",
        PageState::StageEntry if kind == ActivityKind::HardExploration => "探索地图第 28 章入口",
        PageState::StageEntry => "探索地图结界突破入口",
        PageState::Challenge => "结界突破九宫格",
        PageState::Opponent => "对手详情",
        PageState::BattleReady => "战斗准备",
        PageState::Battling => "战斗中",
        PageState::Reward => "胜利奖励",
        PageState::Defeat => "失败结算",
        PageState::ReturnChallenge => "返回挑战页",
        PageState::ChapterEntry => "困难第 28 章弹窗",
        PageState::ChapterMap => "章节内地图",
    }
}

/// One-based numbers joined as ranges, for example `[0, 2, 3, 4]` → "1、3–5".
fn number_ranges(indexes: &[usize]) -> String {
    let mut parts = Vec::new();
    let mut index = 0;
    while index < indexes.len() {
        let start = indexes[index];
        let mut end = start;
        while index + 1 < indexes.len() && indexes[index + 1] == end + 1 {
            index += 1;
            end = indexes[index];
        }
        parts.push(if start == end {
            format!("{}", start + 1)
        } else {
            format!("{}–{}", start + 1, end + 1)
        });
        index += 1;
    }
    parts.join("、")
}

fn without<T>(items: &[T], has: impl Fn(&T) -> bool) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| !has(item))
        .map(|(index, _)| index)
        .collect()
}

/// Missing parts of a page: its recognition features and, where the flow taps a fixed
/// region, its action.
fn page_missing(
    kind: ActivityKind,
    state: PageState,
    profile: Option<&StateProfile>,
) -> Vec<String> {
    let mut missing = Vec::new();
    if profile.is_none_or(|profile| profile.features.is_empty()) {
        missing.push("识别区域".into());
    }
    if needs_fixed_action(kind, state) && profile.is_none_or(|profile| profile.action.is_none()) {
        missing.push("动作区域".into());
    }
    missing
}

fn feature_action_missing(item: &FeatureAction, features: &str, action: &str) -> Vec<String> {
    let mut missing = Vec::new();
    if item.action.is_none() {
        missing.push(action.into());
    }
    if item.features.is_empty() {
        missing.push(features.into());
    }
    missing
}

/// Whether the exploration configuration has one ticket source with both the 29/30 and the
/// 30/30 readings, which the farming loop needs to tell full from not full.
pub(crate) fn has_full_ticket_pair(config: &ActivityConfig) -> bool {
    config.ticket_gauge.as_ref().is_some_and(|gauge| {
        gauge
            .sources
            .iter()
            .any(|source| source.full.is_some() && source.one_below_full.is_some())
    })
}

/// Whether calibrated jumps lead from `from` back to the explore map.
pub(crate) fn returns_to_explore_map(config: &ActivityConfig, from: PageState) -> bool {
    next_navigation_step(config, &PageRef::State(from), &[PageState::StageEntry]).is_some()
}

impl ActivityConfig {
    fn profile(&self, state: PageState) -> Option<&StateProfile> {
        self.states.iter().find(|profile| profile.state == state)
    }

    /// Every required, optional and farming-loop item of this configuration with what is
    /// still missing. Works on unfinished drafts as well as saved configurations.
    pub fn calibration_checklist(&self) -> Vec<ChecklistItem> {
        let kind = self.kind;
        let mut items = Vec::new();
        for &state in required_states(kind) {
            let mut missing = page_missing(kind, state, self.profile(state));
            let mut extra = Vec::new();
            match (kind, state) {
                (ActivityKind::RealmRaid, PageState::Challenge) => {
                    if let Some(raid) = &self.realm_raid {
                        if raid.opponents.len() < 9 {
                            missing.push(format!("对手区域（{}/9）", raid.opponents.len()));
                        }
                        let unset =
                            without(&raid.opponents, |item| !item.available_features.is_empty());
                        if !unset.is_empty() {
                            missing.push(format!("对手 {} 的可挑战特征", number_ranges(&unset)));
                        }
                        missing.extend(feature_action_missing(
                            &raid.refresh,
                            "刷新可用特征",
                            "刷新区域",
                        ));
                        if raid.progress_rewards.len() < 3 {
                            missing.push(format!(
                                "3/6/9 奖励区域（{}/3）",
                                raid.progress_rewards.len()
                            ));
                        }
                        let unset = without(&raid.progress_rewards, |item| {
                            !item.features.is_empty() && item.action.is_some()
                        });
                        if !unset.is_empty() {
                            missing.push(format!("奖励 {} 的可领取特征", number_ranges(&unset)));
                        }
                    } else {
                        missing.push("九个对手区域、刷新与 3/6/9 奖励".into());
                    }
                }
                (ActivityKind::RealmRaid, PageState::Opponent) => {
                    let opponents = self
                        .realm_raid
                        .as_ref()
                        .map_or(&[][..], |raid| &raid.opponents[..]);
                    for index in 0..9 {
                        let mut detail_missing = Vec::new();
                        match opponents.get(index) {
                            None => detail_missing.push("先在九宫格添加该对手区域".into()),
                            Some(opponent) => {
                                let detail = opponent.detail.as_ref();
                                if detail.is_none_or(|detail| detail.action.is_none()) {
                                    detail_missing.push("进攻区域".into());
                                }
                                match detail.map_or(0, |detail| detail.features.len()) {
                                    0 => detail_missing.push("“目标详情”和“消耗 1”两项门禁".into()),
                                    1 => detail_missing
                                        .push("第 2 项门禁（“目标详情”或“消耗 1”）".into()),
                                    _ => {}
                                }
                            }
                        }
                        let mut item = ChecklistItem::new(
                            ChecklistGroup::Required,
                            format!("对手 {} 详情", index + 1),
                            detail_missing,
                        )
                        .on(PageState::Opponent);
                        item.opponent = Some(index as u8);
                        extra.push(item);
                    }
                }
                (ActivityKind::HardExploration, PageState::StageEntry) => {
                    if self
                        .exploration
                        .as_ref()
                        .is_none_or(|exploration| exploration.chapter_entry.is_empty())
                    {
                        missing.push("第 28 章入口特征".into());
                    }
                }
                (ActivityKind::HardExploration, PageState::ChapterEntry) => {
                    let count = self
                        .exploration
                        .as_ref()
                        .map_or(0, |exploration| exploration.chapter_requirements.len());
                    if count < 2 {
                        missing.push(format!("章节名与“困难”选中门禁（{count}/2）"));
                    }
                }
                (ActivityKind::HardExploration, PageState::ChapterMap) => {
                    if let Some(exploration) = &self.exploration {
                        if exploration.targets.is_empty() && exploration.markers.is_empty() {
                            missing.push("普通目标区域或目标标志".into());
                        }
                        let unset = without(&exploration.targets, |item| !item.features.is_empty());
                        if !unset.is_empty() {
                            missing.push(format!("目标 {} 的识别特征", number_ranges(&unset)));
                        }
                        if !exploration.markers.is_empty() && exploration.search_area.is_none() {
                            missing.push("目标搜索区域".into());
                        }
                    } else {
                        missing.push("普通目标区域或目标标志".into());
                    }
                }
                _ => {}
            }
            items.push(
                ChecklistItem::new(ChecklistGroup::Required, page_label(kind, state), missing)
                    .on(state),
            );
            items.extend(extra);
        }
        self.optional_items(&mut items);
        self.farming_loop_items(&mut items);
        items
    }

    fn optional_items(&self, items: &mut Vec<ChecklistItem>) {
        let kind = self.kind;
        if kind == ActivityKind::HardExploration {
            let defeat = self.profile(PageState::Defeat);
            items.push(
                ChecklistItem::new(
                    ChecklistGroup::Optional,
                    page_label(kind, PageState::Defeat),
                    page_missing(kind, PageState::Defeat, defeat),
                )
                .on(PageState::Defeat)
                .note("未校准时战斗失败会暂停任务；校准后按连续失败上限重试")
                // Matches the UI, which drops a defeat page without features before saving.
                .unless_untouched(defeat.is_none_or(|profile| profile.features.is_empty())),
            );
            let chapter_end = self
                .exploration
                .as_ref()
                .and_then(|exploration| exploration.chapter_end.as_ref());
            items.push(
                ChecklistItem::new(
                    ChecklistGroup::Optional,
                    "章节结束宝箱",
                    chapter_end.map_or_else(Vec::new, |item| {
                        feature_action_missing(item, "宝箱识别特征", "宝箱动作区域")
                    }),
                )
                .on(PageState::ChapterMap)
                .note("目标打完后点开宝箱，回到章节弹窗再次进入")
                .unless_untouched(
                    chapter_end
                        .is_none_or(|item| item.features.is_empty() && item.action.is_none()),
                ),
            );
        }
        let sources = self
            .ticket_gauge
            .as_ref()
            .map_or(&[][..], |gauge| &gauge.sources[..]);
        let mut gauge_missing = Vec::new();
        for source in sources {
            if source.page_features.is_empty() {
                gauge_missing.push(format!("“{}”的页面特征", source.name));
            }
            if source.anchor_features.is_empty() {
                gauge_missing.push(format!("“{}”的券图标锚点", source.name));
            }
        }
        items.push(
            ChecklistItem::new(ChecklistGroup::Optional, "挑战券门禁", gauge_missing)
                .note("只读判断挑战券是否已满，供绘卷循环切换到结界突破")
                .unless_untouched(sources.is_empty()),
        );
        items.push(
            ChecklistItem::new(ChecklistGroup::Optional, "导航页面与跳转", Vec::new())
                .note("任务偏离到其他页面时沿跳转返回")
                .unless_untouched(
                    self.navigation.pages.is_empty() && self.navigation.edges.is_empty(),
                ),
        );
        items.push(
            ChecklistItem::new(ChecklistGroup::Optional, "已知弹窗", Vec::new())
                .note("识别到时点击关闭区域，避免弹窗挡住流程")
                .unless_untouched(self.known_popups.is_empty()),
        );
    }

    fn farming_loop_items(&self, items: &mut Vec<ChecklistItem>) {
        let note = "仅绘卷循环需要，不影响保存";
        match self.kind {
            ActivityKind::HardExploration => {
                items.push(
                    ChecklistItem::new(
                        ChecklistGroup::FarmingLoop,
                        "挑战券满额读数",
                        if has_full_ticket_pair(self) {
                            Vec::new()
                        } else {
                            vec!["同一来源页面的 29/30 与 30/30 读数".into()]
                        },
                    )
                    .on(PageState::StageEntry)
                    .note(note),
                );
                items.push(
                    ChecklistItem::new(
                        ChecklistGroup::FarmingLoop,
                        "返回探索地图",
                        if returns_to_explore_map(self, PageState::ChapterEntry) {
                            Vec::new()
                        } else {
                            vec!["跳转：困难第 28 章弹窗 → 探索地图".into()]
                        },
                    )
                    .on(PageState::ChapterEntry)
                    .note(note),
                );
            }
            ActivityKind::RealmRaid => items.push(
                ChecklistItem::new(
                    ChecklistGroup::FarmingLoop,
                    "返回探索地图",
                    if returns_to_explore_map(self, PageState::Challenge) {
                        Vec::new()
                    } else {
                        vec!["跳转：结界突破九宫格 → 探索地图".into()]
                    },
                )
                .on(PageState::Challenge)
                .note(note),
            ),
            ActivityKind::Generic => {}
        }
    }

    /// Every item that stops saving, as one line per item.
    pub(crate) fn blocking_checklist_lines(&self) -> Vec<String> {
        self.calibration_checklist()
            .into_iter()
            .filter(ChecklistItem::blocks_saving)
            .map(|item| format!("{}：缺{}", item.title, item.missing.join("、")))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::{
        ExplorationConfig, ExplorationTarget, NavigationEdge, RealmRaidConfig, Rect,
        TicketGaugeConfig, TicketGaugeSource, VisualFeature,
    };

    fn feature(left: u32) -> VisualFeature {
        VisualFeature {
            region: Rect {
                left,
                top: 0,
                width: 16,
                height: 16,
            },
            signature: vec![0; 48],
        }
    }

    /// An unfinished draft as the calibration UI creates it: every page present but empty.
    fn draft(kind: ActivityKind) -> ActivityConfig {
        let mut config = ActivityConfig::example_for_test();
        config.kind = kind;
        let mut states: Vec<_> = required_states(kind).to_vec();
        if kind == ActivityKind::HardExploration {
            states.push(PageState::Defeat);
        }
        config.states = states
            .into_iter()
            .map(|state| StateProfile {
                state,
                features: vec![],
                action: None,
                click_delay: None,
                press_duration: None,
                require_stable: false,
            })
            .collect();
        match kind {
            ActivityKind::RealmRaid => {
                config.realm_raid = Some(RealmRaidConfig {
                    opponents: vec![],
                    refresh: FeatureAction {
                        features: vec![],
                        action: None,
                    },
                    progress_rewards: vec![],
                    failure_limit: 3,
                    pause_conditions: vec![],
                })
            }
            ActivityKind::HardExploration => {
                config.exploration = Some(ExplorationConfig {
                    chapter_entry: vec![],
                    chapter_requirements: vec![],
                    targets: vec![],
                    pause_conditions: vec![],
                    markers: vec![],
                    search_area: None,
                    chapter_end: None,
                    failure_limit: 3,
                })
            }
            ActivityKind::Generic => {}
        }
        config
    }

    fn fill_pages(config: &mut ActivityConfig) {
        let kind = config.kind;
        for profile in &mut config.states {
            if profile.state == PageState::Defeat && kind == ActivityKind::HardExploration {
                continue;
            }
            profile.features = vec![feature(0)];
            if needs_fixed_action(kind, profile.state) {
                profile.action = Some(feature(0).region);
            }
        }
    }

    fn blocking(config: &ActivityConfig) -> Vec<ChecklistItem> {
        config
            .calibration_checklist()
            .into_iter()
            .filter(ChecklistItem::blocks_saving)
            .collect()
    }

    fn item<'a>(items: &'a [ChecklistItem], title: &str) -> &'a ChecklistItem {
        items.iter().find(|item| item.title == title).unwrap()
    }

    #[test]
    fn numbers_are_joined_as_ranges() {
        assert_eq!(number_ranges(&[0]), "1");
        assert_eq!(number_ranges(&[0, 2, 3, 4, 8]), "1、3–5、9");
    }

    #[test]
    fn a_new_realm_raid_draft_lists_every_required_item_and_save_reports_them_all() {
        let mut config = draft(ActivityKind::RealmRaid);
        let required: Vec<_> = config
            .calibration_checklist()
            .into_iter()
            .filter(|item| item.group == ChecklistGroup::Required)
            .collect();
        // Eight pages plus the attack detail of each of the nine opponents.
        assert_eq!(required.len(), 17);
        assert!(required.iter().all(ChecklistItem::blocks_saving));
        let detail = item(&required, "对手 3 详情");
        assert_eq!(
            (detail.page, detail.opponent),
            (Some(PageState::Opponent), Some(2))
        );
        let error = config.validate().unwrap_err();
        assert_eq!(error.code, "ACTIVITY_CONFIG_INCOMPLETE");
        assert!(error.message.starts_with("还有 17 项校准未完成"));

        fill_pages(&mut config);
        let raid = config.realm_raid.as_mut().unwrap();
        for index in 0..9 {
            raid.opponents.push(crate::activity::RealmRaidOpponent {
                available_features: if index < 3 { vec![feature(0)] } else { vec![] },
                action: feature(0).region,
                detail: Some(FeatureAction {
                    features: vec![feature(0); if index == 2 { 1 } else { 2 }],
                    action: Some(feature(0).region),
                }),
            });
        }
        raid.refresh = FeatureAction {
            features: vec![feature(0)],
            action: Some(feature(0).region),
        };
        raid.progress_rewards = vec![
            FeatureAction {
                features: vec![feature(0)],
                action: Some(feature(0).region),
            };
            3
        ];
        let items = blocking(&config);
        assert_eq!(
            items
                .iter()
                .map(|item| (item.title.as_str(), item.missing.clone()))
                .collect::<Vec<_>>(),
            [
                ("结界突破九宫格", vec!["对手 4–9 的可挑战特征".to_string()]),
                (
                    "对手 3 详情",
                    vec!["第 2 项门禁（“目标详情”或“消耗 1”）".to_string()]
                ),
            ]
        );

        let raid = config.realm_raid.as_mut().unwrap();
        for opponent in &mut raid.opponents {
            opponent.available_features = vec![feature(0)];
        }
        raid.opponents[2]
            .detail
            .as_mut()
            .unwrap()
            .features
            .push(feature(0));
        assert!(blocking(&config).is_empty());
        config.validate().unwrap();
        let loop_item = item(&config.calibration_checklist(), "返回探索地图").clone();
        assert_eq!(
            (loop_item.group, loop_item.status),
            (ChecklistGroup::FarmingLoop, ChecklistStatus::Missing)
        );
    }

    #[test]
    fn hard_exploration_keeps_optional_and_farming_loop_items_out_of_the_save_check() {
        let mut config = draft(ActivityKind::HardExploration);
        let required = config
            .calibration_checklist()
            .into_iter()
            .filter(|item| item.group == ChecklistGroup::Required)
            .count();
        assert_eq!(required, 7);

        fill_pages(&mut config);
        let exploration = config.exploration.as_mut().unwrap();
        exploration.chapter_entry = vec![feature(0)];
        exploration.chapter_requirements = vec![feature(0)];
        exploration.targets = vec![ExplorationTarget {
            features: vec![],
            action: feature(0).region,
        }];
        let missing: Vec<_> = blocking(&config)
            .into_iter()
            .flat_map(|item| item.missing)
            .collect();
        assert_eq!(
            missing,
            ["章节名与“困难”选中门禁（1/2）", "目标 1 的识别特征"]
        );

        let exploration = config.exploration.as_mut().unwrap();
        exploration.chapter_requirements.push(feature(0));
        exploration.targets[0].features.push(feature(0));
        let items = config.calibration_checklist();
        assert!(items.iter().all(|item| !item.blocks_saving()));
        for title in ["失败结算", "章节结束宝箱", "挑战券门禁"] {
            assert_eq!(
                item(&items, title).status,
                ChecklistStatus::NotSet,
                "{title}"
            );
        }
        // A defeat page without features counts as not set, as the UI drops it before saving.
        let defeat = config
            .states
            .iter_mut()
            .find(|profile| profile.state == PageState::Defeat)
            .unwrap();
        defeat.action = Some(feature(0).region);
        assert_eq!(
            item(&config.calibration_checklist(), "失败结算").status,
            ChecklistStatus::NotSet
        );
        config
            .states
            .retain(|profile| profile.state != PageState::Defeat);
        config.validate().unwrap();

        // A started optional item must be finished before saving.
        config.exploration.as_mut().unwrap().chapter_end = Some(FeatureAction {
            features: vec![feature(0)],
            action: None,
        });
        let error = config.validate().unwrap_err();
        assert!(error.message.contains("章节结束宝箱：缺宝箱动作区域"));
        config.exploration.as_mut().unwrap().chapter_end = None;

        let farming: Vec<_> = config
            .calibration_checklist()
            .into_iter()
            .filter(|item| item.group == ChecklistGroup::FarmingLoop)
            .collect();
        assert_eq!(farming.len(), 2);
        assert!(
            farming
                .iter()
                .all(|item| item.status == ChecklistStatus::Missing)
        );

        config.ticket_gauge = Some(TicketGaugeConfig {
            sources: vec![TicketGaugeSource {
                name: "探索地图".into(),
                page_features: vec![feature(0)],
                anchor_features: vec![feature(20)],
                full: Some(feature(40)),
                one_below_full: Some(VisualFeature {
                    signature: vec![200; 48],
                    ..feature(40)
                }),
                other_counts: vec![],
            }],
        });
        config.navigation.edges.push(NavigationEdge {
            from: PageRef::State(PageState::ChapterEntry),
            to: PageRef::State(PageState::StageEntry),
            action: feature(0).region,
            click_delay: None,
            press_duration: None,
        });
        let items = config.calibration_checklist();
        assert_eq!(item(&items, "挑战券满额读数").status, ChecklistStatus::Done);
        assert_eq!(item(&items, "返回探索地图").status, ChecklistStatus::Done);
        assert_eq!(item(&items, "挑战券门禁").status, ChecklistStatus::Done);
        config.validate().unwrap();
    }
}
