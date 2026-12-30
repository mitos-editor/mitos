//! One validated language snapshot per registration and document revision.
use crate::{callbacks::CallbackOutcome, Document, DocumentId, Editor};
use editor_core::Range;
use plugins::{
    DocumentFeatures, ProviderInput, ProviderKind as Kind, ProviderOutput as Output,
    ProviderRequest,
};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct Languages {
    pub(super) highlights: super::Decorations,
    symbol_revision: u64,
    pending: BTreeMap<String, event::TaskController>,
    providers: BTreeMap<String, DocumentFeatures>,
}

impl Languages {
    fn invalidate_symbols(&mut self, package: Option<&str>) {
        if self.providers.iter().any(|(name, result)| {
            matches!(result, DocumentFeatures::Symbols(_))
                && package.is_none_or(|id| plugins::belongs_to_package(name, id))
        }) {
            self.symbol_revision = self.symbol_revision.wrapping_add(1);
        }
    }

    pub fn clear(&mut self, package: Option<&str>) {
        self.invalidate_symbols(package);
        super::clear_registrations(&mut self.highlights, package);
        super::clear_registrations(&mut self.pending, package);
        super::clear_registrations(&mut self.providers, package);
    }
}

impl Document {
    pub(crate) fn plugin_code_actions(&self, cursor: usize) -> impl Iterator<Item = (&str, &str)> {
        self.plugin_features
            .providers
            .values()
            .filter_map(|items| match items {
                DocumentFeatures::CodeActions(actions) => Some(actions),
                _ => None,
            })
            .flatten()
            .filter(move |action| {
                (action.span.start as usize..action.span.end as usize).contains(&cursor)
            })
            .map(|action| (action.command.as_str(), action.title.as_str()))
    }

    pub fn plugin_symbol_revision(&self) -> u64 {
        self.plugin_features.symbol_revision
    }

    pub fn plugin_symbols(&self) -> impl Iterator<Item = &plugins::SyntaxTag> {
        self.plugin_features
            .providers
            .values()
            .filter_map(|items| match items {
                DocumentFeatures::Symbols(symbols) => Some(symbols),
                _ => None,
            })
            .flatten()
    }

    /// Commands are qualified by the plugin that provided the lens.
    pub fn plugin_code_lenses(&self) -> impl Iterator<Item = &plugins::CodeLens> {
        self.plugin_features
            .providers
            .values()
            .filter_map(|features| match features {
                DocumentFeatures::Lenses(items) => Some(items),
                _ => None,
            })
            .flatten()
    }

    pub(crate) fn plugin_links(&self) -> impl Iterator<Item = &(plugins::TextRange, stdx::Url)> {
        self.plugin_features
            .providers
            .values()
            .filter_map(|features| match features {
                DocumentFeatures::Links(links) => Some(links),
                _ => None,
            })
            .flatten()
    }

    pub fn plugin_text_object(
        &self,
        key: char,
        position: usize,
        inside: bool,
        count: usize,
    ) -> Option<Range> {
        let mut objects = self
            .plugin_features
            .providers
            .values()
            .filter_map(|features| match features {
                DocumentFeatures::TextObjects(ch, objects) if *ch == key => Some(objects),
                _ => None,
            })
            .flatten()
            .filter_map(|(inner, outer)| {
                if !(outer.start as usize..outer.end as usize).contains(&position) {
                    return None;
                }
                let span = if inside { inner } else { outer };
                Some(Range::new(span.start as usize, span.end as usize))
            })
            .collect::<Vec<_>>();
        objects.sort_by_key(|r| r.len());
        objects.get(count.saturating_sub(1)).copied()
    }
}

impl Editor {
    pub(crate) fn plugin_providers(&self) -> &BTreeMap<String, Arc<plugins::Provider>> {
        self.plugins.registry.providers()
    }

    fn language_requests(
        &self,
        doc: &Document,
        text: &editor_core::Rope,
        filter: impl Fn(Kind) -> bool,
        input: ProviderInput,
        package: Option<&str>,
    ) -> Vec<ProviderRequest> {
        let Some(language) = doc.language_name().filter(|_| !doc.is_binary()) else {
            return Vec::new();
        };
        self.plugin_providers()
            .iter()
            .filter(|(name, p)| {
                p.language == language
                    && filter(p.kind)
                    && package.is_none_or(|id| plugins::belongs_to_package(name, id))
            })
            .filter_map(|(name, _)| {
                let (id, _) = name.split_once('.')?;
                let context = plugins::ExecutionContext {
                    settings: self.config().plugin_settings.get(id).cloned(),
                    workspace: doc.workspace_root().to_str().map(str::to_owned),
                    workspace_trusted: false,
                    jobs: None,
                    run_process: Box::new(|_, _, _| {
                        anyhow::bail!("language providers cannot run tools")
                    }),
                    document: Some(document_context(doc, text)),
                };
                self.plugins
                    .registry
                    .request_provider(name, context, input.clone())
            })
            .collect()
    }

