//! Discover local packages from their saved registrations and load Wasm on demand.
//! The editor supplies context for each callback and applies the effects it returns.

mod archive;
mod assets;
mod catalog;
mod context;
mod development;
mod diagnostics;
mod manifest;
mod package;
mod picker;
mod runtime;
#[cfg(test)]
mod tests;
mod tool;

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
pub use context::{DocumentContext, ExecutionContext, SyntaxProvider};
pub use development::{DevelopmentBuild, BUILD_OUTPUT_LIMIT};
pub use diagnostics::{BufferFinding, FileFinding};
use package::{Package, Source};
pub use package::{PackageLoader, PreparedPackage};
pub use runtime::{
    CommandOptions, Edge, Key, LineMotion, Outcome, OutputMode, ProcessOptions, ProcessOutput,
    Severity, SyntaxNode, SyntaxTag, TextRange, Viewport,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
pub use tool::{BackgroundProcess, RunProcess};
use wasmtime::Engine;

/// Version of the WebAssembly interface used by this editor's bindings.
pub const API_VERSION: &str = env!("MITOS_PLUGIN_API_VERSION");

pub const MAX_SELECTIONS: usize = 1_024;
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_SOURCE_BYTES: u64 = 1024 * 1024;
const MAX_ARGUMENTS: usize = 256;
const MAX_STATUS_BYTES: usize = 4 * 1024;
const MAX_IN_FLIGHT: usize = 2;

impl CommandOptions {
    /// A command invoked without flags, a count or a register.
    pub const EMPTY: Self = Self {
        flags: Vec::new(),
        count: None,
        register: None,
    };
}

/// Command help from the catalog. The command name is the key in [`Commands`].
#[derive(Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub description: String,
    pub required: Vec<Argument>,
    pub optional: Vec<Argument>,
    pub flags: Vec<String>,
    pub motion: Option<Motion>,
}

#[derive(Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Motion {
    pub multi_selection: Option<CharMotion>,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CharMotion {
    Forward,
    Backward,
    ForwardTill,
    BackwardTill,
}

#[derive(Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Argument {
    pub name: String,
    pub completion: ArgumentCompletion,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArgumentCompletion {
    None,
    File,
    Directory,
    Buffer,
}

impl Command {
    /// Undeclared positional arguments keep the free-form command default.
    pub fn positionals(&self) -> (usize, Option<usize>) {
        if self.motion.is_some() {
            return (0, Some(0));
        }
        let max = self.required.len() + self.optional.len();
        (self.required.len(), (max != 0).then_some(max))
    }
}

/// The subscriptions for a hook named in [`Hooks`].
#[derive(Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    pub events: Vec<PluginEvent>,
    pub language: Option<String>,
}

impl Hook {
    pub fn matches_language(&self, language: Option<&str>) -> bool {
        self.language.is_none() || self.language.as_deref() == language
    }
}

/// The editor event that triggered a hook.
#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginEvent {
    DocumentOpen,
    PostSave,
    WorkspaceOpen,
}

/// Package-qualified command metadata that a prompt can keep across reloads.
pub type Commands = Arc<BTreeMap<String, Arc<Command>>>;
/// Subscriptions keyed by package-qualified hook name.
pub type Hooks = Arc<BTreeMap<String, Arc<Hook>>>;

