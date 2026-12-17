use crate::doc_formatter::{DocumentFormatter, TextFormat};
use crate::text_annotations::{InlineAnnotation, Overlay, TextAnnotations};

impl TextFormat {
    fn new_test(softwrap: bool) -> Self {
        TextFormat {
            soft_wrap: softwrap,
            tab_width: 2,
            max_wrap: 3,
            max_indent_retain: 4,
            // use a prime number to allow lining up too often with repeat
            viewport_width: 17,
            soft_wrap_at_text_width: false,
        }
    }
}

impl<'t> DocumentFormatter<'t> {
    fn collect_to_str(&mut self) -> String {
        use std::fmt::Write;
        let mut res = String::new();
        let viewport_width = self.text_fmt.viewport_width;
        let soft_wrap_at_text_width = self.text_fmt.soft_wrap_at_text_width;
        let mut line = 0;

        for grapheme in self {
            if grapheme.visual_pos.row != line {
                line += 1;
                assert_eq!(grapheme.visual_pos.row, line);
                write!(res, "\n{}", ".".repeat(grapheme.visual_pos.col)).unwrap();
            }
            if !soft_wrap_at_text_width {
                assert!(
                    grapheme.visual_pos.col <= viewport_width as usize,
                    "softwrapped failed {}<={viewport_width}",
                    grapheme.visual_pos.col
                );
            }
            write!(res, "{}", grapheme.raw).unwrap();
        }

        res
    }
}

fn softwrap_text(text: &str) -> String {
    DocumentFormatter::new_at_prev_checkpoint(
        text.into(),
        &TextFormat::new_test(true),
        &TextAnnotations::default(),
        0,
    )
    .collect_to_str()
}

#[test]
fn basic_softwrap() {
    assert_eq!(
        softwrap_text(&"foo ".repeat(10)),
        "foo foo foo foo \nfoo foo foo foo \nfoo foo  "
    );
    assert_eq!(
        softwrap_text(&"fooo ".repeat(10)),
        "fooo fooo fooo \nfooo fooo fooo \nfooo fooo fooo \nfooo  "
    );

    // check that we don't wrap unnecessarily
    assert_eq!(softwrap_text("\t\txxxx1xxxx2xx\n"), "    xxxx1xxxx2xx \n ");
}

#[test]
fn softwrap_indentation() {
    assert_eq!(
        softwrap_text("\t\tfoo1 foo2 foo3 foo4 foo5 foo6\n"),
        "    foo1 foo2 \n....foo3 foo4 \n....foo5 foo6 \n "
    );
    assert_eq!(
        softwrap_text("\t\t\tfoo1 foo2 foo3 foo4 foo5 foo6\n"),
        "      foo1 foo2 \nfoo3 foo4 foo5 \nfoo6 \n "
    );
}

#[test]
fn long_word_softwrap() {
    assert_eq!(
        softwrap_text("\t\txxxx1xxxx2xxxx3xxxx4xxxxx5xxxx6xxxx7xxx8xxxx9xxx\n"),
        "    xxxx1xxxx2xxx\n....x3xxxx4xxxxx5\n....xxxx6xxxx7xxx\n....8xxxx9xxx \n "
    );
    assert_eq!(
        softwrap_text("xxxxxxxx1xxxx2xxx\n"),
        "xxxxxxxx1xxxx2xxx\n \n "
    );
    assert_eq!(
        softwrap_text("\t\txxxx1xxxx 2xxxx3xxxx4xxxx5xxxx6xxxx7xxxx8xxxxxxx9xxx\n"),
        "    xxxx1xxxx \n....2xxxx3xxxx4xx\n....xx5xxxx6xxxx7\n....xxxx8xxxxxxx9\n....xxx \n "
    );
    assert_eq!(
        softwrap_text("\t\txxxx1xxx 2xxxx3xxxx4xxxxx5xxxx6xxxx7xxxxx8xxxx9xx\n"),
        "    xxxx1xxx 2xxx\n....x3xxxx4xxxxx5\n....xxxx6xxxx7xxx\n....xx8xxxx9xx \n "
    );
}

