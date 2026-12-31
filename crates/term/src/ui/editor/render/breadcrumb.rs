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

struct Segment<'a> {
    text: Cow<'a, str>,
    icon: Option<Icon>,
    style: Style,
    width: usize,
}

fn width(text: &str) -> usize {
    visible_grapheme_widths(text).sum()
}

impl<'a> Segment<'a> {
    fn new(text: impl Into<Cow<'a, str>>, icon: Option<Icon>, style: Style) -> Self {
        let text = text.into();
        let icon = icon.map(Icon::with_no_left_padding);
        let width = width(&text) + icon.map_or(0, |icon| width(icon.glyph().as_str()));
        Self {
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
        segments.insert(marker, Segment::new("…", None, separator_style));
    }
}

pub(super) fn render(
    editor: &Editor,
    doc: PresentedDocument<'_>,
    view: &View,
    area: Rect,
    surface: &mut Surface,
) {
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
    surface.clear_with(area, base);

    let mut segments = Vec::new();
    let mut file = None;
    if bar.path != BreadcrumbPathOptions::None
        && let Some(path) = doc.source().display_path()
    {
        let mut components = path.components();
        if let Some(name) = components.next_back() {
            if bar.path == BreadcrumbPathOptions::Full {
                let style = base.patch(theme.get("ui.text.directory"));
                segments.extend(
                    components
                        .map(|dir| Segment::new(dir.as_os_str().to_string_lossy(), None, style)),
                );
            }
            let icon = config
                .icons
                .then(|| ICONS.fs().file().get_with_style_or_default(path, theme));
            file = Some(segments.len());
            segments.push(Segment::new(name.as_os_str().to_string_lossy(), icon, base));
        }
    }

    let symbols = doc.breadcrumbs(view.id).unwrap_or_default();
    let symbols = match bar.symbols {
        BreadcrumbSymbolOptions::Full => symbols,
        BreadcrumbSymbolOptions::Last => &symbols[symbols.len().saturating_sub(1)..],
        BreadcrumbSymbolOptions::None => &[],
    };
    for (index, symbol) in symbols.iter().enumerate() {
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
        segments.push(Segment::new(symbol.name.as_ref(), icon, style));
    }

    let mut x = area.x.saturating_add(1);
    let available = usize::from(area.right().saturating_sub(x));
    let gap = width(&bar.separator);
    fit(&mut segments, file, available, gap, separator_style);
    for (index, segment) in segments.iter().enumerate() {
        if index != 0 {
            x = surface
                .set_stringn(x, area.y, &bar.separator, gap, separator_style)
                .0;
        }
        if let Some(icon) = segment.icon.filter(|_| segment.width <= available) {
            x = surface
                .set_stringn(
                    x,
                    area.y,
                    icon.glyph().as_str(),
                    available,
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
                    .map(|s| Segment::new(s, None, Style::default())),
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
