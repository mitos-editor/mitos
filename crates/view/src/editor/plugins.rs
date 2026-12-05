//! Adapt Lua command values to the focused document and native editor edits.

use std::borrow::Cow;

use anyhow::{ensure, Context as _, Result};
use plugins::{CommandInput, Commands, Plugins, MAX_SELECTIONS, MAX_TEXT_BYTES};

use crate::{editing, Editor};

impl Editor {
    pub fn plugin_commands(&self) -> &Commands {
        self.plugins.commands()
    }

    pub fn set_plugins(&mut self, plugins: Plugins) {
        self.plugins = plugins;
    }

    pub fn run_plugin_command(&mut self, name: &str, args: &[Cow<'_, str>]) -> Result<()> {
        let command = self
            .plugin_commands()
            .get(name)
            .context("unknown plugin command")?;
        let selections = command
            .selections
            .then(|| selection_text(self))
            .transpose()?;
        let output = self.plugins.invoke(
            name,
            CommandInput {
                args,
                selections: selections.as_deref(),
            },
        )?;

        // Lua ran synchronously against owned values, so the view and selection still match.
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
        Ok(())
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
