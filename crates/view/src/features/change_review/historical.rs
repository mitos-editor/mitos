//! Fixed historical inputs. Repository reads and parsing share the review worker budget.
use super::{decode, source::LanguageContext, Review, ReviewSource};
use crate::{
    editor::Action, features::source_documents::SourceDocumentKey, Document, DocumentId, Editor,
};
use anyhow::{ensure, Result};
use editor_core::Rope;
use std::{path::PathBuf, sync::Arc};
#[cfg(feature = "git")]
use vcs::operations::{history::RevisionFile, GitRepository};

#[derive(Clone)]
enum Input {
    #[cfg(feature = "git")]
    Revisions {
        repository: GitRepository,
        before: Option<RevisionFile>,
        after: Option<RevisionFile>,
        buffer: Option<Rope>,
    },
    Snapshot(Arc<vcs::Comparison>),
    #[cfg(feature = "git")]
    Stash {
        repository: vcs::operations::GitRepository,
        entry: vcs::operations::StashEntry,
        file: vcs::operations::StashFile,
    },
}

/// An immutable comparison whose completion belongs to its native document.
#[derive(Clone)]
pub struct HistoricalReviewRequest {
    pub(super) path: PathBuf,
    pub(super) workspace: PathBuf,
    pub(super) label: String,
    pub(super) context: LanguageContext,
    before_path: PathBuf,
    before_label: String,
    after_label: String,
    before_context: LanguageContext,
    trusted: bool,
    input: Input,
    worker: Arc<tokio::sync::Semaphore>,
}

/// A bounded historical preview that can be reused by a native review document.
pub struct HistoricalReviewSnapshot {
    pub source: Arc<ReviewSource>,
    pub review: Arc<Review>,
    pub(super) request: HistoricalReviewRequest,
}

impl HistoricalReviewRequest {
    /// Capture preloaded immutable sources from any VCS provider.
    pub fn comparison(
        editor: &Editor,
        path: PathBuf,
        workspace: PathBuf,
        label: String,
        comparison: vcs::Comparison,
    ) -> Self {
        Self {
            context: LanguageContext::historical(editor, &path),
            worker: editor.handlers.change_review.worker.clone(),
            before_context: LanguageContext::historical(editor, &path),
            before_path: path.clone(),
            before_label: label.clone(),
            after_label: label.clone(),
            trusted: editor
                .workspace_trust
                .query(&workspace, workspace::trust::TrustQuery::Git)
                .is_trusted(),
            path,
            workspace,
            label,
            input: Input::Snapshot(Arc::new(comparison)),
        }
    }

    #[cfg(feature = "git")]
    pub fn stash(
        editor: &Editor,
        repository: vcs::operations::GitRepository,
        entry: vcs::operations::StashEntry,
        file: vcs::operations::StashFile,
    ) -> Self {
        let path = repository.root().join(file.path());
        let workspace = repository.root().to_owned();
        Self {
            context: LanguageContext::historical(editor, &path),
            worker: editor.handlers.change_review.worker.clone(),
            before_context: LanguageContext::historical(editor, &path),
            before_path: path.clone(),
            before_label: format!("{}^1", &entry.id()[..12]),
            after_label: format!("{} {}", &entry.id()[..12], file.layer().label()),
            label: format!("{} {}", &entry.id()[..12], file.layer().label()),
            trusted: editor
                .workspace_trust
                .query(&workspace, workspace::trust::TrustQuery::Git)
                .is_trusted(),
            path,
            workspace,
            input: Input::Stash {
                repository,
                entry,
                file,
            },
        }
    }

