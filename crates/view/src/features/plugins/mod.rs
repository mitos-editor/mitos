//! Manage plugin lifetimes and apply plugin results to the editor.

use std::{collections::BTreeMap, path::Path};

use anyhow::Result;

use crate::Editor;
use plugins::{Commands, Hooks, Plugins};

mod background;
mod development;
mod diagnostics;
mod events;
mod invocation;
mod picker;
mod tool;

pub(crate) use events::register_hooks;
pub use invocation::{FinishedPlugin, PluginOutcome, PluginTask};
pub use picker::PluginPicker;

/// One editor owns the catalog and all work derived from it.
#[derive(Default)]
pub(crate) struct State {
    registry: Plugins,
    events: events::PendingEvents,
    background: background::BackgroundJobs,
    jobs: BTreeMap<String, event::TaskController>,
    picker: Option<(String, event::TaskController)>,
}

impl Editor {
    /// The live command catalog used by frontends for discovery and completion.
    pub fn plugin_commands(&self) -> &Commands {
        self.plugins.registry.commands()
    }

    /// A motion ends when its document, selection, view or plugin changes.
    pub fn plugin_motion_target(&mut self, name: &str) -> super::request::CommandTarget {
        let cancel = self
            .plugins
            .jobs
            .entry(name.to_owned())
            .or_default()
            .restart();
        super::request::CommandTarget::capture(self, cancel)
    }

    pub fn prepare_plugin_motion(&self, name: &str) -> Result<plugins::Invocation> {
        self.plugins.registry.prepare_motion(name)
    }

    pub fn finish_plugin_motion(
        &self,
        completed: plugins::Completion<plugins::Outcome>,
    ) -> Result<Option<plugins::Outcome>> {
        self.plugins.registry.finish(completed).transpose()
    }

    fn plugin_hooks(&self) -> &Hooks {
        self.plugins.registry.hooks()
    }

    /// Get a loader that can prepare packages off the editor thread before replacement.
    pub fn plugin_package_loader(&self) -> Result<plugins::PackageLoader> {
        self.plugins.registry.package_loader()
    }

    /// Replace a validated package, clearing its old jobs and findings before queueing workspace hooks.
    pub fn set_plugin_package(&mut self, package: plugins::PreparedPackage) {
        let id = package.id().to_owned();
        self.plugins.events.remove_package(&id);
        self.plugins.background.remove_package(&id);
        if self
            .plugins
            .picker
            .as_ref()
            .is_some_and(|(owner, _)| owner == &id)
        {
            self.plugins.picker = None;
        }
        self.plugins
            .jobs
            .retain(|name, _| !plugins::belongs_to_package(name, &id));
        self.clear_plugin_diagnostics(Some(package.id()));
        self.plugins.registry.replace_package(package);
        self.queue_workspace_plugin_hooks(Some(&id));
    }

    /// Replace the live catalog and reset plugin work. Theme and language loaders
    /// use the resources selected at startup.
    pub fn set_plugins(&mut self, plugins: Plugins) {
        self.plugins.events.clear();
        self.plugins.background.clear();
        self.plugins.picker = None;
        self.plugins.jobs.clear();
        self.clear_plugin_diagnostics(None);
        self.plugins.registry.replace_with(plugins);
        self.queue_workspace_plugin_hooks(None);
    }

    /// Invalidate old workspace hook results and cancel their background jobs.
    /// Queue fresh hooks under the current workspace and trust policy.
    fn restart_workspace_plugin_hooks(&mut self) {
        self.plugins.events.reset_workspace();
        self.plugins.background.clear();
        self.plugins.picker = None;
        self.queue_workspace_plugin_hooks(None);
    }

    pub(crate) fn workspace_plugins_trusted(&self) -> bool {
        self.workspace_trust
            .query(
                self.workspace.root(),
                workspace::trust::TrustQuery::PluginProcess,
            )
            .is_trusted()
    }

    /// Refresh workspace hooks when the root or effective execution trust changes.
    /// Callers supply trust as it was before updating configuration or the workspace.
    pub(crate) fn update_plugin_workspace(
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

    /// Apply a saved trust decision to plugin work in the active workspace.
    pub(crate) fn plugin_workspace_trust_changed(&mut self, workspace: &Path, was_trusted: bool) {
        if self.workspace.root() == workspace && was_trusted != self.workspace_plugins_trusted() {
            self.restart_workspace_plugin_hooks();
        }
    }

    /// Whether the frontend must still wait for queued or running plugin callbacks.
    pub fn plugin_work_pending(&self) -> bool {
        self.plugins.registry.is_running() || !self.plugins.events.is_empty()
    }
}
