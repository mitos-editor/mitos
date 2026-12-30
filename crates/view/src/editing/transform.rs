//! Text transformations, joining, and comment operations over documents.

use crate::{editing::EditError, Document, ViewId};
use editor_core::{
    comment::{self, BlockCommentToken},
    line_ending::line_end_char_index,
    Range, Rope, RopeSlice, Selection, SmallVec, Tendril, Transaction,
};
use std::cell::LazyCell;
use stdx::rope::{RopeExt as _, LINE_TYPE};

/// Reorder selected contents while retaining primary-selection and undo bookkeeping.
pub fn reorder_selection_contents(
    doc: &mut Document,
    view_id: ViewId,
    strategy: editor_core::transform::ReorderStrategy,
    count: usize,
) -> Result<(), EditError> {
    if let Some((transaction, selection)) = editor_core::transform::reorder_selection_contents(
        doc.text(),
        doc.selection(view_id),
        strategy,
        count,
    ) {
        let selection = selection.map(transaction.changes());
        super::apply(doc, &transaction.with_selection(selection), view_id)?;
    }
    Ok(())
}

/// Reflow with granular changes so stored selections and jumps follow surviving text.
pub fn reflow_selections(
    doc: &mut Document,
    view_id: ViewId,
    width: usize,
) -> Result<(), EditError> {
    let replacements = editor_core::transform::reflow_selections(
        doc.text(),
        doc.selection(view_id),
        width,
        doc.line_ending,
    );
    let mut changes = Vec::new();
    for (from, to, replacement) in replacements.changes_iter() {
        let diff = text_diff::compare_fragments(
            doc.text().slice_chars(from..to),
            replacement.as_deref().unwrap_or_default(),
        );
        changes.extend(
            diff.changes_iter()
                .map(|(start, end, text)| (from + start, from + end, text)),
        );
    }
    let transaction = Transaction::change(doc.text(), changes.into_iter());
    super::apply(doc, &transaction, view_id)
}

/// Join selected lines, continuing comments across matching language layers.
pub fn join_selections(
    doc: &mut Document,
    view_id: ViewId,
    select_space: bool,
) -> Result<(), EditError> {
    use editor_core::movement::skip_while;
    let text = doc.text();
    let slice = text.slice(..);

    let mut changes = Vec::new();

    for selection in doc.selection(view_id) {
        let (start, mut end) = selection.line_range(slice);
        if start == end {
            end = (end + 1).min(text.len_lines(stdx::rope::LINE_TYPE) - 1);
        }
        let lines = start..end;

        changes.reserve(lines.len());

        let is_comment = comment_check(doc, std::iter::once((start, end)));
        let token_at = |line, pos| {
            line_comment_token(doc, slice, line, slice.char_to_byte_idx(pos), &is_comment)
        };
        let first_line_idx = slice.line_to_char_idx(start);
        let first_line_idx = skip_while(slice, first_line_idx, |ch| matches!(ch, ' ' | '\t'))
            .unwrap_or(first_line_idx);
        let mut current_comment_token = token_at(start, first_line_idx);

        for line in lines {
            let start = line_end_char_index(&slice, line);
            let mut end = text.line_to_char_idx(line + 1);
            end = skip_while(slice, end, |ch| matches!(ch, ' ' | '\t')).unwrap_or(end);
            if let Some(token) = token_at(line + 1, end) {
                if Some(token) == current_comment_token {
                    end += token.chars().count();
                    end = skip_while(slice, end, |ch| matches!(ch, ' ' | '\t')).unwrap_or(end);
                } else {
                    // update current token, but don't delete this one.
                    current_comment_token = Some(token);
                }
            }

            let separator = if end == line_end_char_index(&slice, line + 1) {
                // the joining line contains only space-characters => don't include a whitespace when joining
                None
            } else {
                Some(Tendril::from(" "))
            };
            changes.push((start, end, separator));
        }
    }

    // nothing to do, bail out early to avoid crashes later
    if changes.is_empty() {
        return Ok(());
    }

    changes.sort_unstable_by_key(|(from, _to, _text)| *from);
    changes.dedup();

    // select inserted spaces
    let transaction = if select_space {
        let mut offset: usize = 0;
        let ranges: SmallVec<_> = changes
            .iter()
            .filter_map(|change| {
                if change.2.is_some() {
                    let range = Range::point(change.0 - offset);
                    offset += change.1 - change.0 - 1; // -1 adjusts for the replacement of the range by a space
                    Some(range)
                } else {
                    offset += change.1 - change.0;
                    None
                }
            })
            .collect();
        let t = Transaction::change(text, changes.into_iter());
        if ranges.is_empty() {
            t
        } else {
            let selection = Selection::new(ranges, 0);
            t.with_selection(selection)
        }
    } else {
        Transaction::change(text, changes.into_iter())
    };

    super::apply(doc, &transaction, view_id)
}

