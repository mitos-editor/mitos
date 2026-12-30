//! Terminal presentation for backend-owned Git workflows.

use crate::compositor::DrawContext;
use crate::{
    compositor::{self, Component, Context, Event, EventResult},
    job::{Callback, Job},
    keymap::component::PickerItemAction,
    ui::{
        self,
        menu::{Item, Row},
        overlay::overlaid,
        picker::PickerCallbackResult,
        Picker, PickerColumn, PromptEvent,
    },
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tui::text::Span;
use vcs::operations::{FileOperation, GitRepository, StashEntry, StashFile};
use view::{
    features::{
        change_review::HistoricalReviewRequest,
        git_operations::{GitAction, GitRequest},
    },
    Editor,
};

#[derive(Clone)]
enum Command {
    Cancel,
    Run(GitAction),
    Confirmed(GitAction),
    Stashes(PathBuf),
}

#[derive(Clone)]
struct Choice {
    label: String,
    command: Command,
}
impl Choice {
    fn new(label: impl Into<String>, command: Command) -> Self {
        Self {
            label: label.into(),
            command,
        }
    }
}
impl Item for Choice {
    type Data = ();
    fn format(&self, _: &()) -> Row<'_> {
        Row::new([self.label.as_str()])
    }
}

struct ActionMenu {
    select: ui::Select<Choice>,
    selected: Arc<Mutex<Option<Command>>>,
    workspace: PathBuf,
}

impl ActionMenu {
    fn new(message: String, choices: Vec<Choice>, workspace: PathBuf) -> Self {
        let selected = Arc::new(Mutex::new(None));
        let destination = selected.clone();
        Self {
            select: ui::Select::new(message, choices, (), move |_, choice: &Choice, event| {
                if event == PromptEvent::Validate {
                    *destination.lock().unwrap() = Some(choice.command.clone());
                }
            }),
            selected,
            workspace,
        }
    }
}
impl Component for ActionMenu {
    fn owns_cursor(&self) -> bool {
        true
    }
    fn has_pending_keys(&self) -> bool {
        self.select.has_pending_keys()
    }
    fn required_size(&mut self, size: (u16, u16)) -> Option<(u16, u16)> {
        self.select.required_size(size)
    }
    fn render(
        &mut self,
        area: view::graphics::Rect,
        surface: &mut tui::buffer::Buffer,
        cx: &mut DrawContext,
    ) {
        self.select.render(area, surface, cx);
    }
    fn handle_event(&mut self, event: &Event, cx: &mut Context) -> EventResult {
        let result = self.select.handle_event(event, cx);
        let Some(command) = self.selected.lock().unwrap().take() else {
            return result;
        };
        let workspace = self.workspace.clone();
        EventResult::Consumed(Some(Box::new(move |compositor, cx| {
            compositor.pop();
            dispatch(compositor, cx, workspace, command);
        })))
    }
}

fn menu(message: String, choices: Vec<Choice>, workspace: PathBuf) -> Box<dyn Component> {
    Box::new(ActionMenu::new(message, choices, workspace))
}

pub(super) fn confirm_branch_deletion(
    repository: GitRepository,
    name: String,
    workspace: PathBuf,
) -> Box<dyn Component> {
    menu(
        format!("Delete branch {name}?"),
        vec![
            Choice::new("Cancel", Command::Cancel),
            Choice::new(
                "Delete branch",
                Command::Confirmed(GitAction::Repository(
                    repository,
                    vcs::operations::RepositoryOperation::DeleteBranch { name },
                )),
            ),
        ],
        workspace,
    )
}

pub(super) fn confirm_worktree_removal(
    repository: GitRepository,
    path: PathBuf,
    workspace: PathBuf,
) -> Box<dyn Component> {
    menu(format!("Remove linked worktree {}?\nKeeps the branch. For unavailable worktrees, removes only the Git registration and keeps any remaining files. Reconnect or lock worktrees on unmounted drives instead. Modified, untracked, ignored, and locked worktrees are kept. Save or close modified buffers first.", path.display()), vec![
        Choice::new("Cancel", Command::Cancel),
        Choice::new("Remove worktree", Command::Confirmed(GitAction::Repository(repository, vcs::operations::RepositoryOperation::RemoveWorktree { path }))),
    ], workspace)
}

