//! The `DocumentFormatter` forms the bridge between the raw document text
//! and onscreen positioning. It yields the text graphemes as an iterator
//! and traverses (part) of the document text. During that traversal it
//! handles grapheme detection, softwrapping and annotations.
//! It yields `FormattedGrapheme`s and their corresponding visual coordinates.
//!
//! As both virtual text and softwrapping can insert additional lines into the document
//! it is generally not possible to find the start of the previous visual line.
//! Instead the `DocumentFormatter` starts at the last "checkpoint" (usually a linebreak)
//! called a "block" and the caller must advance it as needed.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt::Debug;
use std::mem::replace;

#[cfg(test)]
mod test;

use unicode_segmentation::{Graphemes, UnicodeSegmentation};

use stdx::rope::{RopeExt as _, RopeGraphemes, RopeSliceExt};

use crate::text_annotations::{AnnotationCursor, InlineAnnotation, TextAnnotations};
use crate::DisplayPosition;
use editor_core::graphemes::{Grapheme, GraphemeStr};
use editor_core::highlight::Highlight;
use editor_core::RopeSlice;

#[derive(Debug, Clone, Copy)]
pub enum GraphemeSource {
    Document {
        codepoints: usize,
    },
    /// Selectable replacement text. Every label grapheme has the fold's start
    /// position; only its last grapheme consumes the concealed document text.
    Conceal {
        codepoints: usize,
    },
    /// Inline virtual text can not be highlighted with a `Highlight` iterator
    /// because it's not part of the document. Instead the `Highlight`
    /// is emitted right by the document formatter
    VirtualText {
        highlight: Option<Highlight>,
    },
}

impl GraphemeSource {
    /// Returns whether this grapheme is virtual inline text
    pub fn is_virtual(self) -> bool {
        matches!(self, GraphemeSource::VirtualText { .. })
    }

    pub fn is_eof(self) -> bool {
        // all doc chars except the EOF char have non-zero codepoints
        matches!(self, GraphemeSource::Document { codepoints: 0 })
    }

    pub fn doc_chars(self) -> usize {
        match self {
            GraphemeSource::Document { codepoints } | GraphemeSource::Conceal { codepoints } => {
                codepoints
            }
            GraphemeSource::VirtualText { .. } => 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FormattedGrapheme<'a> {
    pub raw: Grapheme<'a>,
    pub source: GraphemeSource,
    /// The exact inline entry and byte offset that produced this glyph.
    /// Wrapping indicators, document text, overlays and conceals have no entry.
    pub inline_annotation: Option<InlineAnnotationSource<'a>>,
    pub visual_pos: DisplayPosition,
    /// Document line at the start of the grapheme
    pub line_idx: usize,
    /// Source line that begins this display block. A folded suffix can belong
    /// to a later document line while sharing the header's wrapped display rows.
    pub block_line_idx: usize,
    /// Document char position at the start of the grapheme
    pub char_idx: usize,
}

/// Provenance within an inline annotation, independent of its document anchor.
/// Several annotations may share one anchor and remain distinct after wrapping.
#[derive(Debug, Clone, Copy)]
pub struct InlineAnnotationSource<'a> {
    pub annotation: &'a InlineAnnotation,
    /// UTF-8 byte offset of the grapheme in the annotation's original text.
    pub byte_offset: usize,
}

impl FormattedGrapheme<'_> {
    pub fn is_virtual(&self) -> bool {
        self.source.is_virtual()
    }

    pub fn doc_chars(&self) -> usize {
        self.source.doc_chars()
    }

    pub fn is_whitespace(&self) -> bool {
        self.raw.is_whitespace()
    }

    pub fn width(&self) -> usize {
        self.raw.width()
    }

    pub fn is_word_boundary(&self) -> bool {
        self.raw.is_word_boundary()
    }
}

#[derive(Debug, Clone)]
struct GraphemeWithSource<'a> {
    grapheme: Grapheme<'a>,
    source: GraphemeSource,
    inline_annotation: Option<InlineAnnotationSource<'a>>,
    concealed_lines: usize,
}

