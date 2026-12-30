//! Hunk review, change navigation, changed-file pickers, and buffer restoration.

use crate::{
    commands::{context::Context, navigation::push_jump},
    ui::{overlay::overlaid, Picker, PickerColumn},
};
use ::vcs::{FileChange, FileStatus, Hunk};
use editor_core::{movement::Direction, Range, RopeSlice, Selection};
use std::{error::Error, path::Path};
use stdx::rope::RopeExt as _;
use theme::icons::ICONS;
use theme::Style;
use tui::{text::Span, widgets::Cell};
use view::{
    document::Mode,
    features::change_review::{ContextAction, HunkMotion},
    Editor,
};

#[cfg(all(test, feature = "git"))]
mod test_support;

#[cfg(feature = "git")]
mod actions;
#[cfg(feature = "git")]
mod history;
#[cfg(feature = "git")]
mod repository;

pub(super) fn git_history(cx: &mut Context) {
    #[cfg(feature = "git")]
    match history::repository_history(cx.editor) {
        Ok(picker) => cx.push_layer(picker),
        Err(error) => cx.editor.set_error(|| error.to_string()),
    }
    #[cfg(not(feature = "git"))]
    cx.editor
        .set_error(|| "No Git support included in this build");
}

pub(super) fn git_file_history(cx: &mut Context) {
    #[cfg(feature = "git")]
    match history::file_history(cx.editor) {
        Ok(picker) => cx.push_layer(picker),
        Err(error) => cx.editor.set_error(|| error.to_string()),
    }
    #[cfg(not(feature = "git"))]
    cx.editor
        .set_error(|| "No Git support included in this build");
}

#[cfg(feature = "git")]
pub(crate) use history::blame_commit_files;

#[cfg(not(feature = "git"))]
pub(crate) fn blame_commit_files(
    editor: &mut Editor,
    _path: std::path::PathBuf,
    _id: String,
    popup: Box<dyn crate::compositor::Component>,
) -> Box<dyn crate::compositor::Component> {
    editor.set_error(|| "No Git support included in this build");
    popup
}

pub(super) fn git_stash_picker(cx: &mut Context) {
    #[cfg(feature = "git")]
    {
        let path = stdx::env::current_working_dir();
        let workspace = workspace::ResolvedWorkspace::resolve(&path).into_root();
        match actions::stash_browser(cx.editor, path, workspace) {
            Ok(picker) => cx.push_layer(picker),
            Err(error) => cx.editor.set_error(|| error.to_string()),
        }
    }
    #[cfg(not(feature = "git"))]
    cx.editor
        .set_error(|| "No Git support included in this build");
}

pub(super) fn show_change(cx: &mut Context) {
    request_change(cx.editor, cx.jobs);
}

pub(super) fn diff(cx: &mut Context) {
    if let Err(error) = request_diff(
        cx.editor,
        view::features::change_review::ReviewComparison::Head,
    ) {
        cx.editor.set_error(|| error.to_string());
    }
}

fn request_diff(
    editor: &mut Editor,
    comparison: view::features::change_review::ReviewComparison,
) -> anyhow::Result<()> {
    let (_, doc) = view::current_ref!(editor);
    anyhow::ensure!(
        !doc.is_binary(),
        "A text buffer is required to review changes"
    );
    let path = doc
        .path()
        .or_else(|| doc.review().map(|review| review.path()))
        .ok_or_else(|| anyhow::anyhow!("Save this buffer to a path before reviewing Git changes"))?
        .to_owned();
    let workspace = doc.workspace_root().to_owned();
    let status = FileStatus {
        staged: None,
        unstaged: Some(FileChange::Modified { path }),
    };
    let request =
        view::features::change_review::ReviewRequest::new(editor, &status, comparison, &workspace)
            .with_fresh_status();
    editor.open_review(request, view::editor::Action::Replace, None);
    Ok(())
}

fn context_action(cx: &mut Context, action: ContextAction) {
    if let Err(error) = cx.editor.change_review_context(action) {
        cx.editor.set_error(|| error.to_string());
    }
}

