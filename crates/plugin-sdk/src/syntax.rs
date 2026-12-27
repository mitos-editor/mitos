use crate::{__private::bindings::mitos::plugin::syntax, Result};
pub use syntax::{SyntaxMatch, SyntaxNode, SyntaxTag};

/// A resource borrowed for the duration of this callback.
pub struct Syntax<'a, C> {
    pub(crate) _context: &'a C,
}

impl Syntax<'_, crate::CommandContext> {
    /// Match a regular expression inside named nodes in saved workspace files.
    /// Pass workspace-relative paths. Only available once per command in a trusted workspace.
    pub fn search_files(
        &self,
        paths: &[String],
        kinds: &[&str],
        pattern: &str,
    ) -> Result<Vec<SyntaxMatch>> {
        let kinds = kinds
            .iter()
            .map(|kind| (*kind).to_owned())
            .collect::<Vec<_>>();
        syntax::search_files(paths, &kinds, pattern)
    }

    /// Find the innermost matching declaration around the primary cursor.
    pub fn tag_at_cursor(&self, kind: &str, name_pattern: &str) -> Result<Option<SyntaxTag>> {
        syntax::tag_at_cursor(kind, name_pattern)
    }
}

impl<C> Syntax<'_, C> {
    /// Read nodes of one kind inside a range, in document order.
    pub fn nodes(&self, kind: &str, span: impl Into<crate::Range>) -> Result<Vec<SyntaxNode>> {
        syntax::nodes(kind, span.into())
    }

    /// Read named syntax nodes at a character offset, innermost first.
    pub fn path(&self, offset: u32) -> Result<Vec<SyntaxNode>> {
        syntax::syntax_path(offset)
    }
}
