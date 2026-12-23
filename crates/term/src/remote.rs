//! Bridge local requests to the owning application's callback queue.
//! Background tasks handle I/O. Only the editor loop touches live state.

mod client;
mod snapshot;
#[cfg(test)]
mod tests;

use crate::{
    compositor::{Compositor, Context},
    job::{Callback, JobSender},
};
use ::remote::{Listener, Location, Request, Response};
use anyhow::{ensure, Context as _, Result};
pub use client::run_client;
use editor_core::Position;
use std::path::PathBuf;
use tokio::sync::oneshot;
use view::{
    callbacks::CallbackOutcome,
    document::Mode,
    editor::Action,
    quicklist::{QuicklistEntry, QuicklistPosition, QuicklistTarget},
};

fn directory() -> PathBuf {
    loader::cache_dir().join("remote")
}

pub fn listen(name: &str) -> Result<Listener> {
    Listener::bind(&directory(), name)
}

pub async fn serve(listener: Listener, jobs: JobSender, share_selection: bool) {
    listener
        .serve(move |request| dispatch(jobs.clone(), request, share_selection))
        .await
}

async fn dispatch(jobs: JobSender, request: Request, share_selection: bool) -> Result<Response> {
    match request {
        Request::Open(location) => open(&jobs, location).await,
        Request::SetQuicklist { entries } => {
            let count = entries.len();
            ensure!(count <= snapshot::MAX_ITEMS, "too many quicklist entries");
            let entries = entries
                .into_iter()
                .map(quicklist_entry)
                .collect::<Result<_>>()?;
            on_editor(&jobs, CallbackOutcome::Redraw, move |_, cx| {
                cx.editor.replace_quicklist(entries);
                Ok(Response::QuicklistSet { count })
            })
            .await
        }
        Request::Buffers {} => snapshot(&jobs, snapshot::buffers).await,
        Request::Diagnostics {} => snapshot(&jobs, snapshot::diagnostics).await,
        Request::Quicklist {} => snapshot(&jobs, snapshot::quicklist).await,
        Request::Selection { text } => {
            ensure!(
                !text || share_selection,
                "selection text requires --share-selection at editor startup"
            );
            snapshot(&jobs, move |editor| snapshot::selection(editor, text)).await
        }
    }
}

async fn snapshot(
    jobs: &JobSender,
    read: impl FnOnce(&view::Editor) -> Result<Response> + Send + 'static,
) -> Result<Response> {
    on_editor(jobs, CallbackOutcome::None, move |_, cx| read(cx.editor)).await
}

async fn on_editor<T: Send + 'static>(
    jobs: &JobSender,
    outcome: CallbackOutcome,
    apply: impl FnOnce(&mut Compositor, &mut Context) -> Result<T> + Send + 'static,
) -> Result<T> {
    let (send, receive) = oneshot::channel();
    jobs.send_callback(Callback::ui(move |compositor, cx| {
        if send.is_closed() || cx.editor.should_close() {
            return CallbackOutcome::None;
        }
        let _ = send.send(apply(compositor, cx));
        outcome
    }))
    .await;
    receive.await.context("editor closed")?
}

fn position(location: &Location) -> Result<Option<Position>> {
    ensure!(location.path.is_absolute(), "expected an absolute path");
    ensure!(
        !location.path.as_os_str().as_encoded_bytes().contains(&0),
        "invalid file path"
    );
    ensure!(
        location.line.is_some() || location.column.is_none(),
        "column requires a line"
    );
    Ok(location.line.map(|line| {
        Position::new(
            line.get() - 1,
            location.column.map_or(0, |col| col.get() - 1),
        )
    }))
}

fn quicklist_entry(location: Location) -> Result<QuicklistEntry> {
    let position = match position(&location)? {
        None => QuicklistPosition::None,
        Some(pos) => QuicklistPosition::Point {
            line: pos.row,
            column: pos.col,
        },
    };
    Ok(QuicklistEntry {
        target: QuicklistTarget::Path(stdx::path::normalize(location.path)),
        position,
    })
}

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

async fn open(jobs: &JobSender, location: Location) -> Result<Response> {
    let position = position(&location)?;
    let path = stdx::path::normalize(location.path);
    let target = path.clone();
    let (origin, binding, version, reader, loader) =
        on_editor(jobs, CallbackOutcome::None, move |compositor, cx| {
            check_focus(compositor, cx)?;
            let (view, doc) = current_ref!(cx.editor);
            let loader = cx
                .editor
                .document_id_by_path(&target)
                .is_none()
                .then(|| cx.editor.file_loader());
            Ok((
                view.id,
                view.binding_revision(),
                doc.version(),
                cx.jobs.file_reader.clone(),
                loader,
            ))
        })
        .await?;

    // Unlike :open, a remote request must not capture the user's next keys
    // while a file is loading. Recheck the target before applying the result.
    let mut task = event::TaskController::new();
    let file = if let Some(loader) = loader {
        let cancel = task.restart();
        let target = path.clone();
        Some(reader.read(move || loader.load(&target, &cancel)).await??)
    } else {
        None
    };
    on_editor(jobs, CallbackOutcome::Redraw, move |compositor, cx| {
        check_focus(compositor, cx)?;
        let editor = &mut *cx.editor;
        let (view, doc) = current_ref!(editor);
        ensure!(
            view.id == origin && view.binding_revision() == binding && doc.version() == version,
            "editor focus or contents changed while opening the file"
        );
        if let Some(file) = file {
            editor.finish_file_open(file, Action::Replace)?;
        } else {
            let id = editor.document_id_by_path(&path).context("buffer closed")?;
            editor.switch(id, Action::Replace);
        }
        if let Some(position) = position {
            crate::commands::set_open_position(editor, position);
        }
        Ok(Response::Opened(snapshot::buffer(
            current_ref!(editor).1,
            true,
        )))
    })
    .await
}