impl<'a> GraphemeWithSource<'a> {
    fn new(
        g: GraphemeStr<'a>,
        visual_x: usize,
        tab_width: u16,
        source: GraphemeSource,
        inline_annotation: Option<InlineAnnotationSource<'a>>,
    ) -> GraphemeWithSource<'a> {
        GraphemeWithSource {
            grapheme: Grapheme::new(g, visual_x, tab_width),
            source,
            inline_annotation,
            concealed_lines: 0,
        }
    }
    fn placeholder() -> Self {
        GraphemeWithSource {
            grapheme: Grapheme::Other { g: " ".into() },
            source: GraphemeSource::Document { codepoints: 0 },
            inline_annotation: None,
            concealed_lines: 0,
        }
    }

    fn doc_chars(&self) -> usize {
        self.source.doc_chars()
    }

    fn is_whitespace(&self) -> bool {
        self.grapheme.is_whitespace()
    }

    fn is_newline(&self) -> bool {
        matches!(self.grapheme, Grapheme::Newline)
    }

    fn is_eof(&self) -> bool {
        self.source.is_eof()
    }

    fn width(&self) -> usize {
        self.grapheme.width()
    }

    fn is_word_boundary(&self) -> bool {
        self.grapheme.is_word_boundary()
    }
}

#[derive(Debug)]
struct InlineAnnotationIter<'a> {
    annotation: &'a InlineAnnotation,
    graphemes: Graphemes<'a>,
    highlight: Option<Highlight>,
    byte_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFormat {
    pub soft_wrap: bool,
    pub tab_width: u16,
    pub max_wrap: u16,
    pub max_indent_retain: u16,
    pub viewport_width: u16,
    pub soft_wrap_at_text_width: bool,
}

// test implementation is basically only used for testing or when softwrap is always disabled
impl Default for TextFormat {
    fn default() -> Self {
        TextFormat {
            soft_wrap: false,
            tab_width: 4,
            max_wrap: 3,
            max_indent_retain: 4,
            viewport_width: 17,
            soft_wrap_at_text_width: false,
        }
    }
}

/// Count printable ASCII up to `limit`. Leave the last character for the
/// grapheme iterator if a following Unicode scalar could combine with it.
fn plain_prefix(text: RopeSlice, limit: usize) -> usize {
    let mut skipped = 0;
    for chunk in text.chunks() {
        let bytes = chunk.as_bytes();
        // Check complete chunks without early exits so the compiler can vectorize.
        if bytes.len() < limit - skipped
            && bytes
                .iter()
                .fold(true, |plain, byte| plain & (0x20..=0x7e).contains(byte))
        {
            skipped += bytes.len();
            continue;
        }
        for &byte in bytes {
            if !byte.is_ascii() {
                return skipped.saturating_sub(1);
            }
            if skipped == limit || !(0x20..=0x7e).contains(&byte) {
                return skipped;
            }
            skipped += 1;
        }
    }
    skipped
}

/// Start a fresh visual row every 16K source characters on soft-wrapped lines.
/// This bounds how much text must be formatted to recover a nearby position.
const SOFT_WRAP_BLOCK: usize = 16 * 1024;

/// Both seeking and sequential formatting use the first whole grapheme at or
/// after each multiple of SOFT_WRAP_BLOCK. A newline or EOF belongs to the
/// preceding block. The last block runs until the formatter sees a newline.
fn wrap_block(
    text: RopeSlice,
    line: usize,
    line_start: usize,
    pos: usize,
) -> std::ops::Range<usize> {
    use editor_core::graphemes::{
        ensure_grapheme_boundary_next, ensure_grapheme_boundary_prev, prev_grapheme_boundary,
    };

    if text.len_chars() <= line_start + SOFT_WRAP_BLOCK
        || line >= text.len_lines(stdx::rope::LINE_TYPE)
        || text.line_to_char_idx(line + 1) <= line_start + SOFT_WRAP_BLOCK
    {
        return line_start..usize::MAX;
    }

    let end = editor_core::line_ending::line_end_char_index(&text, line);
    let anchor = if pos >= end {
        prev_grapheme_boundary(text, end)
    } else {
        ensure_grapheme_boundary_prev(text, pos)
    };
    let block = (anchor - line_start) / SOFT_WRAP_BLOCK;
    let target = line_start + block * SOFT_WRAP_BLOCK;
    let start = ensure_grapheme_boundary_next(text, target);
    let next = ensure_grapheme_boundary_next(text, (target + SOFT_WRAP_BLOCK).min(end));
    let block_end = if next < end { next } else { usize::MAX };
    start..block_end
}