// comments
fn comment_check<'a>(
    doc: &'a Document,
    ranges: impl Iterator<Item = (usize, usize)> + 'a,
) -> impl Fn(language::Language, usize) -> bool + 'a {
    // Most edits never encounter a comment token. Query each contiguous range at most once.
    let prefixes = LazyCell::new(move || {
        let text = doc.text().slice(..);
        let ranges = ranges.map(|(start, end)| {
            text.line_to_byte_idx(start, LINE_TYPE) as u32
                ..text.line_to_byte_idx(end + 1, LINE_TYPE) as u32
        });
        doc.syntax()
            .map(|syntax| syntax.comment_prefixes(text, doc.syntax_loader(), ranges))
    });
    move |lang, byte| prefixes.as_ref().is_none_or(|p| p.is_comment(lang, byte))
}

struct LineComment<'a> {
    token: Option<&'a str>,
    is_comment: &'a dyn Fn(usize) -> bool,
}

impl LineComment<'_> {
    fn toggle(&self, doc: &Rope, selection: &Selection) -> Transaction {
        comment::toggle_line_comments_with(doc, selection, self.token, self.is_comment)
    }
}

type CommentTransactionFn = fn(
    line: LineComment<'_>,
    block_tokens: Option<&[BlockCommentToken]>,
    doc: &Rope,
    selection: &Selection,
) -> Transaction;

fn toggle_comments_impl(
    doc: &mut Document,
    view_id: ViewId,
    comment_transaction: CommentTransactionFn,
) -> Result<(), EditError> {
    let loader = doc.syntax_loader();
    let cursor = doc
        .selection(view_id)
        .primary()
        .cursor(doc.text().slice(..));
    let byte_pos = doc.text().char_to_byte_idx(cursor);
    // Resolve the comment tokens from the enclosing injection layer that owns the comment,
    // not the innermost layer at the cursor. Prefer the innermost layer that defines
    // *line* comment tokens, falling back to the innermost layer with block tokens.
    let mut line_layer = None;
    let mut block_layer = None;
    if let Some(syntax) = doc.syntax() {
        for layer in syntax.layers_for_byte_range(byte_pos as u32, byte_pos as u32) {
            let language = syntax.layer(layer).language;
            let config = loader.language(language).config();
            if config.comment_tokens.is_some() {
                line_layer = Some(language);
            }
            if config.block_comment_tokens.is_some() {
                block_layer = Some(language);
            }
        }
    }
    let lang_config = line_layer
        .or(block_layer)
        .map(|language| &**loader.language(language).config())
        .or_else(|| doc.language_config());

    // Pick the token the cursor's line is already commented with (longest match, so `///` wins over `//`).
    // If the line isn't commented yet, fall back to the primary token for adding a comment.
    let cursor_line = doc.text().char_to_line_idx(cursor);
    let line_token: Option<&str> = lang_config
        .and_then(|lc| lc.comment_tokens.as_ref())
        .and_then(|tokens| {
            comment::get_comment_token(doc.text().slice(..), tokens, cursor_line)
                .or_else(|| tokens.first().map(|token| token.as_str()))
        });
    let block_tokens: Option<&[BlockCommentToken]> = lang_config
        .and_then(|lc| lc.block_comment_tokens.as_ref())
        .map(|tc| &tc[..]);

    let transaction = {
        let selection = doc.selection(view_id);
        let text = doc.text();
        let is_comment = comment_check(doc, selection.line_ranges(text.slice(..)));
        let line = LineComment {
            token: line_token,
            is_comment: &|pos| {
                line_layer.is_none_or(|lang| is_comment(lang, text.char_to_byte_idx(pos)))
            },
        };
        comment_transaction(line, block_tokens, text, selection)
    };

    super::apply(doc, &transaction, view_id)
}

