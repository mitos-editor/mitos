//! Resolve external navigation against the focused view and its live buffers.

use super::{on_editor, snapshot};
use crate::{
    compositor::{Compositor, Context},
    files::FileReader,
    job::JobSender,
};
use ::remote::Response;
use anyhow::{ensure, Context as _, Result};
use editor_core::{Position, Selection};
use std::path::PathBuf;
use view::{
    callbacks::CallbackOutcome,
    document::Mode,
    editor::{Action, FileLoader},
    quicklist::{QuicklistEntry, QuicklistTarget},
    DocumentId, Editor, ViewId,
};

fn check_focus(compositor: &Compositor, cx: &Context) -> Result<()> {
    ensure!(
        cx.editor.mode() != Mode::Insert
            && compositor.layer_count() == 1
            && !compositor.has_pending_keys()
            && cx.interaction.count.is_none()
            && cx.interaction.selected_register.is_none(),
        "finish the current editor interaction before opening a file"
    );
    Ok(())
}

fn opened(editor: &Editor) -> Response {
    Response::Opened(snapshot::buffer(current_ref!(editor).1, true))
}

/// A diagnostic offset is valid only in the version that produced it.
pub(super) async fn focus(
    jobs: &JobSender,
    buffer: String,
    version: Option<i32>,
    offset: Option<usize>,
) -> Result<Response> {
    ensure!(
        offset.is_none() || version.is_some(),
        "offset requires a buffer version"
    );
    on_editor(jobs, CallbackOutcome::Redraw, move |compositor, cx| {
        check_focus(compositor, cx)?;
        let editor = &mut *cx.editor;
        let doc = editor
            .documents()
            .find(|doc| doc.id().to_string() == buffer)
            .context("buffer closed")?;
        ensure!(
            version.is_none_or(|v| doc.version() == v),
            "buffer changed, refresh and try again"
        );
        ensure!(
            offset.is_none_or(|n| n <= doc.text().len_chars()),
            "invalid buffer offset"
        );
        editor.switch(doc.id(), Action::Replace);
        if let Some(offset) = offset {
            let (view, doc) = current!(editor);
            doc.set_open_selection(view.id, Selection::point(offset));
            view::align_view(doc, view, view::Align::Center);
        }
        Ok(opened(editor))
    })
    .await
}

pub(super) enum Destination {
    File {
        path: PathBuf,
        position: Option<Position>,
    },
    Quicklist {
        index: usize,
        revision: u64,
    },
}

fn entry(editor: &Editor, index: usize, revision: u64) -> Result<&QuicklistEntry> {
    ensure!(
        editor.quicklist.revision() == revision,
        "quicklist changed, refresh and try again"
    );
    editor
        .quicklist
        .entries()
        .get(index)
        .context("invalid quicklist index")
}

impl Destination {
    fn target(&self, editor: &Editor) -> Result<QuicklistTarget> {
        Ok(match self {
            Self::File { path, .. } => QuicklistTarget::Path(path.clone()),
            Self::Quicklist { index, revision } => entry(editor, *index, *revision)?.target.clone(),
        })
    }

    fn activate(self, editor: &mut Editor, id: DocumentId) -> Result<Response> {
        match self {
            Self::File { position, .. } => {
                editor.switch(id, Action::Replace);
                if let Some(position) = position {
                    crate::commands::set_open_position(editor, position);
                }
            }
            Self::Quicklist { index, revision } => {
                // Preserve exact selections and LSP offsets. Pass a document so
                // the picker code can never load a file synchronously.
                let entry = QuicklistEntry {
                    target: QuicklistTarget::Document(id),
                    position: entry(editor, index, revision)?.position.clone(),
                };
                ensure!(
                    editor.activate_quicklist_entry(editor.tree.focus(), &entry, Action::Replace),
                    "quicklist entry is no longer valid"
                );
                editor.quicklist.set_current(Some(index));
            }
        }
        Ok(opened(editor))
    }
}

enum Open {
    Ready(Response),
    Read(PendingOpen),
}

struct PendingOpen {
    origin: ViewId,
    binding: u64,
    version: i32,
    destination: Destination,
    reader: FileReader,
    loader: FileLoader,
    path: PathBuf,
}

pub(super) async fn open(jobs: &JobSender, destination: Destination) -> Result<Response> {
    let action = on_editor(jobs, CallbackOutcome::Redraw, move |compositor, cx| {
        check_focus(compositor, cx)?;
        let editor = &mut *cx.editor;
        let id = match destination.target(editor)? {
            QuicklistTarget::Document(id) => {
                ensure!(editor.document(id).is_some(), "buffer closed");
                id
            }
            QuicklistTarget::Path(path) => {
                let Some(id) = editor.document_id_by_path(&path) else {
                    let (view, doc) = current_ref!(editor);
                    return Ok(Open::Read(PendingOpen {
                        origin: view.id,
                        binding: view.binding_revision(),
                        version: doc.version(),
                        destination,
                        reader: cx.jobs.file_reader.clone(),
                        loader: editor.file_loader(),
                        path,
                    }));
                };
                id
            }
        };
        destination.activate(editor, id).map(Open::Ready)
    })
    .await?;

    // Unlike :open, a remote request must not capture the user's next keys
    // while a file is loading. Recheck the target before applying the result.
    let pending = match action {
        Open::Ready(response) => return Ok(response),
        Open::Read(pending) => pending,
    };
    let mut task = event::TaskController::new();
    let cancel = task.restart();
    let file = pending
        .reader
        .read(move || pending.loader.load(&pending.path, &cancel))
        .await??;
    on_editor(jobs, CallbackOutcome::Redraw, move |compositor, cx| {
        check_focus(compositor, cx)?;
        let editor = &mut *cx.editor;
        let (view, doc) = current_ref!(editor);
        ensure!(
            view.id == pending.origin
                && view.binding_revision() == pending.binding
                && doc.version() == pending.version,
            "editor focus or contents changed while opening the file"
        );
        if let Destination::Quicklist { index, revision } = pending.destination {
            entry(editor, index, revision)?;
        }
        let id = editor.finish_file_open(file, Action::Load)?;
        pending.destination.activate(editor, id)
    })
    .await
}