    #[cfg(feature = "git")]
    pub fn revisions(
        editor: &Editor,
        repository: GitRepository,
        before: Option<RevisionFile>,
        after: Option<RevisionFile>,
    ) -> Result<Self> {
        ensure!(
            before.is_some() || after.is_some(),
            "A historical file is required"
        );
        let endpoint = after.as_ref().or(before.as_ref()).unwrap();
        let path = repository.root().join(endpoint.path());
        let before_path = before
            .as_ref()
            .map_or_else(|| path.clone(), |file| repository.root().join(file.path()));
        let before_label = before
            .as_ref()
            .map_or("empty", |file| file.revision.short())
            .to_owned();
        let after_label = after
            .as_ref()
            .map_or("deleted", |file| file.revision.short())
            .to_owned();
        let workspace = repository.root().to_owned();
        Ok(Self {
            context: LanguageContext::historical(editor, &path),
            worker: editor.handlers.change_review.worker.clone(),
            before_context: LanguageContext::historical(editor, &before_path),
            before_path,
            trusted: editor
                .workspace_trust
                .query(&workspace, workspace::trust::TrustQuery::Git)
                .is_trusted(),
            label: format!("{before_label} → {after_label}"),
            before_label,
            after_label,
            path,
            workspace,
            input: Input::Revisions {
                repository,
                before,
                after,
                buffer: None,
            },
        })
    }

    #[cfg(feature = "git")]
    pub fn against_buffer(
        editor: &Editor,
        repository: GitRepository,
        before: RevisionFile,
        buffer: DocumentId,
    ) -> Result<Self> {
        let doc = editor
            .document(buffer)
            .ok_or_else(|| anyhow::anyhow!("The original buffer has been closed"))?;
        ensure!(!doc.is_binary(), "A text buffer is required");
        let path = doc
            .path()
            .ok_or_else(|| anyhow::anyhow!("The original file buffer is unavailable"))?
            .to_owned();
        ensure!(
            doc.text().len() <= vcs::MAX_REVIEW_BYTES,
            "Buffer too large to compare (limit 10 MiB)"
        );
        let mut request = Self::revisions(editor, repository.clone(), Some(before.clone()), None)?;
        request.path = stdx::path::canonicalize_existing(&path);
        request.context = LanguageContext::capture(editor, &path);
        request.after_label = "buffer snapshot".into();
        request.label = format!("{} → buffer", before.revision.short());
        request.input = Input::Revisions {
            repository,
            before: Some(before),
            after: None,
            buffer: Some(doc.text().clone()),
        };
        Ok(request)
    }

    /// Refresh source language resources without replacing pinned revisions or captured buffer text.
    pub(super) fn refresh_context(&mut self, editor: &Editor) {
        self.context = LanguageContext::historical(editor, &self.path);
        #[cfg(feature = "git")]
        if matches!(
            &self.input,
            Input::Revisions {
                buffer: Some(_),
                ..
            }
        ) {
            self.context = LanguageContext::capture(editor, &self.path);
        }
        self.before_context = LanguageContext::historical(editor, &self.before_path);
    }

    /// Compare captured trust and language resources independently of the source key.
    pub fn same_context(&self, other: &Self) -> bool {
        self.trusted == other.trusted
            && self.context.current(&other.context)
            && self.before_context.current(&other.before_context)
    }

    /// Historical previews share the editor's bounded, cancellable review worker.
    pub async fn run(self, cancel: event::TaskHandle) -> Result<Arc<HistoricalReviewSnapshot>> {
        let worker = self.worker.clone();
        let check = cancel.clone();
        super::run_review(worker, cancel, move || {
            let (source, review) = self.compute(&|| check.is_canceled())?;
            ensure!(!check.is_canceled(), "Historical review canceled");
            Ok(Arc::new(HistoricalReviewSnapshot {
                source,
                review,
                request: self,
            }))
        })
        .await
    }

    pub(super) fn source_metadata(&self, before: bool) -> (PathBuf, String) {
        if before {
            (self.before_path.clone(), self.before_label.clone())
        } else {
            (self.path.clone(), self.after_label.clone())
        }
    }

