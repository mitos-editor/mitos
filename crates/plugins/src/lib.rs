//! Discover local packages and run their commands without borrowing editor state.

mod archive;
mod assets;
mod buffer;
mod catalog;
mod diagnostics;
mod manifest;
mod package;
mod runtime;
#[cfg(test)]
mod tests;

use std::{
    collections::BTreeMap,
    fs::File,
    io::Read as _,
    path::Path,
    sync::{Arc, OnceLock},
};

use anyhow::{ensure, Context as _, Result};

pub use archive::{build_archive, install_archive};
pub use assets::Assets;
pub use buffer::BufferEdit;
pub use diagnostics::{BufferFinding, FileFinding};
use package::{Package, Source};
pub use package::{PackageLoader, PreparedPackage};
use runtime::{BufferRequest, Request, Runtime};
pub use runtime::{BufferSnapshot, DocumentEvent, ProcessOutput, Severity};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use wasmtime::Engine;

pub const MAX_SELECTIONS: usize = 1_024;
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_SOURCE_BYTES: u64 = 1024 * 1024;
const MAX_ARGUMENTS: usize = 256;
const MAX_STATUS_BYTES: usize = 4 * 1024;
const MAX_IN_FLIGHT: usize = 2;

#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub description: String,
    #[serde(default)]
    pub selections: bool,
    #[serde(default)]
    pub buffer: bool,
    #[serde(default)]
    pub on: Vec<CommandEvent>,
    pub process: Option<Process>,
    pub when: Option<CommandContext>,
    pub runnable: Option<Runnable>,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CommandEvent {
    DocumentOpen,
    PostSave,
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct CommandContext {
    pub language: Option<String>,
    pub file_suffix: Option<String>,
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Runnable {
    pub kind: String,
    #[serde(
        deserialize_with = "runnable_pattern",
        serialize_with = "serialize_runnable_pattern"
    )]
    pub name: regex::Regex,
}

fn runnable_pattern<'de, D: serde::Deserializer<'de>>(input: D) -> Result<regex::Regex, D::Error> {
    let source = <String as serde::Deserialize>::deserialize(input)?;
    regex::Regex::new(&source).map_err(serde::de::Error::custom)
}

fn serialize_runnable_pattern<S: serde::Serializer>(
    pattern: &regex::Regex,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(pattern.as_str())
}

pub const RUNNABLE_ARG: &str = "${runnable}";

#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Process {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

pub struct ToolReport {
    pub status: String,
    pub diagnostics: Vec<FileFinding>,
}

/// Metadata can be shared with a prompt without retaining a loaded component.
pub type Commands = Arc<BTreeMap<String, Arc<Command>>>;

pub struct Plugins {
    commands: Commands,
    packages: BTreeMap<String, Arc<Package>>,
    assets: Vec<Assets>,
    runner: Arc<Runner>,
}

struct Runner {
    engine: OnceLock<Result<Engine, String>>,
    available: Arc<Semaphore>,
    loading: Arc<Semaphore>,
}

impl Runner {
    fn engine(&self) -> Result<&Engine> {
        self.engine
            .get_or_init(|| runtime::engine().map_err(|error| error.to_string()))
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))
    }
}

pub struct CommandOutput {
    pub status: Option<String>,
    pub replace_selections: Option<Vec<String>>,
    pub edits: Vec<BufferEdit>,
    pub diagnostics: Option<Vec<BufferFinding>>,
}

pub struct Invocation {
    package: Arc<Package>,
    runner: Arc<Runner>,
    input: Request,
    buffer: Option<BufferSnapshot>,
    permits: Permits,
}

pub struct Completion<T = CommandOutput> {
    package: Arc<Package>,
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
            assets: Vec::new(),
            runner: Arc::new(Runner {
                engine: OnceLock::new(),
                available: Arc::new(Semaphore::new(MAX_IN_FLIGHT)),
                loading: Arc::new(Semaphore::new(1)),
            }),
        }
    }
}

