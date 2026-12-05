//! Discover local packages and run their commands without borrowing editor state.

mod api_version;
mod manifest;
mod runtime;
#[cfg(test)]
mod tests;

use std::{
    collections::BTreeMap,
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use anyhow::{ensure, Context as _, Result};

pub use runtime::{Edge, Key, LineMotion, Outcome, ProcessOutput, Viewport};
use runtime::{Request, Runtime};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use wasmtime::Engine;

pub const MAX_SELECTIONS: usize = 1_024;
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
/// Top-level component custom section containing the UTF-8 WIT package version.
pub const COMPONENT_API_SECTION: &str = "mitos:api-version";
const MAX_SOURCE_BYTES: u64 = 1024 * 1024;
const MAX_ARGUMENTS: usize = 256;
const MAX_STATUS_BYTES: usize = 4 * 1024;
const MAX_IN_FLIGHT: usize = 2;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub description: String,
    #[serde(default)]
    pub selections: bool,
    pub process: Option<Process>,
    pub motion: Option<Motion>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Motion {
    pub multi_selection: Option<CharMotion>,
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CharMotion {
    Forward,
    Backward,
    ForwardTill,
    BackwardTill,
}

#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Process {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub file: String,
    pub line: usize,
    pub column: Option<usize>,
    pub message: String,
}

pub struct ToolReport {
    pub status: String,
    pub diagnostics: Vec<Finding>,
}

/// Metadata can be shared with a prompt without retaining a loaded component.
pub type Commands = Arc<BTreeMap<String, Command>>;

pub struct Plugins {
    commands: Commands,
    packages: BTreeMap<String, Arc<Package>>,
    runner: Arc<Runner>,
}

struct Package {
    entrypoint: PathBuf,
    schema: manifest::Schema,
    runtime: Mutex<Option<Runtime>>,
    available: Arc<Semaphore>,
}

struct Runner {
    engine: OnceLock<Result<Engine, String>>,
    available: Arc<Semaphore>,
}

pub struct CommandOutput {
    pub status: Option<String>,
    pub replace_selections: Option<Vec<String>>,
}

pub struct Invocation {
    catalog: Commands,
    package: Arc<Package>,
    runner: Arc<Runner>,
    input: Request,
    permits: Permits,
}

pub struct Completion<T = CommandOutput> {
    catalog: Commands,
    result: Result<T>,
    _permits: Permits,
}

struct Permits {
    _editor: OwnedSemaphorePermit,
    _package: OwnedSemaphorePermit,
}

impl Default for Plugins {
    fn default() -> Self {
        Self {
            commands: Default::default(),
            packages: Default::default(),
            runner: Arc::new(Runner {
                engine: OnceLock::new(),
                available: Arc::new(Semaphore::new(MAX_IN_FLIGHT)),
            }),
        }
    }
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
                Arc::new(Package {
                    entrypoint: plugin.entrypoint,
                    schema: plugin.schema,
                    runtime: Mutex::new(None),
                    available: Arc::new(Semaphore::new(1)),
                }),
            );
        }
        Ok((
            Self {
                commands: Arc::new(commands),
                packages,
                ..Self::default()
            },
            errors,
        ))
    }

    pub fn commands(&self) -> &Commands {
        &self.commands
    }

    /// Keep a single execution budget across reloads while invalidating old results.
    pub fn replace_with(&mut self, replacement: Self) {
        self.commands = replacement.commands;
        self.packages = replacement.packages;
    }

    pub fn prepare(
        &self,
        name: &str,
        args: Vec<String>,
        selections: Option<Vec<String>>,
    ) -> Result<Invocation> {
        let command = self.commands.get(name).context("unknown plugin command")?;
        ensure!(
            command.selections == selections.is_some(),
            "plugin command received the wrong selection context"
        );
        check_strings(&args, MAX_ARGUMENTS, "plugin arguments")?;
        if let Some(selections) = &selections {
            check_strings(selections, MAX_SELECTIONS, "plugin selections")?;
        }
        let (id, handler) = name.split_once('.').unwrap();
        let package = &self.packages[id];
        let package_permit = package
            .available
            .clone()
            .try_acquire_owned()
            .context("this plugin is busy")?;
        let editor_permit = self
            .runner
            .available
            .clone()
            .try_acquire_owned()
            .context("the plugin workers are busy")?;
        Ok(Invocation {
            catalog: self.commands.clone(),
            package: package.clone(),
            runner: self.runner.clone(),
            input: Request {
                name: handler.to_owned(),
                args,
                selections,
            },
            permits: Permits {
                _editor: editor_permit,
                _package: package_permit,
            },
        })
    }

    pub fn finish<T>(&self, completed: Completion<T>) -> Option<Result<T>> {
        Arc::ptr_eq(&self.commands, &completed.catalog).then_some(completed.result)
    }

    pub fn is_running(&self) -> bool {
        self.runner.available.available_permits() != MAX_IN_FLIGHT
    }
}

