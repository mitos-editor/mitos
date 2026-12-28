use super::{navigation::push_jump, Context};
use crate::ui::lsp::{symbol_kind_icon_name, symbol_kind_scope};
use crate::{
    compositor::Compositor,
    job::Callback,
    ui::{self, overlay::overlaid, FileLocation, Picker, Popup, PromptEvent},
};
use editor_core::Selection;
use futures_util::FutureExt;
use language_config::LanguageServerFeature;
use lsp_client::{lsp, util::lsp_range_to_range, OffsetEncoding};
use std::path::Path;
use stdx::path;
use stdx::rope::RopeExt as _;
use theme::icons::ICONS;
use theme::Theme;
use tui::{
    text::{Line, Span},
    widgets::{Cell, Row},
};
use view::{
    action::Action as CodeActionItem,
    align_view,
    editor::Action,
    features::code_lenses::{self, LensAction},
    features::navigation::{self, Location, NavigationKind},
    features::signature_help::SignatureHelpInvoked,
    quicklist::{QuicklistEntry, QuicklistPosition, QuicklistTarget},
    Align, Editor,
};
mod symbol_updates;
mod workspace_symbols;

/// Gets the first language server that is attached to a document which supports a specific feature.
/// If there is no configured language server that supports the feature, this displays a status message.
/// Using this macro in a context where the editor automatically queries the LSP
/// (instead of when the user explicitly does so via a keybind like `gd`)
/// will spam the "No configured language server supports \<feature>" status message confusingly.
#[macro_export]
macro_rules! language_server_with_feature {
    ($editor:expr, $doc:expr, $feature:expr) => {{
        let language_server = $doc.language_servers_with_feature($feature).next();
        match language_server {
            Some(language_server) => language_server,
            None => {
                $editor
                    .set_error(|| format!("No configured language server supports {}", $feature));
                return;
            }
        }
    }};
}

impl ui::menu::Item for LensAction {
    type Data = ();

    fn format(&self, _: &Self::Data) -> Row<'_> {
        match self {
            Self::Server(item) => {
                command_row(&item.command.title, item.command.tooltip.as_deref(), false)
            }
            Self::Plugin { title, name, .. } => command_row(title, Some(name), false),
        }
    }
}

impl ui::menu::Item for lsp::ColorPresentation {
    type Data = ();

    fn format(&self, _: &Self::Data) -> Row<'_> {
        Row::new([self.label.as_str()])
    }
}

fn command_row<'a>(title: &'a str, tooltip: Option<&str>, llm_generated: bool) -> Row<'a> {
    let mut title = Line::from(title);
    if llm_generated {
        title.spans.push(Span::raw(" [AI generated]"));
    }
    let tooltip = tooltip
        .unwrap_or_default()
        .lines()
        .collect::<Vec<_>>()
        .join(" ");
    Row::new([Cell::from(title), Cell::from(tooltip)])
}

