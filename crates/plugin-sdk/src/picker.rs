use crate::{__private::bindings::mitos::plugin::ui, Preview, Response};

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

/// A title and optional behavior for a single fixed or dynamic picker.
///
/// Pass a title alone to [crate::Ui::pick] or [crate::Ui::open_picker] for the defaults.
///
/// ```
/// use mitos_plugin::{PickerOptions, Plugin, Preview};
/// fn setup(editor: &mut Plugin) {
///     let select = editor.response(|ctx, id| ctx.ui().message(id));
///     editor.command("files", "Browse files", move |ctx, _| {
///         let options = PickerOptions::new("Files").preview(Preview::Files).on_select(select);
///         ctx.ui().pick(options, [])
///     });
/// }
/// ```
pub struct PickerOptions {
    placement: ui::PickerPlacement,
    title: String,
    options: ui::PickerOptions,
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
            placement: ui::PickerPlacement::Overlay,
            options: ui::PickerOptions {
                preview: None,
                select: None,
                actions: vec![],
            },
        }
    }

    /// Keep the picker beside the document after selecting a row.
    /// Sidebars support row actions but have no preview pane.
    pub fn sidebar(mut self) -> Self {
        self.placement = ui::PickerPlacement::Sidebar;
        self
    }

    /// Choose how to preview the selected row.
    pub fn preview(mut self, preview: Preview) -> Self {
        self.options.preview = Some(preview);
        self
    }

    /// Handle Enter with the row ID. Split keys still use the row's original action.
    pub fn on_select(mut self, handler: Response) -> Self {
        self.options.select = Some(handler.0);
        self
    }

    /// Add a menu action to every row. Each of the eight possible actions needs a unique title.
    pub fn action(mut self, title: impl Into<String>, handler: Response) -> Self {
        self.options.actions.push((title.into(), handler.0));
        self
    }

    pub(crate) fn show(
        self,
        columns: Vec<String>,
        preview: bool,
        source: ui::PickerSource,
    ) -> crate::Result {
        let spec = ui::PickerSpec {
            placement: self.placement,
            title: self.title,
            columns,
            preview,
            source,
        };
        ui::open_picker_with_options(&spec, &self.options)
    }
}
