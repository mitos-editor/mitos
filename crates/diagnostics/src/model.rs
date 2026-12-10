//! Diagnostic values and provider identities in document character coordinates.
use std::{fmt, sync::Arc};

use serde::{Deserialize, Serialize};
pub use stdx::range::Range;

/// Describes the severity level of a [`Diagnostic`].
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, Eq, PartialEq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum Severity {
    #[default]
    Hint,
    Info,
    Warning,
    Error,
}

#[derive(Debug, Eq, Hash, PartialEq, Clone, Deserialize, Serialize)]
pub enum NumberOrString {
    Number(i32),
    String(Box<str>),
}

#[derive(Debug, Clone)]
pub enum DiagnosticTag {
    Unnecessary,
    Deprecated,
}

/// Corresponds to [`lsp_types::Diagnostic`](https://docs.rs/lsp-types/0.94.0/lsp_types/struct.Diagnostic.html)
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub range: Range,
    // whether this diagnostic ends at the end of(or inside) a word
    pub ends_at_word: bool,
    pub starts_at_word: bool,
    pub zero_width: bool,
    pub line: usize,
    pub message: Box<str>,
    pub severity: Option<Severity>,
    pub code: Option<NumberOrString>,
    pub provider: DiagnosticProvider,
    pub tags: Vec<DiagnosticTag>,
    pub source: Option<Box<str>>,
    pub data: Option<serde_json::Value>,
    /// Optional information for full diagnostic inspection.
    pub details: Option<Arc<DiagnosticDetails>>,
}

/// The source of a diagnostic.
///
/// This type is cheap to clone: all data is either `Copy` or wrapped in an `Arc`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiagnosticProvider {
    Lsp {
        /// The ID of the language server which sent the diagnostic.
        server_id: LanguageServerId,
        /// An optional identifier under which diagnostics are managed by the client.
        ///
        /// `identifier` is a field from the LSP "Pull Diagnostics" feature meant to provide an
        /// optional "namespace" for diagnostics: a language server can respond to a diagnostics
        /// pull request with an identifier and these diagnostics should be treated as separate
        /// from push diagnostics. Rust-analyzer uses this feature for example to provide Cargo
        /// diagnostics with push and internal diagnostics with pull. The push diagnostics should
        /// not clear the pull diagnostics and vice-versa.
        identifier: Option<Arc<str>>,
    },
    /// Diagnostics from the built-in spellchecker.
    Spelling,
}

impl DiagnosticProvider {
    pub fn language_server_id(&self) -> Option<LanguageServerId> {
        match self {
            Self::Lsp { server_id, .. } => Some(*server_id),
            _ => None,
        }
    }
}

slotmap::new_key_type! {
    /// Generational identity shared by protocol clients and diagnostic providers.
    pub struct LanguageServerId;
}

impl fmt::Display for LanguageServerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl Diagnostic {
    #[inline]
    pub fn severity(&self) -> Severity {
        self.severity.unwrap_or(Severity::Warning)
    }
}

/// Additional diagnostic content retained independently of protocol clients.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiagnosticDetails {
    pub related_information: Vec<RelatedInformation>,
    pub documentation: Option<stdx::Url>,
    /// Optional full compiler output supplied in the server's diagnostic data.
    pub rendered: Option<Box<str>>,
}

/// A related message at the server's last reported position in another resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedInformation {
    /// Preserve all URI schemes, including resources the editor cannot open.
    pub uri: stdx::Url,
    /// Line and encoded-column positions, not offsets in the primary document.
    pub range: Range<editor_core::Position>,
    pub offset_encoding: editor_core::OffsetEncoding,
    pub message: Box<str>,
}