#[derive(Debug)]
pub struct DocumentFormatter<'t> {
    text: RopeSlice<'t>,
    text_fmt: &'t TextFormat,
    annotations: &'t TextAnnotations<'t>,
    annotation_cursor: AnnotationCursor<'t>,

    /// The visual position at the end of the last yielded word boundary
    visual_pos: DisplayPosition,
    graphemes: RopeGraphemes<'t>,
    /// The character pos of the `graphemes` iter used for inserting annotations
    char_pos: usize,
    /// The line pos of the `graphemes` iter used for inserting annotations
    line_pos: usize,
    block_line_pos: usize,
    exhausted: bool,

    inline_annotation_graphemes: Option<InlineAnnotationIter<'t>>,
    conceal_graphemes: Option<(std::iter::Peekable<Graphemes<'t>>, usize)>,
    /// Next soft-wrap checkpoint, or `usize::MAX` for the rest of the line.
    block_end: usize,
    /// Avoid repeatedly scanning for ASCII runs in dense Unicode text.
    skip_retry_at: usize,

    // softwrap specific
    /// The indentation of the current line
    /// Is set to `None` if the indentation level is not yet known
    /// because no non-whitespace graphemes have been encountered yet
    indent_level: Option<usize>,
    /// In case a long word needs to be split a single grapheme might need to be wrapped
    /// while the rest of the word stays on the same line
    peeked_grapheme: Option<GraphemeWithSource<'t>>,
    /// A first-in first-out (fifo) buffer for the Graphemes of any given word
    word_buf: Vec<GraphemeWithSource<'t>>,
    /// The index of the next grapheme that will be yielded from the `word_buf`
    word_i: usize,
}

impl<'t> DocumentFormatter<'t> {
    /// Start at the preceding line break or soft-wrap checkpoint.
    pub fn new_at_prev_checkpoint(
        text: RopeSlice<'t>,
        text_fmt: &'t TextFormat,
        annotations: &'t TextAnnotations,
        char_idx: usize,
    ) -> Self {
        let char_idx = char_idx.min(text.len_chars());
        let char_idx = annotations.checkpoint_anchor(text, char_idx);
        let block_line_idx = text.char_to_line_idx(char_idx);
        let line_start = text.line_to_char_idx(block_line_idx);
        let block = if text_fmt.soft_wrap {
            wrap_block(text, block_line_idx, line_start, char_idx)
        } else {
            line_start..usize::MAX
        };

        DocumentFormatter {
            text,
            text_fmt,
            annotations,
            annotation_cursor: annotations.cursor(block.start),
            visual_pos: DisplayPosition { row: 0, col: 0 },
            graphemes: text.slice_chars(block.start..).graphemes(),
            char_pos: block.start,
            exhausted: false,
            // Only the start of a document line establishes indentation.
            indent_level: (block.start != line_start).then_some(0),
            peeked_grapheme: None,
            word_buf: Vec::with_capacity(64),
            word_i: 0,
            line_pos: block_line_idx,
            block_line_pos: block_line_idx,
            inline_annotation_graphemes: None,
            conceal_graphemes: None,
            skip_retry_at: 0,
            block_end: block.end,
        }
    }

    fn advance_block(&mut self) {
        // A fold can jump over a checkpoint. Only visible breaks start a row.
        if self.char_pos == self.block_end {
            let virtual_lines = self.annotation_cursor.virtual_lines_at(
                self.char_pos,
                self.visual_pos,
                self.line_pos,
            );
            self.visual_pos.row += 1 + virtual_lines;
            self.visual_pos.col = 0;
            self.indent_level = Some(0);
        }
        let line_start = self.text.line_to_char_idx(self.line_pos);
        self.block_end = wrap_block(self.text, self.line_pos, line_start, self.char_pos).end;
    }

