//! Hit testing and editor actions for mouse input.

use super::{render::breadcrumb, EditorView};
use crate::{
    commands,
    compositor::{Context, Event, EventResult},
};
use editor_core::{
    movement::{Direction, Movement},
    Range, Selection,
};
use stdx::rope::RopeExt as _;
use tui::layout::Position;
use ui_core::{
    input::{MouseButton, MouseEvent, MouseEventKind},
    keyboard::KeyModifiers,
};
use view::{document::Mode, graphics::Rect, Editor, ViewId};

#[derive(Debug, PartialEq, Eq)]
enum Target {
    Sidebar,
    Overlay,
    Breadcrumb(ViewId, breadcrumb::Target),
    /// Live character under the pointer.
    Text(ViewId, usize),
    /// Live character on the corresponding visual row.
    Gutter(ViewId, usize),
    Outside,
}

/// Check the topmost drawn region first. Build a text layout only for the pane
/// under the pointer. Commands need live offsets even while a completion is proposed.
fn hit_test(
    editor: &Editor,
    event: &MouseEvent,
    sidebar: Option<Rect>,
    overlays: &[Rect],
) -> Target {
    let point = Position::new(event.column, event.row);
    if overlays.iter().any(|area| area.contains(point)) {
        return Target::Overlay;
    }
    if sidebar.is_some_and(|area| area.contains(point)) {
        return Target::Sidebar;
    }
    // Only the sidebar tracks hovering. Button release yanks the current
    // selection, so neither event needs to lay out the document.
    if matches!(
        event.kind,
        MouseEventKind::Moved | MouseEventKind::Up(MouseButton::Left)
    ) {
        return Target::Outside;
    }
    let Some((view, _)) = editor
        .tree
        .views()
        .find(|(view, _)| view.area.contains(point))
    else {
        return Target::Outside;
    };
    let Some(doc) = editor.document(view.document_id()) else {
        return Target::Outside;
    };
    let area = view.content_area(doc);
    if event.row == area.y && !area.is_empty() && doc.breadcrumb_enabled() && !doc.is_binary() {
        if event.kind != MouseEventKind::Down(MouseButton::Left) {
            return Target::Outside;
        }
        return breadcrumb::hit_test(
            editor,
            editor.completion_presentation(doc),
            view,
            area,
            event.column,
        )
        .map_or(Target::Outside, |target| {
            Target::Breadcrumb(view.id, target)
        });
    }
    let layout = view.layout(doc, Some(&editor.theme));
    if let Some(gutter) = view.gutter_coords_at_screen_coords(doc, event.row, event.column) {
        let column = match event.kind {
            MouseEventKind::Up(MouseButton::Right) => 0,
            _ => gutter.col as u16,
        };
        return layout
            .position_at_view_coords(gutter.row as u16, column, true)
            .map_or(Target::Outside, |pos| Target::Gutter(view.id, pos));
    }

    let wheel = matches!(
        event.kind,
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
    );
    layout
        .position_at_screen_coords(event.row, event.column, !wheel)
        .map_or(Target::Outside, |pos| Target::Text(view.id, pos))
}

fn follow_breadcrumb(cx: &mut commands::Context, target: breadcrumb::Target) {
    match target {
        breadcrumb::Target::Directory(depth) => {
            if let Some(path) = doc!(cx.editor)
                .path()
                .and_then(|path| path.ancestors().nth(depth))
            {
                commands::open_file_explorer(cx, path.to_owned());
            }
        }
        breadcrumb::Target::File => {
            commands::MappableCommand::lsp_or_syntax_symbol_picker.execute(cx)
        }
        breadcrumb::Target::Symbol(index) => {
            let (view, doc) = current!(cx.editor);
            let Some(position) = doc
                .breadcrumbs(view.id)
                .and_then(|crumbs| crumbs.get(index))
                .and_then(|crumb| crumb.position(doc.text()))
            else {
                return;
            };
            commands::push_jump(view, doc);
            doc.set_selection(view.id, Selection::point(position));
            let id = view.id;
            cx.editor.ensure_cursor_in_view(id);
        }
    }
}

