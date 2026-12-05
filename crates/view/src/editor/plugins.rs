//! Adapt WASM command values to the focused document and native editor edits.

mod tool;
pub(super) use tool::Tools;

use anyhow::{ensure, Context as _, Result};
use plugins::{Commands, Completion, Invocation, Plugins, MAX_SELECTIONS, MAX_TEXT_BYTES};

use crate::{editing, Editor};

impl Editor {
    pub fn plugin_commands(&self) -> &Commands {
        self.plugins.commands()
    }

    pub fn set_plugins(&mut self, plugins: Plugins) {
        self.clear_plugin_tools();
        self.plugins.replace_with(plugins);
    }

    pub fn plugin_work_pending(&self) -> bool {
        self.plugins.is_running()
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
        let selections = command
            .selections
            .then(|| selection_text(self))
            .transpose()?;
        self.plugins.prepare(name, args, selections)
    }

    /// Apply a result after the frontend verifies its originating view and document revision.
    pub fn finish_plugin_command(&mut self, completed: Completion) -> Result<bool> {
        let Some(output) = self.plugins.finish(completed).transpose()? else {
            return Ok(false);
        };
        if let Some(replacements) = output.replace_selections {
            let scroll_padding = self.config().scroll.padding;
            let (view, doc) = current!(self);
            if editing::replace_selection_contents(doc, view.id, &replacements, 1)? {
                view.sync_changes(doc);
                view.ensure_cursor_in_view(doc, scroll_padding);
            }
        }
        if let Some(status) = output.status {
            self.set_status(status);
        }
        Ok(true)
    }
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
