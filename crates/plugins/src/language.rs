//! Typed language requests use the same per-package and editor worker budgets as commands.
use super::{
    context::Execution,
    runtime::{editor_bindings as api, Contribution},
    ExecutionContext, Package, Plugins, Runner, MAX_TEXT_BYTES,
};
pub use crate::runtime::catalog_bindings::ProviderKind;
use anyhow::{ensure, Result};
use std::sync::Arc;

pub struct Provider {
    pub(crate) slot: u32,
    pub language: String,
    pub kind: ProviderKind,
}

/// Only document-wide features go into the editor's revision cache.
pub enum LanguageFeature {
    Symbol((api::Range, String)),
    Link((api::Range, String)),
    InlayHint((u32, String)),
    TextObject((char, api::Range, api::Range)),
}

pub enum ProviderOutput {
    Formatted(String),
    Hover(Option<String>),
    Words(Vec<String>),
    Document(Vec<LanguageFeature>),
}

pub struct ProviderRequest {
    package: Arc<Package>,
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
            self.package
                .call(|rt| rt.provide(&provider, self.offset, self.context))
        })
        .await??;
        ensure!(owner.upgrade().is_some(), "plugin was reloaded");
        Ok(result)
    }
}

impl Execution {
    pub(super) fn validate_provider(
        &self,
        kind: ProviderKind,
        value: Contribution,
    ) -> Result<ProviderOutput> {
        use LanguageFeature as Feature;
        use ProviderKind as K;
        let items: Vec<_> = match (kind, value) {
            (K::Formatter, Contribution::Formatted(text)) => {
                ensure!(text.len() <= MAX_TEXT_BYTES, "formatted text too large");
                return Ok(ProviderOutput::Formatted(text));
            }
            (K::Hover, Contribution::Hover(text)) => {
                ensure!(
                    text.as_ref().is_none_or(|t| t.len() <= MAX_TEXT_BYTES
                        && !t
                            .chars()
                            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))),
                    "invalid hover text"
                );
                return Ok(ProviderOutput::Hover(text));
            }
            (K::Completion, Contribution::Words(words)) => {
                super::check_strings(&words, 1024, "completion words")?;
                ensure!(
                    words
                        .iter()
                        .all(|w| !w.is_empty() && w.chars().all(editor_core::chars::char_is_word)),
                    "invalid completion word"
                );
                return Ok(ProviderOutput::Words(words));
            }
            (K::Symbols, Contribution::Symbols(items)) => items
                .into_iter()
                .map(|s| Feature::Symbol((s.span, s.name)))
                .collect(),
            (K::Links, Contribution::Links(items)) => items
                .into_iter()
                .map(|s| Feature::Link((s.span, s.url)))
                .collect(),
            (K::InlayHints, Contribution::Hints(items)) => items
                .into_iter()
                .map(|s| Feature::InlayHint((s.offset, s.text)))
                .collect(),
            (K::TextObjects, Contribution::Objects((key, items))) => items
                .into_iter()
                .map(|s| Feature::TextObject((key, s.inner, s.outer)))
                .collect(),
            _ => anyhow::bail!("unexpected provider result"),
        };
        let doc = self.document_text()?;
        ensure!(items.len() <= 1024, "too many plugin language features");
        let boundary = |pos: u32| {
            (pos as usize) <= doc.len_chars()
                && editor_core::graphemes::ensure_grapheme_boundary_prev(doc, pos as usize)
                    == pos as usize
        };
        let valid =
            |span: &api::Range| span.start < span.end && boundary(span.start) && boundary(span.end);
        let mut bytes = 0;
        for item in &items {
            let text = match item {
                Feature::Symbol((span, text)) | Feature::Link((span, text)) => {
                    ensure!(valid(span), "invalid feature range");
                    if matches!(item, Feature::Link(_)) {
                        let url = stdx::Url::parse(text)?;
                        let host = text
                            .split_once("://")
                            .and_then(|(_, s)| s.split(['/', '?', '#']).next())
                            .unwrap_or_default();
                        ensure!(
                            matches!(url.scheme(), "http" | "https")
                                && !host.is_empty()
                                && !host.contains('@')
                                && !text.contains(char::is_whitespace),
                            "expected a web URL without credentials"
                        );
                    }
                    text
                }
                Feature::InlayHint((offset, text)) => {
                    ensure!(boundary(*offset), "invalid inlay hint offset");
                    text
                }
                Feature::TextObject((key, inner, outer)) => {
                    ensure!(
                        key.is_ascii_alphanumeric()
                            && valid(inner)
                            && valid(outer)
                            && outer.start <= inner.start
                            && inner.end <= outer.end,
                        "invalid text object"
                    );
                    continue;
                }
            };
            bytes += text.len();
            ensure!(
                bytes <= MAX_TEXT_BYTES && !text.is_empty() && !text.contains(char::is_control),
                "invalid or oversized language feature text"
            );
        }
        Ok(ProviderOutput::Document(items))
    }
}
