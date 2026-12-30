//! Keep a picker row bound to its original plugin registration and source.
use super::{language::document_context, tool::process_runner};
use crate::{DocumentId, Editor};
use anyhow::{ensure, Context, Result};
use event::{cancelable_future, TaskController, TaskHandle};
use plugins::{
    DebugTarget, ExecutionContext, ProviderInput, ProviderKind, ProviderOutput, ProviderRequest,
};
use std::path::PathBuf;
use workspace::trust::TrustQuery;

#[derive(Clone)]
pub struct DebugProvider {
    name: String,
    document: DocumentId,
    version: i32,
    path: Option<PathBuf>,
    cursor: u32,
    lifetime: TaskHandle,
}

impl Editor {
    /// Discovery is explicit and may run project tools, unlike automatic language queries.
    pub fn plugin_debug_providers(&mut self) -> Vec<DebugProvider> {
        let (view, doc) = crate::current_ref!(self);
        let workspace = doc.workspace_root().to_owned();
        if doc.is_binary()
            || !self
                .workspace_trust
                .query(&workspace, TrustQuery::PluginProcess)
                .is_trusted()
        {
            return vec![];
        }
        let document = doc.id();
        let version = doc.version();
        let path = doc.path().map(PathBuf::from);
        let cursor = doc
            .selection(view.id)
            .primary()
            .cursor(doc.text().slice(..)) as u32;
        let names = self
            .plugin_providers()
            .iter()
            .filter(|(_, p)| {
                p.kind == ProviderKind::DebugTargets
                    && Some(p.language.as_str()) == doc.language_name()
            })
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        names
            .into_iter()
            .map(|name| {
                let lifetime = self
                    .plugins
                    .jobs
                    .entry(name.clone())
                    .or_default()
                    .restart(&workspace, &self.workspace_trust);
                DebugProvider {
                    name,
                    document,
                    version,
                    path: path.clone(),
                    cursor,
                    lifetime,
                }
            })
            .collect()
    }
}

impl DebugProvider {
    pub fn package(&self) -> &str {
        self.name.split_once('.').unwrap().0
    }

    pub(crate) fn check(&self, editor: &Editor) -> Result<DocumentId> {
        let doc = editor
            .document(self.document)
            .context("Document is closed")?;
        ensure!(
            !self.lifetime.is_canceled()
                && doc.version() == self.version
                && doc.path() == self.path.as_deref()
                && editor
                    .plugin_providers()
                    .get(&self.name)
                    .is_some_and(|p| Some(p.language.as_str()) == doc.language_name())
                && editor
                    .workspace_trust
                    .query(doc.workspace_root(), TrustQuery::PluginProcess)
                    .is_trusted(),
            "Debug target expired. Reopen the launch picker."
        );
        Ok(self.document)
    }

    fn request(
        &self,
        editor: &Editor,
        input: ProviderInput,
    ) -> Result<(ProviderRequest, TaskController)> {
        let doc = editor.document(self.check(editor)?).unwrap();
        let workspace = doc.workspace_root().to_owned();
        let mut task = TaskController::new();
        let context = ExecutionContext {
            settings: editor.config().plugin_settings.get(self.package()).cloned(),
            document: Some(document_context(doc, doc.text())),
            workspace: workspace.to_str().map(str::to_owned),
            workspace_trusted: true,
            jobs: None,
            run_process: process_runner(
                doc.path().and_then(|p| p.parent()).map(PathBuf::from),
                workspace,
                editor.workspace_trust.clone(),
                task.restart(),
            ),
        };
        let request = editor
            .plugins
            .registry
            .request_provider(&self.name, context, input)
            .context("Debug provider unloaded")?;
        Ok((request, task))
    }

    pub fn discover(
        &self,
        editor: &Editor,
    ) -> impl Future<Output = Result<Vec<DebugTarget>>> + use<> {
        let request = self.request(editor, ProviderInput::DebugTargets(self.cursor));
        let lifetime = self.lifetime.clone();
        async move {
            let (request, _task) = request?;
            let result = cancelable_future(request.run(), &lifetime)
                .await
                .context("Discovery cancelled")??;
            let ProviderOutput::DebugTargets(items) = result else {
                anyhow::bail!("Expected debug targets")
            };
            Ok(items)
        }
    }

    pub fn resolve(
        &self,
        editor: &Editor,
        id: String,
    ) -> impl Future<Output = Result<serde_json::Value>> + use<> {
        let request = self.request(
            editor,
            ProviderInput::DebugLaunch {
                at: self.cursor,
                id,
            },
        );
        let lifetime = self.lifetime.clone();
        async move {
            let (request, _task) = request?;
            let result = cancelable_future(request.run(), &lifetime)
                .await
                .context("Launch cancelled")??;
            let ProviderOutput::Launch(args) = result else {
                anyhow::bail!("Expected launch arguments")
            };
            Ok(args)
        }
    }
}
