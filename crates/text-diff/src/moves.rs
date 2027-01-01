//! Pair displaced rows after line alignment. The original source coordinates
//! remain authoritative for navigation, restoration and change counts.

use crate::{ReviewLine, ReviewLineKind};
use std::collections::HashMap;
use std::ops::Range;

#[derive(Default)]
struct Occurrences {
    removed: Option<(usize, usize)>,
    added: Option<(usize, usize)>,
    repeated: bool,
}

// Only distinctive lines unique on both sides can anchor a move. Never pair
// the two halves of one replacement, even if all that changed was indentation.
fn anchors(rows: &[ReviewLine]) -> Vec<(usize, usize)> {
    let mut index = HashMap::<&str, Occurrences>::new();
    let mut group = 0;
    for (i, row) in rows.iter().enumerate() {
        let added = match row.kind {
            ReviewLineKind::Removed => false,
            ReviewLineKind::Added => true,
            _ => {
                group += 1;
                continue;
            }
        };
        let text = row.text.trim_start();
        if text.chars().filter(|c| c.is_alphanumeric()).take(4).count() < 4 {
            continue;
        }
        let entry = index.entry(text).or_default();
        let slot = if added {
            &mut entry.added
        } else {
            &mut entry.removed
        };
        entry.repeated |= slot.replace((i, group)).is_some();
    }
    let mut pairs: Vec<_> = index
        .into_values()
        .filter_map(|entry| {
            let (old, from) = entry.removed?;
            let (new, to) = entry.added?;
            (!entry.repeated && from != to).then_some((old, new))
        })
        .collect();
    pairs.sort_unstable();
    pairs
}

pub(super) fn detect(rows: &mut [ReviewLine]) {
    let anchors = anchors(rows);
    // Compare only consecutive anchors with equal spacing. This bounds the
    // search even for generated files containing thousands of similar lines.
    let runs = anchors
        .chunk_by(|&(a, b), &(c, d)| {
            if d <= b || c - a != d - b {
                return false;
            }
            // Allow one edited line between anchors, including when there
            // are intervening braces, blank lines or repeated statements.
            let mut edits = 0;
            (1..c - a).all(|i| {
                let (left, right) = (&rows[a + i], &rows[b + i]);
                edits += usize::from(!same(left, right));
                paired(left, right) && edits <= 1
            })
        })
        .filter(|run| run.len() >= 2)
        .collect::<Vec<_>>();
    for run in runs {
        let (mut old, mut new) = run[0];
        let mut len = run.last().unwrap().0 - old + 1;
        while old > 0 && new > 0 && same(&rows[old - 1], &rows[new - 1]) {
            old -= 1;
            new -= 1;
            len += 1;
        }
        while old + len < rows.len()
            && new + len < rows.len()
            && same(&rows[old + len], &rows[new + len])
        {
            len += 1;
        }
        if len < 3 || (0..len).any(|i| !paired(&rows[old + i], &rows[new + i])) {
            continue;
        }
        let edits = (0..len)
            .filter(|i| !same(&rows[old + i], &rows[new + i]))
            .count();
        if edits * 4 > len {
            continue;
        }
        for i in 0..len {
            let (a, b) = (old + i, new + i);
            let before = emphasis(&rows[a].text, &rows[b].text);
            let after = emphasis(&rows[b].text, &rows[a].text);
            rows[a].move_partner = Some(b);
            rows[b].move_partner = Some(a);
            rows[a].changes = Some(before);
            rows[b].changes = Some(after);
        }
    }
}

fn paired(a: &ReviewLine, b: &ReviewLine) -> bool {
    a.kind == ReviewLineKind::Removed
        && b.kind == ReviewLineKind::Added
        && a.move_partner.is_none()
        && b.move_partner.is_none()
}

fn same(a: &ReviewLine, b: &ReviewLine) -> bool {
    paired(a, b) && a.text.trim_start() == b.text.trim_start()
}

// Strip shared prefix and suffix on character boundaries, retaining byte
// coordinates into the literal line (including its original indentation).
fn emphasis(text: &str, other: &str) -> Vec<Range<usize>> {
    let a = text.trim_start();
    let b = other.trim_start();
    let prefix = a
        .chars()
        .zip(b.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let suffix = a[prefix..]
        .chars()
        .rev()
        .zip(b[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let range = text.len() - a.len() + prefix..text.len() - suffix;
    (!range.is_empty()).then_some(range).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use crate::{Review, ReviewLineKind};
    use editor_core::Rope;

    fn moved(old: &str, new: &str) -> Review {
        let middle: String = (0..20).map(|i| format!("keep {i}\n")).collect();
        Review::new(
            Rope::from(format!("{old}{middle}")),
            Rope::from(format!("{middle}{new}")),
            None,
        )
    }

    #[test]
    fn pairs_reindented_moves_and_emphasizes_only_the_edit() {
        let review = moved(
            "fn render() {\n    draw(\"中\");\n    finish();\n}\n",
            "  fn render() {\n      draw(\"é\");\n      finish();\n  }\n",
        );
        assert_eq!((review.additions, review.deletions), (4, 4));
        let linked: Vec<_> = review
            .lines
            .iter()
            .enumerate()
            .filter(|(_, row)| row.move_partner.is_some())
            .collect();
        assert_eq!(linked.len(), 8);
        for (i, row) in linked {
            let other = &review.lines[row.move_partner.unwrap()];
            assert_eq!(other.move_partner, Some(i));
            assert_ne!(other.kind, row.kind);
            assert_eq!(review.line_numbers(row), review.line_numbers(other));
            let (before, after) = review.line_numbers(row);
            assert_eq!(before.unwrap() + 20, after.unwrap());
            assert!(row.before.is_none() || row.after.is_none());
            let spans = row.changes.as_ref().unwrap();
            if row.text.contains("draw") {
                assert_eq!(spans.len(), 1);
                assert_eq!(
                    &row.text[spans[0].clone()],
                    if row.kind == ReviewLineKind::Added {
                        "é"
                    } else {
                        "中"
                    }
                );
            } else {
                assert!(spans.is_empty());
            }
        }
    }

    #[test]
    fn avoids_repeated_lines_delimiters_and_in_place_replacements() {
        for text in ["}\n}\n}\n", "first();\nsecond();\nfirst();\nsecond();\n"] {
            assert!(moved(text, text)
                .lines
                .iter()
                .all(|line| line.move_partner.is_none()));
        }
        let review = Review::new(
            Rope::from("first();\nsecond();\nthird();\n"),
            Rope::from(" first();\n second();\n third();\n"),
            None,
        );
        assert!(review.lines.iter().all(|row| row.move_partner.is_none()));
    }
}
