use crate::__private::bindings::mitos::plugin::editor;
use crate::{CommandContext, Result};
pub use editor::{DocumentInfo, Position, Range, TextEdit};

impl From<std::ops::Range<u32>> for Range {
    fn from(range: std::ops::Range<u32>) -> Self {
        Self {
            start: range.start,
            end: range.end,
        }
    }
}

impl TextEdit {
    /// Replace a character range. Use an empty range for insertion or empty text for deletion.
    pub fn new(range: impl Into<Range>, text: impl Into<String>) -> Self {
        Self {
            range: range.into(),
            text: text.into(),
        }
    }
}

/// A resource borrowed for the duration of this callback.
pub struct Document<'a, C> {
    pub(crate) _context: &'a C,
}

impl<C> Document<'_, C> {
    /// Read the invocation's language and filename without copying document text.
    pub fn info(&self) -> Option<DocumentInfo> {
        editor::document_metadata()
    }

    /// Read the document text as it was at the start of this invocation.
    pub fn contents(&self) -> Result<String> {
        editor::document_text()
    }

    /// Read a half-open range of character offsets.
    pub fn text(&self, range: impl Into<Range>) -> Result<String> {
        editor::text(range.into())
    }

    /// The whole snapshot in character offsets, including line endings.
    /// This also works when the text exceeds the limit for [Self::contents].
    pub fn range(&self) -> Result<Range> {
        editor::document_range()
    }

    /// The character range of a zero-based line, excluding its line ending.
    /// Pass it to [Self::text] to read exactly the same text as [Self::line].
    pub fn line_range(&self, index: u32) -> Result<Range> {
        editor::line_range(index)
    }

    /// Read one zero-based line without its line ending.
    pub fn line(&self, index: u32) -> Result<String> {
        editor::line(index)
    }

    /// Count lines, including any final empty line.
    pub fn line_count(&self) -> Result<u32> {
        editor::line_count()
    }

    /// Convert a character offset to a zero-based line and character column.
    pub fn position(&self, offset: u32) -> Result<Position> {
        editor::position_at(offset)
    }

    /// Convert a zero-based line and character column to an offset.
    pub fn offset(&self, position: Position) -> Result<u32> {
        editor::offset_at(position)
    }
}

impl Document<'_, CommandContext> {
    /// Read the data attached by this plugin. Fails if the document has no such data.
    pub fn data<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(&editor::document_data()?).map_err(|error| error.to_string())
    }

    /// After a successful submission, allow closing this draft without a save prompt.
    /// The editor keeps the text and undo history. Later edits need saving again.
    pub fn mark_submitted(&self) -> Result {
        editor::mark_submitted()
    }

    /// Read the line containing the primary cursor, without the line ending.
    pub fn line_at_cursor(&self) -> Result<String> {
        self.line(self.position(editor::cursor()?)?.line)
    }

    /// Read the same inner word as the editor's word text object.
    pub fn word_at_cursor(&self) -> Result<String> {
        editor::word_at_cursor()
    }

    /// Queue ordered, non-overlapping edits to the snapshot in one undo step.
    pub fn edit(&self, edits: &[TextEdit]) -> Result {
        editor::edit(edits)
    }
}