impl EditorView {
    pub(super) fn handle_mouse_event(
        &mut self,
        event: &MouseEvent,
        context: &mut Context,
    ) -> EventResult {
        use MouseButton::{Left, Middle, Right};
        use MouseEventKind::{Down, Drag, Moved, ScrollDown, ScrollUp, Up};

        let config = context.editor.config();
        if !config.mouse.enable {
            return EventResult::Consumed(None);
        }
        let target = hit_test(
            context.editor,
            event,
            self.sidebar_area,
            &self.mouse_overlays,
        );
        let MouseEvent {
            kind, modifiers, ..
        } = *event;
        if target == Target::Sidebar {
            if kind == Down(Left) && !self.sidebar_focused() {
                let mut cx = commands::Context::from_ui(context);
                self.handle_non_key_input(&mut cx);
                cx.interaction.count = None;
                cx.interaction.selected_register = None;
                let callback = cx.take_callback();
                self.focus_visible_sidebar(context);
                return EventResult::Consumed(callback);
            }
            return self
                .sidebar
                .as_mut()
                .unwrap()
                .handle_event(&Event::Mouse(*event), context);
        }

        if kind == Moved {
            return EventResult::Ignored(None);
        }
        let cx = &mut commands::Context::from_ui(context);
        self.handle_non_key_input(cx);
        if target == Target::Overlay {
            if kind == Up(Left) {
                cx.interaction.mouse_down_range = None;
            }
            return EventResult::Consumed(cx.take_callback());
        }
        if kind == Down(Left)
            && let Some(sidebar) = &mut self.sidebar
        {
            sidebar.focus_buffer();
        }

        match (kind, target) {
            (Down(Left), Target::Breadcrumb(view_id, target)) => {
                self.clear_completion(cx.editor);
                if cx.editor.tree.focus() != view_id {
                    cx.editor.focus(view_id);
                }
                follow_breadcrumb(cx, target);
                // Releasing a click on the bar must not yank a pre-existing selection.
                let (view, doc) = view::current_ref!(cx.editor);
                cx.interaction.mouse_down_range = Some(doc.selection(view.id).primary());
            }
            (Down(Left), Target::Text(view_id, pos)) => {
                let editor = &mut *cx.editor;
                if editor.tree.focus() != view_id {
                    editor.focus(view_id);
                    self.clear_completion(editor);
                }
                let mode = editor.mode();
                let doc = doc_mut!(editor);
                if modifiers == KeyModifiers::ALT {
                    let selection = doc.selection(view_id).clone();
                    doc.set_selection(view_id, selection.push(Range::point(pos)));
                } else if mode == Mode::Select {
                    // Discards non-primary selections for consistent UX with normal mode
                    let primary = doc.selection(view_id).primary().put_cursor(
                        doc.text().slice(..),
                        pos,
                        true,
                    );
                    cx.interaction.mouse_down_range = Some(primary);
                    doc.set_selection(view_id, Selection::single(primary.anchor, primary.head));
                } else {
                    doc.set_selection(view_id, Selection::point(pos));
                }

                editor.ensure_cursor_in_view(view_id);
            }
            (Down(Left), Target::Gutter(view_id, pos)) => {
                cx.editor.focus(view_id);
                let doc = doc!(cx.editor);
                let Some(path) = doc.path().map(ToOwned::to_owned) else {
                    return EventResult::Ignored(None);
                };
                let line = doc.text().char_to_line_idx(pos);
                commands::dap_toggle_breakpoints_impl(cx, path, &[line]);
            }
            (Drag(Left), Target::Text(view_id, pos)) if view_id == cx.editor.tree.focus() => {
                let (view, doc) = current!(cx.editor);
                let mut selection = doc.selection(view.id).clone();
                let primary = selection.primary_mut();
                *primary = primary.put_cursor(doc.text().slice(..), pos, true);
                doc.set_selection(view.id, selection);
                cx.editor.ensure_cursor_in_view(view_id);
            }
            (ScrollUp | ScrollDown, Target::Text(view_id, _)) => {
                let direction = if kind == ScrollUp {
                    Direction::Backward
                } else {
                    Direction::Forward
                };
                let behaviour = if cx.editor.mode() == Mode::Select {
                    Movement::Extend
                } else {
                    Movement::Move
                };
                cx.editor.scroll_view(
                    view_id,
                    config.scroll.wheel_lines.unsigned_abs(),
                    direction,
                    view::editing::movement::ScrollCursor::KeepVisible,
                    behaviour,
                );
            }
            (Up(Left), _) if config.mouse.middle_click_paste => {
                let (view, doc) = current!(cx.editor);

                let primary = doc.selection(view.id).primary();
                let should_yank = match cx.interaction.mouse_down_range.take() {
                    Some(down_range) => primary != down_range,
                    None => primary.slice(doc.text().slice(..)).len_chars() > 1,
                };

                if !should_yank {
                    return EventResult::Ignored(None);
                }
                commands::yank_main_selection_to_register(cx.editor, config.mouse.yank_register);
            }
            (Up(Right), Target::Gutter(view_id, pos)) => {
                cx.editor.focus(view_id);
                doc_mut!(cx.editor).set_selection(view_id, Selection::point(pos));
                let command = if modifiers == KeyModifiers::ALT {
                    commands::MappableCommand::debug_edit_breakpoint_log_message
                } else {
                    commands::MappableCommand::debug_edit_breakpoint_condition
                };
                command.execute(cx);
                cx.editor.ensure_cursor_in_view(view_id);
            }
            (Up(Middle), _)
                if config.mouse.middle_click_paste && modifiers == KeyModifiers::ALT =>
            {
                commands::replace_selections_with_register(
                    cx.editor,
                    config.mouse.yank_register,
                    cx.count(),
                );
            }
            (Up(Middle), Target::Text(view_id, pos)) if config.mouse.middle_click_paste => {
                let doc = doc_mut!(cx.editor, &view!(cx.editor, view_id).document_id());
                doc.set_selection(view_id, Selection::point(pos));
                cx.editor.focus(view_id);
                commands::paste(
                    cx.editor,
                    config.mouse.yank_register,
                    editor_core::transform::PastePosition::Before,
                    cx.count(),
                );
            }
            _ => return EventResult::Ignored(None),
        }
        EventResult::Consumed(cx.take_callback())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use view::{editor::Action, view::ViewPosition};

    fn click(column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::empty(),
        }
    }