pub(super) fn extend_excerpt(cx: &mut Context) {
    context_action(cx, ContextAction::Expand);
}

pub(super) fn diff_toggle_context(cx: &mut Context) {
    context_action(cx, ContextAction::Toggle);
}

pub(super) fn diff_toggle_full(cx: &mut Context) {
    context_action(cx, ContextAction::Full);
}

pub(super) fn diff_increase_context(cx: &mut Context) {
    context_action(cx, ContextAction::Increase(cx.count()));
}

pub(super) fn diff_decrease_context(cx: &mut Context) {
    context_action(cx, ContextAction::Decrease(cx.count()));
}

pub(super) fn diff_refresh(cx: &mut Context) {
    if let Err(error) = cx.editor.refresh_review() {
        cx.editor.set_error(|| error.to_string());
    }
}

pub(super) fn diff_open_source(cx: &mut Context) {
    if view::current_ref!(cx.editor).1.review().is_some()
        && let Err(error) = cx
            .editor
            .open_review_source(true, view::editor::Action::Replace)
    {
        cx.editor.set_error(|| error.to_string());
    }
}

pub(super) fn diff_open_file(cx: &mut Context) {
    if let Err(error) = cx
        .editor
        .open_review_source(false, view::editor::Action::Replace)
    {
        cx.editor.set_error(|| error.to_string());
    }
}

fn request_change(editor: &mut Editor, jobs: &mut crate::job::Jobs) {
    use view::features::change_review::HunkReviewRequest;
    let request = match HunkReviewRequest::capture(editor) {
        Ok(request) => std::sync::Arc::new(request),
        Err(error) => {
            editor.set_error(|| error.to_string());
            return;
        }
    };
    let worker = request.clone();
    jobs.callback(async move {
        let result = worker.run().await;
        Ok(crate::job::Callback::ui(move |compositor, cx| {
            let editor = &mut *cx.editor;
            if !request.is_current(editor) {
                return;
            }
            match result {
                Ok(snapshot)
                    if snapshot.review.additions != 0
                        || snapshot.review.deletions != 0
                        || snapshot.review.truncated =>
                {
                    let view = crate::ui::change_review::HunkReviewView::new(snapshot);
                    compositor.replace_or_push(
                        crate::ui::change_review::ReviewView::ID,
                        crate::ui::Popup::new(crate::ui::change_review::ReviewView::ID, view)
                            .auto_close(true),
                    );
                }
                Ok(_) => editor.set_status("There is no change at the current line"),
                Err(error) => editor.set_error(|| error.to_string()),
            }
        }))
    });
}

pub(super) fn blame_line(cx: &mut Context) {
    view::features::blame::request_details(cx.editor);
}

pub(super) fn toggle_inline_blame(cx: &mut Context) {
    use crate::config::ConfigEvent;
    use editor_config::InlineBlameShow;

    let mut settings = cx.config.current.editor_settings();
    settings.editor.inline_blame.show = match settings.editor.inline_blame.show {
        InlineBlameShow::Never => cx
            .editor
            .last_inline_blame_show
            .unwrap_or(InlineBlameShow::CursorLine),
        show @ (InlineBlameShow::CursorLine | InlineBlameShow::AllLines) => {
            cx.editor.last_inline_blame_show = Some(show);
            InlineBlameShow::Never
        }
    };
    if let Err(err) = cx
        .config
        .updates
        .send(ConfigEvent::Update(Box::new(settings)))
    {
        cx.editor
            .set_error(|| format!("Could not toggle inline blame: {err}"));
    }
}

pub(super) fn changed_file_picker(cx: &mut Context) {
    changed_file_picker_for_scope(
        cx,
        vcs::ChangedFileScope::Directory(workspace::ResolvedWorkspace::current().into_root()),
    );
}

pub(super) fn changed_file_picker_in_repository(cx: &mut Context) {
    changed_file_picker_for_scope(
        cx,
        vcs::ChangedFileScope::Repository(stdx::env::current_working_dir()),
    );
}

