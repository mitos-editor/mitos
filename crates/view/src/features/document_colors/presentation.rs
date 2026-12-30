//! Resolve the available presentations for the color under the primary cursor.

use std::future::Future;

use anyhow::{anyhow, ensure, Context as _};
use event::TaskController;
use futures_util::{stream::FuturesOrdered, StreamExt};
use language_config::LanguageServerFeature;
use lsp_client::{lsp, util::pos_to_lsp_pos, OffsetEncoding};

use crate::{
    features::request::SelectionRequest, language_servers::edits::generate_transaction_from_edits,
    Document, Editor,
};

pub struct ColorPresentationContext {
    target: SelectionRequest,
    _task: TaskController,
}

impl ColorPresentationContext {
    fn document<'a>(&self, editor: &'a Editor) -> Option<&'a Document> {
        let (view, doc) = self.target.get(editor)?;
        (editor.tree.focus() == view.id && editor.config().lsp.enable).then_some(doc)
    }

    pub fn is_current(&self, editor: &Editor) -> bool {
        self.document(editor).is_some()
    }
}

pub struct ColorPresentations {
    pub items: Vec<lsp::ColorPresentation>,
    range: lsp::Range,
    encoding: OffsetEncoding,
}

impl ColorPresentations {
    pub fn apply(
        &self,
        editor: &mut Editor,
        context: &ColorPresentationContext,
        choice: &lsp::ColorPresentation,
    ) -> anyhow::Result<()> {
        let doc = context
            .document(editor)
            .ok_or_else(|| anyhow!("The color under the cursor has changed"))?;
        let main_edit = choice.text_edit.clone().unwrap_or_else(|| lsp::TextEdit {
            range: self.range,
            new_text: choice.label.clone(),
        });
        let edits = std::iter::once(main_edit)
            .chain(choice.additional_text_edits.iter().flatten().cloned())
            .collect();
        let transaction = generate_transaction_from_edits(doc.text(), edits, self.encoding)?;
        editor.apply_document_changes(doc.id(), doc.version(), transaction.changes())?;
        Ok(())
    }
}

pub fn request_color_presentations(
    editor: &Editor,
) -> anyhow::Result<(
    ColorPresentationContext,
    impl Future<Output = anyhow::Result<ColorPresentations>> + use<>,
)> {
    let (view, doc) = crate::current_ref!(editor);
    ensure!(editor.config().lsp.enable, "Language servers are disabled");
    ensure!(!doc.is_content_readonly(), "Buffer is read-only");
    let uri = doc.url().context("Buffer has no file path")?;
    let identifier = lsp::TextDocumentIdentifier::new(uri);
    let cursor = doc
        .selection(view.id)
        .primary()
        .cursor(doc.text().slice(..));
    let mut servers = Vec::new();
    // Request fresh ranges even when swatches are disabled or still being refreshed.
    let mut responses: FuturesOrdered<_> = doc
        .language_servers_with_feature(LanguageServerFeature::DocumentColors)
        .filter_map(|server| {
            let client = editor.language_servers.get_by_id(server.id())?.clone();
            let request = server.text_document_document_color(identifier.clone(), None)?;
            servers.push(server.id());
            let encoding = server.offset_encoding();
            let cursor = pos_to_lsp_pos(doc.text(), cursor, encoding);
            Some(async move { (client, encoding, cursor, request.await) })
        })
        .collect();
    ensure!(
        !responses.is_empty(),
        "No configured language server supports document colors"
    );
    let mut task = TaskController::new();
    let target = SelectionRequest::new(doc, view.id, task.restart(), servers);
    let context = ColorPresentationContext {
        target,
        _task: task,
    };

    Ok((context, async move {
        let mut last_error = None;
        while let Some((server, encoding, cursor, response)) = responses.next().await {
            let colors = match response {
                Ok(colors) => colors,
                Err(error) => {
                    log::error!("document color request failed: {error}");
                    last_error = Some(error);
                    continue;
                }
            };
            if let Some(color) = colors
                .into_iter()
                .find(|color| color.range.start <= cursor && cursor < color.range.end)
            {
                let range = color.range;
                let items = server.color_presentations(identifier, color).await?;
                ensure!(!items.is_empty(), "No color presentations available");
                return Ok(ColorPresentations {
                    items,
                    range,
                    encoding,
                });
            }
        }
        match last_error {
            Some(error) => Err(error.into()),
            None => Err(anyhow!("No color under the cursor")),
        }
    }))
}
