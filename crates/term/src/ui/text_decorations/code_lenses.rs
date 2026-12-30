//! Clipped code lens labels after the final visual segment of a document line.

use std::ops::Range;
use stdx::rope::RopeExt as _;
use text_layout::DisplayPosition;

use editor_core::{line_ending::line_end_char_index, Rope};

use text_layout::doc_formatter::FormattedGrapheme;
use theme::Style;
use view::document::CodeLens;

use super::Decoration;
use crate::ui::document::{LinePos, TextRenderer};

pub struct CodeLensDecoration<'a> {
    text: &'a Rope,
    lenses: &'a [CodeLens],
    merged: Vec<(usize, Option<&'a str>)>,
    style: Style,
    hidden_line: Option<usize>,
    index: usize,
    ready: Option<(usize, Range<usize>)>,
}

impl<'a> CodeLensDecoration<'a> {
    pub fn new(
        text: &'a Rope,
        lenses: &'a [CodeLens],
        style: Style,
        hidden_line: Option<usize>,
    ) -> Self {
        Self {
            text,
            lenses,
            merged: Vec::new(),
            style,
            hidden_line,
            index: 0,
            ready: None,
        }
    }

    pub fn with_plugins(mut self, plugins: impl Iterator<Item = &'a plugins::CodeLens>) -> Self {
        self.merged
            .extend(plugins.map(|lens| (lens.offset as usize, Some(lens.title.as_str()))));
        if !self.merged.is_empty() {
            self.merged
                .extend(self.lenses.iter().map(Self::server_label));
            self.merged.sort_by_key(|&(offset, _)| offset);
        }
        self
    }

    fn server_label(lens: &CodeLens) -> (usize, Option<&str>) {
        (
            lens.char_idx,
            lens.lens.command.as_ref().map(|cmd| cmd.title.as_str()),
        )
    }

    fn get(&self, index: usize) -> Option<(usize, Option<&str>)> {
        if self.merged.is_empty() {
            self.lenses.get(index).map(Self::server_label)
        } else {
            self.merged.get(index).copied()
        }
    }

    fn next_anchor(&self) -> usize {
        self.get(self.index).map_or(usize::MAX, |(offset, _)| {
            line_end_char_index(&self.text.slice(..), self.text.char_to_line_idx(offset))
        })
    }
}