    fn next_inline_annotation_grapheme(
        &mut self,
        char_pos: usize,
    ) -> Option<(&'t str, Option<Highlight>, InlineAnnotationSource<'t>)> {
        loop {
            if let Some(current) = self.inline_annotation_graphemes.as_mut()
                && let Some(grapheme) = current.graphemes.next()
            {
                let source = InlineAnnotationSource {
                    annotation: current.annotation,
                    byte_offset: current.byte_offset,
                };
                current.byte_offset += grapheme.len();
                return Some((grapheme, current.highlight, source));
            }

            if let Some((annotation, highlight)) =
                self.annotation_cursor.next_inline_annotation_at(char_pos)
            {
                self.inline_annotation_graphemes = Some(InlineAnnotationIter {
                    annotation,
                    graphemes: UnicodeSegmentation::graphemes(&*annotation.text, true),
                    highlight,
                    byte_offset: 0,
                })
            } else {
                return None;
            }
        }
    }

    fn advance_grapheme(&mut self, col: usize, char_pos: usize) -> Option<GraphemeWithSource<'t>> {
        if self.conceal_graphemes.is_none()
            && let Some(conceal) = self.annotations.conceal_at(char_pos)
        {
            let end = conceal.range.end;
            self.graphemes = self.text.slice_chars(end..).graphemes();
            self.annotation_cursor.skip_concealed(end);
            self.conceal_graphemes = Some((conceal.text().graphemes(true).peekable(), end));
        }
        if let Some((label, end)) = &mut self.conceal_graphemes {
            // An empty label still consumes its entire source range.
            let grapheme = label.next().unwrap_or_default();
            let consumed = if label.peek().is_none() {
                *end - char_pos
            } else {
                0
            };
            let concealed_lines = if consumed == 0 {
                0
            } else {
                self.text.char_to_line_idx(char_pos + consumed)
                    - self.text.char_to_line_idx(char_pos)
            };
            if consumed != 0 {
                self.conceal_graphemes = None;
            }
            return Some(GraphemeWithSource {
                grapheme: Grapheme::new(grapheme.into(), col, self.text_fmt.tab_width),
                source: GraphemeSource::Conceal {
                    codepoints: consumed,
                },
                inline_annotation: None,
                concealed_lines,
            });
        }
        let (grapheme, source, inline_annotation) = if let Some((grapheme, highlight, annotation)) =
            self.next_inline_annotation_grapheme(char_pos)
        {
            (
                grapheme.into(),
                GraphemeSource::VirtualText { highlight },
                Some(annotation),
            )
        } else if let Some(grapheme) = self.graphemes.next() {
            let codepoints = grapheme.len_chars();

            let overlay = self.annotation_cursor.overlay_at(char_pos);
            let grapheme = match overlay {
                Some((overlay, _)) => overlay.grapheme.as_str().into(),
                None => Cow::from(grapheme).into(),
            };

            (grapheme, GraphemeSource::Document { codepoints }, None)
        } else {
            if self.exhausted {
                return None;
            }
            self.exhausted = true;
            // EOF grapheme is required for rendering
            // and correct position computations
            return Some(GraphemeWithSource {
                grapheme: Grapheme::Other { g: " ".into() },
                source: GraphemeSource::Document { codepoints: 0 },
                inline_annotation: None,
                concealed_lines: 0,
            });
        };

        let grapheme = GraphemeWithSource::new(
            grapheme,
            col,
            self.text_fmt.tab_width,
            source,
            inline_annotation,
        );

