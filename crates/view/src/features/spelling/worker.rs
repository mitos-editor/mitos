//! Spell checking as a non-LSP diagnostic source.
//!
//! Adapted from Michael Davis's [Helix PR #15910](https://github.com/helix-editor/helix/pull/15910),
//! revision `1849ccc29792484a1e00bcc48ee8018ca058cf33`.
//!
//! Checking a word is cheap, so the work is split by where it is cheapest to run. A small plain-text edit is
//! re-checked incrementally and synchronously on the main loop: only the regions around the change
//! (`ChangeSet::changed_ranges`) are re-tokenized and spliced in with `splice_diagnostics`. A
//! full check (document open, dictionary load, syntax edits, or a large or fragmented edit) runs off the main
//! thread and replaces the spelling diagnostics wholesale, discarding its result if the document
//! changed while it ran.

use std::{collections::HashMap, future::Future, ops::Range, sync::Arc, time::Duration};

use crate::{
    features::spelling::{SpellingEvent, SpellingHandler},
    DocumentId, Editor,
};
use ::diagnostics::{Diagnostic, DiagnosticProvider};
use anyhow::Context as _;
use editor_core::{ChangeSet, Operation, RopeSlice};
use event::{cancelable_future, AsyncHook, TaskHandle};
use language::{syntax::Loader, Syntax};
use language_config::{SpellingConfig, SpellingLanguage};
use tokio::time::Instant;

use crate::callbacks::EditorCallbackSender;

use ::spelling::{check_region, expand_check_window, Dictionary, IgnoredWordsFile, SpellingFilter};

pub(super) const PROVIDER: DiagnosticProvider = DiagnosticProvider::Spelling;

/// How long to wait after the last change before re-checking.
const DEBOUNCE: Duration = Duration::from_secs(1);
/// Char padding around each edit; windows are then expanded to include complete tokens.
const WINDOW_PADDING: usize = 50;
/// Maximum edited or scanned characters for work on the editor thread.
pub(super) const MAX_INCREMENTAL_CHARS: usize = 1000;
/// A change with more separate edits than this (e.g. a multi-cursor edit) would blanket the
/// document in re-check windows; it is cheaper to rescan wholesale once.
const MANY_EDIT_OPS: usize = 64;

#[derive(Debug)]
struct Change {
    /// Several edits may remove diagnostics even when their net text diff is empty. In that case
    /// rescan in full instead of trying to recover affected ranges from the final text.
    changes: Option<ChangeSet>,
    version: i32,
}

#[derive(Debug)]
pub(super) struct SpellingHook {
    callbacks: EditorCallbackSender,
    changes: HashMap<DocumentId, Change>,
}

impl SpellingHook {
    pub(super) fn new(callbacks: EditorCallbackSender) -> Self {
        Self {
            callbacks,
            changes: HashMap::new(),
        }
    }
}

impl AsyncHook for SpellingHook {
    type Event = SpellingEvent;

    fn handle_event(&mut self, event: Self::Event, timeout: Option<Instant>) -> Option<Instant> {
        match event {
            SpellingEvent::CheckRequested { doc } => {
                self.changes.remove(&doc);
                self.callbacks
                    .send_blocking(move |editor| check_document(editor, doc));
                timeout
            }
            SpellingEvent::DocumentClosed { doc } => {
                self.changes.remove(&doc);
                timeout
            }
            SpellingEvent::DocumentChanged {
                doc,
                changes,
                version,
            } => {
                if let Some(pending) = self.changes.get_mut(&doc) {
                    pending.version = version;
                    pending.changes = None;
                } else {
                    self.changes.insert(
                        doc,
                        Change {
                            changes: Some(changes),
                            version,
                        },
                    );
                }
                Some(Instant::now() + DEBOUNCE)
            }
        }
    }

    fn finish_debounce(&mut self) {
        for (doc, change) in self.changes.drain() {
            self.callbacks
                .send_blocking(move |editor| match change.changes {
                    Some(changes) => recheck_document(editor, doc, changes, change.version),
                    None => check_document(editor, doc),
                });
        }
    }
}