fn dispatch(
    compositor: &mut compositor::Compositor,
    cx: &mut Context,
    workspace: PathBuf,
    command: Command,
) {
    match command {
        Command::Cancel => {}
        Command::Stashes(path) => match stash_browser(cx.editor, path, workspace) {
            Ok(picker) => compositor.push(picker),
            Err(error) => cx.editor.set_error(|| error.to_string()),
        },
        Command::Run(action @ (GitAction::File(..) | GitAction::Repository(..)))
        | Command::Confirmed(action) => start(cx, workspace, action),
        Command::Run(action) => {
            let (message, label) = match &action {
                GitAction::Stash(path) => (
                    format!(
                        "Stash all changes in the repository containing:\n{}\n\
                        Includes staged, unstaged and untracked files.\n\
                        Save or close modified buffers first; ignored files are excluded.",
                        path.display()
                    ),
                    "Stash all repository changes",
                ),
                GitAction::Apply(repo, entry, index) => (
                    format!(
                        "Apply {} ({})?\nRepository: {}\n\
                        Restore staged changes: {}\n\
                        The stash will be kept, including if Git reports conflicts.",
                        entry.selector,
                        &entry.id()[..12],
                        repo.root().display(),
                        if *index { "yes" } else { "no" }
                    ),
                    "Apply and keep stash",
                ),
                GitAction::File(..) | GitAction::Repository(..) => unreachable!(),
            };
            compositor.push(menu(
                message,
                vec![
                    Choice::new("Cancel", Command::Cancel),
                    Choice::new(label, Command::Confirmed(action)),
                ],
                workspace,
            ));
        }
    }
}

pub(super) fn start(cx: &mut Context, workspace: PathBuf, action: GitAction) {
    let request = match GitRequest::capture(cx.editor, workspace, action) {
        Ok(request) => request,
        Err(error) => {
            cx.editor.set_error(|| error.to_string());
            return;
        }
    };
    let activity = cx.editor.start_activity("Git", None);
    cx.jobs.add(
        Job::with_callback(async move {
            let result = request.prepare().await;
            Ok(Callback::Ui(Box::new(move |_, cx| {
                let editor = &mut *cx.editor;
                let jobs = &mut *cx.jobs;
                let task = result.and_then(|prepared| prepared.admit(editor))?;
                jobs.add(
                    Job::with_callback(async move {
                        let completion = task.execute().await;
                        Ok(Callback::editor(move |editor| completion.finish(editor)))
                    })
                    .with_activity(activity)
                    .wait_before_exiting(),
                );
                Ok(view::callbacks::CallbackOutcome::Redraw)
            })))
        })
        .wait_before_exiting(),
    );
}

pub(super) fn file_action<T, D>(
    cx: &mut Context,
    status: Option<&vcs::FileStatus>,
    repository_root: Option<&Path>,
    action: PickerItemAction,
    scope: &vcs::ChangedFileScope,
    workspace: &Path,
) -> PickerCallbackResult<T, D> {
    let path = repository_root.unwrap_or(scope.path()).to_owned();
    let workspace = workspace.to_owned();
    let command = match action {
        PickerItemAction::Stage | PickerItemAction::Unstage => {
            let Some(status) = status else {
                return PickerCallbackResult::KeepOpen;
            };
            Command::Run(GitAction::File(
                status.clone(),
                if action == PickerItemAction::Stage {
                    FileOperation::Stage
                } else {
                    FileOperation::Unstage
                },
            ))
        }
        PickerItemAction::Stash => Command::Run(GitAction::Stash(path)),
        PickerItemAction::Stashes => Command::Stashes(path),
        PickerItemAction::Actions => {
            let mut choices = Vec::new();
            if let Some(status) = status {
                if status.unstaged.is_some() {
                    choices.push(Choice::new(
                        "Stage selected file on disk",
                        Command::Run(GitAction::File(status.clone(), FileOperation::Stage)),
                    ));
                }
                if status.staged.is_some() {
                    choices.push(Choice::new(
                        "Unstage selected file",
                        Command::Run(GitAction::File(status.clone(), FileOperation::Unstage)),
                    ));
                }
            }
            choices.push(Choice::new(
                "Stash all repository changes…",
                Command::Run(GitAction::Stash(path.clone())),
            ));
            choices.push(Choice::new("Browse stashes…", Command::Stashes(path)));
            return PickerCallbackResult::KeepOpenWithCallback(Box::new(move |compositor, _| {
                compositor.push(menu("Git actions".into(), choices, workspace));
            }));
        }
        _ => return PickerCallbackResult::KeepOpen,
    };
    // Stage/unstage start immediately, leaving the query and selected row intact.
    if let Command::Run(action @ GitAction::File(..)) = command {
        start(cx, workspace, action);
        return PickerCallbackResult::KeepOpen;
    }
    PickerCallbackResult::KeepOpenWithCallback(Box::new(move |compositor, cx| {
        dispatch(compositor, cx, workspace, command)
    }))
}

