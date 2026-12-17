//! Coordinates after soft wrapping and display annotations.
//!
//! For positions within unwrapped document lines, use the text coordinate
//! helpers in `editor_core` instead.

use crate::{doc_formatter::GraphemeSource, DisplayPosition};
use crate::{
    doc_formatter::{DocumentFormatter, TextFormat},
    text_annotations::TextAnnotations,
};
use editor_core::RopeSlice;
use std::cmp::Ordering;

/// Returns the visual offset from the start of the first visual line
/// in the block that contains anchor.
/// A block begins at a document line or a checkpoint within a long soft-wrapped line.
///
/// Usually you want to use `visual_offset_from_anchor` instead but this function
/// can be useful (and faster) if
/// * You already know the visual position of the block
/// * You only care about the horizontal offset (column) and not the vertical offset (row)
pub fn visual_offset_from_block(
    text: RopeSlice,
    anchor: usize,
    pos: usize,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> (DisplayPosition, usize) {
    let pos = annotations.conceal_at(pos).map_or(pos, |c| c.range.start);
    let mut last_pos = DisplayPosition::default();
    let mut formatter =
        DocumentFormatter::new_at_prev_checkpoint(text, text_fmt, annotations, anchor);
    let block_start = formatter.next_char_pos();

    loop {
        formatter.skip_plain_text(pos, usize::MAX);
        let Some(grapheme) = formatter.next() else {
            break;
        };
        last_pos = grapheme.visual_pos;
        if grapheme.char_idx + grapheme.source.doc_chars() > pos
            || (matches!(grapheme.source, GraphemeSource::Conceal { .. })
                && grapheme.char_idx == pos)
        {
            return (grapheme.visual_pos, block_start);
        }
    }

    (last_pos, block_start)
}

/// Returns the height of the given text when softwrapping
pub fn softwrapped_dimensions(text: RopeSlice, text_fmt: &TextFormat) -> (usize, u16) {
    let last_pos =
        visual_offset_from_block(text, 0, usize::MAX, text_fmt, &TextAnnotations::default()).0;
    if last_pos.row == 0 {
        (1, last_pos.col as u16)
    } else {
        (last_pos.row + 1, text_fmt.viewport_width)
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum VisualOffsetError {
    PosBeforeAnchorRow,
    PosAfterMaxRow,
}

/// Returns the visual offset from the start of the visual line
/// that contains anchor.
pub fn visual_offset_from_anchor(
    text: RopeSlice,
    anchor: usize,
    pos: usize,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
    max_rows: usize,
) -> Result<(DisplayPosition, usize), VisualOffsetError> {
    let pos = annotations.conceal_at(pos).map_or(pos, |c| c.range.start);
    let anchor = annotations
        .conceal_at(anchor)
        .map_or(anchor, |c| c.range.start);
    let mut formatter =
        DocumentFormatter::new_at_prev_checkpoint(text, text_fmt, annotations, anchor);
    let mut anchor_line = None;
    let mut found_pos = None;
    let mut last_pos = DisplayPosition::default();

    let block_start = formatter.next_char_pos();
    if pos < block_start {
        return Err(VisualOffsetError::PosBeforeAnchorRow);
    }

    loop {
        // Visit the first cell of each row for the max_rows check, then
        // advance to whichever of the anchor and target comes next.
        if formatter.next_visual_pos().col > 0 {
            let skip_to = if anchor_line.is_none() && found_pos.is_none() {
                anchor.min(pos)
            } else {
                anchor.max(pos)
            };
            formatter.skip_plain_text(skip_to, usize::MAX);
        }
        let Some(grapheme) = formatter.next() else {
            break;
        };
        last_pos = grapheme.visual_pos;

        if grapheme.char_idx + grapheme.source.doc_chars() > pos
            || (matches!(grapheme.source, GraphemeSource::Conceal { .. })
                && grapheme.char_idx == pos)
        {
            if let Some(anchor_line) = anchor_line {
                last_pos.row -= anchor_line;
                return Ok((last_pos, block_start));
            } else if found_pos.is_none() {
                found_pos = Some(last_pos);
            }
        }
        if (grapheme.char_idx + grapheme.source.doc_chars() > anchor
            || (matches!(grapheme.source, GraphemeSource::Conceal { .. })
                && grapheme.char_idx == anchor))
            && anchor_line.is_none()
        {
            if let Some(mut found_pos) = found_pos {
                return if found_pos.row == last_pos.row {
                    found_pos.row = 0;
                    Ok((found_pos, block_start))
                } else {
                    Err(VisualOffsetError::PosBeforeAnchorRow)
                };
            } else {
                anchor_line = Some(last_pos.row);
            }
        }

        if let Some(anchor_line) = anchor_line
            && grapheme.visual_pos.row >= anchor_line.saturating_add(max_rows)
        {
            return Err(VisualOffsetError::PosAfterMaxRow);
        }
    }

    let anchor_line = anchor_line.unwrap_or(last_pos.row);
    last_pos.row -= anchor_line;

    Ok((last_pos, block_start))
}

/// A source anchor, its remaining display rows, and whether the hit is on a
/// virtual-only row. Collapsed labels remain selectable on every wrapped row.
#[derive(Debug, Clone, Copy)]
pub struct VisualHit {
    /// Nearest selectable document position.
    pub char_idx: usize,
    /// Display rows below the row containing the source anchor.
    pub row_offset: usize,
    /// Whether the target row contains no selectable document or label text.
    pub is_virtual: bool,
}

/// Returns the char index on the visual line `row_offset` below the visual line of
/// the provided char index `anchor` that is closest to the supplied visual `column`.
///
/// If the targeted visual line is entirely covered by virtual text the last
/// char position before the virtual text and a virtual offset is returned instead.
///
/// If no (text) grapheme starts at exactly at the specified column the
/// start of the grapheme to the left is returned. If there is no grapheme
/// to the left (for example if the line starts with virtual text) then the positioning
/// of the next grapheme to the right is returned.
///
/// If the `line` coordinate is beyond the end of the file, the EOF
/// position will be returned.
///
/// If the `column` coordinate is past the end of the given line, the
/// line-end position (in this case, just before the line ending
/// character) will be returned.
///
/// # Returns
///
/// `(real_char_idx, additional_rows)`
///
/// The nearest character idx "closest" (see above) to the specified visual offset
/// on the visual line is returned if the visual line contains any text:
/// On a virtual line or a wrapped continuation of a collapsed label, returns
/// its source anchor together with the remaining vertical offset. Mouse hit
/// testing can use the source anchor; viewport scrolling retains both values.
pub fn char_idx_at_visual_offset(
    text: RopeSlice,
    anchor: usize,
    row_offset: isize,
    column: usize,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> (usize, usize) {
    let hit = hit_test(text, anchor, row_offset, column, text_fmt, annotations);
    (hit.char_idx, hit.row_offset)
}

/// Hit testing with virtual-row information for frontends that ignore virtual
/// text clicks. The offset is relative to the visual row containing `anchor`.
pub fn hit_test(
    text: RopeSlice,
    mut anchor: usize,
    mut row_offset: isize,
    column: usize,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> VisualHit {
    let mut pos = anchor;
    // convert row relative to visual line containing anchor to row relative to a block containing anchor (anchor may change)
    loop {
        let (visual_pos_in_block, block_char_offset) =
            visual_offset_from_block(text, anchor, pos, text_fmt, annotations);
        row_offset += visual_pos_in_block.row as isize;
        anchor = block_char_offset;
        if row_offset >= 0 {
            break;
        }

        if block_char_offset == 0 {
            row_offset = 0;
            break;
        }
        // the row_offset is negative so we need to look at the previous block
        // set the anchor to the last char before the current block so that we can compute
        // the distance of this block from the start of the previous block
        pos = anchor;
        anchor -= 1;
    }

    hit_at_visual_block_offset(
        text,
        anchor,
        row_offset as usize,
        column,
        text_fmt,
        annotations,
    )
}

/// This function behaves the same as `char_idx_at_visual_offset`, except that
/// the vertical offset `row` is always computed relative to the block that contains `anchor`
/// instead of the visual line that contains `anchor`.
/// Usually `char_idx_at_visual_offset` is more useful but this function can be
/// used in some situations as an optimization when `visual_offset_from_block` was used
///
/// # Returns
///
/// `(real_char_idx, additional_rows)`
///
/// See `char_idx_at_visual_offset` for details
pub fn char_idx_at_visual_block_offset(
    text: RopeSlice,
    anchor: usize,
    row: usize,
    column: usize,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> (usize, usize) {
    let hit = hit_at_visual_block_offset(text, anchor, row, column, text_fmt, annotations);
    (hit.char_idx, hit.row_offset)
}

fn hit_at_visual_block_offset(
    text: RopeSlice,
    anchor: usize,
    row: usize,
    column: usize,
    text_fmt: &TextFormat,
    annotations: &TextAnnotations,
) -> VisualHit {
    let mut formatter =
        DocumentFormatter::new_at_prev_checkpoint(text, text_fmt, annotations, anchor);
    let mut last_char_idx = formatter.next_char_pos();
    let mut last_offset = 0;
    let mut label_anchor = None;
    let mut found_non_virtual_on_row = false;
    let mut last_row = 0;
    loop {
        let visual_pos = formatter.next_visual_pos();
        let col_limit = match visual_pos.row.cmp(&row) {
            Ordering::Less => usize::MAX,
            Ordering::Equal => column,
            Ordering::Greater => 0,
        };
        if formatter.skip_plain_text(usize::MAX, col_limit) > 0 {
            // Virtual text can refer back to the last selectable cell.
            last_char_idx = formatter.next_char_pos() - 1;
            last_offset = 0;
            if visual_pos.row == row {
                found_non_virtual_on_row = true;
            } else {
                last_row = visual_pos.row;
            }
        }
        let Some(grapheme) = formatter.next() else {
            break;
        };
        let offset = if matches!(grapheme.source, GraphemeSource::Conceal { .. }) {
            let (anchor, first_row) =
                label_anchor.get_or_insert((grapheme.char_idx, grapheme.visual_pos.row));
            if *anchor != grapheme.char_idx {
                (*anchor, *first_row) = (grapheme.char_idx, grapheme.visual_pos.row);
            }
            grapheme.visual_pos.row - *first_row
        } else {
            0
        };
        match grapheme.visual_pos.row.cmp(&row) {
            Ordering::Equal => {
                if grapheme.visual_pos.col + grapheme.width() > column {
                    if !grapheme.is_virtual() {
                        return VisualHit {
                            char_idx: grapheme.char_idx,
                            row_offset: offset,
                            is_virtual: false,
                        };
                    } else if found_non_virtual_on_row {
                        return VisualHit {
                            char_idx: last_char_idx,
                            row_offset: last_offset,
                            is_virtual: false,
                        };
                    }
                } else if !grapheme.is_virtual() {
                    found_non_virtual_on_row = true;
                    last_char_idx = grapheme.char_idx;
                    last_offset = offset;
                }
            }
            Ordering::Greater if found_non_virtual_on_row => {
                return VisualHit {
                    char_idx: last_char_idx,
                    row_offset: last_offset,
                    is_virtual: false,
                }
            }
            Ordering::Greater => {
                return VisualHit {
                    char_idx: last_char_idx,
                    row_offset: row - last_row + last_offset,
                    is_virtual: true,
                }
            }
            Ordering::Less => {
                if !grapheme.is_virtual() {
                    last_row = grapheme.visual_pos.row;
                    last_char_idx = grapheme.char_idx;
                    last_offset = offset;
                }
            }
        }
    }

    VisualHit {
        char_idx: formatter.next_char_pos(),
        row_offset: 0,
        is_virtual: false,
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::text_annotations::InlineAnnotation;
    use editor_core::Rope;
    use stdx::rope::RopeExt;

    #[test]
    fn skipping_plain_text_respects_the_row_limit() {
        let text = Rope::from("aa\nabc");
        assert_eq!(
            visual_offset_from_anchor(
                text.slice(..),
                0,
                4,
                &TextFormat::default(),
                &TextAnnotations::default(),
                1
            ),
            Err(VisualOffsetError::PosAfterMaxRow)
        );
    }

    #[test]
    fn test_visual_off_from_block() {
        let text = Rope::from("ḧëḷḷö\nẅöṛḷḋ");
        let slice = text.slice(..);
        let annot = TextAnnotations::default();
        let text_fmt = TextFormat::default();
        assert_eq!(
            visual_offset_from_block(slice, 0, 0, &text_fmt, &annot).0,
            DisplayPosition::new(0, 0)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 5, &text_fmt, &annot).0,
            DisplayPosition::new(0, 5)
        ); // position on \n
        assert_eq!(
            visual_offset_from_block(slice, 0, 6, &text_fmt, &annot).0,
            DisplayPosition::new(1, 0)
        ); // position on w
        assert_eq!(
            visual_offset_from_block(slice, 0, 7, &text_fmt, &annot).0,
            DisplayPosition::new(1, 1)
        ); // position on o
        assert_eq!(
            visual_offset_from_block(slice, 0, 10, &text_fmt, &annot).0,
            DisplayPosition::new(1, 4)
        ); // position on d

        // Test with wide characters.
        let text = Rope::from("今日はいい\n");
        let slice = text.slice(..);
        assert_eq!(
            visual_offset_from_block(slice, 0, 0, &text_fmt, &annot).0,
            DisplayPosition::new(0, 0)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 1, &text_fmt, &annot).0,
            DisplayPosition::new(0, 2)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 2, &text_fmt, &annot).0,
            DisplayPosition::new(0, 4)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 3, &text_fmt, &annot).0,
            DisplayPosition::new(0, 6)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 4, &text_fmt, &annot).0,
            DisplayPosition::new(0, 8)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 5, &text_fmt, &annot).0,
            DisplayPosition::new(0, 10)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 6, &text_fmt, &annot).0,
            DisplayPosition::new(1, 0)
        );

        // Test with grapheme clusters.
        let text = Rope::from("a̐éö̲\r\n");
        let slice = text.slice(..);
        assert_eq!(
            visual_offset_from_block(slice, 0, 0, &text_fmt, &annot).0,
            DisplayPosition::new(0, 0)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 2, &text_fmt, &annot).0,
            DisplayPosition::new(0, 1)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 4, &text_fmt, &annot).0,
            DisplayPosition::new(0, 2)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 7, &text_fmt, &annot).0,
            DisplayPosition::new(0, 3)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 9, &text_fmt, &annot).0,
            DisplayPosition::new(1, 0)
        );

        // Test with wide-character grapheme clusters.
        // TODO: account for cluster.
        let text = Rope::from("किमपि\n");
        let slice = text.slice(..);
        assert_eq!(
            visual_offset_from_block(slice, 0, 0, &text_fmt, &annot).0,
            DisplayPosition::new(0, 0)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 2, &text_fmt, &annot).0,
            DisplayPosition::new(0, 2)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 3, &text_fmt, &annot).0,
            DisplayPosition::new(0, 3)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 5, &text_fmt, &annot).0,
            DisplayPosition::new(0, 5)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 6, &text_fmt, &annot).0,
            DisplayPosition::new(1, 0)
        );

        // Test with tabs.
        let text = Rope::from("\tHello\n");
        let slice = text.slice(..);
        assert_eq!(
            visual_offset_from_block(slice, 0, 0, &text_fmt, &annot).0,
            DisplayPosition::new(0, 0)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 1, &text_fmt, &annot).0,
            DisplayPosition::new(0, 4)
        );
        assert_eq!(
            visual_offset_from_block(slice, 0, 2, &text_fmt, &annot).0,
            DisplayPosition::new(0, 5)
        );
    }
    #[test]
    fn test_char_idx_at_visual_row_offset_inline_annotation() {
        let text = Rope::from("foo\nbar");
        let slice = text.slice(..);
        let mut text_fmt = TextFormat::default();
        let annotations = [InlineAnnotation {
            text: "x".repeat(100).into(),
            char_idx: 3,
        }];
        text_fmt.soft_wrap = true;

        assert_eq!(
            char_idx_at_visual_offset(
                slice,
                0,
                1,
                0,
                &text_fmt,
                TextAnnotations::default().add_inline_annotations(&annotations, None)
            ),
            (2, 1)
        );
    }

    #[test]
    fn test_char_idx_at_visual_row_offset() {
        let text = Rope::from("ḧëḷḷö\nẅöṛḷḋ\nfoo");
        let slice = text.slice(..);
        let mut text_fmt = TextFormat::default();
        for i in 0isize..3isize {
            for j in -2isize..=2isize {
                if !(0..3).contains(&(i + j)) {
                    continue;
                }
                println!("{i} {j}");
                assert_eq!(
                    char_idx_at_visual_offset(
                        slice,
                        slice.line_to_char_idx(i as usize),
                        j,
                        3,
                        &text_fmt,
                        &TextAnnotations::default(),
                    )
                    .0,
                    slice.line_to_char_idx((i + j) as usize) + 3
                );
            }
        }

        text_fmt.soft_wrap = true;
        let mut softwrapped_text = "foo ".repeat(10);
        softwrapped_text.push('\n');
        let last_char = softwrapped_text.len() - 1;

        let text = Rope::from(softwrapped_text.repeat(3));
        let slice = text.slice(..);
        assert_eq!(
            char_idx_at_visual_offset(
                slice,
                last_char,
                0,
                0,
                &text_fmt,
                &TextAnnotations::default(),
            )
            .0,
            32
        );
        assert_eq!(
            char_idx_at_visual_offset(
                slice,
                last_char,
                -1,
                0,
                &text_fmt,
                &TextAnnotations::default(),
            )
            .0,
            16
        );
        assert_eq!(
            char_idx_at_visual_offset(
                slice,
                last_char,
                -2,
                0,
                &text_fmt,
                &TextAnnotations::default(),
            )
            .0,
            0
        );
        assert_eq!(
            char_idx_at_visual_offset(
                slice,
                softwrapped_text.len() + last_char,
                -2,
                0,
                &text_fmt,
                &TextAnnotations::default(),
            )
            .0,
            softwrapped_text.len()
        );

        assert_eq!(
            char_idx_at_visual_offset(
                slice,
                softwrapped_text.len() + last_char,
                -5,
                0,
                &text_fmt,
                &TextAnnotations::default(),
            )
            .0,
            0
        );
    }
}
