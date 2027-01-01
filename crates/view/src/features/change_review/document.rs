//! Editor-owned review documents. Immutable comparison data is projected into
//! ordinary text so selections, search, layout, and split navigation stay native.

use stdx::rope::RopeExt as _;

use std::{ops::Range, path::Path, sync::Arc};

use anyhow::{ensure, Result};
use editor_core::{movement::Direction, Range as SelectionRange, Rope, Selection, Transaction};
use event::{TaskController, TaskHandle};
use text_diff::{ContextAction, ReviewContext, ReviewLine};

mod anchors;

use super::{run_review, Review, ReviewLineKind, ReviewRequest, ReviewSnapshot, ReviewSource};
use crate::{editor::Action, Document, DocumentId, Editor};

pub struct ReviewDocument {
    request: Request,
    review: Arc<Review>,
    source: Option<Arc<ReviewSource>>,
    task: TaskController,
    loading: bool,
    initialized: bool,
    instance: usize,
    context: ReviewContext,
    pending_context: Option<ReviewContext>,
    anchors: std::collections::HashMap<crate::ViewId, anchors::Anchors>,
    changes: RowChanges,
    observed: Option<Arc<Observed>>,
}

#[derive(Clone)]
enum Request {
    Live(ReviewRequest),
    Historical(super::HistoricalReviewRequest),
}
impl Request {
    fn path(&self) -> &Path {
        match self {
            Self::Live(r) => r.status.path(),
            Self::Historical(r) => &r.path,
        }
    }
    fn workspace(&self) -> &Path {
        match self {
            Self::Live(r) => &r.workspace,
            Self::Historical(r) => &r.workspace,
        }
    }
    fn comparison(&self) -> super::ReviewComparison {
        match self {
            Self::Live(r) => r.comparison,
            Self::Historical(_) => super::ReviewComparison::Historical,
        }
    }
    fn work(self, previous: Option<Arc<ReviewSnapshot>>, observed: Option<Arc<Observed>>) -> Work {
        match self {
            Self::Live(r) => Work::Read {
                request: Arc::new(r),
                previous,
                observed,
            },
            Self::Historical(r) => Work::Historical(Arc::new(r)),
        }
    }
}

struct Observed {
    request: Arc<ReviewRequest>,
    stamp: super::RepositoryStamp,
}

impl ReviewDocument {
    pub(crate) fn is_live(&self) -> bool {
        matches!(self.request, Request::Live(_))
    }

    pub(super) fn is_refreshing(&self) -> bool {
        self.task.is_running()
    }

    pub(super) fn affected_by(&self, path: &Path) -> bool {
        self.observed.as_ref().is_none_or(|observed| {
            observed
                .stamp
                .iter()
                .any(|(watched, _)| watched == path || watched.starts_with(path))
        })
    }

    pub fn revision_label(&self) -> Option<&str> {
        match &self.request {
            Request::Historical(r) => Some(&r.label),
            Request::Live(_) => None,
        }
    }

    pub fn instance(&self) -> usize {
        self.instance
    }
    pub fn path(&self) -> &Path {
        self.request.path()
    }
    pub fn workspace(&self) -> &Path {
        self.request.workspace()
    }
    pub fn comparison(&self) -> super::ReviewComparison {
        self.request.comparison()
    }
    pub fn review(&self) -> &Review {
        &self.review
    }
    pub fn is_loading(&self) -> bool {
        self.loading
    }
    pub fn source(&self) -> Option<&Arc<ReviewSource>> {
        self.source.as_ref()
    }
    pub fn row(&self, document_line: usize) -> Option<&ReviewLine> {
        self.review.lines.get(document_line)
    }
    /// Changed ranges in projected-row Unicode scalar coordinates, prepared by
    /// the worker so rendering never scans source prefixes to translate bytes.
    pub fn changes(&self, document_line: usize) -> Option<&[Range<usize>]> {
        self.changes.get(document_line)?.as_deref()
    }
}

