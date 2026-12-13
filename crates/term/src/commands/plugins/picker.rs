use std::sync::Arc;

use futures_util::{future::BoxFuture, FutureExt as _};
use plugins::{PickerAction, PickerItem};
use stdx::Url;
use view::{editor::PluginPicker, Editor};

use crate::{
    compositor::{Compositor, Context},
    job::{Callback, JobSender, Jobs},
    ui::{overlay::overlaid, picker::Injector, Picker, PickerColumn},
};

struct Source {
    picker: PluginPicker,
    jobs: JobSender,
}

pub(in crate::commands) fn open(
    compositor: &mut Compositor,
    cx: &mut Context,
    picker: PluginPicker,
) {
    let columns = [
        PickerColumn::hidden("query"),
        PickerColumn::new("result", |row: &PickerItem, _| row.label.as_str().into()),
        PickerColumn::new("detail", |row: &PickerItem, _| {
            row.detail.as_deref().unwrap_or_default().into()
        })
        .without_filtering(),
    ];
    let title = picker.title().to_owned();
    let selection = picker.clone();
    let picker = Picker::new(
        cx.editor.redraw().clone(),
        columns,
        0,
        [],
        Source {
            picker,
            jobs: cx.jobs.sender(),
        },
        move |cx, row, _| accept(cx.jobs, selection.clone(), row.id.clone()),
    )
    .with_title(title)
    .with_item_key(|row| row.id.clone())
    .with_dynamic_query(search, Some(250), cx.jobs);
    compositor.push(Box::new(overlaid(picker)));
}

fn search(
    query: &str,
    _editor: &mut Editor,
    source: Arc<Source>,
    injector: &Injector<PickerItem, Source>,
) -> BoxFuture<'static, anyhow::Result<()>> {
    let query = query.to_owned();
    let injector = injector.clone();
    async move {
        match source.picker.search(query).await {
            Ok(rows) if source.picker.is_active() => {
                for row in rows {
                    injector.push(row)?;
                }
                Ok(())
            }
            Ok(_) => Ok(()),
            Err(error) => {
                let message = format!("{}: {error:#}", source.picker.title());
                let check = injector.clone();
                let picker = source.picker.clone();
                source
                    .jobs
                    .send(move |_, cx| {
                        if picker.is_active() && !check.is_shutdown() {
                            cx.editor.set_error(|| message);
                        }
                    })
                    .await;
                Err(error)
            }
        }
    }
    .boxed()
}

fn accept(jobs: &mut Jobs, picker: PluginPicker, id: String) {
    jobs.callback(async move {
        let selection = picker.accept(id).await;
        Ok(Callback::ui(move |_, cx| {
            if !picker.is_active() {
                return;
            }
            match selection {
                Ok(Some(PickerAction::Message(message))) => cx.editor.set_status(message),
                Ok(Some(PickerAction::OpenUrl(value))) => match web_url(&value) {
                    Some(url) => cx.jobs.callback(crate::open_external_url_callback(url)),
                    None => cx
                        .editor
                        .set_error(|| "Plugin picker returned an invalid web URL"),
                },
                Ok(None) => (),
                Err(error) => cx
                    .editor
                    .set_error(|| format!("{}: {error:#}", picker.title())),
            }
        }))
    });
}

fn web_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    let (scheme, address) = value.split_once("://")?;
    let host = address.split(['/', '?', '#']).next()?;
    (matches!(scheme, "http" | "https")
        && !host.is_empty()
        && !host.contains('@')
        && !value.contains(char::is_whitespace))
    .then_some(url)
}
