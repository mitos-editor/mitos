//! Record commands and subscriptions at setup so discovery can run without Wasm.

use std::{collections::BTreeMap, fmt::Write as _, path::Path, sync::Arc};

use anyhow::{ensure, Context as _, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::{
    read_bounded,
    runtime::{catalog_bindings as bindings, check_api_version},
    valid_identifier, CharMotion, Command, Hook, Motion, PluginEvent, API_VERSION,
};

pub(super) const FILE_NAME: &str = "registrations.toml";
const MAX_CATALOG_BYTES: u64 = 64 * 1024;
const MAX_REGISTRATIONS: usize = 256;

/// Unqualified names as registered by the component. The editor adds the package ID.
#[derive(Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Registrations {
    #[serde(default)]
    pub commands: BTreeMap<String, Arc<Command>>,
    #[serde(default)]
    pub hooks: BTreeMap<String, Arc<Hook>>,
}

/// The saved registration metadata paired with the component's SHA-256 digest.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalog {
    // The host API that validated this component at install time. Older installs
    // have no version and are checked when the component first loads.
    api_version: Option<String>,
    pub digest: String,
    pub registrations: Registrations,
}

/// Validate registrations as setup collects them under a shared size limit.
#[derive(Default)]
pub(super) struct Registration {
    registrations: Registrations,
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

impl Registration {
    pub fn register(&mut self, spec: bindings::Command) -> Result<()> {
        self.insert_command(
            spec.name,
            Command {
                description: spec.description,
                required: spec.required.into_iter().map(Into::into).collect(),
                optional: spec.optional.into_iter().map(Into::into).collect(),
                flags: spec.flags,
                motion: None,
            },
        )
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
                motion: Some(Motion { multi_selection }),
            },
        )
    }

    fn insert_command(&mut self, name: String, command: Command) -> Result<()> {
        validate_command(&name, &command)?;
        self.check_entry(&name, &command)?;
        self.registrations.commands.insert(name, Arc::new(command));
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
        validate_hook(&spec.name, &hook)?;
        self.check_entry(&spec.name, &hook)?;
        self.registrations.hooks.insert(spec.name, Arc::new(hook));
        Ok(())
    }

    fn check_entry(&mut self, name: &str, entry: &impl Serialize) -> Result<()> {
        ensure!(
            self.registrations.commands.len() + self.registrations.hooks.len() < MAX_REGISTRATIONS,
            "too many plugin registrations"
        );
        ensure!(
            !self.registrations.commands.contains_key(name)
                && !self.registrations.hooks.contains_key(name),
            "duplicate plugin registration '{name}'"
        );
        let bytes = toml::to_string(&BTreeMap::from([(name, entry)]))?.len();
        ensure!(
            (self.bytes + bytes) as u64 <= MAX_CATALOG_BYTES,
            "plugin registration catalog exceeds {MAX_CATALOG_BYTES} bytes"
        );
        self.bytes += bytes;
        Ok(())
    }

    pub fn finish(self) -> Result<Registrations> {
        self.registrations.validate()?;
        Ok(self.registrations)
    }
}

impl Catalog {
    pub fn new(bytes: &[u8], registrations: Registrations) -> Result<Self> {
        let catalog = Self {
            api_version: Some(API_VERSION.to_owned()),
            digest: digest(bytes),
            registrations,
        };
        catalog.encode()?;
        Ok(catalog)
    }

    pub fn read(directory: &Path) -> Result<Self> {
        let bytes = read_bounded(&directory.join(FILE_NAME), MAX_CATALOG_BYTES)
            .context("install the plugin to generate its command catalog")?;
        let catalog: Self = toml::from_str(std::str::from_utf8(&bytes)?)?;
        if let Some(version) = &catalog.api_version {
            check_api_version(version)?;
        }
        ensure!(
            catalog.digest.len() == 64
                && catalog.digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "invalid plugin component digest"
        );
        catalog.registrations.validate()?;
        Ok(catalog)
    }

    pub fn encode(&self) -> Result<String> {
        let source = toml::to_string(self)?;
        ensure!(
            source.len() as u64 <= MAX_CATALOG_BYTES,
            "plugin registration catalog exceeds {MAX_CATALOG_BYTES} bytes"
        );
        Ok(source)
    }
}

pub(super) fn digest(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(hex, "{byte:02x}").expect("writing to a String is infallible");
    }
    hex
}

impl Registrations {
    fn validate(&self) -> Result<()> {
        let count = self.commands.len() + self.hooks.len();
        ensure!(
            count > 0,
            "expected at least one command or hook from plugin.wasm"
        );
        ensure!(count <= MAX_REGISTRATIONS, "too many plugin registrations");
        for (name, command) in &self.commands {
            validate_command(name, command)?;
        }
        for (name, hook) in &self.hooks {
            ensure!(
                !self.commands.contains_key(name),
                "duplicate plugin registration '{name}'"
            );
            validate_hook(name, hook)?;
        }
        Ok(())
    }
}

fn validate_command(name: &str, command: &Command) -> Result<()> {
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
    ensure!(
        command.motion.is_none()
            || (command.required.is_empty()
                && command.optional.is_empty()
                && command.flags.is_empty()),
        "motion '{name}' cannot take parameters"
    );
    let mut names = std::collections::HashSet::new();
    for parameter in command
        .required
        .iter()
        .chain(&command.optional)
        .map(|arg| &arg.name)
        .chain(&command.flags)
    {
        ensure!(
            valid_identifier(parameter) && names.insert(parameter),
            "invalid or duplicate parameter '{parameter}' for '{name}'"
        );
    }
    Ok(())
}

fn validate_hook(name: &str, hook: &Hook) -> Result<()> {
    validate_name(name)?;
    if let Some(language) = &hook.language {
        ensure!(
            !language.trim().is_empty() && !hook.events.contains(&PluginEvent::WorkspaceOpen),
            "invalid language filter for '{name}'"
        );
    }
    ensure!(
        !hook.events.is_empty(),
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
