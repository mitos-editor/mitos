//! Automatic linked names. Cached edits mirror before document publication.

use anyhow::ensure;
use editor_core::{Selection, Transaction, Uri};
use event::{cancelable_future, register_hook, TaskController};
use futures_util::future::join_all;
use language_config::LanguageServerFeature;
use lsp_client::{lsp, LanguageServerId, OffsetEncoding};
use std::sync::Arc;

use crate::{
    callbacks::EditorCallbackSender,
    document::Mode,
    events::{
        ConfigDidChange, DocumentDidChange, DocumentFocusLost, DocumentLanguageDidChange,
        InputApplied, LanguageServerExited, LanguageServerInitialized, ModeDidChange,
        SelectionDidChange,
    },
    Document, DocumentId, Editor, ViewId,
};

mod ranges;
use ranges::Session;

#[derive(Default)]
pub(crate) struct State {
    request: TaskController,
    sessions: Vec<Session>,
    pending: Option<Pending>,
    last_probe: Option<Probe>,
    suspended: bool,
}

impl State {
    pub(crate) fn clear(&mut self) {
        self.request.cancel();
        self.sessions.clear();
        self.pending = None;
        self.last_probe = None;
    }
}

#[derive(PartialEq, Eq)]
struct Probe {
    view: ViewId,
    cursors: Vec<usize>,
    version: i32,
    server: LanguageServerId,
}

struct Pending {
    view: ViewId,
    server: LanguageServerId,
    uri: Option<Uri>,
    before: buffer::Snapshot,
    savepoint: Arc<crate::document::SavePoint>,
    sessions: Vec<Session>,
    expected_cursors: Vec<usize>,
}

/// The editor-owned destination also used by synchronous document hooks.
#[derive(Clone)]
pub struct LinkedEditingHandler {
    callbacks: EditorCallbackSender,
}

impl LinkedEditingHandler {
    pub fn new(callbacks: EditorCallbackSender) -> Self {
        Self { callbacks }
    }
}

/// Known groups carried through completion's independently prepared edits.
pub(crate) struct EditCheckpoint {
    sessions: Vec<Session>,
    before: buffer::Snapshot,
    savepoint: Arc<crate::document::SavePoint>,
    view: ViewId,
}

impl EditCheckpoint {
    /// Completion first restores the provider checkpoint; update the cached
    /// ranges there before applying its primary and additional transactions.
    pub(crate) fn restored(&mut self, doc: &mut Document) {
        if let Ok(changes) = self.savepoint.changes_since(doc) {
            self.sessions
                .retain_mut(|session| session.project(doc.text(), &changes).is_some());
        } else {
            self.sessions.clear();
        }
        self.before = doc.snapshot();
        self.savepoint = doc.savepoint(self.view);
    }

    fn finish(mut self, doc: &mut Document) -> Result<(), crate::editing::EditError> {
        // Active placeholders retain their independently rendered selections.
        if self.sessions.is_empty() || doc.active_snippet().is_some() {
            return Ok(());
        }
        let Ok(changes) = self.savepoint.changes_since(doc) else {
            return Ok(());
        };
        let selection = doc.selection(self.view);
        let source = Transaction::from(changes).with_selection(selection.clone());
        if let Some(mirrored) = ranges::mirror(
            &mut self.sessions,
            self.before.text(),
            selection,
            &source,
            true,
        ) {
            crate::editing::apply(doc, &mirrored.catchup, self.view)?;
        }
        doc.linked_editing.sessions = self.sessions;
        Ok(())
    }
}

