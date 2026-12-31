//! Lay out whole breadcrumb segments, preserving the current scope in narrow panes.

use std::borrow::Cow;

use crate::ui::{lsp, text::visible_grapheme_widths};
use editor_config::{BreadcrumbPathOptions, BreadcrumbSymbolOptions};
use theme::icons::{Icon, ICONS};
use tui::buffer::{Buffer as Surface, BufferExt as _};
use view::{
    document::PresentedDocument,
    graphics::{Modifier, Rect, Style},
    Editor, View,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui::editor) enum Target {
    /// Number of ancestors to walk from the actual path, independent of display labels.
    Directory(usize),
    File,
    Symbol(usize),
}

struct Segment<'a> {
    target: Option<Target>,
    text: Cow<'a, str>,
    icon: Option<Icon>,
    style: Style,
    width: usize,
}

fn width(text: &str) -> usize {
    visible_grapheme_widths(text).sum()
}

impl<'a> Segment<'a> {
    fn new(
        text: impl Into<Cow<'a, str>>,
        icon: Option<Icon>,
        style: Style,
        target: Option<Target>,
    ) -> Self {
        let text = text.into();
        let icon = icon.map(Icon::with_no_left_padding);
        let width = width(&text) + icon.map_or(0, |icon| width(icon.glyph().as_str()));
        Self {
            target,
            text,
            icon,
            style,
            width,
        }
    }
}

fn fit(
    segments: &mut Vec<Segment<'_>>,
    file: Option<usize>,
    available: usize,
    gap: usize,
    separator_style: Style,
) {
    let mut total =
        segments.iter().map(|s| s.width).sum::<usize>() + gap * segments.len().saturating_sub(1);
    if total <= available || segments.len() < 2 {
        return;
    }

    // Drop leading directories first. Keep the file alongside the innermost
    // symbol if they fit, dropping outer scopes between them as needed.
    let mut start = 0;
    while total > available && start + 1 < segments.len() && Some(start) != file {
        total -= segments[start].width + gap;
        start += 1;
    }
    segments.drain(..start);
    let mut marker = 0;
    if total > available && segments.len() > 1 {
        let mut end = 1;
        while total > available && end + 1 < segments.len() {
            total -= segments[end].width + gap;
            end += 1;
        }
        segments.drain(1..end);
        if total > available {
            segments.remove(0);
            total = segments[0].width;
        } else {
            marker = 1;
        }
    }
    if total + gap < available {
        segments.insert(marker, Segment::new("…", None, separator_style, None));
    }
}

struct Layout<'a> {
    base: Style,
    separator_style: Style,
    gap: usize,
    segments: Vec<Segment<'a>>,
}

