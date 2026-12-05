//! Discover local packages and run their commands without borrowing editor state.

mod lua;
mod manifest;
#[cfg(test)]
mod tests;

use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{ensure, Context as _, Result};

use lua::Runtime;

pub const MAX_SELECTIONS: usize = 1_024;
pub const MAX_TEXT_BYTES: usize = 256 * 1024;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub description: String,
    #[serde(default)]
    pub selections: bool,
}

/// Metadata can be shared with a prompt without retaining any Lua state.
pub type Commands = Arc<BTreeMap<String, Command>>;

#[derive(Default)]
pub struct Plugins {
    commands: Commands,
    packages: BTreeMap<String, Package>,
}

struct Package {
    entrypoint: PathBuf,
    runtime: Option<Runtime>,
}

pub struct CommandInput<'a> {
    pub args: &'a [Cow<'a, str>],
    pub selections: Option<&'a [String]>,
}

#[derive(Default)]
pub struct CommandOutput {
    pub status: Option<String>,
    pub replace_selections: Option<Vec<String>>,
}

/// Names can be validated before the application's plugin catalog is available.
pub fn is_command_name(name: &str) -> bool {
    name.split_once('.')
        .is_some_and(|(package, command)| valid_identifier(package) && valid_identifier(command))
}

fn valid_identifier(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

impl Plugins {
    /// Discover every package independently. Startup can use valid packages even with broken
    /// neighbors, while explicit reload can keep the live catalog if there are any errors.
    pub fn discover(root: &Path) -> Result<(Self, Vec<anyhow::Error>)> {
        let (discovered, errors) = manifest::discover(root)?;
        let mut commands = BTreeMap::new();
        let mut packages = BTreeMap::new();
        for plugin in discovered {
            let id = plugin.id;
            commands.extend(
                plugin
                    .commands
                    .into_iter()
                    .map(|(name, command)| (format!("{id}.{name}"), command)),
            );
            packages.insert(
                id,
                Package {
                    entrypoint: plugin.entrypoint,
                    runtime: None,
                },
            );
        }
        Ok((
            Self {
                commands: Arc::new(commands),
                packages,
            },
            errors,
        ))
    }

    pub fn commands(&self) -> &Commands {
        &self.commands
    }

    pub fn invoke(&mut self, name: &str, input: CommandInput<'_>) -> Result<CommandOutput> {
        let command = self.commands.get(name).context("unknown plugin command")?;
        ensure!(
            command.selections == input.selections.is_some(),
            "plugin command received the wrong selection context"
        );
        let (package, handler) = name.split_once('.').unwrap();
        let package = self.packages.get_mut(package).unwrap();
        if package.runtime.is_none() {
            package.runtime = Some(Runtime::load(&package.entrypoint)?);
        }
        package.runtime.as_ref().unwrap().invoke(handler, input)
    }
}

fn read_text(path: &Path, max_bytes: u64) -> Result<String> {
    let mut source = Vec::new();
    File::open(path)?
        .take(max_bytes + 1)
        .read_to_end(&mut source)?;
    ensure!(
        source.len() as u64 <= max_bytes,
        "file exceeds {max_bytes} bytes"
    );
    Ok(String::from_utf8(source)?)
}