#[derive(Clone, PartialEq, Eq)]
struct ChangedFileEntry {
    status: FileStatus,
    display_path: String,
    #[cfg(feature = "git")]
    repository_root: std::path::PathBuf,
}

fn display_path(change: &FileChange, worktree_root: &Path) -> String {
    let display_path = |path: &Path| {
        stdx::path::get_relative_path_from(path, worktree_root)
            .display()
            .to_string()
    };

    match change {
        FileChange::Renamed { from_path, to_path } => {
            format!("{} -> {}", display_path(from_path), display_path(to_path))
        }
        _ => display_path(change.path()),
    }
}

/// Capture the current providers and trust decision for each listing.
struct ChangedFiles {
    providers: vcs::DiffProviderRegistry,
    scope: vcs::ChangedFileScope,
    trust_full: bool,
}

impl ChangedFiles {
    fn new(editor: &Editor, scope: vcs::ChangedFileScope, workspace_root: &Path) -> Self {
        Self {
            providers: editor.diff_providers.clone(),
            scope,
            trust_full: editor
                .workspace_trust
                .query(workspace_root, workspace::trust::TrustQuery::Git)
                .is_trusted(),
        }
    }

    fn stream(
        self,
        send: impl Fn(anyhow::Result<ChangedFileEntry>) -> bool + Send + 'static,
    ) -> tokio::task::JoinHandle<()> {
        let display_root = match &self.scope {
            vcs::ChangedFileScope::Directory(path) => Some(path.clone()),
            vcs::ChangedFileScope::Repository(_) => None,
        };
        self.providers
            .for_each_file_status(self.scope, self.trust_full, move |root, status| {
                send(status.map(|status| ChangedFileEntry {
                    display_path: display_path(
                        status.change(),
                        display_root.as_deref().unwrap_or(root),
                    ),
                    #[cfg(feature = "git")]
                    repository_root: root.to_owned(),
                    status,
                }))
            })
    }

    /// Keep the current rows visible until the replacement list is complete.
    async fn refresh(self, cancel: event::TaskHandle) -> anyhow::Result<Vec<ChangedFileEntry>> {
        let (tx, mut results) = tokio::sync::mpsc::unbounded_channel();
        let load = self.stream(move |entry| !cancel.is_canceled() && tx.send(entry).is_ok());
        let mut entries = Vec::new();
        while let Some(entry) = results.recv().await {
            entries.push(entry?);
        }
        load.await?;
        entries.sort_by(|left, right| left.status.path().cmp(right.status.path()));
        Ok(entries)
    }
}

struct FileChangeData {
    scope: vcs::ChangedFileScope,
    workspace_root: std::path::PathBuf,
    paths: super::picker::PathStyleConfig,
    inactive: Style,
    added: Span<'static>,
    modified: Span<'static>,
    conflict: Span<'static>,
    deleted: Span<'static>,
    renamed: Span<'static>,
}

impl FileChangeData {
    fn new(
        editor: &Editor,
        scope: vcs::ChangedFileScope,
        workspace_root: std::path::PathBuf,
    ) -> Self {
        let icons = editor.config().icons;
        let vcs = ICONS.vcs();
        let prefix = |plain: &'static str, icon: theme::icons::Icon, key: &str| {
            let style = editor.theme.get(key);
            if icons {
                Span::styled(icon.with_no_left_padding().to_string(), style)
            } else {
                Span::styled(plain, style)
            }
        };
        Self {
            scope,
            workspace_root,
            paths: super::picker::PathStyleConfig::new(editor),
            inactive: editor.theme.get("ui.text.inactive"),
            added: prefix("+ ", vcs.added(), "diff.plus"),
            modified: prefix("~ ", vcs.modified(), "diff.delta"),
            conflict: prefix("x ", vcs.conflict(), "diff.delta.conflict"),
            deleted: prefix("- ", vcs.removed(), "diff.minus"),
            renamed: prefix("> ", vcs.renamed(), "diff.delta.moved"),
        }
    }

    fn status(&self, change: &FileChange) -> (&'static str, &Span<'static>) {
        match change {
            FileChange::Untracked { .. } => ("untracked", &self.added),
            FileChange::Added { .. } => ("added", &self.added),
            FileChange::Modified { .. } => ("modified", &self.modified),
            FileChange::Conflict { .. } => ("conflict", &self.conflict),
            FileChange::Deleted { .. } => ("deleted", &self.deleted),
            FileChange::Renamed { .. } => ("renamed", &self.renamed),
        }
    }

    fn cell(&self, change: Option<&FileChange>) -> Cell<'static> {
        let Some(change) = change else {
            return Span::styled("—", self.inactive).into();
        };
        let (label, prefix) = self.status(change);
        Span::styled(label, prefix.style).into()
    }

    fn prefix(&self, change: Option<&FileChange>) -> Option<Span<'_>> {
        let (_, prefix) = self.status(change?);
        Some(Span::styled(prefix.content.as_ref(), prefix.style))
    }
}