/// commenting behavior:
/// 1. only line comment tokens -> line comment
/// 2. each line block commented -> uncomment all lines
/// 3. whole selection block commented -> uncomment selection
/// 4. all lines not commented and block tokens -> comment uncommented lines
/// 5. no comment tokens and not block commented -> line comment
///
/// Toggle the appropriate line or block comment form for the selected language.
pub fn toggle_comments(doc: &mut Document, view_id: ViewId) -> Result<(), EditError> {
    toggle_comments_impl(doc, view_id, |line, block_tokens, doc, selection| {
        let text = doc.slice(..);

        // only have line comment tokens
        if line.token.is_some() && block_tokens.is_none() {
            return line.toggle(doc, selection);
        }

        let split_lines = comment::split_lines_of_selection(text, selection);

        let default_block_tokens = &[BlockCommentToken::default()];
        let block_comment_tokens = block_tokens.unwrap_or(default_block_tokens);

        let (line_commented, line_comment_changes) =
            comment::find_block_comments(block_comment_tokens, text, &split_lines);

        // block commented by line would also be block commented so check this first
        if line_commented {
            return comment::create_block_comment_transaction(
                doc,
                &split_lines,
                line_commented,
                line_comment_changes,
            )
            .0;
        }

        let (block_commented, comment_changes) =
            comment::find_block_comments(block_comment_tokens, text, selection);

        // check if selection has block comments
        if block_commented {
            return comment::create_block_comment_transaction(
                doc,
                selection,
                block_commented,
                comment_changes,
            )
            .0;
        }

        // not commented and only have block comment tokens
        if line.token.is_none() && block_tokens.is_some() {
            return comment::create_block_comment_transaction(
                doc,
                &split_lines,
                line_commented,
                line_comment_changes,
            )
            .0;
        }

        // not block commented at all and don't have any tokens
        line.toggle(doc, selection)
    })
}

/// Toggle line comments, falling back to blocks when the language requires them.
pub fn toggle_line_comments(doc: &mut Document, view_id: ViewId) -> Result<(), EditError> {
    toggle_comments_impl(doc, view_id, |line, block_tokens, doc, selection| {
        if line.token.is_none() && block_tokens.is_some() {
            let default_block_tokens = &[BlockCommentToken::default()];
            let block_comment_tokens = block_tokens.unwrap_or(default_block_tokens);
            comment::toggle_block_comments(
                doc,
                &comment::split_lines_of_selection(doc.slice(..), selection),
                block_comment_tokens,
            )
        } else {
            line.toggle(doc, selection)
        }
    })
}

/// Toggle block comments, falling back to lines when the language requires them.
pub fn toggle_block_comments(doc: &mut Document, view_id: ViewId) -> Result<(), EditError> {
    toggle_comments_impl(doc, view_id, |line, block_tokens, doc, selection| {
        if line.token.is_some() && block_tokens.is_none() {
            line.toggle(doc, selection)
        } else {
            let default_block_tokens = &[BlockCommentToken::default()];
            let block_comment_tokens = block_tokens.unwrap_or(default_block_tokens);
            comment::toggle_block_comments(doc, selection, block_comment_tokens)
        }
    })
}

/// Find the existing comment token in the language layer containing this position.
pub fn continued_line_comment_token<'a>(
    doc: &'a Document,
    text: RopeSlice,
    line_num: usize,
    byte_pos: usize,
) -> Option<&'a str> {
    line_comment_token(doc, text, line_num, byte_pos, |lang, byte| {
        let start = byte as u32;
        doc.syntax().is_none_or(|syntax| {
            syntax
                .comment_prefixes(text, doc.syntax_loader(), std::iter::once(start..start + 1))
                .is_comment(lang, byte)
        })
    })
}

fn line_comment_token<'a>(
    doc: &'a Document,
    text: RopeSlice,
    line_num: usize,
    byte_pos: usize,
    is_comment: impl Fn(language::Language, usize) -> bool,
) -> Option<&'a str> {
    let loader = doc.syntax_loader();
    if let Some(syntax) = doc.syntax() {
        let mut token = None;
        for layer in syntax.layers_for_byte_range(byte_pos as u32, byte_pos as u32) {
            let lang = syntax.layer(layer).language;
            let config = loader.language(lang).config();
            if let Some(tokens) = config.comment_tokens.as_ref()
                && let Some(prefix) = comment::get_comment_token(text, tokens, line_num)
            {
                token = Some((lang, prefix));
            }
        }
        token.and_then(|(lang, prefix)| is_comment(lang, byte_pos).then_some(prefix))
    } else {
        doc.language_config()
            .and_then(|config| config.comment_tokens.as_ref())
            .and_then(|tokens| comment::get_comment_token(text, tokens, line_num))
    }
}

