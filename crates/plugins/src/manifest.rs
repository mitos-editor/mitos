use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure, Context as _, Result};
use serde::Deserialize;

use crate::{read_bounded, valid_identifier, Command};

const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Manifest {
    schema_version: Option<u32>,
    version: Option<String>,
    api_version: Option<u32>,
    commands: BTreeMap<String, Command>,
}

#[derive(Clone, Copy)]
pub(super) enum Schema {
    Legacy,
    V1,
}

impl Manifest {
    fn schema(&self) -> Result<Schema> {
        match (self.schema_version, self.api_version) {
            (Some(schema), None) => {
                ensure!(
                    schema == 1,
                    "unsupported plugin manifest schema version {schema}"
                );
                let version = self
                    .version
                    .as_deref()
                    .context("missing plugin package version")?;
                semver::Version::parse(version).context("invalid plugin package version")?;
                Ok(Schema::V1)
            }
            (None, Some(api)) if self.version.is_none() => {
                ensure!(api == 1, "unsupported legacy plugin API version {api}");
                Ok(Schema::Legacy)
            }
            _ => bail!("expected `schema-version` and `version` in the plugin manifest"),
        }
    }
}

pub(super) struct PackageManifest {
    pub id: String,
    pub entrypoint: PathBuf,
    pub schema: Schema,
    pub commands: BTreeMap<String, Command>,
}

pub(super) fn discover(root: &Path) -> Result<(Vec<PackageManifest>, Vec<anyhow::Error>)> {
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
        let manifest = path.join("plugin.toml");
        match read_package(&path, &manifest)
            .with_context(|| format!("reading {}", manifest.display()))
        {
            Ok(Some(package)) => packages.push(package),
            Ok(None) => (),
            Err(error) => errors.push(error),
        }
    }
    Ok((packages, errors))
}

fn read_package(directory: &Path, manifest_path: &Path) -> Result<Option<PackageManifest>> {
    let metadata = match fs::metadata(manifest_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(metadata.is_file(), "expected a regular file");
    let id = directory.file_name().and_then(|id| id.to_str());
    let id = id
        .filter(|id| valid_identifier(id))
        .context("invalid plugin directory name")?;
    let source = String::from_utf8(read_bounded(manifest_path, MAX_MANIFEST_BYTES)?)?;
    let manifest: Manifest = toml::from_str(&source)?;
    let schema = manifest.schema()?;
    ensure!(
        !manifest.commands.is_empty(),
        "expected at least one command"
    );
    for (name, command) in &manifest.commands {
        ensure!(valid_identifier(name), "invalid command name '{name}'");
        if command.motion.is_some() {
            ensure!(
                !command.selections && command.process.is_none(),
                "'{name}' motion has its own input and cannot use selections or a process"
            );
        }
        ensure!(
            !command.description.trim().is_empty(),
            "missing description for '{name}'"
        );
        if let Some(process) = &command.process {
            ensure!(
                !command.selections,
                "'{name}' cannot use both process and selections"
            );
            ensure!(
                process
                    .program
                    .bytes()
                    .next()
                    .is_some_and(|byte| byte.is_ascii_alphanumeric())
                    && process
                        .program
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte)),
                "'{name}' process must name an executable on PATH"
            );
        }
    }
    Ok(Some(PackageManifest {
        id: id.to_owned(),
        entrypoint: directory.join("plugin.wasm"),
        schema,
        commands: manifest.commands,
    }))
}
