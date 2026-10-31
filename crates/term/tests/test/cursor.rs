use super::helpers::{keys as settled_keys, test_config, AppBuilder};
use editor_config::BlockCursorRendering::{self, Native, Software};
use term::application::TestApplication;
use theme::Theme;
use tui::{backend::Backend, style::Color};
use view::current_ref;

#[cfg(windows)]
use crossterm::event::Event;
#[cfg(not(windows))]
use termina::event::Event;

async fn keys(app: &mut TestApplication, input: &str) {
    settled_keys(app, input).await.unwrap();
}

fn assert_editor_cursor(app: &TestApplication, native: bool) {
    let backend = app.terminal_backend();
    assert_eq!(backend.cursor_visible(), native);
    let pos = app.editor.cursor().0.unwrap();
    assert_eq!(
        backend.clone().get_cursor_position().unwrap(),
        (pos.col as u16, pos.row as u16).into(),
        "mode {:?}, native {native}",
        app.editor.mode()
    );
    let cell = &backend.buffer()[(pos.col as u16, pos.row as u16)];
    if native {
        assert_ne!(
            cell.bg,
            Color::Yellow,
            "native cursor has a software marker"
        );
    } else {
        assert_eq!(cell.bg, Color::Yellow);
        assert_eq!(cell.fg, Color::Black);
    }
}

fn cursor_app(
    cursorline: bool,
    normal: &str,
    block_rendering: BlockCursorRendering,
    text: &str,
) -> TestApplication {
    let mut config = test_config();
    config.editor.cursor.highlight_line = cursorline;
    config.editor.cursor.block_rendering = block_rendering;
    config.editor.cursor.shape = toml::from_str(&format!(
        "normal = '{normal}'\ninsert = 'bar'\nselect = 'underline'"
    ))
    .unwrap();
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_lang_loader(language::syntax::Loader::default())
        .with_input_text(text)
        .build()
        .unwrap();
    app.editor.theme = Theme::from(
        toml::from_str::<toml::Value>(
            r#"
        "ui.text" = { fg = "white" }
        "ui.selection" = { bg = "green" }
        "ui.cursor" = { fg = "black", bg = "yellow" }
        "ui.cursorline.primary" = { bg = "blue" }
    "#,
        )
        .unwrap(),
    );
    app
}

#[tokio::test]
async fn cursor_modes_preserve_the_theme_and_input_method_position() {
    for cursorline in [false, true] {
        let mut app = cursor_app(cursorline, "block", Software, "#[a|]#界b\n");
        keys(&mut app, "<esc>").await;
        assert_editor_cursor(&app, false);
        keys(&mut app, "l").await;
        assert_editor_cursor(&app, false);
        let pos = app.editor.cursor().0.unwrap();
        assert_eq!(
            app.terminal_backend().buffer()[(pos.col as u16, pos.row as u16)].symbol(),
            "界"
        );
        keys(&mut app, "i").await;
        assert_editor_cursor(&app, true);
        keys(&mut app, "<esc>v").await;
        assert_editor_cursor(&app, true);
        keys(&mut app, "<esc>l").await;
        assert_editor_cursor(&app, false);
        assert!(app.close().await.is_empty());
    }
}

#[tokio::test]
async fn native_blocks_follow_mode_changes_and_live_configuration() {
    for cursorline in [false, true] {
        let mut app = cursor_app(cursorline, "block", Native, "#[a|]#界b\n");
        keys(&mut app, "<esc>").await;
        assert_editor_cursor(&app, true);
        keys(&mut app, "l").await;
        assert_editor_cursor(&app, true);
        let pos = app.editor.cursor().0.unwrap();
        assert_eq!(
            app.terminal_backend().buffer()[(pos.col as u16, pos.row as u16)].symbol(),
            "界"
        );
        keys(&mut app, "i").await;
        assert_editor_cursor(&app, true);
        keys(&mut app, "<esc>v").await;
        assert_editor_cursor(&app, true);
        settled_keys(
            &mut app,
            "<esc>:set-option cursor.block-rendering software<ret>",
        )
        .await
        .unwrap();
        assert_editor_cursor(&app, false);
        settled_keys(&mut app, ":set-option cursor.block-rendering native<ret>")
            .await
            .unwrap();
        assert_editor_cursor(&app, true);
        // Block rendering applies to insert and select modes too.
        settled_keys(&mut app, ":set-option cursor.shape.insert block<ret>i")
            .await
            .unwrap();
        assert_editor_cursor(&app, true);
        settled_keys(&mut app, "<esc>:set-option cursor.shape.select block<ret>v")
            .await
            .unwrap();
        assert_editor_cursor(&app, true);
        assert!(app.close().await.is_empty());
    }
}

