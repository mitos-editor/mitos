//! Discover startup assets and component paths without running plugin code.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context as _, Result};
use serde::Deserialize;

use crate::{assets::Contributions, read_bounded, valid_identifier, Assets};

const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MANIFEST_VERSION: u32 = 1;

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Manifest {
    // Early packages used api-version for the manifest format.
    #[serde(alias = "api-version")]
    manifest_version: u32,
    #[serde(default)]
    contributes: Contributions,
}

pub(super) struct PackageManifest {
    pub id: String,
    pub assets: Option<Assets>,
}

/// Assets are available immediately. Components are initialized on a worker.
#[derive(Default)]
pub struct Discovery {
    pub assets: Vec<Assets>,
    pub components: Vec<InstalledComponent>,
    pub errors: Vec<anyhow::Error>,
}

#[derive(Debug)]
pub struct InstalledComponent {
    pub(super) id: String,
    pub(super) path: PathBuf,
}

impl std::fmt::Display for InstalledComponent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "loading {}", self.path.display())
    }
}

/// Return valid packages in package ID order and report per-package errors separately.
pub fn discover(root: &Path) -> Result<Discovery> {
    let mut discovery = Discovery::default();
    for path in directories(root)? {
        let id = path
            .file_name()
            .and_then(|id| id.to_str())
            .unwrap_or_default();
        if let Err(error) = discovery
            .add(&path, id)
            .with_context(|| format!("reading {}", path.display()))
        {
            discovery.errors.push(error);
        }
    }
    Ok(discovery)
}

/// Include broken packages so users can inspect a load failure by name.
pub fn installed_names(root: &Path) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for path in directories(root)? {
        if let Some(id) = path
            .file_name()
            .and_then(|id| id.to_str())
            .filter(|id| valid_identifier(id))
            && path.join("plugin.toml").try_exists()?
        {
            names.push(id.to_owned());
        }
    }
    Ok(names)
}

fn directories(root: &Path) -> Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", root.display())),
    };
    let mut paths = entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()
        .with_context(|| format!("reading {}", root.display()))?;
    paths.retain(|path| path.is_dir());
    paths.sort_unstable();
    Ok(paths)
}

impl Discovery {
    fn add(&mut self, directory: &Path, id: &str) -> Result<()> {
        let Some(manifest) = read_package(directory, id)? else {
            return Ok(());
        };
        if let Some(component) = manifest.component(directory)? {
            self.components.push(component);
        }
        if let Some(assets) = manifest.assets {
            self.assets.push(assets);
        }
        Ok(())
    }
}

impl PackageManifest {
    pub(super) fn component(&self, directory: &Path) -> Result<Option<InstalledComponent>> {
        let path = directory.join("plugin.wasm");
        if !path.try_exists()? {
            ensure!(
                self.assets.is_some(),
                "expected plugin.wasm or an asset contribution"
            );
            return Ok(None);
        }
        Ok(Some(InstalledComponent {
            id: self.id.clone(),
            path,
        }))
    }
}

/// Validate a manifest and its declared assets. Return `None` if there is no `plugin.toml`.
pub(super) fn read_package(directory: &Path, id: &str) -> Result<Option<PackageManifest>> {
    let manifest_path = directory.join("plugin.toml");
    let metadata = match fs::metadata(&manifest_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(metadata.is_file(), "expected a regular file");
    ensure!(valid_identifier(id), "invalid plugin package name");
    let source = String::from_utf8(read_bounded(&manifest_path, MAX_MANIFEST_BYTES)?)?;
    let table: toml::Table = toml::from_str(&source)?;
    ensure!(
        !table.contains_key("commands") && !table.contains_key("hooks"),
        "plugin.toml uses legacy command or hook declarations. Install a newer plugin release \
         or register commands and hooks in setup and rebuild for API {}.",
        crate::API_VERSION
    );
    let manifest: Manifest = table.try_into()?;
    ensure!(
        manifest.manifest_version == MANIFEST_VERSION,
        "unsupported plugin manifest version {}. This Mitos build reads manifest-version = \
         {MANIFEST_VERSION}. Update Mitos or install a compatible plugin release.",
        manifest.manifest_version
    );
    let assets = Assets::read(directory, manifest.contributes)?;
    Ok(Some(PackageManifest {
        id: id.to_owned(),
        assets,
    }))
}