        Some(grapheme)
    }

    /// Move a word to the next visual line
    fn wrap_word(&mut self) -> usize {
        // softwrap this word to the next line
        let indent_carry_over = if let Some(indent) = self.indent_level {
            if indent as u16 <= self.text_fmt.max_indent_retain {
                indent as u16
            } else {
                0
            }
        } else {
            // ensure the indent stays 0
            self.indent_level = Some(0);
            0
        };

        let virtual_lines =
            self.annotation_cursor
                .virtual_lines_at(self.char_pos, self.visual_pos, self.line_pos);
        self.visual_pos.col = indent_carry_over as usize;
        self.visual_pos.row += 1 + virtual_lines;
        let mut word_width = 0;
        for grapheme in &mut self.word_buf {
            let visual_x = self.visual_pos.col + word_width;
            grapheme
                .grapheme
                .change_position(visual_x, self.text_fmt.tab_width);
            word_width += grapheme.width();
        }
        if let Some(grapheme) = &mut self.peeked_grapheme {
            let visual_x = self.visual_pos.col + word_width;
            grapheme
                .grapheme
                .change_position(visual_x, self.text_fmt.tab_width);
        }
        word_width
    }

    fn peek_grapheme(&mut self, col: usize, char_pos: usize) -> Option<&GraphemeWithSource<'t>> {
        if self.peeked_grapheme.is_none() {
            self.peeked_grapheme = self.advance_grapheme(col, char_pos);
        }
        self.peeked_grapheme.as_ref()
    }

    fn next_grapheme(&mut self, col: usize, char_pos: usize) -> Option<GraphemeWithSource<'t>> {
        self.peek_grapheme(col, char_pos);
        self.peeked_grapheme.take()
    }

    fn advance_to_next_word(&mut self) {
        self.word_buf.clear();
        let mut word_width = 0;
        let mut word_chars = 0;

        if self.exhausted {
            return;
        }

        loop {
            let mut col = self.visual_pos.col + word_width;
            let char_pos = self.char_pos + word_chars;
            // Never buffer a word across a checkpoint.
            if char_pos >= self.block_end && !self.word_buf.is_empty() {
                return;
            }
            match col.cmp(&(self.text_fmt.viewport_width as usize)) {
                // The EOF char and newline chars are always selectable in mitos. That means
                // that wrapping happens "too-early" if a word fits a line perfectly. This
                // is intentional so that all selectable graphemes are always visible (and
                // therefore the cursor never disappears). However if the user manually set a
                // lower softwrap width then this is undesirable. Just increasing the viewport-
                // width by one doesn't work because if a line is wrapped multiple times then
                // some words may extend past the specified width.
                //
                // So we special case a word that ends exactly at line bounds and is followed
                // by a newline/eof character here.
                Ordering::Equal
                    if self.text_fmt.soft_wrap_at_text_width
                        && self
                            .peek_grapheme(col, char_pos)
                            .is_some_and(|grapheme| grapheme.is_newline() || grapheme.is_eof()) => {
                }
                Ordering::Equal if word_width > self.text_fmt.max_wrap as usize => return,
                Ordering::Greater if word_width > self.text_fmt.max_wrap as usize => {
                    self.peeked_grapheme = self.word_buf.pop();
                    return;
                }
                Ordering::Equal | Ordering::Greater => {
                    word_width = self.wrap_word();
                    col = self.visual_pos.col + word_width;
                }
                Ordering::Less => {
                    let viewport_width = self.text_fmt.viewport_width as usize;
                    if self
                        .peek_grapheme(col, char_pos)
                        .is_some_and(|grapheme| col + grapheme.width() > viewport_width)
                    {
                        word_width = self.wrap_word();
                        col = self.visual_pos.col + word_width;
                    }
                }
            }

            let Some(grapheme) = self.next_grapheme(col, char_pos) else {
                return;
            };
            word_chars += grapheme.doc_chars();

            // Track indentation
            if !grapheme.is_whitespace() && self.indent_level.is_none() {
                self.indent_level = Some(self.visual_pos.col);
            } else if grapheme.grapheme == Grapheme::Newline {
                self.indent_level = None;
            }

            let is_word_boundary = grapheme.is_word_boundary();
            word_width += grapheme.width();
            self.word_buf.push(grapheme);

            if is_word_boundary {
                return;
            }
        }
    }

    /// Discard the rest of an unwrapped document line without formatting it.
    /// The next item starts the following line at column zero. At the final
    /// line this also consumes the synthetic EOF cell. No exact line width is
    /// computed, so callers must not need positions or hooks in the discarded tail.
    /// Returns false without advancing for wrapping, folds, overlays, virtual-line
    /// sessions, or inline annotations in the tail.
    pub fn skip_unwrapped_line_tail(&mut self) -> bool {
        if self.text_fmt.soft_wrap
            || self.exhausted
            || self.visual_pos.col == 0
            || self
                .inline_annotation_graphemes
                .as_ref()
                .is_some_and(|current| !current.graphemes.as_str().is_empty())
        {
            return false;
        }
        let next_line = self.line_pos + 1;
        let has_next_line = next_line < self.text.len_lines(stdx::rope::LINE_TYPE);
        let end = if has_next_line {
            self.text.line_to_char_idx(next_line)
        } else {
            self.text.len_chars()
        };
        let annotation_end = end + usize::from(!has_next_line);
        if !self
            .annotations
            .can_skip_unwrapped_tail(self.char_pos..annotation_end)
        {
            return false;
        }
        self.char_pos = end;
        self.graphemes = self.text.slice_chars(end..).graphemes();
        self.annotation_cursor.skip_concealed(end);
        self.inline_annotation_graphemes = None;
        self.indent_level = None;
        self.visual_pos.row += 1;
        self.visual_pos.col = 0;
        self.line_pos = next_line;
        self.block_line_pos = next_line;
        self.exhausted = !has_next_line;
        true
    }

    /// Advance over unwrapped, unannotated ASCII up to either exclusive limit.
    /// Each skipped character occupies one cell. Returns the number skipped.
    pub fn skip_plain_text(&mut self, char_limit: usize, col_limit: usize) -> usize {
        let start = self.char_pos;
        if self.text_fmt.soft_wrap
            || self.exhausted
            || start < self.skip_retry_at
            || start >= char_limit
            || self.visual_pos.col >= col_limit
            || self.conceal_graphemes.is_some()
            || self
                .inline_annotation_graphemes
                .as_ref()
                .is_some_and(|(items, _)| !items.as_str().is_empty())
        {
            return 0;
        }

        let anchor = self
            .annotation_cursor
            .next_anchor(self.annotations.conceals(), start);
        let limit = char_limit
            .min(anchor)
            .saturating_sub(start)
            .min(col_limit - self.visual_pos.col);
        if limit == 0 {
            return 0;
        }
        let skipped = plain_prefix(self.text.slice_chars(start..), limit);
        if skipped == 0 {
            self.skip_retry_at = start + 32;
            return 0;
        }
        self.char_pos += skipped;
        self.visual_pos.col += skipped;
        self.graphemes = self.text.slice_chars(self.char_pos..).graphemes();
        skipped
    }

    /// returns the char index at the end of the last yielded grapheme
    pub fn next_char_pos(&self) -> usize {
        self.char_pos
    }

    /// Visual position immediately after the last yielded grapheme.
    pub(crate) fn next_visual_pos(&self) -> DisplayPosition {
        self.visual_pos
    }
}

