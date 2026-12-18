//! Immutable comparison capture and background work shared by frontends.

use anyhow::{ensure, Context, Result};
use editor_core::{
    encoding::{self, Encoding},
    Rope,
};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};
use text_diff::MAX_REVIEW_BYTES;
use vcs::{ComparisonKind, FileStatus};

use crate::{DocumentId, Editor};

pub use text_diff::{Review, ReviewLine, ReviewLineKind};

mod document;
mod live;
mod source;
pub(crate) use live::{
    handle_file_events, has_live_reviews, invalidate, poll, Handler, ReviewTrigger,
};
pub(crate) mod historical;
pub use document::ReviewDocument;
pub use historical::{HistoricalReviewRequest, HistoricalReviewSnapshot};
use source::LanguageContext;
pub use source::ReviewSource;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReviewComparison {
    Staged,
    /// Immutable historical sources, independent of today's index and working tree.
    Historical,
    #[default]
    Unstaged,
    Buffer,
    /// HEAD compared with the current editor buffer, including unsaved edits.
    Head,
    /// HEAD compared with the saved working file, independent of open buffers.
    HeadToWorktree,
    /// An arbitrary file on disk compared with the current editor buffer.
    Files,
}

impl ReviewComparison {
    pub fn name(self) -> &'static str {
        match self {
            Self::Historical => "revision",
            Self::Staged => "staged",
            Self::Unstaged => "unstaged",
            Self::Buffer => "buffer",
            Self::Head | Self::HeadToWorktree => "HEAD",
            Self::Files => "files",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Historical => "Historical comparison",
            Self::Staged => "Staged · HEAD → index",
            Self::Unstaged => "Unstaged · index → working tree",
            Self::Buffer => "Unsaved · index → buffer",
            Self::Head => "Changes · HEAD → buffer",
            Self::HeadToWorktree => "Changes · HEAD → working tree",
            Self::Files => "File comparison",
        }
    }

    fn uses_buffer(self) -> bool {
        matches!(self, Self::Buffer | Self::Head | Self::Files)
    }
}

/// Capture is cheap: materialization, repository reads and differencing run off-thread.
#[derive(Clone)]
pub struct ReviewRequest {
    worker: Arc<tokio::sync::Semaphore>,
    input: ReviewInput,
    path: PathBuf,
    prefer_conflicts: bool,
    comparison: ReviewComparison,
    buffer: Option<Rope>,
    document: Option<(DocumentId, i32)>,
    encoding: Option<&'static Encoding>,
    workspace: PathBuf,
    context: LanguageContext,
}

#[derive(Clone)]
enum ReviewInput {
    Repository(RepositoryInput),
    Files(FileInput),
}

#[derive(Clone)]
struct RepositoryInput {
    providers: vcs::DiffProviderRegistry,
    status: FileStatus,
    fresh_status: bool,
    trust_full: bool,
}

#[derive(Clone)]
struct FileInput {
    base: PathBuf,
    base_context: LanguageContext,
    binary_buffer: bool,
}

impl ReviewInput {
    fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Repository(a), Self::Repository(b)) => {
                a.status == b.status
                    && a.fresh_status == b.fresh_status
                    && a.trust_full == b.trust_full
            }
            (Self::Files(a), Self::Files(b)) => {
                a.base == b.base
                    && a.base_context.current(&b.base_context)
                    && a.binary_buffer == b.binary_buffer
            }
            _ => false,
        }
    }
}

fn repository_trusted(editor: &Editor, workspace: &Path) -> bool {
    editor
        .workspace_trust
        .query(workspace, workspace::trust::TrustQuery::Git)
        .is_trusted()
}

#[derive(PartialEq, Eq)]
struct FileStamp {
    modified: SystemTime,
    len: u64,
    symlink: bool,
}

type RepositoryStamp = Vec<(PathBuf, Option<FileStamp>)>;

/// Picker previews can present unresolved source text without computing a diff.
pub enum ReviewContent {
    Diff(Arc<Review>),
    Conflict(Arc<super::conflicts::ConflictPresentation>),
}

