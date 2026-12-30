//! Validate the commands and hooks a component registers during setup.

use std::{collections::BTreeMap, sync::Arc};

use anyhow::{ensure, Result};

use crate::{
    runtime::catalog_bindings as bindings, valid_identifier, CharMotion, Command, Hook, Motion,
    PluginEvent,
};

const MAX_REGISTRATION_BYTES: usize = 64 * 1024;
const MAX_REGISTRATIONS: usize = 256;

/// Unqualified names as registered by the component. The editor adds the package ID.
#[derive(Default)]
pub(super) struct Registrations {
    pub providers: BTreeMap<u32, crate::Provider>,
    pub commands: BTreeMap<String, Arc<Command>>,
    pub hooks: BTreeMap<String, Arc<Hook>>,
    bytes: usize,
}

impl From<bindings::Argument> for crate::Argument {
    fn from(argument: bindings::Argument) -> Self {
        use crate::ArgumentCompletion;
        Self {
            name: argument.name,
            integer: argument.integer,
            completion: match argument.completion {
                bindings::Completion::None => ArgumentCompletion::None,
                bindings::Completion::Choices(values) => ArgumentCompletion::Choices(values),
                bindings::Completion::Custom(name) => ArgumentCompletion::Custom(name),
                bindings::Completion::File => ArgumentCompletion::File,
                bindings::Completion::Directory => ArgumentCompletion::Directory,
                bindings::Completion::Buffer => ArgumentCompletion::Buffer,
            },
        }
    }
}

impl Registrations {
    pub fn provider(
        &mut self,
        slot: u32,
        language: String,
        kind: crate::ProviderKind,
    ) -> Result<()> {
        ensure!(
            !self.providers.contains_key(&slot)
                && !language.trim().is_empty()
                && !language.contains(char::is_control),
            "duplicate or invalid language provider"
        );
        self.check_entry(&slot.to_string(), language.len())?;
        self.providers.insert(
            slot,
            crate::Provider {
                slot,
                language,
                kind,
            },
        );
        Ok(())
    }

    pub fn register(&mut self, spec: bindings::Command) -> Result<()> {
        let command = Command {
            motion: None,
            rules: crate::CommandRules {
                action: spec.action,
                prompt: spec.prompt,
                confirm: spec.confirm,
                language: spec.language,
                filename: spec.filename,
                inside: spec.inside,
                selection: spec.selection,
                key: spec.key,
                aliases: spec.aliases,
            },
            variadic: spec.variadic,
            description: spec.description,
            required: spec.required.into_iter().map(Into::into).collect(),
            optional: spec.optional.into_iter().map(Into::into).collect(),
            flags: spec
                .flags
                .into_iter()
                .map(|flag| (flag.name, flag.takes_value))
                .collect(),
        };
        self.insert_command(spec.name, command)
    }

    pub fn register_motion(&mut self, spec: bindings::Motion) -> Result<()> {
        let multi_selection = spec.multi_selection.map(|motion| match motion {
            bindings::CharMotion::Forward => CharMotion::Forward,
            bindings::CharMotion::Backward => CharMotion::Backward,
            bindings::CharMotion::ForwardTill => CharMotion::ForwardTill,
            bindings::CharMotion::BackwardTill => CharMotion::BackwardTill,
        });
        self.insert_command(
            spec.name,
            Command {
                description: spec.description,
                required: Vec::new(),
                optional: Vec::new(),
                flags: Vec::new(),
                variadic: false,
                rules: crate::CommandRules::default(),
                motion: Some(Motion { multi_selection }),
            },
        )
    }

    fn insert_command(&mut self, name: String, command: Command) -> Result<()> {
        let bytes = validate_command(&name, &command)?;
        self.check_entry(&name, bytes)?;
        self.commands.insert(name, Arc::new(command));
        Ok(())
    }

    pub fn register_hook(&mut self, spec: bindings::Hook) -> Result<()> {
        ensure!(
            spec.files.is_some() == spec.events.contains(&PluginEvent::FilesChanged),
            "files-changed requires a file pattern"
        );
        let files = spec
            .files
            .map(|pattern| -> Result<_> {
                ensure!(
                    spec.events.len() == 1 && !pattern.is_empty() && pattern.len() <= 256,
                    "invalid file subscription"
                );
                Ok(globset::GlobBuilder::new(&pattern)
                    .literal_separator(true)
                    .build()?
                    .compile_matcher())
            })
            .transpose()?;
        let hook = Hook {
            files,
            language: spec.language,
            events: spec.events,
        };
        self.subscribe(spec.name, hook)
    }

    pub fn subscribe(&mut self, name: String, hook: Hook) -> Result<()> {
        validate_hook(&name, &hook)?;
        self.check_entry(
            &name,
            hook.language.as_ref().map_or(0, String::len)
                + hook
                    .files
                    .as_ref()
                    .map_or(0, |matcher| matcher.glob().glob().len()),
        )?;
        self.hooks.insert(name, Arc::new(hook));
        Ok(())
    }

