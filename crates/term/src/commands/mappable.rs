//! Command representation, parsing, and execution for terminal keybindings.

use std::fmt;

use ::command_line;
use anyhow::{anyhow, ensure};
use serde::de::{self, Deserialize, Deserializer};
use ui_core::input::{self, KeyEvent};

use super::{catalog::TYPABLE_COMMAND_MAP, command_line::execute_keybinding, context::Context};
use crate::compositor;

/// MappableCommands are commands that can be bound to keys, executable in
/// normal, insert or select mode.
///
/// There are three kinds:
///
/// * Static: commands usually bound to keys and used for editing, movement,
///   etc., for example `move_char_left`.
/// * Typable: commands executable from command mode, prefixed with a `:`,
///   for example `:write!`.
/// * Macro: a sequence of keys to execute, for example `@miw`.
#[derive(Clone)]
pub enum MappableCommand {
    Typable {
        name: String,
        args: String,
        doc: String,
    },
    Static {
        name: &'static str,
        fun: fn(cx: &mut Context),
        doc: &'static str,
        preserves_completion: bool,
    },
    Macro {
        name: String,
        keys: Vec<KeyEvent>,
        doc: String,
    },
}

impl MappableCommand {
    /// Resolve typable keybindings against the configured command table later.
    pub(crate) fn from_keybinding(input: &str) -> anyhow::Result<Self> {
        let Some(suffix) = input.strip_prefix(':') else {
            return input.parse();
        };
        let (name, args, _) = command_line::split(suffix);
        ensure!(!name.is_empty(), "Expected typable command name");
        let builtin = name
            .strip_prefix(editor_config::CustomCommand::ESCAPE)
            .unwrap_or(name);
        let doc = TYPABLE_COMMAND_MAP
            .get(builtin)
            .filter(|_| args.is_empty())
            .map_or_else(|| input.to_owned(), |command| command.doc.to_owned());
        Ok(Self::Typable {
            name: name.to_owned(),
            args: args.to_owned(),
            doc,
        })
    }

    pub fn execute(&self, cx: &mut Context) {
        self.execute_in_sequence(cx, &mut Default::default());
    }

    pub(crate) fn execute_in_sequence(
        &self,
        cx: &mut Context,
        remaining: &mut std::vec::IntoIter<Self>,
    ) {
        self.execute_inner(cx, remaining);
        if cx.editor.mode() == view::document::Mode::Insert && !self.preserves_completion() {
            cx.editor.cancel_completions();
        }
        cx.flush_completion_updates();
    }

    pub(crate) fn preserves_completion(&self) -> bool {
        matches!(
            self,
            Self::Static {
                preserves_completion: true,
                ..
            }
        )
    }

    fn execute_inner(&self, cx: &mut Context, remaining: &mut std::vec::IntoIter<Self>) {
        match &self {
            Self::Typable { name, args, doc: _ } => {
                match execute_keybinding(cx, name, args, remaining) {
                    Ok(callbacks) => cx.callback.extend(callbacks),
                    Err(error) => cx.editor.set_error(|| error.to_string()),
                }
            }
            Self::Static { fun, .. } => (fun)(cx),
            Self::Macro { keys, .. } => {
                // Protect against recursive macros.
                if cx.interaction.macro_replaying.contains(&'@') {
                    cx.editor.set_error(|| {
                        "Cannot execute macro because the [@] register is already playing a macro"
                    });
                    return;
                }
                cx.interaction.macro_replaying.push('@');
                let keys = keys.clone();
                cx.callback.push(Box::new(move |compositor, cx| {
                    for key in keys.into_iter() {
                        compositor.handle_event(&compositor::Event::Key(key), cx);
                    }
                    cx.interaction.macro_replaying.pop();
                }));
            }
        }
    }

    pub fn name(&self) -> &str {
        match &self {
            Self::Typable { name, .. } => name,
            Self::Static { name, .. } => name,
            Self::Macro { name, .. } => name,
        }
    }

    /// Override the keybinding description without changing its command identity.
    pub fn with_label(mut self, label: String) -> anyhow::Result<Self> {
        if !label.is_empty() {
            match &mut self {
                Self::Typable { doc, .. } | Self::Macro { doc, .. } => *doc = label,
                Self::Static { .. } => {
                    return Err(anyhow!(
                        "custom labels are only available for typable commands and macros"
                    ));
                }
            }
        }
        Ok(self)
    }

    pub fn doc(&self) -> &str {
        match &self {
            Self::Typable { doc, .. } => doc,
            Self::Static { doc, .. } => doc,
            Self::Macro { doc, .. } => doc,
        }
    }
}

impl fmt::Debug for MappableCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MappableCommand::Static { name, .. } => {
                f.debug_tuple("MappableCommand").field(name).finish()
            }
            MappableCommand::Typable { name, args, .. } => f
                .debug_tuple("MappableCommand")
                .field(name)
                .field(args)
                .finish(),
            MappableCommand::Macro { name, keys, .. } => f
                .debug_tuple("MappableCommand")
                .field(name)
                .field(keys)
                .finish(),
        }
    }
}