fn repository_stamp(paths: impl IntoIterator<Item = PathBuf>) -> RepositoryStamp {
    paths
        .into_iter()
        .map(|path| {
            // Match native event spellings without following a symlink leaf.
            let path = path.parent().zip(path.file_name()).map_or_else(
                || path.clone(),
                |(parent, name)| stdx::path::canonicalize_existing(parent).join(name),
            );
            let stamp = std::fs::symlink_metadata(&path).ok().and_then(|metadata| {
                Some(FileStamp {
                    modified: metadata.modified().ok()?,
                    len: metadata.len(),
                    symlink: metadata.file_type().is_symlink(),
                })
            });
            (path, stamp)
        })
        .collect()
}

/// A bounded review and the metadata used to avoid repeating unchanged comparisons.
pub struct ReviewSnapshot {
    pub content: ReviewContent,
    pub source: Arc<ReviewSource>,
    stamp: RepositoryStamp,
    request: ReviewRequest,
}

impl ReviewSnapshot {
    pub fn diff(&self) -> Result<Arc<Review>> {
        match &self.content {
            ReviewContent::Diff(review) => Ok(review.clone()),
            ReviewContent::Conflict(_) => anyhow::bail!("Conflict preview is not a diff"),
        }
    }

    pub fn affected_by(&self, path: &std::path::Path) -> bool {
        self.stamp
            .iter()
            .any(|(watched, _)| watched == path || watched.starts_with(path))
    }
}

impl ReviewRequest {
    pub fn new(
        editor: &Editor,
        status: &FileStatus,
        comparison: ReviewComparison,
        workspace: &Path,
    ) -> Self {
        Self::capture(
            editor,
            status.path(),
            comparison,
            workspace,
            |workspace, _| {
                ReviewInput::Repository(RepositoryInput {
                    providers: editor.diff_providers.clone(),
                    status: status.clone(),
                    fresh_status: false,
                    trust_full: repository_trusted(editor, workspace),
                })
            },
        )
    }

    fn for_files(editor: &Editor, base: &Path, path: &Path) -> Self {
        Self::capture(
            editor,
            path,
            ReviewComparison::Files,
            editor.workspace().root(),
            |_, document| {
                ReviewInput::Files(FileInput {
                    base: base.to_owned(),
                    base_context: LanguageContext::historical(editor, base),
                    binary_buffer: document.is_some_and(crate::Document::is_binary),
                })
            },
        )
    }

    fn capture(
        editor: &Editor,
        path: &Path,
        comparison: ReviewComparison,
        workspace: &Path,
        input: impl FnOnce(&Path, Option<&crate::Document>) -> ReviewInput,
    ) -> Self {
        let document = editor.document_by_path(path);
        let workspace = document.map_or(workspace, |doc| doc.workspace_root());
        Self {
            worker: editor.handlers.change_review.worker.clone(),
            input: input(workspace, document),
            path: path.to_owned(),
            prefer_conflicts: false,
            comparison,
            buffer: comparison
                .uses_buffer()
                .then(|| document.map(|doc| doc.text().clone()))
                .flatten(),
            document: document.map(|doc| (doc.id(), doc.version())),
            encoding: document.map(|doc| doc.encoding()),
            workspace: workspace.to_owned(),
            context: LanguageContext::capture(editor, path),
        }
    }

    /// Prefer structured conflict sections for this picker preview only.
    pub fn with_conflict_preview(mut self) -> Self {
        self.prefer_conflicts = true;
        self
    }

    /// Re-resolve renames and conflicts when opening directly or refreshing.
    pub fn with_fresh_status(mut self) -> Self {
        if let ReviewInput::Repository(input) = &mut self.input {
            input.fresh_status = true;
        }
        self
    }

    fn refresh(&self, editor: &Editor) -> Self {
        match &self.input {
            ReviewInput::Repository(input) => {
                Self::new(editor, &input.status, self.comparison, &self.workspace)
                    .with_fresh_status()
            }
            ReviewInput::Files(input) => Self::for_files(editor, &input.base, &self.path),
        }
    }

    fn file_base(&self) -> Option<&Path> {
        match &self.input {
            ReviewInput::Files(input) => Some(&input.base),
            ReviewInput::Repository(_) => None,
        }
    }

