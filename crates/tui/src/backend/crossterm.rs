use super::colors::DynamicColor;
use crate::{backend::BackendExt, terminal::Config};
use crossterm::{
    cursor::{Hide, MoveTo, SetCursorStyle, Show},
    event::{
        DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute, queue,
    style::{
        Attribute as CAttribute, Color as CColor, Colors, Print, SetAttribute, SetBackgroundColor,
        SetColors, SetForegroundColor,
    },
    terminal::{self, BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate},
    Command,
};
use ratatui::{
    backend::{Backend, ClearType as RatatuiClearType, WindowSize as RatatuiWindowSize},
    buffer::Cell,
    layout::{Position, Size},
    style::{Color, Modifier},
};
use std::{
    fmt,
    io::{self, Write},
    sync::OnceLock,
};
use termini::TermInfo;
use ui_core::{
    graphics::{CursorKind, UnderlineStyle},
    theme,
};

fn term_program() -> Option<String> {
    // Some terminals don't set $TERM_PROGRAM
    match std::env::var("TERM_PROGRAM") {
        Err(_) => std::env::var("TERM").ok(),
        Ok(term_program) => Some(term_program),
    }
}
fn vte_version() -> Option<usize> {
    std::env::var("VTE_VERSION").ok()?.parse().ok()
}
fn reset_cursor_approach(terminfo: TermInfo) -> String {
    let mut reset_str = String::new();

    if let Some(termini::Value::Utf8String(se_str)) = terminfo.extended_cap("Se") {
        reset_str.push_str(se_str);
    };

    reset_str.push_str(
        terminfo
            .utf8_string_cap(termini::StringCapability::CursorNormal)
            .unwrap_or(""),
    );

    reset_str.push_str("\x1B[0 q");

    reset_str
}

/// Describes terminal capabilities like extended underline, truecolor, etc.
#[derive(Clone, Debug)]
struct Capabilities {
    /// Support for undercurled, underdashed, etc.
    has_extended_underlines: bool,
    /// Support for resetting the cursor style back to normal.
    reset_cursor_command: String,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            has_extended_underlines: false,
            reset_cursor_command: "\x1B[0 q".to_string(),
        }
    }
}

impl Capabilities {
    /// Detect capabilities from the terminfo database located based
    /// on the $TERM environment variable. If detection fails, returns
    /// a default value where no capability is supported, or just undercurl
    /// if config.undercurl is set.
    pub fn from_env_or_default(config: &Config) -> Self {
        match termini::TermInfo::from_env() {
            Err(_) => Capabilities {
                has_extended_underlines: config.force_enable_extended_underlines,
                ..Capabilities::default()
            },
            Ok(t) => Capabilities {
                // Smulx, VTE: https://unix.stackexchange.com/a/696253/246284
                // Su (used by kitty): https://sw.kovidgoyal.net/kitty/underlines
                // WezTerm supports underlines but a lot of distros don't properly install its terminfo
                has_extended_underlines: config.force_enable_extended_underlines
                    || t.extended_cap("Smulx").is_some()
                    || t.extended_cap("Su").is_some()
                    || vte_version() >= Some(5102)
                    || matches!(term_program().as_deref(), Some("WezTerm")),
                reset_cursor_command: reset_cursor_approach(t),
            },
        }
    }
}

/// Terminal backend supporting a wide variety of terminals
pub struct CrosstermBackend<W: Write> {
    hyperlinks: super::output::HyperlinkState,
    supports_progress: bool,
    supports_ansi: bool,
    progress_running: bool,
    cursor_color: DynamicColor,
    buffer: W,
    config: Config,
    capabilities: Capabilities,
    supports_keyboard_enhancement_protocol: OnceLock<bool>,
    mouse_capture_enabled: bool,
    supports_bracketed_paste: bool,
}

impl<W> CrosstermBackend<W>
where
    W: Write,
{
    pub fn new(buffer: W, config: Config) -> CrosstermBackend<W> {
        // mitos is not usable without colors, but crossterm will disable
        // them by default if NO_COLOR is set in the environment. Override
        // this behaviour.
        crossterm::style::force_color_output(true);
        CrosstermBackend {
            hyperlinks: Default::default(),
            supports_progress: super::output::supports_progress(),
            supports_ansi: crossterm::ansi_support::supports_ansi(),
            progress_running: false,
            cursor_color: DynamicColor::cursor(),
            buffer,
            capabilities: Capabilities::from_env_or_default(&config),
            config,
            supports_keyboard_enhancement_protocol: OnceLock::new(),
            mouse_capture_enabled: false,
            supports_bracketed_paste: true,
        }
    }

    #[inline]
    fn supports_keyboard_enhancement_protocol(&self) -> bool {
        *self.supports_keyboard_enhancement_protocol
            .get_or_init(|| {
                use std::time::Instant;

                let now = Instant::now();
                let supported = matches!(terminal::supports_keyboard_enhancement(), Ok(true));
                log::debug!(
                    "The keyboard enhancement protocol is {}supported in this terminal (checked in {:?})",
                    if supported { "" } else { "not " },
                    Instant::now().duration_since(now)
                );
                supported
            })
    }
}

