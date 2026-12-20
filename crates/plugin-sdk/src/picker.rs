use crate::__private::bindings::mitos::plugin::ui;

pub use ui::{FileTarget, PickerAction, PickerDetail, PickerItem, PickerTone};

impl PickerItem {
    /// Create a row without secondary labels.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            details: Vec::new(),
        }
    }
}

impl PickerAction {
    /// Visit a workspace file at an optional one-based line.
    pub fn open_file(path: impl Into<String>, line: Option<u32>) -> Self {
        Self::OpenFile(FileTarget {
            path: path.into(),
            line,
        })
    }
}

/// A picker registered during plugin setup. Open it from a command callback.
#[derive(Clone)]
pub struct Picker {
    pub(crate) provider: String,
}

type Search = dyn FnMut(&crate::PickerContext, &[String], &str) -> crate::Result<Vec<PickerItem>>;
type Accept =
    dyn FnMut(&crate::PickerContext, &[String], &str) -> crate::Result<Option<PickerAction>>;

pub(crate) struct PickerCallbacks {
    pub search: Box<Search>,
    pub accept: Box<Accept>,
}