fn layout<'a>(editor: &Editor, doc: PresentedDocument<'a>, view: &View, area: Rect) -> Layout<'a> {
    let config = editor.config();
    let bar = &config.breadcrumb;
    let theme = &editor.theme;
    let base = theme
        .try_get_exact("ui.breadcrumb")
        .unwrap_or_else(|| theme.get("ui.text"));
    let separator_style = base.patch(
        theme
            .try_get_exact("ui.breadcrumb.separator")
            .unwrap_or_default(),
    );

    let mut segments = Vec::new();
    let mut file = None;
    if bar.path != BreadcrumbPathOptions::None
        && let Some(path) = doc.source().display_path()
    {
        let mut components = path.components();
        if let Some(name) = components.next_back() {
            if bar.path == BreadcrumbPathOptions::Full {
                let style = base.patch(theme.get("ui.text.directory"));
                let depth = components.clone().count();
                segments.extend(components.enumerate().map(|(index, dir)| {
                    Segment::new(
                        dir.as_os_str().to_string_lossy(),
                        None,
                        style,
                        Some(Target::Directory(depth - index)),
                    )
                }));
            }
            let icon = config
                .icons
                .then(|| ICONS.fs().file().get_with_style_or_default(path, theme));
            file = Some(segments.len());
            segments.push(Segment::new(
                name.as_os_str().to_string_lossy(),
                icon,
                base,
                Some(Target::File),
            ));
        }
    }

    let symbols = doc.breadcrumbs(view.id).unwrap_or_default();
    let skip = match bar.symbols {
        BreadcrumbSymbolOptions::Full => 0,
        BreadcrumbSymbolOptions::Last => symbols.len().saturating_sub(1),
        BreadcrumbSymbolOptions::None => symbols.len(),
    };
    for (index, symbol) in symbols.iter().enumerate().skip(skip) {
        let mut style = base.patch(theme.get(lsp::symbol_kind_scope(symbol.kind)));
        if index + 1 == symbols.len() {
            style = style.patch(
                theme
                    .try_get_exact("ui.breadcrumb.active")
                    .unwrap_or_else(|| Style::default().add_modifier(Modifier::BOLD)),
            );
        }
        let icon = if config.icons {
            ICONS.kind().get(lsp::symbol_kind_icon_name(symbol.kind))
        } else {
            None
        };
        segments.push(Segment::new(
            symbol.name.as_ref(),
            icon,
            style,
            doc.is_live().then_some(Target::Symbol(index)),
        ));
    }

    let available = usize::from(area.width.saturating_sub(1));
    let gap = width(&bar.separator);
    fit(&mut segments, file, available, gap, separator_style);
    // Only a single overlong label can still be clipped. Its icon is optional.
    if let [segment] = segments.as_mut_slice()
        && segment.width > available
    {
        segment.icon = None;
        segment.width = 0;
        for cells in visible_grapheme_widths(&segment.text) {
            if segment.width + cells > available {
                break;
            }
            segment.width += cells;
        }
    }
    Layout {
        base,
        separator_style,
        gap,
        segments,
    }
}

pub(in crate::ui::editor) fn hit_test(
    editor: &Editor,
    doc: PresentedDocument<'_>,
    view: &View,
    area: Rect,
    column: u16,
) -> Option<Target> {
    let layout = layout(editor, doc, view, area);
    let mut x = usize::from(area.x) + 1;
    for segment in layout.segments {
        if (x..x + segment.width).contains(&usize::from(column)) {
            return segment.target;
        }
        x += segment.width + layout.gap;
    }
    None
}

pub(super) fn render(
    editor: &Editor,
    doc: PresentedDocument<'_>,
    view: &View,
    area: Rect,
    surface: &mut Surface,
) {
    let Layout {
        base,
        separator_style,
        gap,
        segments,
    } = layout(editor, doc, view, area);
    surface.clear_with(area, base);
    let config = editor.config();
    let mut x = area.x.saturating_add(1);
    for (index, segment) in segments.iter().enumerate() {
        if index != 0 {
            x = surface
                .set_stringn(
                    x,
                    area.y,
                    &config.breadcrumb.separator,
                    gap,
                    separator_style,
                )
                .0;
        }
        if let Some(icon) = segment.icon {
            x = surface
                .set_stringn(
                    x,
                    area.y,
                    icon.glyph().as_str(),
                    segment.width,
                    base.patch(icon.style()),
                )
                .0;
        }
        x = surface
            .set_stringn(
                x,
                area.y,
                &segment.text,
                usize::from(area.right().saturating_sub(x)),
                segment.style,
            )
            .0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breadcrumb_elides_directories_then_outer_scopes_then_the_file() {
        for (columns, expected) in [
            (45, "directory > file.rs > Outer > inner"),
            (30, "… > file.rs > Outer > inner"),
            (21, "file.rs > … > inner"),
            (15, "file.rs > inner"),
            (10, "… > inner"),
            (5, "inner"),
        ] {
            let mut segments = Vec::from(
                ["directory", "file.rs", "Outer", "inner"]
                    .map(|s| Segment::new(s, None, Style::default(), None)),
            );
            fit(&mut segments, Some(1), columns, 3, Style::default());
            assert_eq!(
                segments
                    .iter()
                    .map(|s| s.text.as_ref())
                    .collect::<Vec<_>>()
                    .join(" > "),
                expected
            );
        }
    }
}