impl Decoration for CodeLensDecoration<'_> {
    fn can_skip_unwrapped_tail(&self) -> bool {
        self.ready.is_none()
    }

    fn reset_pos(&mut self, pos: usize) -> usize {
        self.ready = None;
        let line = self.text.char_to_line_idx(pos.min(self.text.len_chars()));
        self.index = if self.merged.is_empty() {
            self.lenses
                .partition_point(|lens| self.text.char_to_line_idx(lens.char_idx) < line)
        } else {
            self.merged
                .partition_point(|&(offset, _)| self.text.char_to_line_idx(offset) < line)
        };
        self.next_anchor()
    }

    fn decorate_grapheme(&mut self, _: &mut TextRenderer, grapheme: &FormattedGrapheme) -> usize {
        if grapheme.is_virtual() {
            return grapheme.char_idx;
        }
        let start = self.index;
        while self
            .get(self.index)
            .is_some_and(|(offset, _)| self.text.char_to_line_idx(offset) == grapheme.line_idx)
        {
            self.index += 1;
        }
        self.ready = Some((grapheme.line_idx, start..self.index));
        self.next_anchor()
    }

    fn render_virt_lines(
        &mut self,
        renderer: &mut TextRenderer,
        pos: LinePos,
        off: DisplayPosition,
    ) -> DisplayPosition {
        let Some((line, indices)) = self.ready.take() else {
            return DisplayPosition::new(0, 0);
        };
        if line != pos.doc_line
            || self.hidden_line == Some(line)
            || (pos.visual_line as usize) < renderer.offset.row
            || pos.visual_line as usize - renderer.offset.row >= renderer.viewport.height as usize
        {
            return DisplayPosition::new(0, 0);
        }
        let titles: Vec<_> = indices
            .filter_map(|index| self.get(index)?.1)
            .map(|title| {
                title
                    .chars()
                    .map(|c| {
                        if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
                            ' '
                        } else {
                            c
                        }
                    })
                    .collect::<String>()
            })
            .filter(|title| !title.trim().is_empty())
            .collect();
        if titles.is_empty() {
            return DisplayPosition::new(0, 0);
        }
        let labels = format!("▶ {}", titles.join(" · "));
        super::end_of_line::draw_label(renderer, pos, off, &labels, self.style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{
        document::render_text,
        text_decorations::{DecorationManager, InlineDiagnostics},
    };
    use arc_swap::ArcSwap;
    use editor_config::{DiagnosticFilter, InlineDiagnosticsConfig};

    use ::diagnostics::Diagnostic;
    use ::diagnostics::{DiagnosticProvider, Severity};
    use language::syntax;
    use lsp_client::{lsp, LanguageServerId};
    use std::sync::Arc;
    use theme::Theme;
    use tui::{buffer::Buffer, layout::Rect};
    use view::Document;

    fn document(text: &str, soft_wrap: bool) -> Document {
        let mut config = editor_config::Config::default();
        config.soft_wrap.enable = Some(soft_wrap);
        Document::from(
            Rope::from_str(text),
            None,
            Arc::new(ArcSwap::from_pointee(config)),
            Arc::new(syntax::Loader::default()),
        )
    }

    fn lens(char_idx: usize, title: &str) -> CodeLens {
        CodeLens {
            char_idx,
            language_server_id: LanguageServerId::default(),
            lens: lsp::CodeLens {
                range: lsp::Range::default(),
                data: None,
                command: Some(lsp::Command {
                    tooltip: None,
                    title: title.into(),
                    command: "run".into(),
                    arguments: None,
                }),
            },
        }
    }

    fn render(
        doc: &Document,
        lenses: &[CodeLens],
        width: u16,
        offset: DisplayPosition,
        hidden: Option<usize>,
    ) -> Buffer {
        let theme = Theme::default();
        let mut surface = Buffer::empty(Rect::new(0, 0, width + 4, 12));
        for cell in &mut surface.content {
            cell.set_symbol("#");
        }
        for y in 1..11 {
            for x in 2..width + 2 {
                surface[(x, y)].set_symbol(" ");
            }
        }
        let viewport = view::graphics::Rect::new(2, 1, width, 10);
        let mut renderer = TextRenderer::new(
            &mut surface,
            crate::ui::document::render_settings(doc, &doc.config.load()),
            &theme,
            offset,
            viewport,
        );
        let mut decorations = DecorationManager::default();
        let config = InlineDiagnosticsConfig {
            cursor_line: DiagnosticFilter::Disable,
            other_lines: DiagnosticFilter::Disable,
            ..Default::default()
        };
        decorations.add_decoration(InlineDiagnostics::new(
            doc.into(),
            &theme,
            0,
            config,
            DiagnosticFilter::Enable(Severity::Hint),
            false,
        ));
        decorations.add_decoration(CodeLensDecoration::new(
            doc.text(),
            lenses,
            Style::default(),
            hidden,
        ));
        render_text(
            &mut renderer,
            doc.text().slice(..),
            0,
            &doc.text_format(width),
            &text_layout::text_annotations::TextAnnotations::default(),
            std::iter::empty(),
            vec![],
            &theme,
            decorations,
        );
        surface
    }

    fn row(surface: &Buffer, row: u16) -> String {
        (2..surface.area.width - 2)
            .map(|col| surface[(col, row + 1)].symbol())
            .collect()
    }

    #[test]
    fn labels_follow_source_at_eof_lf_and_crlf_without_adding_rows() {
        for text in ["abc", "abc\nnext", "abc\r\nnext"] {
            let doc = document(text, false);
            let lenses = [lens(0, "Run"), lens(1, "3 references")];
            let surface = render(&doc, &lenses, 40, DisplayPosition::default(), None);
            assert!(
                row(&surface, 0).starts_with("abc  ▶ Run · 3 references"),
                "{}",
                row(&surface, 0)
            );
            if text.contains('\n') {
                assert!(row(&surface, 1).starts_with("next"));
            }
            assert!(!row(&surface, 1).contains("▶"));
        }
        let doc = document("abc", false);
        let exact = render(
            &doc,
            &[lens(0, "Run")],
            10,
            DisplayPosition::default(),
            None,
        );
        assert_eq!(row(&exact, 0), "abc  ▶ Run");
    }

    #[test]
    fn softwrapped_labels_only_use_the_last_segment_and_do_not_reflow_source() {
        let doc = document("foo foo foo foo foo foo foo foo\nnext", true);
        let baseline = render(&doc, &[], 20, DisplayPosition::default(), None);
        let surface = render(
            &doc,
            &[lens(0, "Run")],
            20,
            DisplayPosition::default(),
            None,
        );
        let lens_rows: Vec<_> = (0..10)
            .filter(|row_idx| row(&surface, *row_idx).contains("▶"))
            .collect();
        assert_eq!(lens_rows.len(), 1);
        assert!(lens_rows[0] > 0);
        assert!(!row(&surface, 0).contains("▶"));
        assert_eq!(
            (0..10).find(|line| row(&baseline, *line).starts_with("next")),
            (0..10).find(|line| row(&surface, *line).starts_with("next"))
        );
        for y in 0..12 {
            for x in 0..surface.area.width {
                let symbol = baseline[(x, y)].symbol();
                if symbol != " " && symbol != "#" {
                    assert_eq!(surface[(x, y)].symbol(), symbol);
                }
            }
        }
    }

    #[test]
    fn labels_clip_unicode_and_control_characters_to_the_split() {
        let doc = document("\t界e\u{301}\r\nnext", false);
        let lenses = [lens(0, "界界界界界\nmore\ttext")];
        let surface = render(&doc, &lenses, 20, DisplayPosition::default(), None);
        assert!(row(&surface, 0).contains("▶"));
        assert!(row(&surface, 0).contains('…'));
        assert!(row(&surface, 1).starts_with("next"));
        for y in 0..12 {
            for x in [0, 1, 22, 23] {
                assert_eq!(surface[(x, y)].symbol(), "#");
            }
        }
        let narrow = render(
            &document("abc", false),
            &[lens(0, "Run")],
            7,
            DisplayPosition::default(),
            None,
        );
        assert!(!row(&narrow, 0).contains("▶"));
    }

    #[test]
    fn diagnostics_take_precedence_and_lenses_use_only_the_remaining_width() {
        let mut doc = document("abc", false);
        doc.replace_diagnostics(
            [Diagnostic {
                range: editor_core::Range::new(0, 1).into(),
                ends_at_word: false,
                starts_at_word: false,
                zero_width: false,
                line: 0,
                message: "error".into(),
                severity: Some(Severity::Error),
                code: None,
                provider: DiagnosticProvider::Spelling,
                tags: vec![],
                source: None,
                data: None,
            }],
            &[],
            None,
        );
        let lenses = [lens(0, "Run")];
        let surface = render(&doc, &lenses, 30, DisplayPosition::default(), None);
        let line = row(&surface, 0);
        assert!(line.starts_with("abc  error"));
        assert!(line.find("error").unwrap() < line.find("▶ Run").unwrap());
        let narrow = render(&doc, &lenses, 12, DisplayPosition::default(), None);
        assert!(row(&narrow, 0).contains("error"));
        assert!(!row(&narrow, 0).contains("▶"));
    }

    #[test]
    fn horizontal_scrolling_and_completion_suppression_preserve_the_viewport() {
        let doc = document("abcdef", false);
        let lenses = [lens(0, "界 Run")];
        let surface = render(&doc, &lenses, 15, DisplayPosition::new(0, 10), None);
        assert!(
            row(&surface, 0).starts_with("界  Run"),
            "{}",
            row(&surface, 0)
        );
        let suppressed = render(&doc, &lenses, 30, DisplayPosition::default(), Some(0));
        assert!(!row(&suppressed, 0).contains("▶"));
        let below = render(&doc, &lenses, 30, DisplayPosition::new(11, 0), None);
        let baseline = render(&doc, &[], 30, DisplayPosition::new(11, 0), None);
        assert_eq!(below.content, baseline.content);
    }
}
