//! Actions and defaults owned by the terminal components that execute them.

use serde::{Deserialize, Serialize};
use ui_core::keymap::{Binding, Keymap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptAction {
    Cancel,
    Accept,
    MoveWordLeft,
    MoveWordRight,
    MoveWordEnd,
    MoveLeft,
    MoveRight,
    MoveStart,
    MoveEnd,
    DeleteWordBackward,
    DeleteWordForward,
    DeleteToStart,
    DeleteToEnd,
    DeleteBackward,
    DeleteForward,
    InsertWord,
    HistoryPrevious,
    HistoryNext,
    CompleteNext,
    CompletePrevious,
    ExitSelection,
    InsertRegister,
    ToggleSearchSyntax,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PickerAction {
    MoveUp,
    MoveDown,
    PageUp,
    PageDown,
    MoveStart,
    MoveEnd,
    Cancel,
    Accept,
    AcceptKeepOpen,
    AcceptHorizontalSplit,
    AcceptVerticalSplit,
    OpenAll,
    TogglePreview,
    ToggleLoading,
    ToggleReplacement,
    ToggleCaseSensitive,
    ReplaceAll,
    PreviewScrollUp,
    PreviewScrollDown,
    PreviewPrevious,
    PreviewNext,
    OpenPreview,
    PopulateQuicklist,
    /// Item actions are supplied only by the schema for a specific picker.
    #[serde(untagged, skip_deserializing)]
    Item(PickerItemAction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PickerItemAction {
    ToggleMark,
    CloseBuffer,
    #[serde(rename = "remove_entry")]
    RemoveQuicklistEntry,
    Stage,
    Unstage,
    Stash,
    Actions,
    Stashes,
    ApplyStash,
    ApplyStashWithIndex,
    #[serde(rename = "back")]
    HistoryBack,
    CreateBranch,
    DeleteBranch,
    CreateWorktree,
    RemoveWorktree,
    LockWorktree,
    UnlockWorktree,
    CreatePath,
    MovePath,
    CopyPath,
    DeletePath,
    YankPath,
    #[serde(untagged)]
    Directory(DirectoryAction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectoryAction {
    Collapse,
    Expand,
    #[serde(rename = "fold_open")]
    Open,
    #[serde(rename = "fold_close")]
    Close,
    #[serde(rename = "fold_toggle")]
    Toggle,
    #[serde(rename = "fold_all")]
    CloseAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarAction {
    Filter,
    FocusEditor,
    ChooseView,
    Explorer,
    Close,
    Hide,
    NextView,
    PreviousView,
    Resize,
    #[serde(untagged)]
    Picker(PickerAction),
}

impl SidebarAction {
    pub fn description(self) -> &'static str {
        match self {
            Self::Filter => "Filter results",
            Self::FocusEditor => "Focus document window",
            Self::ChooseView => "Choose a sidebar view",
            Self::Explorer => "Open file explorer sidebar",
            Self::Close => "Close sidebar view",
            Self::Hide => "Hide sidebar",
            Self::NextView => "Focus next window",
            Self::PreviousView => "Focus previous window",
            Self::Resize => "Resize sidebar",
            Self::Picker(action) => action.description(),
        }
    }
}

impl PickerAction {
    pub fn description(self) -> &'static str {
        match self {
            Self::MoveUp => "Move up",
            Self::MoveDown => "Move down",
            Self::PageUp => "Page up",
            Self::PageDown => "Page down",
            Self::MoveStart => "Move to start",
            Self::MoveEnd => "Move to end",
            Self::Cancel => "Cancel",
            Self::Accept => "Open selection",
            Self::AcceptKeepOpen => "Open selection and keep explorer focused",
            Self::AcceptHorizontalSplit => "Open in a split below",
            Self::AcceptVerticalSplit => "Open in a split to the right",
            Self::OpenAll => "Open all matching files",
            Self::TogglePreview => "Toggle preview",
            Self::ToggleLoading => "Pause loading, continue, or retry",
            Self::ToggleReplacement => "Toggle replacement input",
            Self::ToggleCaseSensitive => "Toggle case sensitivity",
            Self::ReplaceAll => "Replace all",
            Self::PreviewScrollUp => "Scroll preview up",
            Self::PreviewScrollDown => "Scroll preview down",
            Self::PreviewPrevious => "Previous preview",
            Self::PreviewNext => "Next preview",
            Self::OpenPreview => "Open preview",
            Self::PopulateQuicklist => "Populate quicklist",
            Self::Item(action) => match action {
                PickerItemAction::ToggleMark => "Toggle selection for quicklist",
                PickerItemAction::CloseBuffer => "Close buffer",
                PickerItemAction::RemoveQuicklistEntry => "Remove entry",
                PickerItemAction::Stage => "Stage",
                PickerItemAction::Unstage => "Unstage",
                PickerItemAction::Stash => "Stash",
                PickerItemAction::Actions => "Show actions",
                PickerItemAction::Stashes => "Show stashes",
                PickerItemAction::ApplyStash => "Apply stash",
                PickerItemAction::ApplyStashWithIndex => "Apply stash with index",
                PickerItemAction::HistoryBack => "Go back",
                PickerItemAction::CreatePath => "Create file or directory",
                PickerItemAction::MovePath => "Move file or directory",
                PickerItemAction::CopyPath => "Copy file or directory",
                PickerItemAction::DeletePath => "Delete file or directory",
                PickerItemAction::YankPath => "Yank path",
                PickerItemAction::Directory(action) => match action {
                    DirectoryAction::Collapse => "Collapse directory or its parent",
                    DirectoryAction::Expand => "Expand directory or open file",
                    DirectoryAction::Open => "Expand selected directory",
                    DirectoryAction::Close => "Collapse selected directory",
                    DirectoryAction::Toggle => "Toggle selected directory",
                    DirectoryAction::CloseAll => "Collapse all directories",
                },
                PickerItemAction::CreateBranch => "Create branch",
                PickerItemAction::DeleteBranch => "Delete branch",
                PickerItemAction::CreateWorktree => "Create worktree",
                PickerItemAction::RemoveWorktree => "Remove worktree",
                PickerItemAction::LockWorktree => "Lock worktree",
                PickerItemAction::UnlockWorktree => "Unlock worktree",
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuAction {
    Cancel,
    Accept,
    MoveUp,
    MoveDown,
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PopupAction {
    Cancel,
    ScrollUp,
    ScrollDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PageAction {
    Previous,
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlameAction {
    OpenCommit,
    CopyCommitId,
    CopyMessage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffAction {
    ScrollLeft,
    ScrollRight,
    Restore,
}

/// Terminal component maps, resolved from defaults and user configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentKeymaps {
    pub prompt: Keymap<PromptAction>,
    pub picker: Keymap<PickerAction>,
    pub plugin_picker: Keymap<PickerAction>,
    pub buffer_picker: Keymap<PickerAction>,
    pub quicklist_picker: Keymap<PickerAction>,
    pub git_picker: Keymap<PickerAction>,
    pub branch_picker: Keymap<PickerAction>,
    pub worktree_picker: Keymap<PickerAction>,
    pub stash_picker: Keymap<PickerAction>,
    pub history_picker: Keymap<PickerAction>,
    pub file_explorer: Keymap<PickerAction>,
    pub sidebar: Keymap<SidebarAction>,
    pub sidebar_filter: Keymap<SidebarAction>,
    pub plugin_sidebar: Keymap<SidebarAction>,
    pub plugin_sidebar_filter: Keymap<SidebarAction>,
    pub menu: Keymap<MenuAction>,
    pub popup: Keymap<PopupAction>,
    pub hover: Keymap<PageAction>,
    pub signature_help: Keymap<PageAction>,
    pub blame: Keymap<BlameAction>,
    pub diff: Keymap<DiffAction>,
}

fn bindings<A: Copy>(entries: &[(&str, A)]) -> Keymap<A> {
    let mut keys = Keymap::default();
    for &(key, action) in entries {
        assert!(
            keys.bindings
                .insert(key.parse().unwrap(), Binding::Action(action))
                .is_none(),
            "duplicate default binding: {key}"
        );
    }
    keys
}

fn quicklist_picker_keymap(picker: &Keymap<PickerAction>) -> Keymap<PickerAction> {
    let mut keys = picker.clone();
    keys.merge(bindings(&[(
        "C-x",
        PickerAction::Item(PickerItemAction::RemoveQuicklistEntry),
    )]));
    keys
}

impl ComponentKeymaps {
    pub fn sidebar_filter(explorer: Keymap<PickerAction>) -> Keymap<SidebarAction> {
        let mut keys = explorer.map_actions(SidebarAction::Picker);
        keys.merge(bindings(&[("C-e", SidebarAction::FocusEditor)]));
        keys
    }

    pub fn sidebar(explorer: Keymap<PickerAction>) -> Keymap<SidebarAction> {
        use DirectoryAction as D;
        use PickerAction as P;
        use SidebarAction as S;
        let mut keys = Self::sidebar_navigation(explorer);
        let directory = |action| S::Picker(P::Item(PickerItemAction::Directory(action)));
        let fold = bindings(&[
            ("o", directory(D::Open)),
            ("c", directory(D::Close)),
            ("a", directory(D::Toggle)),
            ("C", directory(D::CloseAll)),
        ]);
        keys.bindings
            .insert("z".parse().unwrap(), Binding::Node(fold));
        keys
    }

    pub fn sidebar_navigation(picker: Keymap<PickerAction>) -> Keymap<SidebarAction> {
        use PickerAction as P;
        use SidebarAction as S;
        let mut keys = Self::sidebar_filter(picker);
        keys.merge(bindings(&[
            ("/", S::Filter),
            ("j", S::Picker(P::MoveDown)),
            ("k", S::Picker(P::MoveUp)),
            ("q", S::Close),
        ]));
        let goto = bindings(&[("g", S::Picker(P::MoveStart)), ("e", S::Picker(P::MoveEnd))]);
        let windows = bindings(&[
            ("l", S::FocusEditor),
            ("C-l", S::FocusEditor),
            ("right", S::FocusEditor),
            ("w", S::NextView),
            ("C-w", S::NextView),
            ("W", S::PreviousView),
            ("q", S::Close),
            ("C-q", S::Close),
            ("e", S::Explorer),
            ("p", S::ChooseView),
            ("b", S::Hide),
            ("r", S::Resize),
        ]);
        keys.bindings.extend(
            [("g", goto), ("C-w", windows)]
                .map(|(key, node)| (key.parse().unwrap(), Binding::Node(node))),
        );
        keys
    }
    pub fn git_picker(mut shared: Keymap<PickerAction>) -> Keymap<PickerAction> {
        use PickerItemAction as I;
        shared.merge(bindings(&[
            ("A-p", PickerAction::PreviewPrevious),
            ("A-n", PickerAction::PreviewNext),
            ("A-a", PickerAction::Item(I::Actions)),
            ("A-A", PickerAction::OpenAll),
            ("A-s", PickerAction::Item(I::Stage)),
            ("A-u", PickerAction::Item(I::Unstage)),
            ("A-z", PickerAction::Item(I::Stash)),
            ("A-l", PickerAction::Item(I::Stashes)),
        ]));
        shared
    }
    pub fn plugin_picker(mut shared: Keymap<PickerAction>) -> Keymap<PickerAction> {
        shared.merge(bindings(&[
            ("A-a", PickerAction::Item(PickerItemAction::Actions)),
            ("A-m", PickerAction::Item(PickerItemAction::ToggleMark)),
        ]));
        shared
    }
    pub fn history_picker(mut shared: Keymap<PickerAction>) -> Keymap<PickerAction> {
        shared.merge(bindings(&[
            ("A-a", PickerAction::Item(PickerItemAction::Actions)),
            ("A-h", PickerAction::Item(PickerItemAction::HistoryBack)),
        ]));
        shared
    }

    pub fn file_explorer(mut shared: Keymap<PickerAction>) -> Keymap<PickerAction> {
        use PickerItemAction as I;
        shared.merge(bindings(&[
            ("A-n", PickerAction::Item(I::CreatePath)),
            ("A-m", PickerAction::Item(I::MovePath)),
            ("A-c", PickerAction::Item(I::CopyPath)),
            ("A-d", PickerAction::Item(I::DeletePath)),
            ("A-y", PickerAction::Item(I::YankPath)),
        ]));
        shared
    }

    pub fn branch_picker(mut shared: Keymap<PickerAction>) -> Keymap<PickerAction> {
        shared
            .bindings
            .retain(|_, binding| binding.actions() != Some(&[PickerAction::ToggleLoading]));
        shared.merge(bindings(&[
            ("A-n", PickerAction::Item(PickerItemAction::CreateBranch)),
            ("A-d", PickerAction::Item(PickerItemAction::DeleteBranch)),
        ]));
        shared
    }

    pub fn worktree_picker(mut shared: Keymap<PickerAction>) -> Keymap<PickerAction> {
        shared
            .bindings
            .retain(|_, binding| binding.actions() != Some(&[PickerAction::ToggleLoading]));
        shared.merge(bindings(&[
            ("A-n", PickerAction::Item(PickerItemAction::CreateWorktree)),
            ("A-d", PickerAction::Item(PickerItemAction::RemoveWorktree)),
            ("A-l", PickerAction::Item(PickerItemAction::LockWorktree)),
            ("A-u", PickerAction::Item(PickerItemAction::UnlockWorktree)),
        ]));
        shared
    }

    pub fn stash_picker(mut shared: Keymap<PickerAction>) -> Keymap<PickerAction> {
        use PickerItemAction as I;
        shared.merge(bindings(&[
            ("A-a", PickerAction::Item(I::Actions)),
            ("A-s", PickerAction::Item(I::ApplyStash)),
            ("A-i", PickerAction::Item(I::ApplyStashWithIndex)),
        ]));
        shared
    }
}

impl Default for ComponentKeymaps {
    fn default() -> Self {
        Self::with_overrides(|_| {})
    }
}

impl ComponentKeymaps {
    /// Accumulate child overrides separately so even user-specific bindings
    /// take precedence over workspace changes to the parent map.
    pub(crate) fn with_overrides(apply: impl FnOnce(&mut Self)) -> Self {
        fn inherit<A>(overrides: &mut Keymap<A>, mut parent: Keymap<A>) {
            parent.merge(std::mem::take(overrides));
            *overrides = parent;
        }

        use MenuAction as M;
        use PickerAction as K;
        use PopupAction as O;
        use PromptAction as P;
        let pages = bindings(&[("A-p", PageAction::Previous), ("A-n", PageAction::Next)]);
        let picker = bindings(&[
            ("S-tab", K::MoveUp),
            ("up", K::MoveUp),
            ("C-p", K::MoveUp),
            ("tab", K::MoveDown),
            ("down", K::MoveDown),
            ("C-n", K::MoveDown),
            ("pagedown", K::PageDown),
            ("C-d", K::PageDown),
            ("pageup", K::PageUp),
            ("C-u", K::PageUp),
            ("home", K::MoveStart),
            ("end", K::MoveEnd),
            ("esc", K::Cancel),
            ("C-c", K::Cancel),
            ("C-q", K::PopulateQuicklist),
            ("A-a", K::OpenAll),
            ("A-ret", K::AcceptKeepOpen),
            ("ret", K::Accept),
            ("C-s", K::AcceptHorizontalSplit),
            ("C-v", K::AcceptVerticalSplit),
            ("C-t", K::TogglePreview),
            ("C-l", K::ToggleLoading),
            ("A-r", K::ToggleReplacement),
            ("A-c", K::ToggleCaseSensitive),
            ("C-ret", K::ReplaceAll),
            ("Meta-ret", K::ReplaceAll),
            ("A-k", K::PreviewScrollUp),
            ("A-up", K::PreviewScrollUp),
            ("A-j", K::PreviewScrollDown),
            ("A-down", K::PreviewScrollDown),
            ("A-o", K::OpenPreview),
        ]);
        let mut maps = Self {
            prompt: bindings(&[
                ("esc", P::Cancel),
                ("C-c", P::Cancel),
                ("ret", P::Accept),
                ("A-b", P::MoveWordLeft),
                ("C-left", P::MoveWordLeft),
                ("A-left", P::MoveWordLeft),
                ("A-f", P::MoveWordRight),
                ("C-right", P::MoveWordRight),
                ("A-right", P::MoveWordEnd),
                ("C-b", P::MoveLeft),
                ("left", P::MoveLeft),
                ("C-f", P::MoveRight),
                ("right", P::MoveRight),
                ("C-e", P::MoveEnd),
                ("end", P::MoveEnd),
                ("C-end", P::MoveEnd),
                ("Meta-right", P::MoveEnd),
                ("C-a", P::MoveStart),
                ("home", P::MoveStart),
                ("C-home", P::MoveStart),
                ("Meta-left", P::MoveStart),
                ("C-w", P::DeleteWordBackward),
                ("A-backspace", P::DeleteWordBackward),
                ("C-backspace", P::DeleteWordBackward),
                ("A-d", P::DeleteWordForward),
                ("A-del", P::DeleteWordForward),
                ("C-del", P::DeleteWordForward),
                ("C-k", P::DeleteToEnd),
                ("C-u", P::DeleteToStart),
                ("Meta-backspace", P::DeleteToStart),
                ("C-h", P::DeleteBackward),
                ("backspace", P::DeleteBackward),
                ("S-backspace", P::DeleteBackward),
                ("C-d", P::DeleteForward),
                ("del", P::DeleteForward),
                ("C-s", P::InsertWord),
                ("C-p", P::HistoryPrevious),
                ("up", P::HistoryPrevious),
                ("C-n", P::HistoryNext),
                ("down", P::HistoryNext),
                ("tab", P::CompleteNext),
                ("S-tab", P::CompletePrevious),
                ("C-q", P::ExitSelection),
                ("C-r", P::InsertRegister),
                ("A-r", P::ToggleSearchSyntax),
            ]),
            plugin_picker: Keymap::default(),
            buffer_picker: Keymap::default(),
            quicklist_picker: Keymap::default(),
            git_picker: Keymap::default(),
            branch_picker: Keymap::default(),
            worktree_picker: Keymap::default(),
            stash_picker: Keymap::default(),
            history_picker: Keymap::default(),
            file_explorer: Keymap::default(),
            plugin_sidebar: Keymap::default(),
            plugin_sidebar_filter: Keymap::default(),
            sidebar: Keymap::default(),
            sidebar_filter: Keymap::default(),
            picker,
            menu: bindings(&[
                ("esc", M::Cancel),
                ("C-c", M::Cancel),
                ("ret", M::Accept),
                ("S-tab", M::MoveUp),
                ("up", M::MoveUp),
                ("C-p", M::MoveUp),
                ("tab", M::MoveDown),
                ("down", M::MoveDown),
                ("C-n", M::MoveDown),
                ("pageup", M::PageUp),
                ("C-u", M::PageUp),
                ("pagedown", M::PageDown),
                ("C-d", M::PageDown),
            ]),
            popup: bindings(&[
                ("esc", O::Cancel),
                ("C-c", O::Cancel),
                ("pagedown", O::ScrollDown),
                ("C-d", O::ScrollDown),
                ("pageup", O::ScrollUp),
                ("C-u", O::ScrollUp),
            ]),
            hover: pages.clone(),
            signature_help: pages,
            diff: bindings(&[
                ("left", DiffAction::ScrollLeft),
                ("right", DiffAction::ScrollRight),
                ("r", DiffAction::Restore),
            ]),
            blame: bindings(&[
                ("ret", BlameAction::OpenCommit),
                ("y", BlameAction::CopyCommitId),
                ("Y", BlameAction::CopyMessage),
            ]),
        };
        apply(&mut maps);

        let picker = &maps.picker;
        maps.plugin_picker = Self::plugin_picker(picker.clone());
        inherit(&mut maps.buffer_picker, picker.clone());
        inherit(&mut maps.quicklist_picker, quicklist_picker_keymap(picker));
        inherit(&mut maps.git_picker, Self::git_picker(picker.clone()));
        inherit(&mut maps.branch_picker, Self::branch_picker(picker.clone()));
        inherit(
            &mut maps.worktree_picker,
            Self::worktree_picker(picker.clone()),
        );
        inherit(&mut maps.stash_picker, Self::stash_picker(picker.clone()));
        inherit(
            &mut maps.history_picker,
            Self::history_picker(picker.clone()),
        );
        inherit(&mut maps.file_explorer, Self::file_explorer(picker.clone()));

        maps.plugin_sidebar = Self::sidebar_navigation(maps.plugin_picker.clone());
        maps.plugin_sidebar.merge(maps.sidebar.clone());
        maps.plugin_sidebar_filter = Self::sidebar_filter(maps.plugin_picker.clone());
        maps.plugin_sidebar_filter
            .merge(maps.sidebar_filter.clone());

        let explorer = &maps.file_explorer;
        inherit(&mut maps.sidebar, Self::sidebar(explorer.clone()));
        inherit(
            &mut maps.sidebar_filter,
            Self::sidebar_filter(explorer.clone()),
        );
        maps
    }
}

pub(crate) fn action_hint<A: PartialEq>(keys: &Keymap<A>, action: &A) -> String {
    keys.bindings
        .iter()
        .filter_map(|(key, binding)| {
            let suffix = match binding {
                binding if binding.actions() == Some(std::slice::from_ref(action)) => String::new(),
                Binding::Node(keys) => {
                    let hint = action_hint(keys, action);
                    if hint == "unbound" {
                        return None;
                    }
                    hint
                }
                _ => return None,
            };
            Some(format!("{}{suffix}", key.key_sequence_format()))
        })
        .min_by_key(|hint| (hint.len(), hint.clone()))
        .unwrap_or_else(|| "unbound".into())
}
