//! Generate the schemas distributed alongside each release.
mod theme;

use std::{fs, path::Path};

use language_config::{LanguageConfiguration, LanguageServerConfiguration};
use loader::grammar::{GrammarConfiguration, GrammarSelection};
use schemars::{schema_for, JsonSchema};
use std::collections::BTreeMap;

use crate::DynError;

/// User language layers can omit entries or override only part of a built-in entry.
#[derive(JsonSchema)]
#[schemars(default, rename_all = "kebab-case", deny_unknown_fields)]
#[derive(Default)]
struct Languages {
    language: Vec<LanguageConfiguration>,
    language_server: BTreeMap<String, LanguageServerConfiguration>,
    grammar: Vec<GrammarConfiguration>,
    use_grammars: Option<GrammarSelection>,
}

pub fn generate(output: &Path) -> Result<(), DynError> {
    fs::create_dir_all(output)?;
    for (name, mut schema) in [
        ("theme.toml", theme::schema()),
        ("config.toml", schema_for!(term::config::ConfigRaw)),
        ("languages.toml", schema_for!(Languages)),
        ("snippets.toml", loader::snippets::schema()),
    ] {
        schema.insert("title".into(), format!("Mitos {name}").into());
        let mut bytes = serde_json::to_vec_pretty(&schema)?;
        bytes.push(b'\n');
        fs::write(output.join(format!("{name}.json")), bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn generates_schemas_with_recursive_keymaps_and_partial_language_overrides(
    ) -> Result<(), DynError> {
        let output = tempfile::tempdir()?;
        generate(output.path())?;
        let read = |file: &str| -> Result<Value, DynError> {
            Ok(serde_json::from_slice(&fs::read(
                output.path().join(file),
            )?)?)
        };

        let theme = read("theme.toml.json")?;
        for scope in ["keyword", "ui.background"] {
            assert_eq!(theme["properties"][scope]["$ref"], "#/$defs/style");
        }
        assert_eq!(theme["additionalProperties"]["$ref"], "#/$defs/style");
        assert_eq!(
            theme["properties"]["rainbow"]["items"]["$ref"],
            "#/$defs/style"
        );

        let config = read("config.toml.json")?;
        let binding = config["$defs"]["ComponentKeymap"]["additionalProperties"]["$ref"]
            .as_str()
            .and_then(|reference| reference.strip_prefix('#'))
            .and_then(|pointer| config.pointer(pointer))
            .expect("keymap bindings must reference a local definition");
        assert!(binding["anyOf"]
            .as_array()
            .unwrap()
            .iter()
            .any(|variant| { variant["$ref"] == "#/$defs/ComponentKeymap" }));

        let languages = read("languages.toml.json")?;
        assert_eq!(
            languages["$defs"]["LanguageConfiguration"]["required"],
            serde_json::json!(["name"]),
        );
        let properties = &languages["$defs"]["LanguageConfiguration"]["properties"];
        assert_eq!(properties["comment-token"], properties["comment-tokens"]);
        assert!(properties["comment-token"].is_object());

        let snippets = read("snippets.toml.json")?;
        assert_eq!(
            snippets["$defs"]["Definition"]["required"],
            serde_json::json!(["name", "body"]),
        );
        Ok(())
    }
}
