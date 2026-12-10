//! File links, file pickers, and document open/save/reload commands.

use crate::{
    commands::context::Context,
    job::{self, Callback},
    ui::{self, overlay::overlaid},
};
use std::{io::Read, path::PathBuf};
use stdx::Url;
use view::{editor::Action, Editor};
use workspace::ResolvedWorkspace;

fn recent_files_picker(
    editor: &mut Editor,
) -> ui::Picker<(PathBuf, usize), super::picker::PathStyleConfig> {
    use super::picker::PathStyleConfig;

    let items = editor
        .recent_files()
        .into_iter()
        .filter(|(path, _)| path.is_file());
    let columns = [ui::PickerColumn::new(
        "path",
        |(path, line): &(PathBuf, usize), config: &PathStyleConfig| {
            config.stylize(Some(path), Some(*line))
        },
    )
    .with_prefix(|(path, _), config| config.icon(Some(path)))];
    ui::Picker::new(
        editor.redraw().clone(),
        columns,
        0,
        items,
        PathStyleConfig::new(editor),
        |cx, (path, _), action| {
            if !path.is_file() {
                cx.editor
                    .set_error(|| format!("File no longer exists: {}", path.display()));
            } else if let Err(error) = cx.editor.open(path, action) {
                cx.editor.set_error(|| error.to_string());
            }
        },
    )
    .with_title("Recent files")
    .with_preview(|_, (path, line)| Some((path.as_path().into(), Some((*line, *line)))))
}

pub(super) fn pick_recent_files(cx: &mut Context) {
    let picker = recent_files_picker(cx.editor);
    cx.push_layer(Box::new(overlaid(picker)));
}

pub(super) fn goto_file(cx: &mut Context) {
    goto_file_impl(cx, Action::Replace);
}

pub(super) fn goto_file_hsplit(cx: &mut Context) {
    goto_file_impl(cx, Action::HorizontalSplit);
}

pub(super) fn goto_file_vsplit(cx: &mut Context) {
    goto_file_impl(cx, Action::VerticalSplit);
}

/// Follow cached document links or literal paths at the current selections.
fn goto_file_impl(cx: &mut Context, action: Action) {
    use view::features::document_links::{prepare_navigation, FileNavigation};

    match prepare_navigation(cx.editor) {
        FileNavigation::Ready(update) => {
            for layer in open_navigation_targets(cx.editor, &cx.jobs.sender(), update, action) {
                cx.push_layer(layer);
            }
        }
        FileNavigation::Pending(task) => {
            let jobs = cx.jobs.sender();
            cx.jobs.callback(async move {
                let update = task.run().await;
                Ok(Callback::ui(move |compositor, cx| {
                    let editor = &mut *cx.editor;
                    for layer in open_navigation_targets(editor, &jobs, update, action) {
                        compositor.push(layer);
                    }
                }))
            });
        }
    }
}

fn open_navigation_targets(
    editor: &mut Editor,
    jobs: &job::JobSender,
    update: view::features::document_links::FileNavigationUpdate,
    action: Action,
) -> Vec<Box<dyn crate::compositor::Component>> {
    update
        .into_targets(editor)
        .into_iter()
        .flatten()
        .filter_map(|target| open_navigation_target(editor, jobs, target, action))
        .collect()
}

