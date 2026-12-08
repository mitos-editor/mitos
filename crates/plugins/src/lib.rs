//! Discover local packages and run their commands without borrowing editor state.

mod archive;
mod assets;
mod catalog;
mod context;
mod diagnostics;
mod manifest;
mod package;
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
pub use context::{DocumentContext, ExecutionContext};
pub use diagnostics::{BufferFinding, FileFinding};
use package::{Package, Source};
pub use package::{PackageLoader, PreparedPackage};
use runtime::Runtime;
pub use runtime::{Edge, Key, LineMotion, Outcome, ProcessOutput, Severity, Viewport};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
pub use tool::{BackgroundProcess, RunProcess, ToolContext};
use wasmtime::Engine;

pub const MAX_SELECTIONS: usize = 1_024;
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_SOURCE_BYTES: u64 = 1024 * 1024;
const MAX_ARGUMENTS: usize = 256;
const MAX_STATUS_BYTES: usize = 4 * 1024;
const MAX_IN_FLIGHT: usize = 2;

#[derive(Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub motion: Option<Motion>,
    pub description: String,
}

#[derive(Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    pub events: Vec<PluginEvent>,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginEvent {
    DocumentOpen,
    PostSave,
    WorkspaceOpen,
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

/// Metadata can be shared with a prompt without retaining a loaded component.
pub type Commands = Arc<BTreeMap<String, Arc<Command>>>;
pub type Hooks = Arc<BTreeMap<String, Arc<Hook>>>;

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

#[derive(Default)]
pub struct CommandOutput {
    pub status: Option<String>,
    pub replace_selections: Option<Vec<String>>,
    pub diagnostics: Option<DiagnosticUpdate>,
    pub background_processes: Vec<BackgroundProcess>,
}

pub enum DiagnosticUpdate {
    Clear,
    Buffer(Vec<BufferFinding>),
    Files(Vec<FileFinding>),
}

pub struct Invocation {
    package: Arc<Package>,
    runner: Arc<Runner>,
    name: String,
    args: Vec<String>,
    event: Option<PluginEvent>,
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
                let package = Package::new(manifest.id, source, catalog.registrations, None);
                plugins.insert(package);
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

    pub fn hooks(&self) -> &Hooks {
        &self.hooks
    }

    pub fn package_loader(&self) -> Result<PackageLoader> {
        PackageLoader::new(self.runner.clone())
    }

    pub fn replace_package(&mut self, prepared: PreparedPackage) {
        let PreparedPackage { package, _permit } = prepared;
        let belongs_to_package = |name: &String, _: &mut _| {
            name.split_once('.')
                .is_none_or(|(prefix, _)| prefix != package.id)
        };
        Arc::make_mut(&mut self.commands).retain(belongs_to_package);
        Arc::make_mut(&mut self.hooks).retain(|name, _| {
            name.split_once('.')
                .is_none_or(|(prefix, _)| prefix != package.id)
        });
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
    pub fn replace_with(&mut self, replacement: Self) {
        self.commands = replacement.commands;
        self.hooks = replacement.hooks;
        self.packages = replacement.packages;
    }

    pub fn prepare(&self, name: &str, args: Vec<String>) -> Result<Invocation> {
        let command = self.commands.get(name).context("unknown plugin command")?;
        ensure!(
            command.motion.is_none(),
            "plugin motion requires an interactive invocation"
        );
        self.prepare_invocation(name, args, None)
    }

    pub fn prepare_motion(&self, name: &str) -> Result<Invocation> {
        let command = self.commands.get(name).context("unknown plugin motion")?;
        ensure!(command.motion.is_some(), "this command is not a motion");
        self.prepare_invocation(name, Vec::new(), None)
    }

    pub fn prepare_hook(&self, name: &str, event: PluginEvent) -> Result<Invocation> {
        let hook = self.hooks.get(name).context("unknown plugin hook")?;
        ensure!(
            hook.events.contains(&event),
            "plugin hook does not subscribe to this event"
        );
        self.prepare_invocation(name, Vec::new(), Some(event))
    }

    fn prepare_invocation(
        &self,
        name: &str,
        args: Vec<String>,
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
            event,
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
    pub fn run(self, context: ExecutionContext) -> Completion {
        let output =
            self.call(|runtime| runtime.execute(&self.name, &self.args, self.event, context));
        self.complete(output)
    }

    pub fn run_motion(self, view: &Viewport, query: &str, key: Key) -> Completion<Outcome> {
        let output = (|| {
            let output = self.call(|runtime| runtime.step(&self.name, view, query, key))?;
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
            package: self.package,
            result,
            _permits: self.permits,
        }
    }

    fn load_runtime(&self, runtime: &mut Option<Runtime>) -> Result<()> {
        if runtime.is_none() {
            *runtime = Some(self.package.load(self.runner.engine()?)?);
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
