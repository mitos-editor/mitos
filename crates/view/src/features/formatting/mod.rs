//! Explicit formatting operations. Frontends drive tasks and apply their validated updates.

mod on_type;
mod provider;
pub(crate) use on_type::{register_hooks, request as on_type_input};
pub use provider::FormatterError;

use std::sync::Arc;

use anyhow::Context;
use editor_core::{indent::IndentStyle, Transaction, Uri};
use futures_util::{future::BoxFuture, FutureExt};
use language::syntax;
use language_config::LanguageServerFeature;
use lsp_client::{lsp, LanguageServerId};

use crate::{callbacks::EditorCallbackSender, Document, DocumentId, Editor, ViewId};

/// The document and formatter configuration used to compute a formatting result.
pub(crate) struct FormatSnapshot {
    plugin: Option<(String, Arc<plugins::Provider>)>,
    document: DocumentId,
    buffer: buffer::Snapshot,
    uri: Option<Uri>,
    language: Option<String>,
    loader: Arc<syntax::Loader>,
    owner: EditorCallbackSender,
    server: Option<LanguageServerId>,
}

impl FormatSnapshot {
    pub(crate) fn new(editor: &Editor, doc: &Document, server: Option<LanguageServerId>) -> Self {
        Self {
            plugin: None,
            document: doc.id(),
            buffer: doc.snapshot(),
            uri: doc.uri(),
            language: doc
                .language_config()
                .map(|config| config.language_id.clone()),
            loader: editor.syn_loader.load_full(),
            owner: editor.callback_sender().clone(),
            server,
        }
    }

    pub(crate) fn bind_formatter(&mut self, editor: &Editor, plugin: Option<String>) {
        self.plugin = plugin
            .and_then(|name| Some((name.clone(), editor.plugin_providers().get(&name)?.clone())));
    }

    pub(crate) fn is_current(&self, editor: &Editor, doc: &Document) -> bool {
        self.document == doc.id()
            && self.plugin.as_ref().is_none_or(|(name, cmd)| {
                editor
                    .plugin_providers()
                    .get(name)
                    .is_some_and(|current| Arc::ptr_eq(cmd, current))
            })
            && self.owner.same_destination(editor.callback_sender())
            && self.buffer.is_current(&doc.buffer)
            && doc.uri() == self.uri
            && doc
                .language_config()
                .map(|config| config.language_id.as_str())
                == self.language.as_deref()
            && Arc::ptr_eq(&self.loader, &editor.syn_loader.load_full())
            && self.server.is_none_or(|server| {
                editor.language_server_by_id(server).is_some()
                    && doc.supports_language_server(server)
            })
    }
}

#[derive(Clone, Copy)]
enum FormatKind {
    Document,
    Selections,
    OnType,
}

/// One explicit formatting operation. Dropping the task abandons its pending result.
#[must_use = "formatting tasks must be run to produce an update"]
pub struct FormattingTask {
    target: FormatTarget,
    future: BoxFuture<'static, anyhow::Result<Option<Transaction>>>,
}

struct FormatTarget {
    snapshot: FormatSnapshot,
    view: ViewId,
    binding_revision: u64,
    kind: FormatKind,
    selection: Option<editor_core::Selection>,
}

/// A completed formatting operation, including errors bound to its original target.
#[must_use = "formatting updates must be applied to the requesting editor"]
pub struct FormattingUpdate {
    target: FormatTarget,
    result: anyhow::Result<Option<Transaction>>,
}

impl FormattingTask {
    pub async fn run(self) -> FormattingUpdate {
        FormattingUpdate {
            target: self.target,
            result: self.future.await,
        }
    }
}

