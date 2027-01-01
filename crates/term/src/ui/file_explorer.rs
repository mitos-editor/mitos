//! File explorer views and create, move, copy, delete, and yank actions.
//!
//! Every change goes through [`Editor::request_file_operation`], so open buffers follow
//! moves, language servers get their will/did notifications, and existing paths are
//! never overwritten. The explorer refreshes from the editor's file-operation revision,
//! so it updates even when file watching is disabled.

use std::{
    borrow::Cow,
    error::Error,
    path::{Path, PathBuf, MAIN_SEPARATOR},
    sync::Arc,
};

use super::{icon_span, FileExplorer, Picker, PickerColumn};
use editor_core::unicode::segmentation::UnicodeSegmentation;
use theme::{icons::ICONS, Theme};
use tui::text::Span;
use view::{
    editor::{Action, FileOperation},
    quicklist::{QuicklistEntry, QuicklistPosition, QuicklistTarget},
    Editor,
};

use crate::{
    compositor::{self, Context},
    keymap::component::{DirectoryAction, PickerItemAction},
    ui::{self, picker::PickerCallbackResult, prompt::Movement, Prompt, PromptEvent},
};

mod tree;

pub(super) use tree::ExplorerTree;
use tree::{query, query_async};

/// (path, is the path a directory?)
pub(super) type ExplorerItem = (PathBuf, bool);
#[derive(Clone)]
pub struct ExplorerData {
    pub(super) root: PathBuf,
    pub(super) theme: Arc<Theme>,
    pub(super) show_icons: bool,
    pub(super) tree: Option<ExplorerTree>,
}

pub(super) fn picker(
    root: PathBuf,
    editor: &Editor,
    tree: bool,
) -> Result<FileExplorer, std::io::Error> {
    let tree_mode = tree;
    let mut revision = editor.file_operation_revision();
    let mut config = editor.config().file_explorer.clone();
    let tree = tree.then(ExplorerTree::default);
    let options = content(&root, tree.as_ref(), &editor.config().file_explorer, || {
        false
    })?;

    let columns = [PickerColumn::new(
        "path",
        |(path, is_dir): &ExplorerItem, data: &ExplorerData| {
            let ExplorerData {
                root,
                theme,
                show_icons,
                tree,
            } = data;
            let name = path.file_name();
            let name = name.map_or_else(|| Cow::Borrowed(".."), |name| name.to_string_lossy());
            let directory_style = theme.get("ui.text.directory");

            let prefix = tree
                .as_ref()
                .filter(|_| !show_icons)
                .map_or_else(String::new, |tree| {
                    let depth = path
                        .strip_prefix(root)
                        .map_or(0, |path| path.components().count().saturating_sub(1));
                    let marker = if *is_dir {
                        if tree.is_expanded(path) {
                            "▾ "
                        } else {
                            "▸ "
                        }
                    } else {
                        "  "
                    };
                    format!("{}{marker}", "  ".repeat(depth))
                });
            if *is_dir {
                Span::styled(format!("{prefix}{name}/"), directory_style).into()
            } else {
                format!("{prefix}{name}").into()
            }
        },
    )
    .with_prefix(|(path, is_dir), data| {
        let ExplorerData {
            root,
            theme,
            show_icons,
            tree,
        } = data;
        if !show_icons {
            return None;
        }
        let icon = if *is_dir {
            let name = path.file_name();
            let is_open =
                name.is_none() || tree.as_ref().is_some_and(|tree| tree.is_expanded(path));
            let name = name.map_or_else(|| Cow::Borrowed(".."), |name| name.to_string_lossy());
            ICONS.fs().directory().get_with_style_or_default(
                &name,
                is_open,
                theme,
                theme.get("ui.text.directory"),
            )
        } else {
            ICONS.fs().file().get_with_style_or_default(path, theme)
        };
        let mut span = icon_span(icon.with_no_left_padding());
        if tree.is_some() {
            let depth = path
                .strip_prefix(root)
                .map_or(0, |path| path.components().count().saturating_sub(1));
            span.content = format!("{}{}", "  ".repeat(depth), span.content).into();
        }
        Some(span)
    })];
    let picker = Picker::new_with_callback_result(
        editor.redraw().clone(),
        columns,
        0,
        options,
        ExplorerData {
            root,
            theme: Arc::new(editor.theme.clone()),
            show_icons: editor.config().icons,
            tree,
        },
        accept,
    )
    .with_title("File Explorer")
    .with_open_all_target(|_, (path, is_dir)| (!is_dir).then(|| path.as_path().into()))
    .with_preview(|_editor, (path, _is_dir)| Some((path.as_path().into(), None)))
    .with_quicklist(|_editor, (path, is_dir)| {
        if *is_dir {
            return None;
        }

        Some(QuicklistEntry {
            target: QuicklistTarget::Path(path.clone()),
            position: QuicklistPosition::None,
        })
    })
    .with_file_updates(editor, |data| &data.root, tree::refresh, Default::default())
    .with_refresh_generation(editor, Editor::file_operation_revision)
    .with_item_key(|(path, _)| path.clone())
    .with_item_data_actions(|maps| &maps.file_explorer, action);

    Ok(if tree_mode {
        picker
            .with_query_options(query)
            .with_async_query_options(query_async)
            .with_query_updates(move |editor, data| {
                let current = editor.file_operation_revision();
                let current_config = &editor.config().file_explorer;
                if current == revision && current_config == &config {
                    return false;
                }
                revision = current;
                config = current_config.clone();
                data.tree.as_ref().unwrap().clear_index();
                true
            })
    } else {
        picker
    })
}