/// One opening policy for immediate targets and queued link resolutions.
fn open_navigation_target(
    editor: &mut Editor,
    jobs: &job::JobSender,
    target: view::features::document_links::NavigationTarget,
    action: Action,
) -> Option<Box<dyn crate::compositor::Component>> {
    use view::features::document_links::NavigationTarget;

    let (path, open_binary_externally) = match target {
        NavigationTarget::Location {
            uri,
            range,
            offset_encoding,
        } => {
            let Ok(path) = uri.to_file_path() else {
                editor.set_error(|| {
                    format!(
                        "Cannot open related location with URI scheme '{}': {uri}",
                        uri.scheme()
                    )
                });
                return None;
            };
            let (view, doc) = current!(editor);
            let origin_view = view.id;
            let origin = (doc.id(), doc.selection(view.id).clone());
            super::navigation::push_jump(view, doc);
            super::lsp::jump_to_position(editor, &path, range, offset_encoding, action);
            let focused = editor.tree.focus();
            if focused != origin_view {
                let doc = editor.documents.get(&origin.0).unwrap();
                editor.tree.get_mut(focused).push_jump(doc, origin);
            }
            return None;
        }
        NavigationTarget::Path(path) => (path, false),
        NavigationTarget::Url(url) if url.scheme().eq_ignore_ascii_case("file") => {
            match url.to_file_path() {
                Ok(path) => (path, true),
                Err(()) => {
                    editor.set_error(|| format!("Invalid file URL: {url}"));
                    return None;
                }
            }
        }
        NavigationTarget::Url(url) => {
            launch_url(jobs, url);
            return None;
        }
    };
    if path.is_dir() {
        return Some(Box::new(overlaid(ui::file_picker(editor, path))));
    }
    let binary = open_binary_externally
        && std::fs::File::open(&path)
            .and_then(|file| {
                let mut prefix = Vec::new();
                file.take(1024).read_to_end(&mut prefix)?;
                Ok(crate::is_binary(&prefix))
            })
            .unwrap_or(false);
    if binary {
        match Url::from_file_path(stdx::path::canonicalize(&path)) {
            Ok(url) => launch_url(jobs, url),
            Err(()) => editor.set_error(|| format!("Invalid file path: {}", path.display())),
        }
    } else if let Err(error) = editor.open(&path, action) {
        editor.set_error(|| format!("Open file failed: {error}"));
    }
    None
}

fn launch_url(jobs: &job::JobSender, url: Url) {
    let jobs = jobs.clone();
    tokio::spawn(async move {
        match crate::open_external_url_callback(url).await {
            Ok(callback) => jobs.send_callback(callback).await,
            Err(error) => {
                jobs.send(move |_, cx| cx.editor.set_error(|| error.to_string()))
                    .await
            }
        }
    });
}

#[derive(Clone, Copy)]
enum Directory {
    Workspace,
    Buffer,
    Current,
}

fn browse_directory(cx: &mut Context, source: Directory, explorer: bool) {
    let kind = if explorer {
        "file explorer"
    } else {
        "file picker"
    };
    let (path, error) = match source {
        Directory::Workspace => (
            ResolvedWorkspace::current().into_root(),
            "Workspace directory does not exist",
        ),
        Directory::Current => (
            stdx::env::current_working_dir(),
            "Current working directory does not exist",
        ),
        Directory::Buffer => {
            match doc!(cx.editor).path().and_then(|path| path.parent()) {
                Some(path) => (path.to_owned(), "Current working directory does not exist"),
                None => {
                    let cwd = stdx::env::current_working_dir();
                    if !cwd.exists() {
                        cx.editor.set_error(|| "Current buffer has no parent and current working directory does not exist");
                        return;
                    }
                    cx.editor.set_error(|| format!("Current buffer has no parent, opening {kind} in current working directory"));
                    (cwd, "Current working directory does not exist")
                }
            }
        }
    };
    // A saved buffer's directory follows the widget's existing opening policy.
    if !matches!(source, Directory::Buffer) && !path.exists() {
        cx.editor.set_error(|| error);
        return;
    }
    if explorer {
        if let Ok(picker) = ui::file_explorer(path, cx.editor) {
            cx.push_layer(Box::new(overlaid(picker)));
        }
    } else {
        cx.push_layer(Box::new(overlaid(ui::file_picker(cx.editor, path))));
    }
}

