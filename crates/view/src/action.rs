use std::{
    borrow::Cow,
    collections::HashSet,
    fmt,
    future::Future,
    sync::{Arc, Weak},
};

use editor_core::Uri;
use language_config::LanguageServerFeature;
use lsp_client::{
    lsp::{self, CodeActionKind, CodeActionOrCommand, CodeActionTriggerKind},
    util::range_to_lsp_range,
    LanguageServerId,
};

use crate::features::diagnostics::diagnostic_to_lsp_diagnostic;
use crate::{Document, DocumentId, Editor};

/// A titled action against the editor, shown in the code action menu.
///
/// LSP code actions are converted into `Action`s, but the type is provider-agnostic: internal
/// features (for example the spell checker) produce `Action`s the same way, so they appear in the
/// same menu without the menu knowing where they came from.
pub struct Action {
    title: Cow<'static, str>,
    tooltip: Option<String>,
    llm_generated: bool,
    /// Sort key; higher priority actions are shown first. See `lsp_code_action_priority`.
    pub priority: u8,
    action: ActionHandler,
}

type ActionHandler = Box<dyn Fn(&mut Editor) -> Option<String> + Send + Sync>;

impl fmt::Debug for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Action")
            .field("title", &self.title)
            .field("priority", &self.priority)
            .finish_non_exhaustive()
    }
}

impl Action {
    pub fn new<T: Into<Cow<'static, str>>, F: Fn(&mut Editor) + Send + Sync + 'static>(
        title: T,
        priority: u8,
        action: F,
    ) -> Self {
        Self {
            title: title.into(),
            tooltip: None,
            llm_generated: false,
            priority,
            action: Box::new(move |editor| {
                action(editor);
                None
            }),
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn tooltip(&self) -> Option<&str> {
        self.tooltip.as_deref()
    }

    pub fn is_llm_generated(&self) -> bool {
        self.llm_generated
    }

    fn with_lsp_details(mut self, tooltip: Option<String>, llm_generated: bool) -> Self {
        self.tooltip = tooltip;
        self.llm_generated = llm_generated;
        self
    }

    pub(crate) fn plugin(
        title: String,
        name: String,
        command: Arc<plugins::Command>,
        target: Arc<crate::features::request::SelectionRequest>,
    ) -> Self {
        Self {
            title: title.into(),
            tooltip: Some(name.clone()),
            llm_generated: false,
            priority: 0,
            action: Box::new(move |editor| {
                let current = target
                    .get(editor)
                    .is_some_and(|(view, _)| editor.tree.focus() == view.id)
                    && editor
                        .plugin_commands()
                        .get(&name)
                        .is_some_and(|live| Arc::ptr_eq(live, &command))
                    && editor.plugin_command_available(&command);
                current.then(|| name.clone())
            }),
        }
    }

    /// Apply an editor action or return a command for the frontend to dispatch.
    pub fn execute(&self, editor: &mut Editor) -> Option<String> {
        (self.action)(editor)
    }

    /// Resolve all occurrences against the same snapshot before applying any edits.
    pub(crate) fn lsp_batch(
        context: LspActionContext,
        server_id: LanguageServerId,
        actions: Vec<lsp::CodeAction>,
    ) -> Self {
        if actions.len() == 1 {
            return Self::lsp(
                context,
                server_id,
                CodeActionOrCommand::CodeAction(actions.into_iter().next().unwrap()),
            );
        }
        let title = actions[0].title.clone();
        let llm_generated = actions.iter().any(is_llm_generated);
        let priority = actions
            .iter()
            .map(|a| lsp_code_action_priority(&CodeActionOrCommand::CodeAction(a.clone())))
            .max()
            .unwrap();
        Self::new(title, priority, move |editor| {
            if !context.is_current(editor, server_id) {
                editor.set_error(|| "Code action is no longer current");
                return;
            }
            let server = editor.language_server_by_id(server_id).unwrap();
            let requests: Vec<_> = actions
                .iter()
                .map(|action| {
                    let resolve = (action.edit.is_none() || action.command.is_none())
                        .then(|| server.resolve_code_action(action))
                        .flatten();
                    let action = action.clone();
                    async move {
                        match resolve {
                            Some(resolve) => resolve.await,
                            None => Ok(action),
                        }
                    }
                })
                .collect();
            let callbacks = editor.handlers.callbacks.clone();
            let context = context.clone();
            tokio::spawn(async move {
                let result = futures_util::future::try_join_all(requests).await;
                callbacks.send(move |editor| {
                    if !context.is_current(editor, server_id) {
                        editor.set_error(|| "Code action is no longer current");
                        return;
                    }
                    let result = result.map_err(anyhow::Error::from).and_then(|actions| {
                        let mut edits = Vec::new();
                        for action in actions {
                            anyhow::ensure!(action.disabled.is_none(), "Code action is no longer available");
                            anyhow::ensure!(action.command.is_none(), "Command-based code actions cannot be applied across selections");
                            if let Some(edit) = action.edit {
                                edits.push(edit);
                            }
                        }
                        Ok(edits)
                    });
                    match result {
                        Ok(edits) => editor.request_code_action_edits(server_id, edits, Some(context), |editor, result| {
                            if let Err(error) = result { editor.set_error(|| format!("Failed to apply code actions: {error}")); }
                        }),
                        Err(error) => editor.set_error(|| format!("Failed to apply code actions: {error}")),
                    }
                }).await;
            });
        })
        .with_lsp_details(None, llm_generated)
    }

    /// Builds an action bound to the document snapshot used to request it.
    pub fn lsp(
        context: LspActionContext,
        server_id: LanguageServerId,
        action: lsp::CodeActionOrCommand,
    ) -> Self {
        let title = match &action {
            lsp::CodeActionOrCommand::CodeAction(action) => action.title.clone(),
            lsp::CodeActionOrCommand::Command(command) => command.title.clone(),
        };
        let priority = lsp_code_action_priority(&action);
        let (tooltip, llm_generated) = match &action {
            CodeActionOrCommand::Command(command) => (command.tooltip.clone(), false),
            CodeActionOrCommand::CodeAction(action) => (
                action
                    .command
                    .as_ref()
                    .and_then(|command| command.tooltip.clone()),
                is_llm_generated(action),
            ),
        };

        Self::new(title, priority, move |editor| {
            if !context.is_current(editor, server_id) {
                editor.set_error(|| "Code action is no longer current");
                return;
            }
            let server = editor.language_server_by_id(server_id).unwrap();
            match &action {
                lsp::CodeActionOrCommand::Command(command) => {
                    editor.execute_lsp_command(command.clone(), server_id);
                }
                lsp::CodeActionOrCommand::CodeAction(action) => {
                    if action.disabled.is_some() {
                        return;
                    }
                    // Resolve only when supported and a lazily supplied field is missing.
                    let resolve = (action.edit.is_none() || action.command.is_none())
                        .then(|| server.resolve_code_action(action))
                        .flatten();
                    if let Some(resolve) = resolve {
                        let callbacks = editor.handlers.callbacks.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            let result = resolve.await;
                            callbacks
                                .send(move |editor| {
                                    // The reply may have waited in the frontend queue while the
                                    // document changed, closed, or detached from this server.
                                    if !context.is_current(editor, server_id) {
                                        editor.set_error(|| "Code action is no longer current");
                                        return;
                                    }
                                    match result {
                                        Ok(action) => {
                                            apply_lsp_action(editor, server_id, &action, context)
                                        }
                                        Err(err) => editor.set_error(|| {
                                            format!("Failed to resolve code action: {err}")
                                        }),
                                    }
                                })
                                .await;
                        });
                    } else {
                        apply_lsp_action(editor, server_id, action, context.clone());
                    }
                }
            }
        })
        .with_lsp_details(tooltip, llm_generated)
    }
}