fn changed_file_picker_for_scope(cx: &mut Context, scope: vcs::ChangedFileScope) {
    if !scope.path().exists() {
        cx.editor.set_error(|| "Changed file scope does not exist");
        return;
    }

    let workspace_root = workspace::ResolvedWorkspace::resolve(scope.path()).into_root();
    let initial = ChangedFiles::new(cx.editor, scope.clone(), &workspace_root);

    type Column = PickerColumn<ChangedFileEntry, FileChangeData>;
    let columns = [
        Column::new("staged", |entry, data| {
            data.cell(entry.status.staged.as_ref())
        })
        .with_prefix(|entry, data| data.prefix(entry.status.staged.as_ref())),
        Column::new("unstaged", |entry, data| {
            data.cell(entry.status.unstaged.as_ref())
        })
        .with_prefix(|entry, data| data.prefix(entry.status.unstaged.as_ref())),
        Column::new("path", |entry, data| {
            data.paths
                .stylize(Some(Path::new(&entry.display_path)), None)
        }),
    ];

    let picker = Picker::new(
        cx.editor.redraw().clone(),
        columns,
        2, // path
        [],
        FileChangeData::new(cx.editor, scope, workspace_root.clone()),
        |cx, entry: &ChangedFileEntry, action| {
            let path_to_open = entry.status.path();
            if let Err(err) = cx.editor.open(path_to_open, action) {
                cx.editor.set_error(|| {
                    if let Some(err) = err.source() {
                        format!("{}", err)
                    } else {
                        format!("unable to open \"{}\"", path_to_open.display())
                    }
                });
            }
        },
    )
    .with_title("Changed Files")
    .with_preview(|_editor, entry| Some((entry.status.path().into(), None)))
    .with_custom_preview(crate::ui::change_review::ChangeReviewPreview::new(
        workspace_root,
        |entry: &ChangedFileEntry| &entry.status,
    ))
    .with_file_updates(
        cx.editor,
        |data| &data.workspace_root,
        |_, editor, data, cancel| {
            let query = ChangedFiles::new(editor, data.scope.clone(), &data.workspace_root);
            Box::pin(query.refresh(cancel))
        },
        view::features::workspace_changes::Policy {
            contents: true,
            vcs: true,
            ..Default::default()
        },
    )
    .with_item_key(|entry| entry.status.path().to_path_buf());
    #[cfg(feature = "git")]
    let picker = picker
        .with_help(|maps| actions::file_help(&maps.git_picker))
        .with_refresh_generation(cx.editor, actions::generation)
        .with_item_data_actions(
            |maps| &maps.git_picker,
            |cx, entry, data, action| {
                actions::file_action(
                    cx,
                    entry.map(|entry| &entry.status),
                    entry.map(|entry| entry.repository_root.as_path()),
                    action,
                    &data.scope,
                    &data.workspace_root,
                )
            },
        );
    let injector = picker.injector();
    let status = cx.editor.status_sender().clone();
    let completion = injector.clone();
    let load = initial.stream(move |entry| match entry {
        Ok(entry) => injector.push(entry).is_ok(),
        Err(err) => {
            injector.fail();
            status.report_blocking(err);
            true
        }
    });
    tokio::spawn(async move {
        match load.await {
            Ok(()) => completion.complete(),
            Err(_) => completion.fail(),
        }
    });
    cx.push_layer(Box::new(overlaid(picker)));
}

