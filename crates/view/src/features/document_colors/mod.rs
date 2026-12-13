//! Document colors state, request coordination, and lifecycle hooks.

mod presentation;
mod requests;
mod state;

pub use presentation::{request_color_presentations, ColorPresentationContext, ColorPresentations};
pub(crate) use requests::register_hooks;
pub use requests::DocumentColorsHandler;
pub use state::DocumentColorSwatches;
pub(crate) use state::DocumentColors;
