//! Adapt plugin search results and selection actions to the terminal picker.

use crate::{
    compositor::{DrawContext, EventResult},
    keymap::component::PickerItemAction,
    ui::picker::{scroll::PreviewScroll, PickerCallbackResult, PickerPreview, PreviewAction},
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};
use view::{
    graphics::Rect,
    quicklist::{QuicklistEntry, QuicklistPosition, QuicklistTarget},
};

use crate::commands::picker::PathStyleConfig;
use futures_util::{future::BoxFuture, FutureExt as _};
use plugins::{PickerAction, PickerLayout, PickerRow, PickerTone};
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
    marks: Arc<Mutex<HashSet<String>>>,
    picker: PluginPicker,
    jobs: JobSender,
    colors: DetailColors,
    locations: Option<LocationColumns>,
}

struct LocationColumns {
    paths: PathStyleConfig,
    messages: Arc<OnceLock<HashMap<String, Line<'static>>>>,
}

impl LocationColumns {
    fn new(cx: &mut Context, rows: &[PickerRow], language: Option<&str>) -> Self {
        let messages = Arc::new(OnceLock::new());
        if let Some(language) = language {
            let language = language.to_owned();
            let loader = cx.editor.syn_loader.load_full();
            let theme = cx.editor.theme.clone();
            let redraw = cx.editor.redraw().clone();
            let target = Arc::downgrade(&messages);
            let labels: Vec<_> = rows
                .iter()
                .map(|row| (row.id.clone(), row.label.clone()))
                .collect();
            // The picker works immediately. Compile the grammar and style its
            // labels once off the UI thread, without changing the matcher text.
            cx.jobs.spawn(async move {
                tokio::task::spawn_blocking(move || {
                    let mut lines = HashMap::new();
                    for (id, label) in labels {
                        if target.strong_count() == 0 {
                            return;
                        }
                        let text = crate::ui::highlighted_code_block(
                            &label,
                            &language,
                            Some(&theme),
                            &loader,
                            None,
                        );
                        if let Some(line) = text.lines.into_iter().next() {
                            lines.insert(id, line);
                        }
                    }
                    if let Some(target) = target.upgrade() {
                        let _ = target.set(lines);
                        redraw.request();
                    }
                })
                .await?;
                Ok(())
            });
        }
        Self {
            paths: PathStyleConfig::new(cx.editor),
            messages,
        }
    }
}

fn message_cell<'a>(row: &'a PickerRow, source: &'a Source) -> Cell<'a> {
    source
        .locations
        .as_ref()
        .and_then(|locations| locations.messages.get())
        .and_then(|lines| lines.get(&row.id))
        .cloned()
        .map(Cell::from)
        .unwrap_or_else(|| row.label.as_str().into())
}

fn path_cell<'a>(row: &'a PickerRow, source: &'a Source) -> Cell<'a> {
    let (Some(location), Some(columns), PickerLayout::Locations { root, .. }) =
        (&row.location, &source.locations, source.picker.layout())
    else {
        return Cell::default();
    };
    let path = Path::new(&location.path);
    columns.paths.stylize(
        Some(path.strip_prefix(root).unwrap_or(path)),
        location.line.map(|line| line as usize - 1),
    )
}

struct DetailColors {
    neutral: Option<Color>,
    info: Option<Color>,
    success: Option<Color>,
    warning: Option<Color>,
    error: Option<Color>,
}

fn details_cell<'a>(row: &'a PickerRow, source: &Source) -> Cell<'a> {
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

fn marked<'a>(row: &'a PickerRow, source: &'a Source) -> Option<Span<'a>> {
    source
        .marks
        .lock()
        .unwrap()
        .contains(&row.id)
        .then(|| Span::raw("✓ "))
}

fn column<const N: usize>(row: &PickerRow, _: &Source) -> Cell<'static> {
    row.cells.get(N).cloned().unwrap_or_default().into()
}

#[derive(Default)]
struct Preview {
    id: Option<String>,
    scroll: PreviewScroll,
}