pub fn show_code_lenses_under_cursor(cx: &mut Context) {
    let (view, doc) = current_ref!(cx.editor);
    let doc_id = doc.id();
    let view_id = view.id;
    let selection = doc.selection(view_id).clone();
    let line = doc
        .text()
        .char_to_line_idx(selection.primary().cursor(doc.text().slice(..)));
    let version = doc.version();
    let mut actions = doc
        .plugin_code_lenses()
        .filter(|lens| doc.text().char_to_line_idx(lens.offset as usize) == line)
        .filter_map(|lens| {
            let command = cx.editor.plugin_commands().get(&lens.command)?;
            cx.editor
                .plugin_command_available(command)
                .then(|| LensAction::Plugin {
                    name: lens.command.clone(),
                    title: lens.title.clone(),
                    command: command.clone(),
                })
        })
        .collect::<Vec<_>>();
    if actions.is_empty() {
        language_server_with_feature!(cx.editor, doc, LanguageServerFeature::CodeLens);
    }
    let pending = code_lenses::resolve_code_lenses(cx.editor, doc_id, line);
    if pending.is_none() && actions.is_empty() {
        cx.editor.set_error(|| "No code lenses available");
        return;
    }
    let future = async move {
        match pending {
            Some(future) => future.await,
            None => None,
        }
    };
    cx.replace_or_push_layer(
        "code-lens",
        ui::Pending::new(
            "code-lens",
            "Loading code lenses...",
            cx.editor.redraw().clone(),
            future,
            move |compositor, cx, resolved| {
                let editor = &mut *cx.editor;
                let mut resolved = resolved;
                let is_current = move |editor: &Editor| {
                    editor.tree.focus() == view_id
                        && editor
                            .tree
                            .try_get(view_id)
                            .is_some_and(|view| view.document_id() == doc_id)
                        && editor.document(doc_id).is_some_and(|doc| {
                            doc.version() == version && doc.selection(view_id) == &selection
                        })
                };
                if !is_current(editor) || resolved.as_ref().is_some_and(|r| !r.is_current(editor)) {
                    return false;
                }
                if let Some(server) = &mut resolved {
                    server.cache(editor);
                    actions.extend(server.commands.drain(..).map(LensAction::Server));
                }
                if actions.is_empty() {
                    editor.set_error(|| "No code lenses available");
                    return false;
                }
                let mut menu = ui::Menu::on_accept(actions, (), move |lens, compositor, cx| {
                    let editor = &mut *cx.editor;
                    if !is_current(editor) {
                        return;
                    }
                    match lens {
                        LensAction::Server(lens)
                            if resolved.as_ref().is_some_and(|r| r.is_current(editor)) =>
                        {
                            editor.execute_lsp_command(lens.command, lens.language_server_id)
                        }
                        LensAction::Plugin {
                            name,
                            title,
                            command,
                        } if editor
                            .plugin_commands()
                            .get(&name)
                            .is_some_and(|live| std::sync::Arc::ptr_eq(live, &command))
                            && editor.document(doc_id).is_some_and(|doc| {
                                doc.plugin_code_lenses().any(|l| {
                                    l.command == name
                                        && l.title == title
                                        && doc.text().char_to_line_idx(l.offset as usize) == line
                                })
                            }) =>
                        {
                            super::plugins::invoke(compositor, cx, name);
                        }
                        _ => (),
                    }
                });
                menu.move_down();
                let popup = Popup::new("code-lens", menu)
                    .with_border(ui::PopupBorder::CodeLenses)
                    .with_scrollbar(false)
                    .auto_close(true);
                compositor.replace_or_push("code-lens", popup);
                true
            },
        )
        .with_border(ui::PopupBorder::CodeLenses),
    );
}

#[derive(PartialEq)]
struct SymbolInformationItem {
    symbol: view::features::symbols::Symbol,
    tree_prefix: String,
}

struct SymbolPickerData {
    show_icons: bool,
    theme: Theme,
}

fn location_to_file_location(location: &Location) -> Option<FileLocation<'_>> {
    let path = location.uri.as_path()?;
    let line = Some((
        location.range.start.line as usize,
        location.range.end.line as usize,
    ));
    Some((path.into(), line))
}

fn location_to_quicklist_entry(location: &Location) -> Option<QuicklistEntry> {
    let path = location.uri.as_path()?;
    Some(QuicklistEntry {
        target: QuicklistTarget::Path(path.to_path_buf()),
        position: QuicklistPosition::LspRange {
            range: location.range,
            offset_encoding: location.offset_encoding,
        },
    })
}

fn jump_to_location(editor: &mut Editor, location: &Location, action: Action) {
    let (view, doc) = current!(editor);
    push_jump(view, doc);

    let Some(path) = location.uri.as_path() else {
        editor.set_error(|| format!("unable to convert URI to filepath: {:?}", location.uri));
        return;
    };
    jump_to_position(
        editor,
        path,
        location.range,
        location.offset_encoding,
        action,
    );
}

