//! Adapt plugin search results and selection actions to the terminal picker.

use std::sync::Arc;

use futures_util::{future::BoxFuture, FutureExt as _};
use plugins::{PickerAction, PickerItem, PickerTone};
use stdx::Url;
use theme::{Color, Style};
use tui::{
    layout::Constraint,
    text::{Line, Span},
    widgets::Cell,
};
use view::{editor::Action, features::plugins::PluginPicker, Editor};

use crate::{
    compositor::{Compositor, Context},
    job::{Callback, JobSender, Jobs},
    ui::{overlay::overlaid, picker::Injector, Picker, PickerColumn},
};

struct Source {
    picker: PluginPicker,
    jobs: JobSender,
    colors: DetailColors,
}

struct DetailColors {
    neutral: Option<Color>,
    info: Option<Color>,
    success: Option<Color>,
    warning: Option<Color>,
    error: Option<Color>,
}

fn details_cell<'a>(row: &'a PickerItem, source: &Source) -> Cell<'a> {
    let mut spans = Vec::new();
    for (index, detail) in row.details.iter().enumerate() {
        if index != 0 {
            spans.push(Span::raw(" · "));
        }
        let fg = match detail.tone {
            PickerTone::Neutral => source.colors.neutral,
            PickerTone::Info => source.colors.info,
            PickerTone::Success => source.colors.success,
            PickerTone::Warning => source.colors.warning,
            PickerTone::Error => source.colors.error,
        };
        spans.push(Span::styled(
            detail.text.as_str(),
            Style {
                fg,
                ..Style::default()
            },
        ));
    }
    Line::from(spans).into()
}

/// Let the plugin match the query and use the native picker for navigation and loading.
pub(in crate::commands) fn open(
    compositor: &mut Compositor,
    cx: &mut Context,
    picker: PluginPicker,
) {
    let items = picker.items();
    let dynamic = items.is_none();
    let columns = dynamic
        .then(|| PickerColumn::hidden("query"))
        .into_iter()
        .chain([
            PickerColumn::new("result", |row: &PickerItem, _| row.label.as_str().into())
                .with_width(Constraint::Min(10)),
            PickerColumn::new("detail", details_cell).without_filtering(),
        ]);
    let title = picker.title().to_owned();
    let selection = picker.clone();
    let theme = &cx.editor.theme;
    let colors = DetailColors {
        neutral: theme.get("ui.text.inactive").fg,
        info: theme.get("info").fg,
        success: theme.get("diff.plus").fg,
        warning: theme.get("warning").fg,
        error: theme.get("error").fg,
    };
    let picker = Picker::new(
        cx.editor.redraw().clone(),
        columns,
        0,
        items.unwrap_or_default(),
        Source {
            picker,
            jobs: cx.jobs.sender(),
            colors,
        },
        move |cx, row, action| accept(cx.jobs, selection.clone(), row.id.clone(), action),
    )
    .with_title(title)
    .truncate_start(false)
    .preserve_selection_colors()
    .with_item_key(|row| row.id.clone());
    let picker = if dynamic {
        picker.with_dynamic_query(search, Some(250), cx.jobs)
    } else {
        picker
    };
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

fn accept(jobs: &mut Jobs, picker: PluginPicker, id: String, action: Action) {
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
                Ok(Some(PickerAction::OpenFile(target))) => {
                    match cx.editor.open(target.path.as_ref(), action) {
                        Ok(id) if view::current_ref!(cx.editor).1.id() == id => {
                            if let Some(line) = target.line {
                                super::super::files::set_open_position(
                                    cx.editor,
                                    editor_core::Position::new(line as usize - 1, 0),
                                );
                            }
                        }
                        Ok(_) => (),
                        Err(error) => cx.editor.set_error(|| error.to_string()),
                    }
                }
                Ok(None) => (),
                Err(error) => cx
                    .editor
                    .set_error(|| format!("{}: {error:#}", picker.title())),
            }
        }))
    });
}

/// Allow plugins to open HTTP or HTTPS links with a host and without credentials.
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