#[tokio::test]
async fn native_blocks_preserve_forward_and_reverse_selection_boundaries() {
    for text in ["#[ab|]#c\n", "#[|ab]#c\n"] {
        let mut app = cursor_app(true, "block", Native, text);
        keys(&mut app, "<esc>").await;
        assert_editor_cursor(&app, true);
        let (view, doc) = current_ref!(app.editor);
        let inner = view.inner_area(doc);
        let cells = app.terminal_backend().buffer();
        let forward =
            doc.selection(view.id).primary().head > doc.selection(view.id).primary().anchor;
        assert_eq!(
            cells[(inner.x, inner.y)].bg,
            if forward { Color::Green } else { Color::Blue }
        );
        assert_eq!(
            cells[(inner.x + 1, inner.y)].bg,
            if forward { Color::Blue } else { Color::Green }
        );
        assert_eq!(cells[(inner.x + 2, inner.y)].bg, Color::Blue);
        assert!(app.close().await.is_empty());
    }
}

#[tokio::test]
async fn prompts_and_pickers_own_the_cursor_without_erasing_the_editor_marker() {
    for (shape, block_rendering) in [
        ("block", Software),
        ("block", Native),
        ("bar", Software),
        ("underline", Software),
    ] {
        let mut app = cursor_app(true, shape, block_rendering, "#[a|]#界b\n");
        keys(&mut app, "<esc>").await;
        for open in ["/", ":", "<space>b"] {
            keys(&mut app, open).await;
            let backend = app.terminal_backend();
            assert!(backend.cursor_visible());
            let pos = app.editor.cursor().0.unwrap();
            let terminal_pos = backend.clone().get_cursor_position().unwrap();
            assert_ne!(terminal_pos, (pos.col as u16, pos.row as u16).into());
            // Full-screen pickers cover the editor; prompts leave its marker visible.
            if open != "<space>b" {
                assert_eq!(
                    backend.buffer()[(pos.col as u16, pos.row as u16)].bg,
                    Color::Yellow
                );
            }
            keys(&mut app, "<esc>").await;
            assert_editor_cursor(&app, shape != "block" || block_rendering == Native);
        }
        assert!(app.close().await.is_empty());
    }
}

#[tokio::test]
async fn terminal_focus_transfers_the_primary_cursor_but_keeps_secondary_markers() {
    for block_rendering in [Software, Native] {
        let mut app = cursor_app(true, "block", block_rendering, "#[a|]#界b\n");
        {
            let (view, doc) = view::current!(app.editor);
            doc.set_selection(
                view.id,
                editor_core::Selection::new(
                    vec![editor_core::Range::point(0), editor_core::Range::point(2)].into(),
                    0,
                ),
            );
        }
        keys(&mut app, "<esc>").await;
        assert_editor_cursor(&app, block_rendering == Native);
        #[cfg(not(windows))]
        let (lost, gained) = (Event::FocusOut, Event::FocusIn);
        #[cfg(windows)]
        let (lost, gained) = (Event::FocusLost, Event::FocusGained);
        app.handle_terminal_events(lost).await;
        super::helpers::run_event_loop_until_idle(&mut app).await;
        assert_editor_cursor(&app, true);
        let (view, doc) = current_ref!(app.editor);
        let inner = view.inner_area(doc);
        assert_eq!(
            app.terminal_backend().buffer()[(inner.x + 3, inner.y)].bg,
            Color::Yellow
        );
        app.handle_terminal_events(gained).await;
        super::helpers::run_event_loop_until_idle(&mut app).await;
        assert_editor_cursor(&app, block_rendering == Native);
        assert!(app.close().await.is_empty());
    }
}

