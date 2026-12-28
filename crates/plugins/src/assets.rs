//! Read the theme and language contributions declared in a package manifest.

use std::path::{Path, PathBuf};

use anyhow::{ensure, Context as _, Result};

use crate::{read_bounded, valid_identifier};

const MAX_LANGUAGE_CONFIG_BYTES: u64 = 256 * 1024;

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Contributions {
    /// Load themes from the package's themes directory.
    #[serde(default)]
    pub themes: bool,
    /// Load language definitions from the package's languages.toml.
    #[serde(default)]
    pub languages: bool,
}

/// Declarative data consumed by the native loaders at editor startup.
pub struct Assets {
    pub directory: PathBuf,
    pub themes: bool,
    pub languages: Option<toml::Value>,
}

impl Assets {
    pub(crate) fn read(directory: &Path, contributes: Contributions) -> Result<Option<Self>> {
        if !contributes.themes && !contributes.languages {
            return Ok(None);
        }
        if contributes.themes {
            ensure!(
                directory.join("themes").is_dir(),
                "expected a themes directory"
            );
        }
        let languages = contributes
            .languages
            .then(|| language_config(&directory.join("languages.toml")))
            .transpose()?;
        Ok(Some(Self {
            directory: directory.to_owned(),
            themes: contributes.themes,
            languages,
        }))
    }
}

/// Validate language and server definitions now and keep the original settings
/// for merging with the editor's other config layers.
fn language_config(path: &Path) -> Result<toml::Value> {
    let source = read_bounded(path, MAX_LANGUAGE_CONFIG_BYTES)
        .with_context(|| format!("reading {}", path.display()))?;
    let mut table: toml::Table = toml::from_str(std::str::from_utf8(&source)?)?;
    ensure!(
        !table.is_empty()
            && table
                .keys()
                .all(|key| matches!(key.as_str(), "language" | "language-server")),
        "plugin languages.toml must contain language or language-server entries"
    );
    table
        .entry("language")
        .or_insert_with(|| toml::Value::Array(Vec::new()));
    let value = toml::Value::Table(table);
    let config: language_config::Configuration = value.clone().try_into()?;
    ensure!(
        config
            .language
            .iter()
            .all(|lang| valid_identifier(&lang.language_id)),
        "invalid contributed language name"
    );
    ensure!(
        config
            .language
            .iter()
            .all(|lang| lang.debugger.is_none() && lang.formatter.is_none()),
        "plugin language contributions support language servers only"
    );
    ensure!(
        !config.language.is_empty() || !config.language_server.is_empty(),
        "expected a contributed language or language server"
    );
    Ok(value)
}