    #[cfg(feature = "git")]
    fn source_key(&self, before_source: bool) -> Option<SourceDocumentKey> {
        if let Input::Revisions {
            repository,
            before,
            after,
            buffer,
        } = &self.input
        {
            // A captured buffer is a separate snapshot, even when its path and
            // revision label happen to match a committed endpoint.
            if !before_source && buffer.is_some() {
                return None;
            }
            let endpoint = if before_source { before } else { after }.as_ref()?;
            return Some(SourceDocumentKey::Revision {
                repository: repository.root().to_owned(),
                revision: endpoint.revision.clone(),
                path: endpoint.path().to_owned(),
            });
        }
        None
    }

    #[cfg(not(feature = "git"))]
    fn source_key(&self, _before_source: bool) -> Option<SourceDocumentKey> {
        None
    }

    fn document_source(&self, before: bool) -> HistoricalDocument {
        let (path, label) = self.source_metadata(before);
        HistoricalDocument {
            path,
            workspace: self.workspace.clone(),
            label,
            _task: event::TaskController::new(),
        }
    }

    pub(super) fn is_current(&self, editor: &Editor) -> bool {
        self.trusted
            == editor
                .workspace_trust
                .query(&self.workspace, workspace::trust::TrustQuery::Git)
                .is_trusted()
    }

    pub(super) fn compute(
        &self,
        canceled: &dyn Fn() -> bool,
    ) -> Result<(Arc<ReviewSource>, Arc<Review>)> {
        let source = self.source(canceled, false)?;
        let review = source.compute(canceled);
        ensure!(!canceled(), "Historical review canceled");
        Ok((source, review))
    }

    fn source(&self, canceled: &dyn Fn() -> bool, version_only: bool) -> Result<Arc<ReviewSource>> {
        ensure!(!canceled(), "Historical review canceled");
        let comparison: vcs::Comparison = match &self.input {
            #[cfg(feature = "git")]
            Input::Revisions {
                repository,
                before,
                after,
                ..
            } => vcs::Comparison {
                before: before
                    .as_ref()
                    .filter(|_| !version_only)
                    .map(|file| repository.read_revision_file(file, self.trusted))
                    .transpose()?
                    .unwrap_or_default(),
                after: after
                    .as_ref()
                    .map(|file| repository.read_revision_file(file, self.trusted))
                    .transpose()?
                    .unwrap_or_default(),
            },
            Input::Snapshot(comparison) => vcs::Comparison {
                before: if version_only {
                    Vec::new()
                } else {
                    comparison.before.clone()
                },
                after: comparison.after.clone(),
            },
            #[cfg(feature = "git")]
            Input::Stash {
                repository,
                entry,
                file,
            } => {
                if version_only {
                    vcs::Comparison {
                        before: Vec::new(),
                        after: repository.read_stash_version(entry, file, self.trusted)?,
                    }
                } else {
                    repository.read_stash_file(entry, file, self.trusted)?
                }
            }
        };
        ensure!(!canceled(), "Historical review canceled");
        // Historical encodings are detected from the historical bytes, independently of today's file.
        let after = {
            #[cfg(feature = "git")]
            if let Input::Revisions {
                buffer: Some(buffer),
                ..
            } = &self.input
            {
                buffer.clone()
            } else {
                decode(&comparison.after, None)?
            }
            #[cfg(not(feature = "git"))]
            decode(&comparison.after, None)?
        };
        let source = Arc::new(
            ReviewSource::new(
                decode(&comparison.before, None)?,
                after,
                None,
                self.context.clone(),
            )
            .with_before_context(self.before_context.clone()),
        );
        Ok(source)
    }
}

pub(crate) struct HistoricalDocument {
    pub path: PathBuf,
    pub workspace: PathBuf,
    pub label: String,
    _task: event::TaskController,
}

impl Editor {
    /// Open the exact combined commit preview as a named, pathless buffer.
    #[cfg(feature = "git")]
    pub fn open_commit_preview(
        &mut self,
        revision: &vcs::operations::history::RevisionId,
        text: String,
        action: Action,
    ) -> DocumentId {
        let doc = Document::from(
            text.into(),
            None,
            self.config.clone(),
            self.syn_loader.load_full(),
        )
        .with_readonly_name(format!("Commit {}", revision.short()));
        self.new_file_from_document(action, doc)
    }

