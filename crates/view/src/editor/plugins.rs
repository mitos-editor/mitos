//! Adapt WASM command values to the focused document and native editor edits.

use std::path::Path;

use anyhow::Result;

mod background;
pub(super) use background::BackgroundJobs;
mod development;
mod diagnostics;
mod events;
pub(super) use events::PendingEvents;
mod task;
pub use task::{FinishedPlugin, PluginTask};
mod tool;
pub(super) use tool::Tools;

use crate::{Document, Editor};
use plugins::{Commands, Hooks, Plugins};

impl Editor {
    pub fn plugin_commands(&self) -> &Commands {
        self.plugins.commands()
    }

    fn plugin_hooks(&self) -> &Hooks {
        self.plugins.hooks()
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
        let id = package.id().to_owned();
        self.plugin_events.remove_package(&id);
        self.plugin_background.remove_package(&id);
        self.clear_package_tool_state(package.id());
        self.clear_plugin_diagnostics(Some(package.id()));
        self.plugins.replace_package(package);
        self.queue_workspace_plugin_hooks(Some(&id));
    }

    pub fn set_plugins(&mut self, plugins: Plugins) {
        self.plugin_events.clear();
        self.plugin_background.clear();
        self.clear_plugin_tools();
        self.clear_plugin_diagnostics(None);
        self.plugins.replace_with(plugins);
        self.queue_workspace_plugin_hooks(None);
    }

    pub(super) fn restart_workspace_plugin_hooks(&mut self) {
        self.plugin_events.reset_workspace();
        self.plugin_background.clear();
        self.queue_workspace_plugin_hooks(None);
    }

    pub(super) fn workspace_plugins_trusted(&self) -> bool {
        self.workspace_trust
            .query(
                self.workspace.root(),
                workspace::trust::TrustQuery::PluginProcess,
            )
            .is_trusted()
    }

    pub(super) fn update_plugin_workspace(
        &mut self,
        workspace: workspace::ResolvedWorkspace,
        was_trusted: bool,
    ) {
        let changed = self.workspace.root() != workspace.root();
        self.workspace = workspace;
        if changed || was_trusted != self.workspace_plugins_trusted() {
            self.restart_workspace_plugin_hooks();
        }
    }

    pub(crate) fn plugin_workspace_trust_changed(&mut self, workspace: &Path, was_trusted: bool) {
        if self.workspace.root() == workspace && was_trusted != self.workspace_plugins_trusted() {
            self.restart_workspace_plugin_hooks();
        }
    }

    pub fn plugin_work_pending(&self) -> bool {
        self.plugins.is_running() || !self.plugin_events.is_empty()
    }
}

fn matches_context(when: &plugins::PluginFilter, doc: &Document) -> bool {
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