impl FormattingUpdate {
    /// Apply a current result, returning whether it was applied. Stale results and
    /// their errors are discarded; current failures are returned for presentation.
    pub fn apply(self, editor: &mut Editor) -> anyhow::Result<bool> {
        let FormatTarget {
            snapshot,
            view,
            binding_revision,
            kind,
            selection,
        } = self.target;
        let Some(doc) = editor.document(snapshot.document) else {
            return Ok(false);
        };
        if !snapshot.is_current(editor, doc)
            || editor.tree.try_get(view).is_none_or(|view| {
                view.doc != snapshot.document || view.binding_revision() != binding_revision
            })
            || selection
                .as_ref()
                .is_some_and(|selection| doc.try_selection(view) != Some(selection))
            || matches!(kind, FormatKind::OnType)
                && (!editor.config().lsp.enable
                    || !editor.config().format.on_type
                    || editor.mode() != crate::document::Mode::Insert
                    || editor.tree.focus() != view)
        {
            return Ok(false);
        }
        let Some(transaction) = self.result? else {
            return Ok(false);
        };
        let scrolloff = editor.config().scroll.padding;
        let doc = doc_mut!(editor, &snapshot.document);
        doc.linked_editing.clear();
        crate::editing::apply(doc, &transaction, view)?;
        if matches!(kind, FormatKind::Document) {
            let view = view_mut!(editor, view);
            doc.commit_changes();
            view.sync_changes(doc);
            doc.detect_indent_and_line_ending();
            view.ensure_cursor_in_view(doc, scrolloff);
        }
        crate::features::linked_editing::refresh(editor);
        Ok(true)
    }
}

fn prepare_target(
    editor: &Editor,
    view: ViewId,
    kind: FormatKind,
) -> anyhow::Result<(FormatTarget, &Document)> {
    let view = editor
        .tree
        .try_get(view)
        .context("Formatting view is closed")?;
    let doc = editor
        .document(view.doc)
        .context("Formatting document is closed")?;
    let target = FormatTarget {
        snapshot: FormatSnapshot::new(editor, doc, None),
        view: view.id,
        binding_revision: view.binding_revision(),
        kind,
        selection: None,
    };
    Ok((target, doc))
}

fn formatting_options(doc: &Document) -> lsp::FormattingOptions {
    lsp::FormattingOptions {
        tab_size: doc.indent_width() as u32,
        insert_spaces: matches!(doc.indent_style, IndentStyle::Spaces(_)),
        ..Default::default()
    }
}

/// Prepare whole-document formatting using the document's configured formatter.
pub fn prepare_document(editor: &Editor, view: ViewId) -> anyhow::Result<FormattingTask> {
    let (mut target, doc) = prepare_target(editor, view, FormatKind::Document)?;
    let format = doc
        .format_snapshot(editor, target.snapshot.buffer.clone(), Some(view))
        .context(
            "A formatter isn't available, and no language server provides formatting capabilities",
        )?;
    target.snapshot.server = format.server;
    target.snapshot.bind_formatter(editor, format.plugin);
    Ok(FormattingTask {
        target,
        future: async move { Ok(Some(format.future.await?)) }.boxed(),
    })
}

/// Format selections from one snapshot, using LSP 3.18 for multiple ranges.
pub fn prepare_selections(editor: &Editor, view: ViewId) -> anyhow::Result<FormattingTask> {
    let (mut target, doc) = prepare_target(editor, view, FormatKind::Selections)?;
    let selection = doc.selection(view);
    let multiple = selection.len() > 1;
    // Range-only servers need not advertise whole-document formatting. Honor
    // the configured Format feature, then check this operation's capability.
    let server = doc
        .language_servers_matching_config(Some(LanguageServerFeature::Format))
        .find(|server| {
            (!multiple || server.supports_ranges_formatting())
                && matches!(
                    server.capabilities().document_range_formatting_provider,
                    Some(lsp::OneOf::Left(true) | lsp::OneOf::Right(_))
                )
        })
        .with_context(|| {
            if multiple {
                "No configured language server supports formatting multiple ranges"
            } else {
                "No configured language server supports range formatting"
            }
        })?;
    target.snapshot.server = Some(server.id());
    let encoding = server.offset_encoding();
    let ranges: Vec<_> = selection
        .iter()
        .map(|range| {
            lsp_client::util::range_to_lsp_range(target.snapshot.buffer.text(), *range, encoding)
        })
        .collect();
    let options = formatting_options(doc);
    let request = if multiple {
        server
            .text_document_ranges_formatting(doc.identifier(), ranges, options, None)
            .map(FutureExt::boxed)
    } else {
        server
            .text_document_range_formatting(doc.identifier(), ranges[0], options, None)
            .map(FutureExt::boxed)
    }
    .context("Language server rejected range formatting")?;
    let text = target.snapshot.buffer.text().clone();
    Ok(FormattingTask {
        target,
        future: async move {
            Ok(request
                .await?
                .map(|edits| {
                    crate::language_servers::edits::generate_transaction_from_edits(
                        &text, edits, encoding,
                    )
                })
                .transpose()?)
        }
        .boxed(),
    })
}
