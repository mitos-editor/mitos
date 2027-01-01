//! Native diff presentation. The renderer accepts arbitrary immutable text reviews.

use crate::compositor::DrawContext;
use std::{sync::Arc, time::Duration};

use event::TaskHandle;
use tokio::sync::{oneshot, Semaphore};
use tui::{
    buffer::Buffer,
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};
use view::{
    features::change_review::{
        Review, ReviewLineKind, ReviewRequest, ReviewSnapshot, ReviewSource,
    },
    graphics::Rect,
};

use crate::{
    compositor::{Component, Context, Event, EventResult},
    ui::panel,
};

#[cfg(feature = "git")]
mod commit;
#[cfg(feature = "git")]
pub use commit::CommitReviewPreview;
#[cfg(feature = "git")]
mod historical;
#[cfg(feature = "git")]
pub use historical::HistoricalReviewPreview;
mod conflicts;
mod picker;
pub use picker::ChangeReviewPreview;
pub(crate) mod document;
mod hunk;
pub use hunk::HunkReviewView;

pub(super) fn move_marker(partner: usize, row: usize) -> &'static str {
    if partner < row {
        "↑"
    } else {
        "↓"
    }
}

/// Compact presentation for hunk popups and picker previews.
pub struct ReviewView {
    pub title: String,
    pub review: Arc<Review>,
    source: Option<Arc<ReviewSource>>,
    offset: usize,
    horizontal: usize,
    keys: ui_core::keymap::KeymapState,
}

impl ReviewView {
    pub const ID: &'static str = "change-review";

    pub fn new(title: String, review: Review) -> Self {
        Self::from_shared(title, Arc::new(review))
    }

    pub fn from_shared(title: String, review: Arc<Review>) -> Self {
        Self {
            title,
            review,
            source: None,
            offset: 0,
            horizontal: 0,
            keys: ui_core::keymap::KeymapState::default(),
        }
    }

    pub fn with_source(mut self, source: Arc<ReviewSource>) -> Self {
        self.source = Some(source);
        self
    }

    fn scroll_action(&mut self, action: crate::keymap::component::DiffAction) -> bool {
        use crate::keymap::component::DiffAction;
        self.horizontal = match action {
            DiffAction::ScrollLeft => self.horizontal.saturating_sub(8),
            DiffAction::ScrollRight => self
                .horizontal
                .saturating_add(8)
                .min(self.review.max_line_chars()),
            DiffAction::Restore => return false,
        };
        true
    }

    fn draw(&self, area: Rect, surface: &mut Buffer, cx: &DrawContext, scroll: usize) {
        if area.is_empty() {
            return;
        }
        let theme = &cx.editor.theme;
        let layout = if self.review.layout_only {
            " · layout only"
        } else {
            ""
        };
        let heading = format!(
            "{}{layout}  +{} −{}",
            literal(&self.title),
            self.review.additions,
            self.review.deletions
        );
        surface.set_stringn(
            area.x,
            area.y,
            heading,
            area.width as usize,
            theme.get("ui.text.focus"),
        );
        let heading_rows = 1u16;
        let number_width = self.review.line_number_width();
        for (row, line) in self
            .review
            .lines
            .iter()
            .skip(scroll)
            .take(area.height.saturating_sub(heading_rows) as usize)
            .enumerate()
        {
            let (prefix, style) = match line.kind {
                ReviewLineKind::Context => (" ", theme.get("ui.text")),
                ReviewLineKind::Removed => ("−", theme.get("diff.minus")),
                ReviewLineKind::Added => ("+", theme.get("diff.plus")),
                ReviewLineKind::Header => (" ", theme.get("diff.delta")),
                ReviewLineKind::Notice => (" ", theme.get("ui.text.inactive")),
            };
            let prefix = line
                .move_partner
                .map_or(prefix, |other| move_marker(other, scroll + row));
            let row_area = Rect::new(area.x, area.y + row as u16 + heading_rows, area.width, 1);
            let line_style = line_style(theme, line.kind);
            surface.set_style(row_area, line_style);
            let marker_style = match line.kind {
                ReviewLineKind::Added => theme.get("diff.plus.gutter"),
                ReviewLineKind::Removed => theme.get("diff.minus.gutter"),
                _ => style,
            };
            let number = |value: Option<usize>| {
                value.map_or_else(
                    || " ".repeat(number_width),
                    |value| format!("{:>number_width$}", value + 1),
                )
            };
            let numbers = if area.width as usize > number_width * 2 + 7 {
                let (before, after) = self.review.line_numbers(line);
                format!("{} {} ", number(before), number(after))
            } else {
                String::new()
            };
            let mut spans = vec![
                Span::styled(numbers, theme.get("ui.linenr")),
                Span::styled(format!("{prefix} "), marker_style),
            ];
            let syntax = self
                .source
                .as_ref()
                .and_then(|source| document::row_syntax_styles(source, line, theme));
            spans.extend(source_spans(
                &line.text,
                line.changes.as_deref(),
                syntax.as_deref(),
                self.horizontal,
                area.width as usize,
                if line.changes.is_some() {
                    theme.get("ui.text")
                } else {
                    style
                },
                if syntax.is_some() {
                    word_scope(line.kind)
                        .and_then(|scope| theme.try_get_exact(scope))
                        .unwrap_or_default()
                } else {
                    style.add_modifier(view::graphics::Modifier::BOLD)
                },
            ));
            let text = Line::from(spans);
            Paragraph::new(text).render(row_area, surface);
        }
    }
}

#[cfg(test)]
mod tests;