    fn insert(editor: &mut Editor, text: &str) {
        let (view, doc) = current!(editor);
        let change =
            editor_core::Transaction::change(doc.text(), [(0, 0, Some(text.into()))].into_iter());
        view::editing::apply(doc, &change, view.id).unwrap();
    }

    #[tokio::test]
    async fn hit_testing_respects_split_bounds_scroll_and_opaque_overlays() -> anyhow::Result<()> {
        let mut app = crate::application::test::with_polling(false)?;
        let editor = &mut app.editor;
        insert(editor, "abcdefghijklmnopqrstuv");
        let left = editor.tree.focus();
        editor.new_file(Action::VerticalSplit);
        let right = editor.tree.focus();
        editor.tree.get_mut(right).area = Rect::new(41, 2, 2, 6);
        let view = editor.tree.get_mut(left);
        view.area = Rect::new(5, 2, 35, 6);
        let doc = doc_mut!(editor, &view.document_id());
        doc.set_view_offset(
            left,
            ViewPosition {
                horizontal_offset: 3,
                ..Default::default()
            },
        );
        let inner = view.inner_area(doc);
        let sidebar = Rect::new(0, 2, 5, 6);
        let overlay = Rect::new(inner.x + 1, 2, 3, 1);
        for (x, y, expected) in [
            (0, 2, Target::Sidebar),
            (5, 2, Target::Gutter(left, 3)),
            (inner.x, 2, Target::Text(left, 3)),
            (inner.x + 1, 2, Target::Overlay),
            (inner.x + 4, 2, Target::Text(left, 7)),
            (inner.x, inner.bottom(), Target::Outside),
            (40, 2, Target::Outside),        // split border
            (41, 2, Target::Text(right, 0)), // no room for a gutter
            (43, 2, Target::Outside),
        ] {
            assert_eq!(
                hit_test(editor, &click(x, y), Some(sidebar), &[overlay]),
                expected,
                "cell ({x}, {y})"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn wrapped_text_and_inline_hints_use_the_rendered_layout() -> anyhow::Result<()> {
        use text_layout::text_annotations::InlineAnnotation;
        use view::document::{DocumentInlayHints, DocumentInlayHintsId};

        let mut app = crate::application::test::with_polling(false)?;
        let mut config = (*app.editor.config()).clone();
        config.soft_wrap.enable = Some(true);
        app.apply_config_update(crate::config::ConfigEvent::UpdateEditor(Box::new(config)));
        let editor = &mut app.editor;
        insert(editor, &"word ".repeat(30));
        let (view, doc) = current!(editor);
        view.area = Rect::new(3, 2, 36, 10);
        let id = view.id;
        let mut hints = DocumentInlayHints::empty_with_id(DocumentInlayHintsId {
            first_line: 0,
            last_line: 1,
        });
        hints
            .type_inlay_hints
            .push(InlineAnnotation::new(5, "hint ".repeat(18)));
        doc.set_inlay_hints(id, hints);
        doc.set_view_offset(id, ViewPosition::default());

        let (view, doc) = current_ref!(editor);
        let layout = view.layout(doc, Some(&editor.theme));
        let inner = layout.viewport;
        // A whole row of virtual text is scrollable but cannot be selected.
        let mut hint = click(inner.x, inner.y + 1);
        assert_eq!(hit_test(editor, &hint, None, &[]), Target::Outside);
        hint.kind = MouseEventKind::ScrollDown;
        assert!(matches!(hit_test(editor, &hint, None, &[]), Target::Text(view, _) if view == id));
        for index in [0, 40, 85] {
            let at = layout.display_position_at_pos(index).unwrap();
            assert!(index == 0 || at.row > 0);
            let event = click(inner.x + at.col as u16, inner.y + at.row as u16);
            assert_eq!(hit_test(editor, &event, None, &[]), Target::Text(id, index));
        }
        Ok(())
    }
}