pub(super) fn goto_first_change(cx: &mut Context) {
    goto_change_edge(cx, Direction::Backward);
}

pub(super) fn goto_last_change(cx: &mut Context) {
    goto_change_edge(cx, Direction::Forward);
}

fn goto_change_edge(cx: &mut Context, direction: Direction) {
    if cx.editor.navigate_review_hunk(direction, 1, true) {
        return;
    }
    let editor = &mut cx.editor;
    let (view, doc) = current!(editor);
    if let Some(handle) = doc.diff_handle() {
        let hunk = {
            let diff = handle.load();
            let idx = match direction {
                Direction::Forward => diff.len().saturating_sub(1),
                Direction::Backward => 0,
            };
            diff.nth_hunk(idx)
        };
        if hunk != Hunk::NONE {
            let range = hunk_range(hunk, doc.text().slice(..));
            push_jump(view, doc);
            doc.set_selection(view.id, Selection::single(range.anchor, range.head));
        }
    }
}

pub(super) fn goto_next_change(cx: &mut Context) {
    goto_next_change_impl(cx, Direction::Forward)
}

pub(super) fn goto_prev_change(cx: &mut Context) {
    goto_next_change_impl(cx, Direction::Backward)
}

fn goto_next_change_impl(cx: &mut Context, direction: Direction) {
    let count = cx.count();
    if cx.editor.navigate_review_hunk(direction, count, false) {
        return;
    }
    let wrap = cx.editor.config().search.wrap_around;
    cx.editor.apply_motion(move |editor| {
        let mode = editor.mode();
        let (view, doc) = current!(editor);
        let doc_text = doc.text().slice(..);
        let Some(handle) = doc.diff_handle() else {
            editor.set_status("Diff is not available in current buffer");
            return;
        };

        let diff = handle.load();
        let mut motion = HunkMotion::new(direction, count, wrap);
        let selection = doc.selection(view.id).clone().transform(|range| {
            let line = range.cursor_line(doc_text) as u32;
            let adjacent = match direction {
                Direction::Forward => diff.next_hunk(line),
                Direction::Backward => diff.prev_hunk(line),
            };
            let Some(index) = motion.target(diff.len() as usize, adjacent.map(|i| i as usize))
            else {
                return range;
            };
            let hunk = diff.nth_hunk(index as u32);
            let new_range = hunk_range(hunk, doc_text);
            if mode == Mode::Select {
                let head = if new_range.head < range.anchor {
                    new_range.anchor
                } else {
                    new_range.head
                };

                Range::new(range.anchor, head)
            } else {
                new_range.with_direction(direction)
            }
        });

        drop(diff);
        push_jump(view, doc);
        doc.set_selection(view.id, selection);
        if let Some(message) = motion.status() {
            editor.set_status(message);
        }
    });
}

/// Returns the [Range] for a [Hunk] in the given text.
/// Additions and modifications cover the added and modified ranges.
/// Deletions are represented as the point at the start of the deletion hunk.
pub(super) fn hunk_range(hunk: Hunk, text: RopeSlice) -> Range {
    let anchor = text.line_to_char_idx(hunk.after.start as usize);
    let head = if hunk.after.is_empty() {
        anchor + 1
    } else {
        text.line_to_char_idx(hunk.after.end as usize)
    };

    Range::new(anchor, head)
}

pub(super) mod typed {
    //! Typable vcs commands.

    use crate::compositor;
    use ::command_line::Args;
    use anyhow::bail;