fn is_llm_generated(action: &lsp::CodeAction) -> bool {
    action
        .tags
        .as_ref()
        .is_some_and(|tags| tags.contains(&lsp::CodeActionTag::LLM_GENERATED))
}

/// The originating document snapshot, captured before requesting LSP code actions.
///
/// Focus may move while an action resolves; document identity and version must not.
/// Clones share the immutable snapshot across menu items, save stages, and queued callbacks.
#[derive(Clone, Debug)]
pub struct LspActionContext(Arc<LspActionSnapshot>);

#[derive(Debug)]
struct LspActionSnapshot {
    doc: DocumentId,
    buffer: buffer::Snapshot,
    uri: Option<Uri>,
    language: Option<String>,
    servers: Vec<Weak<lsp_client::Client>>,
}

impl LspActionContext {
    pub fn new(doc: &Document) -> Self {
        Self(Arc::new(LspActionSnapshot {
            doc: doc.id(),
            buffer: doc.snapshot(),
            uri: doc.uri(),
            language: doc
                .language_config()
                .map(|language| language.language_id.clone()),
            servers: doc
                .language_servers
                .values()
                .map(|attachment| Arc::downgrade(&attachment.client))
                .collect(),
        }))
    }

    pub(crate) fn is_current(&self, editor: &Editor, server_id: LanguageServerId) -> bool {
        // IDs are editor-local. Retain instance identity without keeping a
        // disconnected server alive merely because its action menu is open.
        let snapshot = &self.0;
        snapshot
            .servers
            .iter()
            .filter_map(Weak::upgrade)
            .any(|server| {
                server.id() == server_id
                    && editor
                        .language_server_by_id(server_id)
                        .is_some_and(|current| std::ptr::eq(current, server.as_ref()))
            })
            && editor.document(snapshot.doc).is_some_and(|doc| {
                snapshot.buffer.is_current(&doc.buffer)
                    && doc.path() == snapshot.uri.as_ref().and_then(Uri::as_path)
                    && snapshot.language.as_deref()
                        == doc
                            .language_config()
                            .map(|language| language.language_id.as_str())
                    && doc.supports_language_server(server_id)
            })
    }
}

