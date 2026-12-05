use anyhow::{bail, ensure, Context as _, Result};
use semver::Version;
use wasmparser::{Encoding, Parser, Payload};

use crate::{manifest::Schema, COMPONENT_API_SECTION};

pub(super) enum ApiVersion {
    V0_1_0,
}

impl ApiVersion {
    pub(super) fn read(component: &[u8], schema: Schema) -> Result<Self> {
        let version = match component_version(component)? {
            Some(version) => version,
            None if matches!(schema, Schema::Legacy) => return Ok(Self::V0_1_0),
            None => bail!("plugin component is missing its `{COMPONENT_API_SECTION}` section"),
        };
        ensure!(
            version == Version::new(0, 1, 0),
            "unsupported plugin component API version {version}"
        );
        Ok(Self::V0_1_0)
    }
}

fn component_version(component: &[u8]) -> Result<Option<Version>> {
    let mut payloads = Parser::new(0).parse_all(component);
    ensure!(
        matches!(
            payloads.next().transpose()?,
            Some(Payload::Version {
                encoding: Encoding::Component,
                ..
            })
        ),
        "expected a WebAssembly component"
    );

    let mut depth = 0;
    let mut version = None;
    for payload in payloads {
        match payload? {
            Payload::ModuleSection { .. } | Payload::ComponentSection { .. } => depth += 1,
            Payload::End(_) if depth == 0 => break,
            Payload::End(_) => depth -= 1,
            Payload::CustomSection(section)
                if depth == 0 && section.name() == COMPONENT_API_SECTION =>
            {
                ensure!(
                    version.is_none(),
                    "duplicate `{COMPONENT_API_SECTION}` section"
                );
                let data =
                    std::str::from_utf8(section.data()).context("invalid component API version")?;
                version = Some(Version::parse(data).context("invalid component API version")?);
            }
            _ => {}
        }
    }
    Ok(version)
}
