//! Manage plugin lifetimes and apply plugin results to the editor.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::Result;
use workspace::trust::{TrustQuery, WorkspaceTrust};

use crate::Editor;
use plugins::{Commands, Hooks, Plugins};

mod background;
mod decorations;
pub(crate) use decorations::Decorations;
mod development;
mod diagnostics;
mod events;
mod invocation;
mod language;
pub(crate) use language::Languages;
mod picker;
mod tool;

pub(crate) use events::{register_hooks, Changes};
pub use invocation::{FinishedPlugin, PluginOutcome, PluginTask};
pub use picker::PluginPicker;

/// Active registrations for one installed plugin.
pub struct PluginDetails<'a> {
    pub commands: Vec<(&'a str, &'a str)>,
    pub providers: Vec<&'a plugins::Provider>,
    pub hooks: Vec<&'a str>,
    pub load_error: Option<&'a str>,
}

/// One editor owns the catalog and all work derived from it.
#[derive(Default)]
pub(crate) struct State {
    registry: Plugins,
    provider_tasks: std::sync::Arc<()>,
    load_errors: BTreeMap<String, String>,
    events: events::PendingEvents,
    background: background::BackgroundJobs,
    jobs: BTreeMap<String, Job>,
    picker: Option<(String, Job)>,
}

/// A document or picker can belong to a different workspace than the editor.
#[derive(Default)]
struct Job {
    workspace: PathBuf,
    trusted: bool,
    controller: event::TaskController,
}

impl Job {
    fn restart(&mut self, workspace: &Path, trust: &WorkspaceTrust) -> event::TaskHandle {
        workspace.clone_into(&mut self.workspace);
        self.trusted = trust
            .query(workspace, TrustQuery::PluginProcess)
            .is_trusted();
        self.controller.restart()
    }

    fn refresh_trust(&mut self, trust: &WorkspaceTrust) {
        let trusted = trust
            .query(&self.workspace, TrustQuery::PluginProcess)
            .is_trusted();
        if self.trusted && !trusted {
            self.controller.cancel();
        }
        self.trusted = trusted;
    }
}

impl State {
    fn refresh_trust(&mut self, trust: &WorkspaceTrust) {
        for job in self.jobs.values_mut() {
            job.refresh_trust(trust);
        }
        if let Some((_, job)) = &mut self.picker {
            job.refresh_trust(trust);
        }
    }
}

impl Editor {
    /// The live command catalog used by frontends for discovery and completion.
    pub fn plugin_commands(&self) -> &Commands {
        self.plugins.registry.commands()
    }

    fn plugin_hooks(&self) -> &Hooks {
        self.plugins.registry.hooks()
    }

    /// Report active registrations even when the last reload failed.
    pub fn plugin_details(&self, id: &str) -> PluginDetails<'_> {
        PluginDetails {
            commands: self
                .plugin_commands()
                .iter()
                .filter(|(name, _)| plugins::belongs_to_package(name, id))
                .map(|(name, command)| (name.as_str(), command.description.as_str()))
                .collect(),
            providers: self
                .plugin_providers()
                .iter()
                .filter(|(name, _)| plugins::belongs_to_package(name, id))
                .map(|(_, provider)| provider.as_ref())
                .collect(),
            hooks: self
                .plugin_hooks()
                .keys()
                .filter(|name| plugins::belongs_to_package(name, id))
                .map(String::as_str)
                .collect(),
            load_error: self.plugins.load_errors.get(id).map(String::as_str),
        }
    }

    pub fn report_plugin_load_error(&mut self, error: anyhow::Error) {
        let message = format!("{error:#}");
        if let Some(component) = error.downcast_ref::<plugins::InstalledComponent>() {
            self.plugins
                .load_errors
                .insert(component.id().to_owned(), message.clone());
        }
        log::warn!("Plugins: {message}");
        self.set_error(|| format!("Plugins: {message}"));
    }

    /// Get a loader that can prepare packages off the editor thread before replacement.
    pub fn plugin_package_loader(&self) -> Result<plugins::PackageLoader> {
        self.plugins.registry.package_loader()
    }

    /// Publish each component as soon as its setup finishes. A broken plugin
    /// should not prevent the next one from loading.
    pub fn load_startup_plugins(
        &mut self,
        components: Vec<plugins::InstalledComponent>,
    ) -> Result<()> {
        if components.is_empty() {
            return Ok(());
        }
        let loader = self.plugin_package_loader()?;
        let callbacks = self.callback_sender().clone();
        tokio::spawn(async move {
            for component in components {
                let result = loader.load(component).await;
                callbacks
                    .send(move |editor| match result {
                        Ok(package) => {
                            let id = package.id().to_owned();
                            editor.plugins.load_errors.remove(&id);
                            editor.plugins.registry.replace_package(package);
                            editor.queue_workspace_plugin_hooks(Some(&id));
                            editor.queue_open_documents(Some(&id));
                        }
                        Err(error) => editor.report_plugin_load_error(error),
                    })
                    .await;
            }
        });
        Ok(())
    }

    /// Replace a validated package, clearing its old jobs and findings before queueing workspace hooks.
    pub fn set_plugin_package(&mut self, package: plugins::PreparedPackage) {
        let id = package.id().to_owned();
        self.plugins.load_errors.remove(&id);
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
        for doc in self.documents_mut() {
            doc.plugin_decorations
                .retain(|name, _| !plugins::belongs_to_package(name, &id));
            doc.plugin_features.remove(&id);
        }
        self.plugins.registry.replace_package(package);
        self.queue_workspace_plugin_hooks(Some(&id));
        self.queue_open_documents(Some(&id));
    }

    /// Replace the live catalog and reset plugin work. Theme and language loaders
    /// use the resources selected at startup.
    pub fn set_plugins(&mut self, plugins: plugins::PreparedPlugins) {
        self.plugins.load_errors.clear();
        self.plugins.events.clear();
        self.plugins.background.clear();
        self.plugins.picker = None;
        self.plugins.jobs.clear();
        self.clear_plugin_diagnostics(None);
        for doc in self.documents_mut() {
            doc.plugin_decorations.clear();
            doc.plugin_features.clear();
        }
        self.plugins.registry.replace_with(plugins);
        self.queue_workspace_plugin_hooks(None);
        self.queue_open_documents(None);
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
        let previous = (self.workspace.root() != workspace.root())
            .then(|| self.workspace.root().to_path_buf());
        self.workspace = workspace;
        self.plugins.refresh_trust(&self.workspace_trust);
        if let Some(previous) = previous {
            self.plugins.events.reset_workspace();
            self.plugins.background.clear();
            self.plugins.picker = None;
            self.queue_workspace_event(plugins::PluginEvent::WorkspaceClose, None, Some(previous));
            self.queue_workspace_plugin_hooks(None);
        } else if was_trusted != self.workspace_plugins_trusted() {
            self.restart_workspace_plugin_hooks();
        }
    }

    /// Apply a saved trust decision to plugin work in the active workspace.
    pub(crate) fn plugin_workspace_trust_changed(&mut self, workspace: &Path, was_trusted: bool) {
        self.plugins.refresh_trust(&self.workspace_trust);
        if self.workspace.root() == workspace && was_trusted != self.workspace_plugins_trusted() {
            self.restart_workspace_plugin_hooks();
        }
    }

    /// Whether the frontend must still wait for queued or running plugin callbacks.
    pub fn plugin_work_pending(&self) -> bool {
        std::sync::Arc::strong_count(&self.plugins.provider_tasks) > 1
            || self.plugins.registry.is_running()
            || !self.plugins.events.is_empty()
    }
}