#[test]
fn softwrap_cjk_punctuation_at_line_end() {
    assert_eq!(softwrap_text("你好，世界。\n"), "你好，世界。 \n ");
}

#[test]
fn softwrap_cjk_no_early_wrap_on_punctuation() {
    assert_eq!(
        softwrap_text("你好。你好。你好。你好。你好。\n"),
        "你好。你好。你好\n。你好。你好。 \n "
    );
}

#[test]
fn softwrap_wide_grapheme_never_starts_past_visible_edge() {
    let text_fmt = TextFormat {
        viewport_width: 7,
        ..TextFormat::new_test(true)
    };
    let annotations = TextAnnotations::default();
    let formatter = DocumentFormatter::new_at_prev_checkpoint(
        "一二三，一二三，一二三，
"
        .into(),
        &text_fmt,
        &annotations,
        0,
    );

    for grapheme in formatter {
        if grapheme.raw != editor_core::graphemes::Grapheme::Newline {
            assert!(
                grapheme.visual_pos.col + grapheme.width() <= text_fmt.viewport_width as usize,
                "grapheme '{}' starts at {} with width {} but viewport is {}",
                grapheme.raw,
                grapheme.visual_pos.col,
                grapheme.width(),
                text_fmt.viewport_width
            );
        }
    }
}

#[test]
fn softwrap_multichar_grapheme() {
    assert_eq!(
        softwrap_text("xxxx xxxx xxx a\u{0301}bc\n"),
        "xxxx xxxx xxx \nábc \n "
    )
}

fn softwrap_text_at_text_width(text: &str) -> String {
    let mut text_fmt = TextFormat::new_test(true);
    text_fmt.soft_wrap_at_text_width = true;
    let annotations = TextAnnotations::default();
    let mut formatter =
        DocumentFormatter::new_at_prev_checkpoint(text.into(), &text_fmt, &annotations, 0);
    formatter.collect_to_str()
}
#[test]
fn long_word_softwrap_text_width() {
    assert_eq!(
        softwrap_text_at_text_width("xxxxxxxx1xxxx2xxx\nxxxxxxxx1xxxx2xxx"),
        "xxxxxxxx1xxxx2xxx \nxxxxxxxx1xxxx2xxx "
    );
}

fn overlay_text(text: &str, char_pos: usize, softwrap: bool, overlays: &[Overlay]) -> String {
    DocumentFormatter::new_at_prev_checkpoint(
        text.into(),
        &TextFormat::new_test(softwrap),
        TextAnnotations::default().add_overlay(overlays, None),
        char_pos,
    )
    .collect_to_str()
}

#[test]
fn overlay() {
    assert_eq!(
        overlay_text(
            "foobar",
            0,
            false,
            &[Overlay::new(0, "X"), Overlay::new(2, "\t")],
        ),
        "Xo  bar "
    );
    assert_eq!(
        overlay_text(
            &"foo ".repeat(10),
            0,
            true,
            &[
                Overlay::new(2, "\t"),
                Overlay::new(5, "\t"),
                Overlay::new(16, "X"),
            ]
        ),
        "fo   f  o foo \nfoo Xoo foo foo \nfoo foo foo  "
    );
}

fn annotate_text(text: &str, softwrap: bool, annotations: &[InlineAnnotation]) -> String {
    DocumentFormatter::new_at_prev_checkpoint(
        text.into(),
        &TextFormat::new_test(softwrap),
        TextAnnotations::default().add_inline_annotations(annotations, None),
        0,
    )
    .collect_to_str()
}

#[test]
fn annotation() {
    assert_eq!(
        annotate_text("bar", false, &[InlineAnnotation::new(0, "foo")]),
        "foobar "
    );
    assert_eq!(
        annotate_text(
            &"foo ".repeat(10),
            true,
            &[InlineAnnotation::new(0, "foo ")]
        ),
        "foo foo foo foo \nfoo foo foo foo \nfoo foo foo  "
    );
}