    pub fn is_current(&self, editor: &Editor) -> bool {
        let document = editor.document_by_path(&self.path);
        let input_is_current = match &self.input {
            ReviewInput::Repository(input) => {
                input.trust_full == repository_trusted(editor, &self.workspace)
            }
            ReviewInput::Files(input) => {
                input.binary_buffer == document.is_some_and(crate::Document::is_binary)
                    && input
                        .base_context
                        .current(&LanguageContext::historical(editor, &input.base))
            }
        };
        self.context.is_current(editor, &self.path)
            && self.encoding == document.map(|doc| doc.encoding())
            && input_is_current
            && (!self.comparison.uses_buffer()
                || self.document == document.map(|doc| (doc.id(), doc.version())))
    }

    pub fn same_target(&self, other: &Self) -> bool {
        self.prefer_conflicts == other.prefer_conflicts
            && self.path == other.path
            && self.input.same_target(&other.input)
            && self.encoding == other.encoding
            && self.context.current(&other.context)
            && self.comparison == other.comparison
            && (!self.comparison.uses_buffer() || self.document == other.document)
    }

    fn stamp(&self) -> RepositoryStamp {
        let mut paths = Vec::new();
        match &self.input {
            ReviewInput::Repository(input) => {
                paths.push(self.path.clone());
                let directory = self
                    .path
                    .parent()
                    .and_then(|path| path.ancestors().find(|path| path.is_dir()))
                    .unwrap_or(&self.workspace);
                paths.extend(
                    input
                        .providers
                        .repository_watches(directory, input.trust_full)
                        .paths,
                );
                paths.extend(
                    directory
                        .ancestors()
                        .map(|path| path.join(".gitattributes")),
                );
                for change in [&input.status.staged, &input.status.unstaged]
                    .into_iter()
                    .flatten()
                {
                    if let vcs::FileChange::Renamed { from_path, .. } = change {
                        paths.push(from_path.clone());
                    }
                }
            }
            ReviewInput::Files(input) => {
                for path in comparison_source_paths([&input.base, &self.path]) {
                    paths.push(path.to_owned());
                    paths.push(stdx::path::canonicalize_existing(path));
                }
            }
        }
        paths.sort();
        paths.dedup();
        repository_stamp(paths)
    }

    /// Polling checks small metadata before decoding or diffing file contents again.
    pub fn compute_cached(
        &self,
        previous: Option<Arc<ReviewSnapshot>>,
    ) -> Result<Arc<ReviewSnapshot>> {
        self.compute_cached_cancellable(previous, &|| false)
    }

    pub fn compute_cached_cancellable(
        &self,
        previous: Option<Arc<ReviewSnapshot>>,
        canceled: &dyn Fn() -> bool,
    ) -> Result<Arc<ReviewSnapshot>> {
        ensure!(!canceled(), "Diff preview canceled");
        let stamp = self.stamp();
        if let Some(previous) = previous
            && previous.stamp == stamp
            && previous.request.same_target(self)
        {
            return Ok(previous);
        }
        let source = Arc::new(self.source()?);
        ensure!(!canceled(), "Diff preview canceled");
        let conflicts = self
            .prefer_conflicts
            .then(|| super::conflicts::ConflictPresentation::new(source.after()));
        let content = if let Some(conflicts) = conflicts.filter(|conflicts| conflicts.active()) {
            ReviewContent::Conflict(Arc::new(conflicts))
        } else {
            ReviewContent::Diff(source.compute(canceled))
        };
        if matches!(&content, ReviewContent::Conflict(_)) {
            source.prepare_syntax(canceled);
        }
        ensure!(!canceled(), "Diff preview canceled");
        ensure!(
            stamp == self.stamp(),
            "Source changed while loading the diff; refreshing will retry"
        );
        Ok(Arc::new(ReviewSnapshot {
            content,
            source,
            stamp,
            request: self.clone(),
        }))
    }

    pub fn compute(&self) -> Result<Arc<Review>> {
        Ok(self.source()?.compute(&|| false))
    }

    /// Run under the editor's bounded review budget, shared with hunk and
    /// historical reads. Canceling a running read retains its permit until exit.
    pub async fn run(
        self: Arc<Self>,
        previous: Option<Arc<ReviewSnapshot>>,
        cancel: event::TaskHandle,
    ) -> Result<Arc<ReviewSnapshot>> {
        let worker = self.worker.clone();
        let check = cancel.clone();
        run_review(worker, cancel, move || {
            self.compute_cached_cancellable(previous, &|| check.is_canceled())
        })
        .await
    }

