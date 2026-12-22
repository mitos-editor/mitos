//! One callback per language feature. Mitos chooses when to request it.
use crate::__private::bindings::{
    exports::mitos::plugin::callbacks, mitos::plugin::registry::ProviderKind,
};
use crate::{Plugin, Position, Range, Result};
use callbacks::Contribution;
pub use callbacks::{DocumentLink, InlayHint, Symbol, TextObject};

/// A read-only snapshot of the document being queried.
#[non_exhaustive]
pub struct ProviderContext;

impl Symbol {
    pub fn new(span: impl Into<Range>, name: impl Into<String>) -> Self {
        Self {
            span: span.into(),
            name: name.into(),
        }
    }
}
impl DocumentLink {
    pub fn new(span: impl Into<Range>, url: impl Into<String>) -> Self {
        Self {
            span: span.into(),
            url: url.into(),
        }
    }
}
impl InlayHint {
    pub fn new(offset: u32, text: impl Into<String>) -> Self {
        Self {
            offset,
            text: text.into(),
        }
    }
}
impl TextObject {
    pub fn new(inner: impl Into<Range>, outer: impl Into<Range>) -> Self {
        Self {
            inner: inner.into(),
            outer: outer.into(),
        }
    }
}

pub(crate) struct Provider {
    pub language: String,
    pub kind: ProviderKind,
    callback: Box<dyn FnMut(Option<Position>) -> Result<Contribution>>,
}

impl Plugin {
    fn provider(
        &mut self,
        language: &str,
        kind: ProviderKind,
        callback: impl FnMut(Option<Position>) -> Result<Contribution> + 'static,
    ) {
        self.providers.push(Provider {
            language: language.into(),
            kind,
            callback: Box::new(callback),
        });
    }
    pub(crate) fn provide(&mut self, slot: u32, at: Option<Position>) -> Result<Contribution> {
        let p = self
            .providers
            .get_mut(slot as usize)
            .ok_or("unknown provider")?;
        (p.callback)(at)
    }
    /// Format the supplied text for explicit formatting and format on save.
    pub fn formatter(
        &mut self,
        language: &str,
        mut format: impl FnMut(&str) -> Result<String> + 'static,
    ) {
        self.provider(language, ProviderKind::Formatter, move |_| {
            format(&ProviderContext.buffer_text()?).map(Contribution::Formatted)
        })
    }
    /// Return plain text for the position under the cursor.
    pub fn hover(
        &mut self,
        language: &str,
        mut f: impl FnMut(&ProviderContext, Position) -> Result<Option<String>> + 'static,
    ) {
        self.provider(language, ProviderKind::Hover, move |pos| {
            f(&ProviderContext, pos.ok_or("missing hover position")?).map(Contribution::Hover)
        })
    }
    /// Suggest words at the requested position.
    pub fn completion(
        &mut self,
        language: &str,
        mut f: impl FnMut(&ProviderContext, Position) -> Result<Vec<String>> + 'static,
    ) {
        self.provider(language, ProviderKind::Completion, move |pos| {
            f(&ProviderContext, pos.ok_or("missing completion position")?).map(Contribution::Words)
        })
    }
    pub fn document_symbols(
        &mut self,
        language: &str,
        mut f: impl FnMut(&ProviderContext) -> Result<Vec<Symbol>> + 'static,
    ) {
        self.provider(language, ProviderKind::Symbols, move |_| {
            f(&ProviderContext).map(Contribution::Symbols)
        })
    }
    pub fn document_links(
        &mut self,
        language: &str,
        mut f: impl FnMut(&ProviderContext) -> Result<Vec<DocumentLink>> + 'static,
    ) {
        self.provider(language, ProviderKind::Links, move |_| {
            f(&ProviderContext).map(Contribution::Links)
        })
    }
    pub fn inlay_hints(
        &mut self,
        language: &str,
        mut f: impl FnMut(&ProviderContext) -> Result<Vec<InlayHint>> + 'static,
    ) {
        self.provider(language, ProviderKind::InlayHints, move |_| {
            f(&ProviderContext).map(Contribution::Hints)
        })
    }
    /// Register the inner and outer ranges selected by this key.
    pub fn text_object(
        &mut self,
        language: &str,
        key: char,
        mut f: impl FnMut(&ProviderContext) -> Result<Vec<TextObject>> + 'static,
    ) {
        self.provider(language, ProviderKind::TextObjects, move |_| {
            Ok(Contribution::Objects((key, f(&ProviderContext)?)))
        })
    }
}
