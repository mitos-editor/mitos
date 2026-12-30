use crate::__private::bindings::mitos::plugin::editor;
use crate::{Range, WorkingDirectory};
pub use editor::{Diagnostic, FilePosition, Location, Severity};

impl FilePosition {
    /// A location in a saved file directly in the tool's working directory.
    /// Both the line and the optional UTF-8 byte column start at one.
    pub fn new(
        directory: WorkingDirectory,
        file: impl Into<String>,
        line: u32,
        byte_column: Option<u32>,
    ) -> Self {
        Self {
            directory,
            file: file.into(),
            line,
            byte_column,
        }
    }
}

impl From<FilePosition> for Location {
    fn from(position: FilePosition) -> Self {
        Self::File(position)
    }
}

impl<T: Into<Range>> From<T> for Location {
    fn from(range: T) -> Self {
        Self::Document(range.into())
    }
}

impl Diagnostic {
    /// Report a finding in the current document or a saved file.
    /// Each batch must use just one kind of location.
    ///
    /// ```
    /// use mitos_plugin::{Diagnostic, FilePosition, Location, WorkingDirectory};
    /// let warning = Diagnostic::warning(0..4, "Unused name");
    /// assert!(matches!(warning.location, Location::Document(span) if span.end == 4));
    /// let file = FilePosition::new(WorkingDirectory::Current, "main.rs", 12, Some(5));
    /// let error = Diagnostic::error(file, "Unknown name");
    /// assert!(matches!(error.location, Location::File(pos) if pos.line == 12 && pos.byte_column == Some(5)));
    /// ```
    pub fn new(
        location: impl Into<Location>,
        severity: Severity,
        message: impl Into<String>,
    ) -> Self {
        Self {
            location: location.into(),
            severity,
            message: message.into(),
        }
    }

    /// Report an error in a document range or at a file position.
    pub fn error(location: impl Into<Location>, message: impl Into<String>) -> Self {
        Self::new(location, Severity::Error, message)
    }

    /// Report a warning in a document range or at a file position.
    pub fn warning(location: impl Into<Location>, message: impl Into<String>) -> Self {
        Self::new(location, Severity::Warning, message)
    }

    /// Report information in a document range or at a file position.
    pub fn info(location: impl Into<Location>, message: impl Into<String>) -> Self {
        Self::new(location, Severity::Info, message)
    }

    /// Report a hint in a document range or at a file position.
    pub fn hint(location: impl Into<Location>, message: impl Into<String>) -> Self {
        Self::new(location, Severity::Hint, message)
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
