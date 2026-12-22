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
    statusline: BTreeMap<String, (PathBuf, String)>,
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

/// Registration names include a package prefix. No package means a full reload.
fn clear_registrations<T>(entries: &mut BTreeMap<String, T>, package: Option<&str>) {
    if let Some(id) = package {
        entries.retain(|name, _| !plugins::belongs_to_package(name, id));
    } else {
        entries.clear();
    }
}

impl crate::Document {
    /// Callers choose the text and selection. Formatters may receive a different
    /// snapshot, and only interactive commands have an active view.
    fn plugin_document(
        &self,
        text: &editor_core::Rope,
        selection: Option<editor_core::Selection>,
    ) -> plugins::DocumentContext {
        let path = self.path();
        plugins::DocumentContext {
            text: text.clone(),
            selection,
            mode: None,
            syntax: None,
            language: self.language_name().map(str::to_owned),
            file_name: path
                .and_then(|path| path.file_name()?.to_str())
                .map(str::to_owned),
            path: path.and_then(Path::to_str).map(str::to_owned),
            modified: self.is_modified(),
            binary: self.is_binary(),
        }
    }

    fn clear_plugin_content(&mut self, package: Option<&str>) {
        clear_registrations(&mut self.plugin_decorations, package);
        self.plugin_features.clear(package);
    }
}

impl State {
    fn invalidate(&mut self, package: Option<&str>) {
        self.events.clear(package);
        self.background.clear(package);
        clear_registrations(&mut self.jobs, package);

        // These are keyed by package ID, without the registration name.
        let keep = |owner: &str| package.is_some_and(|id| owner != id);
        self.statusline.retain(|owner, _| keep(owner));
        self.load_errors.retain(|owner, _| keep(owner));
        if self.picker.as_ref().is_some_and(|(owner, _)| !keep(owner)) {
            self.picker = None;
        }
    }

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