    pub(super) fn open_historical_source(
        &mut self,
        request: HistoricalReviewRequest,
        source: Arc<ReviewSource>,
        action: Action,
        before: bool,
    ) -> DocumentId {
        let (id, created) =
            self.open_source_document(request.source_key(before), action, |editor| {
                let mut doc = Document::from(
                    source.text(before).clone(),
                    None,
                    editor.config.clone(),
                    source.loader(),
                );
                doc.set_historical(request.document_source(before));
                doc
            });
        if !created {
            // A ready diff side can finish an already loading revision buffer.
            // Replacing its origin cancels that older load before it can publish.
            self.replace_source_document_content(id, source.text(before), true)
                .expect("historical publication uses immutable source text");
            let doc = self.document_mut(id).unwrap();
            doc.set_historical(request.document_source(before));
        }
        // Registration schedules ordinary syntax initialization. Install the
        // prepared snapshot afterward, canceling that redundant parse.
        source.initialize_document(self.document_mut(id).unwrap(), before);
        id
    }
}

impl Editor {
    /// Open a loading source buffer immediately; completion only updates this owner.
    pub fn open_historical_version(
        &mut self,
        request: HistoricalReviewRequest,
        action: Action,
    ) -> DocumentId {
        let mut origin = request.document_source(false);
        let cancel = origin._task.restart();
        let (id, created) =
            self.open_source_document(request.source_key(false), action, |editor| {
                let mut doc = Document::from(
                    Rope::from("Loading historical version…\n"),
                    None,
                    editor.config.clone(),
                    editor.syn_loader.load_full(),
                );
                doc.set_historical(origin);
                doc
            });
        if !created {
            return id;
        }
        let old = self.document(id).unwrap().snapshot();
        let worker = self.handlers.change_review.worker.clone();
        let callbacks = self.callback_sender().clone();
        let check = cancel.clone();
        let before = old.text().clone();
        tokio::spawn(async move {
            let captured = request.clone();
            let result = super::run_review(worker, cancel.clone(), move || {
                let source = captured.source(&|| check.is_canceled(), true)?;
                source.prepare_syntax(&|| check.is_canceled());
                ensure!(!check.is_canceled(), "Historical source canceled");
                let transaction = text_diff::compare_ropes(&before, source.after());
                Ok((source, transaction))
            })
            .await;
            if cancel.is_canceled() {
                return;
            }
            callbacks
                .send(move |editor| {
                    if cancel.is_canceled() {
                        return;
                    }
                    let result = if request.is_current(editor) {
                        result
                    } else {
                        Err(anyhow::anyhow!(
                            "Workspace trust changed; reopen this historical version"
                        ))
                    };
                    let Some(doc) = editor.document(id) else {
                        return;
                    };
                    if !old.is_current(&doc.buffer) {
                        return;
                    }
                    if result.is_err() {
                        editor.forget_source_document(id);
                    }
                    let doc = editor.document_mut(id).unwrap();
                    let (source, transaction) = match result {
                        Ok((source, transaction)) => (Some(source), transaction),
                        Err(error) => {
                            let text = format!("Cannot open historical version: {error}\n");
                            (
                                None,
                                editor_core::Transaction::change(
                                    doc.text(),
                                    [(0, doc.text().len_chars(), Some(text.into()))].into_iter(),
                                ),
                            )
                        }
                    };
                    doc.replace_readonly_content(transaction.changes(), true)
                        .expect("historical publication uses the captured snapshot");
                    if let Some(source) = source {
                        source.initialize_document(doc, false);
                    }
                    editor.redraw().request();
                })
                .await;
        });
        id
    }
}

#[cfg(test)]
mod source_tests {
    use super::*;
    use crate::{document::DocumentKind, editing::tests::document_and_view};

