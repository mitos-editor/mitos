//! Wrap a WIT-enabled core Wasm module as a component before creating a release archive.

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
