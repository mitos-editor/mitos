//! Compile and package a Rust plugin from a local source directory.
use crate::{PackageLoader, PreparedPackage};
use anyhow::{ensure, Context as _, Result};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

pub const BUILD_OUTPUT_LIMIT: u64 = 8 * 1024 * 1024;

/// Create a new project without invoking Cargo or modifying an existing directory.
pub fn init_project<'a>(directory: &'a Path, sdk: Option<&Path>) -> Result<&'a str> {
    let id = crate::package_name(directory)?;
    let dependency = match sdk {
        Some(sdk) => local_sdk_dependency(directory, sdk)?,
        None => format!(r#""{}""#, crate::API_VERSION),
    };
    fs::create_dir(directory)
        .with_context(|| format!("creating new plugin directory {}", directory.display()))?;
    fs::create_dir(directory.join("src"))?;
    fs::write(directory.join("plugin.toml"), "manifest-version = 1\n")?;
    fs::write(
        directory.join(".gitignore"),
        "/target/\n/plugin.wasm\n/*.tar.gz\n",
    )?;
    fs::write(
        directory.join("Cargo.toml"),
        format!(
            r#"[package]
name = "{id}"
version = "0.1.0"
edition = "2024"
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
mitos-plugin = {dependency}
"#
        ),
    )?;
    fs::write(
        directory.join("src/lib.rs"),
        r#"use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor.command("wrap", "Wrap each selection in brackets", |ctx, _| {
        ctx.selection().transform(|text| format!("[{text}]"))
    });
}

mitos_plugin::export!(setup);
"#,
    )?;
    Ok(id)
}

fn local_sdk_dependency(directory: &Path, sdk: &Path) -> Result<String> {
    let sdk = sdk
        .canonicalize()
        .with_context(|| format!("opening SDK directory {}", sdk.display()))?;
    let manifest = fs::read_to_string(sdk.join("Cargo.toml")).context("reading SDK Cargo.toml")?;
    let manifest: toml::Table = toml::from_str(&manifest)?;
    ensure!(
        manifest
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(toml::Value::as_str)
            == Some("mitos-plugin"),
        "expected the mitos-plugin crate in {}",
        sdk.display()
    );

    // Resolve the CLI path from the working directory. Cargo resolves it from the
    // new project, which can move together with a neighbouring SDK checkout.
    let parent = std::path::absolute(directory)?
        .parent()
        .context("missing plugin parent")?
        .canonicalize()?;
    let mut relative = PathBuf::from("..");
    let mut path = sdk.as_path();
    for ancestor in parent.ancestors() {
        if let Ok(rest) = sdk.strip_prefix(ancestor) {
            relative.push(rest);
            path = &relative;
            break;
        }
        relative.push("..");
    }
    let path = toml::Value::try_from(path)?;
    Ok(format!(
        r#"{{ version = "{}", path = {path} }}"#,
        crate::API_VERSION
    ))
}

/// A checked source directory and package ID ready to build in the background.
pub struct DevelopmentBuild {
    directory: PathBuf,
    id: String,
    loader: PackageLoader,
}

impl PackageLoader {
    /// Prepare a local Cargo build. The editor authorizes the directory and owns the child.
    pub fn build(self, directory: PathBuf, id: String) -> DevelopmentBuild {
        DevelopmentBuild {
            directory,
            id,
            loader: self,
        }
    }
}

impl DevelopmentBuild {
    pub fn command(&self) -> Command {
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
        cargo
    }

    /// Validate the single cdylib artifact and its registrations on a blocking worker.
    pub fn finish(self, output: Output) -> Result<PreparedPackage> {
        let manifest = self.directory.join("Cargo.toml");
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
            if detail.contains("wasm32-unknown-unknown") && detail.contains("may not be installed")
            {
                anyhow::bail!("missing WebAssembly target. Run `rustup target add wasm32-unknown-unknown` and retry :plugin-dev");
            }
            anyhow::bail!("cargo build failed ({}): {}", output.status, detail.trim());
        }
        let mut wasm_files = messages
            .flat_map(|message| match message {
                CargoMessage::CompilerArtifact {
                    manifest_path,
                    target,
                    filenames,
                } if manifest_path.canonicalize().as_ref().ok() == Some(&manifest)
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
        let bytes = crate::pack_core_module(&artifact)
            .with_context(|| format!("packaging {}", artifact.display()))?;
        self.loader.development(&self.directory, &self.id, bytes)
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
