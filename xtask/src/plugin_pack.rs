use std::{fs, path::Path};

use wasm_encoder::{ComponentSection as _, CustomSection};
use wit_parser::WorldItem;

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
    let api_version = component_api_version(&source)?;
    let mut component = wit_component::ComponentEncoder::default()
        .module(&source)?
        .validate(true)
        .encode()?;
    CustomSection {
        name: plugins::COMPONENT_API_SECTION.into(),
        data: api_version.as_bytes().into(),
    }
    .append_to_component(&mut component);
    fs::write(output, component)?;
    Ok(())
}

fn component_api_version(source: &[u8]) -> Result<String, DynError> {
    let (_, metadata) = wit_component::metadata::decode(source)?;
    let resolve = &metadata.resolve;
    let mut versions = resolve.worlds[metadata.world]
        .exports
        .values()
        .filter_map(|item| {
            let WorldItem::Interface { id, .. } = item else {
                return None;
            };
            let package = &resolve.packages[resolve.interfaces[*id].package?].name;
            (package.namespace == "mitos" && package.name == "plugin")
                .then_some(package.version.as_ref())
        });
    let version = versions
        .next()
        .flatten()
        .ok_or("expected an export from a versioned mitos:plugin WIT package")?;
    if versions.any(|other| other != Some(version)) {
        return Err("mitos:plugin exports must use the same WIT package version".into());
    }
    Ok(version.to_string())
}
