use std::path::PathBuf;

use anyhow::{Context as _, Result};
use event::{cancelable_future, TaskController, TaskHandle};
use plugins::{ExecutionContext, PickerAction, PickerItem, PickerSession, ToolContext};
use workspace::trust::{TrustQuery, WorkspaceTrust};

use super::tool::picker_process_runner;
use crate::Editor;

#[derive(Clone)]
pub struct PluginPicker {
    session: PickerSession,
    workspace: PathBuf,
    trust: WorkspaceTrust,
    lifetime: TaskHandle,
}

impl Editor {
    pub(super) fn start_plugin_picker(
        &mut self,
        session: PickerSession,
        workspace: PathBuf,
    ) -> PluginPicker {
        PluginPicker {
            session,
            workspace,
            trust: self.workspace_trust.clone(),
            lifetime: self.plugin_tools.picker.restart(),
        }
    }
}

impl PluginPicker {
    pub fn title(&self) -> &str {
        self.session.title()
    }

    pub fn is_active(&self) -> bool {
        !self.lifetime.is_canceled()
    }

    pub async fn search(&self, query: String) -> Result<Vec<PickerItem>> {
        let mut request = TaskController::new();
        let lookup = self.session.search(query, self.context(request.restart()));
        cancelable_future(lookup, &self.lifetime)
            .await
            .context("plugin picker is closed")?
    }

    pub async fn accept(&self, id: String) -> Result<Option<PickerAction>> {
        let mut request = TaskController::new();
        let selection = self.session.accept(id, self.context(request.restart()));
        cancelable_future(selection, &self.lifetime)
            .await
            .context("plugin picker is closed")?
    }

    fn context(&self, cancel: TaskHandle) -> ExecutionContext {
        ExecutionContext {
            document: None,
            workspace: self.workspace.to_str().map(str::to_owned),
            workspace_trusted: self
                .trust
                .query(&self.workspace, TrustQuery::PluginProcess)
                .is_trusted(),
            tools: ToolContext {
                find_runnable: Box::new(|_, _| None),
                run_process: picker_process_runner(
                    self.workspace.clone(),
                    self.trust.clone(),
                    cancel,
                ),
            },
        }
    }
}
