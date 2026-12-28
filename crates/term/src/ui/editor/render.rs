//! Pane drawing and image caches, separate from terminal input dispatch.

use super::super::{
    document::{render_document, LinePos, TextRenderer},
    highlights::{self},
    image::{render_placeholder, ImageDocumentView},
    layout::ApplicationLayout,
    statusline,
    text::visible_grapheme_widths,
    text_decorations::{self, Decoration, DecorationManager},
    ProgressSpinners,
};
use diagnostics::NumberOrString;
use editor_config::{DiagnosticFilter, RulerStyle};
use editor_core::unicode::width::UnicodeWidthStr;
use loader::VERSION_AND_GIT_HASH;
use std::{
    cell::Cell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    sync::LazyLock,
};
use text_layout::{visual_offset_from_block, DisplayPosition};
use theme::{icons::ICONS, Theme};
use tui::{
    buffer::{Buffer as Surface, BufferExt as _},
    layout::{Alignment, Constraint, Flex, Layout, Size},
    text::{Line, Span},
    widgets::{Paragraph, Row, StatefulWidget, Table, TableState, Widget},
};
use ui_core::hyperlinks::{Hyperlink, HyperlinkBuffer};
use view::document::PresentedDocument;
use view::{
    graphics::{Color, Modifier, Rect, RectExt as _, Style},
    Document, Editor, View, ViewId,
};

mod decorations;
mod syntax_cache;

#[derive(Clone, Copy)]
pub(super) struct PaneOptions {
    pub area: Rect,
    pub terminal_focused: bool,
    pub is_cursor_owner: bool,
    pub true_color: bool,
    pub selected_register: Option<char>,
}

#[derive(Default)]
pub(super) struct PaneRenderer {
    syntax: HashMap<ViewId, syntax_cache::ViewportSyntaxCache>,
    spinners: ProgressSpinners,
    images: HashMap<ViewId, ImageDocumentView>,
}

impl PaneRenderer {
    pub fn prepare_images(
        &mut self,
        editor: &Editor,
        image_picker: Option<&ratatui_image::picker::Picker>,
        image_cache: &crate::ui::image::ImageCache,
    ) {
        self.images.retain(|id, _| {
            editor.tree.try_get(*id).is_some_and(|view| {
                editor
                    .document(view.document_id())
                    .is_some_and(Document::is_binary)
            })
        });
        for (view, _) in editor.tree.views() {
            let doc = editor.document(view.document_id()).unwrap();
            let content = view.content_area(doc);
            if doc.is_binary()
                && !content.is_empty()
                && let Some(picker) = image_picker
            {
                let size = Size::new(content.width, content.height.saturating_sub(2).max(1));
                let image = self.images.entry(view.id).or_insert_with(|| {
                    ImageDocumentView::new(image_cache.clone(), doc, picker.clone(), size)
                });
                if !image.matches(doc, size) {
                    *image = ImageDocumentView::new(image_cache.clone(), doc, picker.clone(), size);
                }
            }
        }
    }

