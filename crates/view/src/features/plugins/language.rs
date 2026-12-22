//! One validated language snapshot per registration and document revision.
use crate::Document;
use editor_core::Range;
use plugins::LanguageFeature;
use std::collections::BTreeMap;
use text_layout::text_annotations::InlineAnnotation;

#[derive(Default)]
pub(crate) struct Languages {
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
        if !self.providers.is_empty() {
            self.providers.clear();
            self.revision += 1;
        }
    }
    pub fn remove(&mut self, id: &str) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_replace_only_their_own_results() {
        let mut results = Languages::default();
        for name in ["go.symbols", "go.objects", "other.words"] {
            results.insert(name, vec![LanguageFeature::Completion(name.into())]);
        }
        results.insert("go.symbols", vec![]);
        assert_eq!(results.providers["go.objects"].items.len(), 1);
        results.remove("go");
        assert_eq!(results.providers.len(), 1);
        assert!(results.providers.contains_key("other.words"));
    }
}