enum Work {
    Historical(Arc<super::HistoricalReviewRequest>),
    Read {
        request: Arc<ReviewRequest>,
        previous: Option<Arc<ReviewSnapshot>>,
        observed: Option<Arc<Observed>>,
    },
    Snapshot(Arc<ReviewSource>),
}

type RowChanges = Vec<Option<Vec<Range<usize>>>>;

struct Projection {
    text: Rope,
    changes: RowChanges,
}

struct Computed {
    context: ReviewContext,
    limited: bool,
    source: Option<Arc<ReviewSource>>,
    observed: Option<Arc<Observed>>,
    review: Arc<Review>,
    transaction: Transaction,
    changes: RowChanges,
}

impl Work {
    /// Build the new review and its text changes off the editor thread.
    /// A metadata poll that finds the same inputs leaves the review alone.
    fn compute(
        self,
        before: &Rope,
        mut context: ReviewContext,
        cancel: &TaskHandle,
        on_change: impl FnOnce(),
    ) -> Result<Option<Computed>> {
        let mut observed = None;
        let result = match self {
            Work::Historical(request) => request.compute(&|| cancel.is_canceled()),
            Work::Read {
                request,
                previous,
                observed: previous_inputs,
            } => {
                let stamp = request.stamp();
                if previous_inputs.as_ref().is_some_and(|previous| {
                    previous.stamp == stamp && previous.request.same_target(&request)
                }) {
                    return Ok(None);
                }
                on_change();
                observed = Some(Arc::new(Observed {
                    request: request.clone(),
                    stamp,
                }));
                request
                    .compute_cached_cancellable(previous, &|| cancel.is_canceled())
                    .and_then(|snapshot| Ok((snapshot.source.clone(), snapshot.diff()?)))
            }
            Work::Snapshot(source) => {
                let review = source.compute(&|| cancel.is_canceled());
                Ok((source, review))
            }
        };
        let (source, review) = match result {
            Ok((source, review)) => (Some(source), review),
            Err(error) => (None, Arc::new(Review::notice(&error.to_string()))),
        };
        ensure!(!cancel.is_canceled(), "Review canceled");
        let mut limited = false;
        let review = if let Some(snap) = &source
            && !review.truncated
        {
            let projected = review.with_context(snap.text(true), snap.after(), &context);
            if projected.truncated {
                limited = true;
                context = ReviewContext::default();
                let fallback = review.with_context(snap.text(true), snap.after(), &context);
                if fallback.truncated {
                    review
                } else {
                    Arc::new(fallback)
                }
            } else {
                Arc::new(projected)
            }
        } else {
            review
        };
        let after = projection(&review);
        let transaction = text_diff::compare_ropes(before, &after.text);
        Ok(Some(Computed {
            context,
            limited,
            source,
            observed,
            review,
            transaction,
            changes: after.changes,
        }))
    }
}

impl Editor {
    /// Open an independent review in a regular editor view. No filesystem identity
    /// is assigned to the projection; the source remains a separate document.
    pub fn open_review(
        &mut self,
        request: ReviewRequest,
        action: Action,
        previous: Option<Arc<ReviewSnapshot>>,
    ) -> DocumentId {
        let request = Request::Live(request);
        let work = request.clone().work(previous, None);
        self.open_review_request(request, action, work)
    }

    pub fn open_historical_review(
        &mut self,
        request: super::HistoricalReviewRequest,
        action: Action,
    ) -> DocumentId {
        let request = Request::Historical(request);
        let work = request.clone().work(None, None);
        self.open_review_request(request, action, work)
    }