#[test]
fn annotation_and_overlay() {
    let annotations = [InlineAnnotation {
        char_idx: 0,
        text: "fooo".into(),
    }];
    let overlay = [Overlay {
        char_idx: 0,
        grapheme: "\t".into(),
    }];
    assert_eq!(
        DocumentFormatter::new_at_prev_checkpoint(
            "bbar".into(),
            &TextFormat::new_test(false),
            TextAnnotations::default()
                .add_inline_annotations(annotations.as_slice(), None)
                .add_overlay(overlay.as_slice(), None),
            0,
        )
        .collect_to_str(),
        "fooo  bar "
    );
}

#[test]
fn skipped_unwrapped_tails_resume_at_the_exact_following_line() {
    use editor_core::Rope;
    use stdx::rope::RopeExt as _;
    for ending in ["\n", "\r\n"] {
        let text = Rope::from_str(&format!(
            "{}界e\u{301}{ending}\t続き{ending}last",
            "x".repeat(10_000)
        ));
        let next = text.line_to_char_idx(1);
        let inline = [InlineAnnotation::new(next, "hint")];
        let mut annotations = TextAnnotations::default();
        annotations.add_inline_annotations(&inline, None);
        let format = TextFormat::default();
        let signature = |g: super::FormattedGrapheme| {
            (
                format!("{:?}", g.raw),
                g.char_idx,
                g.line_idx,
                g.block_line_idx,
                g.visual_pos,
            )
        };
        let expected: Vec<_> =
            DocumentFormatter::new_at_prev_checkpoint(text.slice(..), &format, &annotations, 0)
                .skip_while(|g| g.char_idx < next)
                .map(signature)
                .collect();
        let mut formatter =
            DocumentFormatter::new_at_prev_checkpoint(text.slice(..), &format, &annotations, 0);
        for _ in 0..20 {
            formatter.next().unwrap();
        }
        assert!(formatter.skip_unwrapped_line_tail());
        assert_eq!(formatter.next_char_pos(), next);
        assert_eq!(formatter.map(signature).collect::<Vec<_>>(), expected);
    }
}

#[test]
fn tail_skipping_preserves_annotated_and_wrapped_traversals() {
    use editor_core::Rope;
    let text = Rope::from_str("long line\nnext");
    let inline = [InlineAnnotation::new(8, "virtual\nline")];
    let mut annotations = TextAnnotations::default();
    annotations.add_inline_annotations(&inline, None);
    for wrap in [false, true] {
        let format = TextFormat {
            soft_wrap: wrap,
            ..TextFormat::default()
        };
        let mut formatter =
            DocumentFormatter::new_at_prev_checkpoint(text.slice(..), &format, &annotations, 0);
        formatter.next().unwrap();
        let position = formatter.next_char_pos();
        assert!(!formatter.skip_unwrapped_line_tail());
        assert_eq!(formatter.next_char_pos(), position);
    }
    let format = TextFormat::default();
    let annotations = TextAnnotations::default();
    let mut formatter =
        DocumentFormatter::new_at_prev_checkpoint(text.slice(..), &format, &annotations, 0);
    formatter.next().unwrap();
    assert!(formatter.skip_unwrapped_line_tail());
    formatter.next().unwrap();
    assert!(formatter.skip_unwrapped_line_tail());
    assert!(
        formatter.next().is_none(),
        "the final hidden EOF cell is consumed with its tail"
    );
}

