pub mod blame;
mod bufferline;
pub mod change_review;
pub mod completers;
mod completion;
pub(crate) mod debugger_stack;
pub(crate) mod debugger_variables;
mod document;
pub(crate) mod editor;
mod file_explorer;
mod gutter;
pub(crate) mod highlights;
mod icons;
pub(crate) mod image;
mod info;
mod layout;
mod list;
pub mod lsp;
mod markdown;
pub mod menu;
pub mod overlay;
mod panel;
mod pending;
pub mod picker;
pub mod popup;
pub mod prompt;
mod select;
mod sidebar;
pub(crate) mod spinner;
mod statusline;
pub(crate) use statusline::ACTIVITY_DELAY;
mod text;
mod text_decorations;

use crate::ui::completers::CompletionResult;
pub use completion::Completion;
pub use editor::EditorView;
pub(crate) use icons::icon_span;
pub(crate) use markdown::highlighted_code_block;
pub use markdown::Markdown;
pub use menu::Menu;
pub use panel::PopupBorder;
pub(crate) use pending::Pending;
pub use picker::{file_picker, Column as PickerColumn, FileLocation, FilePickerData, Picker};
pub use popup::Popup;
pub use prompt::{raw_regex_prompt, regex_prompt, search_prompt, Prompt, PromptEvent};
pub use select::Select;
pub use spinner::ProgressSpinners;
use std::path::PathBuf;
pub use text::Text;
use view::Editor;

pub fn prompt(
    cx: &mut crate::commands::Context,
    prompt: std::borrow::Cow<'static, str>,
    history_register: Option<char>,
    completion_fn: impl FnMut(&Editor, &str) -> CompletionResult + 'static,
    callback_fn: impl FnMut(&mut crate::compositor::Context, &str, PromptEvent) + 'static,
) {
    let mut prompt = Prompt::new(prompt, history_register, completion_fn, callback_fn);
    // Calculate the initial completion
    prompt.recalculate_completion(cx.editor);
    cx.push_layer(Box::new(prompt));
}

type FileExplorer = Picker<file_explorer::ExplorerItem, file_explorer::ExplorerData>;

pub fn file_explorer(root: PathBuf, editor: &Editor) -> Result<FileExplorer, std::io::Error> {
    file_explorer::picker(root, editor, false)
}

#[cfg(test)]
mod tests {
    use theme::Theme;

    pub(super) fn transparent_variant(parent: &str) -> (Theme, Theme) {
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join("themes");
        std::fs::create_dir(&themes).unwrap();
        std::fs::write(themes.join("parent.toml"), parent).unwrap();
        std::fs::write(
            themes.join("transparent.toml"),
            r#"inherits = "parent"
            "ui.background" = {}"#,
        )
        .unwrap();
        let loader = theme::Loader::new(loader::theme::Resources::new(vec![dir.path().into()]));
        (
            loader.load("parent").unwrap(),
            loader.load("transparent").unwrap(),
        )
    }
}
