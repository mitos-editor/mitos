use crate::Severity;

/// A half-open character range in the invocation's document snapshot.
pub struct BufferFinding {
    pub start: usize,
    pub end: usize,
    pub severity: Severity,
    pub message: String,
}

/// A finding for a saved file. The line and optional UTF-8 byte column are one-based.
pub struct FileFinding {
    pub file: String,
    pub line: usize,
    pub byte_column: Option<usize>,
    pub severity: Severity,
    pub message: String,
}