    fn check_entry(&mut self, name: &str, bytes: usize) -> Result<()> {
        ensure!(
            self.commands.len() + self.hooks.len() + self.providers.len() < MAX_REGISTRATIONS,
            "too many plugin registrations"
        );
        ensure!(
            !self.commands.contains_key(name) && !self.hooks.contains_key(name),
            "duplicate plugin registration '{name}'"
        );
        let total = self.bytes + name.len() + bytes;
        ensure!(
            total <= MAX_REGISTRATION_BYTES,
            "plugin registrations exceed {MAX_REGISTRATION_BYTES} bytes"
        );
        self.bytes = total;
        Ok(())
    }

    pub fn finish(self) -> Result<Self> {
        let mut aliases = std::collections::BTreeSet::new();
        for alias in self.commands.values().flat_map(|c| &c.rules.aliases) {
            ensure!(
                !self.commands.contains_key(alias)
                    && !self.hooks.contains_key(alias)
                    && aliases.insert(alias),
                "duplicate plugin alias '{alias}'"
            );
        }

        ensure!(
            !self.commands.is_empty() || !self.hooks.is_empty() || !self.providers.is_empty(),
            "expected at least one command, provider or hook from plugin.wasm"
        );
        Ok(self)
    }
}

/// Return the number of text bytes retained by this command, excluding its name.
fn validate_command(name: &str, command: &Command) -> Result<usize> {
    validate_name(name)?;
    ensure!(
        !command.description.trim().is_empty(),
        "missing description for '{name}'"
    );
    ensure!(
        command.required.len() + command.optional.len() + command.flags.len()
            <= crate::MAX_ARGUMENTS,
        "too many parameters for '{name}'"
    );
    let mut bytes = command.description.len();
    let rules = &command.rules;
    ensure!(rules.aliases.len() <= 16, "too many aliases");
    ensure!(
        rules.action.is_none() || command.required.is_empty(),
        "code actions cannot require positional arguments"
    );
    ensure!(
        !rules.confirm || rules.prompt.is_some(),
        "missing confirmation question"
    );
    ensure!(
        rules.prompt.is_none()
            || rules.confirm
            || (command.optional.len() == 1 && !command.variadic),
        "a prompt needs one optional argument"
    );
    for alias in &rules.aliases {
        validate_name(alias)?;
    }
    if let Some(pattern) = &rules.filename {
        globset::Glob::new(pattern)?;
    }
    for value in rules
        .aliases
        .iter()
        .chain(&rules.language)
        .chain(&rules.action)
        .chain(&rules.prompt)
        .chain(&rules.filename)
        .chain(&rules.inside)
        .chain(&rules.key)
    {
        ensure!(
            !value.is_empty() && !value.contains(char::is_control),
            "empty or invalid command rule"
        );
        bytes += value.len();
    }
    let mut names = std::collections::HashSet::new();
    for arg in command.required.iter().chain(&command.optional) {
        match &arg.completion {
            crate::ArgumentCompletion::Custom(id) => {
                validate_name(id)?;
                bytes += id.len();
            }
            crate::ArgumentCompletion::Choices(choices) => {
                ensure!(
                    !choices.is_empty() && choices.len() <= 256,
                    "invalid choices for '{}'",
                    arg.name
                );
                for choice in choices {
                    ensure!(
                        !choice.is_empty()
                            && !choice.contains(char::is_control)
                            && (!arg.integer || choice.parse::<i64>().is_ok()),
                        "invalid choice for '{}'",
                        arg.name
                    );
                    bytes += choice.len();
                }
            }
            _ => (),
        }
    }
    for parameter in command
        .required
        .iter()
        .chain(&command.optional)
        .map(|arg| &arg.name)
        .chain(command.flags.iter().map(|(name, _)| name))
    {
        ensure!(
            valid_identifier(parameter) && names.insert(parameter),
            "invalid or duplicate parameter '{parameter}' for '{name}'"
        );
        bytes += parameter.len();
    }
    Ok(bytes)
}

fn validate_hook(name: &str, hook: &Hook) -> Result<()> {
    validate_name(name)?;
    if let Some(language) = &hook.language {
        ensure!(
            !language.trim().is_empty()
                && !hook.events.iter().any(|e| matches!(
                    e,
                    PluginEvent::WorkspaceOpen
                        | PluginEvent::WorkspaceClose
                        | PluginEvent::ConfigChange
                        | PluginEvent::FilesChanged
                )),
            "invalid language filter for '{name}'"
        );
    }
    ensure!(
        (1..=12).contains(&hook.events.len()),
        "'{name}' must subscribe to an event"
    );
    ensure!(
        hook.events
            .iter()
            .enumerate()
            .all(|(index, event)| !hook.events[..index].contains(event)),
        "'{name}' subscribes to the same event twice"
    );
    Ok(())
}

fn validate_name(name: &str) -> Result<()> {
    ensure!(
        valid_identifier(name),
        "invalid plugin registration name '{name}'"
    );
    Ok(())
}