/// Run prepared edits at their original coordinates, then reconcile a known
/// linked group. The suspension is restored on both success and failure.
pub(crate) fn prepared_edit<T, E: From<crate::editing::EditError>>(
    doc: &mut Document,
    view: ViewId,
    edit: impl FnOnce(&mut Document, Option<&mut EditCheckpoint>) -> Result<T, E>,
) -> Result<T, E> {
    let sessions = std::mem::take(&mut doc.linked_editing.sessions);
    doc.linked_editing.clear();
    if sessions.is_empty() {
        return edit(doc, None);
    }
    let mut checkpoint = EditCheckpoint {
        sessions,
        before: doc.snapshot(),
        savepoint: doc.savepoint(view),
        view,
    };
    let was_suspended = std::mem::replace(&mut doc.linked_editing.suspended, true);
    let result = edit(doc, Some(&mut checkpoint));
    let linked = if result.is_ok() {
        checkpoint.finish(doc)
    } else {
        Ok(())
    };
    doc.linked_editing.suspended = was_suspended;
    linked.map_err(E::from)?;
    result
}

/// Called before mutation so synchronization and observers see one combined change.
pub(crate) fn expand(
    doc: &mut Document,
    transaction: &Transaction,
    origin: Option<ViewId>,
) -> Option<Transaction> {
    if doc.linked_editing.suspended {
        return None;
    }
    let Some(view) = origin else {
        doc.linked_editing.clear();
        return None;
    };
    if doc
        .linked_editing
        .pending
        .as_ref()
        .is_some_and(|pending| pending.view != view)
    {
        doc.linked_editing.clear();
    }
    let mut sessions = std::mem::take(&mut doc.linked_editing.sessions);
    if sessions.is_empty() || doc.active_snippet().is_some() {
        return None;
    }
    let server = doc
        .language_servers_with_feature(LanguageServerFeature::LinkedEditing)
        .next()
        .map(|server| server.id());
    let selection = doc.selection(view);
    let cursors = selection_cursors(doc, selection);
    let uri = doc.uri();
    sessions.retain_mut(|session| {
        session.uri == uri && Some(session.server) == server && session.activate(view, &cursors)
    });
    let expanded = ranges::mirror(
        &mut sessions,
        doc.text(),
        selection,
        transaction,
        selection.len() > 1,
    );
    doc.linked_editing.sessions = sessions;
    expanded.map(|edit| edit.combined)
}

fn selection_cursors(doc: &Document, selection: &Selection) -> Vec<usize> {
    let text = doc.text().slice(..);
    selection.iter().map(|range| range.cursor(text)).collect()
}