    /// Open the exact previewed sources without reading historical objects again.
    pub fn open_historical_snapshot(
        &mut self,
        snapshot: Arc<super::HistoricalReviewSnapshot>,
        action: Action,
    ) -> Result<DocumentId> {
        ensure!(
            snapshot.request.is_current(self),
            "Workspace trust changed; reload the historical preview"
        );
        let request = snapshot.request.clone();
        let work = Work::Snapshot(snapshot.source.clone());
        Ok(self.open_review_request(Request::Historical(request), action, work))
    }

    fn open_review_request(&mut self, request: Request, action: Action, work: Work) -> DocumentId {
        let review = Arc::new(Review::notice("Loading diff…"));
        let projection = projection(&review);
        let instance = self
            .documents()
            .filter_map(Document::review)
            .filter(|review| {
                review.path() == request.path()
                    && review.comparison() == request.comparison()
                    && review.revision_label()
                        == match &request {
                            Request::Historical(r) => Some(r.label.as_str()),
                            Request::Live(_) => None,
                        }
            })
            .map(ReviewDocument::instance)
            .max()
            .unwrap_or(0)
            + 1;
        let state = ReviewDocument {
            request,
            review: review.clone(),
            source: None,
            task: TaskController::new(),
            loading: true,
            initialized: false,
            instance,
            context: ReviewContext::default(),
            pending_context: None,
            anchors: Default::default(),
            changes: projection.changes,
            observed: None,
        };
        let mut doc = Document::from(
            projection.text,
            None,
            self.config.clone(),
            self.syn_loader.load_full(),
        );
        doc.set_review(state);
        let id = self.new_file_from_document(action, doc);
        self.events()
            .clone()
            .dispatch(crate::events::DocumentDidOpen {
                editor: self,
                doc: id,
            })
            .report_to(self.status_sender());
        self.start_review(id, work, None);
        // Pathless projections still need the source repository's metadata watches.
        self.refresh_vcs_watches();
        super::live::configure(self);
        id
    }

    /// Reproject the current snapshots without rereading Git or the worktree.
    pub fn change_review_context(&mut self, action: ContextAction) -> Result<()> {
        let (view, doc) = crate::current_ref!(self);
        let state = doc
            .review()
            .ok_or_else(|| anyhow::anyhow!("The current buffer is not a diff review"))?;
        // Repeated count changes can supersede an in-flight projection. Actions
        // targeting a specific row need the displayed gaps to be current.
        let mut context = match &state.pending_context {
            Some(pending)
                if matches!(
                    action,
                    ContextAction::Increase(_)
                        | ContextAction::Decrease(_)
                        | ContextAction::Set(_)
                        | ContextAction::Full
                ) =>
            {
                pending.clone()
            }
            _ if !state.loading => state.context.clone(),
            _ => anyhow::bail!("Wait for the review to finish loading"),
        };
        let source = state
            .source
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No source snapshot is available"))?;
        context
            .change(&state.review, doc.cursor_line(view.id), action)
            .map_err(anyhow::Error::msg)?;
        self.start_review(doc.id(), Work::Snapshot(source), Some(context));
        Ok(())
    }

    pub fn refresh_review(&mut self) -> Result<()> {
        let id = crate::current_ref!(self).0.document_id();
        ensure!(
            self.document(id).is_some_and(|doc| doc.review().is_some()),
            "The current buffer is not a diff review"
        );
        self.refresh_review_document(id, true);
        Ok(())
    }

    pub(super) fn refresh_scheduled_review(&mut self, id: DocumentId) {
        let Some(state) = self.document(id).and_then(Document::review) else {
            return;
        };
        if let Request::Historical(request) = &state.request {
            let mut updated = request.clone();
            updated.refresh_context(self);
            if request.same_context(&updated) {
                return;
            }
        }
        self.refresh_review_document(id, false);
    }