/// Names can be validated before the application's plugin catalog is available.
pub fn is_command_name(name: &str) -> bool {
    name.split_once('.')
        .is_some_and(|(package, command)| valid_identifier(package) && valid_identifier(command))
}

pub fn is_package_name(name: &str) -> bool {
    valid_identifier(name)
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
        let mut plugins = Self::default();
        for manifest::InstalledPackage { manifest, catalog } in discovered {
            if let Some(contribution) = manifest.assets {
                plugins.assets.push(contribution);
            }
            if let Some(catalog) = catalog {
                let source = Source::File {
                    path: manifest.directory.join("plugin.wasm"),
                    digest: catalog.digest,
                };
                let package = Package::new(manifest.id, source, None);
                plugins.insert(catalog.commands, package);
            }
        }
        Ok((plugins, errors))
    }

    pub fn assets(&self) -> &[Assets] {
        &self.assets
    }

    pub fn commands(&self) -> &Commands {
        &self.commands
    }

    pub fn package_loader(&self) -> Result<PackageLoader> {
        PackageLoader::new(self.runner.clone())
    }

    pub fn replace_package(&mut self, prepared: PreparedPackage) {
        let PreparedPackage {
            commands,
            package,
            _permit,
        } = prepared;
        let id = &package.id;
        Arc::make_mut(&mut self.commands).retain(|name, _| {
            name.split_once('.')
                .is_none_or(|(package, _)| package != id)
        });
        self.insert(commands, package);
    }

    fn insert(&mut self, commands: BTreeMap<String, Command>, package: Package) {
        let id = &package.id;
        Arc::make_mut(&mut self.commands).extend(
            commands
                .into_iter()
                .map(|(name, command)| (format!("{id}.{name}"), Arc::new(command))),
        );
        self.packages.insert(id.clone(), Arc::new(package));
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
        buffer: Option<BufferSnapshot>,
    ) -> Result<Invocation> {
        let command = self.commands.get(name).context("unknown plugin command")?;
        ensure!(
            command.selections == selections.is_some(),
            "plugin command received the wrong selection context"
        );
        ensure!(
            command.buffer == buffer.is_some(),
            "plugin command received the wrong buffer context"
        );
        check_strings(&args, MAX_ARGUMENTS, "plugin arguments")?;
        if let Some(snapshot) = &buffer {
            ensure!(
                snapshot.text.len() <= MAX_TEXT_BYTES,
                "plugin buffer exceeds its byte limit"
            );
        }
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
            package: package.clone(),
            runner: self.runner.clone(),
            input: Request {
                name: handler.to_owned(),
                args,
                selections,
            },
            buffer,
            permits: Permits {
                _editor: editor_permit,
                _package: package_permit,
            },
        })
    }

    pub fn finish<T>(&self, completed: Completion<T>) -> Option<Result<T>> {
        self.packages
            .get(&completed.package.id)
            .filter(|package| Arc::ptr_eq(package, &completed.package))
            .map(|_| completed.result)
    }

    pub fn can_prepare(&self, name: &str) -> bool {
        self.runner.available.available_permits() > 0
            && name.split_once('.').is_some_and(|(package, _)| {
                self.packages
                    .get(package)
                    .is_some_and(|package| package.available.available_permits() > 0)
            })
    }

    pub fn is_running(&self) -> bool {
        self.runner.available.available_permits() != MAX_IN_FLIGHT
            || self.runner.loading.available_permits() == 0
    }
}

impl Invocation {
    /// Compile and execute this invocation on a blocking worker.
    pub fn run(self) -> Completion {
        self.run_command(None)
    }

    pub fn run_for_event(self, event: CommandEvent) -> Completion {
        self.run_command(Some(match event {
            CommandEvent::DocumentOpen => DocumentEvent::DocumentOpen,
            CommandEvent::PostSave => DocumentEvent::PostSave,
        }))
    }

