//! Location jumps, jump history, and labeled word navigation.

use super::context::Context;
use crate::{
    commands::movement::{
        extend_next_char, extend_prev_char, extend_till_char, extend_till_prev_char,
        extend_to_first_nonwhitespace, extend_to_line_end, extend_to_line_end_newline,
        extend_to_line_start, goto_first_nonwhitespace, goto_line_end, goto_line_end_newline,
        goto_line_start,
    },
    commands::picker::PathStyleConfig,
    ui::{self, overlay::overlaid, Picker},
};
use editor_core::{
    chars::char_is_word,
    graphemes::{self, next_grapheme_boundary},
    line_ending::line_end_char_index,
    movement as core_movement,
    movement::{Direction, Movement},
    Range, Selection, Tendril,
};
use std::{borrow::Cow, num::NonZeroUsize, path::Path};
use stdx::rope::RopeExt as _;
use stdx::rope::RopeSliceExt;
use text_layout::text_annotations::Overlay;
use ui_core::input::KeyCode;
use view::{
    document::Mode,
    editor::Action,
    quicklist::{QuicklistEntry, QuicklistPosition, QuicklistTarget},
    Document, DocumentId, Editor, View,
};

pub(super) fn goto_next_buffer(cx: &mut Context) {
    goto_buffer(cx.editor, Direction::Forward, cx.count());
}

pub(super) fn goto_previous_buffer(cx: &mut Context) {
    goto_buffer(cx.editor, Direction::Backward, cx.count());
}

pub(super) fn goto_buffer(editor: &mut Editor, direction: Direction, count: usize) {
    let current = view!(editor).document_id();

    let id = match direction {
        Direction::Forward => {
            let iter = editor.documents.keys();
            // skip 'count' times past current buffer
            iter.cycle().skip_while(|id| *id != &current).nth(count)
        }
        Direction::Backward => {
            let iter = editor.documents.keys();
            // skip 'count' times past current buffer
            iter.rev()
                .cycle()
                .skip_while(|id| *id != &current)
                .nth(count)
        }
    }
    .unwrap();

    let id = *id;

    editor.switch(id, Action::Replace);
}

pub(super) fn goto_file_start(cx: &mut Context) {
    goto_file_start_impl(cx, Movement::Move);
}

pub(super) fn extend_to_file_start(cx: &mut Context) {
    goto_file_start_impl(cx, Movement::Extend);
}

fn goto_file_start_impl(cx: &mut Context, movement: Movement) {
    if cx.count.is_some() {
        goto_line_impl(cx, movement);
    } else {
        let (view, doc) = current!(cx.editor);
        let text = doc.text().slice(..);
        let selection = doc
            .selection(view.id)
            .clone()
            .transform(|range| range.put_cursor(text, 0, movement == Movement::Extend));
        push_jump(view, doc);
        doc.set_selection(view.id, selection);
    }
}

pub(super) fn goto_file_end(cx: &mut Context) {
    goto_file_end_impl(cx, Movement::Move);
}

pub(super) fn extend_to_file_end(cx: &mut Context) {
    goto_file_end_impl(cx, Movement::Extend)
}

fn goto_file_end_impl(cx: &mut Context, movement: Movement) {
    let (view, doc) = current!(cx.editor);
    let text = doc.text().slice(..);
    let pos = doc.text().len_chars();
    let selection = doc
        .selection(view.id)
        .clone()
        .transform(|range| range.put_cursor(text, pos, movement == Movement::Extend));
    push_jump(view, doc);
    doc.set_selection(view.id, selection);
}

// Store a jump on the jumplist.
pub(super) fn push_jump(view: &mut View, doc: &mut Document) {
    doc.commit_changes();
    let jump = (doc.id(), doc.selection(view.id).clone());
    view.push_jump(doc, jump);
}

pub(super) fn goto_line(cx: &mut Context) {
    goto_line_impl(cx, Movement::Move);
}

fn goto_line_impl(cx: &mut Context, movement: Movement) {
    if cx.count.is_some() {
        let (view, doc) = current!(cx.editor);
        push_jump(view, doc);

        goto_line_without_jumplist(cx.editor, cx.count, movement);
    }
}

