//! Decorations belong to a provider and a single document revision.
use crate::{Document, ViewId};
use editor_core::highlight::OverlayHighlights;
use std::{collections::BTreeMap, ops::Range};
use stdx::rope::RopeExt as _;
use text_layout::text_annotations::{Conceal, InlineAnnotation, TextAnnotations};
use theme::{Style, Theme};

#[derive(Default)]
pub(crate) struct Layer {
    conceals: Vec<(usize, Conceal)>,
    inline: BTreeMap<String, Vec<InlineAnnotation>>,
    highlights: BTreeMap<String, Vec<Range<usize>>>,
    markers: BTreeMap<usize, (String, String)>,
}

pub(crate) type Decorations = BTreeMap<String, Layer>;

impl Document {
    pub(super) fn set_plugin_decorations(
        &mut self,
        provider: &str,
        items: Vec<plugins::Decoration>,
    ) {
        if items.is_empty() {
            self.plugin_decorations.remove(provider);
            return;
        }
        let layer = self.plugin_layer(items);
        self.plugin_decorations.insert(provider.into(), layer);
    }

    pub(super) fn plugin_layer(&self, items: Vec<plugins::Decoration>) -> Layer {
        use plugins::DecorationKind;
        let mut layer = Layer::default();
        for item in items {
            let start = item.span.start as usize;
            match item.kind {
                DecorationKind::Conceal | DecorationKind::Replace => {
                    let span = start..item.span.end as usize;
                    let range = if item.text.is_empty() {
                        Conceal::hidden(span)
                    } else {
                        Conceal::new(span).with_text(&item.text)
                    };
                    let line = self.text().slice(..).char_to_line_idx(start);
                    layer.conceals.push((line, range));
                }
                DecorationKind::Highlight => layer
                    .highlights
                    .entry(item.scope)
                    .or_default()
                    .push(start..item.span.end as usize),
                DecorationKind::VirtualText => layer
                    .inline
                    .entry(item.scope)
                    .or_default()
                    .push(InlineAnnotation::new(start, item.text.as_str())),
                DecorationKind::Gutter => {
                    layer.markers.insert(
                        self.text().slice(..).char_to_line_idx(start),
                        (item.scope, item.text),
                    );
                }
            }
        }
        for items in layer.inline.values_mut() {
            items.sort_by_key(|item| item.char_idx);
        }
        for ranges in layer.highlights.values_mut() {
            ranges.sort_by_key(|span| span.start);
            ranges.dedup_by(|next, prev| {
                if next.start <= prev.end {
                    prev.end = prev.end.max(next.end);
                    true
                } else {
                    false
                }
            });
        }
        layer
    }

    pub(crate) fn annotate_plugins<'a>(
        &'a self,
        view: ViewId,
        theme: Option<&Theme>,
        annotations: &mut TextAnnotations<'a>,
    ) {
        if self
            .plugin_decorations
            .values()
            .any(|layer| !layer.conceals.is_empty())
        {
            let text = self.text().slice(..);
            // Selections are ordered and disjoint. Each split reveals only its own cursor lines.
            let mut lines: Vec<_> = self
                .selection(view)
                .ranges()
                .iter()
                .map(|range| text.char_to_line_idx(range.cursor(text)))
                .collect();
            lines.dedup();
            annotations.add_inline_conceals(
                self.plugin_decorations
                    .values()
                    .flat_map(|layer| &layer.conceals)
                    .filter(|(line, _)| lines.binary_search(line).is_err())
                    .map(|(_, conceal)| conceal),
            );
        }
        for layer in self.plugin_decorations.values() {
            for (scope, items) in &layer.inline {
                annotations
                    .add_inline_annotations(items, theme.and_then(|t| t.find_highlight(scope)));
            }
        }
    }

    pub fn plugin_highlights(&self, theme: &Theme, overlays: &mut Vec<OverlayHighlights>) {
        if let Some(highlight) = theme.find_highlight("ui.link") {
            let mut ranges = self
                .plugin_links()
                .map(|(span, _)| span.start as usize..span.end as usize)
                .collect::<Vec<_>>();
            if !ranges.is_empty() {
                ranges.sort_by_key(|r| r.start);
                overlays.push(OverlayHighlights::Homogeneous { highlight, ranges });
            }
        }
        for layer in self
            .plugin_decorations
            .values()
            .chain(self.plugin_features.highlights.values())
        {
            for (scope, ranges) in &layer.highlights {
                if let Some(highlight) = theme.find_highlight(scope) {
                    overlays.push(OverlayHighlights::Homogeneous {
                        highlight,
                        ranges: ranges.clone(),
                    });
                }
            }
        }
    }

    pub fn plugin_marker(&self, line: usize, theme: &Theme) -> Option<(&str, Style)> {
        let (scope, text) = self
            .plugin_decorations
            .values()
            .find_map(|layer| layer.markers.get(&line))?;
        Some((text, theme.get(scope)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arc_swap::ArcSwap;
    use editor_core::{Range, Rope, Selection};
    use std::sync::Arc;

    #[tokio::test]
    async fn reveal_cursor_lines_independently_in_each_view() {
        let mut doc = Document::from(
            Rope::from("a\nb\nc"),
            None,
            Arc::new(ArcSwap::from_pointee(editor_config::Config::default())),
            Arc::new(language::syntax::Loader::default()),
        );
        let mut views = slotmap::SlotMap::<ViewId, ()>::with_key();
        let first = views.insert(());
        let other = views.insert(());
        doc.set_selection(first, Selection::single(0, 1).push(Range::new(4, 5)));
        doc.set_selection(other, Selection::single(2, 3));
        doc.set_plugin_decorations(
            "example.0",
            [0, 2, 4]
                .map(|start| plugins::Decoration {
                    kind: plugins::DecorationKind::Conceal,
                    span: plugins::TextRange {
                        start,
                        end: start + 1,
                    },
                    scope: String::new(),
                    text: String::new(),
                })
                .to_vec(),
        );
        let hidden = |view| {
            let mut annotations = TextAnnotations::default();
            doc.annotate_plugins(view, None, &mut annotations);
            annotations
                .conceals()
                .iter()
                .map(|c| c.range.start)
                .collect::<Vec<_>>()
        };
        assert_eq!(hidden(first), [2]);
        assert_eq!(hidden(other), [0, 4]);
    }
}
