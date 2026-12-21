//! Read installed manifests and saved registrations without loading Wasm.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context as _, Result};
use serde::Deserialize;

use crate::{assets::Contributions, catalog::Catalog, read_bounded, valid_identifier, Assets};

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
    pub directory: PathBuf,
    pub assets: Option<Assets>,
}

/// A discovered package may contain only assets. Wasm packages also have a catalog.
pub(super) struct InstalledPackage {
    pub manifest: PackageManifest,
    pub catalog: Option<Catalog>,
}

/// Return valid packages in package ID order and report per-package errors separately.
pub(super) fn discover(root: &Path) -> Result<(Vec<InstalledPackage>, Vec<anyhow::Error>)> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", root.display())),
    };
    let mut packages = Vec::new();
    let mut errors = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("reading {}", root.display()))?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let id = path
            .file_name()
            .and_then(|id| id.to_str())
            .unwrap_or_default();
        match read_installed(&path, id).with_context(|| format!("reading {}", path.display())) {
            Ok(Some(package)) => packages.push(package),
            Ok(None) => (),
            Err(error) => errors.push(error),
        }
    }
    packages.sort_by(|left, right| left.manifest.id.cmp(&right.manifest.id));
    Ok((packages, errors))
}

fn read_installed(directory: &Path, id: &str) -> Result<Option<InstalledPackage>> {
    let Some(manifest) = read_package(directory, id)? else {
        return Ok(None);
    };
    let catalog = if directory.join("plugin.wasm").try_exists()? {
        Some(Catalog::read(directory)?)
    } else {
        ensure!(
            manifest.assets.is_some(),
            "expected plugin.wasm or an asset contribution"
        );
        None
    };
    Ok(Some(InstalledPackage { manifest, catalog }))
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
        directory: directory.to_owned(),
        assets,
    }))
}