fn discover(doc: &mut Document, view: ViewId, handler: &LinkedEditingHandler) {
    if !doc.config.load().lsp.enable
        || !doc.config.load().lsp.linked_editing
        || doc.is_content_readonly()
        || doc.is_binary()
        || doc.active_snippet().is_some()
    {
        doc.linked_editing.clear();
        return;
    }
    if doc.linked_editing.suspended {
        return;
    }
    let Some(selection) = doc.try_selection(view) else {
        doc.linked_editing.clear();
        return;
    };
    let cursors = selection_cursors(doc, selection);
    if doc.linked_editing.pending.is_some() && !doc.linked_editing.request.is_running() {
        // Delivery can be abandoned when a frontend queue closes or drops work.
        doc.linked_editing.pending = None;
        doc.linked_editing.last_probe = None;
    }
    let Some(server) = doc
        .language_servers_with_feature(LanguageServerFeature::LinkedEditing)
        .next()
    else {
        doc.linked_editing.clear();
        return;
    };
    let server_id = server.id();
    let uri = doc.uri();
    doc.linked_editing.sessions.retain_mut(|session| {
        session.uri == uri && session.server == server_id && session.activate(view, &cursors)
    });
    let missing: Vec<_> = cursors
        .iter()
        .copied()
        .filter(|&cursor| {
            !doc.linked_editing
                .sessions
                .iter()
                .any(|session| session.contains_cursor(cursor))
        })
        .collect();
    if let Some(pending) = &mut doc.linked_editing.pending {
        if pending.view == view
            && pending.uri == uri
            && pending.server == server_id
            && pending.expected_cursors.len() == cursors.len()
        {
            if pending.expected_cursors == cursors {
                return;
            }
            if !pending.before.is_current(&doc.buffer) {
                // Keep the pre-typing lookup while navigating within a name.
                // Its eventual ranges validate both the edits and final cursors.
                pending.expected_cursors = cursors;
                return;
            }
        }
        doc.linked_editing.request.cancel();
        doc.linked_editing.pending = None;
        doc.linked_editing.last_probe = None;
    }
    let key = Probe {
        view,
        cursors,
        version: doc.version(),
        server: server_id,
    };
    if missing.is_empty() || doc.linked_editing.last_probe.as_ref() == Some(&key) {
        return;
    }
    let Some(server) = doc
        .language_servers_with_feature(LanguageServerFeature::LinkedEditing)
        .next()
    else {
        return;
    };
    let encoding = server.offset_encoding();
    let requests: Vec<_> = missing
        .into_iter()
        .filter_map(|cursor| {
            let position = lsp_client::util::pos_to_lsp_pos(doc.text(), cursor, encoding);
            // Client requests are queued on creation, before a subsequent didChange.
            let future = server.linked_editing_ranges(doc.identifier(), position)?;
            Some(async move { (cursor, future.await) })
        })
        .collect();
    if requests.is_empty() {
        return;
    }
    let pending = Pending {
        view,
        server: server_id,
        uri,
        before: doc.snapshot(),
        savepoint: doc.savepoint(view),
        // Known groups share this snapshot. Any mirrors already applied while
        // waiting are considered direct edits when the batch replies.
        sessions: doc.linked_editing.sessions.clone(),
        expected_cursors: key.cursors.clone(),
    };
    let cancel = doc.linked_editing.request.restart();
    doc.linked_editing.pending = Some(pending);
    doc.linked_editing.last_probe = Some(key);
    let id = doc.id();
    let callbacks = handler.callbacks.clone();
    tokio::spawn(async move {
        let Some(results) = cancelable_future(join_all(requests), &cancel).await else {
            return;
        };
        let owner = callbacks.clone();
        callbacks
            .send(move |editor| {
                if cancel.is_canceled()
                    || !owner.same_destination(&editor.handlers.linked_editing.callbacks)
                {
                    return;
                }
                if let Err(error) = apply_discovery(editor, id, view, results, encoding) {
                    log::debug!("linked editing lookup ignored: {error}");
                }
            })
            .await;
    });
}

type RangeResponse = (usize, lsp_client::Result<Option<lsp::LinkedEditingRanges>>);

fn apply_discovery(
    editor: &mut Editor,
    id: DocumentId,
    view: ViewId,
    responses: Vec<RangeResponse>,
    encoding: OffsetEncoding,
) -> anyhow::Result<()> {
    if !editor.config().lsp.enable
        || !editor.config().lsp.linked_editing
        || editor.tree.focus() != view
        || editor
            .tree
            .try_get(view)
            .is_none_or(|target| target.doc != id)
    {
        if let Some(doc) = editor.document_mut(id) {
            doc.linked_editing.clear();
        }
        return Ok(());
    }
    let Some(doc) = editor.document_mut(id) else {
        return Ok(());
    };
    let Some(pending) = doc.linked_editing.pending.take() else {
        return Ok(());
    };
    if pending.view != view
        || pending.uri != doc.uri()
        || doc.active_snippet().is_some()
        || doc
            .try_selection(view)
            .is_none_or(|selection| selection_cursors(doc, selection) != pending.expected_cursors)
        || !doc
            .language_servers_with_feature(LanguageServerFeature::LinkedEditing)
            .next()
            .is_some_and(|server| server.id() == pending.server)
    {
        return Ok(());
    }
    doc.validate_editable()?;
    let mut sessions = pending.sessions;
    let known = sessions.len();
    for (cursor, response) in responses {
        let result = response.map_err(anyhow::Error::from).and_then(|response| {
            response
                .map(|response| {
                    Session::from_text(
                        pending.before.text(),
                        pending.uri.clone(),
                        view,
                        pending.server,
                        cursor,
                        response,
                        encoding,
                    )
                })
                .transpose()
        });
        match result {
            Ok(Some(session)) if !sessions.iter().any(|other| other.overlaps(&session)) => {
                sessions.push(session);
            }
            Err(error) => log::debug!("linked editing range ignored: {error}"),
            _ => {}
        }
    }
    if sessions.len() == known {
        return Ok(());
    }
    let changes = pending.savepoint.changes_since(doc)?;
    if changes.is_empty() {
        sessions.retain_mut(|session| session.activate(view, &pending.expected_cursors));
        doc.linked_editing.sessions = sessions;
        return Ok(());
    }
    // Late mirrors join the original typing group; never amend committed edits.
    ensure!(
        doc.get_current_revision() == pending.before.revision(),
        "Linked edit undo group has ended"
    );
    let selection = doc.selection(view);
    let source = Transaction::from(changes).with_selection(selection.clone());
    let mirrored = ranges::mirror(
        &mut sessions,
        pending.before.text(),
        selection,
        &source,
        selection.len() > 1,
    );
    doc.linked_editing.sessions = sessions;
    if let Some(mirrored) = mirrored {
        doc.linked_editing.suspended = true;
        let applied = crate::editing::apply(doc, &mirrored.catchup, view);
        doc.linked_editing.suspended = false;
        if applied.is_err() {
            doc.linked_editing.clear();
        }
        applied?;
        editor.redraw().request();
    }
    Ok(())
}