pub(super) fn file_picker(cx: &mut Context) {
    browse_directory(cx, Directory::Workspace, false);
}
pub(super) fn file_picker_in_current_buffer_directory(cx: &mut Context) {
    browse_directory(cx, Directory::Buffer, false);
}
pub(super) fn file_picker_in_current_directory(cx: &mut Context) {
    browse_directory(cx, Directory::Current, false);
}
pub(super) fn file_explorer(cx: &mut Context) {
    browse_directory(cx, Directory::Workspace, true);
}
pub(super) fn file_explorer_in_current_buffer_directory(cx: &mut Context) {
    browse_directory(cx, Directory::Buffer, true);
}
pub(super) fn file_explorer_in_current_directory(cx: &mut Context) {
    browse_directory(cx, Directory::Current, true);
}

pub(super) mod typed {
    //! Typable files commands.

    use stdx::rope::RopeExt;
    use view::save::{self, WriteAllOptions, WriteOptions};

    use crate::{
        commands::{
            buffers::typed::{buffer_close_by_ids_impl, buffer_gather_paths_impl},
            catalog::{WRITE_NO_CODE_ACTIONS_FLAG, WRITE_NO_FORMAT_FLAG},
        },
        compositor,
        ui::{self, overlay::overlaid},
    };
    use ::command_line::Args;
    use anyhow::{anyhow, bail, ensure, Context as _};
    use editor_core::{
        encoding, graphemes,
        indent::{IndentStyle, MAX_INDENT},
        pos_at_coords, LineEnding, Selection, Tendril, Transaction,
    };
    use std::{
        fmt::Write,
        io::BufReader,
        path::{Path, PathBuf},
    };
    use text_io::read_to_string;
    use view::{align_view, document::DEFAULT_LANGUAGE_NAME, editor::Action, Align, Editor};

    #[cold]
    pub(in crate::commands) fn open(
        cx: &mut compositor::Context,
        args: Args,
        complete: compositor::Callback,
    ) -> anyhow::Result<compositor::Callback> {
        open_impl(cx, args, Action::Replace, complete)
    }