    fn refresh_review_document(&mut self, id: DocumentId, force: bool) {
        let state = self.document(id).and_then(Document::review).unwrap();
        let observed = (!force).then(|| state.observed.clone()).flatten();
        let request = match &state.request {
            Request::Live(request) => Request::Live(
                ReviewRequest::new(self, &request.status, state.comparison(), state.workspace())
                    .with_fresh_status(),
            ),
            // A refresh retries the exact captured objects and buffer snapshot.
            Request::Historical(request) => {
                let mut request = request.clone();
                request.refresh_context(self);
                Request::Historical(request)
            }
        };
        self.document_mut(id).unwrap().review_mut().unwrap().request = request.clone();
        self.start_review(id, request.work(None, observed), None);
    }

    fn start_review(&mut self, id: DocumentId, work: Work, pending_context: Option<ReviewContext>) {
        let doc = self.document_mut(id).unwrap();
        let old = doc.snapshot();
        let state = doc.review_mut().unwrap();
        let cancel = state.task.restart();
        state.pending_context = pending_context;
        let context = state
            .pending_context
            .as_ref()
            .unwrap_or(&state.context)
            .clone();
        // Metadata-only checks should not flash the loading status on every poll.
        state.loading = !matches!(&work, Work::Read { request, observed: Some(previous), .. }
            if previous.request.same_target(request));
        let request = state.request.clone();
        let loading = state.loading;
        let worker = self.handlers.change_review.worker.clone();
        let callbacks = self.callback_sender().clone();
        let check = cancel.clone();
        let on_change = {
            let callbacks = callbacks.clone();
            let cancel = cancel.clone();
            move || {
                if !loading {
                    callbacks.send_blocking(move |editor| {
                        if !cancel.is_canceled()
                            && let Some(state) =
                                editor.document_mut(id).and_then(|doc| doc.review_mut())
                        {
                            state.loading = true;
                            editor.redraw().request();
                        }
                    });
                }
            }
        };
        let before = old.text().clone();
        tokio::spawn(async move {
            let result = run_review(worker, cancel.clone(), move || {
                work.compute(&before, context, &check, on_change)
            })
            .await;
            if cancel.is_canceled() {
                return;
            }
            callbacks
                .send(move |editor| {
                    if cancel.is_canceled()
                        || editor
                            .document(id)
                            .is_none_or(|doc| !old.is_current(&doc.buffer))
                    {
                        return;
                    }
                    editor.complete_review(id, request, result);
                })
                .await;
        });
        if loading {
            self.redraw().request();
        }
    }