fn apply_lsp_action(
    editor: &mut Editor,
    server_id: LanguageServerId,
    action: &lsp::CodeAction,
    context: LspActionContext,
) {
    if action.disabled.is_some() {
        return;
    }
    if let Some(edit) = &action.edit {
        let command = action.command.clone();
        editor.request_workspace_edit(
            server_id,
            edit.clone(),
            Some(context),
            move |editor, result| match result {
                Ok(true) => {
                    if let Some(command) = command {
                        editor.execute_lsp_command(command, server_id);
                    }
                }
                Ok(false) => (),
                Err(error) => editor.set_error(|| format!("Failed to apply code action: {error}")),
            },
        );
        return;
    }
    // Commands may depend on the edit, so never execute one after an edit failure.
    if let Some(command) = &action.command {
        editor.execute_lsp_command(command.clone(), server_id);
    }
}

/// Computes the sort priority for an LSP code action; higher is shown first.
///
/// This roughly matches VSCode's ordering: code actions are sorted first by the category declared
/// on the `kind` field, then by whether they fix a diagnostic, then by whether they are marked
/// preferred. See <https://github.com/microsoft/vscode/blob/eaec601dd69aeb4abb63b9601a6f44308c8d8c6e/src/vs/editor/contrib/codeAction/browser/codeActionWidget.ts>.
fn lsp_code_action_priority(action: &lsp::CodeActionOrCommand) -> u8 {
    // The `kind` field is open ended in the LSP spec, but in practice a closed set of common values
    // (mostly suggested by the spec) is used. VSCode shows these as menu headers; we don't, but we
    // sort by them the same way.
    let category = if let lsp::CodeActionOrCommand::CodeAction(lsp::CodeAction {
        kind: Some(kind),
        ..
    }) = action
    {
        let mut components = kind.as_str().split('.');
        match components.next() {
            Some("quickfix") => 7,
            Some("refactor") => match components.next() {
                Some("extract") => 6,
                Some("inline") => 5,
                Some("rewrite") => 4,
                Some("move") => 3,
                Some("surround") => 2,
                _ => 1,
            },
            Some("source") => 1,
            _ => 0,
        }
    } else {
        0
    };
    let fixes_diagnostic = matches!(
        action,
        lsp::CodeActionOrCommand::CodeAction(lsp::CodeAction {
            diagnostics: Some(diagnostics),
            ..
        }) if !diagnostics.is_empty()
    );
    let is_preferred = matches!(
        action,
        lsp::CodeActionOrCommand::CodeAction(lsp::CodeAction {
            is_preferred: Some(true),
            ..
        })
    );

    // Weight the criteria so their scores can't overlap: two actions in the same category sort
    // closer than actions in different categories, with `fixes_diagnostic` and `is_preferred`
    // breaking ties.
    let mut priority = category * 4;
    if fixes_diagnostic {
        priority += 2;
    }
    if is_preferred {
        priority += 1;
    }
    priority
}

/// Request code actions for a character range from each distinct supporting server.
/// Used by automatic hints, interactive actions, and actions on save.
// Extracting this to a type alias would require boxing this future
#[allow(clippy::type_complexity)]
pub fn code_actions_for_range(
    doc: &Document,
    range: editor_core::Range,
    only: Option<Vec<CodeActionKind>>,
    trigger_kind: CodeActionTriggerKind,
) -> Vec<(
    impl Future<Output = Result<Option<Vec<CodeActionOrCommand>>, lsp_client::Error>> + use<>,
    LanguageServerId,
)> {
    code_actions_for_range_filtered(doc, range, only, trigger_kind, None)
}

/// Select live providers before constructing requests: the client sends them immediately.
#[allow(clippy::type_complexity)]
pub(crate) fn code_actions_for_range_filtered(
    doc: &Document,
    range: editor_core::Range,
    only: Option<Vec<CodeActionKind>>,
    trigger_kind: CodeActionTriggerKind,
    servers: Option<&HashSet<LanguageServerId>>,
) -> Vec<(
    impl Future<Output = Result<Option<Vec<CodeActionOrCommand>>, lsp_client::Error>> + use<>,
    LanguageServerId,
)> {
    doc.language_servers_with_feature(LanguageServerFeature::CodeAction)
        .filter(|ls| servers.is_none_or(|servers| servers.contains(&ls.id())))
        // TODO this should probably already been filtered in something like "language_servers_with_feature"
        .filter_map(|language_server| {
            let offset_encoding = language_server.offset_encoding();
            let language_server_id = language_server.id();
            let lsp_range = range_to_lsp_range(doc.text(), range, offset_encoding);
            // Filter and convert overlapping diagnostics
            let code_action_context = lsp::CodeActionContext {
                diagnostics: doc
                    .diagnostics()
                    .iter()
                    .filter(|&diag| {
                        range.overlaps(&editor_core::Range::new(diag.range.start, diag.range.end))
                    })
                    .map(|diag| diagnostic_to_lsp_diagnostic(doc.text(), diag, offset_encoding))
                    .collect(),
                only: only.clone(),
                trigger_kind: Some(trigger_kind),
            };
            let code_action_request =
                language_server.code_actions(doc.identifier(), lsp_range, code_action_context)?;
            Some((code_action_request, language_server_id))
        })
        .collect::<Vec<_>>()
}
