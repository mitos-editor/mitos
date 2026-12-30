//! Typed language requests use the same per-package and editor worker budgets as commands.
use super::{
    context::Execution,
    runtime::{editor_bindings as api, Contribution, DebugLaunch, GuestRequest},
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

impl std::fmt::Display for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let feature = match self.kind {
            ProviderKind::DebugTargets => "Debug targets",
            ProviderKind::Formatter => "Formatter",
            ProviderKind::Hover => "Hover",
            ProviderKind::Completions => "Completions",
            ProviderKind::Links => "Document links",
            ProviderKind::TextObjects => "Text objects",
            ProviderKind::CodeLenses => "Code lenses",
            ProviderKind::Symbols => "Document symbols",
            ProviderKind::CodeActions => "Code actions",
            ProviderKind::Highlights => "Highlights",
        };
        write!(f, "{feature} ({})", self.language)
    }
}

/// Only document-wide features go into the editor's revision cache.
pub enum DocumentFeatures {
    CodeActions(Vec<crate::CodeAction>),
    Highlights(Vec<crate::Decoration>),
    Symbols(Vec<crate::SyntaxTag>),
    Lenses(Vec<crate::CodeLens>),
    Links(Vec<(api::Range, stdx::Url)>),
    TextObjects(char, Vec<(api::Range, api::Range)>),
}

pub enum ProviderOutput {
    DebugTargets(Vec<crate::DebugTarget>),
    Launch(serde_json::Value),
    Formatted(String),
    Hover(Option<String>),
    Completions(Vec<crate::CompletionItem>),
    Document(DocumentFeatures),
}

/// Cursor offsets are in characters in the supplied snapshot. Convert them on the worker.
#[derive(Clone)]
pub enum ProviderInput {
    Document,
    At(u32),
    DebugTargets(u32),
    DebugLaunch { at: u32, id: String },
}

impl ProviderInput {
    fn bind(self, kind: ProviderKind, context: &ExecutionContext) -> Result<GuestRequest> {
        use ProviderKind as K;
        let position = |at| Execution::snapshot_position(context, at);
        match (kind, self) {
            (
                K::Formatter
                | K::Links
                | K::TextObjects
                | K::CodeLenses
                | K::Symbols
                | K::Highlights
                | K::CodeActions,
                Self::Document,
            ) => Ok(GuestRequest::Document),
            (K::Hover | K::Completions, Self::At(at)) => Ok(GuestRequest::At(position(at)?)),
            (K::DebugTargets, Self::DebugTargets(at)) if context.workspace_trusted => {
                Ok(GuestRequest::DebugTargets(position(at)?))
            }
            (K::DebugTargets, Self::DebugLaunch { at, id }) if context.workspace_trusted => {
                ensure!(
                    !id.is_empty() && id.len() <= 4096,
                    "invalid debug target ID"
                );
                Ok(GuestRequest::DebugLaunch(DebugLaunch {
                    at: position(at)?,
                    id,
                }))
            }
            _ => anyhow::bail!("invalid request for this provider or workspace"),
        }
    }
}

pub struct ProviderRequest {
    package: Arc<Package>,
    commands: crate::Commands,
    runner: Arc<Runner>,
    pub provider: std::sync::Weak<Provider>,
    pub name: String,
    context: ExecutionContext,
    input: ProviderInput,
}

impl Plugins {
    pub fn providers(&self) -> &std::collections::BTreeMap<String, Arc<Provider>> {
        &self.providers
    }

    pub fn request_provider(
        &self,
        name: &str,
        context: ExecutionContext,
        input: ProviderInput,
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
            input,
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
            let request = self.input.bind(provider.kind, &self.context)?;
            let mut output = self
                .package
                .call(|rt| rt.provide(&provider, &request, self.context))?;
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
    pub(super) fn validate_provider(
        &self,
        kind: ProviderKind,
        value: Contribution,
    ) -> Result<ProviderOutput> {
        use ProviderKind as K;
        match (kind, value) {
            (K::CodeActions, Contribution::CodeActions(items)) => {
                ensure!(items.len() <= 512, "too many plugin code actions");
                let text = self.document_text()?;
                for action in &items {
                    ensure!(
                        valid_range(text, &action.span)
                            && valid_command(&action.title, &action.command),
                        "invalid plugin code action"
                    );
                }
                Ok(ProviderOutput::Document(DocumentFeatures::CodeActions(
                    items,
                )))
            }
            (K::Symbols, Contribution::Symbols(items)) => {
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
                Ok(ProviderOutput::Document(DocumentFeatures::Symbols(items)))
            }
            (K::Highlights, Contribution::Highlights(items)) => {
                ensure!(
                    items
                        .iter()
                        .all(|item| matches!(item.kind, api::DecorationKind::Highlight)),
                    "expected highlight decorations"
                );
                self.validate_decorations(&items)?;
                Ok(ProviderOutput::Document(DocumentFeatures::Highlights(
                    items,
                )))
            }
            (K::DebugTargets, Contribution::Targets(items)) => {
                ensure!(items.len() <= 256, "too many debug targets");
                let mut ids = std::collections::HashSet::new();
                for item in &items {
                    ensure!(
                        !item.id.is_empty()
                            && item.id.len() <= 4096
                            && ids.insert(&item.id)
                            && !item.label.trim().is_empty()
                            && item.label.len() <= 512
                            && !item.label.contains(char::is_control)
                            && !item.label.contains(['\u{2028}', '\u{2029}']),
                        "invalid or duplicate debug target"
                    );
                }
                Ok(ProviderOutput::DebugTargets(items))
            }
            (K::DebugTargets, Contribution::Launch(json)) => {
                ensure!(json.len() <= MAX_TEXT_BYTES, "launch arguments too large");
                let args: serde_json::Value = serde_json::from_str(&json)?;
                ensure!(args.is_object(), "expected a launch arguments object");
                Ok(ProviderOutput::Launch(args))
            }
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
