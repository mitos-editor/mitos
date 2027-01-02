use loader::config::ConfigSources;
use loader::syntax::Resources;

use crate::syntax::{Loader, LoaderError};
use language_config::{Configuration, LanguageConfiguration};

/// Language configuration based on built-in languages.toml.
pub fn default_lang_config() -> Configuration {
    loader::config::default_lang_config()
        .try_into()
        .expect("Could not deserialize built-in languages.toml")
}

/// Language configuration loader based on built-in languages.toml.
pub fn default_lang_loader(resources: Resources) -> Loader {
    Loader::new(default_lang_config(), resources)
        .expect("Could not compile loader for default config")
}

#[derive(Debug)]
pub enum LanguageLoaderError {
    DeserializeError(toml::de::Error),
    ConfigError(toml::de::Error, String),
    LoaderError(LoaderError),
}

impl std::fmt::Display for LanguageLoaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DeserializeError(err) => write!(f, "Failed to parse language config: {err}"),
            Self::ConfigError(err, context) => {
                write!(f, "Failed to parse language config {context}: {err}")
            }
            Self::LoaderError(err) => write!(f, "Failed to compile language config: {err}"),
        }
    }
}

impl std::error::Error for LanguageLoaderError {}

/// Deserialize each language once, retaining its name in configuration errors.
pub fn parse_lang_config(mut value: toml::Value) -> Result<Configuration, LanguageLoaderError> {
    let languages = value
        .get_mut("language")
        .and_then(toml::Value::as_array_mut)
        .map(std::mem::take)
        .unwrap_or_default();
    let languages = languages
        .into_iter()
        .map(|language| {
            let context = language
                .get("name")
                .map(|name| format!("for language {name}"))
                .unwrap_or_else(|| "for unknown language".into());
            language
                .try_into()
                .map_err(|error| LanguageLoaderError::ConfigError(error, context))
        })
        .collect::<Result<Vec<LanguageConfiguration>, _>>()?;
    let mut config: Configuration = value
        .try_into()
        .map_err(|error| LanguageLoaderError::ConfigError(error, String::new()))?;
    config.language = languages;
    config.apply_global_language_servers();
    Ok(config)
}

