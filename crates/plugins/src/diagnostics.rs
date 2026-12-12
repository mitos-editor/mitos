use crate::Severity;

pub struct BufferFinding {
    pub start: usize,
    pub end: usize,
    pub severity: Severity,
    pub message: String,
}

pub struct FileFinding {
    pub file: String,
    pub line: usize,
    pub column: Option<usize>,
    pub severity: Severity,
    pub message: String,
}
