use crate::{__private::bindings::mitos::plugin::syntax, Result};
pub use syntax::{SyntaxNode, SyntaxTag};

/// A resource borrowed for the duration of this callback.
pub struct Syntax<'a, C> {
    pub(crate) _context: &'a C,
}

impl<C> Syntax<'_, C> {
    /// Find the innermost matching declaration around the primary cursor.
    pub fn tag_at_cursor(&self, kind: &str, name_pattern: &str) -> Result<Option<SyntaxTag>> {
        syntax::tag_at_cursor(kind, name_pattern)
    }

    /// Read named syntax nodes at a character offset, innermost first.
    pub fn path(&self, offset: u32) -> Result<Vec<SyntaxNode>> {
        syntax::syntax_path(offset)
    }
}