/// Move selected line blocks as one transaction, retaining selection and history bookkeeping.
pub fn move_lines(
    doc: &mut Document,
    view_id: ViewId,
    direction: editor_core::transform::MoveLinesDirection,
    count: usize,
) -> Result<(), EditError> {
    let transaction =
        editor_core::transform::move_lines(doc.text(), doc.selection(view_id), direction, count);
    super::apply(doc, &transaction, view_id)
}

#[cfg(test)]
mod move_lines_tests {
    use super::*;
    use crate::editing::{self, tests::document_and_view};
    use editor_core::{test, transform::MoveLinesDirection};

    #[tokio::test]
    async fn move_lines_down_on_last_line_without_trailing_newline_is_a_noop() {
        let (mut doc, view) = document_and_view("aaa\n#[b|]#bb");
        let version = doc.version();
        move_lines(&mut doc, view.id, MoveLinesDirection::Below, 1).unwrap();
        assert_eq!(
            test::plain(doc.text().slice(..), doc.selection(view.id)),
            "aaa\n#[b|]#bb"
        );
        assert_eq!(doc.version(), version);
        assert!(doc.changes().is_empty());
        assert!(!editing::undo(&mut doc, view.id));
    }

    #[tokio::test]
    async fn move_lines_between_identical_lines_moves_selection_only() {
        let (mut doc, view) = document_and_view("#[a|]#a\naa\n");
        move_lines(&mut doc, view.id, MoveLinesDirection::Below, 1).unwrap();
        assert_eq!(doc.text(), "aa\naa\n");
        assert_eq!(
            test::plain(doc.text().slice(..), doc.selection(view.id)),
            "aa\n#[a|]#a\n"
        );
    }

    #[tokio::test]
    async fn move_lines_undo_and_redo() {
        let (mut doc, view) = document_and_view("#[a|]#aa\nbbb\n");
        move_lines(&mut doc, view.id, MoveLinesDirection::Below, 1).unwrap();
        assert_eq!(doc.text(), "bbb\naaa\n");
        assert!(editing::undo(&mut doc, view.id));
        assert_eq!(doc.text(), "aaa\nbbb\n");
        assert_eq!(
            test::plain(doc.text().slice(..), doc.selection(view.id)),
            "#[a|]#aa\nbbb\n"
        );
        assert!(editing::redo(&mut doc, view.id));
        assert_eq!(doc.text(), "bbb\naaa\n");
        assert_eq!(
            test::plain(doc.text().slice(..), doc.selection(view.id)),
            "bbb\n#[a|]#aa\n"
        );
    }
}

#[cfg(test)]
mod join_tests {
    use super::*;
    use crate::editing::tests::document_and_view;
    use editor_core::test;

    #[tokio::test]
    async fn joining_whitespace_and_selecting_inserted_spaces() {
        for (input, select_space, count, expected) in [
            ("#[a|]#bc\ndef\n", false, 1, "#[a|]#bc def\n"),
            ("#[a|]#bc\n\ndef\n", false, 2, "#[a|]#bc def\n"),
            ("#[a|]#bc\n\n    def\n", false, 2, "#[a|]#bc def\n"),
            (
                "#[a\n\nb\n\nc\n\nd\n\ne|]#\n",
                true,
                1,
                "a#[ |]#b#( |)#c#( |)#d#( |)#e\n",
            ),
            ("#[a|]#bc\ndef\n", true, 1, "abc#[ |]#def\n"),
            ("#[a|]#bc\n\ndef\n", true, 1, "#[a|]#bc\ndef\n"),
            ("#[a|]#bc\n\n    def\n", true, 2, "abc#[ |]#def\n"),
            (
                "#[aaa   \n\nbb  \n\nc |]#\n",
                true,
                1,
                "aaa   #[ |]#bb  #( |)#c \n",
            ),
        ] {
            let (mut doc, view) = document_and_view(input);
            for _ in 0..count {
                join_selections(&mut doc, view.id, select_space).unwrap();
            }
            assert_eq!(
                test::plain(doc.text().slice(..), doc.selection(view.id)),
                expected,
                "{input}"
            );
        }
    }
}

#[cfg(test)]
mod comment_tests {
    use super::*;
    use crate::editing::{insert::insert_newline, tests::document_and_view};
    use editor_core::LineEnding;
    use std::sync::{Arc, LazyLock};

    fn with_language(name: &str, input: &str) -> (Document, ViewId) {
        let (mut doc, view) = document_and_view(input);
        static LOADER: LazyLock<Arc<language::syntax::Loader>> = LazyLock::new(|| {
            Arc::new(language::loader::default_lang_loader(
                loader::syntax::Resources::default(),
            ))
        });
        let loader = &*LOADER;
        let language = loader.language_for_name(name).unwrap();
        doc.set_language(Some(loader.language(language).config().clone()), loader);
        assert!(doc.syntax().is_some());
        (doc, view.id)
    }

