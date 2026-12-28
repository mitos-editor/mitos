//! Persist accepted search and command input without exporting other registers.

use super::persistence::{timestamp, StateFile};
use crate::register::SearchHistoryEntry;
use editor_config::HistoryConfig;
use editor_core::search::SearchSyntax;
use serde::{Deserialize, Serialize};
use std::path::Path;

const MAX_ENTRIES: usize = 64;
const MAX_ENTRY_BYTES: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum PromptInput {
    Search { text: String, literal: bool },
    Command(String),
}

impl From<SearchHistoryEntry> for PromptInput {
    fn from(entry: SearchHistoryEntry) -> Self {
        Self::Search {
            text: entry.text,
            literal: entry.syntax == SearchSyntax::Literal,
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Entry {
    input: PromptInput,
    timestamp: u64,
}

pub(crate) struct PromptHistory {
    store: StateFile,
    pub(crate) config: HistoryConfig,
    pending: Vec<Entry>,
}

impl PromptHistory {
    pub(crate) fn new(directory: &Path, config: HistoryConfig) -> Self {
        Self {
            store: StateFile::new(directory, "prompts-v1.json"),
            config,
            pending: Vec::new(),
        }
    }

    fn enabled(&self, input: &PromptInput) -> bool {
        match input {
            PromptInput::Search { .. } => self.config.search,
            PromptInput::Command(_) => self.config.commands,
        }
    }

    pub(crate) fn load(&self) -> Vec<PromptInput> {
        if !self.config.search && !self.config.commands {
            return Vec::new();
        }
        let entries: Vec<Entry> = self.store.load().unwrap_or_else(|error| {
            log::warn!("Could not read prompt history: {error}");
            Vec::new()
        });
        entries
            .into_iter()
            .rev()
            .map(|entry| entry.input)
            .filter(|input| self.enabled(input))
            .collect()
    }

    pub(crate) fn remember(&mut self, input: PromptInput) {
        let text = match &input {
            PromptInput::Search { text, .. } | PromptInput::Command(text) => text,
        };
        if self.enabled(&input) && !text.is_empty() && text.len() <= MAX_ENTRY_BYTES {
            merge(
                &mut self.pending,
                [Entry {
                    input,
                    timestamp: timestamp(),
                }],
            );
        }
    }

    pub(crate) fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        if let Err(error) = self.store.merge(|entries| {
            merge(entries, self.pending.drain(..));
        }) {
            log::warn!("Could not save prompt history: {error}");
        }
    }
}

fn merge(entries: &mut Vec<Entry>, pending: impl IntoIterator<Item = Entry>) {
    for entry in pending {
        if let Some(old) = entries.iter_mut().find(|old| old.input == entry.input) {
            if old.timestamp <= entry.timestamp {
                *old = entry;
            }
        } else {
            entries.push(entry);
        }
    }
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.timestamp));
    let mut searches = 0;
    let mut commands = 0;
    entries.retain(|entry| {
        let count = match entry.input {
            PromptInput::Search { .. } => &mut searches,
            PromptInput::Command(_) => &mut commands,
        };
        *count += 1;
        *count <= MAX_ENTRIES
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tests::editor;

    #[tokio::test]
    async fn remembers_search_syntax_and_only_saves_commands_when_enabled() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let (mut original, _store) = editor("#[|x]#\n");
        original
            .registers
            .configure_prompt_history(directory.path(), HistoryConfig::default());
        let literal = SearchHistoryEntry {
            text: "a.b".into(),
            syntax: SearchSyntax::Literal,
        };
        original.registers.push_search('/', literal.clone())?;
        original
            .registers
            .push_unique(':', "disabled-command".into())?;
        original.registers.flush_prompt_history();

        let (mut enabled, _store) = editor("#[|x]#\n");
        let options = HistoryConfig {
            search: true,
            commands: true,
        };
        enabled
            .registers
            .configure_prompt_history(directory.path(), options.clone());
        assert_eq!(
            enabled.registers.search_history('/').next(),
            Some(literal.clone())
        );
        assert!(enabled.registers.read(':').is_none());
        enabled.registers.push('/', "x.*".into())?;
        enabled.registers.push_unique(':', "write".into())?;
        enabled.registers.flush_prompt_history();

        let (mut reopened, _store) = editor("#[|x]#\n");
        reopened
            .registers
            .configure_prompt_history(directory.path(), options);
        assert_eq!(
            reopened.registers.search_history('/').collect::<Vec<_>>(),
            [SearchHistoryEntry::regex("x.*".into()), literal]
        );
        assert_eq!(
            reopened.registers.read(':').unwrap().next().as_deref(),
            Some("write")
        );
        Ok(())
    }
}
