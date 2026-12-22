//! Interactive motions can preview labels and respond to one key at a time.

use crate::__private::bindings::mitos::plugin::registry;

pub use crate::__private::bindings::exports::mitos::plugin::motions::{
    Edge, Jump, Key, Label, LineMotion, Outcome, Preview, Viewport,
};
pub use registry::CharMotion;

/// Options for a motion registered with [`Plugin::motion`](crate::Plugin::motion).
pub struct Motion(pub(crate) registry::Motion);

impl Motion {
    /// Use a built-in character motion when more than one selection is active.
    pub fn multi_selection(&mut self, fallback: CharMotion) -> &mut Self {
        self.0.multi_selection = Some(fallback);
        self
    }
}
