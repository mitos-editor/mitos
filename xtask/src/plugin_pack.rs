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
    let source = fs::read(input)?;
    let component = wit_component::ComponentEncoder::default()
        .module(&source)?
        .validate(true)
        .encode()?;
    fs::write(output, component)?;
    Ok(())
}