/// Re-checks a document incrementally around `changes`, falling back to a full rescan when the
/// document has moved on since the snapshot (`version`) or the change is too large/fragmented to
/// be worth doing incrementally.
fn recheck_document(editor: &mut Editor, doc_id: DocumentId, changes: ChangeSet, version: i32) {
    let Some(doc) = editor.document(doc_id) else {
        return;
    };
    if doc.spelling_languages.is_empty() || doc.is_syntax_pending() {
        return;
    }
    // A syntax edit can change prose boundaries far beyond the edited word (for example an
    // opening comment or Markdown fence). Recheck those trees in full off the main loop.
    // Finish a pending initial/full scan before relying on incremental diagnostic coverage.
    if doc.version() != version
        || doc.syntax().is_some()
        || editor.handlers.spelling.requests.contains_key(&doc_id)
        || needs_full_scan(&changes)
    {
        check_document(editor, doc_id);
        return;
    }

    let text = doc.text().clone();
    // Not stale, so the changed ranges line up with `text`. Collect the regions to re-check,
    // merging overlapping windows so no word is checked (or emitted) twice.
    let mut regions: Vec<Range<usize>> = Vec::new();
    for (_, new_range) in changes.changed_ranges(WINDOW_PADDING) {
        let Some(new_range) = expand_check_window(text.slice(..), new_range, MAX_INCREMENTAL_CHARS)
        else {
            check_document(editor, doc_id);
            return;
        };
        match regions.last_mut() {
            Some(last) if new_range.start <= last.end => last.end = last.end.max(new_range.end),
            _ => regions.push(new_range),
        }
    }

    // Even small edits can cover a large amount of text after expanding to whole tokens.
    if regions.iter().map(|range| range.len()).sum::<usize>() > MAX_INCREMENTAL_CHARS {
        check_document(editor, doc_id);
        return;
    }
    let languages = doc.spelling_languages.clone();
    let config = editor.spelling_config(doc);
    let Some(dictionaries) = lookup_dictionaries(editor, &languages) else {
        return;
    };
    let filter = SpellingFilter::new(&config);
    let dictionaries: Vec<&Dictionary> = dictionaries.iter().map(AsRef::as_ref).collect();
    let mut diagnostics = Vec::new();
    for region in &regions {
        check_region(
            &dictionaries,
            &filter,
            text.slice(..),
            region.clone(),
            &mut diagnostics,
            || false,
        );
    }

    let doc = editor.document_mut(doc_id).unwrap();
    doc.splice_diagnostics(diagnostics, &regions, &PROVIDER);
    editor
        .events()
        .clone()
        .dispatch(crate::events::DiagnosticsDidChange {
            editor,
            doc: doc_id,
        })
        .report_to(editor.status_sender());
}

/// Checks an entire document off the main loop and replaces its spelling diagnostics wholesale.
pub(super) fn check_document(editor: &mut Editor, doc_id: DocumentId) {
    let Some(doc) = editor.document(doc_id) else {
        return;
    };
    if doc.spelling_languages.is_empty() || doc.is_syntax_pending() {
        return;
    }
    let languages = doc.spelling_languages.clone();
    let snapshot = doc.snapshot();
    // Cloning the syntax bumps a few refcounts on its (persistent) trees; cheap enough to snapshot
    // for the off-thread check.
    let syntax = doc.syntax().cloned();
    let config = editor.spelling_config(doc);
    let loader = editor.syn_loader.load_full();
    let Some(dictionaries) = lookup_dictionaries(editor, &languages) else {
        return;
    };

    let cancel = editor.handlers.spelling.open_request(doc_id);
    let callbacks = editor.handlers.spelling.callbacks.clone();
    let future = check_text(
        dictionaries,
        snapshot.clone(),
        syntax,
        loader,
        config,
        cancel.clone(),
    );

    let request = cancel.clone();
    let check = async move {
        let result = future.await;
        let apply = move |editor: &mut Editor| {
            // Cancellation can happen after the worker finishes but before this callback.
            if cancel.is_canceled() {
                return;
            }
            editor.handlers.spelling.requests.remove(&doc_id);
            let diagnostics = match result {
                Ok(diagnostics) => diagnostics,
                Err(err) => {
                    log::error!("spell check task panicked: {err}");
                    return;
                }
            };
            let Some(doc) = editor.document_mut(doc_id) else {
                return;
            };
            if !snapshot.is_current(&doc.buffer) {
                // Incremental checks require complete coverage, so finish the full check first.
                check_document(editor, doc_id);
                return;
            }
            if doc.spelling_languages != languages {
                return;
            }
            doc.replace_diagnostics(diagnostics, &[], Some(&PROVIDER));
            editor
                .events()
                .clone()
                .dispatch(crate::events::DiagnosticsDidChange {
                    editor,
                    doc: doc_id,
                })
                .report_to(editor.status_sender());
        };
        callbacks.send(apply).await;
    };
    // Superseded checks can release their snapshots even while waiting for queue capacity.
    tokio::spawn(cancelable_future(check, request));
}

