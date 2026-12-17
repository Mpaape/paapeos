//! Where the person has been: the places behind the one on screen.
//!
//! The return key goes back one place, with focus where it was left there.
//! At the first place there is nothing behind, and the application asks to
//! be closed.

use crate::focus::Position;

/// The places opened one from another, the first at the bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History<P> {
    behind: Vec<(P, Position)>,
    current: P,
}

/// What going back did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Back {
    /// The place before is the current one again; focus goes to where it
    /// was left there.
    Returned(Position),
    /// There is no place before: the application should close.
    Leave,
}

impl<P> History<P> {
    /// A history that starts at `home`.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_tv::focus::Position;
    /// use paapeos_tv::nav::{Back, History};
    ///
    /// let mut history = History::new("home");
    /// let left_at = Position { row: 1, column: 2 };
    /// history.open("diagnosis", left_at);
    /// assert_eq!(*history.current(), "diagnosis");
    /// assert_eq!(history.back(), Back::Returned(left_at));
    /// assert_eq!(*history.current(), "home");
    /// assert_eq!(history.back(), Back::Leave);
    /// ```
    #[must_use]
    pub fn new(home: P) -> History<P> {
        History {
            behind: Vec::new(),
            current: home,
        }
    }

    /// The place on screen.
    #[must_use]
    pub fn current(&self) -> &P {
        &self.current
    }

    /// How many places are behind the current one.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.behind.len()
    }

    /// Opens `place` from the current one, remembering where focus was.
    pub fn open(&mut self, place: P, left_at: Position) {
        let from = std::mem::replace(&mut self.current, place);
        self.behind.push((from, left_at));
    }

    /// Goes back one place.
    pub fn back(&mut self) -> Back {
        match self.behind.pop() {
            Some((place, left_at)) => {
                self.current = place;
                Back::Returned(left_at)
            }
            None => Back::Leave,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_returns_through_every_place_in_order() {
        let mut history = History::new(0);
        for place in 1..=3 {
            history.open(
                place,
                Position {
                    row: place,
                    column: place * 2,
                },
            );
        }
        assert_eq!(history.depth(), 3);
        for place in (1..=3).rev() {
            assert_eq!(
                history.back(),
                Back::Returned(Position {
                    row: place,
                    column: place * 2
                })
            );
            assert_eq!(*history.current(), place - 1);
        }
        assert_eq!(history.back(), Back::Leave);
        // Asking again changes nothing.
        assert_eq!(history.back(), Back::Leave);
        assert_eq!(*history.current(), 0);
    }
}
