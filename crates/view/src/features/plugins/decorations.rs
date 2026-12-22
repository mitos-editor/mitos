//! Decorations belong to a provider and a single document revision.
use crate::Document;
use editor_core::highlight::OverlayHighlights;
use std::{collections::BTreeMap, ops::Range};
use stdx::rope::RopeExt as _;
use text_layout::text_annotations::{InlineAnnotation, TextAnnotations};
use theme::{Style, Theme};

#[derive(Default)]
pub(crate) struct Layer {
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
        use plugins::DecorationKind;
        if items.is_empty() {
            self.plugin_decorations.remove(provider);
            return;
        }
        let mut layer = Layer::default();
        for item in items {
            let start = item.span.start as usize;
            match item.kind {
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
        self.plugin_decorations.insert(provider.into(), layer);
    }

    pub(crate) fn annotate_plugins<'a>(
        &'a self,
        theme: Option<&Theme>,
        annotations: &mut TextAnnotations<'a>,
    ) {
        let hint = theme.and_then(|t| t.find_highlight("ui.virtual.inlay-hint"));
        for hints in self.plugin_features.hints() {
            annotations.add_inline_annotations(hints, hint);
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
                .plugin_features()
                .filter_map(|(_, item)| match item {
                    plugins::LanguageFeature::Link((span, _)) => {
                        Some(span.start as usize..span.end as usize)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            if !ranges.is_empty() {
                ranges.sort_by_key(|r| r.start);
                overlays.push(OverlayHighlights::Homogeneous { highlight, ranges });
            }
        }
        for layer in self.plugin_decorations.values() {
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
