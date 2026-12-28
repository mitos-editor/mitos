//! Search and regex prompts with selection preview and restoration.
use crate::{
    job::Callback,
    ui::{completers::CompletionResult, Popup, PopupBorder, Prompt, PromptEvent, Text},
};
use editor_core::search::SearchSyntax;
use std::{cell::Cell, rc::Rc};
use stdx::rope;
use view::{graphics::RectExt as _, register::SearchHistoryEntry, Editor};

pub fn regex_prompt(
    cx: &mut crate::commands::Context,
    prompt: std::borrow::Cow<'static, str>,
    history_register: Option<char>,
    completion_fn: impl FnMut(&Editor, &str) -> CompletionResult + 'static,
    fun: impl Fn(&mut crate::compositor::Context, rope::Regex, PromptEvent) + 'static,
) {
    raw_regex_prompt(
        cx,
        prompt,
        history_register,
        completion_fn,
        move |cx, regex, _, event| fun(cx, regex, event),
    );
}

pub fn raw_regex_prompt(
    cx: &mut crate::commands::Context,
    prompt: std::borrow::Cow<'static, str>,
    history_register: Option<char>,
    completion_fn: impl FnMut(&Editor, &str) -> CompletionResult + 'static,
    fun: impl Fn(&mut crate::compositor::Context, rope::Regex, &str, PromptEvent) + 'static,
) {
    search_prompt_impl(
        cx,
        false,
        prompt,
        history_register,
        completion_fn,
        move |cx, query, input, event| {
            fun(cx, query.into_regex(), input, event);
        },
    );
}

/// The shared regex prompt retains query identity for buffer-search statistics.
pub fn search_prompt(
    cx: &mut crate::commands::Context,
    prompt: std::borrow::Cow<'static, str>,
    history_register: Option<char>,
    completion_fn: impl FnMut(&Editor, &str) -> CompletionResult + 'static,
    fun: impl Fn(&mut crate::compositor::Context, view::features::buffer_search::Query, &str, PromptEvent)
        + 'static,
) {
    search_prompt_impl(cx, true, prompt, history_register, completion_fn, fun);
}

fn search_prompt_impl(
    cx: &mut crate::commands::Context,
    highlight_search: bool,
    prompt: std::borrow::Cow<'static, str>,
    history_register: Option<char>,
    completion_fn: impl FnMut(&Editor, &str) -> CompletionResult + 'static,
    fun: impl Fn(&mut crate::compositor::Context, view::features::buffer_search::Query, &str, PromptEvent)
        + 'static,
) {
    let syntax = highlight_search.then(|| Rc::new(Cell::new(SearchSyntax::Regex)));
    let callback_syntax = syntax.clone();
    let (view, doc) = current!(cx.editor);
    let doc_id = view.document_id();
    let view_id = view.id;
    let snapshot = doc.selection(view.id).clone();
    let highlight_snapshot = doc.search_highlight(view.id).cloned();
    let highlight_version = doc.version();
    doc.begin_selection_preview(view.id);
    let offset_snapshot = doc.view_offset(view.id);
    let config = cx.editor.config();

    let mut prompt = Prompt::new(
        prompt,
        history_register,
        completion_fn,
        move |cx: &mut crate::compositor::Context, input: &str, event: PromptEvent| {
            match event {
                PromptEvent::Abort => {
                    let doc = doc_mut!(cx.editor, &doc_id);
                    let view = view_mut!(cx.editor, view_id);
                    doc.set_selection(view.id, snapshot.clone());
                    doc.set_view_offset(view.id, offset_snapshot);
                    doc.finish_selection_preview(view.id);
                    if highlight_search {
                        let highlight = (doc.version() == highlight_version)
                            .then(|| highlight_snapshot.clone())
                            .flatten();
                        doc.set_search_highlight(view.id, highlight);
                    }
                }
                PromptEvent::Update | PromptEvent::Validate => {
                    if input.is_empty() {
                        let doc = doc_mut!(cx.editor, &doc_id);
                        if highlight_search {
                            doc.set_search_highlight(view_id, None);
                        }
                        doc.set_selection(view_id, snapshot.clone());
                        doc.set_view_offset(view_id, offset_snapshot);
                        if event == PromptEvent::Validate {
                            doc.finish_selection_preview(view_id);
                        }
                        return;
                    }

                    let is_crlf = doc!(cx.editor).line_ending == editor_core::LineEnding::Crlf;
                    let syntax = callback_syntax
                        .as_ref()
                        .map_or(SearchSyntax::Regex, |syntax| syntax.get());
                    let pattern = syntax.pattern(input);
                    match view::features::buffer_search::Query::new(
                        &pattern,
                        config.search.smart_case,
                        is_crlf,
                    ) {
                        Ok(query) => {
                            let doc = doc_mut!(cx.editor, &doc_id);
                            let view = view_mut!(cx.editor, view_id);

                            // revert state to what it was before the last update
                            doc.set_selection(view.id, snapshot.clone());

                            if event == PromptEvent::Validate {
                                if highlight_search
                                    && let Some(register) = history_register
                                    && let Err(err) = cx.editor.registers.push_search(
                                        register,
                                        SearchHistoryEntry {
                                            text: input.to_owned(),
                                            syntax,
                                        },
                                    )
                                {
                                    let doc = doc_mut!(cx.editor, &doc_id);
                                    doc.set_search_highlight(view_id, None);
                                    doc.finish_selection_preview(view_id);
                                    cx.editor.set_error(|| err.to_string());
                                    return;
                                }
                                let doc = doc!(cx.editor);
                                let view = view_mut!(cx.editor, view_id);
                                // Equivalent to push_jump to store selection just before jump
                                view.push_jump(doc, (doc_id, snapshot.clone()));
                            }

                            fun(cx, query, input, event);

                            let (view, doc) = current!(cx.editor);
                            view.ensure_cursor_in_view(doc, config.scroll.padding);
                        }
                        Err(err) => {
                            let doc = doc_mut!(cx.editor, &doc_id);
                            let view = view_mut!(cx.editor, view_id);
                            if highlight_search {
                                doc.set_search_highlight(view.id, None);
                            }
                            doc.set_selection(view.id, snapshot.clone());
                            doc.set_view_offset(view.id, offset_snapshot);

                            if event == PromptEvent::Validate {
                                cx.jobs
                                    .sender()
                                    .enqueue(Callback::ui(move |compositor, cx| {
                                        let editor = &mut *cx.editor;
                                        let contents = Text::new(err.root_cause().to_string());
                                        let size = compositor.size();
                                        let editor_area = size.clip_bottom(
                                            1 + editor.config().command_line.reserved_height(),
                                        );
                                        let popup = Popup::new("invalid-regex", contents)
                                            .with_border(PopupBorder::Search)
                                            .position(Some(text_layout::DisplayPosition::new(
                                                editor_area.bottom().saturating_sub(1) as usize,
                                                0,
                                            )))
                                            .auto_close(true);
                                        compositor.replace_or_push("invalid-regex", popup);
                                    }));
                            }
                        }
                    }
                    if event == PromptEvent::Validate {
                        doc_mut!(cx.editor, &doc_id).finish_selection_preview(view_id);
                    }
                }
            }
        },
    )
    .with_language("regex", std::sync::Arc::clone(&cx.editor.syn_loader))
    .with_search_syntax(syntax);
    // Calculate initial completion
    prompt.recalculate_completion(cx.editor);
    // prompt
    cx.push_layer(Box::new(prompt));
}
