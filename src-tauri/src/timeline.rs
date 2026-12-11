use std::{
    collections::VecDeque,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

use crate::activity::{ActivitySession, CandidateScore, PageState, SafeAction, TaskStatus};

/// Number of recent steps kept for the current activity session.
pub const TIMELINE_CAPACITY: usize = 30;
/// File written next to the diagnostics log when a session pauses or fails.
pub const TIMELINE_FILE: &str = "activity-timeline.jsonl";
const MAX_REASON_CHARS: usize = 40;
const MAX_SCORES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TimelineStep {
    Recognized,
    Popup,
    Action,
    Retry,
    Paused,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEntry {
    pub timestamp_ms: u128,
    pub step: TimelineStep,
    pub status: TaskStatus,
    pub recognized_state: Option<PageState>,
    pub scores: Vec<CandidateScore>,
    pub action: Option<SafeAction>,
    pub retry_count: u8,
    pub code: Option<&'static str>,
    pub reason: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot<'a> {
    saved_at_ms: u128,
    step: &'static str,
    capacity: usize,
    entries: &'a VecDeque<TimelineEntry>,
}

#[derive(Default)]
pub struct ActivityTimeline {
    entries: VecDeque<TimelineEntry>,
    directory: Option<PathBuf>,
}

fn timestamp_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

/// Pause reasons may end with device errors or user-entered names after a
/// full-width colon. Only the fixed prefix written by the app is kept.
pub fn safe_reason(reason: &str) -> String {
    reason
        .split('：')
        .next()
        .unwrap_or_default()
        .chars()
        .take(MAX_REASON_CHARS)
        .collect()
}

impl ActivityTimeline {
    pub fn set_directory(&mut self, directory: Option<PathBuf>) {
        self.directory = directory;
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    #[cfg(test)]
    pub fn entries(&self) -> &VecDeque<TimelineEntry> {
        &self.entries
    }

    pub fn push(&mut self, session: &ActivitySession, step: TimelineStep) -> &mut TimelineEntry {
        if self.entries.len() == TIMELINE_CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back(TimelineEntry {
            timestamp_ms: timestamp_ms(),
            step,
            status: session.status,
            recognized_state: session.current_state,
            scores: Vec::new(),
            action: None,
            retry_count: session.retry_count,
            code: None,
            reason: None,
        });
        self.entries.back_mut().expect("entry pushed")
    }

    pub fn recognized(
        &mut self,
        session: &ActivitySession,
        state: Option<PageState>,
        scores: &[CandidateScore],
    ) {
        let entry = self.push(session, TimelineStep::Recognized);
        entry.recognized_state = state;
        entry.scores = scores.iter().take(MAX_SCORES).cloned().collect();
    }

    /// Records the pause and writes the timeline. Write failures are reported to
    /// the diagnostics log only and never change device or session behavior.
    pub fn paused(&mut self, session: &ActivitySession, reason: &str) {
        self.push(session, TimelineStep::Paused).reason = Some(safe_reason(reason));
        self.persist("paused");
    }

    pub fn failed(&mut self, session: &ActivitySession, code: &'static str) {
        self.push(session, TimelineStep::Failed).code = Some(code);
        self.persist("failed");
    }

    fn persist(&self, step: &'static str) {
        let Some(directory) = self.directory.as_ref() else {
            return;
        };
        let snapshot = Snapshot {
            saved_at_ms: timestamp_ms(),
            step,
            capacity: TIMELINE_CAPACITY,
            entries: &self.entries,
        };
        let result = serde_json::to_vec(&snapshot)
            .map_err(std::io::Error::other)
            .and_then(|mut line| {
                line.push(b'\n');
                std::fs::write(directory.join(TIMELINE_FILE), line)
            });
        crate::diagnostics::record(
            "activity_timeline",
            if result.is_ok() { "success" } else { "failure" },
            result.is_err().then_some("ACTIVITY_TIMELINE_WRITE_FAILED"),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_most_recent_steps() {
        let session = ActivitySession::idle();
        let mut timeline = ActivityTimeline::default();
        for retry in 0..(TIMELINE_CAPACITY + 5) {
            timeline.push(&session, TimelineStep::Retry).retry_count = retry as u8;
        }
        assert_eq!(timeline.entries().len(), TIMELINE_CAPACITY);
        assert_eq!(timeline.entries().front().unwrap().retry_count, 5);
        assert_eq!(
            timeline.entries().back().unwrap().retry_count as usize,
            TIMELINE_CAPACITY + 4
        );
    }

    #[test]
    fn reasons_drop_dynamic_suffixes() {
        assert_eq!(
            safe_reason("截图连续失败：emulator-5554 192.168.1.9 C:\\Users\\private"),
            "截图连续失败"
        );
        assert_eq!(safe_reason("lowConfidence"), "lowConfidence");
        assert!(safe_reason(&"长".repeat(100)).chars().count() <= MAX_REASON_CHARS);
    }
}
