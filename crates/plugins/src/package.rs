//! Initialize plugin packages on workers and reuse one instance per package.

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use anyhow::{ensure, Context as _, Result};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use wasmtime::{component::Component, Engine};

use crate::{
    manifest, read_component, registrations::Registrations, runtime::Runtime, valid_identifier,
    InstalledComponent, Plugins, Runner, MAX_SOURCE_BYTES, MAX_STATUS_BYTES,
};

pub(super) struct Package {
    pub id: String,
    component: Component,
    runtime: Mutex<Option<Runtime>>,
    pub available: Arc<Semaphore>,
}

impl Package {
    fn initialize(engine: &Engine, id: String, bytes: &[u8]) -> Result<(Arc<Self>, Registrations)> {
        let component = Runtime::compile(engine, bytes)?;
        let (runtime, registrations) = Runtime::initialize(&component, &id)?;
        let package = Self {
            id,
            component,
            runtime: Mutex::new(Some(runtime)),
            available: Arc::new(Semaphore::new(1)),
        };
        Ok((Arc::new(package), registrations))
    }

    /// Run with the cached instance. A runtime error discards it so the next
    /// callback starts with a fresh one.
    pub fn call<T>(
        &self,
        run: impl FnOnce(&mut Runtime) -> wasmtime::Result<std::result::Result<T, String>>,
    ) -> Result<T> {
        let mut runtime = self
            .runtime
            .lock()
            .map_err(|_| anyhow::anyhow!("plugin worker failed"))?;
        if runtime.is_none() {
            *runtime = Some(Runtime::initialize(&self.component, &self.id)?.0);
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
}

/// The startup batch or a single reload holds the editor's load slot through publication.
pub struct PackageLoader {
    runner: Arc<Runner>,
    permit: Arc<OwnedSemaphorePermit>,
}

pub struct PreparedPackage {
    pub(super) package: Arc<Package>,
    pub(super) registrations: Registrations,
    pub(super) _permit: Arc<OwnedSemaphorePermit>,
}

pub struct PreparedPlugins {
    pub(super) plugins: Plugins,
    pub(super) _permit: Arc<OwnedSemaphorePermit>,
}

impl PreparedPackage {
    pub fn id(&self) -> &str {
        &self.package.id
    }
}

impl InstalledComponent {
    fn load(self, runner: &Runner) -> Result<(Arc<Package>, Registrations)> {
        let path = self.path;
        read_component(&path)
            .and_then(|bytes| Package::initialize(runner.engine()?, self.id, &bytes))
            .with_context(|| format!("loading {}", path.display()))
    }
}

impl PackageLoader {
    pub(super) fn new(runner: Arc<Runner>) -> Result<Self> {
        let permit = runner
            .loading
            .clone()
            .try_acquire_owned()
            .context("a plugin is already being loaded")?;
        Ok(Self {
            runner,
            permit: Arc::new(permit),
        })
    }

    /// Prepare one startup component without blocking the editor.
    pub async fn load(&self, component: InstalledComponent) -> Result<PreparedPackage> {
        let runner = self.runner.clone();
        let permit = self.permit.clone();
        tokio::task::spawn_blocking(move || {
            let (package, registrations) = component.load(&runner)?;
            Ok(PreparedPackage {
                package,
                registrations,
                _permit: permit,
            })
        })
        .await?
    }

    /// Prepare a full reload on a worker. Publish only if every package succeeds.
    pub fn all(self, root: &Path) -> Result<PreparedPlugins> {
        let discovered = manifest::discover(root)?;
        if let Some(error) = discovered.errors.into_iter().next() {
            return Err(error);
        }
        let mut plugins = Plugins::with_runner(self.runner.clone());
        for component in discovered.components {
            let (package, registrations) = component.load(&self.runner)?;
            plugins.insert(package, registrations);
        }
        Ok(PreparedPlugins {
            plugins,
            _permit: self.permit,
        })
    }

    /// Read registrations from the component on disk to prepare a targeted reload.
    pub fn installed(self, root: &Path, id: &str) -> Result<PreparedPackage> {
        self.inspect(root, id)?
            .context("restart Mitos to reload asset-only packages")
    }

    /// Validate assets and run setup, returning no component for an asset-only package.
    pub fn inspect(self, root: &Path, id: &str) -> Result<Option<PreparedPackage>> {
        ensure!(valid_identifier(id), "invalid plugin package name");
        let directory = root.join(id);
        let manifest = read_manifest(&directory, id)?;
        let path = directory.join("plugin.wasm");
        if !path.try_exists()? {
            ensure!(
                manifest.assets.is_some(),
                "expected plugin.wasm or an asset contribution"
            );
            return Ok(None);
        }
        let (package, registrations) = InstalledComponent {
            id: manifest.id,
            path,
        }
        .load(&self.runner)?;
        Ok(Some(PreparedPackage {
            package,
            registrations,
            _permit: self.permit,
        }))
    }

    pub fn development(
        self,
        directory: &Path,
        id: &str,
        bytes: Vec<u8>,
    ) -> Result<PreparedPackage> {
        ensure!(
            bytes.len() as u64 <= MAX_SOURCE_BYTES,
            "plugin component exceeds {MAX_SOURCE_BYTES} bytes"
        );
        let manifest = read_manifest(directory, id)?;
        let (package, registrations) =
            Package::initialize(self.runner.engine()?, manifest.id, &bytes)?;
        Ok(PreparedPackage {
            package,
            registrations,
            _permit: self.permit,
        })
    }
}

fn read_manifest(directory: &Path, id: &str) -> Result<manifest::PackageManifest> {
    manifest::read_package(directory, id)?
        .with_context(|| format!("no plugin.toml in {}", directory.display()))
}