pub(super) fn jump_to_position(
    editor: &mut Editor,
    path: &Path,
    range: lsp::Range,
    offset_encoding: OffsetEncoding,
    action: Action,
) {
    let padding = editor.config().scroll.padding;
    let doc = match editor.open(path, action) {
        Ok(id) => doc_mut!(editor, &id),
        Err(err) => {
            editor.set_error(|| format!("failed to open path: {:?}: {:?}", path, err));
            return;
        }
    };
    let view = view_mut!(editor);
    // TODO: convert inside server
    let new_range = if let Some(new_range) = lsp_range_to_range(doc.text(), range, offset_encoding)
    {
        new_range
    } else {
        log::warn!("lsp position out of bounds - {:?}", range);
        return;
    };
    // we flip the range so that the cursor sits on the start of the symbol
    // (for example start of the function).
    doc.set_selection(view.id, Selection::single(new_range.head, new_range.anchor));
    if action.align_view(view, doc.id()) {
        align_view(doc, view, Align::Center);
    }
    view.ensure_cursor_in_view(doc, padding);
}

#[cfg(test)]
mod jump_visibility_tests {
    use super::*;

    #[tokio::test]
    async fn lsp_jump_reveals_the_target_after_horizontal_scrolling() -> anyhow::Result<()> {
        let mut app = crate::application::test::with_polling(false)?;
        let directory = tempfile::tempdir()?;
        let file = directory.path().join("target.txt");
        std::fs::write(&file, "abcdef".repeat(80))?;
        app.editor.open(&file, Action::Replace)?;
        let (view, doc) = current!(app.editor);
        let mut offset = doc.view_offset(view.id);
        offset.horizontal_offset = 100;
        doc.set_view_offset(view.id, offset);
        let range = lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 3));
        jump_to_position(
            &mut app.editor,
            &file,
            range,
            OffsetEncoding::Utf8,
            Action::Replace,
        );
        let (view, doc) = current_ref!(&app.editor);
        assert_eq!(doc.view_offset(view.id).horizontal_offset, 0);
        assert_eq!(
            doc.selection(view.id)
                .primary()
                .cursor(doc.text().slice(..)),
            0
        );
        Ok(())
    }
}

fn display_symbol_kind(kind: lsp::SymbolKind) -> &'static str {
    match kind {
        lsp::SymbolKind::FILE => "file",
        lsp::SymbolKind::MODULE => "module",
        lsp::SymbolKind::NAMESPACE => "namespace",
        lsp::SymbolKind::PACKAGE => "package",
        lsp::SymbolKind::CLASS => "class",
        lsp::SymbolKind::METHOD => "method",
        lsp::SymbolKind::PROPERTY => "property",
        lsp::SymbolKind::FIELD => "field",
        lsp::SymbolKind::CONSTRUCTOR => "construct",
        lsp::SymbolKind::ENUM => "enum",
        lsp::SymbolKind::INTERFACE => "interface",
        lsp::SymbolKind::FUNCTION => "function",
        lsp::SymbolKind::VARIABLE => "variable",
        lsp::SymbolKind::CONSTANT => "constant",
        lsp::SymbolKind::STRING => "string",
        lsp::SymbolKind::NUMBER => "number",
        lsp::SymbolKind::BOOLEAN => "boolean",
        lsp::SymbolKind::ARRAY => "array",
        lsp::SymbolKind::OBJECT => "object",
        lsp::SymbolKind::KEY => "key",
        lsp::SymbolKind::NULL => "null",
        lsp::SymbolKind::ENUM_MEMBER => "enummem",
        lsp::SymbolKind::STRUCT => "struct",
        lsp::SymbolKind::EVENT => "event",
        lsp::SymbolKind::OPERATOR => "operator",
        lsp::SymbolKind::TYPE_PARAMETER => "typeparam",
        _ => {
            log::warn!("Unknown symbol kind: {:?}", kind);
            ""
        }
    }
}

