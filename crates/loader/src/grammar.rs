//! Grammar definitions and loading of compiled runtime libraries.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};
use tree_house::tree_sitter::Grammar;

#[cfg(target_os = "macos")]
pub const DYLIB_EXTENSION: &str = "dylib";

#[cfg(all(unix, not(target_os = "macos")))]
pub const DYLIB_EXTENSION: &str = "so";

#[cfg(windows)]
pub const DYLIB_EXTENSION: &str = "dll";

#[cfg(target_arch = "wasm32")]
pub const DYLIB_EXTENSION: &str = "wasm";

#[derive(Debug, Serialize, Deserialize)]
struct Configuration {
    #[serde(rename = "use-grammars")]
    pub grammar_selection: Option<GrammarSelection>,
    pub grammar: Vec<GrammarConfiguration>,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", untagged)]
pub enum GrammarSelection {
    Only { only: HashSet<String> },
    Except { except: HashSet<String> },
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "json-schema", schemars(transform = grammar_override))]
pub struct GrammarConfiguration {
    #[serde(rename = "name")]
    pub grammar_id: String,
    pub source: GrammarSource,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", untagged)]
pub enum GrammarSource {
    Local {
        path: String,
    },
    Git {
        #[serde(rename = "git")]
        remote: String,
        #[serde(rename = "rev")]
        revision: String,
        subpath: Option<String>,
    },
}

// A named grammar can inherit its source from the built-in layer.
#[cfg(feature = "json-schema")]
fn grammar_override(schema: &mut schemars::Schema) {
    if let Some(required) = schema
        .get_mut("required")
        .and_then(|value| value.as_array_mut())
    {
        required.retain(|field| field == "name");
    }
}

/// Load a grammar from the process-default runtime directories.
pub fn get_language(name: &str) -> Result<Option<Grammar>> {
    crate::syntax::Resources::default().grammar(name)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn load_language(_name: &str, _path: &Path) -> Result<Option<Grammar>> {
    unimplemented!()
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn load_language(name: &str, library_path: &Path) -> Result<Option<Grammar>> {
    if !library_path.exists() {
        return Ok(None);
    }
    let grammar = unsafe { Grammar::new(name, library_path) }?;
    Ok(Some(grammar))
}

// Returns the set of grammar configurations the user requests.
// Grammars are configured in the default and user `languages.toml` and are
// merged. The `grammar_selection` key of the config is then used to filter
// down all grammars into a subset of the user's choosing.
pub fn get_grammar_configs(value: toml::Value) -> Result<Vec<GrammarConfiguration>> {
    let config: Configuration = value.try_into().context("Could not parse languages.toml")?;

    let grammars = match config.grammar_selection {
        Some(GrammarSelection::Only { only: selections }) => config
            .grammar
            .into_iter()
            .filter(|grammar| selections.contains(&grammar.grammar_id))
            .collect(),
        Some(GrammarSelection::Except { except: rejections }) => config
            .grammar
            .into_iter()
            .filter(|grammar| !rejections.contains(&grammar.grammar_id))
            .collect(),
        None => config.grammar,
    };

    Ok(grammars)
}

/// Take only grammar fields so language settings can consume the remaining document.
pub fn get_grammar_names(value: &mut toml::Value) -> Result<Option<HashSet<String>>> {
    let mut grammar = toml::Table::new();
    for name in ["grammar", "use-grammars"] {
        if let Some(value) = value.as_table_mut().and_then(|table| table.remove(name)) {
            grammar.insert(name.into(), value);
        }
    }
    let config: Configuration = toml::Value::Table(grammar).try_into()?;

    let grammars = match config.grammar_selection {
        Some(GrammarSelection::Only { only: selections }) => Some(selections),
        Some(GrammarSelection::Except { except: rejections }) => Some(
            config
                .grammar
                .into_iter()
                .map(|grammar| grammar.grammar_id)
                .filter(|id| !rejections.contains(id))
                .collect(),
        ),
        None => None,
    };

    Ok(grammars)
}