#[tokio::test]
async fn eof_cursor_remains_visible_when_a_prompt_takes_focus() {
    for (shape, block_rendering) in [
        ("block", Software),
        ("block", Native),
        ("bar", Software),
        ("underline", Software),
    ] {
        let mut app = cursor_app(true, shape, block_rendering, "#[|]#");
        keys(&mut app, "<esc>").await;
        assert_editor_cursor(&app, shape != "block" || block_rendering == Native);
        keys(&mut app, "/").await;
        let pos = app.editor.cursor().0.unwrap();
        assert_eq!(
            app.terminal_backend().buffer()[(pos.col as u16, pos.row as u16)].bg,
            Color::Yellow
        );
        keys(&mut app, "<esc>").await;
        assert_editor_cursor(&app, shape != "block" || block_rendering == Native);
        assert!(app.close().await.is_empty());
    }
}

#[tokio::test]
async fn inlay_hints_do_not_capture_the_document_cursor() {
    use text_layout::text_annotations::InlineAnnotation;
    use view::document::{DocumentInlayHints, DocumentInlayHintsId};

    for (shape, block_rendering) in [("block", Software), ("block", Native), ("bar", Software)] {
        let mut app = cursor_app(true, shape, block_rendering, "#[a|]#b\n");
        keys(&mut app, "<esc>").await;
        let (view, doc) = view::current!(app.editor);
        let mut hints = DocumentInlayHints::empty_with_id(DocumentInlayHintsId {
            first_line: 0,
            last_line: 1,
        });
        hints
            .other_inlay_hints
            .push(InlineAnnotation::new(0, "hint: "));
        doc.set_inlay_hints(view.id, hints);
        #[cfg(not(windows))]
        let focus = Event::FocusIn;
        #[cfg(windows)]
        let focus = Event::FocusGained;
        app.handle_terminal_events(focus).await;
        super::helpers::run_event_loop_until_idle(&mut app).await;
        assert_editor_cursor(&app, shape != "block" || block_rendering == Native);
        let pos = app
            .terminal_backend()
            .clone()
            .get_cursor_position()
            .unwrap();
        assert_eq!(app.terminal_backend().buffer()[pos].symbol(), "a");
        assert!(app.close().await.is_empty());
    }
}

#[tokio::test]
async fn hiding_wrapped_hints_keeps_the_cursor_visible() {
    use text_layout::text_annotations::InlineAnnotation;
    use view::document::{DocumentInlayHints, DocumentInlayHintsId};

    let text = format!("{}abc#[x|]#\n", "line\n".repeat(90));
    let mut app = cursor_app(false, "block", Native, &text);
    keys(
        &mut app,
        "<esc>:set soft-wrap.enable true<ret>:set lsp.inlay-hints.enable true<ret>",
    )
    .await;
    assert_eq!(app.editor.config().soft_wrap.enable, Some(true));
    assert!(app.editor.config().lsp.inlay_hints.enable);
    let (view, doc) = view::current!(app.editor);
    let pos = doc.selection(view.id).primary().from();
    let mut hints = DocumentInlayHints::empty_with_id(DocumentInlayHintsId {
        first_line: 0,
        last_line: 91,
    });
    hints
        .other_inlay_hints
        .push(InlineAnnotation::new(pos - 2, "hint ".repeat(120)));
    doc.set_inlay_hints(view.id, hints);
    view.ensure_cursor_in_view(doc, 0);
    keys(&mut app, ":set lsp.inlay-hints.enable false<ret>").await;
    let (view, doc) = current_ref!(app.editor);
    assert!(doc.inlay_hints(view.id).is_none());
    assert_editor_cursor(&app, true);
    let cursor = app.editor.cursor().0.unwrap();
    let cell = &app.terminal_backend().buffer()[(cursor.col as u16, cursor.row as u16)];
    assert_eq!(cell.symbol(), "x");
    assert!(app.close().await.is_empty());
}

#[tokio::test]
async fn keymap_help_hides_only_the_native_cursor_it_covers() {
    let text = format!("{}{}#[x|]#\n", "line\n".repeat(140), "a".repeat(110));
    for shape in ["block", "bar", "underline"] {
        let mut app = cursor_app(true, shape, Native, &text);
        keys(&mut app, "<esc>").await;
        assert_editor_cursor(&app, true);
        let pos = app.editor.cursor().0.unwrap();
        let pos = (pos.col as u16, pos.row as u16);
        assert_eq!(app.terminal_backend().buffer()[pos].symbol(), "x");

        keys(&mut app, "<space>").await;
        assert!(app.editor.autoinfo.is_some());
        assert_ne!(app.terminal_backend().buffer()[pos].symbol(), "x");
        assert!(!app.terminal_backend().cursor_visible());

        keys(&mut app, "<esc>").await;
        assert_editor_cursor(&app, true);
        keys(&mut app, "gg<space>").await;
        assert!(app.editor.autoinfo.is_some());
        assert_editor_cursor(&app, true);
        assert!(app.close().await.is_empty());
    }
}

