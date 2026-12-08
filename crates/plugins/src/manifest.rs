use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context as _, Result};
use serde::Deserialize;

use crate::{assets::Contributions, read_bounded, valid_identifier, Assets, Command};

const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Manifest {
    api_version: u32,
    #[serde(default)]
    commands: BTreeMap<String, Command>,
    #[serde(default)]
    contributes: Contributions,
}

pub(super) struct PackageManifest {
    pub id: String,
    pub directory: PathBuf,
    pub commands: BTreeMap<String, Command>,
    pub assets: Option<Assets>,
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
        let id = path
            .file_name()
            .and_then(|id| id.to_str())
            .unwrap_or_default();
        match read_package(&path, id).with_context(|| format!("reading {}", path.display())) {
            Ok(Some(package)) => packages.push(package),
            Ok(None) => (),
            Err(error) => errors.push(error),
        }
    }
    packages.sort_by(|left, right| left.id.cmp(&right.id));
    Ok((packages, errors))
}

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
    let manifest: Manifest = toml::from_str(&source)?;
    ensure!(
        manifest.api_version == 1,
        "unsupported plugin API version {}",
        manifest.api_version
    );
    let assets = Assets::read(directory, manifest.contributes)?;
    ensure!(
        !manifest.commands.is_empty() || assets.is_some(),
        "expected at least one command or asset contribution"
    );
    for (name, command) in &manifest.commands {
        if let Some(when) = &command.when {
            ensure!(
                when.language
                    .as_deref()
                    .is_none_or(|value| !value.is_empty())
                    && when
                        .file_suffix
                        .as_deref()
                        .is_none_or(|value| !value.is_empty()),
                "'{name}' has an empty command context value"
            );
        }
        let has_runnable_arg = command.process.as_ref().is_some_and(|process| {
            process
                .args
                .iter()
                .any(|arg| arg.contains(crate::RUNNABLE_ARG))
        });
        ensure!(
            has_runnable_arg == command.runnable.is_some(),
            "'{name}' must declare runnable together with a process argument using {}",
            crate::RUNNABLE_ARG
        );
        if let Some(runnable) = &command.runnable {
            ensure!(
                !runnable.kind.is_empty(),
                "'{name}' has an empty runnable kind"
            );
        }
        ensure!(valid_identifier(name), "invalid command name '{name}'");
        if command.motion.is_some() {
            ensure!(
                !command.selections && !command.buffer && command.process.is_none(),
                "'{name}' motion has its own input and cannot use selections, buffer, or a process"
            );
        }
        ensure!(
            !command.description.trim().is_empty(),
            "missing description for '{name}'"
        );
        ensure!(
            !command.buffer || (!command.selections && command.process.is_none()),
            "'{name}' cannot use buffer with selections or process"
        );
        if !command.on.is_empty() {
            ensure!(
                command
                    .when
                    .as_ref()
                    .is_some_and(|when| when.language.is_some()),
                "'{name}' event handlers must specify when.language"
            );
            ensure!(
                command.buffer || (command.process.is_some() && command.runnable.is_none()),
                "'{name}' event handlers require a buffer command or a tool without a runnable"
            );
        }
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
        directory: directory.to_owned(),
        commands: manifest.commands,
        assets,
    }))
}