impl SymbolPickerData {
    fn kind_cell(&self, kind: lsp::SymbolKind) -> Cell<'static> {
        Span::styled(
            display_symbol_kind(kind),
            self.theme.get("ui.text.inactive"),
        )
        .into()
    }

    fn kind_icon(&self, kind: lsp::SymbolKind) -> Option<Span<'static>> {
        if !self.show_icons {
            return None;
        }
        ICONS
            .kind()
            .get(symbol_kind_icon_name(kind))
            .map(|icon| ui::icon_span(icon.with_no_left_padding()))
    }

    fn name_span<'a>(&self, name: &'a str, kind: lsp::SymbolKind) -> Span<'a> {
        Span::styled(name, self.theme.get(symbol_kind_scope(kind)))
    }

    fn container_cell<'a>(&self, name: Option<&'a str>) -> Cell<'a> {
        Span::styled(name.unwrap_or_default(), self.theme.get("ui.text.inactive")).into()
    }
}

fn symbol_name_cell<'a>(item: &'a SymbolInformationItem, data: &'a SymbolPickerData) -> Cell<'a> {
    let mut spans = Vec::with_capacity(2);
    if !item.tree_prefix.is_empty() {
        spans.push(Span::styled(
            item.tree_prefix.as_str(),
            data.theme.get("ui.text.inactive"),
        ));
    }
    spans.push(data.name_span(&item.symbol.name, item.symbol.kind));
    Line::from(spans).into()
}

fn symbol_path_cell<'a>(uri: &editor_core::Uri, data: &'a SymbolPickerData) -> Cell<'a> {
    let path = if let Some(path) = uri.as_path() {
        path::get_relative_path(path).to_string_lossy().to_string()
    } else {
        uri.to_string()
    };
    Span::styled(path, data.theme.get("ui.text.directory")).into()
}

fn nested_symbol_to_flat(
    list: &mut Vec<SymbolInformationItem>,
    symbol: view::features::document_symbols::DocumentSymbol,
    ancestor_prefix: &str,
    is_last_child: Option<bool>,
) {
    let tree_prefix = match is_last_child {
        Some(true) => format!("{ancestor_prefix}└─ "),
        Some(false) => format!("{ancestor_prefix}├─ "),
        None => String::new(),
    };
    let child_ancestor_prefix = match is_last_child {
        Some(true) => format!("{ancestor_prefix}   "),
        Some(false) => format!("{ancestor_prefix}│  "),
        None => ancestor_prefix.to_owned(),
    };
    let children = symbol.children;

    list.push(SymbolInformationItem {
        symbol: symbol.symbol,
        tree_prefix,
    });

    let last_child = children.len().saturating_sub(1);
    for (index, child) in children.into_iter().enumerate() {
        nested_symbol_to_flat(
            list,
            child,
            &child_ancestor_prefix,
            Some(index == last_child),
        );
    }
}

#[cfg(test)]
mod symbol_picker_tests {
    use super::*;
    use theme::DEFAULT_THEME;

    fn symbol_information_item() -> SymbolInformationItem {
        SymbolInformationItem {
            symbol: view::features::symbols::Symbol {
                name: "main".into(),
                kind: lsp::SymbolKind::FUNCTION,
                container_name: Some("crate".into()),
                location: Location {
                    uri: std::path::PathBuf::from("/tmp/main.rs").into(),
                    range: lsp::Range::default(),
                    offset_encoding: OffsetEncoding::Utf16,
                },
            },
            tree_prefix: String::new(),
        }
    }

    fn document_symbol(
        name: &str,
        children: impl IntoIterator<Item = view::features::document_symbols::DocumentSymbol>,
    ) -> view::features::document_symbols::DocumentSymbol {
        let mut item = symbol_information_item();
        item.symbol.name = name.into();
        view::features::document_symbols::DocumentSymbol {
            symbol: item.symbol,
            children: children.into_iter().collect(),
        }
    }

