//! One callback per language feature. Mitos chooses when to request it.
use crate::__private::bindings::{
    exports::mitos::plugin::callbacks, mitos::plugin::registry::ProviderKind,
};
use crate::{Plugin, Position, Range, Result};
use callbacks::Contribution;
pub use callbacks::{CodeAction, CodeLens, CompletionItem, DocumentLink, Highlight, TextObject};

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

impl Highlight {
    /// Apply a theme scope to a nonempty character range.
    pub fn new(span: impl Into<Range>, scope: impl Into<String>) -> Self {
        Self {
            span: span.into(),
            scope: scope.into(),
        }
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

/// Language features registered during setup with [Plugin::language].
pub struct Language<'a> {
    name: &'a str,
    providers: &'a mut Vec<Provider>,
}

impl Plugin {
    /// Register one or more features for the same editor language.
    ///
    /// ```
    /// use mitos_plugin::Plugin;
    ///
    /// fn setup(editor: &mut Plugin) {
    ///     let mut markdown = editor.language("markdown");
    ///     markdown.hover(|ctx, at| {
    ///         let line = ctx.document().line(at.line)?;
    ///         Ok(line.strip_prefix("# ").map(str::to_owned))
    ///     });
    ///     markdown.formatter(|_ctx, text| Ok(text.replace('\t', "    ")));
    /// }
    /// ```
    pub fn language<'a>(&'a mut self, name: &'a str) -> Language<'a> {
        Language {
            name,
            providers: &mut self.providers,
        }
    }

    pub(crate) fn provide(&mut self, slot: u32, at: Option<Position>) -> Result<Contribution> {
        let provider = self
            .providers
            .get_mut(slot as usize)
            .ok_or("unknown provider")?;
        (provider.callback)(at)
    }
}

impl Language<'_> {
    fn provider(
        &mut self,
        kind: ProviderKind,
        callback: impl FnMut(Option<Position>) -> Result<Contribution> + 'static,
    ) {
        self.providers.push(Provider {
            language: self.name.into(),
            kind,
            callback: Box::new(callback),
        });
    }

    /// Add entries to the native symbol picker for this document.
    pub fn symbols(
        &mut self,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<crate::SyntaxTag>> + 'static,
    ) {
        self.provider(ProviderKind::Symbols, move |_| {
            provide(&ProviderContext).map(Contribution::Symbols)
        })
    }

    /// Return scoped highlights for this document. The editor refreshes them after edits.
    ///
    /// Use a decoration layer for virtual text, gutter markers and replacements.
    ///
    /// ```compile_fail
    /// use mitos_plugin::{Decoration, Plugin};
    /// fn setup(editor: &mut Plugin) {
    ///     editor.language("markdown").highlights(|_| {
    ///         Ok(vec![Decoration::virtual_text(0, "title", "comment")])
    ///     });
    /// }
    /// ```
    pub fn highlights(
        &mut self,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<Highlight>> + 'static,
    ) {
        self.provider(ProviderKind::Highlights, move |_| {
            provide(&ProviderContext).map(Contribution::Highlights)
        })
    }

    /// Return actions to show in the code action menu at matching ranges.
    pub fn code_actions(
        &mut self,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<CodeAction>> + 'static,
    ) {
        self.provider(ProviderKind::CodeActions, move |_| {
            provide(&ProviderContext).map(Contribution::CodeActions)
        })
    }

    /// Format the supplied text for explicit formatting and format on save.
    pub fn formatter(
        &mut self,
        mut format: impl FnMut(&ProviderContext, &str) -> Result<String> + 'static,
    ) {
        self.provider(ProviderKind::Formatter, move |_| {
            format(&ProviderContext, &ProviderContext.document().contents()?)
                .map(Contribution::Formatted)
        })
    }

    /// Return plain text for the position under the cursor.
    pub fn hover(
        &mut self,
        mut provide: impl FnMut(&ProviderContext, Position) -> Result<Option<String>> + 'static,
    ) {
        self.provider(ProviderKind::Hover, move |pos| {
            provide(&ProviderContext, pos.ok_or("missing hover position")?).map(Contribution::Hover)
        })
    }

    /// Offer suggestions in the regular completion menu for this language.
    pub fn completions(
        &mut self,
        mut provide: impl FnMut(&ProviderContext, Position) -> Result<Vec<CompletionItem>> + 'static,
    ) {
        self.provider(ProviderKind::Completions, move |pos| {
            provide(&ProviderContext, pos.ok_or("missing completion position")?)
                .map(Contribution::Completions)
        })
    }

    /// Return web links for ranges in the current document.
    pub fn document_links(
        &mut self,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<DocumentLink>> + 'static,
    ) {
        self.provider(ProviderKind::Links, move |_| {
            provide(&ProviderContext).map(Contribution::Links)
        })
    }

    /// Add actions to the native code lens menu. Each command must accept zero arguments.
    pub fn code_lenses(
        &mut self,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<CodeLens>> + 'static,
    ) {
        self.provider(ProviderKind::CodeLenses, move |_| {
            provide(&ProviderContext).map(Contribution::Lenses)
        })
    }

    /// Register the inner and outer ranges selected by this key.
    pub fn text_object(
        &mut self,
        key: char,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<TextObject>> + 'static,
    ) {
        self.provider(ProviderKind::TextObjects, move |_| {
            Ok(Contribution::Objects((key, provide(&ProviderContext)?)))
        })
    }
}