pub(super) fn goto_line_without_jumplist(
    editor: &mut Editor,
    count: Option<NonZeroUsize>,
    movement: Movement,
) {
    if let Some(count) = count {
        let (view, doc) = current!(editor);
        let text = doc.text().slice(..);
        let max_line = if text
            .line(
                text.len_lines(stdx::rope::LINE_TYPE) - 1,
                stdx::rope::LINE_TYPE,
            )
            .len_chars()
            == 0
        {
            // If the last line is blank, don't jump to it.
            text.len_lines(stdx::rope::LINE_TYPE).saturating_sub(2)
        } else {
            text.len_lines(stdx::rope::LINE_TYPE) - 1
        };
        let line_idx = std::cmp::min(count.get() - 1, max_line);
        let pos = text.line_to_char_idx(line_idx);
        let selection = doc
            .selection(view.id)
            .clone()
            .transform(|range| range.put_cursor(text, pos, movement == Movement::Extend));

        doc.set_selection(view.id, selection);
    }
}

pub(super) fn goto_last_line(cx: &mut Context) {
    goto_last_line_impl(cx, Movement::Move)
}

pub(super) fn extend_to_last_line(cx: &mut Context) {
    goto_last_line_impl(cx, Movement::Extend)
}

fn goto_last_line_impl(cx: &mut Context, movement: Movement) {
    let (view, doc) = current!(cx.editor);
    let text = doc.text().slice(..);
    let line_idx = if text
        .line(
            text.len_lines(stdx::rope::LINE_TYPE) - 1,
            stdx::rope::LINE_TYPE,
        )
        .len_chars()
        == 0
    {
        // If the last line is blank, don't jump to it.
        text.len_lines(stdx::rope::LINE_TYPE).saturating_sub(2)
    } else {
        text.len_lines(stdx::rope::LINE_TYPE) - 1
    };
    let pos = text.line_to_char_idx(line_idx);
    let selection = doc
        .selection(view.id)
        .clone()
        .transform(|range| range.put_cursor(text, pos, movement == Movement::Extend));

    push_jump(view, doc);
    doc.set_selection(view.id, selection);
}

pub(super) fn goto_column(cx: &mut Context) {
    goto_column_impl(cx, Movement::Move);
}

pub(super) fn extend_to_column(cx: &mut Context) {
    goto_column_impl(cx, Movement::Extend);
}

fn goto_column_impl(cx: &mut Context, movement: Movement) {
    let count = cx.count();
    let (view, doc) = current!(cx.editor);
    let text = doc.text().slice(..);
    let selection = doc.selection(view.id).clone().transform(|range| {
        let line = range.cursor_line(text);
        let line_start = text.line_to_char_idx(line);
        let line_end = line_end_char_index(&text, line);
        let pos = graphemes::nth_next_grapheme_boundary(text, line_start, count - 1).min(line_end);
        range.put_cursor(text, pos, movement == Movement::Extend)
    });
    push_jump(view, doc);
    doc.set_selection(view.id, selection);
}

pub(super) fn goto_last_accessed_file(cx: &mut Context) {
    let view = view_mut!(cx.editor);
    if let Some(alt) = view.pop_last_accessed_document() {
        cx.editor.switch(alt, Action::Replace);
    } else {
        cx.editor.set_error(|| "no last accessed buffer")
    }
}

pub(super) fn goto_last_modification(cx: &mut Context) {
    let mode = cx.editor.mode();
    let (view, doc) = current!(cx.editor);
    if let Some(pos) = view::editing::last_edit_pos(doc) {
        jump_to_edit(view, doc, mode, pos);
    }
}

pub(super) fn goto_older_edit(cx: &mut Context) {
    navigate_edit_locations(cx, Direction::Backward);
}

pub(super) fn goto_newer_edit(cx: &mut Context) {
    navigate_edit_locations(cx, Direction::Forward);
}

fn navigate_edit_locations(cx: &mut Context, direction: Direction) {
    let mode = cx.editor.mode();
    let count = cx.count();
    let (view, doc) = current!(cx.editor);
    if let Some(pos) = doc.edit_location(view.id, direction, count) {
        jump_to_edit(view, doc, mode, pos);
    }
}