fn content(
    root: &Path,
    tree: Option<&ExplorerTree>,
    config: &editor_config::FileExplorerConfig,
    cancelled: impl Fn() -> bool,
) -> std::io::Result<Vec<ExplorerItem>> {
    let Some(tree) = tree else {
        return directory_content_cancellable(root, config, cancelled);
    };
    let children = |path: &Path| {
        directory_content_cancellable(path, config, &cancelled).map(|rows| {
            rows.into_iter()
                .filter(|(path, _)| path.file_name().is_some())
                .collect()
        })
    };
    tree.expanded
        .rows(
            children(root)?,
            |(path, _)| path,
            |(path, is_dir)| {
                if *is_dir && !cancelled() {
                    children(path)
                } else {
                    Ok(Vec::new())
                }
            },
        )
        .map(|rows| rows.into_iter().map(|(item, _)| item).collect())
}

pub(super) fn directory_content(
    root: &Path,
    config: &editor_config::FileExplorerConfig,
) -> Result<Vec<(PathBuf, bool)>, std::io::Error> {
    directory_content_cancellable(root, config, || false)
}

fn directory_content_cancellable(
    root: &Path,
    config: &editor_config::FileExplorerConfig,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<(PathBuf, bool)>, std::io::Error> {
    // Keep the previous listing when its directory disappears or becomes unreadable.
    std::fs::read_dir(root)?;
    let mut content: Vec<(PathBuf, bool)> = crate::files::explorer_options(config)
        .walker(root)
        .types(crate::files::excluded_types())
        .build()
        .take_while(|_| !cancelled())
        .filter_map(|entry| {
            entry
                .map(|entry| {
                    let path = entry.path();
                    let is_dir = search::entry_file_type(&entry).is_some_and(|kind| kind.is_dir());
                    (path.to_path_buf(), is_dir)
                })
                .ok()
                .filter(|entry| entry.0 != root)
        })
        .collect();

    content.sort_by(|(path1, is_dir1), (path2, is_dir2)| (!is_dir1, path1).cmp(&(!is_dir2, path2)));

    if root.parent().is_some() {
        content.insert(0, (root.join(".."), true));
    }

    Ok(content)
}

type ActionResult = PickerCallbackResult<ExplorerItem, ExplorerData>;

fn accept(
    cx: &mut Context,
    item: &ExplorerItem,
    data: &ExplorerData,
    action: Action,
) -> ActionResult {
    let (path, is_dir) = item;
    if *is_dir {
        return if data.tree.is_some() {
            directory_action(cx.editor, Some(item), data, DirectoryAction::Toggle)
        } else {
            replace_directory(cx.editor, stdx::path::normalize(path), None, None)
        };
    }

    open_file(cx.editor, path, action)
}

fn open_file(editor: &mut Editor, path: &Path, action: Action) -> ActionResult {
    if let Err(err) = editor.open(path, action) {
        editor.set_error(|| {
            if let Some(err) = err.source() {
                format!("{}", err)
            } else {
                format!("unable to open \"{}\"", path.display())
            }
        });
        return PickerCallbackResult::KeepOpen;
    }
    PickerCallbackResult::Close
}

fn replace_directory(
    editor: &mut Editor,
    root: PathBuf,
    tree: Option<ExplorerTree>,
    select: Option<&Path>,
) -> ActionResult {
    match content(&root, tree.as_ref(), &editor.config().file_explorer, || {
        false
    }) {
        Ok(options) => PickerCallbackResult::Replace {
            cursor: select
                .and_then(|target| options.iter().position(|(path, _)| path == target))
                .map(|index| index as u32),
            options,
            editor_data: ExplorerData {
                root,
                theme: Arc::new(editor.theme.clone()),
                show_icons: editor.config().icons,
                tree,
            },
        },
        Err(err) => {
            editor.set_error(|| err.to_string());
            PickerCallbackResult::KeepOpen
        }
    }
}

fn directory_action(
    editor: &mut Editor,
    item: Option<&ExplorerItem>,
    data: &ExplorerData,
    action: DirectoryAction,
) -> ActionResult {
    if let (DirectoryAction::Expand, Some((path, false))) = (action, item) {
        return open_file(editor, path, Action::Replace);
    }
    let Some(mut tree) = data.tree.clone() else {
        return PickerCallbackResult::KeepOpen;
    };
    let mut select = None;
    let changed = match (action, item) {
        (DirectoryAction::Expand | DirectoryAction::Collapse, Some((path, is_dir))) => {
            let expand = action == DirectoryAction::Expand;
            let target = if !expand && (!is_dir || !tree.is_expanded(path)) {
                // The workspace root has no row to select.
                let Some(parent) = path.parent().filter(|parent| *parent != data.root) else {
                    return PickerCallbackResult::KeepOpen;
                };
                select = Some(parent);
                parent
            } else {
                path.as_path()
            };
            // Search shows ancestors as open without changing their saved expansion.
            // Restore the full tree even if the target already has the requested state.
            tree.reveal(&data.root, target);
            tree.expanded.set_expanded(target.to_owned(), expand) || tree.searching
        }
        (DirectoryAction::CloseAll, _) => tree.expanded.clear(),
        (DirectoryAction::Toggle, Some((path, true))) => {
            tree.reveal(&data.root, path);
            tree.expanded.toggle(path.clone());
            true
        }
        (DirectoryAction::Open | DirectoryAction::Close, Some((path, true))) => tree
            .expanded
            .set_expanded(path.clone(), action == DirectoryAction::Open),
        _ => false,
    };
    if !changed {
        return PickerCallbackResult::KeepOpen;
    }
    tree.searching = false;
    tree.reset_index();
    replace_directory(editor, data.root.clone(), Some(tree), select)
}

/// Open a file, expand a tree directory, or select the first child of an expanded one.
/// Without a tree, show the selected directory instead.
fn enter_directory(
    cx: &mut Context,
    selected: Option<&ExplorerItem>,
    data: &ExplorerData,
) -> ActionResult {
    let Some(item @ (path, is_dir)) = selected else {
        return PickerCallbackResult::KeepOpen;
    };
    match &data.tree {
        None => accept(cx, item, data, Action::Replace),
        Some(_) if !is_dir => open_file(cx.editor, path, Action::Replace),
        Some(tree) if tree.is_expanded(path) => {
            let directory = path.clone();
            PickerCallbackResult::Select(Box::new(move |(path, _)| {
                path.parent() == Some(directory.as_path())
            }))
        }
        Some(_) => directory_action(cx.editor, selected, data, DirectoryAction::Open),
    }
}

/// Collapse an expanded tree directory, or select the parent of any other entry.
/// Without a tree, show the parent of the current directory instead.
fn leave_directory(
    editor: &mut Editor,
    selected: Option<&ExplorerItem>,
    data: &ExplorerData,
) -> ActionResult {
    let Some(tree) = &data.tree else {
        return match data.root.parent() {
            Some(parent) => replace_directory(editor, parent.to_path_buf(), None, None),
            None => PickerCallbackResult::KeepOpen,
        };
    };
    let Some((path, is_dir)) = selected else {
        return PickerCallbackResult::KeepOpen;
    };
    // Search results always show their directories expanded.
    if *is_dir && !tree.searching && tree.is_expanded(path) {
        return directory_action(editor, selected, data, DirectoryAction::Close);
    }
    let Some(parent) = path.parent().map(Path::to_path_buf) else {
        return PickerCallbackResult::KeepOpen;
    };
    PickerCallbackResult::Select(Box::new(move |(path, _)| *path == parent))
}

/// Run an explorer item action for the selected entry of the directory `data.root`.
pub(super) fn action(
    cx: &mut Context,
    item: Option<&ExplorerItem>,
    data: &ExplorerData,
    action: PickerItemAction,
) -> ActionResult {
    // `../` is a navigation entry, not something to move, copy or delete.
    let selected = item.filter(|(path, _)| path.file_name().is_some());
    match action {
        PickerItemAction::Directory(action)
            if matches!(action, DirectoryAction::Expand | DirectoryAction::Collapse)
                || data.tree.as_ref().is_some_and(|tree| !tree.searching) =>
        {
            directory_action(cx.editor, selected, data, action)
        }
        PickerItemAction::EnterDirectory => enter_directory(cx, selected, data),
        PickerItemAction::LeaveDirectory => leave_directory(cx.editor, selected, data),
        PickerItemAction::CreatePath => prompt(
            "create:",
            directory_prefix(if data.tree.is_some() {
                selected.map_or(data.root.as_path(), |(path, is_dir)| {
                    if *is_dir {
                        path.as_path()
                    } else {
                        path.parent().unwrap_or(&data.root)
                    }
                })
            } else {
                &data.root
            }),
            None,
            |editor, input| {
                let is_dir = input.ends_with(MAIN_SEPARATOR) || input.ends_with('/');
                editor.request_file_operation(FileOperation::Create {
                    path: input_path(input),
                    is_dir,
                })
            },
        ),
        PickerItemAction::MovePath | PickerItemAction::CopyPath => {
            let Some((path, is_dir)) = selected else {
                return nothing_selected(cx);
            };
            let copy = action == PickerItemAction::CopyPath;
            if copy && *is_dir {
                cx.editor
                    .set_error(|| "Copying directories is not supported");
                return PickerCallbackResult::KeepOpen;
            }
            let from = path.clone();
            prompt(
                if copy { "copy to:" } else { "move to:" },
                display(path),
                before_extension(path, *is_dir),
                move |editor, input| {
                    let to = into_directory(&from, input_path(input));
                    let from = from.clone();
                    editor.request_file_operation(if copy {
                        FileOperation::Copy { from, to }
                    } else {
                        FileOperation::Move { from, to }
                    })
                },
            )
        }
        PickerItemAction::DeletePath => {
            let Some((path, is_dir)) = selected else {
                return nothing_selected(cx);
            };
            let (path, recursive) = (path.clone(), *is_dir);
            let label = if recursive {
                format!("delete {}/ and its contents? (y/n):", display(&path))
            } else {
                format!("delete {}? (y/n):", display(&path))
            };
            confirm(label, move |editor| {
                editor.request_file_operation(FileOperation::Delete {
                    path: path.clone(),
                    recursive,
                })
            })
        }
        PickerItemAction::YankPath => {
            if let Some((path, _)) = item {
                yank(cx, &stdx::path::normalize(path));
            }
            PickerCallbackResult::KeepOpen
        }
        _ => PickerCallbackResult::KeepOpen,
    }
}

fn nothing_selected(cx: &mut Context) -> ActionResult {
    cx.editor.set_error(|| "Select a file or directory first");
    PickerCallbackResult::KeepOpen
}

/// Show a path as the user would type it: relative to the working directory, or with `~`.
fn display(path: &Path) -> String {
    stdx::path::get_relative_path(path)
        .to_string_lossy()
        .into_owned()
}

/// The prompt text for a new entry in `directory`, ending in a separator.
fn directory_prefix(directory: &Path) -> String {
    let directory = display(directory);
    if directory.is_empty() {
        directory
    } else {
        format!("{directory}{MAIN_SEPARATOR}")
    }
}

fn input_path(input: &str) -> PathBuf {
    stdx::path::canonicalize(input)
}

/// Moving or copying onto an existing directory puts the entry inside it, like `:move`.
fn into_directory(from: &Path, to: PathBuf) -> PathBuf {
    match from.file_name() {
        Some(name) if to.is_dir() && stdx::path::normalize(from) != to => to.join(name),
        _ => to,
    }
}

/// Put the cursor before a file's extension, which a rename usually keeps.
fn before_extension(path: &Path, is_dir: bool) -> Option<Movement> {
    if is_dir {
        return None;
    }
    path.extension().map(|extension| {
        Movement::BackwardChar(extension.to_string_lossy().graphemes(false).count() + 1)
    })
}

fn yank(cx: &mut Context, path: &Path) {
    let register = cx
        .interaction
        .selected_register
        .take()
        .unwrap_or(cx.editor.config().clipboard.default_yank_register);
    let editor = &mut cx.editor;
    let path = display(path);
    match editor.registers.write(register, vec![path.clone()]) {
        Ok(()) => editor.set_status(format!("Yanked {path} to register {register}")),
        Err(error) => editor.set_error(|| error.to_string()),
    }
}

/// Ask for a path above the explorer, then run `operation` with the entered text.
fn prompt(
    label: &'static str,
    prefill: String,
    movement: Option<Movement>,
    operation: impl Fn(&mut Editor, &str) -> anyhow::Result<()> + 'static,
) -> ActionResult {
    let unchanged = prefill.clone();
    PickerCallbackResult::KeepOpenWithCallback(Box::new(
        move |compositor: &mut compositor::Compositor, cx: &mut Context| {
            let mut prompt = Prompt::new(
                label.into(),
                None,
                ui::completers::filename,
                move |cx, input: &str, event| {
                    if event != PromptEvent::Validate
                        || input.trim().is_empty()
                        || input == unchanged
                    {
                        return;
                    }
                    if let Err(error) = operation(cx.editor, input) {
                        cx.editor.set_error(|| error.to_string());
                    }
                },
            )
            .with_line(prefill, cx.editor);
            if let Some(movement) = movement {
                prompt.move_cursor(movement);
            }
            compositor.push(Box::new(prompt));
        },
    ))
}

/// Run `operation` only when the user answers `y`.
fn confirm(
    label: String,
    operation: impl Fn(&mut Editor) -> anyhow::Result<()> + 'static,
) -> ActionResult {
    PickerCallbackResult::KeepOpenWithCallback(Box::new(
        move |compositor: &mut compositor::Compositor, _: &mut Context| {
            let prompt = Prompt::new(
                label.into(),
                None,
                ui::completers::none,
                move |cx, input: &str, event| {
                    if event != PromptEvent::Validate || !input.trim().eq_ignore_ascii_case("y") {
                        return;
                    }
                    if let Err(error) = operation(cx.editor) {
                        cx.editor.set_error(|| error.to_string());
                    }
                },
            );
            compositor.push(Box::new(prompt));
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_content_preserves_each_directory_level() {
        let root = tempfile::tempdir().unwrap();
        let config = editor_config::FileExplorerConfig::default();
        for service in ["alpha", "beta"] {
            std::fs::create_dir_all(root.path().join(service).join("src").join("data")).unwrap();
        }
        std::fs::write(root.path().join("config.yaml"), "").unwrap();

        assert_eq!(
            directory_content(root.path(), &config).unwrap(),
            vec![
                (root.path().join(".."), true),
                (root.path().join("alpha"), true),
                (root.path().join("beta"), true),
                (root.path().join("config.yaml"), false),
            ]
        );
        let service = root.path().join("alpha");
        assert_eq!(
            directory_content(&service, &config).unwrap(),
            vec![(service.join(".."), true), (service.join("src"), true)]
        );
    }

    #[test]
    fn new_entries_are_prefixed_with_the_shown_directory() {
        let cwd = stdx::env::current_working_dir();
        assert_eq!(directory_prefix(&cwd), "");
        assert_eq!(
            directory_prefix(&cwd.join("src")),
            format!("src{MAIN_SEPARATOR}")
        );
    }

    #[test]
    fn renames_place_the_cursor_before_a_file_extension() {
        assert!(matches!(
            before_extension(Path::new("a/b.rs"), false),
            Some(Movement::BackwardChar(3))
        ));
        assert!(before_extension(Path::new("a/Makefile"), false).is_none());
        assert!(before_extension(Path::new("a/dir.d"), true).is_none());
    }

    #[test]
    fn moving_onto_a_directory_moves_into_it() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("a.txt");
        let target = dir.path().join("sub");
        std::fs::create_dir(&target).unwrap();
        assert_eq!(into_directory(&from, target.clone()), target.join("a.txt"));
        let new = dir.path().join("b.txt");
        assert_eq!(into_directory(&from, new.clone()), new);
    }
}
