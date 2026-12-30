use crate::__private::bindings::mitos::plugin::ui;

pub use ui::{FileTarget, Page, PickerAction, PickerDetail, PickerItem, PickerTone};

impl PickerItem {
    /// Create a row without secondary labels.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            details: Vec::new(),
            cells: Vec::new(),
            preview: None,
            actions: Vec::new(),
            location: None,
        }
    }
    pub fn column(mut self, text: impl Into<String>) -> Self {
        self.cells.push(text.into());
        self
    }
    pub fn preview(mut self, text: impl Into<String>) -> Self {
        self.preview = Some(text.into());
        self
    }
    pub fn action(mut self, title: impl Into<String>, action: PickerAction) -> Self {
        self.actions.push((title.into(), action));
        self
    }
    pub fn location(mut self, path: impl Into<String>, line: Option<u32>) -> Self {
        self.location = Some(FileTarget {
            path: path.into(),
            line,
        });
        self
    }
    pub fn detail(mut self, text: impl Into<String>, tone: PickerTone) -> Self {
        self.details.push(PickerDetail {
            text: text.into(),
            tone,
        });
        self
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
    pub(crate) columns: Vec<String>,
    pub(crate) preview: bool,
    pub(crate) provider: String,
}

type Search = dyn FnMut(&crate::PickerContext, &[String], &str) -> crate::Result<Page>;
type Accept =
    dyn FnMut(&crate::PickerContext, &[String], &str) -> crate::Result<Option<PickerAction>>;

pub(crate) struct PickerCallbacks {
    pub search: Box<Search>,
    pub accept: Box<Accept>,
}

impl Page {
    pub fn new(items: impl IntoIterator<Item = PickerItem>) -> Self {
        Self {
            items: items.into_iter().collect(),
            has_more: false,
        }
    }
    pub fn has_more(mut self, more: bool) -> Self {
        self.has_more = more;
        self
    }
}

impl Picker {
    pub fn columns(mut self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.columns = names.into_iter().map(Into::into).collect();
        self
    }
    pub fn preview(mut self) -> Self {
        self.preview = true;
        self
    }
}