    pub(in crate::commands) fn recent_files(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<compositor::Callback> {
        let picker = super::recent_files_picker(cx.editor);
        Ok(Box::new(move |compositor, _| {
            compositor.push(Box::new(overlaid(picker)))
        }))
    }

    pub(in crate::commands) fn open_impl(
        cx: &mut compositor::Context,
        args: Args,
        action: Action,
        complete: compositor::Callback,
    ) -> anyhow::Result<compositor::Callback> {
        let paths: Vec<_> = args
            .into_iter()
            .map(|arg| {
                let (path, position) = crate::args::parse_file(&arg);
                let path = stdx::path::canonicalize(path);
                let open = cx.editor.document_id_by_path(&path).is_some();
                (path, position, open)
            })
            .collect();
        if paths.is_empty() {
            return Ok(complete);
        }

        enum Target {
            Directory(PathBuf),
            OpenBuffer(PathBuf),
            File(Box<view::editor::LoadedFile>),
        }

        let (origin, document) = view::current_ref!(cx.editor);
        let (origin, binding, document) = (origin.id, origin.binding_revision(), document.id());
        let loader = cx.editor.file_loader();
        let slots = cx.jobs.file_read_slots.clone();
        let activity = cx.editor.start_activity("Opening", Some(document));
        let pending = ui::Pending::for_activity(
            "file-open",
            cx.editor.redraw().clone(),
            activity,
            move |cancel| async move {
                let slot = slots.acquire_owned().await?;
                let (send, receive) = tokio::sync::oneshot::channel();
                // A filesystem call can remain blocked after cancellation. A
                // detached reader lets the event loop and process still exit.
                std::thread::Builder::new()
                    .name("file-open".into())
                    .spawn(move || {
                        let _slot = slot;
                        let mut loaded = Vec::new();
                        for (path, position, open) in paths {
                            if cancel.is_canceled() {
                                break;
                            }
                            let target = if open {
                                Ok(Target::OpenBuffer(path))
                            } else if path.is_dir() {
                                Ok(Target::Directory(path))
                            } else {
                                loader
                                    .load(&path, &cancel)
                                    .map(|file| Target::File(Box::new(file)))
                            };
                            let stop = target.is_err();
                            loaded.push((position, target));
                            if stop {
                                break;
                            }
                        }
                        let _ = send.send(loaded);
                    })?;
                Ok::<_, anyhow::Error>(receive.await?)
            },
            move |compositor, cx, loaded| {
                let editor = &mut *cx.editor;
                if editor.tree.focus() != origin
                    || editor
                        .tree
                        .try_get(origin)
                        .is_none_or(|view| view.binding_revision() != binding)
                {
                    return false;
                }
                let result = (|| -> anyhow::Result<()> {
                    for (position, target) in loaded? {
                        match target? {
                            Target::Directory(path) => {
                                let picker =
                                    ui::file_picker(editor, path).with_default_action(action);
                                compositor.push(Box::new(overlaid(picker)));
                                continue;
                            }
                            Target::OpenBuffer(path) => {
                                let id = editor.document_id_by_path(&path).ok_or_else(|| {
                                    anyhow!("The requested buffer was closed while opening files")
                                })?;
                                editor.switch(id, action);
                            }
                            Target::File(file) => {
                                editor.finish_file_open(*file, action)?;
                            }
                        }
                        if let Some(position) = position {
                            let (view, doc) = view::current!(editor);
                            let position = pos_at_coords(doc.text().slice(..), position, true);
                            doc.set_open_selection(view.id, Selection::point(position));
                            align_view(doc, view, Align::Center);
                        }
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    editor.set_error(|| error.to_string());
                    return false;
                }
                complete(compositor, cx);
                true
            },
        );
        Ok(Box::new(move |compositor, _| {
            compositor.replace_or_push("file-open", pending);
        }))
    }

    pub(in crate::commands) fn write_options(args: &Args, force: bool) -> WriteOptions {
        WriteOptions {
            force,
            auto_format: !args.has_flag(WRITE_NO_FORMAT_FLAG.name),
            code_actions: !args.has_flag(WRITE_NO_CODE_ACTIONS_FLAG.name),
        }
    }

    pub(in crate::commands) fn write_all_options(
        args: &Args,
        force: bool,
        write_scratch: bool,
    ) -> WriteAllOptions {
        let options = write_options(args, force);
        WriteAllOptions {
            force: options.force,
            write_scratch,
            auto_format: options.auto_format,
            code_actions: options.code_actions,
        }
    }

    pub(in crate::commands) fn write_impl(
        cx: &mut compositor::Context,
        path: Option<&str>,
        options: WriteOptions,
    ) -> anyhow::Result<()> {
        let (view, doc) = current!(cx.editor);
        let (doc_id, view_id) = (doc.id(), view.id);
        let request = save::prepare(
            cx.editor,
            doc_id,
            Some(view_id),
            path.map(Into::into),
            options,
        )?;
        Ok(cx.editor.submit_save(request)?)
    }

    #[cold]
    pub(in crate::commands) fn write<const FORCE: bool>(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        write_impl(cx, args.first(), write_options(&args, FORCE))
    }

    #[cold]
    pub(in crate::commands) fn write_buffer_close<const FORCE: bool>(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        write_impl(cx, args.first(), write_options(&args, FORCE))?;

        let document_ids = buffer_gather_paths_impl(cx.editor, args);
        buffer_close_by_ids_impl(cx, &document_ids, false)
    }

    #[cold]
    pub(in crate::commands) fn new_file(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        cx.editor.new_file(Action::Replace);

        Ok(())
    }

    #[cold]
    pub(in crate::commands) fn set_indent_style(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        use IndentStyle::*;

        // If no argument, report current indent style.
        if args.is_empty() {
            let style = doc!(cx.editor).indent_style;
            cx.editor.set_status(match style {
                Tabs => "tabs".to_owned(),
                Spaces(1) => "1 space".to_owned(),
                Spaces(n) => format!("{} spaces", n),
            });
            return Ok(());
        }

        // Attempt to parse argument as an indent style.
        let style = match args.first() {
            Some(arg) if "tabs".starts_with(&arg.to_lowercase()) => Some(Tabs),
            Some("0") => Some(Tabs),
            Some(arg) => arg
                .parse::<u8>()
                .ok()
                .filter(|n| (1..=MAX_INDENT).contains(n))
                .map(Spaces),
            _ => None,
        };

        let style = style.context("invalid indent style")?;
        let id = doc!(cx.editor).id();
        cx.editor.set_document_indent_style(id, style)?;

        Ok(())
    }

    /// Sets or reports the current document's line ending setting.
    #[cold]
    pub(in crate::commands) fn set_line_ending(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        use LineEnding::*;

        // If no argument, report current line ending setting.
        if args.is_empty() {
            let line_ending = doc!(cx.editor).line_ending;
            cx.editor.set_status(match line_ending {
                Crlf => "crlf",
                LF => "line feed",
                #[cfg(feature = "unicode-lines")]
                FF => "form feed",
                #[cfg(feature = "unicode-lines")]
                CR => "carriage return",
                #[cfg(feature = "unicode-lines")]
                Nel => "next line",

                // These should never be a document's default line ending.
                #[cfg(feature = "unicode-lines")]
                VT | LS | PS => "error",
            });

            return Ok(());
        }

        let arg = args
            .first()
            .context("argument missing")?
            .to_ascii_lowercase();

        // Attempt to parse argument as a line ending.
        let line_ending = match arg {
            arg if arg.starts_with("crlf") => Crlf,
            arg if arg.starts_with("lf") => LF,
            #[cfg(feature = "unicode-lines")]
            arg if arg.starts_with("cr") => CR,
            #[cfg(feature = "unicode-lines")]
            arg if arg.starts_with("ff") => FF,
            #[cfg(feature = "unicode-lines")]
            arg if arg.starts_with("nel") => Nel,
            _ => bail!("invalid line ending"),
        };
        cx.editor.set_line_ending(line_ending)?;

        Ok(())
    }

    pub fn write_all_impl(editor: &mut Editor, options: WriteAllOptions) -> anyhow::Result<()> {
        save::save_all(editor, options, |editor, request| {
            Ok(editor.submit_save(request)?)
        })
    }

    #[cold]
    pub(in crate::commands) fn write_all<const FORCE: bool>(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        write_all_impl(cx.editor, write_all_options(&args, FORCE, true))
    }

    /// Sets the [`view::Document`]'s encoding..
    #[cold]
    pub(in crate::commands) fn set_encoding(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        let doc = doc_mut!(cx.editor);
        if let Some(label) = args.first() {
            doc.set_encoding(label)
        } else {
            let encoding = doc.encoding().name().to_owned();
            cx.editor.set_status(encoding);
            Ok(())
        }
    }

    /// Shows info about the character under the primary cursor.
    #[cold]
    pub(in crate::commands) fn get_character_info(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        let (view, doc) = current_ref!(cx.editor);
        let text = doc.text().slice(..);

        let grapheme_start = doc.selection(view.id).primary().cursor(text);
        let grapheme_end = graphemes::next_grapheme_boundary(text, grapheme_start);

        if grapheme_start == grapheme_end {
            return Ok(());
        }

        let grapheme = text.slice_chars(grapheme_start..grapheme_end).to_string();
        let encoding = doc.encoding();

        let printable = grapheme.chars().fold(String::new(), |mut s, c| {
            match c {
                '\0' => s.push_str("\\0"),
                '\t' => s.push_str("\\t"),
                '\n' => s.push_str("\\n"),
                '\r' => s.push_str("\\r"),
                _ => s.push(c),
            }

            s
        });

        // Convert to Unicode codepoints if in UTF-8
        let unicode = if encoding == encoding::UTF_8 {
            let mut unicode = " (".to_owned();

            for (i, char) in grapheme.chars().enumerate() {
                if i != 0 {
                    unicode.push(' ');
                }

                unicode.push_str("U+");

                let codepoint: u32 = if char.is_ascii() {
                    char.into()
                } else {
                    // Not ascii means it will be multi-byte, so strip out the extra
                    // bits that encode the length & mark continuation bytes

                    let s = String::from(char);
                    let bytes = s.as_bytes();

                    // First byte starts with 2-4 ones then a zero, so strip those off
                    let first = bytes[0];
                    let codepoint = first & (0xFF >> (first.leading_ones() + 1));
                    let mut codepoint = u32::from(codepoint);

                    // Following bytes start with 10
                    for byte in bytes.iter().skip(1) {
                        codepoint <<= 6;
                        codepoint += u32::from(*byte) & 0x3F;
                    }

                    codepoint
                };

                write!(unicode, "{codepoint:0>4x}").unwrap();
            }

            unicode.push(')');
            unicode
        } else {
            String::new()
        };

        // Give the decimal value for ascii characters
        let dec = if encoding.is_ascii_compatible() && grapheme.len() == 1 {
            format!(" Dec {}", grapheme.as_bytes()[0])
        } else {
            String::new()
        };

        let hex = {
            let mut encoder = encoding.new_encoder();
            let max_encoded_len = encoder
                .max_buffer_length_from_utf8_without_replacement(grapheme.len())
                .unwrap();
            let mut bytes = Vec::with_capacity(max_encoded_len);
            let mut current_byte = 0;
            let mut hex = String::new();

            for (i, char) in grapheme.chars().enumerate() {
                if i != 0 {
                    hex.push_str(" +");
                }

                let (result, _input_bytes_read) = encoder
                    .encode_from_utf8_to_vec_without_replacement(
                        &char.to_string(),
                        &mut bytes,
                        true,
                    );

                if let encoding::EncoderResult::Unmappable(char) = result {
                    bail!("{char:?} cannot be mapped to {}", encoding.name());
                }

                for byte in &bytes[current_byte..] {
                    write!(hex, " {byte:0>2x}").unwrap();
                }

                current_byte = bytes.len();
            }

            hex
        };

        let category = grapheme
            .chars()
            .map(|character| {
                editor_core::unicode::category::get_general_category(character).abbreviation()
            })
            .collect::<Vec<_>>()
            .join(" + ");
        cx.editor.set_status(format!(
            "\"{printable}\"{unicode}{dec} Hex{hex} Cat {category}"
        ));

        Ok(())
    }

    /// Reload the [`view::Document`] from its source file.
    #[cold]
    pub(in crate::commands) fn reload(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        let id = current_ref!(cx.editor).1.id();
        cx.editor.reload_document(id)?;
        Ok(())
    }

    #[cold]
    pub(in crate::commands) fn force_reload(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        let id = current_ref!(cx.editor).1.id();
        cx.editor.force_reload_document(id)?;
        Ok(())
    }

    #[cold]
    pub(in crate::commands) fn force_reload_all(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        reload_all_impl(cx, true)
    }

    #[cold]
    pub(in crate::commands) fn reload_all(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        reload_all_impl(cx, false)
    }

    fn reload_all_impl(cx: &mut compositor::Context, force: bool) -> anyhow::Result<()> {
        let documents: Vec<_> = cx
            .editor
            .documents
            .iter()
            .filter_map(|(&id, doc)| (!doc.is_content_readonly()).then_some(id))
            .collect();
        for id in documents {
            let result = if force {
                cx.editor.force_reload_document(id)
            } else {
                cx.editor.reload_document(id)
            };
            if let Err(error) = result {
                cx.editor.set_error(|| error.to_string());
                continue;
            }
        }

        Ok(())
    }

    /// Update the [`view::Document`] if it has been modified.
    #[cold]
    pub(in crate::commands) fn update(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        let (_view, doc) = current!(cx.editor);
        if doc.is_modified() {
            write_impl(cx, None, write_options(&args, false))
        } else {
            Ok(())
        }
    }

    #[cold]
    pub(in crate::commands) fn tutor(
        cx: &mut compositor::Context,
        _args: Args,
    ) -> anyhow::Result<()> {
        let path = loader::runtime_file(Path::new("tutor"));
        cx.editor.open_scratch(&path, Action::Replace)?;
        Ok(())
    }

    /// Change the language of the current buffer at runtime.
    #[cold]
    pub(in crate::commands) fn language(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        if args.is_empty() {
            let doc = doc!(cx.editor);
            let language = &doc.language_name().unwrap_or(DEFAULT_LANGUAGE_NAME);
            cx.editor.set_status(language.to_string());
            return Ok(());
        }

        let id = doc!(cx.editor).id();
        let language = (&args[0] != DEFAULT_LANGUAGE_NAME).then_some(args[0].as_ref());
        cx.editor.set_document_language(id, language)?;
        Ok(())
    }

    #[derive(Debug, Clone, Copy)]
    pub struct MoveBufferOptions {
        pub force: bool,
    }

    #[cold]
    pub(in crate::commands) fn move_buffer<const FORCE: bool>(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        let new_path: PathBuf = args.first().unwrap().into();
        move_buffer_impl(cx, new_path, MoveBufferOptions { force: FORCE })
    }

    fn move_buffer_impl(
        cx: &mut compositor::Context,
        new_path: PathBuf,
        options: MoveBufferOptions,
    ) -> anyhow::Result<()> {
        let doc = doc!(cx.editor);
        let old_path = doc
            .path()
            .map(ToOwned::to_owned)
            .context("Scratch buffer cannot be moved. Use :write instead")?;

        // if new_path is a directory, append the original file name
        // to move the file into that directory.
        let new_path = old_path
            .file_name()
            .filter(|_| new_path.is_dir())
            .map(|old_file_name| new_path.join(old_file_name))
            .unwrap_or(new_path);

        if old_path.exists()
            && let Some(parent) = new_path.parent()
            && !parent.exists()
        {
            if options.force {
                std::fs::DirBuilder::new().recursive(true).create(parent)?;
            } else {
                bail!("can't move file, parent directory does not exist (use :mv! to create it)")
            }
        }

        if let Err(err) = cx
            .editor
            .request_file_operation(view::editor::FileOperation::Move {
                from: old_path,
                to: new_path,
            })
        {
            bail!("Could not move file: {err}");
        }
        Ok(())
    }

    #[cold]
    pub(in crate::commands) fn read(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        let scrolloff = cx.editor.config().scroll.padding;
        let (view, doc) = current!(cx.editor);

        let filename = args.first().unwrap();
        let path = stdx::path::expand_tilde(PathBuf::from(filename.to_string()));

        ensure!(
            path.exists() && path.is_file(),
            "path is not a file: {:?}",
            path
        );

        let file =
            std::fs::File::open(path).map_err(|err| anyhow!("error opening file: {}", err))?;
        let mut reader = BufReader::new(file);
        let (contents, _, _) = read_to_string(&mut reader, Some(doc.encoding()))
            .map_err(|err| anyhow!("error reading file: {}", err))?;
        let contents = Tendril::from(contents);
        let selection = doc.selection(view.id);
        let transaction = Transaction::insert(doc.text(), selection, contents);
        view::editing::apply(doc, &transaction, view.id)?;
        doc.commit_changes();
        view.sync_changes(doc);
        view.ensure_cursor_in_view(doc, scrolloff);

        Ok(())
    }
}
