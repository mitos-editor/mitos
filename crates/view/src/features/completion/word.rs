use std::{borrow::Cow, sync::Arc};
use stdx::rope::RopeExt as _;

use crate::{document::SavePoint, features::completion::ResponseContext, Document, Editor, ViewId};
use editor_core::{chars::char_is_word, movement, Transaction};
use event::TaskHandle;
use stdx::rope::RopeSliceExt as _;

use super::{
    request::TriggerKind, CompletionItem, CompletionItems, CompletionResponse, TextCompletion,
    Trigger,
};

const COMPLETION_KIND: &str = "word";

pub(super) fn completion(
    editor: &Editor,
    trigger: Trigger,
    handle: TaskHandle,
    savepoint: Arc<SavePoint>,
) -> Option<impl Future<Output = CompletionResponse> + Send + use<>> {
    if !doc!(editor).word_completion_enabled() {
        return None;
    }
    let config = editor.config().completion.word;
    let doc_config = doc!(editor)
        .language_config()
        .and_then(|config| config.word_completion);
    let trigger_length = doc_config
        .and_then(|c| c.trigger_length)
        .unwrap_or(config.trigger_length)
        .get() as usize;

    let (view, doc) = current_ref!(editor);
    let rope = doc.text().clone();
    let word_index = editor.handlers.word_index().clone();
    let text = doc.text().slice(..);
    let selection = doc.selection(view.id).clone();
    let pos = selection.primary().cursor(text);

    let cursor = movement::move_prev_word_start(text, editor_core::Range::point(pos), 1);
    if cursor.head == pos {
        return None;
    }
    if trigger.kind != TriggerKind::Manual
        && text
            .slice_chars(cursor.head..)
            .graphemes()
            .take(trigger_length)
            .take_while(|g| g.chars().all(char_is_word))
            .count()
            != trigger_length
    {
        return None;
    }

    let typed_word_range = cursor.head..pos;
    let typed_word = text.slice_chars(typed_word_range.clone());
    let edit_diff = if typed_word
        .char_at(typed_word.len_chars().saturating_sub(1))
        .is_whitespace()
    {
        0
    } else {
        typed_word.len_chars()
    };

    if handle.is_canceled() {
        return None;
    }

    let providers = editor.plugin_at_cursor(plugins::ProviderKind::Completion);
    let future = async move {
        let mut extra = Vec::new();
        for provider in providers {
            if handle.is_canceled() {
                break;
            }
            match provider.run().await {
                Ok(plugins::ProviderOutput::Words(words)) => extra.extend(words),
                Ok(_) => unreachable!("validated completion"),
                Err(err) => log::warn!("Plugin completion: {err:#}"),
            }
        }
        tokio::task::spawn_blocking(move || {
            let text = rope.slice(..);
            let typed_word: Cow<_> = text.slice_chars(typed_word_range).into();
            let items = word_index
                .matches(&typed_word)
                .into_iter()
                .chain(extra)
                .filter(|word| word.as_str() != typed_word.as_ref())
                .map(|word| {
                    let transaction =
                        Transaction::change_by_selection(&rope, &selection, |range| {
                            let cursor = range.cursor(text);
                            (cursor - edit_diff, cursor, Some((&word).into()))
                        });
                    TextCompletion {
                        transaction,
                        label: word.into(),
                        kind: Cow::Borrowed(COMPLETION_KIND),
                        documentation: None,
                    }
                })
                .collect();

            CompletionResponse {
                items: CompletionItems::Word(items),
                context: ResponseContext {
                    is_incomplete: false,
                    priority: 0,
                    savepoint,
                },
            }
        })
        .await
        .expect("word completion worker")
    };

    Some(future)
}

pub(super) fn retain_valid_completions(
    trigger: Trigger,
    doc: &Document,
    view_id: ViewId,
    items: &mut Vec<CompletionItem>,
) {
    if trigger.kind == TriggerKind::Manual {
        return;
    }

    let text = doc.text().slice(..);
    let cursor = doc.selection(view_id).primary().cursor(text);
    if text
        .get_char_at(cursor.saturating_sub(1))
        .is_some_and(|ch| ch.is_whitespace())
    {
        items.retain(|item| !matches!(item, CompletionItem::Word(_)));
    }
}