#[test]
fn skipping_plain_text_preserves_the_remaining_graphemes() {
    use editor_core::Rope;

    let fmt = TextFormat::new_test(false);
    let inline = [
        InlineAnnotation::new(5, "<hint>"),
        InlineAnnotation::new(12, "!"),
    ];
    let overlays = [Overlay::new(8, "#")];
    let mut annotated = TextAnnotations::default();
    annotated.add_inline_annotations(&inline, None);
    annotated.add_overlay(&overlays, None);

    for annotations in [&TextAnnotations::default(), &annotated] {
        for source in [
            "plain ascii text that goes on\nand a second line\n",
            "tab\there and e\u{301}combining, 名前 wide, 👍🏽 emoji end\n",
            "ab\r\ncd\n\nlast",
            "x",
            "",
        ] {
            let rope = Rope::from_str(source);
            let formatter =
                || DocumentFormatter::new_at_prev_checkpoint(rope.slice(..), &fmt, annotations, 0);
            let collect = |iter: DocumentFormatter<'_>| {
                iter.map(|g| (g.char_idx, g.visual_pos, g.raw.to_string(), g.is_virtual()))
                    .collect::<Vec<_>>()
            };
            let full = collect(formatter());
            for limit in 0..=rope.len_chars() + 1 {
                for (chars, cols) in [(limit, usize::MAX), (usize::MAX, limit)] {
                    let mut iter = formatter();
                    let skipped = iter.skip_plain_text(chars, cols);
                    assert!(skipped <= limit);
                    assert_eq!(iter.next_char_pos(), skipped);
                    let resume = full.partition_point(|g| g.0 < skipped);
                    assert_eq!(collect(iter), full[resume..], "{source:?}, limit {limit}");
                }
            }
        }
    }
}

#[test]
fn unwrapped_positions_match_full_traversal() {
    use crate::{
        char_idx_at_visual_block_offset, visual_offset_from_anchor, visual_offset_from_block,
    };
    use editor_core::Rope;

    let fmt = TextFormat::new_test(false);
    let annotations = TextAnnotations::default();
    let rope = Rope::from_str(&format!(
        "{}e\u{301}\t界\n{}é\tend\n",
        "a".repeat(4000),
        "b".repeat(200)
    ));
    let text = rope.slice(..);
    let full: Vec<_> =
        DocumentFormatter::new_at_prev_checkpoint(text, &fmt, &annotations, 0).collect();
    for g in full
        .iter()
        .filter(|g| g.char_idx % 101 == 0 || g.char_idx >= 3999)
    {
        let (pos, start) = visual_offset_from_block(text, 0, g.char_idx, &fmt, &annotations);
        assert_eq!((pos, start), (g.visual_pos, 0));
        if pos.row == 0 {
            let (offset, _) =
                visual_offset_from_anchor(text, 2000, g.char_idx, &fmt, &annotations, 1).unwrap();
            assert_eq!(offset, pos);
        }
    }
    for row in 0..2 {
        for col in [
            0, 1, 150, 199, 200, 201, 202, 205, 3999, 4000, 4003, 4005, 5000,
        ] {
            let hit = char_idx_at_visual_block_offset(text, 0, row, col, &fmt, &annotations);
            let expected = full
                .iter()
                .rfind(|g| g.visual_pos.row == row && g.visual_pos.col <= col)
                .unwrap();
            assert_eq!(hit, (expected.char_idx, 0), "row {row} col {col}");
        }
    }
}

