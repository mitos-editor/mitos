//! Parse and compose user and workspace layers without filesystem effects.
use super::{keymaps::resolve_keymaps, Config, ConfigRaw, EditorSettings};
use loader::config::migration;
use std::{collections::BTreeMap, fmt::Display, io::Error as IOError};
use toml::de::Error as TomlError;

#[derive(Debug)]
pub enum ConfigLoadError {
    BadConfig(TomlError),
    Error(IOError),
}

impl Default for ConfigLoadError {
    fn default() -> Self {
        ConfigLoadError::Error(IOError::new(std::io::ErrorKind::NotFound, "place holder"))
    }
}

impl Display for ConfigLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigLoadError::BadConfig(err) => err.fmt(f),
            ConfigLoadError::Error(err) => err.fmt(f),
        }
    }
}

pub(super) fn parse_source(source: &str) -> Result<ConfigRaw, ConfigLoadError> {
    let mut value = toml::from_str(source).map_err(ConfigLoadError::BadConfig)?;
    migration::config(&mut value).map_err(ConfigLoadError::BadConfig)?;
    value.try_into().map_err(ConfigLoadError::BadConfig)
}

fn settings_from_sources(
    global_editor: Option<toml::Value>,
    global_terminal: Option<toml::Value>,
    mut local_editor: Option<toml::Value>,
    local_terminal: Option<toml::Value>,
) -> Result<EditorSettings, ConfigLoadError> {
    let table = || toml::Value::Table(Default::default());
    // Permission to keep plaintext drafts belongs to the user configuration.
    if let Some(files) = local_editor
        .as_mut()
        .and_then(|editor| editor.get_mut("files"))
        .and_then(toml::Value::as_table_mut)
    {
        files.remove("recover-unsaved");
    }
    let mut editor = migration::merge(
        global_editor.unwrap_or_else(table),
        local_editor.unwrap_or_else(table),
    );
    let terminal = migration::merge(
        global_terminal.unwrap_or_else(table),
        local_terminal.unwrap_or_else(table),
    );
    if let Some(editor) = editor.as_table_mut() {
        editor.insert("terminal".into(), terminal);
    }
    editor.try_into().map_err(ConfigLoadError::BadConfig)
}

/// Installation instructions from the user file, separate from a plugin's own settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSource {
    pub repository: String,
    pub version: Option<String>,
}

impl Config {
    /// Sync and update read only the selected user file, never a workspace.
    pub fn plugin_sources(source: &str) -> Result<BTreeMap<String, PluginSource>, ConfigLoadError> {
        let config = parse_source(source)?;
        let sources = config
            .plugins
            .iter()
            .filter_map(|(id, plugin)| {
                Some((
                    id.clone(),
                    PluginSource {
                        repository: plugin.source.clone()?,
                        version: plugin.version.clone(),
                    },
                ))
            })
            .collect();
        Self::from_layers(Ok(config), Ok(ConfigRaw::default()))?;
        Ok(sources)
    }

    pub fn editor_settings(&self) -> EditorSettings {
        EditorSettings {
            editor: self.editor.clone(),
            terminal: self.terminal.clone(),
        }
    }

    pub fn load(
        global: Result<&String, ConfigLoadError>,
        local: Result<String, ConfigLoadError>,
    ) -> Result<Config, ConfigLoadError> {
        Self::from_layers(
            global.and_then(|source| parse_source(source)),
            local.and_then(|source| parse_source(&source)),
        )
    }

    pub(super) fn from_layers(
        global: Result<ConfigRaw, ConfigLoadError>,
        local: Result<ConfigRaw, ConfigLoadError>,
    ) -> Result<Config, ConfigLoadError> {
        use serde::de::Error as _;

        // Only the user file can supply plugin settings, even in a trusted workspace.
        let mut plugin_settings = BTreeMap::new();
        if let Ok(config) = &global {
            for (id, plugin) in &config.plugins {
                let invalid = |reason: &str| {
                    ConfigLoadError::BadConfig(TomlError::custom(format!("plugins.{id}: {reason}")))
                };
                if !plugins::is_package_name(id) {
                    return Err(invalid("invalid plugin name"));
                }
                if plugin.version.is_some() && plugin.source.is_none() {
                    return Err(invalid("version requires a source"));
                }
                let json = serde_json::to_string(&plugin.settings)
                    .map_err(|error| invalid(&error.to_string()))?;
                if json.len() > 64 * 1024 {
                    return Err(invalid("settings exceed 64 KiB"));
                }
                plugin_settings.insert(id.clone(), json.into());
            }
        }
        let (mut global, local) = match (global, local) {
            (Ok(global), Ok(local)) => (global, local),
            // A malformed layer wins over an unavailable layer; local errors win ties.
            (_, Err(ConfigLoadError::BadConfig(err)))
            | (Err(ConfigLoadError::BadConfig(err)), _) => {
                return Err(ConfigLoadError::BadConfig(err));
            }
            (Ok(config), Err(_)) | (Err(_), Ok(config)) => (config, ConfigRaw::default()),
            (Err(err), Err(_)) => return Err(err),
        };
        let mut settings =
            settings_from_sources(global.editor, global.terminal, local.editor, local.terminal)?;
        settings.editor.plugin_settings = plugin_settings;
        if let Some(local_commands) = local.commands {
            if let Some(global_commands) = &mut global.commands {
                global_commands.merge(local_commands);
            } else {
                global.commands = Some(local_commands);
            }
        }
        if let Some(commands) = global.commands {
            settings.editor.commands = commands.into_custom_commands();
        }
        for keys in global.keys.iter().chain(local.keys.iter()) {
            keys.validate_commands(&settings.editor.commands)
                .map_err(ConfigLoadError::BadConfig)?;
        }
        let (keys, component_keys) = resolve_keymaps(global.keys.into_iter().chain(local.keys));
        Ok(Config {
            theme: local.theme.or(global.theme),
            keys,
            component_keys,
            editor: settings.editor,
            terminal: settings.terminal,
        })
    }
}