#[tokio::test]
async fn popup_occlusion_respects_the_prompt_layer_order() {
    use term::ui::{Popup, Text};

    let text = format!("{}#[x|]#\n", "line\n".repeat(140));
    for above_prompt in [true, false] {
        let mut app = cursor_app(true, "block", Native, &text);
        keys(&mut app, "<esc>").await;
        if above_prompt {
            keys(&mut app, "/needle").await;
        }
        let (sender, area) = tokio::sync::oneshot::channel();
        app.job_sender()
            .send(move |compositor, cx| {
                // Seven lines plus both borders fill the nine rows below the
                // cursor. A taller popup would open above it, missing the prompt.
                let mut popup = Popup::new(
                    "cursor-cover",
                    Text::new("popup covering the search prompt\n".repeat(7)),
                );
                let _ = sender.send(popup.area(compositor.size(), cx.editor));
                compositor.push(Box::new(popup));
            })
            .await;
        super::helpers::run_event_loop_until_idle(&mut app).await;
        if !above_prompt {
            keys(&mut app, "/needle").await;
        }
        let backend = app.terminal_backend();
        let pos = backend.clone().get_cursor_position().unwrap();
        let area = area.await.unwrap();
        assert!(area.contains(pos), "popup {area:?}, cursor {pos:?}");
        assert_eq!(backend.cursor_visible(), !above_prompt);
        keys(&mut app, "<esc>").await;
        assert!(app.terminal_backend().cursor_visible());
        assert!(app.close().await.is_empty());
    }
}

#[tokio::test]
async fn picker_inside_a_popup_owns_the_native_cursor() {
    use term::ui::{Picker, PickerColumn, Popup};

    let mut app = cursor_app(true, "block", Native, "#[a|]#b\n");
    keys(&mut app, "<esc>").await;
    let editor_pos = app
        .terminal_backend()
        .clone()
        .get_cursor_position()
        .unwrap();
    app.job_sender()
        .send(|compositor, cx| {
            let picker = Picker::new(
                cx.editor.redraw().clone(),
                [PickerColumn::new("name", |item: &&str, _| (*item).into())],
                0,
                ["one", "two"],
                (),
                |_, _, _| {},
            );
            compositor.push(Box::new(Popup::new("cursor-picker", picker)));
        })
        .await;
    super::helpers::run_event_loop_until_idle(&mut app).await;
    assert!(app.terminal_backend().cursor_visible());
    assert_ne!(
        app.terminal_backend()
            .clone()
            .get_cursor_position()
            .unwrap(),
        editor_pos
    );
    keys(&mut app, "<esc>").await;
    assert_editor_cursor(&app, true);
    assert!(app.close().await.is_empty());
}

#[tokio::test]
async fn selection_dialog_hides_the_editor_native_cursor() {
    for (shape, block_rendering) in [("bar", Software), ("block", Native)] {
        let mut app = cursor_app(true, shape, block_rendering, "#[a|]#b\n");
        keys(&mut app, "<esc>").await;
        assert_editor_cursor(&app, true);
        app.job_sender()
            .send(|compositor, _| {
                compositor.replace_or_push(
                    "lsp-show-message-request",
                    term::ui::Select::new(
                        "Choose",
                        [lsp_client::lsp::MessageActionItem {
                            title: "OK".into(),
                            properties: Default::default(),
                        }],
                        (),
                        |_, _, _| {},
                    ),
                );
            })
            .await;
        super::helpers::run_event_loop_until_idle(&mut app).await;
        keys(&mut app, "<down>").await;
        assert!(!app.terminal_backend().cursor_visible());
        keys(&mut app, "<esc>").await;
        assert_editor_cursor(&app, true);
        assert!(app.close().await.is_empty());
    }
}
