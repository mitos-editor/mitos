//! Serializable clipboard settings. Runtime services live alongside this module.

use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Command {
    pub(super) command: Cow<'static, str>,
    #[serde(default)]
    pub(super) args: Cow<'static, [Cow<'static, str>]>,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct CommandProvider {
    pub(super) yank: Command,
    pub(super) paste: Command,
    pub(super) yank_primary: Option<Command>,
    pub(super) paste_primary: Option<Command>,
}

#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
#[allow(clippy::large_enum_variant)]
/// Configured provider choice; execution belongs to a `ClipboardBackend`.
#[cfg_attr(
    all(feature = "json-schema", not(windows)),
    schemars(transform = include_windows_provider)
)]
pub enum ClipboardProvider {
    Pasteboard,
    Wayland,
    XClip,
    XSel,
    Win32Yank,
    Tmux,
    #[cfg(windows)]
    Windows,
    Termux,
    Termcode,
    Custom(CommandProvider),
    None,
}

// Release schemas describe the settings used on every supported platform.
#[cfg(all(feature = "json-schema", not(windows)))]
fn include_windows_provider(schema: &mut schemars::Schema) {
    *schema = schemars::json_schema!({
        "anyOf": [std::mem::take(schema), {"const": "windows"}],
    });
}

impl Default for ClipboardProvider {
    fn default() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            super::native::default_provider()
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self::None
        }
    }
}

impl ClipboardProvider {
    /// Select a default when the frontend can write OSC 52 clipboard sequences.
    /// Native providers retain their platform precedence, including terminal-specific
    /// detection; OSC 52 is the fallback when native access is unavailable.
    pub fn default_for_terminal() -> Self {
        match Self::default() {
            Self::None => Self::Termcode,
            provider => provider,
        }
    }
}