    #[cfg(feature = "git")]
    #[tokio::test]
    async fn ready_diff_source_completes_a_loading_revision_in_place() {
        let (mut editor, directory) = crate::editor::tests::editor("#[|]#");
        let repository_path = directory.path().join("repository");
        let output = std::process::Command::new("git")
            .args(["init", "--quiet"])
            .arg(&repository_path)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let repository = GitRepository::discover(&repository_path).unwrap();
        let endpoint = RevisionFile::new(
            vcs::operations::history::RevisionId::parse(&"1".repeat(40)).unwrap(),
            "source.rs".into(),
        )
        .unwrap();
        let request =
            HistoricalReviewRequest::revisions(&editor, repository, None, Some(endpoint)).unwrap();
        let source = Arc::new(ReviewSource::new(
            Rope::new(),
            Rope::from("fn historical() {}\n"),
            None,
            LanguageContext::historical(&editor, &request.path),
        ));
        // Keep the repository read queued until the ready diff side supersedes it.
        let worker = editor.handlers.change_review.worker.clone();
        let permit = worker.acquire_owned().await.unwrap();
        let loading = editor.open_historical_version(request.clone(), Action::Load);
        assert!(editor
            .document(loading)
            .unwrap()
            .historical()
            .unwrap()
            ._task
            .is_running());
        let ready = editor.open_historical_source(request, source, Action::Replace, false);
        assert_eq!(ready, loading);
        let doc = editor.document(ready).unwrap();
        assert_eq!(doc.text().to_string(), "fn historical() {}\n");
        assert!(!doc.historical().unwrap()._task.is_running());
        assert!(doc.path().is_none() && doc.uri().is_none());
        drop(permit);
        tokio::task::yield_now().await;
        assert_eq!(
            editor.document(ready).unwrap().text().to_string(),
            "fn historical() {}\n"
        );
    }

    #[tokio::test]
    async fn revision_origin_controls_language_display_and_immutable_content() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("deleted.rs");
        let (mut doc, _) = document_and_view("#[|fn historical() {}]#\n");
        doc.set_historical(HistoricalDocument {
            path: path.clone(),
            workspace: directory.path().to_owned(),
            label: "abc123".into(),
            _task: event::TaskController::new(),
        });
        let loader = language::syntax::Loader::new(
            toml::from_str(
                "[[language]]\nname = 'rust'\nscope = 'source.rust'\nfile-types = ['rs']",
            )
            .unwrap(),
            loader::syntax::Resources::default(),
        )
        .unwrap();
        assert_eq!(
            doc.detect_language_config(&loader).unwrap().language_id,
            "rust"
        );
        assert!(
            !path.exists(),
            "language detection must use historical source metadata"
        );
        assert_eq!(doc.source_path(), Some(path.as_path()));
        assert_eq!(doc.workspace_root(), directory.path());
        assert_eq!(doc.display_metadata().kind, DocumentKind::Revision);
        assert_eq!(doc.display_name(), "deleted.rs [abc123]");
        assert!(doc.review().is_none());
        assert!(doc.path().is_none() && doc.uri().is_none() && doc.url().is_none());
        assert!(doc.is_content_readonly() && doc.is_readonly() && !doc.is_modified());
        doc.set_path(Some(&path));
        assert!(doc.path().is_none());
        let edit =
            editor_core::Transaction::change(doc.text(), [(0, 0, Some("edit".into()))].into_iter());
        assert!(doc.apply(edit.changes()).is_err());
        assert!(doc.save(Some(path.clone()), true).is_err());
        assert!(!path.exists());
        // Replacing an origin cannot leave historical metadata alongside a virtual source.
        let doc = doc.with_readonly_name("Adapter source".into());
        assert!(doc.historical().is_none() && doc.source_path().is_none());
        assert_eq!(doc.display_metadata().kind, DocumentKind::Virtual);
        assert_eq!(doc.display_name(), "Adapter source");
        assert!(doc.detect_language_config(&loader).is_none());
    }
}