    pub fn render(
        &mut self,
        layout: ApplicationLayout,
        surface: &mut Surface,
        options: PaneOptions,
        draw: &mut crate::compositor::DrawContext,
    ) -> Option<DisplayPosition> {
        let editor = draw.editor;
        self.spinners
            .synchronize(editor.progressing_language_servers());
        surface.set_style(options.area, editor.theme.get("ui.background"));
        if let Some(bufferline) = layout.bufferline {
            Self::render_bufferline(editor, bufferline, surface);
        }

        self.syntax
            .retain(|id, _| editor.tree.try_get(*id).is_some());
        let mut cursor = None;
        for (view, is_focused) in editor.tree.views() {
            let doc = editor.document(view.document_id()).unwrap();
            let content = view.content_area(doc);
            if doc.is_binary() && !content.is_empty() {
                let style = editor.theme.get("ui.text");
                if let Some(image) = self.images.get_mut(&view.id) {
                    image.render(content, surface, style);
                } else {
                    render_placeholder("<Binary file>", content, surface, style);
                }
            }
            let position = Self::render_view(
                self.syntax.entry(view.id).or_default(),
                editor,
                options,
                editor.completion_presentation(doc),
                view,
                content,
                surface,
                is_focused,
                &mut draw.hyperlinks.borrow_mut(),
            );
            if is_focused {
                cursor = position;
            }
            let mut context = statusline::RenderContext::new(
                editor,
                doc,
                view,
                &self.spinners,
                options.selected_register,
            );
            statusline::render(&mut context, view.statusline_area(doc), surface, draw);
        }

        if layout.statusline.height > 0 {
            let (view, doc) = current_ref!(editor);
            let mut context = statusline::RenderContext::new(
                editor,
                doc,
                view,
                &self.spinners,
                options.selected_register,
            );
            statusline::render(&mut context, layout.statusline, surface, draw);
        }
        cursor
    }
    fn render_welcome(
        theme: &Theme,
        area: Rect,
        surface: &mut Surface,
        colorful: bool,
        view: ViewId,
        hyperlinks: &mut HyperlinkBuffer,
    ) {
        const LOGO: &str = r#"███╗   ███╗██╗████████╗ ██████╗ ███████╗
████╗ ████║██║╚══██╔══╝██╔═══██╗██╔════╝
██╔████╔██║██║   ██║   ██║   ██║███████╗
██║╚██╔╝██║██║   ██║   ██║   ██║╚════██║
██║ ╚═╝ ██║██║   ██║   ╚██████╔╝███████║
╚═╝     ╚═╝╚═╝   ╚═╝    ╚═════╝ ╚══════╝"#;
        const LOGO_HELP_PADDING: u16 = 6;
        const FOOTER_HEIGHT: u16 = 2;
        const PROJECT_URL: &str = env!("CARGO_PKG_REPOSITORY");

        static LOGO_WIDTH: LazyLock<u16> = LazyLock::new(|| {
            LOGO.lines()
                .map(UnicodeWidthStr::width)
                .max()
                .unwrap_or_default() as u16
        });
        static PLAIN_LOGO: LazyLock<Vec<Line<'static>>> = LazyLock::new(|| {
            LOGO.lines()
                .map(|line| Line::from(line.to_owned()))
                .collect()
        });
        static COLOR_LOGO: LazyLock<Vec<Line<'static>>> = LazyLock::new(|| {
            let colors = [
                Color::Rgb(110, 170, 255),
                Color::Rgb(125, 130, 255),
                Color::Rgb(180, 100, 245),
                Color::Rgb(230, 95, 190),
                Color::Rgb(245, 120, 130),
                Color::Rgb(245, 160, 90),
            ];
            LOGO.lines()
                .zip(colors)
                .map(|(line, color)| Line::styled(line.to_owned(), Style::default().fg(color)))
                .collect()
        });

        let text = theme.get("ui.text");
        let dim = theme.get("ui.text.inactive");
        let accent = theme.get("ui.welcome.heading");
        let command_style = theme.get("ui.welcome.command");
        let header = [
            Line::styled(
                format!("mitos {VERSION_AND_GIT_HASH}"),
                accent.add_modifier(Modifier::BOLD),
            ),
            Line::default(),
            Line::styled(
                "A post-modern, modal text editor",
                dim.add_modifier(Modifier::ITALIC),
            ),
            Line::default(),
        ];
        let commands = [
            (":tutor", "<enter>", "learn Mitos"),
            (":theme", "<space><tab>", "choose a theme"),
            ("<space>e", "", "file explorer"),
            ("<space>?", "", "see all commands"),
            (":quit", "<enter>", "quit Mitos"),
        ];
        let project_label = PROJECT_URL.strip_prefix("https://").unwrap_or(PROJECT_URL);
        let footer = [
            Span::styled("project: ", dim),
            Span::styled(project_label, accent),
        ];
        let footer_widths = footer.each_ref().map(|span| span.width() as u16);
        let command_width = commands
            .iter()
            .map(|(command, suffix, _)| command.width() + suffix.width())
            .max()
            .unwrap_or_default() as u16;
        let description_width = commands
            .iter()
            .map(|(_, _, description)| description.width())
            .max()
            .unwrap_or_default() as u16;
        const COMMAND_SPACING: u16 = 2;
        let command_table_width = command_width + COMMAND_SPACING + description_width;

        let help_height = (header.len() + commands.len()) as u16 + FOOTER_HEIGHT;
        if area.height < help_height {
            return;
        }

        let help_width = header
            .iter()
            .map(|line| line.width() as u16)
            .chain([footer_widths.iter().sum(), command_table_width])
            .max()
            .unwrap_or_default();
        if area.width < help_width {
            return;
        }

        let combined_width = LOGO_WIDTH
            .saturating_add(LOGO_HELP_PADDING)
            .saturating_add(help_width);
        let show_logo = area.width >= combined_width;
        let content_width = if show_logo {
            combined_width
        } else {
            help_width
        };
        let welcome_area = area.centered(
            Constraint::Length(content_width),
            Constraint::Length(help_height),
        );

        let help_area = if show_logo {
            let [logo_area, _padding, help_area] = Layout::horizontal([
                Constraint::Length(*LOGO_WIDTH),
                Constraint::Length(LOGO_HELP_PADDING),
                Constraint::Length(help_width),
            ])
            .areas(welcome_area);
            let logo = if colorful { &*COLOR_LOGO } else { &*PLAIN_LOGO };
            let logo_area = logo_area.centered_vertically(Constraint::Length(logo.len() as u16));
            Paragraph::new(logo.clone()).render(logo_area, surface);
            help_area
        } else {
            welcome_area
        };

        let [header_area, commands_area, footer_area] = Layout::vertical([
            Constraint::Length(header.len() as u16),
            Constraint::Length(commands.len() as u16),
            Constraint::Length(FOOTER_HEIGHT),
        ])
        .areas(help_area);

        Paragraph::new(header.to_vec())
            .alignment(Alignment::Center)
            .render(header_area, surface);

        let rows = commands.map(|(command, suffix, description)| {
            Row::new([
                Line::from(vec![
                    Span::styled(command.to_owned(), command_style),
                    Span::styled(suffix.to_owned(), dim),
                ]),
                Line::styled(description.to_owned(), text),
            ])
        });
        let table = Table::new(
            rows,
            [
                Constraint::Length(command_width),
                Constraint::Length(description_width),
            ],
        )
        .column_spacing(COMMAND_SPACING)
        .flex(Flex::Legacy);
        StatefulWidget::render(table, commands_area, surface, &mut TableState::default());

        let [prefix_area, link_area] = Layout::horizontal(footer_widths.map(Constraint::Length))
            .flex(Flex::Center)
            .areas(footer_area.clip_top(1));
        let [prefix, link_label] = footer;
        prefix.render(prefix_area, surface);
        link_label.render(link_area, surface);

        let mut identity = DefaultHasher::new();
        ("welcome-project", view).hash(&mut identity);
        if let Some(link) = Hyperlink::new(identity.finish(), PROJECT_URL.into()) {
            let id = hyperlinks.insert(link);
            hyperlinks.set(link_area, id);
        }
    }

    #[allow(clippy::too_many_lines, clippy::too_many_arguments)]
    fn render_view(
        syntax_cache: &mut syntax_cache::ViewportSyntaxCache,
        editor: &Editor,
        options: PaneOptions,
        doc: PresentedDocument<'_>,
        view: &View,
        content: Rect,
        surface: &mut Surface,
        is_focused: bool,
        hyperlinks: &mut HyperlinkBuffer,
    ) -> Option<DisplayPosition> {
        if doc.source().is_binary() || doc.source().review().is_some() {
            *syntax_cache = syntax_cache::ViewportSyntaxCache::default();
        }
        if doc.source().is_binary() {
            Self::render_view_border(editor, view, options.area, surface);
            return None;
        }
        if content.is_empty() {
            return None;
        }
        let layout = view.layout_presented(doc, Some(&editor.theme));
        let inner = layout.viewport;
        let theme = &editor.theme;
        let config = editor.config();
        let ranges = layout.visible_byte_ranges();

        let mut decorations = DecorationManager::default();
        if !doc.conflict_presentation().markers.is_empty() {
            decorations.add_decoration(text_decorations::conflicts::line_backgrounds(doc, theme));
        }
        if !doc.document_links().is_empty() {
            decorations.add_decoration(text_decorations::links::DocumentLinks::new(
                doc, view.id, hyperlinks,
            ));
        }
        if doc.source().review().is_some() {
            decorations.add_decoration(crate::ui::change_review::document::line_backgrounds(
                doc, theme,
            ));
        }

        if inner.height < content.height {
            Self::render_breadcrumb(editor, doc, view, content.with_height(1), surface);
        }

        if is_focused && config.cursor.highlight_line {
            decorations.add_decoration(Self::cursorline(doc, view, theme, &layout));
        }

        if is_focused && config.cursor.highlight_column {
            Self::highlight_cursorcolumn(doc, view, surface, theme, &layout);
        }

        // Set DAP highlights, if needed.
        if let Some(frame) = editor.debugger_frame_in_document(doc.source())
            && let Some(dap_line) = view::debugger::source::line_index(frame.line)
        {
            let style = theme.get("ui.highlight.frameline");
            let line_decoration = move |renderer: &mut TextRenderer, pos: LinePos| {
                if pos.doc_line != dap_line {
                    return;
                }
                renderer.set_style(Rect::new(inner.x, pos.visual_line, inner.width, 1), style);
            };

            decorations.add_decoration(line_decoration);
        }

        let overlays = Self::overlays(editor, doc, view, &layout, &ranges, options, is_focused);

        if inner.width < content.width {
            Self::render_gutter(
                editor,
                doc,
                view,
                theme,
                &layout,
                is_focused & options.terminal_focused,
                &mut decorations,
            );
        }

        Self::render_rulers(editor, doc, view, inner, surface, theme);

        let primary_cursor = doc
            .selection(view.id)
            .primary()
            .cursor(doc.text().slice(..));
        let cursor = Cell::new(None);
        if is_focused {
            // Only the rendered grapheme establishes a visible cursor this frame.
            decorations.add_decoration(text_decorations::Cursor {
                position: &cursor,
                primary_cursor,
            });
        }
        decorations::add(
            editor,
            &config,
            doc,
            view,
            &layout,
            is_focused,
            &mut decorations,
        );
        if doc.source().review().is_some() {
            render_document(surface, doc, &layout, overlays, theme, decorations);
        } else {
            let styles = syntax_cache.styles(doc, &ranges, editor.theme.revision(), || {
                highlights::document_syntax_styles(doc, &ranges, theme)
            });
            super::super::document::render_document_with_styles(
                surface,
                doc,
                &layout,
                overlays,
                theme,
                decorations,
                styles,
            );
        }

        if doc.is_live()
            && editor.config().welcome_screen
            && doc.source().version() == 0
            && doc.source().is_welcome
        {
            Self::render_welcome(
                theme,
                inner,
                surface,
                options.true_color,
                view.id,
                hyperlinks,
            );
        }

        Self::render_view_border(editor, view, options.area, surface);

        if config.diagnostics.inline.disabled()
            && config.diagnostics.end_of_line.severity == DiagnosticFilter::Disable
        {
            Self::render_diagnostics(doc, view, inner, surface, theme);
        }
        cursor.get().map(|mut position| {
            position.col += inner.x as usize;
            position.row += inner.y as usize;
            position
        })
    }

    fn overlays(
        editor: &Editor,
        doc: PresentedDocument<'_>,
        view: &View,
        layout: &view::view::ViewLayout,
        ranges: &[std::ops::Range<usize>],
        options: PaneOptions,
        is_focused: bool,
    ) -> Vec<editor_core::highlight::OverlayHighlights> {
        let theme = &editor.theme;
        let config = editor.config();
        let mut overlays = Vec::new();
        if let Some(highlights) = crate::ui::change_review::document::highlights(doc, layout, theme)
        {
            overlays.push(highlights);
        }

        if doc
            .source()
            .language_config()
            .and_then(|config| config.rainbow_brackets)
            .unwrap_or(config.rainbow_brackets.enable)
            && let Some(overlay) = highlights::rainbow_highlights(doc, ranges, theme)
        {
            overlays.push(overlay);
        }

        if let Some(overlay) = highlights::document_link_highlights(doc, theme) {
            overlays.push(overlay);
        }

        if doc.is_live() {
            doc.source().plugin_highlights(theme, &mut overlays);
        }
        overlays.push(highlights::overlay_highlights(layout, ranges));

        // Diagnostics and search matches take precedence over symbol references.
        if is_focused
            && config.lsp.document_highlight.auto_trigger
            && let Some(overlay) = highlights::document_highlights(doc, view, theme)
        {
            overlays.push(overlay);
        }

        highlights::diagnostic_highlights(doc, theme, &mut overlays);
        if let Some(highlight) = doc.search_highlight(view.id)
            && let Some(query) = highlight.visible_query(config.search.highlight)
            && let Some(overlay) = highlights::search_highlights(query, layout, ranges, theme)
        {
            overlays.push(overlay);
        }

        if is_focused {
            if let Some(tabstops) = highlights::tabstop_highlights(doc, theme) {
                overlays.push(tabstops);
            }
            overlays.push(highlights::selection_highlights(
                editor.mode(),
                doc,
                view,
                theme,
                &config.cursor,
                options.terminal_focused,
                options.is_cursor_owner,
            ));
            if let Some(overlay) = highlights::matching_bracket_highlight(view, doc, theme) {
                overlays.push(overlay);
            }
        }

        overlays
    }

    fn render_view_border(editor: &Editor, view: &View, viewport: Rect, surface: &mut Surface) {
        // if we're not at the edge of the screen, draw a right border
        if viewport.right() != view.area.right() {
            let x = view.area.right();
            let border_style = editor.theme.get("ui.window");
            for y in view.area.top()..view.area.bottom() {
                surface[(x, y)]
                    .set_symbol(tui::symbols::line::VERTICAL)
                    .set_style(border_style);
            }
        }
    }

    fn render_rulers(
        editor: &Editor,
        doc: PresentedDocument<'_>,
        view: &View,
        viewport: Rect,
        surface: &mut Surface,
        theme: &Theme,
    ) {
        let config = editor.config();
        let editor_rulers = &config.rulers.columns;
        let ruler_theme = theme.get("ui.virtual.ruler");
        let (character, ruler_style) = match config.rulers.style {
            RulerStyle::Background => (
                ' ',
                Style::default().bg(ruler_theme.bg.unwrap_or(Color::Red)),
            ),
            RulerStyle::Glyph => (
                config.rulers.character,
                Style::default().fg(ruler_theme.fg.or(ruler_theme.bg).unwrap_or(Color::Red)),
            ),
        };

        let rulers = doc
            .source()
            .language_config()
            .and_then(|config| config.rulers.as_ref())
            .unwrap_or(editor_rulers);

        let view_offset = doc.view_offset(view.id);

        let mut character_buffer = [0; 4];
        let character: &str = character.encode_utf8(&mut character_buffer);
        let ruler_cols = rulers
            .iter()
            // Convert one-based document columns to viewport columns without
            // truncating large horizontal offsets to u16.
            .filter_map(|&ruler| {
                usize::from(ruler)
                    .checked_sub(1)?
                    .checked_sub(view_offset.horizontal_offset)
            })
            .filter(|&ruler| ruler < usize::from(viewport.width))
            .map(|ruler| viewport.x + ruler as u16);

        for col in ruler_cols {
            for y in viewport.top()..viewport.bottom() {
                surface.set_stringn(col, y, character, 1, ruler_style);
            }
        }
    }

    fn render_bufferline(editor: &Editor, viewport: Rect, surface: &mut Surface) {
        let config = editor.config();
        let row_style = editor
            .theme
            .try_get("ui.bufferline.background")
            .unwrap_or_else(|| editor.theme.get("ui.statusline"));
        surface.clear_with(viewport, row_style);
        let separator_style = editor
            .theme
            .try_get_exact("ui.bufferline.separator")
            .unwrap_or_default();
        let separator = Span::styled(
            config.bufferline.separator.as_str(),
            row_style.patch(separator_style),
        );

        let bufferline_active = editor
            .theme
            .try_get("ui.bufferline.active")
            .unwrap_or_else(|| editor.theme.get("ui.statusline.active"));

        let bufferline_inactive = editor
            .theme
            .try_get("ui.bufferline")
            .unwrap_or_else(|| editor.theme.get("ui.statusline.inactive"));

        let current_doc = view!(editor).document_id();
        let labels = editor.document_tab_labels();
        let mut current_tab = 0;
        // PERF: Bufferline rendering needs an owned title list every frame. Cache these by document
        // metadata if bufferline rendering becomes measurable with very large buffer sets.
        let titles: Vec<Line<'static>> = editor
            .documents()
            .enumerate()
            .map(|(index, doc)| {
                if current_doc == doc.id() {
                    current_tab = index;
                }

                let fname = &labels[&doc.id()];

                let style = if current_doc == doc.id() {
                    bufferline_active
                } else {
                    bufferline_inactive
                };

                let source_path = doc.display_metadata().source_path;
                let show_file_icon = config.icons && source_path.is_some();
                let modified = if doc.is_modified() { "[+]" } else { "" };

                if show_file_icon && let Some(path) = source_path {
                    let icon = ICONS.fs().file().get_with_active_style_or_default(
                        path,
                        &editor.theme,
                        style,
                    );
                    return Line::from(vec![
                        super::super::icon_span(icon),
                        Span::styled(format!("{fname}{modified} "), style),
                    ]);
                }

                Line::styled(format!(" {fname}{modified} "), style)
            })
            .collect();

        super::super::bufferline::render(&titles, current_tab, separator, viewport, surface);
    }

    #[allow(clippy::too_many_lines)]
    fn render_breadcrumb(
        editor: &Editor,
        doc: PresentedDocument<'_>,
        view: &View,
        viewport: Rect,
        surface: &mut Surface,
    ) {
        use editor_config::BreadcrumbPathOptions::{File, Full};

        let config = editor.config();
        let style = editor
            .theme
            .try_get_exact("ui.breadcrumb")
            .unwrap_or_else(|| editor.theme.get("ui.text"));

        surface.clear_with(viewport, style);

        let start_x = viewport.x.saturating_add(1);
        let mut x = start_x;
        let separator = &config.breadcrumb.separator;
        let separator_width = visible_grapheme_widths(separator).sum::<usize>();
        let separator_style = style.patch(
            editor
                .theme
                .try_get_exact("ui.breadcrumb.separator")
                .unwrap_or_default(),
        );

        // Render directly into the surface. A separator and the first visible
        // grapheme of the next crumb must fit together.
        let mut draw_segment = |content: &str, style| {
            let mut widths = visible_grapheme_widths(content);
            let Some(first_width) = widths.next() else {
                return true;
            };
            let gap = if x == start_x { 0 } else { separator_width };
            let available = usize::from(viewport.right().saturating_sub(x));
            if gap.saturating_add(first_width) > available {
                return false;
            }
            if gap > 0 {
                x = surface
                    .set_stringn(x, viewport.y, separator, gap, separator_style)
                    .0;
            }
            let remaining = available - gap;
            x = surface
                .set_stringn(x, viewport.y, content, remaining, style)
                .0;
            // Stop the trail when the current crumb was clipped, even if a
            // wide grapheme left an unused cell at the right edge.
            widths
                .try_fold(remaining - first_width, usize::checked_sub)
                .is_some()
        };

        if matches!(config.breadcrumb.path, Full | File) {
            if let Some(path) = doc.source().display_path() {
                let mut components = path.components().peekable();
                let file_only = matches!(config.breadcrumb.path, File);

                loop {
                    let component = if file_only {
                        components.next_back()
                    } else {
                        components.next()
                    };
                    let Some(component) = component else {
                        break;
                    };
                    let segment = component.as_os_str().to_string_lossy();
                    let is_directory = !file_only && components.peek().is_some();

                    let style = if is_directory {
                        editor.theme.get("ui.text.directory")
                    } else {
                        style
                    };

                    if !draw_segment(&segment, style) {
                        return;
                    }
                    if file_only {
                        break;
                    }
                }
            } else if !draw_segment(&doc.source().display_name(), style) {
                return;
            }
        }

        // Draw symbols, if any.
        if let Some(breadcrumb) = doc.breadcrumbs(view.id) {
            for symbol in breadcrumb.iter() {
                let style = editor
                    .theme
                    .get(crate::ui::lsp::symbol_kind_scope(symbol.kind));

                if !draw_segment(symbol.name.as_ref(), style) {
                    break;
                }
            }
        }
    }

    fn render_gutter<'d>(
        editor: &'d Editor,
        doc: PresentedDocument<'d>,
        view: &View,
        theme: &Theme,
        layout: &view::view::ViewLayout,
        is_focused: bool,
        decoration_manager: &mut DecorationManager<'d>,
    ) {
        let text = doc.text().slice(..);
        let cursors: Rc<[_]> = doc
            .selection(view.id)
            .iter()
            .map(|range| layout.block_line_at_pos(range.cursor(text)))
            .collect();

        let mut x = view.area.x;

        let gutter_style = theme.get("ui.gutter");
        let gutter_selected_style = theme.get("ui.gutter.selected");
        let gutter_style_virtual = theme.get("ui.gutter.virtual");
        let gutter_selected_style_virtual = theme.get("ui.gutter.selected.virtual");

        for &gutter_type in view.gutters_for(doc.source()) {
            let mut gutter =
                super::super::gutter::style(gutter_type, editor, doc, view, theme, is_focused);
            let width = view::gutter::width(gutter_type, view, doc);
            // avoid lots of small allocations by reusing a text buffer for each line
            let mut text = String::with_capacity(width);
            let cursors = cursors.clone();
            let gutter_decoration = move |renderer: &mut TextRenderer, pos: LinePos| {
                // TODO handle softwrap in gutters
                let selected = cursors.contains(&pos.doc_line);
                let y = pos.visual_line;

                let gutter_style = match (selected, pos.first_visual_line) {
                    (false, true) => gutter_style,
                    (true, true) => gutter_selected_style,
                    (false, false) => gutter_style_virtual,
                    (true, false) => gutter_selected_style_virtual,
                };

                if let Some(style) =
                    gutter(pos.doc_line, selected, pos.first_visual_line, &mut text)
                {
                    renderer.set_stringn(x, y, &text, width, gutter_style.patch(style));
                } else {
                    renderer.set_style(
                        Rect {
                            x,
                            y,
                            width: width as u16,
                            height: 1,
                        },
                        gutter_style,
                    );
                }
                text.clear();
            };
            decoration_manager.add_decoration(gutter_decoration);

            x = x.saturating_add(width as u16);
        }
    }

    fn render_diagnostics(
        doc: PresentedDocument<'_>,
        view: &View,
        viewport: Rect,
        surface: &mut Surface,
        theme: &Theme,
    ) {
        use ::diagnostics::Severity;
        use tui::{
            layout::Alignment,
            text::Text,
            widgets::{Paragraph, Widget, Wrap},
        };

        let cursor = doc
            .selection(view.id)
            .primary()
            .cursor(doc.text().slice(..));

        let diagnostics = doc.diagnostics().iter().filter(|diagnostic| {
            diagnostic.range.start <= cursor && diagnostic.range.end >= cursor
        });

        let warning = theme.get("warning");
        let error = theme.get("error");
        let info = theme.get("info");
        let hint = theme.get("hint");

        let mut lines = Vec::new();
        let background_style = theme.get("ui.background");
        for diagnostic in diagnostics {
            let style = Style::reset()
                .patch(background_style)
                .patch(match diagnostic.severity {
                    Some(Severity::Error) => error,
                    Some(Severity::Warning) | None => warning,
                    Some(Severity::Info) => info,
                    Some(Severity::Hint) => hint,
                });
            let text = Text::raw(&*diagnostic.message);
            lines.extend(text.lines.into_iter().map(|line| line.style(style)));
            let code = diagnostic.code.as_ref().map(|x| match x {
                NumberOrString::Number(n) => format!("({n})"),
                NumberOrString::String(s) => format!("({s})"),
            });
            if let Some(code) = code {
                let span = Span::styled(code, style);
                lines.push(span.into());
            }
        }

        let text = Text::from(lines);
        let paragraph = Paragraph::new(text)
            .alignment(Alignment::Right)
            .wrap(Wrap { trim: true });
        let width = 100.min(viewport.width);
        let height = 15.min(viewport.height);
        paragraph.render(
            Rect::new(viewport.right() - width, viewport.y + 1, width, height),
            surface,
        );
    }

    /// Apply the highlighting on the lines where a cursor is active
    fn cursorline(
        doc: PresentedDocument<'_>,
        view: &View,
        theme: &Theme,
        layout: &view::view::ViewLayout,
    ) -> impl Decoration + use<> {
        let text = doc.text().slice(..);
        // TODO only highlight the visual line that contains the cursor instead of the full visual line
        let primary_line = layout.block_line_at_pos(doc.selection(view.id).primary().cursor(text));

        // The secondary_lines do contain the primary_line, it doesn't matter
        // as the else-if clause in the loop later won't test for the
        // secondary_lines if primary_line == line.
        // It's used inside a loop so the collect isn't needless:
        // https://github.com/rust-lang/rust-clippy/issues/6164
        #[allow(clippy::needless_collect)]
        let secondary_lines: Vec<_> = doc
            .selection(view.id)
            .iter()
            .map(|range| layout.block_line_at_pos(range.cursor(text)))
            .collect();

        let primary_style = theme.get("ui.cursorline.primary");
        let secondary_style = theme.get("ui.cursorline.secondary");
        let viewport = view.area;

        move |renderer: &mut TextRenderer, pos: LinePos| {
            let area = Rect::new(viewport.x, pos.visual_line, viewport.width, 1);
            if primary_line == pos.doc_line {
                renderer.set_style(area, primary_style);
            } else if secondary_lines.binary_search(&pos.doc_line).is_ok() {
                renderer.set_style(area, secondary_style);
            }
        }
    }

    /// Apply the highlighting on the columns where a cursor is active
    fn highlight_cursorcolumn(
        doc: PresentedDocument<'_>,
        view: &View,
        surface: &mut Surface,
        theme: &Theme,
        layout: &view::view::ViewLayout,
    ) {
        let text = layout.text;

        // Manual fallback behaviour:
        // ui.cursorcolumn.{p/s} -> ui.cursorcolumn -> ui.cursorline.{p/s}
        let primary_style = theme
            .try_get_exact("ui.cursorcolumn.primary")
            .or_else(|| theme.try_get_exact("ui.cursorcolumn"))
            .unwrap_or_else(|| theme.get("ui.cursorline.primary"));
        let secondary_style = theme
            .try_get_exact("ui.cursorcolumn.secondary")
            .or_else(|| theme.try_get_exact("ui.cursorcolumn"))
            .unwrap_or_else(|| theme.get("ui.cursorline.secondary"));

        let inner_area = layout.viewport;

        let selection = doc.selection(view.id);
        let view_offset = layout.offset;
        let primary = selection.primary();
        let text_format = &layout.format;
        let text_annotations = &layout.annotations;
        for range in selection.iter() {
            let is_primary = primary == *range;
            let cursor = range.cursor(text);

            let DisplayPosition { col, .. } =
                visual_offset_from_block(text, cursor, cursor, text_format, text_annotations).0;

            // if the cursor is horizontally in the view
            if col >= view_offset.horizontal_offset
                && inner_area.width > (col - view_offset.horizontal_offset) as u16
            {
                let area = Rect::new(
                    inner_area.x + (col - view_offset.horizontal_offset) as u16,
                    inner_area.y,
                    1,
                    inner_area.height,
                );
                if is_primary {
                    surface.set_style(area, primary_style)
                } else {
                    surface.set_style(area, secondary_style)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn breadcrumb_clips_at_segment_boundaries() -> anyhow::Result<()> {
        let mut app = crate::application::test::with_polling(false)?;
        let workspace = tempfile::tempdir()?;
        let root = stdx::path::canonicalize(workspace.path());
        std::fs::create_dir(root.join(".git"))?;
        std::fs::create_dir(root.join("a"))?;

        let mut config = (*app.editor.config()).clone();
        config.breadcrumb = toml::from_str("enable = true\nseparator = '界'")?;
        app.apply_config_update(crate::config::ConfigEvent::UpdateEditor(Box::new(config)));
        let document = view::current_ref!(app.editor).1.id();

        for (file, width, expected) in [
            ("b.rs", 3, " a "),
            ("b.rs", 4, " a  "),
            ("b.rs", 5, " a界 b"),
            ("語.rs", 5, " a   "),
            ("語.rs", 6, " a界 語 "),
        ] {
            app.editor
                .set_doc_path(document, &root.join("a").join(file));
            let (view, doc) = view::current_ref!(app.editor);
            assert_eq!(
                doc.display_path().unwrap(),
                std::path::Path::new("a").join(file)
            );
            let viewport = Rect::new(2, 1, width, 1);
            let mut surface = Surface::empty(Rect::new(0, 0, 10, 3));
            surface[(1, 1)].set_symbol("L");
            surface[(viewport.right(), 1)].set_symbol("R");

            PaneRenderer::render_breadcrumb(&app.editor, doc.into(), view, viewport, &mut surface);

            let text: String = (viewport.left()..viewport.right())
                .map(|x| surface[(x, viewport.y)].symbol())
                .collect();
            assert_eq!(text, expected, "file={file}, width={width}");
            assert_eq!(surface[(1, 1)].symbol(), "L");
            assert_eq!(surface[(viewport.right(), 1)].symbol(), "R");
        }
        Ok(())
    }

    #[test]
    fn welcome_links_only_the_repository_label() {
        for width in [50, 100] {
            let area = Rect::new(3, 2, width, 24);
            let mut surface = Surface::empty(area);
            let mut hyperlinks = HyperlinkBuffer::new(area);
            PaneRenderer::render_welcome(
                &Theme::default(),
                area,
                &mut surface,
                false,
                ViewId::default(),
                &mut hyperlinks,
            );

            let mut linked_text = String::new();
            for y in area.y..area.bottom() {
                for x in area.x..area.right() {
                    if let Some(link) = hyperlinks.get(x, y) {
                        assert_eq!(link.uri(), "https://github.com/mitos-editor/mitos");
                        linked_text.push_str(surface[(x, y)].symbol());
                    }
                }
            }
            assert_eq!(linked_text, "github.com/mitos-editor/mitos");
        }
    }
}
