//! Mitos-specific terminal session configuration.

use ui_core::terminal::KittyKeyboardProtocolConfig;

/// Terminal capabilities and modes requested for one application session.
#[derive(Debug)]
pub struct Config {
    /// Whether claiming the terminal should enable mouse event reporting.
    pub enable_mouse_capture: bool,
    /// Emit extended underline escape sequences even when capability detection
    /// does not advertise them.
    pub force_enable_extended_underlines: bool,
    /// Policy for negotiating the Kitty keyboard protocol.
    pub kitty_keyboard_protocol: KittyKeyboardProtocolConfig,
}

#[cfg(feature = "native")]
impl Config {
    pub(crate) fn extended_underlines(&self, detected: bool) -> bool {
        detected || self.force_enable_extended_underlines
    }

    /// Keep the last accepted settings if a mode change fails. A partial write
    /// may have reached the terminal, so try to restore the previous mode.
    pub(crate) fn reconfigure(
        &mut self,
        next: Self,
        mut set_mouse_capture: impl FnMut(bool) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        if self.enable_mouse_capture != next.enable_mouse_capture
            && let Err(error) = set_mouse_capture(next.enable_mouse_capture)
        {
            let _ = set_mouse_capture(self.enable_mouse_capture);
            return Err(error);
        }
        *self = next;
        Ok(())
    }
}

/// The active cursor's presentation, independent of its terminal position.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Cursor {
    /// No cursor is visible and no input-method anchor is requested.
    #[default]
    Hidden,
    /// The component draws the cursor in the buffer. Keep the terminal cursor
    /// invisible but positioned for input methods.
    Software(ratatui::layout::Position),
    /// The terminal draws the cursor with the requested shape and optional color.
    Native(
        ratatui::layout::Position,
        ui_core::graphics::CursorKind,
        Option<ui_core::theme::Color>,
    ),
}

/// Render the buffer, then apply its single active cursor. Cursor shape is set
/// before Ratatui shows it; software cursors only update the hidden IME anchor.
pub fn draw_with_cursor<B>(
    terminal: &mut ratatui::Terminal<B>,
    render: impl FnOnce(&mut ratatui::buffer::Buffer) -> Cursor,
) -> std::io::Result<()>
where
    B: crate::backend::Backend + crate::backend::BackendExt,
    B::Error: std::error::Error + Send + Sync + 'static,
{
    terminal.autoresize().map_err(std::io::Error::other)?;
    draw_with_hyperlinks(terminal, |buffer| (render(buffer), Default::default()))
}

/// Draw into the current buffer and apply its final hyperlink layer.
/// The caller must resize the terminal before preparing layout for this buffer.
/// Metadata changes repaint cells even when their glyph and style are unchanged.
pub fn draw_with_hyperlinks<B>(
    terminal: &mut ratatui::Terminal<B>,
    render: impl FnOnce(&mut ratatui::buffer::Buffer) -> (Cursor, ui_core::hyperlinks::HyperlinkBuffer),
) -> std::io::Result<()>
where
    B: crate::backend::Backend + crate::backend::BackendExt,
    B::Error: std::error::Error + Send + Sync + 'static,
{
    let buffer = terminal.current_buffer_mut();
    let (mut cursor, links) = render(buffer);
    let position = match cursor {
        Cursor::Hidden => None,
        Cursor::Software(pos) | Cursor::Native(pos, ..) => Some(pos),
    };
    if position.is_some_and(|pos| !buffer.area.contains(pos)) {
        cursor = Cursor::Hidden;
    }
    // Temporarily move the buffer out to borrow the backend independently. No
    // cells are copied; the buffer is restored before Ratatui computes its diff.
    let buffer = std::mem::take(terminal.current_buffer_mut());
    terminal.backend_mut().set_hyperlinks(links, &buffer);
    *terminal.current_buffer_mut() = buffer;
    let (native_position, color) = if let Cursor::Native(pos, kind, color) = cursor {
        terminal.backend_mut().set_cursor_kind(kind)?;
        (Some(pos), color)
    } else {
        (None, None)
    };
    terminal.backend_mut().set_cursor_color(color)?;
    terminal
        .apply_buffer_with_cursor(native_position)
        .map_err(std::io::Error::other)?;
    if let Cursor::Software(pos) = cursor {
        terminal
            .set_cursor_position(pos)
            .map_err(std::io::Error::other)?;
        terminal
            .backend_mut()
            .flush()
            .map_err(std::io::Error::other)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Backend, TestBackend};
    use ratatui::{layout::Position, Terminal};
    use ui_core::graphics::CursorKind;

    #[cfg(feature = "native")]
    #[test]
    fn reconfiguration_keeps_detection_and_rolls_back_failed_mouse_changes() {
        let settings = |enabled| Config {
            enable_mouse_capture: enabled,
            force_enable_extended_underlines: enabled,
            kitty_keyboard_protocol: Default::default(),
        };
        let mut config = settings(false);
        let mut changes = Vec::new();
        for enabled in [false, true, false] {
            config
                .reconfigure(settings(enabled), |value| {
                    changes.push(value);
                    Ok(())
                })
                .unwrap();
            assert_eq!(config.extended_underlines(false), enabled);
            assert!(config.extended_underlines(true));
        }
        assert_eq!(changes, [true, false]);

        let mut captured = false;
        let result = config.reconfigure(settings(true), |value| {
            captured = value;
            if value {
                return Err(std::io::Error::other("partial write"));
            }
            Ok(())
        });
        assert!(result.is_err());
        assert!(!captured);
        assert!(!config.enable_mouse_capture);
        assert!(!config.extended_underlines(false));
    }

    #[test]
    fn cursor_visibility_and_position_follow_each_frame() {
        let mut terminal = Terminal::new(TestBackend::new(10, 3)).unwrap();
        for (cursor, visible, position) in [
            (Cursor::Software((1, 0).into()), false, (1, 0)),
            (
                Cursor::Native((2, 0).into(), CursorKind::Bar, None),
                true,
                (2, 0),
            ),
            (
                Cursor::Native((3, 0).into(), CursorKind::Underline, None),
                true,
                (3, 0),
            ),
            (Cursor::Software((4, 0).into()), false, (4, 0)),
            (Cursor::Software((5, 0).into()), false, (5, 0)),
        ] {
            draw_with_cursor(&mut terminal, |_| cursor).unwrap();
            assert_eq!(terminal.backend().cursor_visible(), visible);
            assert_eq!(
                terminal.backend_mut().get_cursor_position().unwrap(),
                Position::from(position)
            );
        }
        draw_with_cursor(&mut terminal, |_| Cursor::Hidden).unwrap();
        assert!(!terminal.backend().cursor_visible());
    }

    #[test]
    fn resize_hides_cursors_outside_the_viewport() {
        let mut terminal = Terminal::new(TestBackend::new(10, 3)).unwrap();
        let native = Cursor::Native((8, 2).into(), CursorKind::Block, None);
        draw_with_cursor(&mut terminal, |_| native).unwrap();
        assert!(terminal.backend().cursor_visible());
        terminal.backend_mut().resize(4, 1);
        for cursor in [native, Cursor::Software((8, 2).into())] {
            draw_with_cursor(&mut terminal, |_| cursor).unwrap();
            assert!(!terminal.backend().cursor_visible());
        }
        draw_with_cursor(&mut terminal, |_| {
            Cursor::Native((1, 0).into(), CursorKind::Bar, None)
        })
        .unwrap();
        assert!(terminal.backend().cursor_visible());
    }
}