    fn run_command(mut self, event: Option<DocumentEvent>) -> Completion {
        let result = match self.buffer.take() {
            Some(buffer) => self.execute_buffer(buffer, event),
            None => self.execute(),
        };
        self.complete(result)
    }

    pub fn run_tool(self, output: &ProcessOutput) -> Completion<ToolReport> {
        let result = (|| {
            let report = self.call(|runtime| runtime.analyze(&self.input.name, output))?;
            check_status(Some(&report.status))?;
            Ok(ToolReport {
                status: report.status,
                diagnostics: diagnostics::files(report.diagnostics)?,
            })
        })();
        self.complete(result)
    }

    fn complete<T>(self, result: Result<T>) -> Completion<T> {
        Completion {
            package: self.package,
            result,
            _permits: self.permits,
        }
    }

    /// Load the component before allowing its declared native tool to run.
    pub fn prepare_tool(self) -> Result<Self> {
        {
            let mut runtime = self
                .package
                .runtime
                .lock()
                .map_err(|_| anyhow::anyhow!("plugin worker failed"))?;
            self.load_runtime(&mut runtime)?;
        }
        Ok(self)
    }

    fn load_runtime(&self, runtime: &mut Option<Runtime>) -> Result<()> {
        if runtime.is_none() {
            *runtime = Some(self.package.source.load(self.runner.engine()?)?);
        }
        Ok(())
    }

    fn call<T>(
        &self,
        run: impl FnOnce(&mut Runtime) -> wasmtime::Result<std::result::Result<T, String>>,
    ) -> Result<T> {
        let mut runtime = self
            .package
            .runtime
            .lock()
            .map_err(|_| anyhow::anyhow!("plugin worker failed"))?;
        self.load_runtime(&mut runtime)?;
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

    fn execute_buffer(
        &mut self,
        buffer: BufferSnapshot,
        event: Option<DocumentEvent>,
    ) -> Result<CommandOutput> {
        let chars = buffer.text.chars().count();
        let request = BufferRequest {
            name: std::mem::take(&mut self.input.name),
            args: std::mem::take(&mut self.input.args),
            buffer,
            event,
        };
        let output = self.call(|runtime| runtime.run_buffer(&request))?;
        check_status(output.status.as_deref())?;
        let edits = output
            .edits
            .map(|batch| buffer::edits(batch, chars))
            .transpose()?;
        ensure!(
            edits.as_ref().is_none_or(Vec::is_empty) || output.diagnostics.is_none(),
            "a plugin command must report diagnostics against an unedited snapshot"
        );
        ensure!(
            event.is_none() || edits.as_ref().is_none_or(Vec::is_empty),
            "plugin event handlers cannot edit the document"
        );
        let diagnostics = output
            .diagnostics
            .map(|batch| diagnostics::buffer(batch, chars))
            .transpose()?;
        Ok(CommandOutput {
            status: output.status,
            replace_selections: None,
            edits: edits.unwrap_or_default(),
            diagnostics,
        })
    }

    fn execute(&self) -> Result<CommandOutput> {
        let output = self.call(|runtime| runtime.run(&self.input))?;
        check_status(output.status.as_deref())?;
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
            edits: Vec::new(),
            diagnostics: None,
        })
    }
}

fn check_status(status: Option<&str>) -> Result<()> {
    ensure!(
        status.is_none_or(|status| status.len() <= MAX_STATUS_BYTES),
        "plugin status exceeds its byte limit"
    );
    Ok(())
}

fn check_strings(values: &[String], max_items: usize, label: &str) -> Result<()> {
    ensure!(
        values.len() <= max_items
            && values.iter().map(String::len).sum::<usize>() <= MAX_TEXT_BYTES,
        "too many {label} or text bytes"
    );
    Ok(())
}

/// Package a guest core module carrying the WIT metadata emitted by its bindings.
pub fn pack_core_module(path: &Path) -> Result<Vec<u8>> {
    let source = read_component(path)?;
    wit_component::ComponentEncoder::default()
        .module(&source)?
        .validate(true)
        .encode()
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
