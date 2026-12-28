//! File picker columns, initial scan and live refresh.
use crate::ui::{icon_span, Picker, PickerColumn};
use std::{error::Error, path::PathBuf, sync::Arc};
use theme::{icons::ICONS, Theme};
use tui::text::{Line, Span};
use view::Editor;

#[derive(Debug)]
pub struct FilePickerData {
    pub(super) root: PathBuf,
    pub(super) theme: Arc<Theme>,
    pub(super) icons: bool,
    pub(super) files: Arc<std::sync::Mutex<crate::files::FilePickerCache>>,
}
type FilePicker = Picker<PathBuf, FilePickerData>;

pub fn file_picker(editor: &Editor, root: PathBuf) -> FilePicker {
    let config = editor.config();
    let files = Arc::new(std::sync::Mutex::new(crate::files::FilePickerCache::new(
        editor,
    )));
    let data = FilePickerData {
        root: root.clone(),
        theme: Arc::new(editor.theme.clone()),
        icons: config.icons,
        files: files.clone(),
    };
    let initial_config = config.file_picker.clone();

    let columns = [
        PickerColumn::new("path", |item: &PathBuf, data: &FilePickerData| {
            let theme = data.theme.as_ref();
            let path = item.strip_prefix(&data.root).unwrap_or(item);
            let mut spans = Vec::with_capacity(4);

            if let Some(dirs) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                let directory_style = theme.get("ui.text.directory");
                spans.extend([
                    Span::styled(dirs.to_string_lossy(), directory_style),
                    Span::styled(std::path::MAIN_SEPARATOR_STR, directory_style),
                ]);
            }
            let filename = path
                .file_name()
                .expect("normalized paths can't end in `..`")
                .to_string_lossy();
            spans.push(Span::raw(filename));
            Line::from(spans).into()
        })
        .with_prefix(|item, data| {
            data.icons.then(|| ICONS.fs().file()).map(|file| {
                icon_span(
                    file.get_with_style_or_default(item, &data.theme)
                        .with_no_left_padding(),
                )
            })
        }),
    ];
    let picker = Picker::new(
        editor.redraw().clone(),
        columns,
        0,
        [],
        data,
        move |cx, path: &PathBuf, action| {
            if let Err(err) = cx.editor.open(path, action) {
                cx.editor.set_error(|| {
                    if let Some(err) = err.source() {
                        format!("{}", err)
                    } else {
                        format!("unable to open \"{}\"", path.display())
                    }
                });
            }
        },
    )
    .with_title("Files")
    .with_preview(|_editor, path| Some((path.as_path().into(), None)))
    .with_file_updates(
        editor,
        |data| &data.root,
        |_, editor, data, cancel| {
            let config = editor.config();
            let poll = &config.files.reload.poll;
            let interval = poll
                .enable
                .then(|| std::time::Duration::from_millis(poll.interval.max(100)));
            let config = config.file_picker.clone();
            Box::pin(async move {
                Ok(tokio::task::spawn_blocking(move || {
                    data.files
                        .lock()
                        .unwrap()
                        .refresh(&data.root, &config, interval, || cancel.is_canceled())
                })
                .await?)
            })
        },
        Default::default(),
    )
    .with_item_key(|path| path.clone());
    let injector = picker.injector();
    tokio::task::spawn_blocking(move || {
        let complete = files.lock().unwrap().initial(
            &root,
            &initial_config,
            || injector.is_shutdown(),
            |path| injector.push(path.to_owned()).is_ok(),
        );
        if complete {
            injector.complete();
        } else {
            injector.pause();
        }
    });
    picker
}
