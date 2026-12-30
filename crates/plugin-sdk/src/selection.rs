use crate::__private::bindings::mitos::plugin::editor;
use crate::{CommandContext, Result};
pub use editor::{Selection, SelectionRange};

impl Selection {
    /// A single directional range. Equal endpoints create an empty cursor.
    pub fn single(anchor: u32, head: u32) -> Self {
        Self {
            ranges: vec![SelectionRange { anchor, head }],
            primary: 0,
        }
    }
}

/// A resource borrowed for the duration of this callback.
pub struct Selections<'a, C> {
    pub(crate) _context: &'a C,
}

impl<C> Selections<'_, C> {
    /// All original ranges, including empty cursors, and the primary index.
    pub fn get(&self) -> Result<Selection> {
        editor::get_selection()
    }

    /// The primary cursor's character offset, accounting for grapheme boundaries.
    pub fn cursor(&self) -> Result<u32> {
        editor::cursor()
    }

    /// The primary cursor's zero-based line and character column.
    pub fn cursor_position(&self) -> Result<crate::Position> {
        editor::position_at(self.cursor()?)
    }
}

impl Selections<'_, CommandContext> {
    /// Queue a selection change in the original document.
    pub fn set(&self, selection: &Selection) -> Result {
        editor::set_selection(selection)
    }

    /// Return the nonempty selections in document order.
    pub fn texts(&self) -> Result<Vec<String>> {
        editor::selected_texts()
    }

    /// Queue one replacement per nonempty selection, in the order returned by [Self::texts].
    pub fn replace(&self, replacements: &[String]) -> Result {
        editor::replace_selections(replacements)
    }

    /// Transform each nonempty selection. Mitos applies the changes as one undo step.
    pub fn transform(&self, mut transform: impl FnMut(&str) -> String) -> Result {
        let replacements: Vec<_> = self.texts()?.iter().map(|text| transform(text)).collect();
        self.replace(&replacements)
    }
}