/// Returns the dictionaries for `languages`, or `None` if any are not loaded yet (after kicking off
/// the missing loads). Checking waits until all are present so a not-yet-loaded dictionary can't
/// cause false positives. A successful load re-checks each document using the dictionary.
fn lookup_dictionaries(
    editor: &mut Editor,
    languages: &[SpellingLanguage],
) -> Option<Vec<Arc<Dictionary>>> {
    let mut dictionaries = Vec::with_capacity(languages.len());
    let mut missing = false;
    for language in languages {
        // Call through for every language so all missing loads are kicked off, not just the first.
        match editor.handlers.spelling.lookup_dictionary(language.clone()) {
            Some(dictionary) => dictionaries.push(dictionary),
            None => missing = true,
        }
    }
    (!missing).then_some(dictionaries)
}

impl SpellingHandler {
    /// Return the dictionary, starting one background load if it is not available yet.
    fn lookup_dictionary(&mut self, language: SpellingLanguage) -> Option<Arc<Dictionary>> {
        if let Some(dictionary) = self.dictionary(&language) {
            return Some(dictionary.clone());
        }
        if self.loading_dictionaries.insert(language.clone()) {
            tokio::spawn(load_dictionary(language, self.callbacks.clone()));
        }
        None
    }
}

fn read_dictionary(language: &SpellingLanguage) -> anyhow::Result<(Dictionary, IgnoredWordsFile)> {
    let dictionary = ::spelling::load_dictionary(
        &loader::runtime_file(format!("dictionaries/{language}/{language}.aff")),
        &loader::runtime_file(format!("dictionaries/{language}/{language}.dic")),
        &loader::personal_dictionary_file(language.as_str()),
    )?;

    let path = loader::spelling_ignore_file(language.as_str());
    let ignored_words = IgnoredWordsFile::load(path.clone())
        .with_context(|| format!("could not read spelling ignore file '{}'", path.display()))?;

    Ok((dictionary, ignored_words))
}

async fn load_dictionary(language: SpellingLanguage, callbacks: EditorCallbackSender) {
    let source = language.clone();
    let result = tokio::task::spawn_blocking(move || read_dictionary(&source))
        .await
        .context("spelling dictionary worker failed")
        .and_then(|result| result);

    // Every outcome must release the pending entry so a failed load can be retried.
    callbacks
        .send(move |editor| {
            let spelling = &mut editor.handlers.spelling;
            spelling.loading_dictionaries.remove(&language);
            match result {
                Ok((dictionary, ignored_words)) => {
                    spelling.set_dictionary(language.clone(), Arc::new(dictionary));
                    spelling.set_ignored_words_file(language.clone(), ignored_words);
                    editor.recheck_spelling_language(&language);
                }
                Err(err) => {
                    log::error!("could not load spelling dictionary '{language}': {err:#}");
                    editor.set_error(|| {
                        format!("Could not load spelling dictionary '{language}': {err:#}")
                    });
                }
            }
        })
        .await;
}

fn check_text(
    dictionaries: Vec<Arc<Dictionary>>,
    snapshot: buffer::Snapshot,
    syntax: Option<Syntax>,
    loader: Arc<Loader>,
    config: SpellingConfig,
    cancel: TaskHandle,
) -> impl Future<Output = Result<Vec<Diagnostic>, tokio::task::JoinError>> {
    tokio::task::spawn_blocking(move || {
        // Dropping a spawn_blocking JoinHandle does not stop its worker. The scanner
        // checks cancellation before and during tokenization to release snapshots promptly.
        if cancel.is_canceled() {
            return Vec::new();
        }
        let dictionaries: Vec<&Dictionary> = dictionaries.iter().map(AsRef::as_ref).collect();
        let text = snapshot.text().slice(..);
        let regions = spelling_regions(text, syntax.as_ref(), &loader);
        ::spelling::check_regions(&dictionaries, text, regions, &config, || {
            cancel.is_canceled()
        })
    })
}

