//! Bridge local requests to the owning application's callback queue.
//! Background tasks handle I/O. Only the editor loop touches live state.

mod client;
mod navigation;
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
use navigation::Destination;
use std::path::PathBuf;
use tokio::sync::oneshot;
use view::{
    callbacks::CallbackOutcome,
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
        Request::Open(location) => {
            let position = position(&location)?;
            let path = stdx::path::normalize(location.path);
            navigation::open(&jobs, Destination::File { path, position }).await
        }
        Request::Focus {
            buffer,
            version,
            offset,
        } => navigation::focus(&jobs, buffer, version, offset).await,
        Request::JumpQuicklist { index, revision } => {
            navigation::open(&jobs, Destination::Quicklist { index, revision }).await
        }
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
