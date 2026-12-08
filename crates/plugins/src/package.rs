use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{ensure, Context as _, Result};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use wasmtime::Engine;

use crate::{manifest, runtime::Runtime, valid_identifier, Runner, MAX_SOURCE_BYTES};

pub(super) struct Package {
    pub id: String,
    pub source: Source,
    pub runtime: Mutex<Option<Runtime>>,
    pub available: Arc<Semaphore>,
}

pub(super) enum Source {
    File(PathBuf),
    Development(Vec<u8>),
}

impl Source {
    pub fn load(&self, engine: &Engine) -> Result<Runtime> {
        match self {
            Self::File(path) => Runtime::load(engine, path),
            Self::Development(bytes) => Runtime::instantiate(engine, bytes),
        }
    }
}

impl Package {
    pub fn new(id: String, source: Source, runtime: Option<Runtime>) -> Self {
        Self {
            id,
            source,
            runtime: Mutex::new(runtime),
            available: Arc::new(Semaphore::new(1)),
        }
    }
}

/// Holds the editor's reload slot while a replacement is prepared off the UI thread.
pub struct PackageLoader {
    runner: Arc<Runner>,
    permit: OwnedSemaphorePermit,
}

pub struct PreparedPackage {
    pub(super) manifest: manifest::PackageManifest,
    pub(super) package: Package,
    pub(super) _permit: OwnedSemaphorePermit,
}

impl PreparedPackage {
    pub fn id(&self) -> &str {
        &self.manifest.id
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

    pub fn installed(self, root: &Path, id: &str) -> Result<PreparedPackage> {
        ensure!(valid_identifier(id), "invalid plugin package name");
        let directory = root.join(id);
        let source = Source::File(directory.join("plugin.wasm"));
        self.prepare(&directory, id, source)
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
        self.prepare(directory, id, Source::Development(bytes))
    }

    fn prepare(self, directory: &Path, id: &str, source: Source) -> Result<PreparedPackage> {
        let manifest = manifest::read_package(directory, id)?
            .with_context(|| format!("no plugin.toml in {}", directory.display()))?;
        anyhow::ensure!(
            !manifest.commands.is_empty(),
            "restart Mitos to reload asset-only packages"
        );
        let mut runtime = source.load(self.runner.engine()?)?;
        runtime.validate(&manifest)?;
        let package = Package::new(manifest.id.clone(), source, Some(runtime));
        Ok(PreparedPackage {
            manifest,
            package,
            _permit: self.permit,
        })
    }
}
