//! One validated language snapshot per registration and document revision.
use crate::{callbacks::CallbackOutcome, Document, DocumentId, Editor};
use editor_core::Range;
use plugins::LanguageFeature;
use plugins::{ProviderKind as Kind, ProviderOutput as Output, ProviderRequest};
use std::collections::BTreeMap;
use std::sync::Arc;
use text_layout::text_annotations::InlineAnnotation;

#[derive(Default)]
pub(crate) struct Languages {
    pending: BTreeMap<String, event::TaskController>,
    revision: u64,
    providers: BTreeMap<String, Provider>,
}
#[derive(Default)]
struct Provider {
    items: Vec<LanguageFeature>,
    hints: Vec<InlineAnnotation>,
}

impl Languages {
    pub fn clear(&mut self) {
        self.pending.clear();
        if !self.providers.is_empty() {
            self.providers.clear();
            self.revision += 1;
        }
    }
    pub fn remove(&mut self, id: &str) {
        self.pending
            .retain(|name, _| !plugins::belongs_to_package(name, id));
        let count = self.providers.len();
        self.providers
            .retain(|name, _| !plugins::belongs_to_package(name, id));
        if self.providers.len() != count {
            self.revision += 1;
        }
    }
    pub fn insert(&mut self, id: &str, items: Vec<LanguageFeature>) {
        let mut provider = Provider::default();
        for feature in items {
            if let LanguageFeature::InlayHint((offset, text)) = feature {
                provider
                    .hints
                    .push(InlineAnnotation::new(offset as usize, text.as_str()));
            } else {
                provider.items.push(feature);
            }
        }
        provider.hints.sort_by_key(|hint| hint.char_idx);
        self.providers.insert(id.into(), provider);
        self.revision += 1;
    }
    pub(crate) fn hints(&self) -> impl Iterator<Item = &[InlineAnnotation]> {
        self.providers.values().map(|p| p.hints.as_slice())
    }
}

impl Document {
    pub fn plugin_features_revision(&self) -> u64 {
        self.plugin_features.revision
    }
    pub(crate) fn plugin_features(&self) -> impl Iterator<Item = (&str, &LanguageFeature)> {
        self.plugin_features
            .providers
            .iter()
            .flat_map(|(id, p)| p.items.iter().map(move |item| (id.as_str(), item)))
    }
    pub fn has_plugin_symbols(&self) -> bool {
        self.plugin_features()
            .any(|(_, f)| matches!(f, LanguageFeature::Symbol(_)))
    }

    pub fn plugin_text_object(
        &self,
        key: char,
        position: usize,
        inside: bool,
        count: usize,
    ) -> Option<Range> {
        let mut objects = self
            .plugin_features()
            .filter_map(|(_, item)| {
                let LanguageFeature::TextObject((ch, inner, outer)) = item else {
                    return None;
                };
                if *ch != key || !(outer.start as usize..outer.end as usize).contains(&position) {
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
        at: Option<u32>,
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
                    document: Some(plugins::DocumentContext {
                        text: text.clone(),
                        selection: None,
                        mode: None,
                        syntax: None,
                        language: Some(language.into()),
                        modified: doc.is_modified(),
                        binary: false,
                        file_name: doc
                            .path()
                            .and_then(|path| path.file_name()?.to_str())
                            .map(str::to_owned),
                        path: doc.path().and_then(|p| p.to_str()).map(str::to_owned),
                    }),
                };
                self.plugins.registry.request_provider(name, context, at)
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
            None,
            None,
        )
        .into_iter()
        .next()
    }
    pub(crate) fn plugin_at_cursor(&self, kind: Kind) -> Vec<ProviderRequest> {
        if self.plugin_providers().is_empty() {
            return vec![];
        }
        let (view, doc) = crate::current_ref!(self);
        let cursor = doc
            .selection(view.id)
            .primary()
            .cursor(doc.text().slice(..));
        self.language_requests(doc, doc.text(), |k| k == kind, Some(cursor as u32), None)
    }

    /// Recompute independent document snapshots. Moving the cursor does not cancel them.
    pub(super) fn refresh_plugin_providers(&mut self, id: DocumentId, package: Option<&str>) {
        if self.plugin_providers().is_empty() {
            return;
        }
        let Some(doc) = self.document(id) else { return };
        let version = doc.version();
        let requests = self.language_requests(
            doc,
            doc.text(),
            |kind| {
                matches!(
                    kind,
                    Kind::Symbols | Kind::Links | Kind::InlayHints | Kind::TextObjects
                )
            },
            None,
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
                            Ok(Output::Document(items)) => {
                                doc.plugin_features.insert(&name, items);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_replace_only_their_own_results() {
        let mut results = Languages::default();
        for name in ["go.symbols", "go.objects", "other.words"] {
            results.insert(name, vec![LanguageFeature::InlayHint((0, name.into()))]);
        }
        results.insert("go.symbols", vec![]);
        assert_eq!(results.providers["go.objects"].hints.len(), 1);
        results.remove("go");
        assert_eq!(results.providers.len(), 1);
        assert!(results.providers.contains_key("other.words"));
    }
}
