//! One callback per language feature. Mitos chooses when to request it.
use crate::__private::bindings::{
    exports::mitos::plugin::callbacks, mitos::plugin::registry::ProviderKind,
};
use crate::{Plugin, Position, Range, Result};
use callbacks::Contribution;
pub use callbacks::{CodeAction, CodeLens, CompletionItem, DocumentLink, TextObject};

/// A read-only snapshot of the document being queried.
#[non_exhaustive]
pub struct ProviderContext;

impl CompletionItem {
    /// Suggest a word. By default the editor inserts the label.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            insert_text: None,
            kind: None,
            documentation: None,
        }
    }

    pub fn insert_text(mut self, text: impl Into<String>) -> Self {
        self.insert_text = Some(text.into());
        self
    }

    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    pub fn documentation(mut self, markdown: impl Into<String>) -> Self {
        self.documentation = Some(markdown.into());
        self
    }
}

impl CodeAction {
    /// Offer a command from this plugin at a nonempty character range.
    pub fn new(span: impl Into<Range>, title: &str, command: &str) -> Self {
        Self {
            span: span.into(),
            title: title.into(),
            command: command.into(),
        }
    }
}

impl CodeLens {
    /// Run a command from this plugin when the user chooses the label.
    pub fn new(offset: u32, title: &str, command: &str) -> Self {
        Self {
            offset,
            title: title.into(),
            command: command.into(),
        }
    }
}

impl ProviderContext {
    /// Inspect named nodes without changing the document.
    pub fn syntax(&self) -> crate::Syntax<'_, Self> {
        crate::Syntax { _context: self }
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

impl TextObject {
    pub fn new(inner: impl Into<Range>, outer: impl Into<Range>) -> Self {
        Self {
            inner: inner.into(),
            outer: outer.into(),
        }
    }
}

impl crate::SyntaxTag {
    pub fn new(kind: &str, name: impl Into<String>, range: impl Into<Range>) -> Self {
        Self {
            kind: kind.into(),
            name: name.into(),
            range: range.into(),
        }
    }
}

pub(crate) struct Provider {
    pub language: String,
    pub kind: ProviderKind,
    callback: Box<dyn FnMut(Option<Position>) -> Result<Contribution>>,
}

impl Plugin {
    /// Add entries to the native symbol picker for this document.
    pub fn symbols(
        &mut self,
        language: &str,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<crate::SyntaxTag>> + 'static,
    ) {
        self.provider(language, ProviderKind::Symbols, move |_| {
            provide(&ProviderContext).map(Contribution::Symbols)
        })
    }

    /// Return scoped highlights for this document. The editor refreshes them after edits.
    pub fn highlights(
        &mut self,
        language: &str,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<crate::Decoration>> + 'static,
    ) {
        self.provider(language, ProviderKind::Highlights, move |_| {
            provide(&ProviderContext).map(Contribution::Highlights)
        })
    }

    /// Return actions to show in the code action menu at matching ranges.
    pub fn code_actions(
        &mut self,
        language: &str,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<CodeAction>> + 'static,
    ) {
        self.provider(language, ProviderKind::CodeActions, move |_| {
            provide(&ProviderContext).map(Contribution::CodeActions)
        })
    }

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
        let provider = self
            .providers
            .get_mut(slot as usize)
            .ok_or("unknown provider")?;
        (provider.callback)(at)
    }

    /// Format the supplied text for explicit formatting and format on save.
    pub fn formatter(
        &mut self,
        language: &str,
        mut format: impl FnMut(&str) -> Result<String> + 'static,
    ) {
        self.provider(language, ProviderKind::Formatter, move |_| {
            format(&ProviderContext.document().contents()?).map(Contribution::Formatted)
        })
    }

    /// Return plain text for the position under the cursor.
    pub fn hover(
        &mut self,
        language: &str,
        mut provide: impl FnMut(&ProviderContext, Position) -> Result<Option<String>> + 'static,
    ) {
        self.provider(language, ProviderKind::Hover, move |pos| {
            provide(&ProviderContext, pos.ok_or("missing hover position")?).map(Contribution::Hover)
        })
    }

    /// Offer suggestions in the regular completion menu for this language.
    pub fn completions(
        &mut self,
        language: &str,
        mut provide: impl FnMut(&ProviderContext, Position) -> Result<Vec<CompletionItem>> + 'static,
    ) {
        self.provider(language, ProviderKind::Completions, move |pos| {
            provide(&ProviderContext, pos.ok_or("missing completion position")?)
                .map(Contribution::Completions)
        })
    }

    /// Return web links for ranges in the current document.
    pub fn document_links(
        &mut self,
        language: &str,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<DocumentLink>> + 'static,
    ) {
        self.provider(language, ProviderKind::Links, move |_| {
            provide(&ProviderContext).map(Contribution::Links)
        })
    }

    /// Add actions to the native code lens menu. Each command must accept zero arguments.
    pub fn code_lenses(
        &mut self,
        language: &str,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<CodeLens>> + 'static,
    ) {
        self.provider(language, ProviderKind::CodeLenses, move |_| {
            provide(&ProviderContext).map(Contribution::Lenses)
        })
    }

    /// Register the inner and outer ranges selected by this key.
    pub fn text_object(
        &mut self,
        language: &str,
        key: char,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<TextObject>> + 'static,
    ) {
        self.provider(language, ProviderKind::TextObjects, move |_| {
            Ok(Contribution::Objects((key, provide(&ProviderContext)?)))
        })
    }
}
