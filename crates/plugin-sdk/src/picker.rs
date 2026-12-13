use crate::__private::bindings::mitos::plugin::ui;

pub use ui::{PickerAction, PickerDetail, PickerItem, PickerTone};

/// A picker registered during plugin setup. Open it from a command callback.
#[derive(Clone)]
pub struct Picker {
    pub(crate) provider: String,
}

type Search = dyn FnMut(&crate::Context, &[String], &str) -> crate::Result<Vec<PickerItem>>;
type Accept = dyn FnMut(&crate::Context, &[String], &str) -> crate::Result<Option<PickerAction>>;

pub(crate) struct PickerCallbacks {
    pub search: Box<Search>,
    pub accept: Box<Accept>,
}
