//! Typed language requests use the same per-package and editor worker budgets as commands.
use super::{
    context::Execution,
    runtime::{editor_bindings as api, Contribution},
    ExecutionContext, Package, Plugins, Runner, MAX_TEXT_BYTES,
};
use crate::runtime::catalog_bindings::ProviderKind as RegisteredKind;

use anyhow::{ensure, Result};
use std::sync::Arc;

/// Keep the released WIT enum intact when adding private document queries.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProviderKind {
    Formatter,
    Hover,
    Completions,
    Links,
    TextObjects,
    CodeLenses,
    Symbols(u32),
    CodeActions(u32),
    Highlights(u32),
}

impl From<RegisteredKind> for ProviderKind {
    fn from(kind: RegisteredKind) -> Self {
        match kind {
            RegisteredKind::Formatter => Self::Formatter,
            RegisteredKind::Hover => Self::Hover,
            RegisteredKind::Completions => Self::Completions,
            RegisteredKind::Links => Self::Links,
            RegisteredKind::TextObjects => Self::TextObjects,
            RegisteredKind::CodeLenses => Self::CodeLenses,
        }
    }
}

impl ProviderKind {
    pub(super) fn query_handler(self) -> Option<u32> {
        match self {
            Self::Highlights(id) | Self::CodeActions(id) | Self::Symbols(id) => Some(id),
            _ => None,
        }
    }

    pub(super) fn accepts(self, features: &DocumentFeatures) -> bool {
        matches!(
            (self, features),
            (Self::Symbols(_), DocumentFeatures::Symbols(_))
                | (Self::CodeActions(_), DocumentFeatures::CodeActions(_))
                | (Self::Highlights(_), DocumentFeatures::Highlights(_))
        )
    }
}

pub struct Provider {
    pub(crate) slot: u32,
    pub language: String,
    pub kind: ProviderKind,
}

impl std::fmt::Display for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let feature = match self.kind {
            ProviderKind::Formatter => "Formatter",
            ProviderKind::Hover => "Hover",
            ProviderKind::Completions => "Completions",
            ProviderKind::Links => "Document links",
            ProviderKind::TextObjects => "Text objects",
            ProviderKind::CodeLenses => "Code lenses",
            ProviderKind::Symbols(_) => "Document symbols",
            ProviderKind::CodeActions(_) => "Code actions",
            ProviderKind::Highlights(_) => "Highlights",
        };
        write!(f, "{feature} ({})", self.language)
    }
}

/// Only document-wide features go into the editor's revision cache.
pub enum DocumentFeatures {
    CodeActions(Vec<api::CodeAction>),
    Highlights(Vec<crate::Decoration>),
    Symbols(Vec<crate::SyntaxTag>),
    Lenses(Vec<crate::CodeLens>),
    Links(Vec<(api::Range, stdx::Url)>),
    TextObjects(char, Vec<(api::Range, api::Range)>),
}

pub enum ProviderOutput {
    Formatted(String),
    Hover(Option<String>),
    Completions(Vec<crate::CompletionItem>),
    Document(DocumentFeatures),
}

pub struct ProviderRequest {
    package: Arc<Package>,
    commands: crate::Commands,
    runner: Arc<Runner>,
    pub provider: std::sync::Weak<Provider>,
    pub name: String,
    context: ExecutionContext,
    offset: Option<u32>,
}

impl Plugins {
    pub fn providers(&self) -> &std::collections::BTreeMap<String, Arc<Provider>> {
        &self.providers
    }

    pub fn request_provider(
        &self,
        name: &str,
        context: ExecutionContext,
        offset: Option<u32>,
    ) -> Option<ProviderRequest> {
        let package = self.packages.get(name.split_once('.')?.0)?.clone();
        let provider = Arc::downgrade(self.providers.get(name)?);
        Some(ProviderRequest {
            provider,
            package,
            commands: self.commands.clone(),
            name: name.into(),
            runner: self.runner.clone(),
            context,
            offset,
        })
    }
}

impl ProviderRequest {
    pub async fn run(self) -> Result<ProviderOutput> {
        let permit = self.package.available.clone().acquire_owned().await?;
        let worker = self.runner.available.clone().acquire_owned().await?;
        let owner = self.provider.clone();
        let result = tokio::task::spawn_blocking(move || {
            let Some(provider) = self.provider.upgrade() else {
                anyhow::bail!("plugin was reloaded")
            };
            let _slots = (permit, worker);
            let mut output = self
                .package
                .call(|rt| rt.provide(&provider, self.offset, self.context))?;
            let qualify = |name: &mut String| -> Result<()> {
                *name = format!("{}.{}", self.package.id, name);
                ensure!(
                    self.commands
                        .get(name)
                        .is_some_and(|command| command.required.is_empty()),
                    "expected a registered command without required arguments: {name}"
                );
                Ok(())
            };
            match &mut output {
                ProviderOutput::Document(DocumentFeatures::Lenses(lenses)) => {
                    for lens in lenses {
                        qualify(&mut lens.command)?;
                    }
                }
                ProviderOutput::Document(DocumentFeatures::CodeActions(actions)) => {
                    for action in actions {
                        qualify(&mut action.command)?;
                    }
                }
                _ => {}
            }
            Ok::<_, anyhow::Error>(output)
        })
        .await??;
        ensure!(owner.upgrade().is_some(), "plugin was reloaded");
        Ok(result)
    }
}