    pub(crate) fn plugin_formatter(
        &self,
        doc: &Document,
        text: editor_core::Rope,
    ) -> Option<ProviderRequest> {
        self.language_requests(
            doc,
            &text,
            |kind| matches!(kind, Kind::Formatter),
            ProviderInput::Document,
            None,
        )
        .into_iter()
        .next()
    }

    pub(crate) fn plugin_hover_requests(&self) -> Vec<ProviderRequest> {
        self.cursor_requests(Kind::Hover)
    }

    pub(in crate::features) fn plugin_completion_requests(&self) -> Vec<ProviderRequest> {
        self.cursor_requests(Kind::Completions)
    }

    fn cursor_requests(&self, kind: Kind) -> Vec<ProviderRequest> {
        if self.plugin_providers().is_empty() {
            return vec![];
        }
        let (view, doc) = crate::current_ref!(self);
        let cursor = doc
            .selection(view.id)
            .primary()
            .cursor(doc.text().slice(..));
        self.language_requests(
            doc,
            doc.text(),
            |k| k == kind,
            ProviderInput::At(cursor as u32),
            None,
        )
    }

    /// Recompute independent document snapshots. Moving the cursor does not cancel them.
    pub(in crate::features) fn refresh_plugin_providers(
        &mut self,
        id: DocumentId,
        package: Option<&str>,
    ) {
        if self.plugin_providers().is_empty() {
            return;
        }
        // An unsuccessful refresh must not leave the previous links active.
        let Some(doc) = self.document_mut(id) else {
            return;
        };
        doc.plugin_features.clear(package);
        let doc = self.document(id).unwrap();
        let version = doc.version();
        let requests = self.language_requests(
            doc,
            doc.text(),
            |kind| {
                matches!(
                    kind,
                    Kind::Links
                        | Kind::TextObjects
                        | Kind::CodeLenses
                        | Kind::Symbols
                        | Kind::CodeActions
                        | Kind::Highlights
                )
            },
            ProviderInput::Document,
            package,
        );
        for request in requests {
            let name = request.name.clone();
            let provider = request.provider.clone();
            let cancel = self
                .document_mut(id)
                .unwrap()
                .plugin_features
                .pending
                .entry(name.clone())
                .or_default()
                .restart();
            let pending = self.plugins.provider_tasks.clone();
            let callbacks = self.callback_sender().clone();
            tokio::spawn(async move {
                let Some(result) = event::cancelable_future(request.run(), &cancel).await else {
                    return;
                };
                callbacks
                    .send(move |editor| {
                        let _pending = pending;
                        let Some(provider) = provider.upgrade() else {
                            return CallbackOutcome::None;
                        };
                        if cancel.is_canceled() {
                            return CallbackOutcome::None;
                        }
                        let Some(doc) = editor.document_mut(id) else {
                            return CallbackOutcome::None;
                        };
                        if doc.version() != version
                            || doc.language_name() != Some(&provider.language)
                        {
                            return CallbackOutcome::None;
                        }
                        match result {
                            Ok(Output::Document(DocumentFeatures::Highlights(items))) => {
                                let layer = doc.plugin_layer(items);
                                doc.plugin_features.highlights.insert(name, layer);
                                CallbackOutcome::Redraw
                            }
                            Ok(Output::Document(items)) => {
                                if matches!(items, DocumentFeatures::Symbols(_)) {
                                    doc.plugin_features.symbol_revision =
                                        doc.plugin_features.symbol_revision.wrapping_add(1);
                                }
                                doc.plugin_features.providers.insert(name, items);
                                CallbackOutcome::Redraw
                            }
                            Ok(_) => unreachable!("validated provider kind"),
                            Err(err) => {
                                log::warn!("Plugin provider {name}: {err:#}");
                                CallbackOutcome::None
                            }
                        }
                    })
                    .await;
            });
        }
    }
}

pub(super) fn document_context(
    doc: &Document,
    text: &editor_core::Rope,
) -> plugins::DocumentContext {
    plugins::DocumentContext {
        syntax: doc.plugin_syntax(),
        ..doc.plugin_document(text, None)
    }
}