#[test]
fn wrapped_positions_and_movement_match_full_traversal() {
    use super::SOFT_WRAP_BLOCK as BLOCK;
    use crate::{char_idx_at_visual_offset, visual_offset_from_block, DisplayPosition};
    use editor_core::Rope;
    use stdx::rope::RopeExt as _;

    let fmt = TextFormat::new_test(true);
    let annotations = TextAnnotations::default();
    let rope = Rope::from_str(&format!(
        "first\n{}\nshort\n",
        "word\te\u{301} xx ".repeat(5500)
    ));
    let text = rope.slice(..);
    let full: Vec<_> =
        DocumentFormatter::new_at_prev_checkpoint(text, &fmt, &annotations, 0).collect();
    let at = |idx| &full[full.partition_point(|g| g.char_idx < idx)];
    let line = text.line_to_char_idx(1)..text.line_to_char_idx(2);
    let starts: Vec<_> = line
        .clone()
        .step_by(BLOCK)
        .map(|target| at(target).char_idx)
        .collect();
    assert_eq!(starts.len(), 4);
    for &start in &starts {
        assert_eq!(at(start).visual_pos.col, 0);
    }
    for g in full.iter().filter(|g| {
        g.char_idx % 997 == 0
            || starts.iter().any(|s| s.abs_diff(g.char_idx) <= 2)
            || g.char_idx >= line.end
    }) {
        let idx = g.char_idx;
        let (pos, start) = visual_offset_from_block(text, idx, idx, &fmt, &annotations);
        let expected = if line.contains(&idx) {
            *starts.iter().rfind(|&&s| s <= idx).unwrap()
        } else {
            text.line_to_char_idx(g.line_idx)
        };
        assert_eq!(start, expected, "char {idx}");
        let relative = DisplayPosition::new(
            g.visual_pos.row - at(start).visual_pos.row,
            g.visual_pos.col,
        );
        assert_eq!(pos, relative, "char {idx}");
    }

    for &start in &starts[1..] {
        for g in [at(start), at(start + 1), at(start + 40)] {
            for (up, col) in [(1usize, 0), (1, 5), (3, 0)] {
                let row = g.visual_pos.row - up;
                let expected = full
                    .iter()
                    .rfind(|g| g.visual_pos.row == row && g.visual_pos.col <= col)
                    .unwrap();
                let hit = char_idx_at_visual_offset(
                    text,
                    g.char_idx,
                    -(up as isize),
                    col,
                    &fmt,
                    &annotations,
                );
                assert_eq!(
                    hit,
                    (expected.char_idx, 0),
                    "from {}, up {up}, col {col}",
                    g.char_idx
                );
            }
        }
    }
}

#[test]
fn restarting_at_a_wrap_checkpoint_preserves_the_visual_row() {
    use super::SOFT_WRAP_BLOCK as BLOCK;
    use crate::position::char_idx_at_visual_offset;
    use editor_core::Rope;

    let fmt = TextFormat::new_test(true);
    let annotations = TextAnnotations::default();
    for (prefix, suffix, anchor) in [
        (BLOCK - 1, "e\u{301}xyz", BLOCK + 1),
        (BLOCK, " \u{301}xyz", BLOCK + 2),
        (BLOCK - 2, "👩🏽‍💻xyz", BLOCK + 2),
        (BLOCK, "\n", BLOCK),
        (BLOCK, "\r\n", BLOCK),
        (2 * BLOCK, "", 2 * BLOCK),
        (BLOCK - 1, "e\u{301}\n", BLOCK + 1),
    ] {
        let rope = Rope::from_str(&format!("{}{suffix}", "a".repeat(prefix)));
        let text = rope.slice(..);
        let mut row_start = 0;
        for g in DocumentFormatter::new_at_prev_checkpoint(text, &fmt, &annotations, 0) {
            if g.visual_pos.col == 0 {
                row_start = g.char_idx;
            }
            if g.char_idx == anchor {
                break;
            }
        }
        assert_eq!(
            char_idx_at_visual_offset(text, anchor, 0, 0, &fmt, &annotations),
            (row_start, 0),
            "prefix {prefix}, suffix {suffix:?}"
        );
    }
}

#[test]
fn a_concealed_checkpoint_does_not_wrap_the_visible_suffix() {
    use crate::text_annotations::Conceal;
    use editor_core::Rope;

    let text = Rope::from_str(&format!("{{{}}}", "x".repeat(super::SOFT_WRAP_BLOCK)));
    let folds = [Conceal::new(1..text.len_chars() - 1)];
    let mut annotations = TextAnnotations::default();
    annotations.set_conceals(&folds);
    let fmt = TextFormat::new_test(true);
    let mut formatter =
        DocumentFormatter::new_at_prev_checkpoint(text.slice(..), &fmt, &annotations, 0);
    assert_eq!(formatter.collect_to_str(), "{…} ");
}
