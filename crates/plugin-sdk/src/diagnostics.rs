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

/// A named group of findings shared by commands and document hooks in this plugin.
#[derive(Clone, Copy)]
pub struct DiagnosticGroup(u8);

impl crate::Plugin {
    /// Reuse a name to replace the same findings. Each plugin can use up to 16 groups.
    pub fn diagnostics(&mut self, name: &str) -> DiagnosticGroup {
        let next = self.diagnostic_groups.len() as u8;
        let slot = *self
            .diagnostic_groups
            .entry(name.to_owned())
            .or_insert(next);
        assert!(slot < 16, "too many diagnostic groups");
        DiagnosticGroup(slot)
    }
}

pub struct Diagnostics<'a, C> {
    pub(crate) _context: &'a C,
    pub(crate) group: DiagnosticGroup,
}

impl<C> Diagnostics<'_, C> {
    pub fn set(&self, findings: &[Diagnostic]) -> crate::Result {
        editor::set_group_diagnostics(self.group.0, findings)
    }

    pub fn clear(&self) -> crate::Result {
        self.set(&[])
    }
}
