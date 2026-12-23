//! Plugin suggestions share the native edit, preview and acceptance path.
use super::{
    CompletionItems, CompletionResponse, CompletionSession, ResponseContext, TextCompletion,
};
use crate::{
    document::SavePoint, editing::completion::generate_transaction_from_completion_edit, Editor,
};
use std::sync::Arc;
use tokio::task::JoinSet;

pub(super) fn request(
    editor: &Editor,
    session: &mut CompletionSession,
    requests: &mut JoinSet<CompletionResponse>,
    savepoint: Arc<SavePoint>,
) {
    let (view, doc) = current_ref!(editor);
    let selection = doc.selection(view.id);
    if selection.len() > plugins::MAX_SELECTIONS {
        return;
    }
    for request in editor.plugin_completion_requests() {
        let index = session.plugin_providers.len();
        session.plugin_providers.push(request.provider.clone());
        let text = doc.text().clone();
        let selection = selection.clone();
        let replace = editor.config().completion.replace;
        let savepoint = savepoint.clone();
        requests.spawn(async move {
            let suggestions = match request.run().await {
                Ok(plugins::ProviderOutput::Completions(items)) => items,
                Ok(_) => unreachable!("validated plugin response"),
                Err(error) => {
                    log::warn!("plugin completion failed: {error:#}");
                    Vec::new()
                }
            };
            let items = suggestions
                .into_iter()
                .map(|item| {
                    let insert = item.insert_text.unwrap_or_else(|| item.label.clone());
                    TextCompletion {
                        transaction: generate_transaction_from_completion_edit(
                            &text, &selection, None, replace, insert,
                        ),
                        label: item.label.into(),
                        kind: item.kind.map_or("plugin".into(), Into::into),
                        documentation: item.documentation,
                    }
                })
                .collect();
            CompletionResponse {
                items: CompletionItems::Plugin(index, items),
                context: ResponseContext {
                    is_incomplete: false,
                    priority: 0,
                    savepoint,
                },
            }
        });
    }
}