pub(super) fn help(
    keys: &ui_core::keymap::Keymap<crate::keymap::component::PickerAction>,
) -> Vec<String> {
    use crate::keymap::component::PickerAction;
    action_hints(
        keys,
        &[(PickerAction::Item(PickerItemAction::Actions), "actions")],
    )
}

pub(super) fn file_help(
    keys: &ui_core::keymap::Keymap<crate::keymap::component::PickerAction>,
) -> Vec<String> {
    use crate::keymap::component::PickerAction as P;
    action_hints(
        keys,
        &[
            (P::Accept, "open"),
            (P::Item(PickerItemAction::Stage), "stage"),
            (P::Item(PickerItemAction::Unstage), "unstage"),
            (P::Item(PickerItemAction::Stash), "stash"),
            (P::Item(PickerItemAction::Stashes), "stashes"),
            (P::Item(PickerItemAction::Actions), "actions"),
        ],
    )
}

fn stash_help(
    keys: &ui_core::keymap::Keymap<crate::keymap::component::PickerAction>,
) -> Vec<String> {
    use crate::keymap::component::PickerAction as P;
    action_hints(
        keys,
        &[
            (P::Accept, "inspect"),
            (P::Item(PickerItemAction::ApplyStash), "apply"),
            (
                P::Item(PickerItemAction::ApplyStashWithIndex),
                "apply with staged changes",
            ),
            (P::Item(PickerItemAction::Actions), "actions"),
        ],
    )
}

pub(super) fn action_hints(
    keys: &ui_core::keymap::Keymap<crate::keymap::component::PickerAction>,
    actions: &[(crate::keymap::component::PickerAction, &str)],
) -> Vec<String> {
    actions
        .iter()
        .filter_map(|(action, label)| {
            let key = crate::keymap::component::action_hint(keys, action);
            if key == "unbound" {
                None
            } else {
                Some(format!("{key} {label}"))
            }
        })
        .collect()
}

pub(super) fn generation(editor: &Editor) -> u64 {
    editor.handlers().git_operations.revision()
}

pub(super) fn stash_browser(
    editor: &Editor,
    path: PathBuf,
    workspace: PathBuf,
) -> anyhow::Result<Box<dyn Component>> {
    let repo = GitRepository::discover(&path)?;
    Ok(Box::new(overlaid(
        stash_picker(editor, repo, workspace, Vec::new()).refresh_on_open(),
    )))
}