fn jump_to_edit(view: &mut View, doc: &mut Document, mode: Mode, pos: usize) {
    let text = doc.text().slice(..);
    let selection = doc
        .selection(view.id)
        .clone()
        .transform(|range| range.put_cursor(text, pos, mode == Mode::Select));
    push_jump(view, doc);
    doc.set_selection(view.id, selection);
}

pub(super) fn goto_last_modified_file(cx: &mut Context) {
    if let Some(alt) = view!(cx.editor).last_modified_document() {
        cx.editor.switch(alt, Action::Replace);
    } else {
        cx.editor.set_error(|| "no last modified buffer")
    }
}

pub(super) fn jump_forward(cx: &mut Context) {
    cx.editor.jump_forward(cx.editor.tree.focus(), cx.count());
}

pub(super) fn jump_backward(cx: &mut Context) {
    cx.editor.jump_backward(cx.editor.tree.focus(), cx.count());
}

pub(super) fn save_selection(cx: &mut Context) {
    let (view, doc) = current!(cx.editor);
    push_jump(view, doc);
    cx.editor.set_status("Selection saved to jumplist");
}

pub(super) fn jumplist_picker(cx: &mut Context) {
    struct JumpMeta<'a> {
        id: DocumentId,
        path: Option<Cow<'a, Path>>,
        selection: Selection,
        line_start: usize,
        text: String,
        is_current: bool,
    }

    let documents = &cx.editor.documents;
    let new_meta = |current: DocumentId, doc_id: DocumentId, selection: Selection| {
        let doc = &documents[&doc_id];
        let text = doc.text().slice(..);
        let contents = selection
            .fragments(text)
            .map(Cow::into_owned)
            .collect::<Vec<_>>()
            .join(" ");
        let line_start = selection.primary().cursor_line(text);

        JumpMeta {
            id: doc_id,
            path: doc
                .path()
                .map(ToOwned::to_owned)
                .map(stdx::path::get_relative_path),
            selection,
            line_start,
            text: contents,
            is_current: current == doc_id,
        }
    };

    let options: Vec<_> = cx
        .editor
        .tree
        .views_mut()
        .flat_map(|(view, _)| {
            let current = view.document_id();
            let new_meta = &new_meta;
            view.jumps
                .entries(documents)
                .rev()
                .map(move |(doc_id, selection)| new_meta(current, *doc_id, selection.clone()))
        })
        .collect();

    let columns = [
        ui::PickerColumn::new("id", |item: &JumpMeta, _| item.id.to_string().into()),
        ui::PickerColumn::new("path", |item: &JumpMeta, config: &PathStyleConfig| {
            config.stylize(item.path.as_deref(), Some(item.line_start))
        })
        .with_prefix(|item, config| config.icon(item.path.as_deref())),
        ui::PickerColumn::new("flags", |item: &JumpMeta, _| {
            let mut flags = Vec::new();
            if item.is_current {
                flags.push("*");
            }

            if flags.is_empty() {
                "".into()
            } else {
                format!(" ({})", flags.join("")).into()
            }
        }),
        ui::PickerColumn::new("contents", |item: &JumpMeta, _| item.text.as_str().into()),
    ];

    let picker = Picker::new(
        cx.editor.redraw().clone(),
        columns,
        1, // path
        options,
        PathStyleConfig::new(cx.editor),
        |cx, meta, action| {
            cx.editor.switch(meta.id, action);
            let config = cx.editor.config();
            let (view, doc) = (view_mut!(cx.editor), doc_mut!(cx.editor, &meta.id));
            doc.set_selection(view.id, meta.selection.clone());
            if action.align_view(view, doc.id()) {
                view.ensure_cursor_in_view_center(doc, config.scroll.padding);
            }
        },
    )
    .with_title("Jump List")
    .with_preview(|editor, meta| {
        let doc = &editor.documents.get(&meta.id)?;
        let line = meta.selection.primary().cursor_line(doc.text().slice(..));
        Some((meta.id.into(), Some((line, line))))
    })
    .with_quicklist(|_editor, meta| {
        Some(QuicklistEntry {
            target: QuicklistTarget::Document(meta.id),
            position: QuicklistPosition::Selection(meta.selection.clone()),
        })
    });
    cx.push_layer(Box::new(overlaid(picker)));
}

