//! Commands and automatic saves use [`save::prepare`] and [`Editor::submit_save`]
//! to run pre-save actions. [`Editor::save`] queues a write directly, tracks its
//! completion and notifies language servers. [`Document::save`](crate::Document::save)
//! provides the underlying file I/O future.

use std::path::{Path, PathBuf};

use lsp_client::lsp;

use super::Editor;
use crate::{document::DocumentSavedEventResult, save, DocumentId};

impl Editor {
    /// Accept a prepared save, retaining asynchronous stages until completion.
    /// Plain-write submission failures are returned immediately.
    pub fn submit_save(&mut self, request: save::PreparedSave) -> Result<(), save::SaveError> {
        let progress = save::submit(self, request)?;
        self.saves.retain(progress);
        Ok(())
    }

    pub fn save<P: Into<PathBuf>>(
        &mut self,
        doc_id: DocumentId,
        path: Option<P>,
        force: bool,
    ) -> anyhow::Result<()> {
        self.save_with_activity(doc_id, path.map(Into::into), force, None)
    }

    pub(crate) fn save_with_activity(
        &mut self,
        doc_id: DocumentId,
        path: Option<PathBuf>,
        force: bool,
        activity: Option<crate::activity::ActivityGuard>,
    ) -> anyhow::Result<()> {
        let target = path
            .as_deref()
            .or_else(|| self.document(doc_id).and_then(|doc| doc.path()));
        anyhow::ensure!(
            !target.is_some_and(|path| self.file_writes_blocked(path)),
            "File is being changed by another operation; try saving again when it finishes"
        );
        let undo_store = self.undo_store.clone();
        let doc = doc_mut!(self, &doc_id);
        let undo = undo_store.and_then(|store| Some((store, doc.buffer.undo_snapshot()?)));
        // the path that will be written: the override, else the document's own path
        let save_path = path.clone().or_else(|| doc.path().map(ToOwned::to_owned));
        // Save-as completion can change the document's identity too. Reserve
        // both its current path and the actual write destination until completion.
        let paths = doc
            .path()
            .into_iter()
            .map(ToOwned::to_owned)
            .chain(save_path.iter().cloned())
            .flat_map(|path| {
                [
                    stdx::path::canonicalize(&path),
                    stdx::path::canonicalize_existing(&path),
                ]
            })
            .collect();
        let created = save_path.as_ref().is_some_and(|path| !path.exists());
        let doc_save_future = doc.save(path, force)?;

        // When a file is written to, notify the file event handler, unless the
        // watcher already covers it, in which case filesentry reports the write.
        let handler = self.language_servers.file_event_handler.clone();
        let watched = save_path
            .as_deref()
            .is_some_and(|path| self.file_watcher.is_watching(path));
        let future = async move {
            let _activity = activity;
            let res = doc_save_future.await;
            if let (Ok(event), Some((store, history))) = (&res, undo) {
                let path = event.path.clone();
                let text = event.text.clone();
                let time = event.save_time;
                let _ =
                    tokio::task::spawn_blocking(move || store.write(&path, &text, time, history))
                        .await;
            }
            if !watched && let Ok(event) = &res {
                handler.file_changed(
                    event.path.clone(),
                    if created {
                        lsp::FileChangeType::CREATED
                    } else {
                        lsp::FileChangeType::CHANGED
                    },
                );
            }
            res
        };

        self.writes.enqueue(doc_id, paths, future)
    }

    /// Whether accepted saves or writes still await completion in the event loop or a flush.
    pub fn has_pending_writes(&self) -> bool {
        self.writes.has_pending() || self.saves.has_pending()
    }

    pub fn block_file_writes(
        &mut self,
        paths: Vec<PathBuf>,
    ) -> anyhow::Result<crate::save::FileWriteBlock> {
        self.writes.block(paths)
    }

    pub fn file_writes_blocked(&self, path: &Path) -> bool {
        self.writes.is_blocked(path)
    }

    pub(super) fn advance_save(
        &mut self,
        completion: save::Completion,
    ) -> Option<DocumentSavedEventResult> {
        let result = match completion {
            save::Completion::Write(result) => result,
            save::Completion::Stage(update) => {
                self.redraw().request();
                match update.and_then(|update| update.apply(self)) {
                    Ok(progress) => {
                        self.saves.retain(progress);
                        return None;
                    }
                    Err(save::SaveError::Canceled) => {
                        self.cancel_after_writes();
                        return None;
                    }
                    Err(error) => {
                        let message = format!("Async job failed: {error}");
                        Err(anyhow::Error::new(error).context(message))
                    }
                }
            }
        };
        if result.is_err() {
            self.cancel_after_writes();
        }
        Some(result)
    }

    /// The shared successful-write completion path, including write-and-quit.
    /// The event describes the written text, not edits made after submission.
    pub fn complete_document_write(&mut self, event: &crate::document::DocumentSavedEvent) {
        if let Some(doc) = self.document_mut(event.doc_id) {
            log::debug!(
                "document {:?} saved with revision {}",
                doc.path(),
                event.revision
            );
            doc.set_last_saved_revision(event.revision, event.save_time);
            self.set_doc_path(event.doc_id, &event.path);
            if let Some(doc) = self.document_mut(event.doc_id) {
                doc.breakpoint_saved_text = Some(event.text.clone());
            }
            if self
                .document(event.doc_id)
                .is_some_and(|doc| doc.text() == &event.text)
            {
                self.debugger_source_saved(&event.path);
            }
        } else {
            self.debugger_closed_source_written(event);
        }
        if let Some(reservation) = &event.reservation {
            reservation.release();
        }
        self.events()
            .clone()
            .dispatch(crate::events::DocumentDidSave {
                editor: self,
                write: event,
            })
            .report_to(self.status_sender());
    }

    /// Run after accepted saves and writes complete. Frontends with additional
    /// required work can use defer_after_writes until that work finishes too.
    pub fn after_writes(&mut self, action: save::AfterWrites) -> anyhow::Result<()> {
        if self.has_pending_writes() {
            self.defer_after_writes(action);
            Ok(())
        } else {
            action(self)
        }
    }

    /// Retain a write barrier while additional frontend-owned required work runs.
    pub fn defer_after_writes(&mut self, action: save::AfterWrites) {
        self.saves.after_writes.push_back(action);
    }

    pub fn cancel_after_writes(&mut self) {
        self.saves.after_writes.clear();
    }

    /// Run ready write barriers once additional frontend-owned work is complete.
    pub fn run_after_writes(&mut self) {
        while !self.has_pending_writes() {
            let Some(action) = self.saves.after_writes.pop_front() else {
                break;
            };
            if let Err(error) = action(self) {
                self.cancel_after_writes();
                self.set_error(|| error.to_string());
                break;
            }
        }
    }

    /// Drain accepted saves and writes, preserving the first error while all
    /// remaining operations finish. Servers requiring reverse requests need an
    /// event pump using wait_event instead, so those requests can be dispatched.
    pub async fn flush_writes(&mut self) -> anyhow::Result<()> {
        let mut first_error = None;
        while self.has_pending_writes() {
            let Some(completion) = save::next(&mut self.writes, &mut self.saves).await else {
                anyhow::bail!("save queue closed with unfinished writes");
            };
            let Some(result) = self.advance_save(completion) else {
                continue;
            };
            match result {
                Ok(event) => self.complete_document_write(&event),
                Err(error) => {
                    self.set_error(|| error.to_string());
                    first_error.get_or_insert(error);
                }
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}
