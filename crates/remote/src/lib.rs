//! Local control protocol shared by Mitos and its clients.
//!
//! Each connection carries one newline-terminated JSON request and reply.
//! Clients resolve paths before sending them. No editor command language or
//! shell is involved, and paths never need quoting inside other commands.

mod transport;
pub use transport::{call, Listener, MAX_REQUEST_BYTES};

use serde::{Deserialize, Serialize};
use std::{num::NonZeroUsize, path::PathBuf};

/// A file, optionally at a one-based line and grapheme column.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Location {
    pub path: PathBuf,
    pub line: Option<NonZeroUsize>,
    pub column: Option<NonZeroUsize>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Open(Location),
    /// Visit an open buffer. An exact character offset requires its version.
    Focus {
        buffer: String,
        version: Option<i32>,
        offset: Option<usize>,
    },
    Buffers {},
    Selection {
        #[serde(default)]
        text: bool,
    },
    Diagnostics {},
    Quicklist {},
    /// Activate an entry using its original location, including exact selections.
    JumpQuicklist {
        revision: u64,
        index: usize,
    },
    SetQuicklist {
        entries: Vec<Location>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Response {
    Opened(Buffer),
    Buffers(Vec<Buffer>),
    Selection {
        buffer: Buffer,
        primary: usize,
        ranges: Vec<SelectionRange>,
    },
    Diagnostics(Vec<Diagnostic>),
    Quicklist {
        revision: u64,
        current: Option<usize>,
        entries: Vec<QuicklistEntry>,
    },
    QuicklistSet {
        count: usize,
    },
    Error(String),
}

/// Buffer IDs are opaque and local to the lifetime of the editor.
#[derive(Debug, Serialize, Deserialize)]
pub struct Buffer {
    pub id: String,
    pub path: Option<PathBuf>,
    pub version: i32,
    pub modified: bool,
    pub language: Option<String>,
    pub current: bool,
}

/// Zero-based Unicode scalar offsets in the reported buffer version.
#[derive(Debug, Serialize, Deserialize)]
pub struct SelectionRange {
    pub anchor: usize,
    pub head: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Diagnostic {
    pub buffer: String,
    pub path: Option<PathBuf>,
    pub version: i32,
    pub line: usize,
    pub column: usize,
    pub start: usize,
    pub end: usize,
    pub severity: String,
    pub source: Option<String>,
    pub message: String,
}

/// A summary. Some entries only have an in-memory target or a line number.
#[derive(Debug, Serialize, Deserialize)]
pub struct QuicklistEntry {
    pub path: Option<PathBuf>,
    pub buffer: Option<String>,
    pub line: Option<usize>,
    pub column: Option<usize>,
}