impl<W> Write for CrosstermBackend<W>
where
    W: Write,
{
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buffer.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.buffer.flush()
    }
}

impl<W> Backend for CrosstermBackend<W>
where
    W: Write,
{
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let mut fg = Color::Reset;
        let mut bg = Color::Reset;
        let mut underline_color = Color::Reset;
        let mut underline_style = UnderlineStyle::Reset;
        let mut modifier = Modifier::empty();
        let extra = std::mem::take(&mut self.hyperlinks.updates);
        let content = super::output::merge_updates(content, &extra);
        let mut hyperlink = super::output::HyperlinkWriter::default();
        let mut last_pos: Option<(u16, u16)> = None;
        for (x, y, cell) in content {
            // Move the cursor if the previous location was not (x - 1, y)
            if !matches!(last_pos, Some(p) if x == p.0 + 1 && y == p.1) {
                queue!(self.buffer, MoveTo(x, y))?;
            }
            last_pos = Some((x, y));
            if cell.modifier != modifier {
                queue_modifiers(&mut self.buffer, modifier, cell.modifier)?;
                modifier = cell.modifier;
            }
            if cell.fg != fg || cell.bg != bg {
                queue!(
                    self.buffer,
                    SetColors(Colors::new(
                        color_to_crossterm(cell.fg),
                        color_to_crossterm(cell.bg)
                    ))
                )?;
                fg = cell.fg;
                bg = cell.bg;
            }

            if self.capabilities.has_extended_underlines {
                if cell.underline_color != underline_color {
                    let color = color_to_crossterm(cell.underline_color);
                    queue!(self.buffer, SetUnderlineColor(color))?;
                    underline_color = cell.underline_color;
                }
            }

            let mut new_underline_style = UnderlineStyle::from_ratatui_modifier(cell.modifier);
            if !self.capabilities.has_extended_underlines
                && !matches!(
                    new_underline_style,
                    UnderlineStyle::Reset | UnderlineStyle::Line
                )
            {
                new_underline_style = UnderlineStyle::Line;
            }
            if new_underline_style != underline_style {
                queue!(
                    self.buffer,
                    SetAttribute(super::native::adapt::<_, CAttribute>(new_underline_style))
                )?;
                underline_style = new_underline_style;
            }

            hyperlink.set(&mut self.buffer, self.hyperlinks.links.get(x, y))?;
            queue!(self.buffer, Print(cell.symbol()))?;
        }

        hyperlink.set(&mut self.buffer, None)?;
        queue!(
            self.buffer,
            SetUnderlineColor(CColor::Reset),
            SetForegroundColor(CColor::Reset),
            SetBackgroundColor(CColor::Reset),
            SetAttribute(CAttribute::Reset)
        )
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        queue!(self.buffer, Hide)
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        queue!(self.buffer, Show)
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        let (x, y) = crossterm::cursor::position()?;
        Ok(Position::new(x, y))
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        let Position { x, y } = position.into();
        queue!(self.buffer, MoveTo(x, y))
    }

    fn clear(&mut self) -> io::Result<()> {
        queue!(self.buffer, Clear(ClearType::All))
    }

    fn clear_region(&mut self, clear_type: RatatuiClearType) -> io::Result<()> {
        let clear_type = match clear_type {
            RatatuiClearType::All => ClearType::All,
            RatatuiClearType::AfterCursor => ClearType::FromCursorDown,
            RatatuiClearType::BeforeCursor => ClearType::FromCursorUp,
            RatatuiClearType::CurrentLine => ClearType::CurrentLine,
            RatatuiClearType::UntilNewLine => ClearType::UntilNewLine,
        };
        queue!(self.buffer, Clear(clear_type))
    }

    fn size(&self) -> io::Result<Size> {
        let (width, height) =
            terminal::size().map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?;
        Ok(Size::new(width, height))
    }

    fn window_size(&mut self) -> io::Result<RatatuiWindowSize> {
        Ok(RatatuiWindowSize {
            columns_rows: Backend::size(self)?,
            pixels: Size::ZERO,
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        self.buffer.flush()
    }
}

impl<W> BackendExt for CrosstermBackend<W>
where
    W: Write,
{
    fn write_control_sequence(&mut self, sequence: &[u8]) -> io::Result<()> {
        self.buffer.write_all(sequence)?;
        self.buffer.flush()
    }

    fn set_hyperlinks(
        &mut self,
        links: ui_core::hyperlinks::HyperlinkBuffer,
        buffer: &ratatui::buffer::Buffer,
    ) {
        self.hyperlinks.prepare(links, buffer);
    }

    fn supports_progress(&self) -> bool {
        self.supports_progress
    }

    fn set_progress(&mut self, running: bool) -> io::Result<()> {
        super::output::terminal_progress(&mut self.buffer, running)?;
        self.progress_running = running;
        Ok(())
    }

    fn claim(&mut self) -> io::Result<()> {
        self.hyperlinks = Default::default();
        terminal::enable_raw_mode()?;
        execute!(
            self.buffer,
            terminal::EnterAlternateScreen,
            EnableFocusChange
        )?;
        match execute!(self.buffer, EnableBracketedPaste,) {
            Err(err) if err.kind() == io::ErrorKind::Unsupported => {
                log::warn!("Bracketed paste is not supported on this terminal.");
                self.supports_bracketed_paste = false;
            }
            Err(err) => return Err(err),
            Ok(_) => (),
        };
        execute!(self.buffer, terminal::Clear(terminal::ClearType::All))?;
        if self.config.enable_mouse_capture {
            execute!(self.buffer, EnableMouseCapture)?;
            self.mouse_capture_enabled = true;
        }
        if self.supports_keyboard_enhancement_protocol() {
            execute!(
                self.buffer,
                PushKeyboardEnhancementFlags(
                    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                        | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
                )
            )?;
        }
        self.cursor_color.reapply(&mut self.buffer)
    }

    fn reconfigure(&mut self, config: Config) -> io::Result<()> {
        if self.mouse_capture_enabled != config.enable_mouse_capture {
            if config.enable_mouse_capture {
                execute!(self.buffer, EnableMouseCapture)?;
            } else {
                execute!(self.buffer, DisableMouseCapture)?;
            }
            self.mouse_capture_enabled = config.enable_mouse_capture;
        }
        self.config = config;

        Ok(())
    }

    fn restore(&mut self) -> io::Result<()> {
        self.cursor_color.release(&mut self.buffer)?;
        if self.progress_running {
            self.set_progress(false)?;
        }
        self.buffer.write_all(b"\x1b]8;;\x1b\\")?;
        // reset cursor shape
        self.buffer
            .write_all(self.capabilities.reset_cursor_command.as_bytes())?;
        if self.config.enable_mouse_capture {
            execute!(self.buffer, DisableMouseCapture)?;
        }
        if self.supports_keyboard_enhancement_protocol() {
            execute!(self.buffer, PopKeyboardEnhancementFlags)?;
        }
        if self.supports_bracketed_paste {
            execute!(self.buffer, DisableBracketedPaste,)?;
        }
        execute!(
            self.buffer,
            DisableFocusChange,
            terminal::LeaveAlternateScreen
        )?;
        terminal::disable_raw_mode()
    }

    fn set_cursor_color(&mut self, color: Option<theme::Color>) -> io::Result<()> {
        if !self.supports_ansi {
            return Ok(());
        }
        self.cursor_color.set(&mut self.buffer, color)
    }

    fn set_cursor_kind(&mut self, kind: CursorKind) -> io::Result<()> {
        let shape = match kind {
            CursorKind::Block => SetCursorStyle::SteadyBlock,
            CursorKind::Bar => SetCursorStyle::SteadyBar,
            CursorKind::Underline => SetCursorStyle::SteadyUnderScore,
        };
        queue!(self.buffer, shape)
    }

    fn start_sync(&mut self) -> io::Result<()> {
        queue!(self.buffer, BeginSynchronizedUpdate)
    }

    fn end_sync(&mut self) -> io::Result<()> {
        queue!(self.buffer, EndSynchronizedUpdate)
    }

    fn supports_true_color(&self) -> bool {
        false
    }

    fn get_theme_mode(&self) -> Option<theme::Mode> {
        None
    }

    fn set_background_color(&mut self, _color: Option<theme::Color>) -> io::Result<()> {
        Ok(())
    }
}

impl<W: Write> Drop for CrosstermBackend<W> {
    fn drop(&mut self) {
        // Also release the override when unwinding without a normal restore.
        let _ = self.cursor_color.release(&mut self.buffer);
        let _ = self.buffer.flush();
    }
}

fn queue_modifiers<W: Write>(writer: &mut W, from: Modifier, to: Modifier) -> io::Result<()> {
    use super::output::ModifierChange::*;
    for change in super::output::modifier_changes(from, to) {
        let attribute = match change {
            Reverse(false) => CAttribute::NoReverse,
            Reverse(true) => CAttribute::Reverse,
            NormalIntensity => CAttribute::NormalIntensity,
            Bold => CAttribute::Bold,
            Dim => CAttribute::Dim,
            Italic(false) => CAttribute::NoItalic,
            Italic(true) => CAttribute::Italic,
            CrossedOut(false) => CAttribute::NotCrossedOut,
            CrossedOut(true) => CAttribute::CrossedOut,
            NoBlink => CAttribute::NoBlink,
            SlowBlink => CAttribute::SlowBlink,
            RapidBlink => CAttribute::RapidBlink,
            Hidden(false) => CAttribute::NoHidden,
            Hidden(true) => CAttribute::Hidden,
        };
        queue!(writer, SetAttribute(attribute))?;
    }
    Ok(())
}

/// Crossterm uses semicolon as a separator for colors
/// this is actually not spec compliant (although commonly supported)
/// However the correct approach is to use colons as a separator.
/// This usually doesn't make a difference for emulators that do support colored underlines.
/// However terminals that do not support colored underlines will ignore underlines colors with colons
/// while escape sequences with semicolons are always processed which leads to weird visual artifacts.
/// See [this nvim issue](https://github.com/neovim/neovim/issues/9270) for details
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetUnderlineColor(pub CColor);

impl Command for SetUnderlineColor {
    fn write_ansi(&self, f: &mut impl fmt::Write) -> fmt::Result {
        let color = self.0;

        if color == CColor::Reset {
            write!(f, "\x1b[59m")?;
            return Ok(());
        }
        f.write_str("\x1b[58:")?;

        let res = match color {
            CColor::Black => f.write_str("5:0"),
            CColor::DarkGrey => f.write_str("5:8"),
            CColor::Red => f.write_str("5:9"),
            CColor::DarkRed => f.write_str("5:1"),
            CColor::Green => f.write_str("5:10"),
            CColor::DarkGreen => f.write_str("5:2"),
            CColor::Yellow => f.write_str("5:11"),
            CColor::DarkYellow => f.write_str("5:3"),
            CColor::Blue => f.write_str("5:12"),
            CColor::DarkBlue => f.write_str("5:4"),
            CColor::Magenta => f.write_str("5:13"),
            CColor::DarkMagenta => f.write_str("5:5"),
            CColor::Cyan => f.write_str("5:14"),
            CColor::DarkCyan => f.write_str("5:6"),
            CColor::White => f.write_str("5:15"),
            CColor::Grey => f.write_str("5:7"),
            CColor::Rgb { r, g, b } => write!(f, "2::{}:{}:{}", r, g, b),
            CColor::AnsiValue(val) => write!(f, "5:{}", val),
            _ => Ok(()),
        };
        res?;
        write!(f, "m")?;
        Ok(())
    }

    #[cfg(windows)]
    fn execute_winapi(&self) -> io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "SetUnderlineColor not supported by winapi.",
        ))
    }
}

