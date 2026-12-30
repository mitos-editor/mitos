//! One callback per language feature. Mitos chooses when to request it.
use crate::__private::bindings::{
    exports::mitos::plugin::callbacks, mitos::plugin::registry::ProviderKind,
};
use crate::{Plugin, Position, Range, Result};
pub use callbacks::{CodeAction, CodeLens, CompletionItem, DebugTarget, DocumentLink, TextObject};
use callbacks::{Contribution, ProviderRequest};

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

/// A read-only document snapshot with access to trusted workspace tools.
#[non_exhaustive]
pub struct DebugContext;

impl DebugTarget {
    /// Use a stable ID that can be resolved without retaining plugin state.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

type Callback = dyn FnMut(ProviderRequest) -> Result<Contribution>;

pub(crate) struct Provider {
    pub language: String,
    pub kind: ProviderKind,
    callback: Box<Callback>,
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

    pub(crate) fn provide(&mut self, slot: u32, request: ProviderRequest) -> Result<Contribution> {
        let provider = self
            .providers
            .get_mut(slot as usize)
            .ok_or("unknown provider")?;
        (provider.callback)(request)
    }
}

impl Language<'_> {
    /// List launch targets on demand and resolve only the selected ID into a
    /// JSON object of launch arguments. Mitos owns the adapter and session.
    pub fn debug_targets(
        &mut self,
        mut discover: impl FnMut(&DebugContext, Position) -> Result<Vec<DebugTarget>> + 'static,
        mut resolve: impl FnMut(&DebugContext, Position, &str) -> Result<serde_json::Value> + 'static,
    ) {
        self.provider(ProviderKind::DebugTargets, move |request| match request {
            ProviderRequest::DebugTargets(at) => {
                discover(&DebugContext, at).map(Contribution::Targets)
            }
            ProviderRequest::DebugLaunch(target) => resolve(&DebugContext, target.at, &target.id)
                .map(|args| Contribution::Launch(args.to_string())),
            _ => Err("expected a debug request".into()),
        });
    }

    fn provider(
        &mut self,
        kind: ProviderKind,
        callback: impl FnMut(ProviderRequest) -> Result<Contribution> + 'static,
    ) {
        self.providers.push(Provider {
            language: self.name.into(),
            kind,
            callback: Box::new(callback),
        });
    }

    fn document_provider(
        &mut self,
        kind: ProviderKind,
        mut provide: impl FnMut() -> Result<Contribution> + 'static,
    ) {
        self.provider(kind, move |request| match request {
            ProviderRequest::Document => provide(),
            _ => Err("expected a document request".into()),
        });
    }

    fn cursor_provider(
        &mut self,
        kind: ProviderKind,
        mut provide: impl FnMut(Position) -> Result<Contribution> + 'static,
    ) {
        self.provider(kind, move |request| match request {
            ProviderRequest::At(at) => provide(at),
            _ => Err("expected a cursor position".into()),
        });
    }

    /// Add entries to the native symbol picker for this document.
    pub fn symbols(
        &mut self,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<crate::SyntaxTag>> + 'static,
    ) {
        self.document_provider(ProviderKind::Symbols, move || {
            provide(&ProviderContext).map(Contribution::Symbols)
        })
    }

    /// Return scoped highlights for this document. The editor refreshes them after edits.
    pub fn highlights(
        &mut self,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<crate::Decoration>> + 'static,
    ) {
        self.document_provider(ProviderKind::Highlights, move || {
            provide(&ProviderContext).map(Contribution::Highlights)
        })
    }

    /// Return actions to show in the code action menu at matching ranges.
    pub fn code_actions(
        &mut self,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<CodeAction>> + 'static,
    ) {
        self.document_provider(ProviderKind::CodeActions, move || {
            provide(&ProviderContext).map(Contribution::CodeActions)
        })
    }

    /// Format the supplied text for explicit formatting and format on save.
    pub fn formatter(
        &mut self,
        mut format: impl FnMut(&ProviderContext, &str) -> Result<String> + 'static,
    ) {
        self.document_provider(ProviderKind::Formatter, move || {
            format(&ProviderContext, &ProviderContext.document().contents()?)
                .map(Contribution::Formatted)
        })
    }

    /// Return plain text for the position under the cursor.
    pub fn hover(
        &mut self,
        mut provide: impl FnMut(&ProviderContext, Position) -> Result<Option<String>> + 'static,
    ) {
        self.cursor_provider(ProviderKind::Hover, move |pos| {
            provide(&ProviderContext, pos).map(Contribution::Hover)
        })
    }

    /// Offer suggestions in the regular completion menu for this language.
    pub fn completions(
        &mut self,
        mut provide: impl FnMut(&ProviderContext, Position) -> Result<Vec<CompletionItem>> + 'static,
    ) {
        self.cursor_provider(ProviderKind::Completions, move |pos| {
            provide(&ProviderContext, pos).map(Contribution::Completions)
        })
    }

    /// Return web links for ranges in the current document.
    pub fn document_links(
        &mut self,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<DocumentLink>> + 'static,
    ) {
        self.document_provider(ProviderKind::Links, move || {
            provide(&ProviderContext).map(Contribution::Links)
        })
    }

    /// Add actions to the native code lens menu. Each command must accept zero arguments.
    pub fn code_lenses(
        &mut self,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<CodeLens>> + 'static,
    ) {
        self.document_provider(ProviderKind::CodeLenses, move || {
            provide(&ProviderContext).map(Contribution::Lenses)
        })
    }

    /// Register the inner and outer ranges selected by this key.
    pub fn text_object(
        &mut self,
        key: char,
        mut provide: impl FnMut(&ProviderContext) -> Result<Vec<TextObject>> + 'static,
    ) {
        self.document_provider(ProviderKind::TextObjects, move || {
            Ok(Contribution::Objects((key, provide(&ProviderContext)?)))
        })
    }
}
