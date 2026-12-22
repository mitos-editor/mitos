//! The code-actions, formatting, pre-save hooks, and write pipeline for one accepted save.

use std::{collections::VecDeque, future::Future};

use editor_core::Transaction;
use futures_util::{future::BoxFuture, stream::FuturesUnordered, FutureExt, StreamExt};
use lsp_client::{
    lsp::{CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionTriggerKind, WorkspaceEdit},
    LanguageServerId, OffsetEncoding,
};

use super::{pre_save, PreparedSave};
use crate::{
    action::{code_actions_for_range, LspActionContext},
    activity::ActivityGuard,
    document::FormatterError,
    features::formatting::FormatSnapshot,
    Editor,
};

/// The result of advancing an accepted save on the editor mutation path.
#[must_use = "pending save tasks must be driven to completion"]
pub enum SaveProgress {
    /// Poll this stage and apply its update before advancing further.
    Pending(SaveTask),
    /// The write is queued; the normal document-saved event reports its result.
    Queued,
    /// The document closed before its write could be submitted.
    DocumentClosed,
}

/// One asynchronous stage of a save. Dropping it abandons the pending save.
/// Editor::submit_save retains these tasks, including during shutdown; explicit
/// stage-by-stage consumers must retain and drive them themselves.
#[must_use = "save tasks must be driven to completion"]
pub struct SaveTask(BoxFuture<'static, Result<SaveUpdate, SaveError>>);

/// A failed save stage. Formatting failures remain nonfatal and still write;
/// requesting code actions, applying edits, or submitting a write can fail it.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("Save cancelled")]
    Canceled,
    #[error("{0}")]
    CodeActions(#[source] lsp_client::Error),
    #[error("{0}")]
    Write(#[source] anyhow::Error),
    #[error("{0}")]
    Edit(#[from] crate::editing::EditError),
}

impl SaveTask {
    pub async fn run(self) -> Result<SaveUpdate, SaveError> {
        self.0.await
    }
}

/// A completed stage. Apply it to the originating editor to validate its snapshot
/// and continue the operation against the latest document state.
#[must_use = "save updates must be applied to the owning editor"]
pub struct SaveUpdate {
    operation: SaveOperation,
    stage: CompletedStage,
}

struct SaveOperation {
    request: PreparedSave,
    kinds: VecDeque<CodeActionKind>,
    pre_save: Option<Box<pre_save::PreSave>>,
    activity: Option<ActivityGuard>,
}

enum CompletedStage {
    Write,
    Actions {
        context: LspActionContext,
        server: LanguageServerId,
        kind: CodeActionKind,
        actions: Option<Vec<CodeActionOrCommand>>,
    },
    Edits {
        context: LspActionContext,
        server: LanguageServerId,
        offset_encoding: OffsetEncoding,
        edits: Vec<WorkspaceEdit>,
    },
    Formatting {
        snapshot: Box<FormatSnapshot>,
        result: Result<Transaction, FormatterError>,
    },
    WillSave(Box<pre_save::Update>),
}

/// Submit a prepared document save. Writes without pre-save work queue immediately;
/// asynchronous stages are returned for the frontend to drive without owning policy.
pub fn submit(editor: &mut Editor, request: PreparedSave) -> Result<SaveProgress, SaveError> {
    let activity = (request.reason == lsp_client::lsp::TextDocumentSaveReason::MANUAL)
        .then(|| editor.start_cancellable_activity("Writing", Some(request.doc_id)));
    if !request.auto_format && !request.code_actions {
        return SaveOperation {
            request,
            kinds: VecDeque::new(),
            pre_save: None,
            activity,
        }
        .write(editor);
    }
    let kinds = request
        .code_actions
        .then(|| {
            editor
                .document(request.doc_id)?
                .language_config()?
                .code_actions_on_save
                .clone()
        })
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(CodeActionKind::from)
        .collect();
    SaveOperation {
        request,
        kinds,
        pre_save: None,
        activity,
    }
    .advance(editor)
}

impl SaveOperation {
    fn pending(
        self,
        stage: impl Future<Output = Result<CompletedStage, SaveError>> + Send + 'static,
    ) -> SaveProgress {
        SaveProgress::Pending(SaveTask(
            async move {
                let stage = if let Some(cancel) = self
                    .activity
                    .as_ref()
                    .and_then(ActivityGuard::cancel_handle)
                {
                    event::cancelable_future(stage, cancel)
                        .await
                        .ok_or(SaveError::Canceled)??
                } else {
                    stage.await?
                };
                Ok(SaveUpdate {
                    operation: self,
                    stage,
                })
            }
            .boxed(),
        ))
    }

    fn advance(mut self, editor: &mut Editor) -> Result<SaveProgress, SaveError> {
        let Some(doc) = editor.document(self.request.doc_id) else {
            return Ok(SaveProgress::DocumentClosed);
        };
        while let Some(kind) = self.kinds.pop_front() {
            let full_range = editor_core::Range::new(0, doc.text().len_chars());
            let Some((request, server)) = code_actions_for_range(
                doc,
                full_range,
                Some(vec![kind.clone()]),
                CodeActionTriggerKind::INVOKED,
            )
            .into_iter()
            .next() else {
                continue;
            };
            let context = LspActionContext::new(doc);
            return Ok(self.pending(async move {
                let actions = request.await.map_err(SaveError::CodeActions)?;
                Ok(CompletedStage::Actions {
                    context,
                    server,
                    kind,
                    actions,
                })
            }));
        }
        // Build formatting only after all action kinds have completed: each stage
        // must see edits from its predecessor, including language overrides.
        if self.request.auto_format
            && let Some(format) = doc.auto_format_for_view(editor, self.request.origin)
        {
            let mut snapshot = Box::new(FormatSnapshot::new(editor, doc, format.server));
            snapshot.bind_formatter(editor, format.plugin);
            return Ok(self.pending(async move {
                let result = format.future.await;
                Ok(CompletedStage::Formatting { snapshot, result })
            }));
        }
        // Keep pre-save work deferred, including when no configured provider is
        // available. This preserves command and batch submission error timing.
        Ok(self.pending(async { Ok(CompletedStage::Write) }))
    }

    fn write(mut self, editor: &mut Editor) -> Result<SaveProgress, SaveError> {
        let Some(doc) = editor.document(self.request.doc_id) else {
            return Ok(SaveProgress::DocumentClosed);
        };
        let pre_save = self.pre_save.get_or_insert_with(|| {
            Box::new(pre_save::PreSave::new(editor, doc, self.request.reason))
        });
        if let Some(request) = pre_save.next(editor, doc, self.request.reason) {
            return Ok(self.pending(async move {
                let update = request.await;
                Ok(CompletedStage::WillSave(Box::new(update)))
            }));
        }
        if let Some(activity) = &mut self.activity {
            editor.make_activity_committed(activity);
        }
        editor
            .save_with_activity(
                self.request.doc_id,
                self.request.path,
                self.request.force,
                self.activity,
            )
            .map_err(SaveError::Write)?;
        Ok(SaveProgress::Queued)
    }
}

impl SaveUpdate {
    pub fn apply(self, editor: &mut Editor) -> Result<SaveProgress, SaveError> {
        let Self { operation, stage } = self;
        if operation
            .activity
            .as_ref()
            .is_some_and(ActivityGuard::is_canceled)
        {
            return Err(SaveError::Canceled);
        }
        match stage {
            CompletedStage::WillSave(update) => {
                update.apply(editor, operation.request.doc_id);
                operation.write(editor)
            }
            CompletedStage::Write => operation.write(editor),
            CompletedStage::Actions {
                context,
                server,
                kind,
                actions,
            } => {
                if !context.is_current(editor, server) {
                    return operation.advance(editor);
                }
                let client = editor.language_server_by_id(server).unwrap();
                let offset_encoding = client.offset_encoding();
                let steps: Vec<_> = actions
                    .into_iter()
                    .flatten()
                    .filter_map(|action| match action {
                        CodeActionOrCommand::CodeAction(action)
                            if action.disabled.is_none()
                                && code_action_kind_matches(&action, &kind) =>
                        {
                            let resolve = (action.edit.is_none() || action.command.is_none())
                                .then(|| client.resolve_code_action(&action))
                                .flatten();
                            Some((action.edit, resolve))
                        }
                        _ => None,
                    })
                    .collect();
                Ok(operation.pending(async move {
                    let mut edits = Vec::new();
                    for (edit, resolve) in steps {
                        if let Some(resolve) = resolve {
                            match resolve.await {
                                Ok(action) => edits.extend(action.edit),
                                Err(error) => {
                                    log::error!("code-actions-on-save: resolve failed: {error:?}")
                                }
                            }
                        } else {
                            edits.extend(edit);
                        }
                    }
                    Ok(CompletedStage::Edits {
                        context,
                        server,
                        offset_encoding,
                        edits,
                    })
                }))
            }
            CompletedStage::Edits {
                context,
                server,
                offset_encoding,
                edits,
            } => {
                if context.is_current(editor, server) {
                    // Preserve server order and existing partial-failure policy:
                    // log failed edits, continue remaining actions, then save.
                    for edit in edits {
                        if let Err(error) = editor.apply_workspace_edit(offset_encoding, &edit) {
                            log::error!("code-actions-on-save: failed to apply edit: {error:?}");
                        }
                    }
                }
                operation.advance(editor)
            }
            CompletedStage::Formatting { snapshot, result } => {
                let doc_id = operation.request.doc_id;
                let Some(doc) = editor.document(doc_id) else {
                    return Ok(SaveProgress::DocumentClosed);
                };
                match result {
                    Ok(transaction) if snapshot.is_current(editor, doc) => {
                        let version = doc.version();
                        editor.apply_document_changes(doc_id, version, transaction.changes())?;
                        let scrolloff = editor.config().scroll.padding;
                        if let Some(view) = operation
                            .request
                            .origin
                            .and_then(|id| editor.tree.try_get(id))
                            .filter(|view| view.doc == doc_id)
                        {
                            let doc = editor.documents.get_mut(&doc_id).unwrap();
                            view.ensure_cursor_in_view(doc, scrolloff);
                        }
                        doc_mut!(editor, &doc_id).detect_indent_and_line_ending();
                    }
                    Ok(_) => {
                        log::info!("discarded formatting changes because the document or formatter configuration changed")
                    }
                    Err(error) => log::info!("failed to format '{}': {error}", doc.display_name()),
                }
                // Save belongs to the document. Switching or closing a split must
                // neither redirect an edit nor discard an accepted write.
                operation.write(editor)
            }
        }
    }
}

/// LSP kinds form a dot-separated hierarchy. A server may ignore `only`, so
/// reject unrelated, unclassified, disabled, and command-only actions on save.
fn code_action_kind_matches(action: &CodeAction, requested: &CodeActionKind) -> bool {
    action.kind.as_ref().is_some_and(|kind| {
        let (kind, requested) = (kind.as_str(), requested.as_str());
        kind == requested
            || (kind.starts_with(requested) && kind[requested.len()..].starts_with('.'))
    })
}

/// Lifecycle work retained until accepted saves have completed.
pub type AfterWrites = Box<dyn FnOnce(&mut Editor) -> anyhow::Result<()> + Send>;

/// Save stages have the same owner as their eventual ordered document writes.
#[derive(Default)]
pub(crate) struct Operations {
    pending: FuturesUnordered<BoxFuture<'static, Result<SaveUpdate, SaveError>>>,
    pub(crate) after_writes: VecDeque<AfterWrites>,
}

impl Operations {
    pub(crate) fn retain(&mut self, progress: SaveProgress) {
        if let SaveProgress::Pending(task) = progress {
            self.pending.push(task.0);
        }
    }

    pub(crate) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
}

pub(crate) enum Completion {
    Stage(Result<SaveUpdate, SaveError>),
    Write(crate::document::DocumentSavedEventResult),
}

/// Both interactive turns and explicit flushing advance this same save stream.
pub(crate) async fn next(
    writes: &mut super::WriteQueue,
    operations: &mut Operations,
) -> Option<Completion> {
    tokio::select! {
        biased;
        Some(result) = writes.next() => Some(Completion::Write(result)),
        Some(result) = operations.pending.next() => Some(Completion::Stage(result)),
        else => None,
    }
}
