//! Bind picker callbacks to the workspace and lifetime captured when they open.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use event::{cancelable_future, TaskController, TaskHandle};
use plugins::{ExecutionContext, PickerAction, PickerRow, PickerSession};
use workspace::trust::{TrustQuery, WorkspaceTrust};

use super::tool::process_runner;
use crate::Editor;

/// A plugin search and selection session shared by the picker frontend.
#[derive(Clone)]
pub struct PluginPicker {
    command: String,
    session: PickerSession,
    command: String,
    settings: Option<std::sync::Arc<str>>,
    workspace: PathBuf,
    trust: WorkspaceTrust,
    lifetime: TaskHandle,
}

impl Editor {
    /// Argument completion uses a worker with no document or external tool access.
    pub fn plugin_argument_suggestions(
        &self,
        command: &str,
        argument: &str,
        input: &str,
    ) -> Option<impl FnOnce() -> Result<Vec<String>> + Send + use<>> {
        let (package, _) = command.split_once('.')?;
        let context = ExecutionContext {
            document: None,
            jobs: None,
            workspace: self.workspace.root().to_str().map(str::to_owned),
            settings: self.config().plugin_settings.get(package).cloned(),
            workspace_trusted: false,
            run_process: Box::new(|_, _, _| {
                anyhow::bail!("argument suggestions cannot run external tools")
            }),
        };
        self.plugins
            .registry
            .argument_suggestions(command, argument, input, context)
    }

    /// Remember which view is displayed so reloading a hidden plugin cannot close another view.
    pub fn set_active_plugin_sidebar(&mut self, name: Option<&str>) {
        self.plugins.active_sidebar = name.map(str::to_owned);
    }

    pub fn close_plugin_sidebar(&mut self) {
        if let Some(name) = self.plugins.active_sidebar.take() {
            self.plugins.sidebars.remove(&name);
            self.sidebar_open = false;
            self.redraw().request();
        }
    }

    pub(super) fn clear_plugin_sidebars(&mut self, package: Option<&str>) {
        let affected = |name: &str| package.is_none_or(|id| plugins::belongs_to_package(name, id));
        if self.plugins.active_sidebar.as_deref().is_some_and(affected) {
            self.close_plugin_sidebar();
        }
        self.plugins.sidebars.retain(|name, _| !affected(name));
    }

    /// The qualified command is a stable view name even when the displayed title changes.
    pub(super) fn start_plugin_picker(
        &mut self,
        command: String,
        session: PickerSession,
        workspace: PathBuf,
    ) -> PluginPicker {
        let settings = self
            .config()
            .plugin_settings
            .get(session.package_id())
            .cloned();
        let controller = if session.is_sidebar() {
            self.plugins.sidebars.entry(command.clone()).or_default()
        } else {
            let (_, controller) = self
                .plugins
                .picker
                .insert((session.package_id().to_owned(), super::Job::default()));
            controller
        };
        let lifetime = controller.restart(&workspace, &self.workspace_trust);
        PluginPicker {
            command,
            session,
            command,
            settings,
            workspace,
            trust: self.workspace_trust.clone(),
            lifetime,
        }
    }
}

impl PluginPicker {
    pub fn sidebar_name(&self) -> Option<&str> {
        self.session.is_sidebar().then_some(&self.command)
    }

    /// Pending row actions belong to the view the user selected them in.
    pub fn is_current(&self, editor: &Editor) -> bool {
        self.is_active()
            && self.sidebar_name().is_none_or(|name| {
                editor.sidebar_open && editor.plugins.active_sidebar.as_deref() == Some(name)
            })
    }

    pub fn response_command(&self, editor: &Editor) -> Option<&str> {
        (self.is_active() && crate::current_ref!(editor).1.workspace_root() == self.workspace)
            .then_some(&self.command)
    }

    pub fn callbacks(&self) -> &plugins::PickerCallbacks {
        self.session.callbacks()
    }

    pub fn title(&self) -> &str {
        self.session.title()
    }

    pub fn columns(&self) -> &[String] {
        self.session.columns()
    }
    pub fn preview_mode(&self) -> Option<&plugins::PreviewMode> {
        self.session.preview_mode()
    }

    pub fn preview(&self) -> bool {
        self.session.preview()
    }
    pub fn items(&self) -> Option<Vec<PickerRow>> {
        self.session.items()
    }

    /// Check the session's lifetime before applying an asynchronous result.
    pub fn is_active(&self) -> bool {
        !self.lifetime.is_canceled()
    }

    /// Dropping the selected row's request also stops any tool it started.
    pub async fn load_preview(&self, id: String) -> Result<String> {
        let mut request = TaskController::new();
        let lookup = self
            .session
            .load_preview(id, self.context(request.restart()));
        cancelable_future(lookup, &self.lifetime)
            .await
            .context("plugin picker is closed")?
    }

    /// Run a query. Dropping this request cancels any tool it started.
    pub async fn search(&self, query: String, page: u32) -> Result<(Vec<PickerRow>, bool)> {
        let mut request = TaskController::new();
        let lookup = self
            .session
            .search(query, page, self.context(request.restart()));
        cancelable_future(lookup, &self.lifetime)
            .await
            .context("plugin picker is closed")?
    }

    /// Ask the plugin what to do with the selected row's ID.
    pub async fn accept(&self, id: String) -> Result<Option<PickerAction>> {
        let mut request = TaskController::new();
        let selection = self.session.accept(id, self.context(request.restart()));
        let action = cancelable_future(selection, &self.lifetime)
            .await
            .context("plugin picker is closed")??;
        self.resolve(action).await
    }

    /// Check file targets for secondary actions and quicklist exports too.
    pub async fn resolve(&self, mut action: Option<PickerAction>) -> Result<Option<PickerAction>> {
        anyhow::ensure!(self.is_active(), "plugin picker is closed");
        if let Some(PickerAction::OpenFile(target)) = &mut action {
            let root = tokio::fs::canonicalize(&self.workspace).await?;
            let path = tokio::fs::canonicalize(root.join(&target.path)).await?;
            anyhow::ensure!(
                path.starts_with(&root) && tokio::fs::metadata(&path).await?.is_file(),
                "expected a file in the current workspace"
            );
            target.path = path
                .into_os_string()
                .into_string()
                .map_err(|_| anyhow::anyhow!("file path is not UTF-8"))?;
        }
        Ok(action)
    }

    fn context(&self, cancel: TaskHandle) -> ExecutionContext {
        ExecutionContext {
            settings: self.settings.clone(),
            document: None,
            workspace: self.workspace.to_str().map(str::to_owned),
            workspace_trusted: self
                .trust
                .query(&self.workspace, TrustQuery::PluginProcess)
                .is_trusted(),
            jobs: None,
            run_process: process_runner(
                Some(self.workspace.clone()),
                self.workspace.clone(),
                self.trust.clone(),
                cancel,
            ),
        }
    }
}