/// Whether a change should be re-scanned wholesale instead of incrementally: a large edit, or one
/// fragmented across many sites (e.g. multi-cursor) whose padded windows would blanket the doc.
fn needs_full_scan(changes: &ChangeSet) -> bool {
    let mut edited_chars = 0;
    let mut edit_ops = 0;
    for op in changes.changes() {
        if !matches!(op, Operation::Retain(_)) {
            edited_chars += op.len_chars();
            edit_ops += 1;
        }
    }
    edited_chars > MAX_INCREMENTAL_CHARS || edit_ops > MANY_EDIT_OPS
}

/// Translate parser byte ranges to the character ranges consumed by the scanner.
fn spelling_regions(
    text: RopeSlice,
    syntax: Option<&Syntax>,
    loader: &Loader,
) -> Vec<Range<usize>> {
    let Some(syntax) = syntax else {
        return std::iter::once(0..text.len_chars()).collect();
    };
    syntax
        .spell_regions(text, loader, 0..text.len())
        .into_iter()
        .map(|region| text.byte_to_char_idx(region.start)..text.byte_to_char_idx(region.end))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::Rope;

    #[tokio::test]
    async fn full_queue_preserves_dictionary_and_check_results() {
        use crate::callbacks::EditorCallback;
        use tokio::sync::mpsc;

        let (mut editor, _store) = crate::editor::tests::editor("#[|zzqvzxjkp]# bug\n");
        let doc = doc!(editor).id();
        let (tx, mut rx) = mpsc::channel::<EditorCallback>(1);
        let (started, mut attempts) = mpsc::unbounded_channel();
        let sender = tx.clone();
        let try_send = tx.clone();
        editor.handlers.spelling.callbacks = EditorCallbackSender::new(
            Default::default(),
            move |callback| {
                let sender = sender.clone();
                started.send(()).unwrap();
                async move { sender.send(callback).await.unwrap() }
            },
            move |callback| {
                let _ = try_send.try_send(callback);
            },
        );

        // Keep the only slot occupied until the worker has tried to publish its result.
        let fill = || tx.try_send(Box::new(|_| ().into())).unwrap();
        fill();
        let mut next = async || {
            tokio::time::timeout(Duration::from_secs(10), async {
                attempts.recv().await.unwrap();
                let _ = rx.try_recv().unwrap();
                let callback = rx.recv().await.unwrap();
                fill();
                callback
            })
            .await
            .expect("spelling result was dropped")
        };

        // A failed load must let the next check try the same language again.
        let missing: SpellingLanguage = "mitos_nonexistent_dictionary".parse().unwrap();
        for _ in 0..2 {
            editor.handlers.spelling.lookup_dictionary(missing.clone());
            next().await(&mut editor);
            assert!(editor.handlers.spelling.loading_dictionaries.is_empty());
            assert!(editor.handlers.spelling.dictionary(&missing).is_none());
        }

        let language: SpellingLanguage = "en_US".parse().unwrap();
        editor.document_mut(doc).unwrap().spelling_languages = vec![language.clone()];
        check_document(&mut editor, doc);
        next().await(&mut editor);
        assert!(editor.handlers.spelling.loading_dictionaries.is_empty());
        assert!(editor.handlers.spelling.dictionary(&language).is_some());

        // A superseded result already in the queue must not clear the newer request.
        let stale = next().await;
        check_document(&mut editor, doc);
        stale(&mut editor);
        assert!(editor.handlers.spelling.requests.contains_key(&doc));
        assert!(doc!(editor).diagnostics().is_empty());
        next().await(&mut editor);
        assert!(!editor.handlers.spelling.requests.contains_key(&doc));
        assert_eq!(doc!(editor).diagnostics().len(), 1);
    }

    #[test]
    fn syntax_scoping_checks_comments_not_code() {
        let loader = language::loader::default_lang_loader(loader::syntax::Resources::default());
        let text = Rope::from("let π = 1; // teh bug\nlet teh_value = 1;\n");
        let language = loader.language_for_name("rust").unwrap();
        let syntax = Syntax::new(text.slice(..), language, &loader).unwrap();
        let dictionary = Dictionary::new("SET UTF-8\n", "1\nbug\n").unwrap();
        let regions = spelling_regions(text.slice(..), Some(&syntax), &loader);
        let diagnostics = ::spelling::check_regions(
            &[&dictionary],
            text.slice(..),
            regions,
            &SpellingConfig::default(),
            || false,
        );
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].range.start, 14);
        assert!(diagnostics[0].message.contains("teh"));
    }
}