    fn complete_review(
        &mut self,
        id: DocumentId,
        request: Request,
        result: Result<Option<Computed>>,
    ) {
        self.document_mut(id)
            .unwrap()
            .review_mut()
            .unwrap()
            .pending_context = None;
        // Live reviews follow edits. Historical reviews must keep their original source.
        let result = match request {
            Request::Live(request) if !request.is_current(self) => {
                self.document_mut(id).unwrap().review_mut().unwrap().loading = false;
                super::live::queue(self, id);
                return;
            }
            Request::Historical(request) if !request.is_current(self) => Err(anyhow::anyhow!(
                "Source changed while loading the diff; use :diff-refresh"
            )),
            _ => result,
        };
        let padding = self.config().scroll.padding;
        let doc = self.documents.get_mut(&id).unwrap();
        let computed = match result {
            Ok(None) => {
                doc.review_mut().unwrap().loading = false;
                return;
            }
            Ok(Some(computed)) => computed,
            Err(error) => {
                let review = Arc::new(Review::notice(&error.to_string()));
                let projection = projection(&review);
                let text = projection.text.to_string();
                let transaction = Transaction::change(
                    doc.text(),
                    std::iter::once((0, doc.text().len_chars(), Some(text.into()))),
                );
                Computed {
                    context: doc.review().unwrap().context.clone(),
                    limited: false,
                    source: None,
                    review,
                    transaction,
                    changes: projection.changes,
                    observed: None,
                }
            }
        };
        let reproject = doc
            .review()
            .unwrap()
            .source
            .as_ref()
            .zip(computed.source.as_ref())
            .is_some_and(|(old, new)| Arc::ptr_eq(old, new));
        if computed.limited && reproject {
            doc.review_mut().unwrap().loading = false;
            self.set_status("Too much context for this review. Try fewer lines");
            return;
        }
        if reproject {
            let captured = anchors::capture(doc);
            doc.review_mut().unwrap().anchors.extend(captured);
        }
        let state = doc.review_mut().unwrap();
        state.context = computed.context;
        let initialize = !state.initialized;
        state.initialized = computed.source.is_some();
        state.review = computed.review;
        state.source = computed.source;
        state.changes = computed.changes;
        if !reproject {
            state.observed = computed.observed;
            state.anchors.clear();
        }
        state.loading = false;
        // Only this coordinator replaces derived content. It uses the normal
        // state-mapping/publication path without enabling editing or recording undo.
        doc.replace_readonly_content(computed.transaction.changes(), initialize)
            .expect("review update uses the captured buffer snapshot");
        if reproject {
            anchors::restore(doc);
        } else if initialize && doc.review().unwrap().review.hidden_lines(0).is_some() {
            // Start on the first hunk, keeping Enter and change motions useful.
            let first = doc.text().line_to_char_idx(1);
            for view in doc.view_ids().collect::<Vec<_>>() {
                doc.set_selection(view, Selection::point(first));
            }
        }
        // Derived buffers have no undo revisions to replay later. Map native
        // jump histories now, including views currently displaying another file.
        if !initialize {
            for (view, _) in self.tree.views_mut() {
                view.jumps.apply(computed.transaction.changes(), doc);
                if reproject && view.document_id() == id {
                    view.ensure_cursor_in_view(doc, padding);
                }
            }
        }
        if computed.limited {
            self.set_status("Too much context for this review. Showing compact changes");
        }
        self.redraw().request();
    }

    /// Use the existing change motions for review hunks, with independent cursors
    /// in every split. `edge` selects the first/last hunk instead of a neighbour.
    pub fn navigate_review_hunk(&mut self, direction: Direction, count: usize, edge: bool) -> bool {
        if crate::current_ref!(self).1.review().is_none() {
            return false;
        }
        let wrap = self.config().search.wrap_around;
        self.apply_motion(move |editor| {
            let mode = editor.mode();
            let (view, doc) = crate::current!(editor);
            // The last motion can be repeated after switching buffers.
            let Some(state) = doc.review() else {
                editor.set_status("The current buffer is not a diff review");
                return;
            };
            let rows = state.context.motion_rows(&state.review);
            let mut motion = super::HunkMotion::new(direction, count, wrap);
            let text = doc.text().slice(..);
            let selection = doc.selection(view.id).clone().transform(|range| {
                let index = if edge && !rows.is_empty() {
                    Some(match direction {
                        Direction::Forward => rows.len() - 1,
                        Direction::Backward => 0,
                    })
                } else {
                    let line = range.cursor_line(text);
                    let adjacent = match direction {
                        Direction::Forward => rows.iter().position(|row| *row > line),
                        Direction::Backward => rows.iter().rposition(|row| *row < line),
                    };
                    motion.target(rows.len(), adjacent)
                };
                let Some(index) = index else {
                    return range;
                };
                let point = doc.text().line_to_char_idx(rows[index]);
                if mode == crate::document::Mode::Select {
                    SelectionRange::new(range.anchor, point)
                } else {
                    SelectionRange::point(point)
                }
            });
            doc.commit_changes();
            let jump = (doc.id(), doc.selection(view.id).clone());
            view.push_jump(doc, jump);
            doc.set_selection(view.id, selection);
            if let Some(status) = motion.status() {
                editor.set_status(status);
            }
        });
        true
    }

