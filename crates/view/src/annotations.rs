use editor_core::{Assoc, ChangeSet};
use text_layout::text_annotations::InlineAnnotation;

pub mod diagnostics;
pub mod inline_completion;

/// Keep each ordered layer attached to its original text when an edit starts at an anchor.
pub(crate) fn map_inline(annotations: &mut [InlineAnnotation], changes: &ChangeSet) {
    changes.update_positions(
        annotations
            .iter_mut()
            .map(|annotation| (&mut annotation.char_idx, Assoc::After)),
    );
}