    #[test]
    fn cells_use_semantic_theme_styles() {
        let item = symbol_information_item();
        let data = SymbolPickerData {
            show_icons: false,
            theme: DEFAULT_THEME.clone(),
        };

        let kind = data.kind_cell(item.symbol.kind);
        let name = symbol_name_cell(&item, &data);
        let container = data.container_cell(item.symbol.container_name.as_deref());
        let path = symbol_path_cell(&item.symbol.location.uri, &data);

        assert_eq!(
            kind.content.lines[0].spans[0].style,
            DEFAULT_THEME.get("ui.text.inactive")
        );
        assert_eq!(
            name.content.lines[0].spans[0].style,
            DEFAULT_THEME.get("function")
        );
        assert_eq!(
            container.content.lines[0].spans[0].style,
            DEFAULT_THEME.get("ui.text.inactive")
        );
        assert_eq!(
            path.content.lines[0].spans[0].style,
            DEFAULT_THEME.get("ui.text.directory")
        );
    }

    #[test]
    fn unknown_symbol_kinds_have_distinct_stable_keys_without_icons() {
        let mut first = symbol_information_item();
        let mut second = symbol_information_item();
        first.symbol.kind = serde_json::from_value(serde_json::json!(100)).unwrap();
        second.symbol.kind = serde_json::from_value(serde_json::json!(101)).unwrap();
        assert_eq!(symbol_kind_icon_name(first.symbol.kind), "");
        assert_eq!(symbol_kind_icon_name(second.symbol.kind), "");
        assert_ne!(
            symbol_updates::symbol_key(&first),
            symbol_updates::symbol_key(&second)
        );
        let original = symbol_updates::symbol_key(&first);
        first.symbol.location.range.start.line += 1;
        assert_eq!(symbol_updates::symbol_key(&first), original);
    }

    #[test]
    fn kind_icons_start_at_the_cell_origin() {
        let item = symbol_information_item();
        let data = SymbolPickerData {
            show_icons: true,
            theme: DEFAULT_THEME.clone(),
        };

        let icon = data
            .kind_icon(item.symbol.kind)
            .expect("function icons are bundled");

        assert!(!icon.content.starts_with(' '));
        let kind = data.kind_cell(item.symbol.kind);
        assert_eq!(kind.content.lines[0].spans[0].content.as_ref(), "function");
    }

    #[test]
    fn nested_symbols_are_fully_expanded_with_tree_prefixes() {
        let root = document_symbol(
            "root",
            [
                document_symbol("branch", [document_symbol("nested", [])]),
                document_symbol("leaf", []),
            ],
        );
        let mut symbols = Vec::new();

        nested_symbol_to_flat(&mut symbols, root, "", None);

        assert_eq!(
            symbols
                .iter()
                .map(|item| (item.tree_prefix.as_str(), item.symbol.name.as_str()))
                .collect::<Vec<_>>(),
            [
                ("", "root"),
                ("├─ ", "branch"),
                ("│  └─ ", "nested"),
                ("└─ ", "leaf"),
            ]
        );
    }
}

pub fn symbol_picker(cx: &mut Context) {
    if !cx.editor.config().lsp.enable {
        cx.editor.set_error(|| "Language servers are disabled");
        return;
    }
    let picker_data = SymbolPickerData {
        show_icons: cx.editor.config().icons,
        theme: cx.editor.theme.clone(),
    };
    let (view, doc) = current_ref!(cx.editor);
    if doc
        .language_servers_with_feature(LanguageServerFeature::DocumentSymbols)
        .next()
        .is_none()
    {
        cx.editor
            .set_error(|| "No configured language server supports document symbols");
        return;
    }
    let (document, view) = (doc.id(), view.id);
    type Column = ui::PickerColumn<SymbolInformationItem, SymbolPickerData>;
    let columns = [
        Column::new("kind", |item, data| data.kind_cell(item.symbol.kind))
            .with_prefix(|item, data| data.kind_icon(item.symbol.kind)),
        // Nested document symbols include their fully expanded tree guide in
        // the name column. Legacy flat responses remain unprefixed.
        Column::new("name", symbol_name_cell),
        Column::new("container", |item, data| {
            data.container_cell(item.symbol.container_name.as_deref())
        }),
    ];
    let picker = Picker::new(
        cx.editor.redraw().clone(),
        columns,
        1, // name column
        [],
        picker_data,
        move |cx, item, action| {
            jump_to_location(cx.editor, &item.symbol.location, action);
        },
    )
    .with_item_key(symbol_updates::symbol_key)
    .with_editor_updates(symbol_updates::document_updates(document, view))
    .with_title("Document Symbols")
    .with_preview(move |_editor, item| location_to_file_location(&item.symbol.location))
    .with_quicklist(move |_editor, item| location_to_quicklist_entry(&item.symbol.location))
    .truncate_start(false);
    cx.push_layer(Box::new(overlaid(picker)));
}

