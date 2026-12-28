//! Counts and wrapping for change motions in ordinary buffers and diff reviews.

use editor_core::movement::Direction;

/// All cursors in a motion share the same count and report one status message.
pub struct HunkMotion {
    direction: Direction,
    offset: usize,
    wrap: bool,
    status: Option<&'static str>,
}

impl HunkMotion {
    pub fn new(direction: Direction, count: usize, wrap: bool) -> Self {
        Self {
            direction,
            offset: count.saturating_sub(1),
            wrap,
            status: None,
        }
    }

    /// Wrap only when there is no adjacent hunk. A larger count stops at the edge.
    pub fn target(&mut self, len: usize, adjacent: Option<usize>) -> Option<usize> {
        let Some(last) = len.checked_sub(1) else {
            self.status = Some("No changes in document");
            return None;
        };
        let start = match adjacent {
            Some(index) => index,
            None if self.wrap => {
                self.status = Some("Wrapped around document");
                match self.direction {
                    Direction::Forward => 0,
                    Direction::Backward => last,
                }
            }
            None => {
                self.status = Some("No more changes in document");
                return None;
            }
        };
        Some(match self.direction {
            Direction::Forward => start.saturating_add(self.offset).min(last),
            Direction::Backward => start.saturating_sub(self.offset),
        })
    }

    pub fn status(&self) -> Option<&'static str> {
        self.status
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_diff_has_no_target_even_with_wrapping() {
        let mut motion = HunkMotion::new(Direction::Backward, 2, true);
        assert_eq!(motion.target(0, None), None);
        assert_eq!(motion.status(), Some("No changes in document"));
    }

    #[test]
    fn later_cursors_keep_the_first_wrap_message() {
        let mut motion = HunkMotion::new(Direction::Forward, 2, true);
        assert_eq!(motion.target(3, None), Some(1));
        assert_eq!(motion.target(3, Some(2)), Some(2));
        assert_eq!(motion.status(), Some("Wrapped around document"));
    }
}
