use std::{collections::BTreeMap, fmt::Write as _, path::Path, sync::Arc};

use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::{
    read_bounded, runtime::catalog_bindings as bindings, valid_identifier, Command, Hook,
    PluginEvent, PluginFilter,
};

pub(super) const FILE_NAME: &str = "registrations.toml";
const MAX_CATALOG_BYTES: u64 = 64 * 1024;
const MAX_REGISTRATIONS: usize = 256;

#[derive(Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Registrations {
    #[serde(default)]
    pub commands: BTreeMap<String, Arc<Command>>,
    #[serde(default)]
    pub hooks: BTreeMap<String, Arc<Hook>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalog {
    pub digest: String,
    pub registrations: Registrations,
}

#[derive(Default)]
pub(super) struct Registration {
    registrations: Registrations,
    bytes: usize,
}

impl From<bindings::Filter> for PluginFilter {
    fn from(filter: bindings::Filter) -> Self {
        Self {
            language: filter.language,
            file_suffix: filter.file_suffix,
        }
    }
}

impl Registration {
    pub fn register(&mut self, spec: bindings::Command) -> Result<()> {
        self.insert_command(
            spec.name,
            Command {
                description: spec.description,
                when: spec.when.map(Into::into),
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
            events: spec
                .events
                .into_iter()
                .map(|event| match event {
                    bindings::Event::DocumentOpen => PluginEvent::DocumentOpen,
                    bindings::Event::PostSave => PluginEvent::PostSave,
                    bindings::Event::WorkspaceOpen => PluginEvent::WorkspaceOpen,
                })
                .collect(),
            when: spec.when.map(Into::into),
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
            digest: digest(bytes),
            registrations,
        };
        catalog.encode()?;
        Ok(catalog)
    }

    pub fn read(directory: &Path) -> Result<Self> {
        let bytes = read_bounded(&directory.join(FILE_NAME), MAX_CATALOG_BYTES)?;
        let catalog: Self = toml::from_str(std::str::from_utf8(&bytes)?)?;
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
    validate_filter(name, command.when.as_ref())?;
    ensure!(
        !command.description.trim().is_empty(),
        "missing description for '{name}'"
    );
    Ok(())
}

fn validate_hook(name: &str, hook: &Hook) -> Result<()> {
    validate_filter(name, hook.when.as_ref())?;
    ensure!(
        hook.when.is_none() || !hook.events.contains(&PluginEvent::WorkspaceOpen),
        "'{name}' cannot use a buffer filter for workspace-open"
    );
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

fn validate_filter(name: &str, filter: Option<&PluginFilter>) -> Result<()> {
    ensure!(
        valid_identifier(name),
        "invalid plugin registration name '{name}'"
    );
    if let Some(filter) = filter {
        ensure!(
            filter
                .language
                .as_deref()
                .is_none_or(|value| !value.is_empty())
                && filter
                    .file_suffix
                    .as_deref()
                    .is_none_or(|value| !value.is_empty()),
            "'{name}' has an empty filter value"
        );
    }
    Ok(())
}