impl PickerPreview<PickerRow> for Preview {
    fn cancel(&mut self) {
        *self = Self::default();
    }
    fn render(
        &mut self,
        row: Option<&PickerRow>,
        area: Rect,
        surface: &mut tui::buffer::Buffer,
        cx: &mut DrawContext,
    ) {
        let Some(row) = row else {
            return;
        };
        if self.id.as_ref() != Some(&row.id) {
            self.scroll.offset = 0;
            self.id = Some(row.id.clone());
        }
        let text = row.preview.as_deref().unwrap_or_default();
        self.scroll.update(area.height, text.lines().count());
        for (y, line) in (area.y..area.bottom()).zip(text.lines().skip(self.scroll.offset)) {
            surface.set_stringn(
                area.x,
                y,
                line,
                area.width.saturating_sub(1) as usize,
                cx.editor.theme.get("ui.text"),
            );
        }
        self.scroll.render(area, surface, &cx.editor.theme);
    }
    fn action(
        &mut self,
        _: Option<&PickerRow>,
        action: PreviewAction,
        _: &mut Context,
    ) -> EventResult {
        match action {
            PreviewAction::ScrollUp => self.scroll.scroll(false),
            PreviewAction::ScrollDown => self.scroll.scroll(true),
            _ => return EventResult::Ignored(None),
        }
        EventResult::Consumed(None)
    }
}

fn item_action(
    cx: &mut Context,
    row: Option<&PickerRow>,
    source: &Source,
    action: PickerItemAction,
) -> PickerCallbackResult<PickerRow, Source> {
    let Some(row) = row else {
        return PickerCallbackResult::KeepOpen;
    };
    match action {
        PickerItemAction::ToggleMark => {
            if row.location.is_none() {
                cx.editor.set_error(|| "Only file locations can be marked");
            } else {
                let mut marks = source.marks.lock().unwrap();
                if !marks.remove(&row.id) {
                    marks.insert(row.id.clone());
                }
                cx.editor.set_status(format!("{} marked", marks.len()));
            }
        }
        PickerItemAction::Actions if !row.actions.is_empty() => {
            let actions = row.actions.clone();
            let picker = source.picker.clone();
            return PickerCallbackResult::KeepOpenWithCallback(Box::new(move |compositor, cx| {
                let menu = Picker::new(
                    cx.editor.redraw().clone(),
                    [PickerColumn::new(
                        "action",
                        |item: &(String, PickerAction), _: &()| item.0.as_str().into(),
                    )],
                    0,
                    actions,
                    (),
                    move |cx, item, action| {
                        let picker = picker.clone();
                        let selected = item.1.clone();
                        cx.jobs.callback(async move {
                            let selection = picker.resolve(Some(selected)).await;
                            Ok(apply(picker, selection, action))
                        });
                    },
                )
                .with_title("Actions");
                compositor.push(Box::new(overlaid(menu)));
            }));
        }
        _ => (),
    }
    PickerCallbackResult::KeepOpen
}