impl fmt::Display for MappableCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl std::str::FromStr for MappableCommand {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(suffix) = s.strip_prefix(':') {
            let (name, args, _) = command_line::split(suffix);
            ensure!(!name.is_empty(), "Expected typable command name");
            TYPABLE_COMMAND_MAP
                .get(name)
                .map(|cmd| {
                    let doc = if args.is_empty() {
                        cmd.doc.to_string()
                    } else {
                        format!(":{} {:?}", cmd.name, args)
                    };
                    MappableCommand::Typable {
                        name: cmd.name.to_owned(),
                        doc,
                        args: args.to_string(),
                    }
                })
                .ok_or_else(|| anyhow!("No TypableCommand named '{}'", s))
        } else if let Some(suffix) = s.strip_prefix('@') {
            input::parse_macro(suffix).map(|keys| Self::Macro {
                name: s.to_string(),
                keys,
                doc: s.to_string(),
            })
        } else {
            MappableCommand::STATIC_COMMAND_LIST
                .iter()
                .find(|cmd| cmd.name() == s)
                .cloned()
                .or_else(|| Self::static_command_alias(s))
                .ok_or_else(|| anyhow!("No command named '{}'", s))
        }
    }
}

impl<'de> Deserialize<'de> for MappableCommand {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(de::Error::custom)
    }
}

impl PartialEq for MappableCommand {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                MappableCommand::Typable {
                    name: first_name,
                    args: first_args,
                    ..
                },
                MappableCommand::Typable {
                    name: second_name,
                    args: second_args,
                    ..
                },
            ) => first_name == second_name && first_args == second_args,
            (
                MappableCommand::Static {
                    name: first_name, ..
                },
                MappableCommand::Static {
                    name: second_name, ..
                },
            ) => first_name == second_name,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MappableCommand;
    use std::collections::HashSet;

    #[test]
    fn static_command_names_are_unique_and_parse() {
        let mut names = HashSet::new();
        for command in MappableCommand::STATIC_COMMAND_LIST {
            assert!(
                names.insert(command.name()),
                "Duplicate command name: {}",
                command.name()
            );
            assert_eq!(command.name().parse::<MappableCommand>().unwrap(), *command);
        }
    }

    #[test]
    fn renamed_commands_require_canonical_names() {
        for name in [
            "git_history",
            "goto_prev_diag",
            "goto_prev_diagnostic",
            "rsearch",
            "join_selections",
            "dap_next",
        ] {
            assert!(name.parse::<MappableCommand>().is_err(), "{name}");
        }
        for name in [
            ":git-history",
            ":diff head",
            ":file-history",
            ":snippets-open",
            ":debug-eval value",
            ":hsplit",
        ] {
            assert!(name.parse::<MappableCommand>().is_err(), "{name}");
        }
        for name in [
            "vcs_history_picker",
            "goto_previous_diagnostic",
            "search_backward",
            "join_lines",
            "debug_step_over",
            ":vcs-diff head",
            ":snippet-open",
            ":debug-evaluate value",
            ":split-down",
        ] {
            assert!(name.parse::<MappableCommand>().is_ok(), "{name}");
        }
    }

    #[test]
    fn conventional_shorthands_preserve_arguments() {
        for (short, full) in [
            (":q", ":quit"),
            (":w notes.txt", ":write notes.txt"),
            (":cd src", ":change-current-working-directory src"),
            (":pwd", ":show-current-working-directory"),
            (":sp notes.txt", ":split-down notes.txt"),
            (":vs notes.txt", ":split-right notes.txt"),
        ] {
            assert_eq!(
                short.parse::<MappableCommand>().unwrap(),
                full.parse::<MappableCommand>().unwrap()
            );
        }
    }

    #[test]
    fn legacy_split_names_resolve_to_directional_commands() {
        for (old, new) in [
            ("split_horizontal", "split_down"),
            ("split_vertical", "split_right"),
            ("split_horizontal_new", "split_down_new"),
            ("split_vertical_new", "split_right_new"),
            ("goto_file_in_horizontal_split", "goto_file_in_split_down"),
            ("goto_file_in_vertical_split", "goto_file_in_split_right"),
            (":split-horizontal notes.txt", ":split-down notes.txt"),
            (":split-vertical notes.txt", ":split-right notes.txt"),
            (":split-horizontal-new", ":split-down-new"),
            (":split-vertical-new", ":split-right-new"),
        ] {
            assert_eq!(
                old.parse::<MappableCommand>().unwrap(),
                new.parse::<MappableCommand>().unwrap(),
                "{old}"
            );
        }
    }

    #[test]
    fn canonical_names_follow_direction_and_subsystem_conventions() {
        for command in MappableCommand::STATIC_COMMAND_LIST {
            let name = command.name();
            assert!(!name.split('_').any(|part| part == "prev"), "{name}");
            assert!(!name.starts_with("dap_"), "{name}");
            if name.contains("snippet") || name.contains("tabstop") {
                assert!(name.starts_with("snippet_"), "{name}");
            }
        }
    }
}