fn color_to_crossterm(color: Color) -> CColor {
    match color {
        Color::Reset => CColor::Reset,
        Color::Black => CColor::Black,
        Color::Red => CColor::DarkRed,
        Color::Green => CColor::DarkGreen,
        Color::Yellow => CColor::DarkYellow,
        Color::Blue => CColor::DarkBlue,
        Color::Magenta => CColor::DarkMagenta,
        Color::Cyan => CColor::DarkCyan,
        Color::Gray => CColor::Grey,
        Color::DarkGray => CColor::DarkGrey,
        Color::LightRed => CColor::Red,
        Color::LightGreen => CColor::Green,
        Color::LightYellow => CColor::Yellow,
        Color::LightBlue => CColor::Blue,
        Color::LightMagenta => CColor::Magenta,
        Color::LightCyan => CColor::Cyan,
        Color::White => CColor::White,
        Color::Indexed(index) => CColor::AnsiValue(index),
        Color::Rgb(r, g, b) => CColor::Rgb { r, g, b },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_color_requires_ansi_and_resets_on_drop() {
        let config = Config {
            enable_mouse_capture: false,
            force_enable_extended_underlines: false,
            kitty_keyboard_protocol: Default::default(),
        };
        let mut output = Vec::new();
        let mut backend = CrosstermBackend::new(&mut output, config);
        let color = Some(theme::Color::Rgb(0x12, 0x34, 0x56));
        backend.supports_ansi = false;
        backend.set_cursor_color(color).unwrap();
        assert!(backend.buffer.is_empty());
        backend.supports_ansi = true;
        backend.set_cursor_color(color).unwrap();
        drop(backend);
        assert_eq!(output, b"\x1b]12;rgb:1212/3434/5656\x1b\\\x1b]112\x1b\\");
    }
}