struct WorkspaceSymbolPickerData {
    style: SymbolPickerData,
    published: std::sync::Arc<std::sync::Mutex<workspace_symbols::PublishedSymbols>>,
    symbols: std::sync::Arc<
        arc_swap::ArcSwap<view::features::workspace_symbols::WorkspaceSymbolsSession>,
    >,
}

pub fn workspace_symbol_picker(cx: &mut Context) {
    workspace_symbols::picker(cx);
}

impl ui::menu::Item for CodeActionItem {
    type Data = ();
    fn format(&self, _data: &Self::Data) -> Row<'_> {
        command_row(self.title(), self.tooltip(), self.is_llm_generated())
    }
}

pub fn code_action(cx: &mut Context) {
    let task = cx.editor.request_code_actions();
    cx.replace_or_push_layer(
        "code-action",
        ui::Pending::new(
            "code-action",
            "Loading code actions...",
            cx.editor.redraw().clone(),
            task.run(),
            move |compositor, cx, update| {
                let editor = &mut *cx.editor;
                let Some(actions) = update.and_then(|update| update.into_actions(editor)) else {
                    return false;
                };
                if actions.is_empty() {
                    editor.set_error(|| "No code actions available");
                    return false;
                }
                let mut picker = ui::Menu::on_accept(actions, (), |action, compositor, cx| {
                    if let Some(name) = action.execute(cx.editor) {
                        super::plugins::invoke(compositor, cx, name);
                    }
                });
                picker.move_down();
                let popup = Popup::new("code-action", picker)
                    .with_border(ui::PopupBorder::CodeActions)
                    .with_scrollbar(false)
                    .auto_close(true);
                compositor.replace_or_push("code-action", popup);
                true
            },
        )
        .with_border(ui::PopupBorder::CodeActions),
    );
}

/// Precondition: `locations` should be non-empty.
pub(crate) fn goto_impl(
    title: &'static str,
    editor: &mut Editor,
    compositor: &mut Compositor,
    locations: Vec<Location>,
) {
    let cwdir = stdx::env::current_working_dir();

    match locations.as_slice() {
        [location] => {
            jump_to_location(editor, location, Action::Replace);
        }
        [] => unreachable!("`locations` should be non-empty for `goto_impl`"),
        _locations => {
            let columns = [ui::PickerColumn::new(
                "location",
                |item: &Location, cwdir: &std::path::PathBuf| {
                    let path = if let Some(path) = item.uri.as_path() {
                        path.strip_prefix(cwdir).unwrap_or(path).to_string_lossy()
                    } else {
                        item.uri.to_string().into()
                    };

                    format!("{path}:{}", item.range.start.line + 1).into()
                },
            )];

            let picker = Picker::new(
                editor.redraw().clone(),
                columns,
                0,
                locations,
                cwdir,
                |cx, location, action| jump_to_location(cx.editor, location, action),
            )
            .with_preview(|_editor, location| location_to_file_location(location))
            .with_title(title);
            compositor.push(Box::new(overlaid(picker)));
        }
    }
}

pub fn goto_declaration(cx: &mut Context) {
    navigation::request(cx.editor, NavigationKind::Declaration);
}

pub fn goto_definition(cx: &mut Context) {
    navigation::request(cx.editor, NavigationKind::Definition);
}