    /// Adapt bindable Git commands while preserving their compositor callbacks.
    fn run_command(
        cx: &mut compositor::Context,
        command: fn(&mut super::Context),
    ) -> anyhow::Result<()> {
        cx.jobs
            .sender()
            .enqueue(crate::job::Callback::ui(move |compositor, cx| {
                let mut command_cx = super::Context::from_ui(cx);
                command(&mut command_cx);
                for callback in command_cx.callback {
                    callback(compositor, cx);
                }
            }));

        Ok(())
    }

    pub(in crate::commands) fn changed_files(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        run_command(cx, super::changed_file_picker)
    }

    pub(in crate::commands) fn repository_changes(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        run_command(cx, super::changed_file_picker_in_repository)
    }

    pub(in crate::commands) fn stashes(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        run_command(cx, super::git_stash_picker)
    }

    pub(in crate::commands) fn toggle_blame(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        run_command(cx, super::toggle_inline_blame)
    }

    macro_rules! repository_picker {
        ($name:ident) => {
            pub(in crate::commands) fn $name(
                cx: &mut compositor::Context,
                _args: Args,
            ) -> anyhow::Result<compositor::Callback> {
                #[cfg(feature = "git")]
                {
                    use super::repository;
                    Ok(repository::picker(cx.editor, repository::$name))
                }
                #[cfg(not(feature = "git"))]
                {
                    let _ = cx;
                    bail!("No Git support included in this build")
                }
            }
        };
    }
    repository_picker!(branches);
    repository_picker!(worktrees);

    macro_rules! repository_command {
        ($name:ident, $command:ident) => {
            pub(in crate::commands) fn $name(
                cx: &mut compositor::Context,
                args: Args,
            ) -> anyhow::Result<()> {
                #[cfg(feature = "git")]
                {
                    super::repository::execute(cx, args, super::repository::Command::$command)
                }
                #[cfg(not(feature = "git"))]
                {
                    let _ = (cx, args);
                    bail!("No Git support included in this build")
                }
            }
        };
    }
    repository_command!(branch_create, BranchCreate);
    repository_command!(branch_switch, BranchSwitch);
    repository_command!(worktree_create, WorktreeCreate);
    repository_command!(worktree_open, WorktreeOpen);
    repository_command!(worktree_remove, WorktreeRemove);
    repository_command!(fetch, Fetch);
    repository_command!(pull, Pull);
    repository_command!(push, Push);

    pub(in crate::commands) fn blame(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        view::features::blame::request_details(cx.editor);

        Ok(())
    }

    pub(in crate::commands) fn show_change(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        super::request_change(cx.editor, cx.jobs);

        Ok(())
    }

    pub(in crate::commands) fn diff(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        use view::features::change_review::ReviewComparison;
        let comparison = match args.first() {
            None | Some("head") => ReviewComparison::Head,
            Some("staged") => ReviewComparison::Staged,
            Some("unstaged") => ReviewComparison::Unstaged,
            Some("buffer") => ReviewComparison::Buffer,
            Some(_) => bail!("Expected head, staged, unstaged, or buffer"),
        };
        super::request_diff(cx.editor, comparison)
    }

    pub(in crate::commands) fn file_history(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        open_history(cx, false)
    }
    pub(in crate::commands) fn git_history(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        open_history(cx, true)
    }
    fn open_history(cx: &mut compositor::Context, repository: bool) -> anyhow::Result<()> {
        #[cfg(feature = "git")]
        {
            cx.jobs
                .sender()
                .enqueue(crate::job::Callback::ui(move |compositor, cx| {
                    let editor = &mut *cx.editor;
                    let result = if repository {
                        super::history::repository_history(editor)
                    } else {
                        super::history::file_history(editor)
                    };
                    match result {
                        Ok(picker) => compositor.push(picker),
                        Err(error) => editor.set_error(|| error.to_string()),
                    }
                }));
            Ok(())
        }
        #[cfg(not(feature = "git"))]
        {
            let _ = (cx, repository);
            bail!("No Git support included in this build");
        }
    }

