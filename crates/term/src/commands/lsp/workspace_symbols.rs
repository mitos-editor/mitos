//! Lazy workspace locations for previews, navigation, and explicit quicklist export.

use super::*;
use crate::ui::picker::UpdateContext;
use std::sync::Arc;
use tokio::sync::oneshot;
use view::features::workspace_symbols::{WorkspaceSymbol, WorkspaceSymbolResolution};

mod source;

type Item = Arc<WorkspaceSymbol>;

pub(super) fn picker(cx: &mut Context) {
    let document = doc!(cx.editor).id();
    let source = match source::Symbols::new(cx.editor, document) {
        Ok(source) => source,
        Err(error) => {
            cx.editor.set_error(|| error.to_string());
            return;
        }
    };
    type Column = ui::PickerColumn<Item, SymbolPickerData>;
    let columns = [
        Column::new("kind", |item, data| data.kind_cell(item.kind))
            .with_prefix(|item, data| data.kind_icon(item.kind)),
        Column::new("name", |item, data| {
            data.name_span(&item.name, item.kind).into()
        })
        .without_filtering(),
        Column::new("container", |item, data| {
            data.container_cell(item.container_name.as_deref())
        }),
        Column::new("path", |item, data| symbol_path_cell(&item.uri, data)),
    ];
    let picker_data = SymbolPickerData {
        show_icons: cx.editor.config().icons,
        theme: cx.editor.theme.clone(),
    };
    let picker = Picker::new(
        cx.editor.redraw().clone(),
        columns,
        1,
        [],
        picker_data,
        move |cx, item: &Item, action| {
            if !item.is_current(cx.editor) {
                return;
            }
            if let Some(location) = item.location(cx.editor) {
                jump_to_location(cx.editor, location, action);
                return;
            }
            let request = match item.resolve(cx.editor) {
                Ok(request) => request,
                Err(error) => {
                    cx.editor.set_error(|| error.to_string());
                    return;
                }
            };
            let origin = request.jump_target(cx.editor);
            cx.jobs.callback(async move {
                let result = request.run().await;
                Ok(Callback::editor(move |editor| {
                    if !origin.is_current(editor) {
                        return;
                    }
                    match result {
                        Ok(Some(update)) => {
                            if let Some(item) = update.publish(editor)
                                && let Some(location) = item.location(editor)
                            {
                                jump_to_location(editor, location, action);
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            editor.set_error(|| format!("Cannot resolve workspace symbol: {error}"))
                        }
                    }
                }))
            });
        },
    )
    .with_preview(|editor, item| item.location(editor).and_then(location_to_file_location))
    .with_open_all_target(|editor, item| {
        item.is_current(editor)
            .then(|| item.uri.as_path().map(Into::into))
            .flatten()
    })
    .with_quicklist_batch(|cx, items, cancel| {
        let requests = items
            .into_iter()
            .map(|item| item.resolve(cx.editor))
            .collect::<anyhow::Result<Vec<_>>>();
        let requests = match requests {
            Ok(requests) => requests,
            Err(error) => {
                cx.editor.set_error(|| error.to_string());
                return;
            }
        };
        cx.jobs.callback(async move {
            let mut updates = Vec::with_capacity(requests.len());
            // Export is explicit; every matched item now needs an exact location.
            for request in requests {
                let Some(update) = event::cancelable_future(request.run(), &cancel)
                    .await
                    .transpose()?
                    .flatten()
                else {
                    return Ok(Callback::editor(|_| {}));
                };
                updates.push(update);
            }
            Ok(Callback::editor(move |editor| {
                if cancel.is_canceled() {
                    return;
                }
                let mut entries = Vec::with_capacity(updates.len());
                for update in updates {
                    let Some(item) = update.publish(editor) else {
                        return;
                    };
                    if let Some(entry) = item.location(editor).and_then(location_to_quicklist_entry)
                    {
                        entries.push(entry);
                    }
                }
                let count = entries.len();
                editor.replace_quicklist(entries);
                editor.set_status(format!("Quicklist populated with {count} entries"));
            }))
        });
    })
    .with_title("Workspace Symbols")
    .with_dynamic_source(source, cx.jobs)
    .with_item_key(|item| {
        (
            item.provider(),
            item.uri
                .to_url()
                .expect("workspace symbols have absolute URIs")
                .to_string(),
            item.name.clone(),
            serde_json::to_value(item.kind).expect("symbol kinds serialize as integers"),
            item.container_name.clone(),
        )
    })
    .truncate_start(false);
    cx.push_layer(Box::new(overlaid(picker)));
}

#[derive(Default)]
struct SelectedPreview {
    selected: Option<Item>,
    query: String,
    visible: bool,
    pending: Option<oneshot::Receiver<anyhow::Result<Option<WorkspaceSymbolResolution>>>>,
}

impl SelectedPreview {
    fn update(&mut self, cx: &mut UpdateContext<'_, Item>) {
        let changed = self.query != cx.query
            || self.visible != cx.preview_visible
            || self.selected.as_ref() != cx.selected;
        if changed || cx.resumed {
            cx.task.cancel();
            self.pending = None;
            self.selected = cx.selected.cloned();
            self.query = cx.query.into();
            self.visible = cx.preview_visible;
            if let Some(item) = cx.selected.filter(|_| cx.preview_visible)
                && item.query() == cx.source_query
                && item.location(cx.editor).is_none()
                && let Ok(request) = item.resolve(cx.editor)
            {
                let cancel = cx.task.restart();
                let redraw = cx.editor.redraw().on_drop();
                let (tx, rx) = oneshot::channel();
                self.pending = Some(rx);
                tokio::spawn(async move {
                    let _redraw = redraw;
                    if let Some(result) = event::cancelable_future(request.run(), cancel).await {
                        let _ = tx.send(result);
                    }
                });
            }
        }
        if let Some(rx) = &mut self.pending {
            match rx.try_recv() {
                Ok(Ok(Some(update))) => {
                    update.publish(cx.editor);
                    self.pending = None;
                }
                Ok(Err(error)) => {
                    log::info!("Workspace symbol preview unavailable: {error}");
                    self.pending = None;
                }
                Ok(Ok(None)) | Err(oneshot::error::TryRecvError::Closed) => {
                    self.pending = None;
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }
    }
}