impl Component for ReviewView {
    fn render(&mut self, area: Rect, surface: &mut Buffer, cx: &mut DrawContext) {
        self.draw(
            panel::content_area(area),
            surface,
            cx,
            cx.scroll.unwrap_or(self.offset),
        );
    }
    fn required_size(&mut self, viewport: (u16, u16)) -> Option<(u16, u16)> {
        Some((
            viewport.0,
            (self.review.lines.len() + 1 + panel::VERTICAL_INSET as usize).min(u16::MAX as usize)
                as u16,
        ))
    }
    fn has_pending_keys(&self) -> bool {
        self.keys.is_pending()
    }
    fn handle_event(&mut self, event: &Event, cx: &mut Context) -> EventResult {
        use ui_core::keymap::Lookup;
        let Event::Key(key) = event else {
            return EventResult::Ignored(None);
        };
        match self
            .keys
            .lookup(&cx.config.current.component_keys.diff, *key)
        {
            Lookup::Pending => EventResult::Consumed(None),
            Lookup::Unbound => EventResult::Ignored(None),
            Lookup::Actions(actions) => {
                for action in actions {
                    if !self.scroll_action(*action) {
                        return EventResult::Ignored(None);
                    }
                }
                EventResult::Consumed(None)
            }
        }
    }
}

fn word_scope(kind: ReviewLineKind) -> Option<&'static str> {
    match kind {
        ReviewLineKind::Added => Some("diff.plus.word"),
        ReviewLineKind::Removed => Some("diff.minus.word"),
        _ => None,
    }
}

/// Theme overrides use `diff.plus.line` / `diff.minus.line`. Existing RGB themes
/// get a subtle tint; terminal palettes keep their own selection background.
pub(crate) fn line_style(theme: &theme::Theme, kind: ReviewLineKind) -> view::graphics::Style {
    let scope = match kind {
        ReviewLineKind::Added => "diff.plus",
        ReviewLineKind::Removed => "diff.minus",
        ReviewLineKind::Header => return theme.get("ui.text.inactive"),
        _ => return theme.get("ui.text"),
    };
    if let Some(style) = theme.try_get_exact(&format!("{scope}.line")) {
        return style;
    }
    let mut style = theme.get("ui.text");
    style.bg = theme.tinted_background(theme.get(scope).fg).or_else(|| {
        let selection = theme.get("ui.selection");
        selection.bg.or_else(|| {
            selection
                .add_modifier
                .contains(view::graphics::Modifier::REVERSED)
                .then_some(selection.fg)
                .flatten()
        })
    });
    style
}

/// Keep controls literal; escape sequences and Markdown in source files are text.
fn literal(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => result.push_str("    "),
            c if c.is_control() => result.push('�'),
            c => result.push(c),
        }
    }
    result
}

fn source_spans(
    text: &str,
    ranges: Option<&[std::ops::Range<usize>]>,
    syntax: Option<&[(usize, theme::Style)]>,
    offset: usize,
    width: usize,
    normal: view::graphics::Style,
    changed: view::graphics::Style,
) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut content = String::new();
    let mut previous = normal;
    let mut syntax_index = 0;
    let mut syntax_style = normal;
    let mut range_index = 0;
    for (position, (byte, ch)) in text.char_indices().enumerate().skip(offset).take(width) {
        if let Some(syntax) = syntax {
            while syntax_index < syntax.len() && syntax[syntax_index].0 <= position {
                syntax_style = syntax[syntax_index].1;
                syntax_index += 1;
            }
        }
        let emphasized = ranges.is_some_and(|ranges| {
            while range_index < ranges.len() && ranges[range_index].end <= byte {
                range_index += 1;
            }
            ranges
                .get(range_index)
                .is_some_and(|range| range.contains(&byte))
        });
        let style = if emphasized {
            syntax_style.patch(changed)
        } else {
            syntax_style
        };
        if style != previous && !content.is_empty() {
            spans.push(Span::styled(std::mem::take(&mut content), previous));
        }
        previous = style;
        match ch {
            '\t' => content.push_str("    "),
            ch if ch.is_control() => content.push('�'),
            ch => content.push(ch),
        }
    }
    if !content.is_empty() {
        spans.push(Span::styled(content, previous));
    }
    spans
}

const PREVIEW_DELAY: Duration = Duration::from_millis(60);

/// Delay reads while the user moves through history, then wake the picker on completion.
#[cfg(feature = "git")]
fn delayed_preview<T: Send + 'static>(
    cancel: TaskHandle,
    redraw: event::Redraw,
    read: impl Future<Output = T> + Send + 'static,
) -> oneshot::Receiver<T> {
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let work = async {
            tokio::time::sleep(PREVIEW_DELAY).await;
            let result = read.await;
            if !cancel.is_canceled() {
                let _ = tx.send(result);
                redraw.request();
            }
        };
        event::cancelable_future(work, &cancel).await;
    });
    rx
}

struct Pending {
    request: Arc<ReviewRequest>,
    result: oneshot::Receiver<anyhow::Result<Arc<ReviewSnapshot>>>,
}

fn load(
    request: Arc<ReviewRequest>,
    previous: Option<Arc<ReviewSnapshot>>,
    worker: Arc<Semaphore>,
    cancel: TaskHandle,
    tx: oneshot::Sender<anyhow::Result<Arc<ReviewSnapshot>>>,
    redraw: event::Redraw,
) {
    tokio::spawn(async move {
        let work = async {
            if previous.is_none() {
                tokio::time::sleep(PREVIEW_DELAY).await;
            }
            let Ok(permit) = worker.acquire_owned().await else {
                return;
            };
            let check = cancel.clone();
            let result = request.run(previous, check).await;
            drop(permit);
            if !cancel.is_canceled() {
                let _ = tx.send(result);
                redraw.request();
            }
        };
        event::cancelable_future(work, &cancel).await;
    });
}