pub(super) fn goto_word(cx: &mut Context) {
    jump_to_word(cx, Movement::Move)
}

pub(super) fn extend_to_word(cx: &mut Context) {
    jump_to_word(cx, Movement::Extend)
}

fn jump_to_label(cx: &mut Context, labels: Vec<Range>, behaviour: Movement) {
    let doc = doc!(cx.editor);
    let alphabet = &cx.editor.config().jump_label_alphabet;
    if labels.is_empty() {
        return;
    }
    let alphabet_char = |i| {
        let mut res = Tendril::new();
        res.push(alphabet[i]);
        res
    };

    // Add label for each jump candidate to the View as virtual text.
    let text = doc.text().slice(..);
    let mut overlays: Vec<_> = labels
        .iter()
        .enumerate()
        .flat_map(|(i, range)| {
            [
                Overlay::new(range.from(), alphabet_char(i / alphabet.len())),
                Overlay::new(
                    graphemes::next_grapheme_boundary(text, range.from()),
                    alphabet_char(i % alphabet.len()),
                ),
            ]
        })
        .collect();
    overlays.sort_unstable_by_key(|overlay| overlay.char_idx);
    let (view, doc) = current!(cx.editor);
    doc.set_jump_labels(view.id, overlays);

    // Accept two characters matching a visible label. Jump to the candidate
    // for that label if it exists.
    let primary_selection = doc.selection(view.id).primary();
    let view_id = view.id;
    let doc = doc.id();
    cx.on_next_key(move |cx, event| {
        let alphabet = &cx.editor.config().jump_label_alphabet;
        let Some(i) = event
            .char()
            .filter(|_| event.modifiers.is_empty())
            .and_then(|ch| alphabet.iter().position(|&it| it == ch))
        else {
            doc_mut!(cx.editor, &doc).remove_jump_labels(view_id);
            return;
        };
        let outer = i * alphabet.len();
        // Bail if the given character cannot be a jump label.
        if outer > labels.len() {
            doc_mut!(cx.editor, &doc).remove_jump_labels(view_id);
            return;
        }
        cx.on_next_key(move |cx, event| {
            doc_mut!(cx.editor, &doc).remove_jump_labels(view_id);
            let alphabet = &cx.editor.config().jump_label_alphabet;
            let Some(inner) = event
                .char()
                .filter(|_| event.modifiers.is_empty())
                .and_then(|ch| alphabet.iter().position(|&it| it == ch))
            else {
                return;
            };
            if let Some(mut range) = labels.get(outer + inner).copied() {
                range = if behaviour == Movement::Extend {
                    let anchor = if range.anchor < range.head {
                        let from = primary_selection.from();
                        if range.anchor < from {
                            range.anchor
                        } else {
                            from
                        }
                    } else {
                        let to = primary_selection.to();
                        if range.anchor > to {
                            range.anchor
                        } else {
                            to
                        }
                    };
                    Range::new(anchor, range.head)
                } else {
                    range.with_direction(Direction::Forward)
                };
                let doc = doc_mut!(cx.editor, &doc);
                let view = view_mut!(cx.editor, view_id);
                push_jump(view, doc);
                doc.set_selection(view_id, range.into());
            }
        });
    });
}

