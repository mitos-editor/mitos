//! Build a trusted local Rust package before replacing its live plugin.

use std::path::{Path, PathBuf};

use anyhow::{ensure, Context as _, Result};
use plugins::{PackageLoader, PreparedPackage};
use serde::Deserialize;
use tokio::process::Command;
use workspace::{trust::TrustQuery, ResolvedWorkspace};

use crate::{features::process, Editor};

const CARGO_OUTPUT_LIMIT: u64 = 8 * 1024 * 1024;

/// A checked source directory and package ID ready to build in the background.
pub struct DevelopmentBuild {
    directory: PathBuf,
    id: String,
    loader: PackageLoader,
}

impl Editor {
    /// Check trust for the source workspace, which may differ from the active workspace.
    pub fn prepare_plugin_development(
        &self,
        source: &Path,
        id: Option<&str>,
    ) -> Result<DevelopmentBuild> {
        let directory = stdx::path::canonicalize_existing(source);
        ensure!(directory.is_dir(), "expected a plugin source directory");
        let id = id
            .or_else(|| directory.file_name()?.to_str())
            .context("choose a plugin package name")?;
        ensure!(plugins::is_package_name(id), "invalid plugin package name");
        let workspace = ResolvedWorkspace::resolve(&directory);
        ensure!(
            self.workspace_trust
                .query(workspace.root(), TrustQuery::PluginProcess)
                .is_trusted(),
            "trust the plugin source workspace before building it"
        );
        let id = id.to_owned();
        Ok(DevelopmentBuild {
            id,
            directory,
            loader: self.plugin_package_loader()?,
        })
    }
}

impl DevelopmentBuild {
    /// Build the manifest's single Wasm library and validate it for loading.
    pub async fn run(self) -> Result<PreparedPackage> {
        let manifest = self.directory.join("Cargo.toml");
        let mut cargo = Command::new("cargo");
        cargo
            .current_dir(&self.directory)
            .args([
                "build",
                "--release",
                "--target",
                "wasm32-unknown-unknown",
                "--message-format",
                "json-render-diagnostics",
                "--manifest-path",
            ])
            .arg(&manifest)
            // A parent Cargo process may be holding the editor target directory lock.
            .arg("--target-dir")
            .arg(self.directory.join("target"));
        let output =
            process::limited_output(cargo, process::OutputLimits::capture(CARGO_OUTPUT_LIMIT))
                .await
                .context("building Rust plugin with cargo")?;
        let cargo_output = String::from_utf8_lossy(&output.stdout);
        let messages = cargo_output
            .lines()
            .filter_map(|line| serde_json::from_str::<CargoMessage>(line).ok());
        if !output.status.success() {
            let detail = messages
                .filter_map(|message| match message {
                    CargoMessage::CompilerMessage { message } if message.level == "error" => {
                        message.rendered.or(Some(message.message))
                    }
                    _ => None,
                })
                .next();
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = detail.as_deref().unwrap_or_else(|| stderr.trim());
            anyhow::bail!("cargo build failed ({}): {}", output.status, detail.trim());
        }
        let mut wasm_files = messages
            .flat_map(|message| match message {
                CargoMessage::CompilerArtifact {
                    manifest_path,
                    target,
                    filenames,
                } if stdx::path::canonicalize_existing(&manifest_path) == manifest
                    && target.crate_types.iter().any(|kind| kind == "cdylib") =>
                {
                    filenames
                }
                _ => Vec::new(),
            })
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "wasm")
            });
        let artifact = wasm_files
            .next()
            .context("plugin Cargo.toml must define a cdylib target")?;
        ensure!(
            wasm_files.next().is_none(),
            "Cargo produced more than one plugin component"
        );
        tokio::task::spawn_blocking(move || {
            let bytes = plugins::pack_core_module(&artifact)
                .with_context(|| format!("packaging {}", artifact.display()))?;
            self.loader.development(&self.directory, &self.id, bytes)
        })
        .await?
    }
}

#[derive(Deserialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
enum CargoMessage {
    CompilerArtifact {
        manifest_path: PathBuf,
        target: Target,
        filenames: Vec<PathBuf>,
    },
    CompilerMessage {
        message: Diagnostic,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Target {
    crate_types: Vec<String>,
}

#[derive(Deserialize)]
struct Diagnostic {
    level: String,
    message: String,
    rendered: Option<String>,
}
