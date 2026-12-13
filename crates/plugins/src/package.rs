//! Own the component source and reuse one live instance per package.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{ensure, Context as _, Result};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use wasmtime::Engine;

use crate::{
    catalog, manifest, read_component, runtime::Runtime, valid_identifier, Runner,
    MAX_SOURCE_BYTES, MAX_STATUS_BYTES,
};

pub(super) struct Package {
    pub id: String,
    pub registrations: catalog::Registrations,
    source: Source,
    pub runtime: Mutex<Option<Runtime>>,
    pub available: Arc<Semaphore>,
}

pub(super) enum Source {
    File { path: PathBuf, digest: String },
    Development(Vec<u8>),
}

impl Package {
    pub fn new(
        id: String,
        source: Source,
        registrations: catalog::Registrations,
        runtime: Option<Runtime>,
    ) -> Self {
        Self {
            id,
            registrations,
            source,
            runtime: Mutex::new(runtime),
            available: Arc::new(Semaphore::new(1)),
        }
    }

    /// Check that the component and its registrations still match the discovered package.
    pub fn load(&self, engine: &Engine) -> Result<Runtime> {
        let (runtime, registrations) = match &self.source {
            Source::File { path, digest } => {
                let bytes =
                    read_component(path).with_context(|| format!("loading {}", path.display()))?;
                ensure!(
                    catalog::digest(&bytes) == *digest,
                    "plugin component has changed; reload or reinstall the plugin"
                );
                Runtime::initialize(engine, &bytes)
                    .with_context(|| format!("loading {}", path.display()))?
            }
            Source::Development(bytes) => Runtime::initialize(engine, bytes)?,
        };
        ensure!(
            registrations == self.registrations,
            "plugin registrations changed during initialization; reload or reinstall the plugin"
        );
        Ok(runtime)
    }

    /// Run with the cached instance. A runtime error discards it so the next
    /// callback starts with a fresh one.
    pub fn call<T>(
        &self,
        runner: &Runner,
        run: impl FnOnce(&mut Runtime) -> wasmtime::Result<std::result::Result<T, String>>,
    ) -> Result<T> {
        let mut runtime = self
            .runtime
            .lock()
            .map_err(|_| anyhow::anyhow!("plugin worker failed"))?;
        if runtime.is_none() {
            *runtime = Some(self.load(runner.engine()?)?);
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

/// Holds the editor's reload slot while a replacement is prepared off the UI thread.
pub struct PackageLoader {
    runner: Arc<Runner>,
    permit: OwnedSemaphorePermit,
}

/// A validated replacement that holds the load slot until it is applied or dropped.
pub struct PreparedPackage {
    pub(super) package: Package,
    pub(super) _permit: OwnedSemaphorePermit,
}

impl PreparedPackage {
    pub fn id(&self) -> &str {
        &self.package.id
    }
}

impl PackageLoader {
    pub(super) fn new(runner: Arc<Runner>) -> Result<Self> {
        let permit = runner
            .loading
            .clone()
            .try_acquire_owned()
            .context("a plugin is already being loaded")?;
        Ok(Self { runner, permit })
    }

    /// Read registrations from the component on disk to prepare a targeted reload.
    pub fn installed(self, root: &Path, id: &str) -> Result<PreparedPackage> {
        ensure!(valid_identifier(id), "invalid plugin package name");
        let directory = root.join(id);
        let manifest = read_manifest(&directory, id)?;
        let path = directory.join("plugin.wasm");
        ensure!(
            path.try_exists()?,
            "restart Mitos to reload asset-only packages"
        );
        let bytes = read_component(&path)?;
        let (runtime, registrations) = Runtime::initialize(self.runner.engine()?, &bytes)?;
        Ok(self.prepare(
            manifest.id,
            Source::File {
                path,
                digest: catalog::digest(&bytes),
            },
            registrations,
            runtime,
        ))
    }

    /// Keep a local build in memory so it can be loaded for this editor session.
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
        let (runtime, registrations) = Runtime::initialize(self.runner.engine()?, &bytes)?;
        Ok(self.prepare(
            manifest.id,
            Source::Development(bytes),
            registrations,
            runtime,
        ))
    }

    fn prepare(
        self,
        id: String,
        source: Source,
        registrations: catalog::Registrations,
        runtime: Runtime,
    ) -> PreparedPackage {
        PreparedPackage {
            package: Package::new(id, source, registrations, Some(runtime)),
            _permit: self.permit,
        }
    }
}

fn read_manifest(directory: &Path, id: &str) -> Result<manifest::PackageManifest> {
    manifest::read_package(directory, id)?
        .with_context(|| format!("no plugin.toml in {}", directory.display()))
}
