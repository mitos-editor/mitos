//! Context belongs to one open review. A gap is identified by its unchanged
//! source interval, never by a header or display row that can move or disappear.

use super::{Review, ReviewLineKind};
use std::collections::BTreeMap;
use std::ops::Range;

const DEFAULT_CONTEXT: usize = 3;

#[derive(Clone, Copy, Debug)]
pub enum ContextAction {
    Set(usize),
    Increase(usize),
    Decrease(usize),
    Full,
    Toggle,
    Expand,
    Up,
    Down,
}

#[derive(Clone, Debug)]
pub struct ReviewContext {
    lines: usize,
    full: bool,
    // Additional lines visible from the preceding and following excerpts.
    extra: BTreeMap<(usize, usize), (usize, usize)>,
}

#[derive(Clone, Debug)]
pub(super) struct Gap {
    pub lines: Range<usize>,
    pub hidden: Range<usize>,
    pub row: Option<usize>,
}

impl Default for ReviewContext {
    fn default() -> Self {
        Self::new(DEFAULT_CONTEXT)
    }
}

impl ReviewContext {
    fn new(lines: usize) -> Self {
        Self {
            lines,
            full: false,
            extra: BTreeMap::new(),
        }
    }

    pub(super) fn gap(&self, lines: Range<usize>, first: bool, last: bool) -> Gap {
        let (down, up) = self
            .extra
            .get(&(lines.start, lines.end))
            .copied()
            .unwrap_or_default();
        let count = if self.full { lines.len() } else { self.lines };
        let start = if first {
            lines.start
        } else {
            lines
                .start
                .saturating_add(count)
                .saturating_add(down)
                .min(lines.end)
        };
        let end = if last {
            lines.end
        } else {
            lines.end.saturating_sub(count).saturating_sub(up)
        };
        Gap {
            lines,
            hidden: start..end.max(start),
            row: None,
        }
    }

    fn open(&mut self, gap: &Gap) {
        self.extra.insert(
            (gap.lines.start, gap.lines.end),
            (gap.lines.len(), gap.lines.len()),
        );
    }

    /// Compact reviews navigate by header. Expanded excerpts can share one
    /// header for the whole file, so visit each run of changes directly.
    pub fn motion_rows(&self, review: &Review) -> Vec<usize> {
        use ReviewLineKind::*;
        let expanded = self.full || self.lines > DEFAULT_CONTEXT || !self.extra.is_empty();
        let mut targets = Vec::new();
        let mut in_change = false;
        for (row, line) in review.lines.iter().enumerate() {
            if !expanded {
                if line.kind == Header {
                    targets.push(row);
                }
            } else if line.kind != Notice {
                let changed = matches!(line.kind, Added | Removed);
                if changed && !in_change {
                    targets.push(row);
                }
                in_change = changed;
            }
        }
        targets
    }

    /// Grow the outside edges of the whole visible excerpt. When two excerpts
    /// meet they become one, just as when increasing the global context.
    pub fn change(
        &mut self,
        review: &Review,
        row: usize,
        action: ContextAction,
    ) -> Result<(), &'static str> {
        use ContextAction::*;
        if review.gaps.is_empty() {
            return Err("No context available in this review");
        }
        if matches!(action, Toggle | Expand)
            && let Some(marker) = review.gaps.iter().find(|gap| gap.row == Some(row))
        {
            self.open(marker);
            return Ok(());
        }
        match action {
            Set(n) => *self = Self::new(n),
            Increase(n) => *self = Self::new(self.lines.saturating_add(n)),
            Decrease(n) => *self = Self::new(self.lines.saturating_sub(n)),
            Full => self.full = !self.full,
            Toggle => {
                let line = review
                    .lines
                    .get(row)
                    .filter(|line| line.kind == ReviewLineKind::Context)
                    .and_then(|line| line.after)
                    .ok_or("Place the cursor on unchanged lines or a gap")?;
                let gap = review
                    .gaps
                    .iter()
                    .find(|gap| gap.lines.contains(&line))
                    .ok_or("No unchanged region at the cursor")?;
                let key = (gap.lines.start, gap.lines.end);
                if self.full {
                    // Folding one region in full-file mode leaves the others open.
                    let mut visible = Self::new(self.lines);
                    for (i, other) in review.gaps.iter().enumerate() {
                        if !visible
                            .gap(other.lines.clone(), i == 0, i == review.hunks.len())
                            .hidden
                            .is_empty()
                        {
                            visible.open(other);
                        }
                    }
                    if !visible.extra.contains_key(&key) {
                        return Err("This region already fits within the current context");
                    }
                    *self = visible;
                }
                if self.extra.remove(&key).is_some() {
                    return Ok(());
                }
                if gap.row.is_some() {
                    self.open(gap);
                } else {
                    return Err("This region already fits within the current context");
                }
            }
            Expand | Up | Down => {
                let above = review
                    .gaps
                    .iter()
                    .enumerate()
                    .rfind(|(_, g)| g.row.is_some_and(|r| r <= row))
                    .filter(|(index, _)| *index < review.hunks.len());
                let below = review
                    .gaps
                    .iter()
                    .enumerate()
                    .find(|(_, g)| g.row.is_some_and(|r| r >= row))
                    .filter(|(index, _)| *index > 0);
                let mut changed = false;
                if !matches!(action, Down)
                    && let Some((_, gap)) = above
                {
                    self.extra
                        .entry((gap.lines.start, gap.lines.end))
                        .or_default()
                        .1 += DEFAULT_CONTEXT;
                    changed = true;
                }
                if !matches!(action, Up)
                    && let Some((_, gap)) = below
                {
                    self.extra
                        .entry((gap.lines.start, gap.lines.end))
                        .or_default()
                        .0 += DEFAULT_CONTEXT;
                    changed = true;
                }
                if !changed {
                    return Err("Excerpt cannot be expanded further");
                }
            }
        }
        Ok(())
    }
}