fn jump_to_word(cx: &mut Context, behaviour: Movement) {
    // Calculate the jump candidates: ranges for any visible words with two or
    // more characters.
    let alphabet = &cx.editor.config().jump_label_alphabet;
    if alphabet.is_empty() {
        return;
    }

    let jump_label_limit = alphabet.len() * alphabet.len();
    let mut words = Vec::with_capacity(jump_label_limit);
    let (view, doc) = current_ref!(cx.editor);
    let text = doc.text().slice(..);
    let layout = view.layout(doc, None);

    // This is not necessarily exact if there is virtual text like soft wrap.
    // It's ok though because the extra jump labels will not be rendered.
    let start = text.line_to_char_idx(text.char_to_line_idx(doc.view_offset(view.id).anchor));
    let end = text.line_to_char_idx(view.estimate_last_doc_line(doc) + 1);

    let primary_selection = doc.selection(view.id).primary();
    let cursor = primary_selection.cursor(text);
    let mut cursor_fwd = Range::point(cursor);
    let mut cursor_rev = Range::point(cursor);
    if text.get_char_at(cursor).is_some_and(|c| !c.is_whitespace()) {
        let cursor_word_end = core_movement::move_next_word_end(text, cursor_fwd, 1);
        //  single grapheme words need a special case
        if cursor_word_end.anchor == cursor {
            cursor_fwd = cursor_word_end;
        }
        let cursor_word_start = core_movement::move_prev_word_start(text, cursor_rev, 1);
        if cursor_word_start.anchor == next_grapheme_boundary(text, cursor) {
            cursor_rev = cursor_word_start;
        }
    }
    'outer: loop {
        let mut changed = false;
        while cursor_fwd.head < end {
            cursor_fwd = core_movement::move_next_word_end(text, cursor_fwd, 1);
            if let Some(conceal) = layout.annotations.conceal_at(cursor_fwd.cursor(text)) {
                cursor_fwd = Range::point(conceal.range.end);
                continue;
            }
            // The cursor is on a word that is atleast two graphemes long and
            // madeup of word characters. The latter condition is needed because
            // move_next_word_end simply treats a sequence of characters from
            // the same char class as a word so `=<` would also count as a word.
            let add_label = text
                .slice_chars(..cursor_fwd.head)
                .graphemes_rev()
                .take(2)
                .take_while(|g| g.chars().all(char_is_word))
                .count()
                == 2;
            if !add_label {
                continue;
            }
            changed = true;
            // skip any leading whitespace
            cursor_fwd.anchor += text
                .chars_at_char(cursor_fwd.anchor)
                .take_while(|&c| !char_is_word(c))
                .count();
            words.push(cursor_fwd);
            if words.len() == jump_label_limit {
                break 'outer;
            }
            break;
        }
        while cursor_rev.head > start {
            cursor_rev = core_movement::move_prev_word_start(text, cursor_rev, 1);
            if let Some(conceal) = layout.annotations.conceal_at(cursor_rev.cursor(text)) {
                cursor_rev = Range::point(conceal.range.start);
                continue;
            }
            // The cursor is on a word that is atleast two graphemes long and
            // madeup of word characters. The latter condition is needed because
            // move_prev_word_start simply treats a sequence of characters from
            // the same char class as a word so `=<` would also count as a word.
            let add_label = text
                .slice_chars(cursor_rev.head..)
                .graphemes()
                .take(2)
                .take_while(|g| g.chars().all(char_is_word))
                .count()
                == 2;
            if !add_label {
                continue;
            }
            changed = true;
            cursor_rev.anchor -= text
                .chars_at_char(cursor_rev.anchor)
                .reversed()
                .take_while(|&c| !char_is_word(c))
                .count();
            words.push(cursor_rev);
            if words.len() == jump_label_limit {
                break 'outer;
            }
            break;
        }
        if !changed {
            break;
        }
    }
    drop(layout);
    jump_to_label(cx, words, behaviour)
}

struct FlashMatch {
    range: Range,
    label: char,
}

