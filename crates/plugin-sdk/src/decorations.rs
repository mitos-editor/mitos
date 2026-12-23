use crate::__private::bindings::mitos::plugin::editor;
use crate::{Plugin, Range, Result};
pub use editor::Decoration;

impl Decoration {
    /// Hide a single-line range except on lines with a cursor.
    pub fn conceal(span: impl Into<Range>) -> Self {
        Self {
            kind: editor::DecorationKind::Conceal,
            span: span.into(),
            scope: String::new(),
            text: String::new(),
        }
    }

    /// Show a label in place of a range without changing the document.
    pub fn replace(span: impl Into<Range>, text: &str) -> Self {
        Self {
            kind: editor::DecorationKind::Replace,
            text: text.into(),
            ..Self::conceal(span)
        }
    }

    pub fn highlight(span: impl Into<Range>, scope: &str) -> Self {
        Self {
            kind: editor::DecorationKind::Highlight,
            span: span.into(),
            scope: scope.into(),
            text: String::new(),
        }
    }
    pub fn virtual_text(offset: u32, text: &str, scope: &str) -> Self {
        Self {
            kind: editor::DecorationKind::VirtualText,
            span: (offset..offset).into(),
            scope: scope.into(),
            text: text.into(),
        }
    }
    pub fn gutter(offset: u32, marker: char, scope: &str) -> Self {
        Self {
            kind: editor::DecorationKind::Gutter,
            span: (offset..offset).into(),
            scope: scope.into(),
            text: marker.to_string(),
        }
    }
}

/// A group of decorations that can be replaced without clearing other groups.
#[derive(Clone, Copy)]
pub struct Layer(pub(crate) u8);

impl Plugin {
    /// Reuse a name to get the same layer. Each plugin can use up to 16 layers.
    pub fn decorations(&mut self, name: &str) -> Layer {
        let next = self.layers.len() as u8;
        let slot = *self.layers.entry(name.to_owned()).or_insert(next);
        assert!(slot < 16, "too many decoration layers");
        Layer(slot)
    }
}

pub struct Decorations<'a, C> {
    pub(crate) _context: &'a C,
    pub(crate) layer: Layer,
}
impl<C> Decorations<'_, C> {
    pub fn set(&self, items: &[Decoration]) -> Result {
        editor::set_decorations(self.layer.0, items)
    }
    pub fn clear(&self) -> Result {
        self.set(&[])
    }
}