impl Invocation {
    /// Compile and execute this invocation on a blocking worker.
    pub fn run(self) -> Completion {
        let result = self.execute();
        self.complete(result)
    }

    pub fn run_tool(self, output: &ProcessOutput) -> Completion<ToolReport> {
        let result = (|| {
            let report = self.call(|runtime| runtime.analyze(&self.input.name, output))?;
            ensure!(
                report.status.len() <= MAX_STATUS_BYTES,
                "plugin status exceeds its byte limit"
            );
            ensure!(
                report.diagnostics.len() <= MAX_TEXT_BYTES,
                "plugin diagnostics exceed their byte limit"
            );
            let diagnostics: Vec<Finding> =
                serde_json::from_str(&report.diagnostics).context("invalid plugin diagnostics")?;
            ensure!(diagnostics.len() <= 256, "too many plugin diagnostics");
            ensure!(
                diagnostics.iter().all(|finding| finding.line > 0
                    && finding.column != Some(0)
                    && !finding.message.is_empty()
                    && finding.message.len() <= 4096),
                "invalid plugin diagnostic location or message"
            );
            Ok(ToolReport {
                status: report.status,
                diagnostics,
            })
        })();
        self.complete(result)
    }

    pub fn run_motion(self, view: &Viewport, query: &str, key: Key) -> Completion<Outcome> {
        let output = (|| {
            let output = self.call(|runtime| runtime.step(&self.input.name, view, query, key))?;
            if let Outcome::Preview(preview) = &output {
                ensure!(
                    preview.query.len() <= 64 && preview.labels.len() <= 128,
                    "plugin motion preview exceeds its limits"
                );
            }
            Ok(output)
        })();
        self.complete(output)
    }

    fn complete<T>(self, result: Result<T>) -> Completion<T> {
        Completion {
            catalog: self.catalog,
            result,
            _permits: self.permits,
        }
    }

    fn call<T>(
        &self,
        run: impl FnOnce(&mut Runtime) -> wasmtime::Result<std::result::Result<T, String>>,
    ) -> Result<T> {
        let engine = self
            .runner
            .engine
            .get_or_init(|| runtime::engine().map_err(|error| error.to_string()));
        let engine = engine
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let mut runtime = self
            .package
            .runtime
            .lock()
            .map_err(|_| anyhow::anyhow!("plugin worker failed"))?;
        if runtime.is_none() {
            *runtime = Some(Runtime::load(
                engine,
                &self.package.entrypoint,
                self.package.schema,
            )?);
        }
        let output = match run(runtime.as_mut().unwrap()) {
            Ok(output) => output,
            Err(error) => {
                *runtime = None;
                return Err(error.into());
            }
        };
        output.map_err(|error| {
            if error.len() <= MAX_STATUS_BYTES {
                anyhow::anyhow!("{error}")
            } else {
                anyhow::anyhow!("plugin error exceeds its byte limit")
            }
        })
    }

    fn execute(&self) -> Result<CommandOutput> {
        let output = self.call(|runtime| runtime.run(&self.input))?;
        ensure!(
            output
                .status
                .as_ref()
                .is_none_or(|status| status.len() <= MAX_STATUS_BYTES),
            "plugin status exceeds its byte limit"
        );
        let replace_selections = output
            .replace_selections
            .map(|replacements| {
                let count = replacements.byte_lengths.len();
                ensure!(
                    self.input
                        .selections
                        .as_ref()
                        .is_some_and(|selections| selections.len() == count),
                    "expected one replacement per nonempty selection"
                );
                ensure!(
                    replacements.text.len() <= MAX_TEXT_BYTES,
                    "plugin replacements exceed their byte limit"
                );
                let mut remaining = replacements.text.as_str();
                let mut values = Vec::with_capacity(count);
                for bytes in replacements.byte_lengths {
                    let (value, rest) = remaining
                        .split_at_checked(bytes as usize)
                        .context("invalid replacement length")?;
                    values.push(value.to_owned());
                    remaining = rest;
                }
                ensure!(
                    remaining.is_empty(),
                    "replacement lengths do not cover the returned text"
                );
                Ok(values)
            })
            .transpose()?;
        Ok(CommandOutput {
            status: output.status,
            replace_selections,
        })
    }
}

fn check_strings(values: &[String], max_items: usize, label: &str) -> Result<()> {
    ensure!(
        values.len() <= max_items
            && values.iter().map(String::len).sum::<usize>() <= MAX_TEXT_BYTES,
        "too many {label} or text bytes"
    );
    Ok(())
}

fn read_component(path: &Path) -> Result<Vec<u8>> {
    ensure!(path.metadata()?.is_file(), "expected a regular file");
    read_bounded(path, MAX_SOURCE_BYTES)
}

fn read_bounded(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    let mut source = Vec::new();
    File::open(path)?
        .take(max_bytes + 1)
        .read_to_end(&mut source)?;
    ensure!(
        source.len() as u64 <= max_bytes,
        "file exceeds {max_bytes} bytes"
    );
    Ok(source)
}