    #[tokio::test]
    async fn toggle_sudoers_rules_and_comments() {
        for (input, expected) in [
            (
                "#[|#1000 ALL=(ALL) /usr/bin/id]#\n",
                "# #1000 ALL=(ALL) /usr/bin/id\n",
            ),
            ("  #include #[|/etc/local]#\n", "  # #include /etc/local\n"),
            (
                "# #[|café]#\n\n#1000 #(ALL|)#=ALL\n",
                "# # café\n\n# #1000 ALL=ALL\n",
            ),
            (
                "#[#includedir /etc/sudoers.d\n# note|]#\n",
                "# #includedir /etc/sudoers.d\n# # note\n",
            ),
        ] {
            let (mut doc, view) = with_language("sudoers", input);
            let original = doc.text().clone();
            toggle_comments(&mut doc, view).unwrap();
            assert_eq!(doc.text(), expected);
            toggle_line_comments(&mut doc, view).unwrap();
            assert_eq!(doc.text(), &original);
        }
        let (mut doc, view) = with_language("sudoers", "#no#[t|]#e\n");
        toggle_comments(&mut doc, view).unwrap();
        assert_eq!(doc.text(), "note\n");
    }

    #[tokio::test]
    async fn toggle_prefixes_highlighted_as_code() {
        for (name, input, expected) in [
            ("rst", ".. #[|note:: Hello]#\n", ".. .. note:: Hello\n"),
            (
                "rst",
                ".. #[|_target: https://example.com]#\n",
                ".. .. _target: https://example.com\n",
            ),
            ("haskell", "x = a\n  #[|--> b]#\n", "x = a\n  -- --> b\n"),
            (
                "elixir",
                "x = \"\"\"\n#[|#{name}]#\n\"\"\"\n",
                "x = \"\"\"\n# #{name}\n\"\"\"\n",
            ),
        ] {
            let (mut doc, view) = with_language(name, input);
            let original = doc.text().clone();
            toggle_comments(&mut doc, view).unwrap();
            assert_eq!(doc.text(), expected, "{name}");
            toggle_comments(&mut doc, view).unwrap();
            assert_eq!(doc.text(), &original, "{name}");
        }
    }

    #[tokio::test]
    async fn uncomment_injected_comments_and_unclassified_prefixes() {
        for (name, input, expected) in [
            ("rust", "/// #[n|]#ote\n", "note\n"),
            ("rust", "// #[n|]#ote\n", "note\n"),
            (
                "python",
                "s = '''\n# #[d|]#ata\n'''\n",
                "s = '''\ndata\n'''\n",
            ),
        ] {
            let (mut doc, view) = with_language(name, input);
            toggle_comments(&mut doc, view).unwrap();
            assert_eq!(doc.text(), expected, "{name}");
        }
    }

    #[tokio::test]
    async fn toggle_without_syntax_uses_the_configured_token() {
        let (mut doc, view) = document_and_view("# #[n|]#ote\n");
        let loader = Arc::new(language::loader::default_lang_loader(
            loader::syntax::Resources::new(Vec::new()),
        ));
        let language = loader.language_for_name("sudoers").unwrap();
        doc.set_language(Some(loader.language(language).config().clone()), &loader);
        assert!(doc.syntax().is_none());
        toggle_comments(&mut doc, view.id).unwrap();
        assert_eq!(doc.text(), "note\n");
    }

    #[tokio::test]
    async fn continue_only_sudoers_comments() {
        for (line, leader) in [
            ("#includedir /etc/sudoers.d", ""),
            ("#1000 ALL=ALL", ""),
            ("# note", "# "),
        ] {
            let (mut doc, view) = with_language("sudoers", &format!("{line}#[|]#\n"));
            doc.line_ending = LineEnding::LF;
            insert_newline(&mut doc, view, None).unwrap();
            assert_eq!(doc.text(), format!("{line}\n{leader}\n").as_str());
        }
    }

    #[tokio::test]
    async fn joining_preserves_sudoers_directives() {
        let (mut doc, view) = with_language("sudoers", "#[|# note\n#include /etc/local]#\n");
        join_selections(&mut doc, view, false).unwrap();
        assert_eq!(doc.text(), "# note #include /etc/local\n");
    }
}