/// Let the plugin match the query and use the native picker for navigation and loading.
pub(in crate::commands) fn open(
    compositor: &mut Compositor,
    cx: &mut Context,
    picker: PluginPicker,
) {
    let items = picker.items();
    let dynamic = items.is_none();
    let locations = match picker.layout() {
        PickerLayout::Locations { language, .. } => Some(LocationColumns::new(
            cx,
            items.as_deref().unwrap_or_default(),
            language.as_deref(),
        )),
        PickerLayout::Standard => None,
    };
    let file_preview = locations.is_some();
    let mut columns = Vec::new();
    if file_preview {
        columns.push(PickerColumn::new("kind", details_cell).with_prefix(marked));
        columns.push(PickerColumn::new("message", message_cell).with_width(Constraint::Min(10)));
        columns.push(PickerColumn::new("path", path_cell).with_width(Constraint::Percentage(35)));
    } else {
        if dynamic {
            columns.push(PickerColumn::hidden("query"));
        }
        columns.push(
            PickerColumn::new("result", |row: &PickerRow, _| row.label.as_str().into())
                .with_width(Constraint::Min(10))
                .with_prefix(marked),
        );
        for (name, format) in picker.columns().iter().zip([
            column::<0> as fn(&PickerRow, &Source) -> Cell<'static>,
            column::<1>,
            column::<2>,
        ]) {
            columns.push(PickerColumn::new(name.as_str(), format));
        }
        columns.push(PickerColumn::new("detail", details_cell).without_filtering());
    }
    let preview = picker.preview();
    let marks = Arc::new(Mutex::new(HashSet::new()));
    let export = picker.clone();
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
        usize::from(file_preview),
        items.unwrap_or_default(),
        Source {
            picker,
            marks: marks.clone(),
            jobs: cx.jobs.sender(),
            colors,
            locations,
        },
        move |cx, row, action| accept(cx.jobs, selection.clone(), row.id.clone(), action),
    )
    .with_item_data_actions(|maps| &maps.plugin_picker, item_action)
    .with_quicklist_batch(move |cx, rows, cancel| {
        let picker = export.clone();
        let files = {
            let marks = marks.lock().unwrap();
            rows.into_iter()
                .filter(|row| marks.is_empty() || marks.contains(&row.id))
                .filter_map(|row| row.location.clone())
                .collect::<Vec<_>>()
        };
        if files.is_empty() {
            cx.editor.set_error(|| "No matching file locations");
            return;
        }
        cx.jobs.callback(async move {
            let mut entries = Vec::new();
            for file in files {
                if cancel.is_canceled() {
                    break;
                }
                if let Some(PickerAction::OpenFile(file)) =
                    picker.resolve(Some(PickerAction::OpenFile(file))).await?
                {
                    let start = file.line.unwrap_or(1) as usize - 1;
                    entries.push(QuicklistEntry {
                        target: QuicklistTarget::Path(file.path.into()),
                        position: QuicklistPosition::LineRange { start, end: start },
                    });
                }
            }
            Ok(Callback::editor(move |editor| {
                if !cancel.is_canceled() && picker.is_active() {
                    editor.replace_quicklist(entries);
                }
            }))
        });
    })
    .with_title(title)
    .truncate_start(false)
    .preserve_selection_colors()
    .with_item_key(|row| row.id.clone());
    let picker = if file_preview {
        picker.with_preview(|_, row| {
            let location = row.location.as_ref()?;
            let line = location.line.map(|line| line as usize - 1);
            Some((
                Path::new(&location.path).into(),
                line.map(|line| (line, line)),
            ))
        })
    } else if preview {
        picker.with_custom_preview(Preview::default())
    } else {
        picker
    };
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
    injector: &Injector<PickerRow, Source>,
) -> BoxFuture<'static, anyhow::Result<()>> {
    let query = query.to_owned();
    let injector = injector.clone();
    async move {
        let mut ids = HashSet::new();
        source.marks.lock().unwrap().clear();
        for page in 0..8 {
            if injector.is_shutdown() {
                break;
            }
            match source.picker.search(query.clone(), page).await {
                Ok((rows, more)) if source.picker.is_active() => {
                    for row in rows {
                        anyhow::ensure!(
                            ids.insert(row.id.clone()),
                            "duplicate picker ID across pages"
                        );
                        injector.push(row)?;
                    }
                    if !more {
                        break;
                    }
                }
                Ok(_) => break,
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
                    return Err(error);
                }
            }
        }
        Ok(())
    }
    .boxed()
}

fn accept(jobs: &mut Jobs, picker: PluginPicker, id: String, action: Action) {
    jobs.callback(async move {
        let selection = picker.accept(id).await;
        Ok(apply(picker, selection, action))
    });
}

fn apply(
    picker: PluginPicker,
    selection: anyhow::Result<Option<PickerAction>>,
    action: Action,
) -> Callback {
    Callback::ui(move |_, cx| {
        if !picker.is_active() {
            return;
        }
        match selection {
            Ok(Some(PickerAction::Message(message))) => cx.editor.set_status(message),
            Ok(Some(PickerAction::Copy(text))) => {
                match cx.editor.registers.write('+', vec![text]) {
                    Ok(()) => cx.editor.set_status("Copied to clipboard"),
                    Err(error) => cx.editor.set_error(|| error.to_string()),
                }
            }
            Ok(Some(PickerAction::OpenUrl(value))) => match plugins::web_url(&value) {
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
    })
}