#[allow(clippy::too_many_arguments)]
fn flash_chunks(editor: &mut Editor, input: &str, forward: bool) -> Option<Vec<FlashMatch>> {
    // if no search string provided - return early
    if input.is_empty() {
        return None;
    }

    // Calculate the jump candidates: ranges for any visible words with two or
    // more characters.
    let alphabet = &editor.config().jump_label_alphabet;
    if alphabet.is_empty() {
        return None;
    }

    let jump_label_limit = alphabet.len() * alphabet.len();
    let mut chunks = Vec::with_capacity(jump_label_limit);
    let (view, doc) = current_ref!(editor);
    let text = doc.text().slice(..);

    // This is not necessarily exact if there is virtual text like soft wrap.
    // It's ok though because the extra jump labels will not be rendered.
    let primary_selection = doc.selection(view.id).primary();

    if forward {
        let search_range = (primary_selection.anchor + 1)
            ..(text.line_to_char_idx(view.estimate_last_doc_line(doc) + 1) - input.len());
        for pos in search_range {
            if text.slice(pos..(pos + input.len())).as_str().unwrap_or("") == input {
                chunks.push(Range {
                    anchor: pos,
                    head: pos + input.len(),
                    old_visual_position: None,
                });
            }
        }
    } else {
        let search_range = (text
            .line_to_char_idx(text.char_to_line_idx(doc.view_offset(view.id).anchor))
            ..(primary_selection.anchor - input.len() + 1))
            .rev();
        for pos in search_range {
            if text.slice(pos..(pos + input.len())).as_str().unwrap_or("") == input {
                chunks.push(Range {
                    anchor: pos,
                    head: pos + input.len(),
                    old_visual_position: None,
                });
            }
        }
    }

    let trailing_letters: Vec<char> = chunks
        .iter()
        .filter(|w| w.len() >= input.len())
        .copied()
        .map(|w| text.char(w.head))
        .collect();

    let labels: Vec<char> = alphabet
        .iter()
        .copied()
        .filter(|l| !trailing_letters.contains(l))
        .collect();

    let results: Vec<FlashMatch> = chunks
        .iter()
        .zip(labels.iter())
        .map(|(m, l)| FlashMatch {
            range: *m,
            label: *l, // rust nonsence, but arguably right thing? copying a value of **char** instead of **borrowing** it
        })
        .collect();

    Some(results).filter(|ws| !ws.is_empty())
}