pub fn goto_type_definition(cx: &mut Context) {
    navigation::request(cx.editor, NavigationKind::TypeDefinition);
}

pub fn goto_implementation(cx: &mut Context) {
    navigation::request(cx.editor, NavigationKind::Implementation);
}

pub fn goto_reference(cx: &mut Context) {
    navigation::request(cx.editor, NavigationKind::References);
}

pub fn signature_help(cx: &mut Context) {
    cx.editor
        .handlers()
        .trigger_signature_help(SignatureHelpInvoked::Manual, cx.editor)
}

pub fn hover(cx: &mut Context) {
    view::features::hover::request(cx.editor);
}

pub fn goto_hover(cx: &mut Context) {
    view::features::hover::request_with(cx.editor, view::features::hover::HoverDisplay::Buffer);
}

pub fn rename_symbol(cx: &mut Context) {
    let (view, doc) = current_ref!(cx.editor);
    let task = match cx.editor.prepare_rename(doc.id(), view.id) {
        Ok(task) => task,
        Err(error) => {
            cx.editor.set_error(|| error.to_string());
            return;
        }
    };
    let history_register = cx.register;
    cx.replace_or_push_layer(
        "prepare-rename",
        ui::Pending::new(
            "prepare-rename",
            "Preparing rename...",
            cx.editor.redraw().clone(),
            task.run(),
            move |compositor, cx, update| {
                let editor = &mut *cx.editor;
                let Some(result) = update.and_then(|update| update.into_result(editor)) else {
                    return false;
                };
                let session = match result {
                    Ok(session) => session,
                    Err(error) => {
                        editor.set_error(|| error.to_string());
                        return false;
                    }
                };
                let prefill = session.prefill().to_owned();
                let mut session = Some(session);
                let prompt = ui::Prompt::new(
                    "rename-to:".into(),
                    history_register,
                    ui::completers::none,
                    move |cx, input, event| {
                        if event == PromptEvent::Validate
                            && let Some(session) = session.take()
                            && let Err(error) = cx.editor.rename_symbol(session, input.to_owned())
                        {
                            cx.editor.set_error(|| error.to_string());
                        }
                    },
                )
                .with_line(prefill, editor);
                compositor.push(Box::new(prompt));
                true
            },
        ),
    );
}

pub fn select_references_to_symbol_under_cursor(cx: &mut Context) {
    navigation::request(cx.editor, NavigationKind::SelectReferences);
}

pub(super) mod typed {
    //! Typable lsp commands.

    use crate::{
        compositor,
        job::Callback,
        ui::{self, overlay::overlaid},
    };
    use ::command_line::Args;
    use anyhow::anyhow;
    use language_config::LanguageServerFeature;
    use serde_json::Value;

