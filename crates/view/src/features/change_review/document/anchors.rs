//! Context changes can hide selections and merge excerpts. Map both endpoints
//! by source side and line, including when many context lines have identical text.

use super::{Document, Review, ReviewLineKind, Selection, SelectionRange};
use crate::ViewId;
use std::collections::HashMap;
use stdx::rope::RopeExt as _;

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Line {
    Before(usize),
    After(usize),
    End,
}

#[derive(Clone, Copy)]
struct Anchor {
    line: Line,
    column: usize,
}

pub(super) struct Anchors {
    displayed: Selection,
    ranges: Vec<(Anchor, Anchor)>,
    primary: usize,
}

impl Anchors {
    fn capture(doc: &Document, view: ViewId, review: &Review) -> Self {
        let selection = doc.selection(view);
        let anchor = |pos| {
            let row = doc.text().char_to_line_idx(pos);
            let line = match review.lines.get(row) {
                Some(line) if line.kind == ReviewLineKind::Removed => {
                    Line::Before(line.before.unwrap())
                }
                Some(line) if line.after.is_some() => Line::After(line.after.unwrap()),
                _ => {
                    return Anchor {
                        line: review
                            .hidden_lines(row)
                            .map(|range| range.start)
                            .or_else(|| review.after_line_at(row))
                            .map_or(Line::End, Line::After),
                        column: 0,
                    }
                }
            };
            Anchor {
                line,
                column: pos - doc.text().line_to_char_idx(row),
            }
        };
        Self {
            displayed: selection.clone(),
            ranges: selection
                .iter()
                .map(|range| (anchor(range.anchor), anchor(range.head)))
                .collect(),
            primary: selection.primary_index(),
        }
    }
}

pub(super) fn capture(doc: &Document) -> HashMap<ViewId, Anchors> {
    let state = doc.review().unwrap();
    doc.view_ids()
        .filter(|&id| {
            state
                .anchors
                .get(&id)
                .is_none_or(|a| &a.displayed != doc.selection(id))
        })
        .map(|id| (id, Anchors::capture(doc, id, &state.review)))
        .collect()
}

pub(super) fn restore(doc: &mut Document) {
    let mut anchors = std::mem::take(&mut doc.review_mut().unwrap().anchors);
    let review = doc.review().unwrap().review.clone();
    let mut rows = HashMap::new();
    for (i, row) in review.lines.iter().enumerate() {
        if let Some(after) = row.after {
            rows.insert(Line::After(after), i);
        } else if let Some(before) = row.before {
            rows.insert(Line::Before(before), i);
        }
    }
    anchors.retain(|&id, saved| {
        if doc.try_selection(id).is_none() {
            return false;
        }
        let mut hidden = false;
        let mut locate = |a: Anchor| {
            if let Some(&row) = rows.get(&a.line) {
                return doc.text().line_to_char_idx(row) + a.column;
            }
            if let Line::After(line) = a.line
                && let Some(row) = review.hidden_row(line)
            {
                hidden = true;
                return doc.text().line_to_char_idx(row);
            }
            doc.text().len_chars()
        };
        let ranges = saved
            .ranges
            .iter()
            .map(|&(a, b)| SelectionRange::new(locate(a), locate(b)))
            .collect();
        doc.set_selection(id, Selection::new(ranges, saved.primary));
        saved.displayed = doc.selection(id).clone();
        hidden
    });
    doc.review_mut().unwrap().anchors = anchors;
}
