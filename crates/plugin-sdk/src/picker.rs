pub use crate::__private::bindings::exports::mitos::plugin::callbacks::PickerSelection;
use crate::{__private::bindings::mitos::plugin::ui, Preview};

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
    pub(crate) provider: String,
}

/// One request for rows in a dynamic picker.
#[derive(Clone, Copy, Debug)]
pub struct PickerQuery<'a> {
    /// Current search text, initially empty.
    pub text: &'a str,
    /// Zero-based page of results for this text.
    pub page: u32,
}

type Search = dyn FnMut(&crate::PickerContext, &[String], PickerQuery<'_>) -> crate::Result<Page>;
type Accept =
    dyn FnMut(&crate::PickerContext, &PickerSelection) -> crate::Result<Option<PickerAction>>;

/// A private callback for Enter or a picker menu action.
#[derive(Clone, Copy)]
pub struct PickerHandler(pub(crate) u32);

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
}

/// A title and optional behavior for a single fixed or dynamic picker.
///
/// Pass a title alone to [crate::Ui::pick] or [crate::Ui::open_picker] for the defaults.
///
/// ```
/// use mitos_plugin::{PickerOptions, Plugin, Preview};
/// fn setup(editor: &mut Plugin) {
///     let select = editor.picker_action(|ctx, row| ctx.ui().message(&row.id));
///     editor.command("files", "Browse files", move |ctx, _| {
///         let options = PickerOptions::new("Files").preview(Preview::Files).on_select(select);
///         ctx.ui().pick(options, [])
///     });
/// }
/// ```
pub struct PickerOptions {
    title: String,
    preview: Option<Preview>,
    select: Option<u32>,
    actions: Vec<(String, u32)>,
}

impl<T: Into<String>> From<T> for PickerOptions {
    fn from(title: T) -> Self {
        Self::new(title)
    }
}

impl PickerOptions {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            preview: None,
            select: None,
            actions: vec![],
        }
    }

    /// Choose how to preview the selected row.
    pub fn preview(mut self, preview: Preview) -> Self {
        self.preview = Some(preview);
        self
    }

    /// Handle Enter with the selected row and picker arguments. Split keys still use the row's original action.
    pub fn on_select(mut self, handler: PickerHandler) -> Self {
        self.select = Some(handler.0);
        self
    }

    /// Add a menu action to every row. Each of the eight possible actions needs a unique title.
    pub fn action(mut self, title: impl Into<String>, handler: PickerHandler) -> Self {
        self.actions.push((title.into(), handler.0));
        self
    }

    pub(crate) fn show(self, columns: Vec<String>, source: ui::PickerSource) -> crate::Result {
        let preview = self.preview.or_else(|| match &source {
            ui::PickerSource::Items(rows) if rows.iter().any(|row| row.item.preview.is_some()) => {
                Some(Preview::Text)
            }
            _ => None,
        });
        ui::open_picker(&ui::PickerSpec {
            title: self.title,
            source,
            columns,
            preview,
            select: self.select,
            actions: self.actions,
        })
    }
}