/// The live package catalog and the shared worker budget for one editor.
pub struct Plugins {
    commands: Commands,
    hooks: Hooks,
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

/// One change relative to the original document and selection.
pub enum DocumentEffect {
    Diagnostics(DiagnosticUpdate),
    ReplaceSelections(Vec<String>),
    SetSelection(editor_core::Selection),
    Edit(editor_core::Transaction),
}

/// Effects staged by a successful callback for the editor to apply.
#[derive(Default)]
pub struct CommandOutput {
    pub status: Option<String>,
    pub document: Option<DocumentEffect>,
    pub background_processes: Vec<BackgroundProcess>,
    picker: Option<picker::PickerSpec>,
}

pub use picker::{PickerAction, PickerItem, PickerSession, PickerTone};

/// Replace the callback's diagnostic batch. An absent update keeps the prior batch.
pub enum DiagnosticUpdate {
    Clear,
    Buffer(Vec<BufferFinding>),
    Files(Vec<FileFinding>),
}

/// A callback bound to a package instance with its worker slots reserved.
pub struct Invocation {
    package: Arc<Package>,
    runner: Arc<Runner>,
    name: String,
    args: Vec<String>,
    options: CommandOptions,
    event: Option<PluginEvent>,
    permits: Permits,
}

/// Keep the worker slots reserved until the editor consumes or drops the result.
pub struct Completion<T = CommandOutput> {
    package: Arc<Package>,
    result: Result<T>,
    _permits: Permits,
}

impl Completion {
    /// Files to check on the worker before the editor accepts the callback.
    pub fn file_findings(&self) -> &[FileFinding] {
        match self
            .result
            .as_ref()
            .ok()
            .and_then(|output| output.document.as_ref())
        {
            Some(DocumentEffect::Diagnostics(DiagnosticUpdate::Files(findings))) => findings,
            _ => &[],
        }
    }
}

struct Permits {
    _editor: OwnedSemaphorePermit,
    _package: OwnedSemaphorePermit,
}

impl Default for Plugins {
    fn default() -> Self {
        Self {
            commands: Default::default(),
            hooks: Default::default(),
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

/// Check the shape of a package-qualified name before the catalog is available.
pub fn is_command_name(name: &str) -> bool {
    name.split_once('.')
        .is_some_and(|(package, command)| valid_identifier(package) && valid_identifier(command))
}

/// Whether a registered command or hook belongs to the given package.
pub fn belongs_to_package(name: &str, id: &str) -> bool {
    name.split_once('.').is_some_and(|(owner, _)| owner == id)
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
                let package = Package::new(manifest.id, source, catalog.registrations, None);
                plugins.insert(package);
            }
        }
        Ok((plugins, errors))
    }

    /// Declarative contributions collected for the startup resource loaders.
    pub fn assets(&self) -> &[Assets] {
        &self.assets
    }

    pub fn commands(&self) -> &Commands {
        &self.commands
    }

    pub fn hooks(&self) -> &Hooks {
        &self.hooks
    }

    pub fn package_loader(&self) -> Result<PackageLoader> {
        PackageLoader::new(self.runner.clone())
    }

    /// Replace a validated package and its command and hook entries together.
    pub fn replace_package(&mut self, prepared: PreparedPackage) {
        let PreparedPackage { package, _permit } = prepared;
        Arc::make_mut(&mut self.commands).retain(|name, _| !belongs_to_package(name, &package.id));
        Arc::make_mut(&mut self.hooks).retain(|name, _| !belongs_to_package(name, &package.id));
        self.insert(package);
    }

    fn insert(&mut self, package: Package) {
        let id = &package.id;
        Arc::make_mut(&mut self.commands).extend(
            package
                .registrations
                .commands
                .iter()
                .map(|(name, command)| (format!("{id}.{name}"), command.clone())),
        );
        Arc::make_mut(&mut self.hooks).extend(
            package
                .registrations
                .hooks
                .iter()
                .map(|(name, hook)| (format!("{id}.{name}"), hook.clone())),
        );
        self.packages.insert(id.clone(), Arc::new(package));
    }

    /// Keep a single execution budget across reloads while invalidating old results.
    /// The editor's theme and language loaders use the assets selected at startup.
    pub fn replace_with(&mut self, replacement: Self) {
        self.commands = replacement.commands;
        self.hooks = replacement.hooks;
        self.packages = replacement.packages;
    }

    /// Reserve a slot for a package-qualified command. Return an error if the package
    /// or editor is busy.
    pub fn prepare(&self, name: &str, args: Vec<String>) -> Result<Invocation> {
        self.prepare_command(name, args, CommandOptions::EMPTY)
    }