    pub(in crate::commands) fn color_presentation(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<compositor::Callback> {
        use view::features::document_colors::request_color_presentations;

        const ID: &str = "color-presentation";
        let (context, future) = request_color_presentations(cx.editor)?;
        let pending = ui::Pending::new(
            ID,
            "Loading color presentations...",
            cx.editor.redraw().clone(),
            future,
            move |compositor, cx, result| {
                if !context.is_current(cx.editor) {
                    return false;
                }
                let mut presentations = match result {
                    Ok(presentations) => presentations,
                    Err(error) => {
                        cx.editor.set_error(|| error.to_string());
                        return false;
                    }
                };
                let mut menu = ui::Menu::new(
                    std::mem::take(&mut presentations.items),
                    (),
                    move |editor, choice, event| {
                        if event == ui::PromptEvent::Validate
                            && let Some(choice) = choice
                            && let Err(error) = presentations.apply(editor, &context, choice)
                        {
                            editor.set_error(|| error.to_string());
                        }
                    },
                );
                menu.move_down();
                let popup = ui::Popup::new(ID, menu)
                    .with_scrollbar(false)
                    .auto_close(true);
                compositor.replace_or_push(ID, popup);
                true
            },
        );
        Ok(Box::new(move |compositor, _| {
            compositor.replace_or_push(ID, pending);
        }))
    }

    #[cold]
    pub(in crate::commands) fn lsp_workspace_command(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        let doc = doc!(cx.editor);
        let ls_id_commands = doc
            .language_servers_with_feature(LanguageServerFeature::WorkspaceCommand)
            .flat_map(|ls| {
                ls.capabilities()
                    .execute_command_provider
                    .iter()
                    .flat_map(|options| options.commands.iter())
                    .map(|command| (ls.id(), command))
            });

        if args.is_empty() {
            let commands = ls_id_commands
                .map(|(ls_id, command)| {
                    (
                        ls_id,
                        lsp_client::lsp::Command {
                            tooltip: None,
                            title: command.clone(),
                            command: command.clone(),
                            arguments: None,
                        },
                    )
                })
                .collect::<Vec<_>>();
            cx.jobs
                .sender()
                .enqueue(Callback::ui(move |compositor, cx| {
                    let editor = &mut *cx.editor;
                    let columns = [ui::PickerColumn::new(
                        "title",
                        |(_ls_id, command): &(_, lsp_client::lsp::Command), _| {
                            command.title.as_str().into()
                        },
                    )];
                    let picker = ui::Picker::new(
                        editor.redraw().clone(),
                        columns,
                        0,
                        commands,
                        (),
                        move |cx, (ls_id, command), _action| {
                            cx.editor.execute_lsp_command(command.clone(), *ls_id);
                        },
                    );
                    compositor.push(Box::new(overlaid(picker.with_title("LSP Commands"))))
                }));
        } else {
            let command = args[0].to_string();
            let matches: Vec<_> = ls_id_commands
                .filter(|(_ls_id, c)| *c == &command)
                .collect();

            match matches.as_slice() {
                [(ls_id, _command)] => {
                    let arguments = args
                        .get(1)
                        .map(|rest| {
                            serde_json::Deserializer::from_str(rest)
                                .into_iter()
                                .collect::<Result<Vec<Value>, _>>()
                                .map_err(|err| anyhow!("failed to parse arguments: {err}"))
                        })
                        .transpose()?
                        .filter(|args| !args.is_empty());

                    cx.editor.execute_lsp_command(
                        lsp_client::lsp::Command {
                            tooltip: None,
                            title: command.clone(),
                            arguments,
                            command,
                        },
                        *ls_id,
                    );
                }
                [] => {
                    cx.editor.set_status(format!(
                        "`{command}` is not supported for any language server"
                    ));
                }
                _ => {
                    cx.editor.set_status(format!(
                        "`{command}` supported by multiple language servers"
                    ));
                }
            }
        }
        Ok(())
    }

    #[cold]
    pub(in crate::commands) fn lsp_restart(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        let document = doc!(cx.editor).id();
        let servers: Vec<_> = args.iter().map(|arg| arg.as_ref()).collect();
        cx.editor.restart_language_servers(document, &servers)
    }

    #[cold]
    pub(in crate::commands) fn lsp_stop(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        let document = doc!(cx.editor).id();
        let servers: Vec<_> = args.iter().map(|arg| arg.as_ref()).collect();
        cx.editor.stop_language_servers(document, &servers)
    }
}

#[cfg(test)]
mod tests {
    use super::command_row;
    use tui::{
        buffer::Buffer,
        layout::Constraint,
        widgets::{Table, Widget},
    };
    use view::graphics::Rect;

    #[test]
    fn command_menus_show_generation_tags_and_plain_tooltips() {
        let area = Rect::new(0, 0, 80, 1);
        let mut surface = Buffer::empty(area);
        let row = command_row("Apply fix", Some("Explain *this*\non the next line"), true);
        Table::new([row], [Constraint::Length(30), Constraint::Length(49)])
            .render(area, &mut surface);
        let line: String = surface.content.iter().map(|cell| cell.symbol()).collect();
        assert!(line.contains("Apply fix [AI generated]"));
        assert!(line.contains("Explain *this* on the next line"));
    }
}