impl<'t> Iterator for DocumentFormatter<'t> {
    type Item = FormattedGrapheme<'t>;

    fn next(&mut self) -> Option<Self::Item> {
        let grapheme = if self.text_fmt.soft_wrap {
            if self.word_i >= self.word_buf.len() {
                if self.char_pos >= self.block_end && self.peeked_grapheme.is_none() {
                    self.advance_block();
                }
                self.advance_to_next_word();
                self.word_i = 0;
            }
            let grapheme = replace(
                self.word_buf.get_mut(self.word_i)?,
                GraphemeWithSource::placeholder(),
            );
            self.word_i += 1;
            grapheme
        } else {
            self.advance_grapheme(self.visual_pos.col, self.char_pos)?
        };

        let concealed_lines = grapheme.concealed_lines;
        let grapheme = FormattedGrapheme {
            raw: grapheme.grapheme,
            source: grapheme.source,
            inline_annotation: grapheme.inline_annotation,
            visual_pos: self.visual_pos,
            line_idx: self.line_pos,
            block_line_idx: self.block_line_pos,
            char_idx: self.char_pos,
        };

        self.char_pos += grapheme.doc_chars();
        if !grapheme.is_virtual() {
            self.annotation_cursor
                .process_virtual_text_anchors(&grapheme);
        }
        self.line_pos += concealed_lines;
        if grapheme.raw == Grapheme::Newline {
            // move to end of newline char
            self.visual_pos.col += 1;
            let virtual_lines = self.annotation_cursor.virtual_lines_at(
                self.char_pos,
                self.visual_pos,
                self.line_pos,
            );
            self.visual_pos.row += 1 + virtual_lines;
            self.visual_pos.col = 0;
            if !grapheme.is_virtual() {
                self.line_pos += 1;
                self.block_line_pos = self.line_pos;
                if self.text_fmt.soft_wrap {
                    self.block_end =
                        wrap_block(self.text, self.line_pos, self.char_pos, self.char_pos).end;
                }
            }
        } else {
            self.visual_pos.col += grapheme.width();
        }
        Some(grapheme)
    }
}