// fn find_char(cx: &mut Context, direction: Direction, inclusive: bool, extend: bool) {
fn flash_impl_rec(
    cx: &mut Context,
    movement: Movement,
    search_str: &str,
    possible_chunks: Option<Vec<FlashMatch>>,
    is_first_call: bool,
    forward: bool,
    inclusive: bool,
) {
    if !is_first_call && (search_str.is_empty() || possible_chunks.is_none()) {
        let (view, doc) = current!(cx.editor);
        let doc_id = doc.id();
        let view_id = view.id;

        doc_mut!(cx.editor, &doc_id).remove_jump_labels(view_id);

        return;
    }

    let search_str = search_str.to_string();

    // there are _some_ matches; we need to highlight them
    if !is_first_call && possible_chunks.is_some() {
        let (view, doc) = current!(cx.editor);
        let doc_id = doc.id();
        let view_id = view.id;

        doc.remove_jump_labels(view_id);

        if let Some(ref chunks) = possible_chunks {
            // Add label for each jump candidate to the View as virtual text.
            let mut overlays: Vec<_> = chunks
                .iter()
                .flat_map(|FlashMatch { range, label }| {
                    let mut ch1 = Tendril::new();
                    ch1.push(*label);

                    [Overlay::new(range.from() + search_str.len() - 1, ch1)] // First candidate for 't' handling
                })
                .collect();

            overlays.sort_unstable_by_key(|overlay| overlay.char_idx);

            doc_mut!(cx.editor, &doc_id).remove_jump_labels(view_id);
            doc_mut!(cx.editor, &doc_id).set_jump_labels(view.id, overlays);
        }
    }

    cx.on_next_key(move |cx, event| {
        let (view, doc) = current!(cx.editor);
        let doc_id = doc.id();
        let view_id = view.id;

        if event.code == KeyCode::Enter {
            if movement == Movement::Extend {
                if forward {
                    if inclusive {
                        extend_to_line_end_newline(cx);
                    } else {
                        extend_to_line_end(cx);
                    }
                } else if inclusive {
                    extend_to_line_start(cx)
                } else {
                    extend_to_first_nonwhitespace(cx)
                }
            } else if forward {
                if inclusive {
                    goto_line_end_newline(cx);
                } else {
                    goto_line_end(cx);
                }
            } else if inclusive {
                goto_line_start(cx)
            } else {
                goto_first_nonwhitespace(cx)
            }

            doc_mut!(cx.editor, &doc_id).remove_jump_labels(view_id);
            return;
        }

        if event.code == KeyCode::Esc {
            doc_mut!(cx.editor, &doc_id).remove_jump_labels(view_id);
            return;
        }

        if event.code == KeyCode::Backspace {
            if !search_str.is_empty() {
                // recur with one character less
                let mut new_search_str = search_str.to_string();
                new_search_str.pop();
                doc_mut!(cx.editor, &doc_id).remove_jump_labels(view_id);
                let new_chunks = flash_chunks(cx.editor, &new_search_str, forward);
                flash_impl_rec(
                    cx,
                    movement,
                    &new_search_str,
                    new_chunks,
                    false,
                    forward,
                    inclusive,
                );
            } else {
                // if string is already empty - cancel flash
                doc_mut!(cx.editor, &doc_id).remove_jump_labels(view_id);
            }

            return;
        }

        // empty search_str and possible_chunks case should be handled before this line
        // this is the first call scenario handling, when there are no matches yet
        // ys: add input character to the search string and repeat search

        let key_input = event.char().filter(|_| event.modifiers.is_empty()); // ys: apparently ignore some control char presses

        if is_first_call {
            // ys: apparently ignore some control char presses and move on within the same first call of the function
            doc_mut!(cx.editor, &doc_id).remove_jump_labels(view_id);
            let new_search_str = format!("{}{}", search_str, key_input.unwrap());
            let new_chunks = flash_chunks(cx.editor, &new_search_str, forward);
            flash_impl_rec(
                cx,
                movement,
                &new_search_str,
                new_chunks,
                false,
                forward,
                inclusive,
            );
            return;
        }

        // used later, prevent borrow checker errors
        let primary_selection = doc.selection(view.id).primary();

        // check if we've hit a match; allow for search of length 1
        if !is_first_call && !search_str.is_empty() {
            //ys: check the case where the input is a label
            if let Some(ref chunks) = possible_chunks {
                let key_char = key_input.unwrap();

                let matched_chunk = chunks.iter().find(|w| w.label == key_char);

                // we have a match, jump
                if let Some(FlashMatch { range, .. }) = matched_chunk {
                    //ys: handle the case where the input is a label
                    let range = if movement == Movement::Extend {
                        if forward {
                            if inclusive {
                                Range::new(primary_selection.anchor, range.head)
                            } else {
                                Range::new(primary_selection.anchor, range.anchor)
                            }
                        } else if inclusive {
                            Range::new(primary_selection.anchor + 1, range.anchor)
                        } else {
                            Range::new(primary_selection.anchor + 1, range.head)
                        }
                    } else {
                        // TODO: check if should move backward?
                        // range.with_direction(Direction::Forward)
                        Range::new(range.anchor, range.head)
                    };

                    doc_mut!(cx.editor, &doc_id).remove_jump_labels(view_id);
                    doc_mut!(cx.editor, &doc_id).set_selection(view_id, range.into());
                } else {
                    //ys: input is not a label but additional char to add to search str
                    let new_search_str = format!("{}{}", search_str, key_input.unwrap());
                    doc_mut!(cx.editor, &doc_id).remove_jump_labels(view_id);
                    let new_words = flash_chunks(cx.editor, &new_search_str, forward);
                    flash_impl_rec(
                        cx,
                        movement,
                        &new_search_str,
                        new_words,
                        false,
                        forward,
                        inclusive,
                    );
                }
            }
        }
    });
}

pub fn extend_flash_forward(cx: &mut Context) {
    let (view, doc) = current!(cx.editor);

    if doc.selection(view.id).ranges().len() > 1 {
        extend_next_char(cx);
    } else {
        flash_impl_rec(cx, Movement::Extend, "", None, true, true, true);
    }
}

pub fn extend_flash_backward(cx: &mut Context) {
    let (view, doc) = current!(cx.editor);

    if doc.selection(view.id).ranges().len() > 1 {
        extend_prev_char(cx);
    } else {
        flash_impl_rec(cx, Movement::Extend, "", None, true, false, true);
    }
}

pub fn extend_flash_forward_till(cx: &mut Context) {
    let (view, doc) = current!(cx.editor);

    if doc.selection(view.id).ranges().len() > 1 {
        extend_till_char(cx);
    } else {
        flash_impl_rec(cx, Movement::Extend, "", None, true, true, false);
    }
}