    pub fn prepare_command(
        &self,
        name: &str,
        args: Vec<String>,
        options: CommandOptions,
    ) -> Result<Invocation> {
        let command = self.commands.get(name).context("unknown plugin command")?;
        ensure!(
            command.motion.is_none(),
            "plugin motion requires an interactive invocation"
        );
        let (min, max) = command.positionals();
        ensure!(
            args.len() >= min && max.is_none_or(|max| args.len() <= max),
            "wrong number of arguments for '{name}'"
        );
        ensure!(
            options.flags.len() <= command.flags.len()
                && options
                    .flags
                    .iter()
                    .enumerate()
                    .all(|(i, flag)| command.flags.contains(flag)
                        && !options.flags[..i].contains(flag)),
            "invalid flags for '{name}'"
        );
        self.prepare_invocation(name, args, options, None)
    }

    pub fn prepare_motion(&self, name: &str) -> Result<Invocation> {
        let command = self.commands.get(name).context("unknown plugin motion")?;
        ensure!(command.motion.is_some(), "this command is not a motion");
        self.prepare_invocation(name, Vec::new(), CommandOptions::EMPTY, None)
    }

    pub fn prepare_hook(&self, name: &str, event: PluginEvent) -> Result<Invocation> {
        let hook = self.hooks.get(name).context("unknown plugin hook")?;
        ensure!(
            hook.events.contains(&event),
            "plugin hook does not subscribe to this event"
        );
        self.prepare_invocation(name, Vec::new(), CommandOptions::EMPTY, Some(event))
    }

    fn prepare_invocation(
        &self,
        name: &str,
        args: Vec<String>,
        options: CommandOptions,
        event: Option<PluginEvent>,
    ) -> Result<Invocation> {
        check_strings(&args, MAX_ARGUMENTS, "command arguments")?;
        let (package, handler) = name.split_once('.').context("invalid plugin name")?;
        let package = self
            .packages
            .get(package)
            .context("unknown plugin package")?;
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
            name: handler.to_owned(),
            args,
            options,
            event,
            permits: Permits {
                _editor: editor_permit,
                _package: package_permit,
            },
        })
    }

    /// Take the result only if the same package instance is still registered.
    pub fn finish<T>(&self, completed: Completion<T>) -> Option<Result<T>> {
        self.packages
            .get(&completed.package.id)
            .filter(|package| Arc::ptr_eq(package, &completed.package))
            .map(|_| completed.result)
    }

    /// Turn a command's UI request into a session bound to its package.
    pub fn take_picker(&self, name: &str, output: &mut CommandOutput) -> Option<PickerSession> {
        let spec = output.picker.take()?;
        let (package, _) = name.split_once('.')?;
        Some(PickerSession::new(
            self.packages.get(package)?.clone(),
            self.runner.clone(),
            spec,
        ))
    }

    /// Check whether a callback can run now without reserving any slots.
    pub fn can_prepare(&self, name: &str) -> bool {
        self.runner.available.available_permits() > 0
            && name.split_once('.').is_some_and(|(package, _)| {
                self.packages
                    .get(package)
                    .is_some_and(|package| package.available.available_permits() > 0)
            })
    }

    /// Whether a callback or package load still holds a worker slot.
    pub fn is_running(&self) -> bool {
        self.runner.available.available_permits() != MAX_IN_FLIGHT
            || self.runner.loading.available_permits() == 0
    }
}

impl Invocation {
    /// Execute on a blocking worker, compiling the component on first use.
    pub fn run(self, context: ExecutionContext) -> Completion {
        let output = self.package.call(&self.runner, |runtime| {
            runtime.execute(&self.name, &self.args, &self.options, self.event, context)
        });
        self.complete(output)
    }

    pub fn run_motion(self, view: &Viewport, query: &str, key: Key) -> Completion<Outcome> {
        let result = self
            .package
            .call(&self.runner, |runtime| {
                runtime.step(&self.name, view, query, key)
            })
            .and_then(|outcome| {
                if let Outcome::Preview(preview) = &outcome {
                    ensure!(
                        preview.query.len() <= 64 && preview.labels.len() <= 128,
                        "plugin motion preview exceeds its limits"
                    );
                }
                Ok(outcome)
            });
        self.complete(result)
    }

    fn complete<T>(self, result: Result<T>) -> Completion<T> {
        Completion {
            package: self.package,
            result,
            _permits: self.permits,
        }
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