impl Execution {
    pub(super) fn code_actions(&mut self, items: Vec<api::CodeAction>) -> Result<()> {
        ensure!(items.len() <= 512, "too many plugin code actions");
        let text = self.document_text()?;
        for action in &items {
            ensure!(
                valid_range(text, &action.span) && valid_command(&action.title, &action.command),
                "invalid plugin code action"
            );
        }
        self.publish_query(DocumentFeatures::CodeActions(items))
    }

    pub(super) fn symbols(&mut self, items: Vec<crate::SyntaxTag>) -> Result<()> {
        ensure!(items.len() <= 1024, "too many plugin symbols");
        let text = self.document_text()?;
        let mut bytes = 0;
        for item in &items {
            bytes += item.name.len() + item.kind.len();
            ensure!(
                bytes <= MAX_TEXT_BYTES
                    && valid_range(text, &item.range)
                    && !item.name.trim().is_empty()
                    && !item.name.contains(char::is_control)
                    && crate::valid_identifier(&item.kind),
                "invalid document symbol"
            );
        }
        self.publish_query(DocumentFeatures::Symbols(items))
    }

    pub(super) fn validate_provider(
        &self,
        kind: ProviderKind,
        value: Contribution,
    ) -> Result<ProviderOutput> {
        use ProviderKind as K;
        match (kind, value) {
            (K::Formatter, Contribution::Formatted(text)) => {
                ensure!(text.len() <= MAX_TEXT_BYTES, "formatted text too large");
                Ok(ProviderOutput::Formatted(text))
            }
            (K::Hover, Contribution::Hover(text)) => {
                ensure!(
                    text.as_ref().is_none_or(|t| t.len() <= MAX_TEXT_BYTES
                        && !t
                            .chars()
                            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))),
                    "invalid hover text"
                );
                Ok(ProviderOutput::Hover(text))
            }
            (K::Completions, Contribution::Completions(items)) => {
                ensure!(items.len() <= 256, "too many plugin completions");
                let mut bytes = 0;
                for item in &items {
                    let single_line = |s: &str| {
                        !s.trim().is_empty()
                            && !s.contains(char::is_control)
                            && !s.contains(['\u{2028}', '\u{2029}'])
                    };
                    ensure!(
                        single_line(&item.label)
                            && item.label.len() <= 512
                            && item
                                .kind
                                .as_deref()
                                .is_none_or(|k| k.len() <= 64 && single_line(k))
                            && item.insert_text.as_deref().is_none_or(single_line)
                            && item.documentation.as_deref().is_none_or(|s| !s
                                .chars()
                                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))),
                        "invalid plugin completion"
                    );
                    bytes += item.label.len()
                        + item.kind.as_ref().map_or(0, String::len)
                        + item.insert_text.as_ref().map_or(0, String::len)
                        + item.documentation.as_ref().map_or(0, String::len);
                    ensure!(bytes <= MAX_TEXT_BYTES, "plugin completions too large");
                }
                Ok(ProviderOutput::Completions(items))
            }
            (K::CodeLenses, Contribution::Lenses(mut items)) => {
                let text = self.document_text()?;
                ensure!(items.len() <= 512, "too many plugin code lenses");
                for lens in &items {
                    ensure!(
                        lens.offset as usize <= text.len_chars()
                            && valid_command(&lens.title, &lens.command),
                        "invalid plugin code lens"
                    );
                }
                items.sort_by_key(|lens| lens.offset);
                Ok(ProviderOutput::Document(DocumentFeatures::Lenses(items)))
            }
            (K::Links, Contribution::Links(items)) => {
                ensure!(items.len() <= 1024, "too many plugin links");
                let doc = self.document_text()?;
                let mut bytes = 0;
                let mut links = Vec::with_capacity(items.len());
                for link in items {
                    ensure!(valid_range(doc, &link.span), "invalid document link range");
                    bytes += link.url.len();
                    ensure!(bytes <= MAX_TEXT_BYTES, "document links too large");
                    let url = crate::web_url(&link.url)
                        .ok_or_else(|| anyhow::anyhow!("expected a web URL without credentials"))?;
                    links.push((link.span, url));
                }
                Ok(ProviderOutput::Document(DocumentFeatures::Links(links)))
            }
            (K::TextObjects, Contribution::Objects((key, items))) => {
                ensure!(key.is_ascii_alphanumeric(), "invalid text object key");
                ensure!(items.len() <= 1024, "too many plugin text objects");
                let doc = self.document_text()?;
                let mut objects = Vec::with_capacity(items.len());
                for object in items {
                    let (inner, outer) = (object.inner, object.outer);
                    ensure!(
                        valid_range(doc, &inner)
                            && valid_range(doc, &outer)
                            && outer.start <= inner.start
                            && inner.end <= outer.end,
                        "invalid text object"
                    );
                    objects.push((inner, outer));
                }
                Ok(ProviderOutput::Document(DocumentFeatures::TextObjects(
                    key, objects,
                )))
            }
            _ => anyhow::bail!("unexpected provider result"),
        }
    }
}

fn valid_command(title: &str, command: &str) -> bool {
    !title.trim().is_empty()
        && title.len() <= 128
        && !title.contains(char::is_control)
        && command.len() <= 128
        && crate::valid_identifier(command)
}

fn valid_range(doc: editor_core::RopeSlice<'_>, span: &api::Range) -> bool {
    let boundary = |pos: u32| {
        (pos as usize) <= doc.len_chars()
            && editor_core::graphemes::ensure_grapheme_boundary_prev(doc, pos as usize)
                == pos as usize
    };
    span.start < span.end && boundary(span.start) && boundary(span.end)
}