pub fn extend_flash_backward_till(cx: &mut Context) {
    let (view, doc) = current!(cx.editor);

    if doc.selection(view.id).ranges().len() > 1 {
        extend_till_prev_char(cx);
    } else {
        flash_impl_rec(cx, Movement::Extend, "", None, true, false, false);
    }
}

/// A command prompt owns its preview until it is confirmed or cancelled.
#[derive(Default)]
pub(super) enum GotoLinePreview {
    #[default]
    Idle,
    Active(GotoLineOrigin),
    Invalidated,
}

pub(super) struct GotoLineOrigin {
    document: DocumentId,
    view: view::ViewId,
    binding_revision: u64,
    document_version: i32,
    selection: Selection,
}

impl GotoLineOrigin {
    fn is_valid(&self, editor: &Editor) -> bool {
        editor.tree.try_get(self.view).is_some_and(|view| {
            view.document_id() == self.document && view.binding_revision() == self.binding_revision
        }) && editor
            .document(self.document)
            .is_some_and(|doc| doc.version() == self.document_version)
    }
}

impl GotoLinePreview {
    pub(super) fn abort(&mut self, editor: &mut Editor) {
        if matches!(self, Self::Invalidated) {
            return;
        }
        let Self::Active(origin) = std::mem::take(self) else {
            return;
        };
        if !origin.is_valid(editor) {
            *self = Self::Invalidated;
            return;
        }
        if editor.tree.focus() != origin.view {
            *self = Self::Invalidated;
        }
        let scrolloff = editor.config().scroll.padding;
        let doc = editor.documents.get_mut(&origin.document).unwrap();
        doc.set_selection(origin.view, origin.selection);
        editor
            .tree
            .get_mut(origin.view)
            .ensure_cursor_in_view(doc, scrolloff);
    }

    pub(super) fn handle(
        &mut self,
        editor: &mut Editor,
        args: ::command_line::Args,
        event: ui::PromptEvent,
    ) -> anyhow::Result<()> {
        use ui::PromptEvent;

        if event == PromptEvent::Abort || (event == PromptEvent::Update && args.is_empty()) {
            self.abort(editor);
            return Ok(());
        }
        let line = args[0].parse::<usize>()?;
        if matches!(self, Self::Idle) {
            let (view, doc) = current_ref!(editor);
            *self = Self::Active(GotoLineOrigin {
                document: doc.id(),
                view: view.id,
                binding_revision: view.binding_revision(),
                document_version: doc.version(),
                selection: doc.selection(view.id).clone(),
            });
        }
        let Self::Active(origin) = self else {
            return Ok(());
        };
        if !origin.is_valid(editor) {
            // A stale session must not attach itself to a replacement document or split.
            *self = Self::Invalidated;
            return Ok(());
        }
        if editor.tree.focus() != origin.view {
            self.abort(editor);
            *self = Self::Invalidated;
            return Ok(());
        }

        goto_line_preview(editor, NonZeroUsize::new(line));

        if event == PromptEvent::Validate
            && let Self::Active(origin) = std::mem::take(self)
        {
            let (view, doc) = current!(editor);
            view.push_jump(doc, (origin.document, origin.selection));
        }
        Ok(())
    }
}

fn goto_line_preview(editor: &mut Editor, line: Option<NonZeroUsize>) {
    let scrolloff = editor.config().scroll.padding;
    goto_line_without_jumplist(
        editor,
        line,
        if editor.mode() == Mode::Select {
            Movement::Extend
        } else {
            Movement::Move
        },
    );
    let (view, doc) = current!(editor);
    view.ensure_cursor_in_view(doc, scrolloff);
}

pub(super) mod typed {
    //! Typable navigation commands.

    use crate::compositor;
    use ::command_line::Args;
    use std::num::NonZeroUsize;

    #[cold]
    pub(in crate::commands) fn goto_line_number(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        let line = args[0].parse::<usize>()?;
        let (view, doc) = current!(cx.editor);
        let selection = doc.selection(view.id).clone();
        view.push_jump(doc, (doc.id(), selection));
        super::goto_line_preview(cx.editor, NonZeroUsize::new(line));

        Ok(())
    }
}