    fn source(&self) -> Result<ReviewSource> {
        if let Some(buffer) = &self.buffer {
            ensure!(
                buffer.len() <= MAX_REVIEW_BYTES,
                "Buffer too large to review (limit 10 MiB)"
            );
        }
        let input = match &self.input {
            ReviewInput::Repository(input) => input,
            ReviewInput::Files(input) => {
                ensure!(!input.binary_buffer, "Binary file: text diff unavailable");
                let before = read_file(&input.base)?;
                let after = match &self.buffer {
                    Some(buffer) => buffer.clone(),
                    None => read_file(&self.path)?,
                };
                return Ok(ReviewSource::new(before, after, None, self.context.clone())
                    .with_before_context(input.base_context.clone()));
            }
        };
        let kind = match self.comparison {
            ReviewComparison::Historical => {
                anyhow::bail!("Historical sources require a captured revision")
            }
            ReviewComparison::Staged => ComparisonKind::Staged,
            ReviewComparison::Buffer if self.buffer.is_some() => ComparisonKind::Index,
            ReviewComparison::Buffer => ComparisonKind::Unstaged,
            ReviewComparison::Unstaged => ComparisonKind::Unstaged,
            ReviewComparison::Head if self.buffer.is_some() => ComparisonKind::Head,
            ReviewComparison::Head | ReviewComparison::HeadToWorktree => {
                ComparisonKind::HeadToWorktree
            }
            ReviewComparison::Files => anyhow::bail!("File comparisons require two paths"),
        };
        let comparison = if input.fresh_status {
            input
                .providers
                .read_current_comparison(&input.status, kind, input.trust_full)?
        } else {
            input
                .providers
                .read_comparison(&input.status, kind, input.trust_full)?
        };
        let before = decode(&comparison.before, self.encoding)?;
        let after = match &self.buffer {
            Some(buffer) => buffer.clone(),
            None => decode(&comparison.after, self.encoding)?,
        };
        Ok(ReviewSource::new(before, after, None, self.context.clone()))
    }
}

const EMPTY_COMPARISON_PATH: &str = "/dev/null";

/// Preserve Git's missing-side operand before resolving paths against the working directory.
pub fn resolve_file_comparison_path(path: &Path) -> PathBuf {
    let bytes = path.as_os_str().as_encoded_bytes();
    if is_empty_comparison_path(path)
        || (cfg!(windows)
            && (bytes.eq_ignore_ascii_case(b"NUL") || bytes.eq_ignore_ascii_case(br"\\.\NUL")))
    {
        return EMPTY_COMPARISON_PATH.into();
    }
    stdx::path::canonicalize(path)
}

fn is_empty_comparison_path(path: &Path) -> bool {
    path == Path::new(EMPTY_COMPARISON_PATH)
}

fn comparison_source_paths(paths: [&Path; 2]) -> impl Iterator<Item = &Path> {
    paths
        .into_iter()
        .filter(|path| !is_empty_comparison_path(path))
}

fn check_file(path: &Path) -> Result<()> {
    let metadata = path
        .metadata()
        .with_context(|| format!("Could not access {}", path.display()))?;
    ensure!(
        metadata.is_file(),
        "Expected a regular file: {}",
        path.display()
    );
    Ok(())
}

