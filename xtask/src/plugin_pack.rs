//! Package WIT-enabled Wasm modules for releases and plugin tests.

use std::{fs, path::Path};

use crate::DynError;

pub(super) fn pack(mut args: impl Iterator<Item = String>) -> Result<(), DynError> {
    let (Some(input), Some(output), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: cargo xtask plugin-pack <core.wasm> <plugin.wasm>".into());
    };
    let (input, output) = (Path::new(&input), Path::new(&output));
    if stdx::path::canonicalize(input) == stdx::path::canonicalize(output) {
        return Err("choose a separate component output path".into());
    }
    let component = plugins::pack_core_module(input)?;
    fs::write(output, component)?;
    Ok(())
}

/// Build the standalone Rust guests together without adding Wasm-only crates to the workspace.
pub(super) fn fixtures(mut args: impl Iterator<Item = String>) -> Result<(), DynError> {
    let check = match (args.next().as_deref(), args.next()) {
        (None, None) => false,
        (Some("--check"), None) => true,
        _ => return Err("usage: cargo xtask plugin-fixtures [--check]".into()),
    };
    let root = crate::path::project_root();
    let directory = root.join("crates/plugins/tests/fixtures");
    let build = tempfile::tempdir()?;
    let names = build_guests(&root, &directory, build.path())?;
    let target = build.path().join("target/wasm32-unknown-unknown/release");
    let plugins = plugins::Plugins::default();
    fs::write(build.path().join("plugin.toml"), "manifest-version = 1\n")?;
    let mut components = Vec::new();
    for name in names {
        let core = target.join(name.replace('-', "_")).with_extension("wasm");
        let component = plugins::pack_core_module(&core)?;
        let output = directory.join(format!("{name}.wasm"));
        let load = |bytes| -> Result<(), DynError> {
            plugins
                .package_loader()?
                .development(build.path(), &name, bytes)
                .map_err(|e| format!("could not load {name}.wasm: {e:#}"))?;
            Ok(())
        };
        if check {
            let committed = fs::read(&output).map_err(|e| format!("{}: {e}", output.display()))?;
            if interface(&committed)? != interface(&component)? {
                return Err(format!(
                    "{name}.wasm has a stale interface. Run `cargo xtask plugin-fixtures`."
                )
                .into());
            }
            if committed != component {
                load(committed)?;
            }
        }
        load(component.clone())?;
        components.push((output, component));
    }
    // A guest that fails to compile or load should leave all checked-in fixtures intact.
    if check {
        println!("Checked {} plugin fixtures.", components.len());
    } else {
        for (path, component) in components {
            fs::write(path, component)?;
        }
    }
    Ok(())
}

fn build_guests(root: &Path, directory: &Path, build: &Path) -> Result<Vec<String>, DynError> {
    let mut names = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "wasm") && !path.with_extension("rs").exists()
        {
            return Err(format!("missing Rust source for {}", path.display()).into());
        }
        if !path.extension().is_some_and(|ext| ext == "rs") {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("invalid fixture name")?;
        let guest = build.join("guests").join(name);
        fs::create_dir_all(guest.join("src"))?;
        fs::copy(&path, guest.join("src/lib.rs"))?;
        fs::write(
            guest.join("Cargo.toml"),
            format!(
                r#"
[package]
name = "{name}"
version = "0.1.0"
edition = "2024"
[lib]
crate-type = ["cdylib"]
[dependencies]
mitos-plugin = {{ path = {:?} }}
serde_json = "1"
"#,
                root.join("crates/plugin-sdk")
            ),
        )?;
        names.push(name.to_owned());
    }
    names.sort();
    fs::write(
        build.join("Cargo.toml"),
        r#"
[workspace]
members = ["guests/*"]
resolver = "3"
[profile.release]
opt-level = "s"
lto = true
strip = true
"#,
    )?;
    // Start from the checkout's dependency versions. The temporary packages have their own names.
    fs::copy(root.join("Cargo.lock"), build.join("Cargo.lock"))?;
    let target = build.join("target");
    let mut flags = vec![
        format!("--remap-path-prefix={}=/mitos", root.display()),
        format!("--remap-path-prefix={}=/fixtures", build.display()),
    ];
    if let Some(home) = std::env::home_dir() {
        flags.push(format!(
            "--remap-path-prefix={}=/home/build",
            home.display()
        ));
    }
    let status = std::process::Command::new("cargo")
        .current_dir(build)
        .args([
            "build",
            "--release",
            "--target",
            "wasm32-unknown-unknown",
            "--target-dir",
        ])
        .arg(&target)
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
        .status()?;
    if !status.success() {
        return Err("could not compile plugin fixtures".into());
    }
    Ok(names)
}

// The compiler and build paths can change the bytes without changing the component contract.
fn interface(bytes: &[u8]) -> Result<String, DynError> {
    let decoded = wit_component::decode(bytes)?;
    let resolve = decoded.resolve();
    let package = decoded.package();
    let nested = resolve
        .packages
        .iter()
        .map(|(id, _)| id)
        .filter(|id| *id != package)
        .collect::<Vec<_>>();
    let mut printer = wit_component::WitPrinter::default();
    printer.emit_docs(false);
    printer.print(resolve, package, &nested)?;
    Ok(printer.output.to_string())
}
