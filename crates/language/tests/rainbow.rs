use std::{ops::Range, time::Duration};

use editor_core::{
    highlight::{Highlight, OverlayHighlights},
    Rope,
};
use language::Syntax;

fn spans(overlay: OverlayHighlights) -> Vec<(Highlight, Range<usize>)> {
    let OverlayHighlights::Heterogenous { highlights } = overlay else {
        panic!("rainbow brackets use individual highlights")
    };
    highlights
}

#[test]
fn visible_segments_preserve_enclosing_depth_and_injected_languages() {
    let loader = language::loader::default_lang_loader(loader::syntax::Resources::default());
    for (name, before, hidden, after) in [
        (
            "json",
            "{\"label\": \"é界\", \"items\": [",
            "{\"nested\": [1,2]}, {\"nested\": [[3]]}",
            "], \"after\": [[]]}",
        ),
        (
            "html",
            "<script>function outer() {",
            "call({ values: [1, 2] });",
            "after([[]]);}</script>",
        ),
    ] {
        let text = Rope::from_str(&format!("{before}{hidden}{after}"));
        let syntax = Syntax::new_with_timeout(
            text.slice(..),
            loader.language_for_name(name).unwrap(),
            &loader,
            Duration::from_secs(10),
        )
        .unwrap();
        let ranges = [0..before.len(), before.len() + hidden.len()..text.len()];
        let full = spans(syntax.rainbow_highlights(
            text.slice(..),
            6,
            &loader,
            std::iter::once(0..text.len() as u32),
        ));
        assert!(!full.is_empty(), "{name} must exercise bracket coloring");
        let expected: Vec<_> = full
            .into_iter()
            .filter(|(_, span)| {
                ranges
                    .iter()
                    .any(|range| range.contains(&text.char_to_byte_idx(span.start)))
            })
            .collect();
        let actual = spans(
            syntax.rainbow_highlights(
                text.slice(..),
                6,
                &loader,
                ranges
                    .iter()
                    .map(|range| range.start as u32..range.end as u32),
            ),
        );
        assert_eq!(
            actual, expected,
            "{name}: colors after a fold must keep their depth"
        );
    }
}

#[test]
fn typst_colors_follow_code_nesting_but_not_section_bodies() {
    let loader = language::loader::default_lang_loader(loader::syntax::Resources::default());
    // The trailing section body is aliased to `content` but has no delimiters:
    // it must not add a nesting level to the calls it contains.
    let text = Rope::from_str(concat!(
        "#let f(x) = {\n",
        "  [hello #f(1)]\n",
        "}\n",
        "$ f(x + (y)) $\n",
        "= Heading\n",
        "#table(columns: (1fr, 2fr), [a])\n",
        "#import \"library.typ\": (foo, bar)\n",
    ));
    let syntax = Syntax::new_with_timeout(
        text.slice(..),
        loader.language_for_name("typst").unwrap(),
        &loader,
        Duration::from_secs(10),
    )
    .unwrap();
    let highlights = spans(syntax.rainbow_highlights(
        text.slice(..),
        6,
        &loader,
        std::iter::once(0..text.len() as u32),
    ));
    let expected = vec![
        // `(x)` argument group
        (Highlight::new(0), 6..7),
        (Highlight::new(0), 8..9),
        // the block's `{`
        (Highlight::new(0), 12..13),
        // `[hello ...]` content, nested in the block
        (Highlight::new(1), 16..17),
        // `#f(1)`, nested in the content
        (Highlight::new(2), 25..26),
        (Highlight::new(2), 27..28),
        (Highlight::new(1), 28..29),
        // the block's `}`
        (Highlight::new(0), 30..31),
        // `$ f(x + (y)) $`, with the `apply` parentheses one level down
        (Highlight::new(0), 32..33),
        (Highlight::new(1), 35..36),
        (Highlight::new(2), 40..41),
        (Highlight::new(2), 42..43),
        (Highlight::new(1), 43..44),
        (Highlight::new(0), 45..46),
        // `#table(columns: (1fr, 2fr), [a])`, at the document's top level
        (Highlight::new(0), 63..64),
        (Highlight::new(1), 73..74),
        (Highlight::new(1), 82..83),
        (Highlight::new(1), 85..86),
        (Highlight::new(1), 87..88),
        (Highlight::new(0), 88..89),
        // Parenthesized import bindings, also at the document's top level
        (Highlight::new(0), 113..114),
        (Highlight::new(0), 122..123),
    ];
    assert_eq!(
        highlights, expected,
        "typst: brackets must be colored by their code nesting depth only"
    );
}
