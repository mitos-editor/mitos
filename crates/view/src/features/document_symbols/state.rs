//! Symbol trees, per-view breadcrumbs, and document-owned request lifetimes.

use event::TaskController;
use language::tags::{self, TagKind};
use lsp_client::{
    lsp::{self, DocumentSymbol},
    OffsetEncoding,
};
use std::sync::Arc;

use crate::{Document, ViewId};

#[derive(Default)]
pub(crate) struct DocumentSymbols {
    cache: Option<DocumentSymbolCache>,
    pub(super) request: TaskController,
    pub(super) picker: TaskController,
}

#[derive(Clone)]
struct DocumentSymbolCache {
    tree: Vec<ThinDocumentSymbol>,
    offset_encoding: OffsetEncoding,
}

#[derive(Debug, Clone)]
struct ThinDocumentSymbol {
    /// Shared with active crumbs so cursor movement never reallocates symbol names.
    name: Arc<str>,
    kind: lsp::SymbolKind,
    range: lsp::Range,
    selection_start: lsp::Position,
    children: Option<Box<[Self]>>,
}

impl From<DocumentSymbol> for ThinDocumentSymbol {
    #[inline]
    fn from(symbol: DocumentSymbol) -> Self {
        Self {
            name: symbol.name.into(),
            kind: symbol.kind,
            range: symbol.range,
            selection_start: symbol.selection_range.start,
            children: symbol
                .children
                .map(|children| children.into_iter().map(Self::from).collect()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Crumb {
    pub name: Arc<str>,
    pub kind: lsp::SymbolKind,
    target: Target,
}

#[derive(Debug, Clone)]
enum Target {
    Syntax(usize),
    Server(lsp::Position, OffsetEncoding),
}

impl Crumb {
    /// Resolve a declaration only when a user follows this breadcrumb.
    pub fn position(&self, text: &editor_core::Rope) -> Option<usize> {
        match self.target {
            Target::Syntax(start) => Some(start),
            Target::Server(position, encoding) => {
                lsp_client::util::lsp_pos_to_pos(text, position, encoding)
            }
        }
    }
}

impl Document {
    /// Cancel symbol requests and invalidate every derived breadcrumb.
    pub(crate) fn invalidate_document_symbols(&mut self) {
        self.document_symbols.request.cancel();
        self.document_symbols.picker.cancel();
        self.clear_document_symbols();
    }

    #[cold]
    pub fn set_document_symbols(
        &mut self,
        symbols: Vec<DocumentSymbol>,
        offset_encoding: OffsetEncoding,
    ) {
        if !self.breadcrumb_symbols_enabled() {
            self.clear_document_symbols();
            return;
        }

        self.document_symbols.cache = Some(DocumentSymbolCache {
            tree: symbols.into_iter().map(ThinDocumentSymbol::from).collect(),
            offset_encoding,
        });

        self.refresh_breadcrumbs();
    }

    pub(super) fn use_syntax_breadcrumbs(&mut self) {
        self.clear_document_symbols();
        self.refresh_syntax_breadcrumbs();
    }

    pub(crate) fn refresh_syntax_breadcrumbs(&mut self) {
        if self.document_symbols.cache.is_none()
            && self.syntax().is_some()
            && self.breadcrumb_symbols_enabled()
        {
            self.refresh_breadcrumbs();
        }
    }

    fn refresh_breadcrumbs(&mut self) {
        let view_ids: Vec<_> = self.view_ids().collect();
        for view_id in view_ids {
            self.update_breadcrumbs_for_view(view_id);
        }
    }

    /// Clear the symbol tree and breadcrumbs without canceling a replacement request.
    #[inline]
    pub fn clear_document_symbols(&mut self) {
        self.document_symbols.cache = None;
        for state in self.view_states.values_mut() {
            state.breadcrumbs = None;
        }
    }

    #[inline]
    pub fn breadcrumbs(&self, view_id: ViewId) -> Option<&[Crumb]> {
        self.view_states.get(&view_id)?.breadcrumbs.as_deref()
    }

    // For all non-hotpaths, we use this function to prevent code bloat.
    #[inline(never)]
    pub fn update_breadcrumbs_for_view(&mut self, view_id: ViewId) {
        self.update_breadcrumbs_for_view_inlined(view_id);
    }

    // We want to make sure this is inlined in the hotpath (cursor position change).
    #[inline(always)]
    pub fn update_breadcrumbs_for_view_inlined(&mut self, view_id: ViewId) {
        if !self.breadcrumb_symbols_enabled() {
            if let Some(state) = self.view_states.get_mut(&view_id) {
                state.breadcrumbs = None;
            }
            return;
        }

        #[inline(always)]
        const fn in_range(pos: lsp::Position, range: lsp::Range) -> bool {
            // PERF:
            // Line-based filtering is the most effective early exit indicator,
            // so do first, before other evaluations; this should be friendly to
            // the CPU branch predictor.
            if pos.line < range.start.line || pos.line > range.end.line {
                return false;
            }

            // Check if the cursor position is "in" the symbols "depth".
            //
            // In the context of breadcrumbs, this would be the difference between
            // if the cursor is in an impl block or in an impl block and in a
            // function of the impl block (`|` is the cursor):
            //
            // ```rust
            // impl Foo {
            //     f|n bar() {} // In `bar`: impl Foo > bar
            //
            //   | fn baz() {} // Not in `baz`: impl Foo
            //
            //     fn quux() {} | // Not in `quux`: impl Foo
            // }
            // ```
            if pos.line == range.start.line && pos.character < range.start.character {
                return false;
            }
            if pos.line == range.end.line && pos.character >= range.end.character {
                return false;
            }

            true
        }

        let Some(symbols) = self.document_symbols.cache.as_ref() else {
            self.update_syntax_breadcrumbs(view_id);
            return;
        };

        let position = self.position(view_id, symbols.offset_encoding);

        let breadcrumb = {
            let breadcrumb = self
                .view_states
                .get_mut(&view_id)
                .expect("breadcrumb view has a selection")
                .breadcrumbs
                .get_or_insert_default();
            breadcrumb.clear();
            breadcrumb
        };

        let mut current = symbols.tree.as_slice();

        while let Some(symbol) = current
            .iter()
            .find(|&symbol| in_range(position, symbol.range))
        {
            breadcrumb.push(Crumb {
                name: symbol.name.clone(),
                kind: symbol.kind,
                target: Target::Server(symbol.selection_start, symbols.offset_encoding),
            });
            match symbol.children.as_deref() {
                Some(children) => current = children,
                _ => break,
            }
        }
    }

    fn update_syntax_breadcrumbs(&mut self, view_id: ViewId) {
        let Some(selection) = self.try_selection(view_id) else {
            return;
        };
        let text = self.text().slice(..);
        let cursor = selection.primary().cursor(text);
        let crumbs = self.syntax().map(|syntax| {
            tags::enclosing_tags(syntax, self.syntax_loader(), text, cursor)
                .map(|tag| Crumb {
                    name: tag.name.into(),
                    kind: symbol_kind(tag.kind),
                    target: Target::Syntax(tag.start),
                })
                .collect()
        });
        self.view_states.get_mut(&view_id).unwrap().breadcrumbs = crumbs;
    }
}

pub(super) fn symbol_kind(kind: TagKind) -> lsp::SymbolKind {
    use lsp::SymbolKind as Kind;
    match kind {
        TagKind::Class => Kind::CLASS,
        TagKind::Constant => Kind::CONSTANT,
        TagKind::Enum => Kind::ENUM,
        TagKind::Field => Kind::FIELD,
        TagKind::Function | TagKind::Macro => Kind::FUNCTION,
        TagKind::Interface => Kind::INTERFACE,
        TagKind::Module => Kind::MODULE,
        TagKind::Section => Kind::STRING,
        TagKind::Struct | TagKind::Type => Kind::STRUCT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arc_swap::ArcSwap;
    use editor_config::Config;
    use editor_core::{Rope, Selection};
    use language::syntax;
    use std::path::Path;
    use stdx::rope::RopeExt;

    #[allow(deprecated)]
    fn document_symbol(
        name: &str,
        kind: lsp::SymbolKind,
        range: lsp::Range,
        children: Option<Vec<DocumentSymbol>>,
    ) -> DocumentSymbol {
        DocumentSymbol {
            name: name.to_owned(),
            detail: None,
            kind,
            tags: None,
            deprecated: None,
            range,
            selection_range: range,
            children,
        }
    }

    #[tokio::test]
    async fn document_symbols_refresh_breadcrumbs_without_reallocating_names() {
        let text = Rope::from("impl A {\n fn b() {}\n}\n");
        let mut config = Config::default();
        config.breadcrumb.enable = true;
        let mut doc = Document::from(
            text,
            None,
            Arc::new(ArcSwap::new(Arc::new(config))),
            Arc::new(syntax::Loader::default()),
        );
        doc.set_path(Some(Path::new("test.rs")));
        let mut views = slotmap::SlotMap::<ViewId, ()>::with_key();
        let view = views.insert(());
        let other_view = views.insert(());
        doc.set_selection(other_view, Selection::point(0));
        let cursor = doc.text().line_to_char_idx(1) + 5;
        doc.set_selection(view, Selection::single(cursor, cursor));

        let mut child = document_symbol(
            "b",
            lsp::SymbolKind::FUNCTION,
            lsp::Range::new(lsp::Position::new(1, 1), lsp::Position::new(1, 10)),
            None,
        );
        child.selection_range.start = lsp::Position::new(1, 4);
        let parent = document_symbol(
            "A",
            lsp::SymbolKind::OBJECT,
            lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(2, 1)),
            Some(vec![child]),
        );
        doc.set_document_symbols(vec![parent], OffsetEncoding::Utf8);

        let breadcrumb = doc.breadcrumbs(view).unwrap();
        assert_eq!(
            breadcrumb
                .iter()
                .map(|crumb| crumb.name.as_ref())
                .collect::<Vec<_>>(),
            ["A", "b"]
        );
        assert_eq!(
            breadcrumb[1].position(doc.text()),
            Some(doc.text().line_to_char_idx(1) + 4)
        );
        let cached_parent_name = &doc.document_symbols.cache.as_ref().unwrap().tree[0].name;
        assert!(Arc::ptr_eq(cached_parent_name, &breadcrumb[0].name));

        let child_end = doc.text().line_to_char_idx(1) + 10;
        doc.set_selection(view, Selection::single(child_end, child_end));
        doc.update_breadcrumbs_for_view_inlined(view);
        assert_eq!(
            doc.breadcrumbs(view)
                .unwrap()
                .iter()
                .map(|crumb| crumb.name.as_ref())
                .collect::<Vec<_>>(),
            ["A"]
        );

        doc.set_selection(view, Selection::single(1, 1));
        doc.update_breadcrumbs_for_view_inlined(view);
        assert_eq!(
            doc.breadcrumbs(view)
                .unwrap()
                .iter()
                .map(|crumb| crumb.name.as_ref())
                .collect::<Vec<_>>(),
            ["A"]
        );

        let request = doc.document_symbols.request.restart();
        doc.remove_view(view);
        assert!(doc.breadcrumbs(view).is_none());
        assert!(doc.document_symbols.cache.is_some());
        assert!(!request.is_canceled());
        assert_eq!(doc.breadcrumbs(other_view).unwrap()[0].name.as_ref(), "A");
        doc.set_selection(other_view, Selection::point(doc.text().len_chars()));
        doc.update_breadcrumbs_for_view(other_view);
        assert!(doc.breadcrumbs(other_view).unwrap().is_empty());

        doc.invalidate_document_symbols();
        assert!(doc.breadcrumbs(other_view).is_none());
        assert!(doc.document_symbols.cache.is_none());
        assert!(request.is_canceled());
    }
    #[tokio::test]
    async fn requests_outlive_views_and_cache_clears_but_not_the_document() {
        crate::document::check_document_request_lifetime(
            |doc| &mut doc.document_symbols.request,
            |doc| doc.clear_document_symbols(),
        );
    }
}
