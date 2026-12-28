//! Terminal presentation of shared navigation results.
use view::features::navigation::{NavigationKind, NavigationUpdate};

use crate::compositor::{Compositor, Context};

pub fn show(cx: &mut Context, compositor: &mut Compositor, update: NavigationUpdate) {
    let title = match update.kind() {
        NavigationKind::Declaration => "Declarations",
        NavigationKind::Definition => "Definitions",
        NavigationKind::TypeDefinition => "Type Definitions",
        NavigationKind::Implementation => "Implementations",
        NavigationKind::References | NavigationKind::SelectReferences => "References",
    };
    if let Some(locations) = update.resolve(cx.editor) {
        crate::smooth_scroll::animate(cx, |editor| {
            crate::commands::lsp::goto_impl(title, editor, compositor, locations)
        });
    }
}