/// Compile language configuration selected by the explicit source plan.
pub fn user_lang_loader(
    sources: &ConfigSources,
    resources: Resources,
) -> Result<Loader, LanguageLoaderError> {
    let config = parse_lang_config(
        sources
            .languages_with_defaults(resources.language_layers())
            .value
            .map_err(LanguageLoaderError::DeserializeError)?,
    )?;
    Loader::new(config, resources).map_err(LanguageLoaderError::LoaderError)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_layers_preserve_existing_keys_and_partial_overrides() {
        let base: toml::Value = toml::from_str(
            r#"
            [[language]]
            name = "example"
            scope = "source.example"
            file-types = ["example"]
            auto-format = true
            word-completion = { enable = true, trigger-length = 9 }
            language-servers = ["first", "second"]
            [language-server.first]
            command = "first"
            config = { "display-messages" = false, nested = { value = 1 } }
        "#,
        )
        .unwrap();
        let user: toml::Value = toml::from_str(
            r#"
            [[language]]
            name = "example"
            auto-format = false
            word-completion.enable = false
            path-completion = false
            rainbow-brackets = true
            auto-pairs = false
            workspace-lsp-roots = ["packages"]
            language-servers = []
        "#,
        )
        .unwrap();
        let merged = loader::config::migration::merge_languages(base, user);
        assert_eq!(
            merged["language-server"]["first"]["config"]["display-messages"].as_bool(),
            Some(false)
        );
        let config: Configuration = merged.try_into().unwrap();
        let language = &config.language[0];
        assert_eq!(language.auto_format, Some(false));
        assert_eq!(language.word_completion.unwrap().enable, Some(false));
        assert_eq!(
            language
                .word_completion
                .unwrap()
                .trigger_length
                .unwrap()
                .get(),
            9
        );
        assert_eq!(language.path_completion, Some(false));
        assert_eq!(language.rainbow_brackets, Some(true));
        assert!(language.auto_pairs.is_none());
        assert_eq!(
            language.workspace_lsp_roots.as_deref(),
            Some([std::path::PathBuf::from("packages")].as_slice())
        );
        assert!(language.language_servers.is_empty());
    }

    #[test]
    fn global_language_servers_append_once_and_respect_language_opt_out() {
        let value = toml::from_str(
            r#"
            global-language-servers = ["completion", "completion"]

            [[language]]
            name = "plain"
            scope = "source.plain"
            file-types = ["plain"]
            language-servers = ["lint"]

            [[language]]
            name = "duplicate"
            scope = "source.duplicate"
            file-types = ["dup"]
            language-servers = ["completion"]

            [[language]]
            name = "optout"
            scope = "source.optout"
            file-types = ["opt"]
            ignore-global-language-servers = true
        "#,
        )
        .unwrap();
        let config = parse_lang_config(value).unwrap();
        let names = |language: &str| {
            config
                .language
                .iter()
                .find(|entry| entry.language_id == language)
                .unwrap()
                .language_servers
                .iter()
                .map(|server| server.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("plain"), ["lint", "completion"]);
        assert_eq!(names("duplicate"), ["completion"]);
        assert!(names("optout").is_empty());
    }

    #[test]
    fn language_schema_rejects_new_editor_paths_and_unknown_feature_keys() {
        for setting in ["format.on-save = false", "word-completion.enabled = true"] {
            let invalid = format!("[[language]]\nname = 'example'\nscope = 'source.example'\nfile-types = ['example']\n{setting}");
            assert!(
                toml::from_str::<Configuration>(&invalid).is_err(),
                "{setting}"
            );
        }
        // Every built-in language must still deserialize with its existing keys.
        assert!(!default_lang_config().language.is_empty());
    }
}

#[cfg(test)]
mod language_server_tests {
    use super::*;
    use language_config::LanguageServerFeature;
    use std::path::Path;

    fn language(entries: &str) -> LanguageConfiguration {
        toml::from_str(&format!(
            r#"name = "example"
scope = "source.example"
file-types = ["example"]
language-servers = {entries}
"#
        ))
        .unwrap()
    }

    #[test]
    fn alternative_groups_round_trip_and_keep_per_candidate_feature_filters() {
        let config = language(
            r#"[
            "standalone",
            { alternatives = ["preferred", { name = "fallback", except-features = ["format"] }] },
            { name = "linter", only-features = ["diagnostics", "code-action"] },
        ]"#,
        );
        let groups = config.language_server_groups().collect::<Vec<_>>();
        assert_eq!(
            groups.iter().map(|group| group.len()).collect::<Vec<_>>(),
            [1, 2, 1]
        );
        assert_eq!(groups[1][0].name, "preferred");
        assert!(!groups[1][1].has_feature(LanguageServerFeature::Format));
        assert!(!groups[2][0].has_feature(LanguageServerFeature::Hover));
        let roundtrip: LanguageConfiguration =
            toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        assert_eq!(
            roundtrip
                .language_server_groups()
                .map(|group| group.len())
                .collect::<Vec<_>>(),
            [1, 2, 1]
        );
        assert!(!roundtrip.language_servers[2].has_feature(LanguageServerFeature::Format));
        let legacy = language(r#"["first", { name = "second", only-features = ["format"] }]"#);
        assert!(legacy
            .language_servers
            .iter()
            .all(|server| server.alternative_group.is_none()));
    }

    #[test]
    fn invalid_or_ambiguous_alternative_groups_are_rejected() {
        for entries in [
            r#"[{ alternatives = [] }]"#,
            r#"[{ alternatives = ["same", "same"] }]"#,
            r#"["same", { alternatives = ["same", "other"] }]"#,
            r#"[{ alternatives = [{ alternatives = ["nested"] }] }]"#,
            r#"[{ alternatives = ["first"], name = "ambiguous" }]"#,
            r#"[{ alternatives = [{ name = "first", unknown = true }] }]"#,
        ] {
            let text = format!("name = 'test'\nscope = 'source.test'\nfile-types = []\nlanguage-servers = {entries}");
            assert!(
                toml::from_str::<LanguageConfiguration>(&text).is_err(),
                "{entries}"
            );
        }
    }

    #[test]
    fn built_in_servers_are_defined_and_specialized_files_keep_their_language() {
        let config = default_lang_config();
        for language in &config.language {
            for server in &language.language_servers {
                assert!(
                    config.language_server.contains_key(&server.name),
                    "{}: {} is undefined",
                    language.language_id,
                    server.name
                );
            }
        }
        let loader = default_lang_loader(Resources::new(Vec::new()));
        for (path, expected) in [
            ("/etc/sudoers", "sudoers"),
            ("/etc/sudoers.tmp", "sudoers"),
            ("/private/etc/sudoers", "sudoers"),
            ("/etc/sudoers.d/admins", "sudoers"),
            ("/project/docs/page.mdx", "mdx"),
            ("/project/docs/page.md", "markdown"),
            ("/project/config.yaml", "yaml"),
            ("/project/shard.lock", "yaml"),
            ("/project/tools/mise.lock", "toml"),
            ("/project/tools/mise.local.lock", "toml"),
            ("/project/contracts/Forc.lock", "toml"),
            ("/project/build/image.pkr.hcl", "packer"),
            ("/project/build/values.pkrvars.hcl", "packer"),
            ("/project/build/main.hcl", "hcl"),
            ("/project/infra/main.tofu", "hcl"),
            ("/project/tools/build.sky", "starlark"),
            ("/project/editor.code-workspace", "jsonc"),
            ("/project/widget.tsrx", "ripple"),
            ("/home/user/.config/litecli/config", "ini"),
            ("/home/user/.myclirc", "ini"),
            ("/home/user/.config/mycli/myclirc", "ini"),
            ("/home/user/.config/pgcli/config", "ini"),
            ("/project/network/check.nse", "lua"),
            ("/project/tests/cli.bats", "bash"),
            ("/project/Kconfig", "kconfig"),
            ("/project/source/app.js.map", "json"),
            ("/project/source/library.edoc.in", "edoc"),
            ("/project/application.csproj.user", "xml"),
            ("/project/application.slnx", "xml"),
            ("/project/playbooks/deploy.yml", "ansible"),
            ("/project/roles/web/tasks/main.yaml", "ansible"),
            ("/project/roles/web/tasks/nested/install.yml", "ansible"),
            ("/project/.github/workflows/ci.yml", "github-action"),
        ] {
            let actual = loader
                .language_for_filename(Path::new(path))
                .map(|language| loader.language(language).config().language_id.as_str());
            assert_eq!(actual, Some(expected), "{path}");
        }
    }
}

#[cfg(test)]
mod error_tests {
    use super::*;

    #[test]
    fn invalid_language_retains_its_name_and_field_context() {
        let value = toml::from_str(
            r#"
            [[language]]
            name = 'good'
            scope = 'source.good'
            file-types = ['good']
            [[language]]
            name = 'broken'
            scope = 'source.broken'
            file-types = 42
        "#,
        )
        .unwrap();
        let error = parse_lang_config(value).unwrap_err().to_string();
        assert!(error.contains("for language \"broken\""), "{error}");
        assert!(error.contains("file-types"), "{error}");
        assert!(parse_lang_config(toml::from_str("other=1").unwrap()).is_err());
    }
}