    pub(in crate::commands) fn diff_context(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        use super::ContextAction::*;
        let number = |value: &str| {
            value.parse::<usize>().map_err(|_| {
                anyhow::anyhow!("Expected a line count, +N, -N, expand, up, down, toggle, or full")
            })
        };
        let action = match args[0].trim() {
            "full" => Full,
            "toggle" => Toggle,
            "expand" => Expand,
            "up" => Up,
            "down" => Down,
            value if value.starts_with('+') => Increase(number(&value[1..])?),
            value if value.starts_with('-') => Decrease(number(&value[1..])?),
            value => Set(number(value)?),
        };
        cx.editor.change_review_context(action)
    }

    pub(in crate::commands) fn diff_refresh(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        cx.editor.refresh_review()?;

        Ok(())
    }
    pub(in crate::commands) fn diff_open_source(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        cx.editor
            .open_review_source(true, view::editor::Action::Replace)?;

        Ok(())
    }
    pub(in crate::commands) fn diff_open_file(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        cx.editor
            .open_review_source(false, view::editor::Action::Replace)?;

        Ok(())
    }

    #[cold]
    pub(in crate::commands) fn restore_change(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        let editor = &mut cx.editor;
        let scrolloff = editor.config().scroll.padding;

        let (view, doc) = current!(editor);
        let Some(handle) = doc.diff_handle() else {
            bail!("Diff is not available in the current buffer")
        };

        let diff = handle.load();
        anyhow::ensure!(diff.is_current(), "Diff is updating; try restoring again");
        let doc_text = doc.text().slice(..);
        let diff_base = diff.diff_base().clone();
        let hunks: Vec<_> = diff
            .hunks_intersecting_line_ranges(doc.selection(view.id).line_ranges(doc_text))
            .cloned()
            .collect();
        drop(diff);
        let changes =
            view::features::change_review::restore_hunks(doc, view.id, &diff_base, hunks)?;
        view.sync_changes(doc);
        view.ensure_cursor_in_view(doc, scrolloff);
        cx.editor.set_status(format!(
            "Restored {changes} change{}",
            if changes == 1 { "" } else { "s" }
        ));
        Ok(())
    }
}

#[cfg(all(test, feature = "git"))]
mod file_refresh_tests {
    use super::*;

    #[tokio::test]
    async fn refreshed_status_follows_worktree_and_index_changes() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let git = |args: &[&str]| -> anyhow::Result<()> {
            let result = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(args)
                .env_remove("GIT_DIR")
                .output()?;
            anyhow::ensure!(
                result.status.success(),
                "git failed: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            Ok(())
        };
        git(&["init", "-q"])?;
        let root = stdx::path::canonicalize_existing(dir.path());
        let nested = root.join("nested");
        std::fs::create_dir(&nested)?;
        let path = nested.join("new.txt");
        std::fs::write(&path, "new\n")?;
        let mut task = event::TaskController::new();
        let refresh = |scope, cancel| {
            ChangedFiles {
                providers: vcs::DiffProviderRegistry::default(),
                scope,
                trust_full: false,
            }
            .refresh(cancel)
        };
        let entries = refresh(
            vcs::ChangedFileScope::Repository(nested.clone()),
            task.restart(),
        )
        .await?;
        assert_eq!(entries.len(), 1);
        assert_eq!(
            Path::new(&entries[0].display_path),
            Path::new("nested/new.txt")
        );
        assert_eq!(entries[0].repository_root, root);

        let scope = vcs::ChangedFileScope::Directory(nested);
        let entries = refresh(scope.clone(), task.restart()).await?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].display_path, "new.txt");
        assert_eq!(entries[0].repository_root, root);
        assert!(
            matches!(entries[0].status.change(), FileChange::Untracked { path: found } if found == &path)
        );
        git(&["add", "nested/new.txt"])?;
        let entries = refresh(scope.clone(), task.restart()).await?;
        assert_eq!(entries.len(), 1);
        assert!(
            matches!(entries[0].status.change(), FileChange::Added { path: found } if found == &path)
        );
        git(&["rm", "--cached", "nested/new.txt"])?;
        std::fs::remove_file(&path)?;
        assert!(refresh(scope, task.restart()).await?.is_empty());
        Ok(())
    }
}
