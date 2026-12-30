//! OSC color overrides shared by the native terminal backends.
use std::{
    io::{self, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use ui_core::theme::Color;

#[derive(Debug)]
pub(super) struct DynamicColor {
    requested: Option<(u8, u8, u8)>,
    reset: ColorReset,
}

// The Unix panic hook writes directly to the terminal and cannot borrow the backend.
#[derive(Debug, Clone)]
pub(super) struct ColorReset {
    slot: u8,
    owned: Arc<AtomicBool>,
}

impl ColorReset {
    pub(super) fn release(&self, out: &mut impl Write) -> io::Result<()> {
        if self.owned.load(Ordering::Relaxed) {
            write!(out, "\x1b]{}\x1b\\", 100 + self.slot)?;
            self.owned.store(false, Ordering::Relaxed);
        }
        Ok(())
    }
}

impl DynamicColor {
    #[cfg(any(not(windows), test))]
    pub(super) fn background() -> Self {
        Self::new(11)
    }

    pub(super) fn cursor() -> Self {
        Self::new(12)
    }

    fn new(slot: u8) -> Self {
        Self {
            requested: None,
            reset: ColorReset {
                slot,
                owned: Arc::default(),
            },
        }
    }

    #[cfg(any(not(windows), test))]
    pub(super) fn reset_handle(&self) -> ColorReset {
        self.reset.clone()
    }

    pub(super) fn set(&mut self, out: &mut impl Write, color: Option<Color>) -> io::Result<()> {
        let color = match color {
            Some(Color::Rgb(r, g, b)) => Some((r, g, b)),
            _ => None,
        };
        if color == self.requested && self.reset.owned.load(Ordering::Relaxed) == color.is_some() {
            return Ok(());
        }
        self.apply(out, color)?;
        self.requested = color;
        Ok(())
    }

    pub(super) fn release(&self, out: &mut impl Write) -> io::Result<()> {
        self.reset.release(out)
    }

    pub(super) fn reapply(&self, out: &mut impl Write) -> io::Result<()> {
        self.apply(out, self.requested)
    }

    fn apply(&self, out: &mut impl Write, color: Option<(u8, u8, u8)>) -> io::Result<()> {
        let Some((r, g, b)) = color else {
            return self.release(out);
        };
        write!(
            out,
            "\x1b]{};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}\x1b\\",
            self.reset.slot
        )?;
        self.reset.owned.store(true, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_colors_only_release_owned_slots_and_reapply_after_suspend() {
        let mut output = Vec::new();
        let mut bg = DynamicColor::background();
        let mut cursor = DynamicColor::cursor();
        let panic_reset = cursor.reset_handle();
        bg.release(&mut output).unwrap();
        panic_reset.release(&mut output).unwrap();
        let red = Some(Color::Rgb(255, 0, 0));
        cursor.set(&mut output, red).unwrap();
        cursor.set(&mut output, red).unwrap();
        assert_eq!(output, b"\x1b]12;rgb:ffff/0000/0000\x1b\\");
        output.clear();
        panic_reset.release(&mut output).unwrap();
        cursor.release(&mut output).unwrap();
        cursor.reapply(&mut output).unwrap();
        cursor.set(&mut output, None).unwrap();
        cursor.set(&mut output, None).unwrap();
        assert_eq!(
            output,
            b"\x1b]112\x1b\\\x1b]12;rgb:ffff/0000/0000\x1b\\\x1b]112\x1b\\"
        );
        output.clear();
        bg.set(&mut output, red).unwrap();
        bg.set(&mut output, None).unwrap();
        assert_eq!(output, b"\x1b]11;rgb:ffff/0000/0000\x1b\\\x1b]111\x1b\\");
    }
}