pub(crate) fn refresh(editor: &mut Editor) {
    let Some(target) = editor.tree.try_get(editor.tree.focus()) else {
        return;
    };
    let (id, view) = (target.doc, target.id);
    let handler = editor.handlers.linked_editing.clone();
    if let Some(doc) = editor.document_mut(id) {
        discover(doc, view, &handler);
    }
}

pub(crate) fn mode_changed(editor: &mut Editor, old: Mode) {
    if old == Mode::Insert {
        for doc in editor.documents_mut() {
            if doc.config.load().lsp.linked_editing {
                doc.linked_editing.request.cancel();
                if doc.linked_editing.pending.take().is_some() {
                    doc.linked_editing.last_probe = None;
                }
            } else {
                doc.linked_editing.clear();
            }
        }
    }
}

pub(crate) fn register_hooks(events: &event::EventHub, hooks: crate::handlers::DocumentHooks) {
    register_hook!(events => move |event: &mut SelectionDidChange<'_>| {
        if let Some(handler) = hooks.upgrade().and_then(|services|
            services.get().map(|services| services.linked_editing.clone())) {
            discover(event.doc, event.view, &handler);
        }
        Ok(())
    });
    register_hook!(events => move |event: &mut DocumentDidChange<'_>| {
        if !event.doc.linked_editing.suspended
            && let Some(pending) = &event.doc.linked_editing.pending
            && event.view == Some(pending.view) {
            let cursors = selection_cursors(event.doc, event.doc.selection(pending.view));
            event.doc.linked_editing.pending.as_mut().unwrap().expected_cursors = cursors;
        }
        Ok(())
    });
    register_hook!(events => move |event: &mut InputApplied<'_>| {
        refresh(event.editor);
        Ok(())
    });
    register_hook!(events => move |event: &mut ModeDidChange<'_>| {
        refresh(event.editor);
        Ok(())
    });
    register_hook!(events => move |event: &mut LanguageServerInitialized<'_>| {
        refresh(event.editor);
        Ok(())
    });
    register_hook!(events => move |event: &mut DocumentLanguageDidChange<'_>| {
        refresh(event.editor);
        Ok(())
    });
    register_hook!(events => move |event: &mut DocumentFocusLost<'_>| {
        if let Some(doc) = event.editor.document_mut(event.doc) { doc.linked_editing.clear(); }
        refresh(event.editor);
        Ok(())
    });
    register_hook!(events => move |event: &mut ConfigDidChange<'_>| {
        cancel(event.editor);
        refresh(event.editor);
        Ok(())
    });
    register_hook!(events => move |event: &mut LanguageServerExited<'_>| {
        for doc in event.editor.lsp_documents_mut(event.server_id) {
            doc.linked_editing.clear();
        }
        Ok(())
    });
}

pub(crate) fn cancel(editor: &mut Editor) {
    for doc in editor.documents_mut() {
        doc.linked_editing.clear();
    }
}
