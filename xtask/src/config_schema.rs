//! Generate the schemas distributed alongside each release.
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
        ("config.toml", schema_for!(term::config::ConfigRaw)),
        ("languages.toml", schema_for!(Languages)),
        ("snippets.toml", loader::snippets::schema()),
        ("plugin.toml", plugins::manifest_schema()),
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
    fn whitespace_reference_matches_the_editor_schema() {
        let config = serde_json::to_value(schema_for!(term::config::ConfigRaw)).unwrap();
        let docs = include_str!("../../book/src/configuration.md");
        let (_, section) = docs.split_once("### `[editor.whitespace]`").unwrap();
        let mut rows = BTreeMap::new();
        for row in section
            .trim_start()
            .lines()
            .take_while(|line| line.starts_with('|'))
            .skip(2)
        {
            let mut cells = row.split('|').skip(1).map(str::trim);
            let key = cells.next().unwrap().trim_matches('`');
            let default = cells.nth(1).unwrap();
            assert!(
                rows.insert(key, default).is_none(),
                "duplicate whitespace.{key}"
            );
        }

        // A setting can take a literal or a nested table, as with whitespace.render.
        let mut check = |key: &str, field: &Value| {
            let documented = rows
                .remove(key)
                .unwrap_or_else(|| panic!("missing editor.whitespace.{key}"));
            let default = &field["default"];
            if default.is_string() || default.is_number() || default.is_boolean() {
                assert_eq!(
                    documented,
                    format!("`{default}`"),
                    "editor.whitespace.{key}"
                );
            }
        };
        let editor = table(&config, &config["properties"]["editor"]).unwrap();
        let whitespace = table(&config, &editor["whitespace"]).unwrap();
        for (name, field) in whitespace {
            if let Some(fields) = table(&config, field) {
                for (child, option) in fields {
                    check(&format!("{name}.{child}"), option);
                }
            }
            if !field["default"].is_object() {
                check(name, field);
            }
        }
        assert!(rows.is_empty(), "unknown whitespace options: {rows:?}");
    }

    fn table<'a>(
        schema: &'a Value,
        field: &'a Value,
    ) -> Option<&'a serde_json::Map<String, Value>> {
        if let Some(reference) = field["$ref"].as_str() {
            return table(
                schema,
                schema.pointer(reference.strip_prefix('#')?).unwrap(),
            );
        }
        if let Some(variants) = field["anyOf"].as_array() {
            return variants.iter().find_map(|variant| table(schema, variant));
        }
        field["properties"].as_object()
    }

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

        let plugin = read("plugin.toml.json")?;
        assert_eq!(plugin["properties"]["manifest-version"]["const"], 1);
        assert_eq!(plugin["properties"]["api-version"]["deprecated"], true);
        let version = &plugin["properties"]["version"];
        assert!(version["anyOf"]
            .as_array()
            .unwrap()
            .iter()
            .any(|variant| variant["$ref"] == "#/$defs/SemVer"));
        assert!(plugin["$defs"]["SemVer"]["pattern"].is_string());
        assert_eq!(plugin["additionalProperties"], false);
        let assets = &plugin["$defs"]["Contributions"];
        assert_eq!(assets["additionalProperties"], false);
        for key in ["themes", "languages"] {
            assert_eq!(assets["properties"][key]["type"], "boolean");
        }
        Ok(())
    }
}
