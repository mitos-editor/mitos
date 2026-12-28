//! Keep partial answers in the editor until the user finishes the last field.
use std::ops::ControlFlow;

use anyhow::{ensure, Result};

use crate::{runtime::ui, MAX_STATUS_BYTES, MAX_TEXT_BYTES};

pub enum PromptRequest {
    Single(ui::PromptRequest),
    Form {
        handler: u32,
        labels: Vec<String>,
        answers: Vec<String>,
    },
}

impl PromptRequest {
    pub(super) fn validate(&self) -> Result<()> {
        let labels = match self {
            Self::Single(prompt) => {
                ensure!(
                    prompt
                        .value
                        .as_ref()
                        .is_none_or(|s| s.len() <= MAX_TEXT_BYTES),
                    "prompt value too long"
                );
                std::slice::from_ref(&prompt.label)
            }
            Self::Form { labels, .. } => {
                ensure!(
                    (1..=8).contains(&labels.len()),
                    "expected one to eight form fields"
                );
                labels.as_slice()
            }
        };
        ensure!(
            labels.iter().all(|l| !l.trim().is_empty()
                && l.len() <= MAX_STATUS_BYTES
                && !l.contains(char::is_control)),
            "invalid prompt label"
        );
        Ok(())
    }

    pub fn current(&self) -> (&str, bool) {
        match self {
            Self::Single(prompt) => (&prompt.label, prompt.value.is_some()),
            Self::Form {
                labels, answers, ..
            } => (&labels[answers.len()], false),
        }
    }

    pub fn submit(mut self, answer: &str) -> Result<ControlFlow<(u32, String), Self>> {
        match self {
            Self::Single(prompt) => Ok(ControlFlow::Break((
                prompt.handler,
                prompt.value.unwrap_or_else(|| answer.to_owned()),
            ))),
            Self::Form {
                handler,
                ref labels,
                ref mut answers,
            } => {
                ensure!(
                    answer.len() + answers.iter().map(String::len).sum::<usize>() <= MAX_TEXT_BYTES,
                    "form answers too long"
                );
                answers.push(answer.to_owned());
                if answers.len() < labels.len() {
                    return Ok(ControlFlow::Continue(self));
                }
                let json = serde_json::to_string(answers)?;
                ensure!(json.len() <= MAX_TEXT_BYTES, "form answers too long");
                Ok(ControlFlow::Break((handler, json)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn form_limits_are_checked_before_display_and_before_delivery() {
        let form = |labels| PromptRequest::Form {
            handler: 0,
            labels,
            answers: Vec::new(),
        };
        for labels in [vec![], vec!["x".into(); 9], vec!["a".into(), "b\n".into()]] {
            assert!(form(labels).validate().is_err());
        }
        let request = form(vec!["Name".into()]);
        assert!(request.submit(&"\\".repeat(MAX_TEXT_BYTES)).is_err());
    }
}