impl Review {
    /// The displayed marker for an after-side source line hidden by context.
    pub fn hidden_row(&self, line: usize) -> Option<usize> {
        let gap = self
            .gaps
            .get(self.gaps.partition_point(|g| g.hidden.end <= line))?;
        gap.row.filter(|_| gap.hidden.contains(&line))
    }

    pub fn hidden_lines(&self, row: usize) -> Option<Range<usize>> {
        self.gaps
            .iter()
            .find(|g| g.row == Some(row))
            .map(|g| g.hidden.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::Rope;

    #[test]
    fn expanding_touching_excerpts_merges_them_and_toggle_restores_the_gap() {
        let before: String = (0..32).map(|i| format!("line {i}\n")).collect();
        let after = Rope::from(
            before
                .replace("line 8\n", "first\n")
                .replace("line 18\n", "second\n"),
        );
        let before = Rope::from(before);
        let diff = Review::new(before.clone(), after.clone(), None);
        let render = |context: &ReviewContext| diff.with_context(&before, &after, context);
        let mut context = ReviewContext::default();
        let review = render(&context);
        let marker = review.hidden_row(13).unwrap();
        assert_eq!(review.hidden_lines(marker), Some(12..15));
        let first = review
            .lines
            .iter()
            .position(|line| line.after == Some(8))
            .unwrap();
        context.change(&review, first, ContextAction::Down).unwrap();
        let merged = render(&context);
        assert!(merged.hidden_row(13).is_none());
        assert_eq!(
            merged
                .lines
                .iter()
                .filter(|line| line.kind == ReviewLineKind::Header)
                .count(),
            1
        );
        assert_eq!(merged.hidden_lines(0), Some(0..5));
        assert_eq!(merged.hidden_lines(merged.lines.len() - 1), Some(22..32));
        let row = merged
            .lines
            .iter()
            .position(|line| line.after == Some(13))
            .unwrap();
        context.change(&merged, row, ContextAction::Toggle).unwrap();
        assert_eq!(render(&context).hidden_lines(marker), Some(12..15));

        context.change(&review, first, ContextAction::Full).unwrap();
        let full = render(&context);
        let targets = context.motion_rows(&full);
        assert_eq!(targets.len(), 2);
        assert_eq!(full.lines[targets[0]].before, Some(8));
        assert_eq!(full.lines[targets[1]].before, Some(18));
        let row = full
            .lines
            .iter()
            .position(|line| line.after == Some(13))
            .unwrap();
        context.change(&full, row, ContextAction::Toggle).unwrap();
        let folded = render(&context);
        assert!(folded.hidden_row(13).is_some());
        assert!(folded.hidden_row(0).is_none());
        assert!(folded.hidden_row(31).is_none());
    }

    #[test]
    fn zero_context_keeps_deletion_targets() {
        let base = Rope::from("a\nb\nc\nd\n");
        let current = Rope::from("a\nb\nd\n");
        let compact = Review::new(base.clone(), current.clone(), None).with_context(
            &base,
            &current,
            &ReviewContext::new(0),
        );
        assert_eq!(compact.after_line_at(1), Some(2));
        assert_eq!(compact.after_line_at(2), Some(2));
        assert_eq!(compact.hidden_lines(0), Some(0..2));
        assert_eq!(compact.hidden_lines(3), Some(2..3));
    }

    #[test]
    fn changing_context_preserves_changed_spans_on_both_sides() {
        let prefix = "same\n".repeat(10);
        let base = Rope::from(format!("{prefix}old value\n"));
        let current = Rope::from(format!("{prefix}newer value\n"));
        let mut review = Review::new(base.clone(), current.clone(), None);
        let start = prefix.len();
        review.annotate(
            &base,
            &current,
            crate::syntax::Changes {
                before: std::iter::once(start..start + 3).collect(),
                after: std::iter::once(start..start + 5).collect(),
            },
        );
        for n in [0, 3, usize::MAX] {
            let displayed = review.with_context(&base, &current, &ReviewContext::new(n));
            let edits: Vec<_> = displayed
                .lines
                .iter()
                .filter_map(|line| {
                    line.changes
                        .as_ref()
                        .map(|ranges| (line.text.as_str(), ranges.as_slice()))
                })
                .collect();
            assert_eq!(
                edits,
                [
                    ("old value", std::slice::from_ref(&(0..3))),
                    ("newer value", std::slice::from_ref(&(0..5))),
                ]
            );
        }
    }
}