fn read_file(path: &Path) -> Result<Rope> {
    if is_empty_comparison_path(path) {
        return Ok(Rope::new());
    }
    check_file(path)?;
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| {
            file.take(MAX_REVIEW_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .with_context(|| format!("Could not read {}", path.display()))?;
    decode(&bytes, None)
}

fn decode(bytes: &[u8], encoding: Option<&'static Encoding>) -> Result<Rope> {
    ensure!(
        bytes.len() <= MAX_REVIEW_BYTES,
        "File too large to review (limit 10 MiB)"
    );
    let explicitly_unicode = encoding
        .is_some_and(|encoding| encoding == encoding::UTF_16LE || encoding == encoding::UTF_16BE);
    ensure!(
        !stdx::file::has_binary_signature(bytes)
            && (explicitly_unicode || !stdx::file::is_binary(bytes)),
        "Binary file: text diff unavailable"
    );
    let (text, _, _) = text_io::from_reader(&mut &*bytes, encoding)?;
    ensure!(
        text.len() <= MAX_REVIEW_BYTES,
        "Decoded file too large to review (limit 10 MiB)"
    );
    Ok(text)
}

/// A hunk inspection belongs to the exact selection that requested it.
pub struct HunkReviewRequest {
    target: super::request::SelectionRequest,
    worker: Arc<tokio::sync::Semaphore>,
    providers: vcs::DiffProviderRegistry,
    path: std::path::PathBuf,
    workspace: std::path::PathBuf,
    trust_full: bool,
    text: Rope,
    encoding: &'static Encoding,
    line: usize,
    context: LanguageContext,
}

/// An inspected change and the exact editable source it can restore.
pub struct HunkReviewSnapshot {
    pub source: Arc<ReviewSource>,
    pub review: Arc<Review>,
    request: Arc<HunkReviewRequest>,
    stamp: RepositoryStamp,
}

impl HunkReviewSnapshot {
    /// Restore only the hunk at the captured cursor, including when nearby hunks
    /// share the popup's context. Repository and buffer changes invalidate it.
    pub fn restore(&self, editor: &mut Editor) -> Result<()> {
        ensure!(
            self.request.is_current(editor)
                && self.stamp == repository_stamp(self.stamp.iter().map(|(path, _)| path.clone())),
            "Change inspection is stale; inspect the change again before restoring"
        );
        let hunk = self
            .review
            .selected_hunk()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("There is no change at the inspected line"))?;
        let scrolloff = editor.config().scroll.padding;
        let (view, doc) = crate::current!(editor);
        restore_hunks(doc, view.id, self.source.text(true), [hunk])?;
        view.sync_changes(doc);
        view.ensure_cursor_in_view(doc, scrolloff);
        editor.set_status("Restored inspected change from HEAD");
        Ok(())
    }
}

/// Restore line hunks into an editable buffer as a single undoable operation.
/// Callers must validate that the hunks still describe this document snapshot.
pub fn restore_hunks(
    doc: &mut crate::Document,
    view: crate::ViewId,
    base: &Rope,
    hunks: impl IntoIterator<Item = vcs::Hunk>,
) -> Result<usize> {
    use editor_core::{Tendril, Transaction};
    use stdx::rope::RopeExt as _;
    let text = doc.text().slice(..);
    let mut count = 0;
    let transaction = Transaction::change(
        doc.text(),
        hunks.into_iter().map(|hunk| {
            count += 1;
            let before = base.line_to_char_idx(hunk.before.start as usize)
                ..base.line_to_char_idx(hunk.before.end as usize);
            let replacement: Tendril = base.slice_chars(before).chunks().collect();
            (
                text.line_to_char_idx(hunk.after.start as usize),
                text.line_to_char_idx(hunk.after.end as usize),
                (!replacement.is_empty()).then_some(replacement),
            )
        }),
    );
    ensure!(count != 0, "There are no changes under any selection");
    crate::editing::apply(doc, &transaction, view)?;
    doc.commit_changes();
    Ok(count)
}

impl HunkReviewRequest {
    pub fn capture(editor: &Editor) -> Result<Self> {
        let (view, doc) = crate::current_ref!(editor);
        ensure!(
            !doc.is_binary(),
            "A text buffer is required to inspect a change"
        );
        let path = doc
            .path()
            .ok_or_else(|| {
                anyhow::anyhow!("Save this buffer to a path before inspecting Git changes")
            })?
            .to_owned();
        ensure!(
            doc.text().len() <= MAX_REVIEW_BYTES,
            "Buffer too large to review (limit 10 MiB)"
        );
        let cancel = editor.handlers.change_review.hunk.lock().restart();
        Ok(Self {
            target: super::request::SelectionRequest::new(doc, view.id, cancel, Vec::new()),
            worker: editor.handlers.change_review.worker.clone(),
            providers: editor.diff_providers.clone(),
            path: path.clone(),
            workspace: doc.workspace_root().to_owned(),
            trust_full: editor
                .workspace_trust
                .query(doc.workspace_root(), workspace::trust::TrustQuery::Git)
                .is_trusted(),
            text: doc.text().clone(),
            encoding: doc.encoding(),
            line: doc.cursor_line(view.id),
            context: LanguageContext::capture(editor, &path),
        })
    }

    pub fn is_current(&self, editor: &Editor) -> bool {
        self.context.is_current(editor, &self.path)
            && self.target.get(editor).is_some_and(|(view, doc)| {
                editor.tree.focus() == view.id && doc.encoding() == self.encoding
            })
            && editor
                .workspace_trust
                .query(&self.workspace, workspace::trust::TrustQuery::Git)
                .is_trusted()
                == self.trust_full
    }

    /// Serialize blocking hunk work per editor. Cancellation drops queued requests immediately;
    /// a running worker retains its permit until its blocking computation actually finishes.
    pub async fn run(self: Arc<Self>) -> Result<Arc<HunkReviewSnapshot>> {
        let worker = self.worker.clone();
        let cancel = self.target.cancel_handle().clone();
        run_review(worker, cancel, move || {
            let directory = self.path.parent().unwrap_or(&self.workspace);
            let mut paths = self
                .providers
                .repository_watches(directory, self.trust_full)
                .paths;
            paths.extend(
                directory
                    .ancestors()
                    .map(|path| path.join(".gitattributes")),
            );
            paths.push(self.path.clone());
            paths.sort();
            paths.dedup();
            let stamp = repository_stamp(paths);
            let (source, review) = self.compute_review()?;
            ensure!(
                stamp == repository_stamp(stamp.iter().map(|(path, _)| path.clone())),
                "Repository changed while inspecting the change; try again"
            );
            Ok(Arc::new(HunkReviewSnapshot {
                source,
                review,
                request: self,
                stamp,
            }))
        })
        .await
    }

    pub fn compute(&self) -> Result<Arc<Review>> {
        self.compute_review().map(|(_, review)| review)
    }

    pub fn compute_review(&self) -> Result<(Arc<ReviewSource>, Arc<Review>)> {
        ensure!(
            !self.target.cancel_handle().is_canceled(),
            "Change inspection cancelled"
        );
        let status = FileStatus {
            staged: None,
            unstaged: Some(vcs::FileChange::Modified {
                path: self.path.clone(),
            }),
        };
        let comparison =
            self.providers
                .read_comparison(&status, ComparisonKind::Head, self.trust_full)?;
        let source = Arc::new(ReviewSource::new(
            decode(&comparison.before, Some(self.encoding))?,
            self.text.clone(),
            Some(self.line),
            self.context.clone(),
        ));
        let review = source.compute(&|| self.target.cancel_handle().is_canceled());
        ensure!(
            !self.target.cancel_handle().is_canceled(),
            "Change inspection canceled"
        );
        Ok((source, review))
    }
}

async fn run_review<T: Send + 'static>(
    worker: Arc<tokio::sync::Semaphore>,
    cancel: event::TaskHandle,
    compute: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let work = async {
        let permit = worker.acquire_owned().await?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            compute()
        })
        .await?
    };
    event::cancelable_future(work, &cancel)
        .await
        .ok_or_else(|| anyhow::anyhow!("Change inspection canceled"))?
}

pub(crate) fn register_hooks(events: &event::EventHub, hooks: crate::handlers::DocumentHooks) {
    live::register_hooks(events, hooks);
    use crate::events::DocumentFocusLost;
    event::register_hook!(events => move |event: &mut DocumentFocusLost<'_>| {
        event.editor.handlers.change_review.hunk.lock().cancel();
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn canceled_hunk_workers_keep_their_permit_and_queued_work_is_discarded() {
        let worker = Arc::new(tokio::sync::Semaphore::new(1));
        let mut task = event::TaskController::new();
        let (started, running) = tokio::sync::oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let first = tokio::spawn(run_review(worker.clone(), task.restart(), move || {
            let _ = started.send(());
            blocked
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            Ok(())
        }));
        running.await.unwrap();
        let queued = tokio::spawn(run_review(
            worker.clone(),
            task.restart(),
            || -> Result<()> { panic!("canceled queued work must never start") },
        ));
        assert!(first.await.unwrap().is_err());
        assert_eq!(worker.available_permits(), 0);
        let current = task.restart();
        assert!(queued.await.unwrap().is_err());
        release.send(()).unwrap();
        assert_eq!(run_review(worker, current, || Ok(42)).await.unwrap(), 42);
    }
}