struct StashData {
    repo: GitRepository,
    theme: Arc<theme::Theme>,
}
fn stash_picker(
    editor: &Editor,
    repo: GitRepository,
    workspace: PathBuf,
    entries: Vec<StashEntry>,
) -> Picker<StashEntry, StashData> {
    Picker::new_with_callback_result(
        editor.redraw().clone(),
        [
            PickerColumn::new("stash", |entry: &StashEntry, data: &StashData| {
                Span::styled(
                    entry.selector.as_str(),
                    data.theme.get("string.special.symbol"),
                )
                .into()
            }),
            PickerColumn::new("commit", |entry: &StashEntry, data| {
                Span::styled(&entry.id()[..12], data.theme.get("constant")).into()
            }),
            PickerColumn::new("message", |entry: &StashEntry, _| {
                entry.message.as_str().into()
            }),
        ],
        2,
        entries,
        StashData {
            repo,
            theme: Arc::new(editor.theme.clone()),
        },
        |_, entry, data, _| {
            let repo = data.repo.clone();
            let entry = entry.clone();
            PickerCallbackResult::CloseWithCallback(Box::new(move |compositor, cx| {
                compositor.push(Box::new(overlaid(stash_files_picker(
                    cx.editor, repo, entry,
                ))));
            }))
        },
    )
    .with_help(|maps| stash_help(&maps.stash_picker))
    .with_file_updates(
        editor,
        |data| data.repo.root(),
        |_, _, data, _| Box::pin(async move { data.repo.stashes().await }),
        view::features::workspace_changes::Policy {
            vcs: true,
            ..Default::default()
        },
    )
    .with_refresh_generation(editor, generation)
    .with_item_key(|entry| entry.id().to_owned())
    .with_item_data_actions(
        |maps| &maps.stash_picker,
        move |_, entry, data, action| {
            let Some(entry) = entry else {
                return PickerCallbackResult::KeepOpen;
            };
            let apply =
                |index| Command::Run(GitAction::Apply(data.repo.clone(), entry.clone(), index));
            let workspace = workspace.clone();
            let command = match action {
                PickerItemAction::ApplyStash => apply(false),
                PickerItemAction::ApplyStashWithIndex => apply(true),
                PickerItemAction::Actions => {
                    let choices = vec![
                        Choice::new("Apply and keep stash…", apply(false)),
                        Choice::new("Apply, restore staged changes and keep stash…", apply(true)),
                    ];
                    return PickerCallbackResult::KeepOpenWithCallback(Box::new(
                        move |compositor, _| {
                            compositor.push(menu("Stash actions".into(), choices, workspace))
                        },
                    ));
                }
                _ => return PickerCallbackResult::KeepOpen,
            };
            PickerCallbackResult::KeepOpenWithCallback(Box::new(move |compositor, cx| {
                dispatch(compositor, cx, workspace, command)
            }))
        },
    )
}

fn stash_files_picker(
    editor: &Editor,
    repo: GitRepository,
    entry: StashEntry,
) -> Picker<StashFile, StashFiles> {
    let data = StashFiles {
        repo,
        entry,
        theme: Arc::new(editor.theme.clone()),
        paths: crate::commands::picker::PathStyleConfig::new(editor),
    };
    let preview_repo = data.repo.clone();
    let preview_entry = data.entry.clone();
    Picker::new_with_callback_result(
        editor.redraw().clone(),
        [
            PickerColumn::new("kind", |file: &StashFile, data: &StashFiles| {
                let scope = if file.untracked() {
                    "diff.plus"
                } else {
                    "ui.text.inactive"
                };
                Span::styled(file.layer().label(), data.theme.get(scope)).into()
            }),
            PickerColumn::new("path", |file: &StashFile, data: &StashFiles| {
                data.paths.stylize(Some(file.path()), None)
            }),
        ],
        1,
        [],
        data,
        |cx, file, data, action| {
            let request = data.review_request(cx.editor, file);
            if file.is_deleted() {
                cx.editor.open_historical_review(request, action);
            } else {
                cx.editor.open_historical_version(request, action);
            }
            PickerCallbackResult::Close
        },
    )
    .with_custom_preview(
        ui::change_review::HistoricalReviewPreview::new(
            |file: &StashFile| Some(file.clone()),
            move |editor, file| {
                Ok(HistoricalReviewRequest::stash(
                    editor,
                    preview_repo.clone(),
                    preview_entry.clone(),
                    file.clone(),
                ))
            },
        )
        .with_keymap(|maps| &maps.picker),
    )
    .with_title("Stash files · Enter version")
    .with_file_updates(
        editor,
        |data| data.repo.root(),
        |_, _, data, cancel| {
            Box::pin(async move {
                event::cancelable_future(data.repo.stash_files(&data.entry), cancel)
                    .await
                    .unwrap_or_else(|| Err(anyhow::anyhow!("Stash browser closed")))
            })
        },
        Default::default(),
    )
    .refresh_on_open()
}

struct StashFiles {
    repo: GitRepository,
    entry: StashEntry,
    theme: Arc<theme::Theme>,
    paths: crate::commands::picker::PathStyleConfig,
}

impl StashFiles {
    fn review_request(&self, editor: &Editor, file: &StashFile) -> HistoricalReviewRequest {
        HistoricalReviewRequest::stash(editor, self.repo.clone(), self.entry.clone(), file.clone())
    }
}

#[cfg(test)]
mod tests;