    pub fn open_review_source(&mut self, jump: bool, action: Action) -> Result<()> {
        let (view, doc) = crate::current_ref!(self);
        if !jump && let Some(source) = doc.historical() {
            let path = source.path.clone();
            ensure!(
                path.is_file(),
                "This file no longer exists in the working tree"
            );
            self.open(&path, action)?;
            return Ok(());
        }
        let state = doc
            .review()
            .ok_or_else(|| anyhow::anyhow!("The current buffer is not a diff review"))?;
        let path = state.path().to_owned();
        if jump && let Request::Historical(request) = &state.request {
            ensure!(!state.loading, "Wait for the review to finish loading");
            let source = state
                .source
                .clone()
                .ok_or_else(|| anyhow::anyhow!("No source snapshot is available"))?;
            let row = state.review.lines.get(doc.cursor_line(view.id));
            let before = row.is_some_and(|row| row.kind == ReviewLineKind::Removed);
            let line = row
                .and_then(|row| if before { row.before } else { row.after })
                .or_else(|| state.review.after_line_at(doc.cursor_line(view.id)))
                .ok_or_else(|| anyhow::anyhow!("This row has no source location"))?;
            let (path, label) = request.source_metadata(before);
            let workspace = request.workspace.clone();
            self.open_historical_source(path, workspace, label, source, action, before);
            let (view, doc) = crate::current!(self);
            let line = line.min(
                doc.text()
                    .len_lines(stdx::rope::LINE_TYPE)
                    .saturating_sub(1),
            );
            doc.set_selection(view.id, Selection::point(doc.text().line_to_char_idx(line)));
            let padding = self.config().scroll.padding;
            let (view, doc) = crate::current!(self);
            view.ensure_cursor_in_view_center(doc, padding);
            return Ok(());
        }
        let target = if jump {
            ensure!(!state.loading, "Wait for the review to finish loading");
            let source = state
                .source
                .clone()
                .ok_or_else(|| anyhow::anyhow!("No source snapshot is available"))?;
            let line = state
                .review
                .after_line_at(doc.cursor_line(view.id))
                .ok_or_else(|| anyhow::anyhow!("This row has no source location"))?;
            Some((source, line))
        } else {
            None
        };
        ensure!(
            self.document_by_path(&path).is_some() || path.is_file(),
            "This file no longer exists; its deleted text remains in the review"
        );
        let id = self.open(&path, Action::Load)?;
        if let Some((source, _)) = &target {
            ensure!(self.document(id).is_some_and(|doc| !doc.is_binary() && doc.text() == source.after()), "The file differs from this snapshot. Refresh or use :diff-open-file to view its current contents");
        }
        self.switch(id, action);
        if let Some((_, line)) = target {
            let padding = self.config().scroll.padding;
            let (view, doc) = crate::current!(self);
            let line = line.min(
                doc.text()
                    .len_lines(stdx::rope::LINE_TYPE)
                    .saturating_sub(1),
            );
            doc.set_selection(view.id, Selection::point(doc.text().line_to_char_idx(line)));
            view.ensure_cursor_in_view_center(doc, padding);
        }
        Ok(())
    }
}

/// Preserve tabs for the ordinary text formatter; every other source control is
/// literal replacement text. One projected line always corresponds to one row.
fn projection(review: &Review) -> Projection {
    let mut text = String::new();
    let mut changes = Vec::with_capacity(review.lines.len());
    for line in &review.lines {
        changes.push(line.changes.as_ref().map(|ranges| {
            let mut byte = 0;
            let mut scalar = 0;
            ranges
                .iter()
                .map(|range| {
                    scalar += line.text[byte..range.start].chars().count();
                    let start = scalar;
                    scalar += line.text[range.clone()].chars().count();
                    byte = range.end;
                    start..scalar
                })
                .collect()
        }));
        for ch in line.text.chars() {
            text.push(
                if ch != '\t' && (ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')) {
                    '�'
                } else {
                    ch
                },
            );
        }
        text.push('\n');
    }
    Projection {
        text: Rope::from(text),
        changes,
    }
}
