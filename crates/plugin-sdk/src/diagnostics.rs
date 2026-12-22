use crate::__private::bindings::mitos::plugin::editor;
use crate::Range;
pub use editor::{Diagnostic, FilePosition, Location, Severity};

impl Diagnostic {
    fn document(range: impl Into<Range>, severity: Severity, message: impl Into<String>) -> Self {
        Self {
            location: Location::Document(range.into()),
            severity,
            message: message.into(),
        }
    }

    /// Report an error in a document range.
    pub fn error(range: impl Into<Range>, message: impl Into<String>) -> Self {
        Self::document(range, Severity::Error, message)
    }

    /// Report a warning in a document range.
    pub fn warning(range: impl Into<Range>, message: impl Into<String>) -> Self {
        Self::document(range, Severity::Warning, message)
    }

    /// Report information in a document range.
    pub fn info(range: impl Into<Range>, message: impl Into<String>) -> Self {
        Self::document(range, Severity::Info, message)
    }

    /// Report a hint in a document range.
    pub fn hint(range: impl Into<Range>, message: impl Into<String>) -> Self {
        Self::document(range, Severity::Hint, message)
    }
}
