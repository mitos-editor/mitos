use std::collections::BTreeMap;

use mitos_plugin::{PickerDetail, PickerTone};
use serde::Deserialize;

// Keep only status counts. A list can contain dozens of checks per pull request.
pub const CHECK_COUNTS: &str = r#"
    map(.statusCheckRollup |= (
        [.[]? | if .state then .state
                elif .status == "COMPLETED" then (.conclusion // "UNKNOWN")
                elif .status then "PENDING"
                else "UNKNOWN" end]
        | group_by(.) | map({key: .[0], value: length}) | from_entries
    ))
"#;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(default)]
    is_draft: bool,
    status_check_rollup: Option<BTreeMap<String, usize>>,
    review_decision: Option<ReviewDecision>,
}

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
    #[serde(other)]
    Unknown,
}

impl Status {
    pub fn details(&self, state: &str) -> Vec<PickerDetail> {
        use PickerTone::{Error, Info, Neutral, Success, Warning};

        let state_detail = match state {
            "OPEN" if self.is_draft => detail("Draft", Neutral),
            "OPEN" => detail("Open", Success),
            "MERGED" => detail("Merged", Info),
            "CLOSED" => detail("Closed", Neutral),
            _ => detail("Unknown state", Neutral),
        };
        let mut details = vec![state_detail];
        if let Some(checks) = &self.status_check_rollup {
            details.push(check_detail(checks));
        }
        if state == "OPEN" {
            let review = match self.review_decision {
                Some(ReviewDecision::Approved) => Some(detail("Approved", Success)),
                Some(ReviewDecision::ChangesRequested) => Some(detail("Changes requested", Error)),
                Some(ReviewDecision::ReviewRequired) => Some(detail("Review required", Warning)),
                Some(ReviewDecision::Unknown) | None => None,
            };
            details.extend(review);
        }
        details
    }
}

fn detail(text: impl Into<String>, tone: PickerTone) -> PickerDetail {
    PickerDetail {
        text: text.into(),
        tone,
    }
}

fn check_detail(checks: &BTreeMap<String, usize>) -> PickerDetail {
    use PickerTone::{Error, Neutral, Success, Warning};

    let count = |states: &[&str]| {
        states
            .iter()
            .filter_map(|state| checks.get(*state))
            .sum::<usize>()
    };
    let failed = count(&[
        "ACTION_REQUIRED",
        "ERROR",
        "FAILURE",
        "STALE",
        "STARTUP_FAILURE",
        "TIMED_OUT",
    ]);
    let pending = count(&["EXPECTED", "PENDING"]);
    let cancelled = count(&["CANCELLED"]);
    let passed = count(&["SUCCESS"]);
    let skipped = count(&["NEUTRAL", "SKIPPED"]);
    let total: usize = checks.values().sum();
    match (failed, pending, cancelled) {
        (1.., _, _) => detail(format!("CI {failed} failed"), Error),
        (_, 1.., _) => detail(format!("CI {pending} pending"), Warning),
        (_, _, 1..) => detail(format!("CI {cancelled} cancelled"), Warning),
        _ if total == 0 => detail("No checks", Neutral),
        _ if total != passed + skipped => detail("CI unknown", Neutral),
        _ if passed == 0 => detail("CI skipped", Neutral),
        _ => detail("CI passed", Success),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_status_handles_mixed_and_unknown_results() {
        let result = |states: &[(&str, usize)]| {
            check_detail(
                &states
                    .iter()
                    .map(|(state, count)| (state.to_string(), *count))
                    .collect(),
            )
            .text
        };
        assert_eq!(
            result(&[("SUCCESS", 3), ("ERROR", 1), ("PENDING", 1)]),
            "CI 1 failed"
        );
        assert_eq!(result(&[("SUCCESS", 3), ("PENDING", 2)]), "CI 2 pending");
        assert_eq!(
            result(&[("SUCCESS", 3), ("CANCELLED", 1)]),
            "CI 1 cancelled"
        );
        assert_eq!(result(&[("SUCCESS", 3), ("FUTURE_STATE", 1)]), "CI unknown");
        assert_eq!(result(&[("SUCCESS", 3), ("SKIPPED", 1)]), "CI passed");
        assert_eq!(result(&[("NEUTRAL", 1), ("SKIPPED", 1)]), "CI skipped");
        assert_eq!(result(&[]), "No checks");
    }

    #[test]
    fn review_decision_is_separate_from_check_status() {
        let labels = |json: &str| {
            let status = serde_json::from_str::<Status>(json).unwrap();
            status
                .details("OPEN")
                .into_iter()
                .map(|item| item.text)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(
                r#"{"isDraft":true,"statusCheckRollup":{"FAILURE":1},"reviewDecision":"APPROVED"}"#
            ),
            ["Draft", "CI 1 failed", "Approved"]
        );
        assert_eq!(
            labels(r#"{"reviewDecision":"REVIEW_REQUIRED"}"#),
            ["Open", "Review required"]
        );
        assert_eq!(
            labels(r#"{"reviewDecision":"CHANGES_REQUESTED"}"#),
            ["Open", "Changes requested"]
        );
        assert_eq!(
            labels(r#"{"statusCheckRollup":{},"reviewDecision":""}"#),
            ["Open", "No checks"]
        );
        assert_eq!(labels("{}"), ["Open"]);
    }
}
