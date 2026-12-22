//! Validate the commands and hooks a component registers during setup.

use std::{collections::BTreeMap, sync::Arc};

use anyhow::{ensure, Result};

use crate::{runtime::catalog_bindings as bindings, valid_identifier, Command, Hook, PluginEvent};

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
            completion: match argument.completion {
                bindings::Completion::None => ArgumentCompletion::None,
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
            rules: Default::default(),
            description: spec.description,
            required: spec.required.into_iter().map(Into::into).collect(),
            optional: spec.optional.into_iter().map(Into::into).collect(),
            flags: spec.flags,
        };
        let bytes = validate_command(&spec.name, &command)?;
        self.check_entry(&spec.name, bytes)?;
        self.commands.insert(spec.name, Arc::new(command));
        Ok(())
    }

    pub fn configure(&mut self, name: &str, rules: bindings::CommandRules) -> Result<()> {
        let cmd = self
            .commands
            .get_mut(name)
            .ok_or_else(|| anyhow::anyhow!("unknown command '{name}'"))?;
        let cmd = Arc::make_mut(cmd);
        let args: Vec<_> = cmd
            .required
            .iter()
            .chain(&cmd.optional)
            .map(|a| &a.name)
            .collect();
        ensure!(
            !rules.no_args || args.is_empty(),
            "no_args conflicts with positional arguments"
        );
        ensure!(
            rules.aliases.len() <= 16
                && rules.integers.len() <= args.len()
                && rules.choices.len() <= args.len(),
            "too many command rules"
        );
        ensure!(
            rules.action.is_none() || cmd.required.is_empty(),
            "code actions cannot require positional arguments"
        );
        ensure!(
            !rules.confirm || rules.prompt.is_some(),
            "missing confirmation question"
        );
        ensure!(
            rules.prompt.is_none() || rules.confirm || cmd.optional.len() == 1,
            "a prompt needs one optional argument"
        );
        for alias in &rules.aliases {
            validate_name(alias)?;
        }
        for arg in &rules.integers {
            ensure!(args.contains(&arg), "unknown integer argument '{arg}'");
        }
        for (arg, choices) in &rules.choices {
            ensure!(
                args.contains(&arg)
                    && !choices.is_empty()
                    && choices.len() <= 256
                    && choices
                        .iter()
                        .all(|s| !s.is_empty() && !s.contains(char::is_control)),
                "invalid choices for '{arg}'"
            );
        }
        for value in rules
            .aliases
            .iter()
            .chain(&rules.language)
            .chain(&rules.action)
            .chain(&rules.prompt)
            .chain(&rules.filename)
            .chain(&rules.key)
            .chain(&rules.integers)
            .chain(
                rules
                    .choices
                    .iter()
                    .flat_map(|(arg, v)| std::iter::once(arg).chain(v)),
            )
        {
            ensure!(
                !value.is_empty() && !value.contains(char::is_control),
                "empty or invalid command rule"
            );
            self.bytes += value.len();
        }
        ensure!(
            self.bytes <= MAX_REGISTRATION_BYTES,
            "plugin registrations exceed their byte limit"
        );
        if let Some(pattern) = &rules.filename {
            globset::Glob::new(pattern)?;
        }
        cmd.rules = crate::CommandRules {
            completers: Default::default(),
            no_args: rules.no_args,
            action: rules.action,
            prompt: rules.prompt,
            confirm: rules.confirm,
            aliases: rules.aliases,
            language: rules.language,
            filename: rules.filename,
            selection: rules.selection,
            key: rules.key,
            integers: rules.integers,
            choices: rules.choices.into_iter().collect(),
        };
        Ok(())
    }

    pub fn completer(&mut self, name: &str, arg: String, provider: String) -> Result<()> {
        validate_name(&provider)?;
        let command = self
            .commands
            .get_mut(name)
            .ok_or_else(|| anyhow::anyhow!("unknown command '{name}'"))?;
        let command = Arc::make_mut(command);
        ensure!(
            command
                .required
                .iter()
                .chain(&command.optional)
                .any(|param| param.name == arg),
            "unknown argument '{arg}'"
        );
        ensure!(
            !command.rules.choices.contains_key(&arg)
                && !command.rules.completers.contains_key(&arg),
            "duplicate completion for '{arg}'"
        );
        self.bytes += arg.len() + provider.len();
        ensure!(
            self.bytes <= MAX_REGISTRATION_BYTES,
            "plugin registrations exceed their byte limit"
        );
        command.rules.completers.insert(arg, provider);
        Ok(())
    }

    pub fn register_hook(&mut self, spec: bindings::Hook) -> Result<()> {
        let hook = Hook {
            language: spec.language,
            events: spec
                .events
                .into_iter()
                .map(|event| match event {
                    bindings::Event::DocumentOpen => PluginEvent::DocumentOpen,
                    bindings::Event::PostSave => PluginEvent::PostSave,
                    bindings::Event::WorkspaceOpen => PluginEvent::WorkspaceOpen,
                })
                .collect(),
        };
        self.subscribe(spec.name, hook)
    }

    pub fn subscribe(&mut self, name: String, hook: Hook) -> Result<()> {
        validate_hook(&name, &hook)?;
        self.check_entry(&name, hook.language.as_ref().map_or(0, String::len))?;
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
    let mut names = std::collections::HashSet::new();
    for parameter in command
        .required
        .iter()
        .chain(&command.optional)
        .map(|arg| &arg.name)
        .chain(&command.flags)
    {
        let parameter = parameter.strip_suffix('=').unwrap_or(parameter);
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
