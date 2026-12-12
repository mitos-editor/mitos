//! Adapt WASM command values to the focused document and native editor edits.

mod development;
mod diagnostics;
mod events;
pub(super) use events::PendingEvents;
mod tool;
pub(super) use tool::Tools;

use anyhow::{ensure, Context as _, Result};
use plugins::{Commands, Completion, Invocation, Plugins, MAX_SELECTIONS, MAX_TEXT_BYTES};

use editor_core::{line_ending::normalize_line_endings, Transaction};

use crate::{editing, Document, Editor};

impl Editor {
    pub fn plugin_commands(&self) -> &Commands {
        self.plugins.commands()
    }

    pub fn plugin_command_available(&self, command: &plugins::Command) -> bool {
        let Some(when) = &command.when else {
            return true;
        };
        let Some(doc) = self
            .tree
            .try_get(self.tree.focus())
            .and_then(|view| self.document(view.document_id()))
        else {
            return false;
        };
        matches_context(when, doc)
    }

    pub fn plugin_package_loader(&self) -> Result<plugins::PackageLoader> {
        self.plugins.package_loader()
    }

    pub fn set_plugin_package(&mut self, package: plugins::PreparedPackage) {
        self.plugin_events.remove_package(package.id());
        self.clear_package_tool_state(package.id());
        self.clear_plugin_diagnostics(Some(package.id()));
        self.plugins.replace_package(package);
    }

    pub fn set_plugins(&mut self, plugins: Plugins) {
        self.plugin_events.clear();
        self.clear_plugin_tools();
        self.clear_plugin_diagnostics(None);
        self.plugins.replace_with(plugins);
    }

    pub fn plugin_work_pending(&self) -> bool {
        self.plugins.is_running() || !self.plugin_events.is_empty()
    }

    pub fn finish_plugin_motion(
        &self,
        completed: Completion<plugins::Outcome>,
    ) -> Result<Option<plugins::Outcome>> {
        self.plugins.finish(completed).transpose()
    }

    pub fn prepare_plugin_command(&self, name: &str, args: Vec<String>) -> Result<Invocation> {
        let command = self
            .plugin_commands()
            .get(name)
            .context("unknown plugin command")?;
        ensure!(
            self.plugin_command_available(command),
            "plugin command is unavailable for this buffer"
        );
        let selections = command
            .selections
            .then(|| selection_text(self))
            .transpose()?;
        let buffer = command
            .buffer
            .then(|| buffer_snapshot(current_ref!(self).1))
            .transpose()?;
        self.plugins.prepare(name, args, selections, buffer)
    }

    /// Apply a result after the frontend verifies its originating view and document revision.
    pub fn finish_plugin_command(&mut self, name: &str, completed: Completion) -> Result<bool> {
        let Some(output) = self.plugins.finish(completed).transpose()? else {
            return Ok(false);
        };
        let scroll_padding = self.config().scroll.padding;
        let (view, doc) = current!(self);
        let changed = if let Some(replacements) = output.replace_selections {
            editing::replace_selection_contents(doc, view.id, &replacements, 1)?
        } else if !output.edits.is_empty() {
            let changes = output.edits.iter().map(|edit| {
                let text = normalize_line_endings(&edit.replacement, doc.line_ending);
                (
                    edit.start,
                    edit.end,
                    (!text.is_empty()).then(|| text.as_ref().into()),
                )
            });
            let transaction = Transaction::change(doc.text(), changes);
            editing::apply(doc, &transaction, view.id)?;
            doc.commit_changes();
            !transaction.changes().is_empty()
        } else {
            false
        };
        if changed {
            view.sync_changes(doc);
            view.ensure_cursor_in_view(doc, scroll_padding);
        }
        let id = doc.id();
        if let Some(findings) = output.diagnostics {
            self.publish_buffer_plugin_diagnostics(name, id, findings);
        }
        if let Some(status) = output.status {
            self.set_status(status);
        }
        Ok(true)
    }
}

fn matches_context(when: &plugins::CommandContext, doc: &Document) -> bool {
    when.language
        .as_deref()
        .is_none_or(|language| doc.language_name() == Some(language))
        && when.file_suffix.as_deref().is_none_or(|suffix| {
            doc.path()
                .and_then(|path| path.file_name())
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(suffix))
        })
}

fn buffer_snapshot(doc: &Document) -> Result<plugins::BufferSnapshot> {
    ensure!(
        !doc.is_binary(),
        "plugin buffer commands require a text document"
    );
    ensure!(
        doc.text().len() <= MAX_TEXT_BYTES,
        "document is too large for a plugin buffer snapshot"
    );
    Ok(plugins::BufferSnapshot {
        text: doc.text().to_string(),
        language: doc.language_name().map(str::to_owned),
        file_name: doc
            .path()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_owned),
    })
}

fn selection_text(editor: &Editor) -> Result<Vec<String>> {
    let view = editor
        .tree
        .try_get(editor.tree.focus())
        .context("no focused view")?;
    let doc = editor
        .document(view.document_id())
        .context("no focused document")?;
    let mut selections = Vec::new();
    let mut bytes_remaining = MAX_TEXT_BYTES;
    let text = doc.text().slice(..);
    for range in doc
        .selection(view.id)
        .iter()
        .filter(|range| !range.is_empty())
    {
        let selection = range.slice(text);
        ensure!(
            selections.len() < MAX_SELECTIONS && selection.len() <= bytes_remaining,
            "too much selected text for a plugin command"
        );
        bytes_remaining -= selection.len();
        selections.push(selection.to_string());
    }
    Ok(selections)
}
