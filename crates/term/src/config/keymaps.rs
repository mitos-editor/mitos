//! Editor and component keymaps, including picker-specific inheritance.
use crate::keymap::component::{
    BlameAction, ComponentKeymaps, DiffAction, DirectoryAction, MenuAction, PageAction,
    PickerAction, PickerItemAction, PopupAction, PromptAction, SidebarAction,
};
use crate::keymap::{self, KeyTrie};
use serde::{Deserialize, Deserializer};
use std::collections::HashMap;
use ui_core::keymap::Keymap;
use view::document::Mode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BufferPickerAction(PickerAction);

impl<'de> Deserialize<'de> for BufferPickerAction {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::IntoDeserializer;
        let action = String::deserialize(deserializer)?;
        let action = match action.as_str() {
            "close_buffer" => PickerAction::Item(PickerItemAction::CloseBuffer),
            action => PickerAction::deserialize(action.into_deserializer())?,
        };
        Ok(Self(action))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct QuicklistPickerAction(PickerAction);

impl<'de> Deserialize<'de> for QuicklistPickerAction {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::IntoDeserializer;
        let action = String::deserialize(deserializer)?;
        let action = match action.as_str() {
            "remove_entry" => PickerAction::Item(PickerItemAction::RemoveQuicklistEntry),
            action => PickerAction::deserialize(action.into_deserializer())?,
        };
        Ok(Self(action))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GitPickerAction(PickerAction);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StashPickerAction(PickerAction);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BranchPickerAction(PickerAction);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WorktreePickerAction(PickerAction);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HistoryPickerAction(PickerAction);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileExplorerAction(PickerAction);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SidebarBinding(SidebarAction);

impl<'de> Deserialize<'de> for SidebarBinding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::IntoDeserializer;
        let action = String::deserialize(deserializer)?;
        let directory =
            |action| SidebarAction::Picker(PickerAction::Item(PickerItemAction::Directory(action)));
        Ok(Self(match action.as_str() {
            "filter" => SidebarAction::Filter,
            "focus_editor" => SidebarAction::FocusEditor,
            "hide" => SidebarAction::Hide,
            "next_view" => SidebarAction::NextView,
            "previous_view" => SidebarAction::PreviousView,
            "resize" => SidebarAction::Resize,
            "fold_open" => directory(DirectoryAction::Open),
            "fold_close" => directory(DirectoryAction::Close),
            "fold_toggle" => directory(DirectoryAction::Toggle),
            "fold_all" => directory(DirectoryAction::CloseAll),
            action => SidebarAction::Picker(
                FileExplorerAction::deserialize(action.into_deserializer())?.0,
            ),
        }))
    }
}

macro_rules! picker_actions {
    ($schema:ident, {$($name:literal => $action:ident),* $(,)?}) => {
        impl<'de> Deserialize<'de> for $schema {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                use serde::de::IntoDeserializer;
                let action = String::deserialize(deserializer)?;
                Ok(Self(match action.as_str() {
                    $($name => PickerAction::Item(PickerItemAction::$action),)*
                    action => PickerAction::deserialize(action.into_deserializer())?,
                }))
            }
        }
    };
}
picker_actions!(GitPickerAction, { "stage" => Stage, "unstage" => Unstage, "stash" => Stash, "actions" => Actions, "stashes" => Stashes });
picker_actions!(BranchPickerAction, {"create_branch" => CreateBranch, "delete_branch" => DeleteBranch});
picker_actions!(WorktreePickerAction, {"create_worktree" => CreateWorktree, "remove_worktree" => RemoveWorktree, "lock_worktree" => LockWorktree, "unlock_worktree" => UnlockWorktree});
picker_actions!(HistoryPickerAction, {"actions" => Actions, "back" => HistoryBack});
picker_actions!(FileExplorerAction, { "create_path" => CreatePath, "move_path" => MovePath, "copy_path" => CopyPath, "delete_path" => DeletePath, "yank_path" => YankPath });
picker_actions!(StashPickerAction, { "apply_stash" => ApplyStash, "apply_stash_with_index" => ApplyStashWithIndex, "actions" => Actions });

