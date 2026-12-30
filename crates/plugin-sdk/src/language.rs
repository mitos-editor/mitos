//! One callback per language feature. Mitos chooses when to request it.
pub use crate::__private::bindings::mitos::plugin::editor::CodeAction;
use crate::__private::bindings::{
    exports::mitos::plugin::callbacks, mitos::plugin::registry::ProviderKind,
};
use crate::{Plugin, Position, Range, Result};
use callbacks::Contribution;
pub use callbacks::{CodeLens, CompletionItem, DocumentLink, TextObject};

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

/// New document providers use private callbacks so adding one does not change
/// the return type of the original WIT provider function.
pub(crate) struct Query {
    language: String,
    handler: crate::Response,
    register: fn(u32, &str, u32),
}

impl Query {
    pub fn register(&self, slot: u32) {
        (self.register)(slot, &self.language, self.handler.0);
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
    fn query(
        &mut self,
        language: &str,
        register: fn(u32, &str, u32),
        mut provide: impl FnMut(&ProviderContext) -> Result + 'static,
    ) {
        let handler = self.response(move |_, _| provide(&ProviderContext));
        self.queries.push(Query {
            language: language.into(),
            handler,
            register,
        });
    }

    /// Add entries to the native symbol picker for this document.
    pub fn symbols(
        &mut self,
        language: &str,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<crate::SyntaxTag>> + 'static,
    ) {
        use crate::__private::bindings::mitos::plugin::{registry, syntax};
        self.query(language, registry::register_symbols, move |ctx| {
            syntax::publish_symbols(&provide(ctx)?)
        });
    }

    /// Return scoped highlights for this document. The editor refreshes them after edits.
    pub fn highlights(
        &mut self,
        language: &str,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<crate::Decoration>> + 'static,
    ) {
        use crate::__private::bindings::mitos::plugin::{editor, registry};
        self.query(language, registry::register_highlights, move |ctx| {
            editor::publish_highlights(&provide(ctx)?)
        });
    }

    /// Return actions to show in the code action menu at matching ranges.
    pub fn code_actions(
        &mut self,
        language: &str,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<CodeAction>> + 'static,
    ) {
        use crate::__private::bindings::mitos::plugin::{editor, registry};
        self.query(language, registry::register_code_actions, move |ctx| {
            editor::publish_code_actions(&provide(ctx)?)
        });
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