    /// A motion ends when its document, selection, view or plugin changes.
    pub fn plugin_motion_target(&mut self, name: &str) -> super::request::CommandTarget {
        let (_, doc) = current_ref!(self);
        let cancel = self
            .plugins
            .jobs
            .entry(name.to_owned())
            .or_default()
            .restart(doc.workspace_root(), &self.workspace_trust);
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

    /// Labels contributed by plugins in the displayed workspace, ordered by package.
    pub fn plugin_statusline<'a>(&'a self, workspace: &'a Path) -> impl Iterator<Item = &'a str> {
        self.plugins
            .statusline
            .values()
            .filter_map(move |(root, label)| (root == workspace).then_some(label.as_str()))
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

    fn invalidate_plugins(&mut self, package: Option<&str>) {
        self.plugins.invalidate(package);
        self.clear_plugin_diagnostics(package);
        for doc in self.documents_mut() {
            doc.clear_plugin_content(package);
        }
    }

    /// Replace a validated package, clearing its old jobs and findings before queueing workspace hooks.
    pub fn set_plugin_package(&mut self, package: plugins::PreparedPackage) {
        let id = package.id().to_owned();
        self.invalidate_plugins(Some(&id));
        self.plugins.registry.replace_package(package);
        self.queue_workspace_plugin_hooks(Some(&id));
        self.queue_open_documents(Some(&id));
    }

    /// Replace the live catalog and reset plugin work. Theme and language loaders
    /// use the resources selected at startup.
    pub fn set_plugins(&mut self, plugins: plugins::PreparedPlugins) {
        self.invalidate_plugins(None);
        self.plugins.registry.replace_with(plugins);
        self.queue_workspace_plugin_hooks(None);
        self.queue_open_documents(None);
    }

    /// Invalidate old workspace hook results and cancel their background jobs.
    /// Queue fresh hooks under the current workspace and trust policy.
    fn restart_workspace_plugin_hooks(&mut self, previous: Option<PathBuf>) {
        self.plugins.events.reset_workspace();
        self.plugins.background.clear(None);
        self.plugins.picker = None;
        self.plugins.statusline.clear();
        if let Some(previous) = previous {
            self.queue_workspace_event(plugins::PluginEvent::WorkspaceClose, None, Some(previous));
        }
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
        if previous.is_some() || was_trusted != self.workspace_plugins_trusted() {
            self.restart_workspace_plugin_hooks(previous);
        }
    }

    /// Apply a saved trust decision to plugin work in the active workspace.
    pub(crate) fn plugin_workspace_trust_changed(&mut self, workspace: &Path, was_trusted: bool) {
        self.plugins.refresh_trust(&self.workspace_trust);
        if self.workspace.root() == workspace && was_trusted != self.workspace_plugins_trusted() {
            self.restart_workspace_plugin_hooks(None);
        }
    }

    /// Whether the frontend must still wait for queued or running plugin callbacks.
    pub fn plugin_work_pending(&self) -> bool {
        std::sync::Arc::strong_count(&self.plugins.provider_tasks) > 1
            || self.plugins.registry.is_running()
            || !self.plugins.events.is_empty()
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn command_and_formatter_share_metadata_but_use_distinct_inputs() -> anyhow::Result<()> {
        let (mut editor, root) = crate::editor::tests::editor("#[|a]#");
        editor.syn_loader.store(std::sync::Arc::new(
            ::language::loader::default_lang_loader(loader::syntax::Resources::default()),
        ));
        let path = root.path().join("note.md");
        std::fs::write(&path, "original\n")?;
        editor.open(&path, crate::editor::Action::Replace)?;
        editor.insert_char('x')?;

        let package = root.path().join("demo");
        std::fs::create_dir(&package)?;
        std::fs::write(package.join("plugin.toml"), "manifest-version = 1")?;
        std::fs::write(
            package.join("plugin.wasm"),
            include_bytes!("../../../../plugins/tests/fixtures/interactions.wasm"),
        )?;
        editor.set_plugin_package(
            editor
                .plugin_package_loader()?
                .installed(root.path(), "demo")?,
        );

        let command = editor.prepare_plugin_command("demo.test".into(), vec![])?;
        let (view, doc) = crate::current_ref!(editor);
        let input = command.document.as_ref().unwrap();
        assert_eq!(&input.text, doc.text());
        assert_eq!(input.selection.as_ref(), Some(doc.selection(view.id)));
        assert!(input.mode.is_some());

        let text = editor_core::Rope::from("formatter input\n");
        let provider = doc.plugin_document(&text, None);
        assert!(provider.selection.is_none());
        assert!(provider.mode.is_none());
        for context in [input, &provider] {
            assert_eq!(context.path.as_deref(), doc.path().unwrap().to_str());
            assert_eq!(context.file_name.as_deref(), Some("note.md"));
            assert_eq!(context.language.as_deref(), Some("markdown"));
            assert!(context.modified);
        }
        let formatter = editor.plugin_formatter(doc, text).unwrap();

        // The modified file must still prevent the command from starting a tool.
        let error = editor
            .finish_plugin_command(command.run().await)
            .err()
            .expect("unsaved file");
        assert!(error.to_string().contains("save changes"), "{error:#}");

        let formatted = formatter.run().await?;
        assert!(
            matches!(formatted, plugins::ProviderOutput::Formatted(text) if text == "FORMATTER INPUT\n")
        );
        Ok(())
    }

    #[tokio::test]
    async fn explicit_trust_changes_clear_workspace_labels() {
        let (mut editor, _root) = crate::editor::tests::editor("#[|a]#");
        let workspace = editor.workspace.root().to_owned();
        editor
            .plugins
            .statusline
            .insert("tests".into(), (workspace.clone(), "passed".into()));
        let trusted = editor.workspace_plugins_trusted();
        editor.plugin_workspace_trust_changed(&workspace, trusted);
        assert_eq!(editor.plugin_statusline(&workspace).next(), Some("passed"));
        editor.plugin_workspace_trust_changed(&workspace, !trusted);
        assert_eq!(editor.plugin_statusline(&workspace).next(), None);
    }
}