/// User-facing `[keys]` table keeps editor and component schemas separate.
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct Keys {
    normal: Option<keymap::KeyTrieNode>,
    insert: Option<keymap::KeyTrieNode>,
    select: Option<keymap::KeyTrieNode>,
    prompt: Keymap<PromptAction>,
    picker: Keymap<PickerAction>,
    buffer_picker: Keymap<BufferPickerAction>,
    quicklist_picker: Keymap<QuicklistPickerAction>,
    git_picker: Keymap<GitPickerAction>,
    branch_picker: Keymap<BranchPickerAction>,
    worktree_picker: Keymap<WorktreePickerAction>,
    stash_picker: Keymap<StashPickerAction>,
    history_picker: Keymap<HistoryPickerAction>,
    file_explorer: Keymap<FileExplorerAction>,
    sidebar: Keymap<SidebarBinding>,
    sidebar_filter: Keymap<SidebarBinding>,
    menu: Keymap<MenuAction>,
    popup: Keymap<PopupAction>,
    hover: Keymap<PageAction>,
    signature_help: Keymap<PageAction>,
    blame: Keymap<BlameAction>,
    diff: Keymap<DiffAction>,
}

impl Keys {
    pub(super) fn validate_commands(
        &self,
        custom: &editor_config::CustomCommands,
    ) -> Result<(), toml::de::Error> {
        use crate::commands::{MappableCommand, TYPABLE_COMMAND_MAP};
        use serde::de::Error;

        fn validate(
            command: &MappableCommand,
            custom: &editor_config::CustomCommands,
        ) -> Result<(), toml::de::Error> {
            if let MappableCommand::Typable { name, .. } = command {
                let builtin = name.strip_prefix(editor_config::CustomCommand::ESCAPE);
                // Config can load before plugin discovery, so validate the name's shape here.
                if !(builtin.is_none()
                    && (custom.get(name).is_some() || plugins::is_command_name(name)))
                    && !TYPABLE_COMMAND_MAP.contains_key(builtin.unwrap_or(name))
                {
                    return Err(toml::de::Error::custom(format!(
                        "No TypableCommand named ':{name}'"
                    )));
                }
            }
            Ok(())
        }

        fn visit(
            node: &keymap::KeyTrieNode,
            custom: &editor_config::CustomCommands,
        ) -> Result<(), toml::de::Error> {
            for binding in node.values() {
                match binding {
                    KeyTrie::Action(command) => validate(command, custom)?,
                    KeyTrie::Sequence(_, commands) => {
                        for command in commands {
                            validate(command, custom)?;
                        }
                    }
                    KeyTrie::Node(node) => visit(node, custom)?,
                    KeyTrie::Unbound => {}
                }
            }
            Ok(())
        }

        for node in [&self.normal, &self.insert, &self.select]
            .into_iter()
            .flatten()
        {
            visit(node, custom)?;
        }
        Ok(())
    }

    fn apply(self, editor: &mut HashMap<Mode, KeyTrie>, components: &mut ComponentKeymaps) {
        for (mode, keys) in [
            (Mode::Normal, self.normal),
            (Mode::Insert, self.insert),
            (Mode::Select, self.select),
        ] {
            if let Some(keys) = keys {
                editor
                    .get_mut(&mode)
                    .unwrap()
                    .node_mut()
                    .unwrap()
                    .merge(keys);
            }
        }
        components.prompt.merge(self.prompt);
        components.picker.merge(self.picker);
        components.menu.merge(self.menu);
        components.popup.merge(self.popup);
        components.hover.merge(self.hover);
        components.signature_help.merge(self.signature_help);
        components.blame.merge(self.blame);
        components.diff.merge(self.diff);

        // Strip the context-specific deserialization wrappers when merging.
        macro_rules! merge_overrides {
            ($field:ident) => {
                components
                    .$field
                    .merge(self.$field.map_actions(|action| action.0))
            };
        }
        merge_overrides!(buffer_picker);
        merge_overrides!(quicklist_picker);
        merge_overrides!(git_picker);
        merge_overrides!(branch_picker);
        merge_overrides!(worktree_picker);
        merge_overrides!(stash_picker);
        merge_overrides!(history_picker);
        merge_overrides!(file_explorer);
        merge_overrides!(sidebar);
        merge_overrides!(sidebar_filter);
    }
}

pub(super) fn resolve_keymaps(
    configured: impl IntoIterator<Item = Keys>,
) -> (HashMap<Mode, KeyTrie>, ComponentKeymaps) {
    let mut editor = keymap::default();
    let components = ComponentKeymaps::with_overrides(|maps| {
        for keys in configured {
            keys.apply(&mut editor, maps);
        }
    });
    (editor, components)
}
