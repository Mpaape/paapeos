//! Focus on a screen of rows, moved by the keys of a remote control.
//!
//! A television has no pointer: exactly one thing is in focus, and the four
//! arrows move it. A screen is a list of rows, each with some number of
//! things; a row with none (a sentence, a heading) is skipped. Each row
//! remembers where it was left, so going down and up again lands on the same
//! thing.
//!
//! Nothing here knows a browser: the rules are tested as plain Rust.

/// A key of the remote control, as the application understands it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// The up arrow.
    Up,
    /// The down arrow.
    Down,
    /// The left arrow.
    Left,
    /// The right arrow.
    Right,
    /// The centre key: open what is in focus.
    Enter,
    /// The return key: go back one place.
    Back,
    /// The one key that pauses a film and goes on with it.
    PlayPause,
    /// Go on with a film.
    Play,
    /// Pause a film.
    Pause,
    /// Leave a film.
    Stop,
    /// Go back in a film.
    Rewind,
    /// Go on in a film.
    Forward,
    /// Any other key; ignored.
    Other,
}

impl Key {
    /// The key of a `keydown` event, from its `keyCode`.
    ///
    /// The arrows and Enter have the codes every browser uses; `10009` is
    /// the return key of a Tizen remote and `4` the back key an Android
    /// remote sends. Escape and Backspace go back too, so the application
    /// is driven from a keyboard on a desk. The keys of a player have the
    /// codes of a Tizen remote and those of a keyboard with media keys.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_tv::focus::Key;
    ///
    /// assert_eq!(Key::from_code(10009), Key::Back);
    /// assert_eq!(Key::from_code(39), Key::Right);
    /// assert_eq!(Key::from_code(65), Key::Other);
    /// ```
    #[must_use]
    pub fn from_code(code: u32) -> Key {
        match code {
            37 => Key::Left,
            38 => Key::Up,
            39 => Key::Right,
            40 => Key::Down,
            13 => Key::Enter,
            10009 | 4 | 27 | 8 => Key::Back,
            10252 | 179 => Key::PlayPause,
            415 => Key::Play,
            19 => Key::Pause,
            413 | 178 => Key::Stop,
            412 | 177 => Key::Rewind,
            417 | 176 => Key::Forward,
            _ => Key::Other,
        }
    }
}

/// A row and a place in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Position {
    /// The row, counted from the top of the screen.
    pub row: usize,
    /// The thing in that row, counted from its start.
    pub column: usize,
}

/// What a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Focus moved to another thing.
    Moved(Position),
    /// Focus was at an edge and stayed.
    Stayed,
    /// Enter: open the thing in focus.
    Open(Position),
    /// Back: leave this screen.
    Back,
    /// A key that means nothing here, or a screen with nothing to focus.
    Ignored,
}

/// Where focus is on one screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Focus {
    lengths: Vec<usize>,
    columns: Vec<usize>,
    row: usize,
}

impl Focus {
    /// Focus on the first thing of a screen whose rows have these lengths.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_tv::focus::{Focus, Key, Outcome, Position};
    ///
    /// // A heading (nothing to focus), then rows of three and two things.
    /// let mut focus = Focus::new(&[0, 3, 2]);
    /// assert_eq!(focus.position(), Some(Position { row: 1, column: 0 }));
    /// focus.press(Key::Right);
    /// focus.press(Key::Right);
    /// // Each row keeps its own place: down starts the next row at its first
    /// // thing.
    /// assert_eq!(
    ///     focus.press(Key::Down),
    ///     Outcome::Moved(Position { row: 2, column: 0 })
    /// );
    /// // And up again is where the row above was left.
    /// assert_eq!(
    ///     focus.press(Key::Up),
    ///     Outcome::Moved(Position { row: 1, column: 2 })
    /// );
    /// ```
    #[must_use]
    pub fn new(lengths: &[usize]) -> Focus {
        let row = lengths.iter().position(|&n| n > 0).unwrap_or(0);
        Focus {
            lengths: lengths.to_vec(),
            columns: vec![0; lengths.len()],
            row,
        }
    }

    /// The thing in focus; `None` when the screen has nothing to focus.
    #[must_use]
    pub fn position(&self) -> Option<Position> {
        let length = *self.lengths.get(self.row)?;
        (length > 0).then(|| Position {
            row: self.row,
            column: self.columns[self.row].min(length - 1),
        })
    }

    /// Puts focus where it was before, as near as the screen still allows:
    /// a screen drawn again may have fewer rows or shorter ones.
    pub fn restore(&mut self, position: Position) {
        let Some(row) = self.nearest_row(position.row) else {
            return;
        };
        self.row = row;
        if row == position.row {
            self.columns[row] = position.column.min(self.lengths[row] - 1);
        }
    }

    /// The same focus on a screen whose rows changed length, as after the
    /// server answered again.
    #[must_use]
    pub fn resized(&self, lengths: &[usize]) -> Focus {
        let mut next = Focus::new(lengths);
        for (row, column) in self.columns.iter().enumerate().take(lengths.len()) {
            next.columns[row] = *column;
        }
        if let Some(position) = self.position() {
            next.restore(position);
        }
        next
    }

    /// Applies a key and says what it did.
    pub fn press(&mut self, key: Key) -> Outcome {
        if key == Key::Back {
            return Outcome::Back;
        }
        let Some(here) = self.position() else {
            return Outcome::Ignored;
        };
        match key {
            Key::Enter => Outcome::Open(here),
            Key::Left if here.column > 0 => self.column(here.column - 1),
            Key::Right if here.column + 1 < self.lengths[here.row] => self.column(here.column + 1),
            Key::Up => self.row((0..here.row).rev().find(|&row| self.lengths[row] > 0)),
            Key::Down => {
                self.row((here.row + 1..self.lengths.len()).find(|&row| self.lengths[row] > 0))
            }
            Key::Left | Key::Right => Outcome::Stayed,
            // Those of a player mean something only over a film.
            Key::Back
            | Key::PlayPause
            | Key::Play
            | Key::Pause
            | Key::Stop
            | Key::Rewind
            | Key::Forward
            | Key::Other => Outcome::Ignored,
        }
    }

    fn column(&mut self, column: usize) -> Outcome {
        self.columns[self.row] = column;
        self.moved()
    }

    fn row(&mut self, row: Option<usize>) -> Outcome {
        match row {
            Some(row) => {
                self.row = row;
                self.moved()
            }
            None => Outcome::Stayed,
        }
    }

    fn moved(&self) -> Outcome {
        self.position().map_or(Outcome::Ignored, Outcome::Moved)
    }

    /// The row with something to focus that is nearest to `row`: itself,
    /// else the nearest above, else the nearest below.
    fn nearest_row(&self, row: usize) -> Option<usize> {
        let last = self.lengths.len().checked_sub(1)?;
        let row = row.min(last);
        (0..=row)
            .rev()
            .chain(row + 1..=last)
            .find(|&candidate| self.lengths[candidate] > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(row: usize, column: usize) -> Position {
        Position { row, column }
    }

    #[test]
    fn the_codes_of_a_remote_and_of_a_keyboard() {
        assert_eq!(Key::from_code(37), Key::Left);
        assert_eq!(Key::from_code(38), Key::Up);
        assert_eq!(Key::from_code(39), Key::Right);
        assert_eq!(Key::from_code(40), Key::Down);
        assert_eq!(Key::from_code(13), Key::Enter);
        for (code, key) in [
            (10252, Key::PlayPause),
            (415, Key::Play),
            (19, Key::Pause),
            (413, Key::Stop),
            (412, Key::Rewind),
            (417, Key::Forward),
        ] {
            assert_eq!(Key::from_code(code), key);
            let mut focus = Focus::new(&[2]);
            assert_eq!(focus.press(key), Outcome::Ignored);
        }
        for back in [10009, 4, 27, 8] {
            assert_eq!(Key::from_code(back), Key::Back);
        }
        assert_eq!(Key::from_code(0), Key::Other);
    }

    #[test]
    fn a_screen_with_nothing_to_focus_ignores_arrows_but_still_goes_back() {
        for lengths in [&[][..], &[0, 0][..]] {
            let mut focus = Focus::new(lengths);
            assert_eq!(focus.position(), None);
            for key in [Key::Up, Key::Down, Key::Left, Key::Right, Key::Enter] {
                assert_eq!(focus.press(key), Outcome::Ignored);
            }
            assert_eq!(focus.press(Key::Back), Outcome::Back);
        }
    }

    #[test]
    fn focus_stops_at_every_edge() {
        let mut focus = Focus::new(&[2, 2]);
        assert_eq!(focus.press(Key::Left), Outcome::Stayed);
        assert_eq!(focus.press(Key::Up), Outcome::Stayed);
        assert_eq!(focus.press(Key::Right), Outcome::Moved(at(0, 1)));
        assert_eq!(focus.press(Key::Right), Outcome::Stayed);
        assert_eq!(focus.press(Key::Down), Outcome::Moved(at(1, 0)));
        assert_eq!(focus.press(Key::Down), Outcome::Stayed);
        assert_eq!(focus.position(), Some(at(1, 0)));
    }

    #[test]
    fn rows_with_nothing_are_stepped_over() {
        let mut focus = Focus::new(&[0, 1, 0, 0, 4, 0]);
        assert_eq!(focus.position(), Some(at(1, 0)));
        assert_eq!(focus.press(Key::Down), Outcome::Moved(at(4, 0)));
        assert_eq!(focus.press(Key::Down), Outcome::Stayed);
        assert_eq!(focus.press(Key::Up), Outcome::Moved(at(1, 0)));
        assert_eq!(focus.press(Key::Up), Outcome::Stayed);
    }

    #[test]
    fn each_row_remembers_its_own_column() {
        let mut focus = Focus::new(&[5, 5]);
        for _ in 0..3 {
            focus.press(Key::Right);
        }
        assert_eq!(focus.press(Key::Down), Outcome::Moved(at(1, 0)));
        focus.press(Key::Right);
        assert_eq!(focus.press(Key::Up), Outcome::Moved(at(0, 3)));
        assert_eq!(focus.press(Key::Down), Outcome::Moved(at(1, 1)));
    }

    #[test]
    fn enter_opens_what_is_in_focus_and_other_keys_do_nothing() {
        let mut focus = Focus::new(&[3]);
        focus.press(Key::Right);
        assert_eq!(focus.press(Key::Enter), Outcome::Open(at(0, 1)));
        assert_eq!(focus.press(Key::Other), Outcome::Ignored);
        assert_eq!(focus.position(), Some(at(0, 1)));
    }

    #[test]
    fn restoring_lands_as_near_as_the_screen_allows() {
        let mut focus = Focus::new(&[3, 0, 2]);
        focus.restore(at(2, 1));
        assert_eq!(focus.position(), Some(at(2, 1)));
        // The column is beyond the row: its last thing.
        focus.restore(at(0, 9));
        assert_eq!(focus.position(), Some(at(0, 2)));
        // The row has nothing: the nearest above.
        focus.restore(at(1, 0));
        assert_eq!(focus.position(), Some(at(0, 2)));
        // The row is beyond the screen: the last that has something.
        focus.restore(at(9, 0));
        assert_eq!(focus.position(), Some(at(2, 1)));
    }

    #[test]
    fn a_screen_drawn_again_keeps_focus_where_it_can() {
        let mut focus = Focus::new(&[1, 4, 4]);
        focus.press(Key::Down);
        focus.press(Key::Right);
        focus.press(Key::Right);
        assert_eq!(focus.position(), Some(at(1, 2)));
        // The row got shorter.
        assert_eq!(focus.resized(&[1, 2, 4]).position(), Some(at(1, 1)));
        // The row lost everything: the nearest above.
        assert_eq!(focus.resized(&[1, 0, 4]).position(), Some(at(0, 0)));
        // Rows were added: the same place.
        assert_eq!(focus.resized(&[1, 4, 4, 6]).position(), Some(at(1, 2)));
        // Nothing is left.
        assert_eq!(focus.resized(&[]).position(), None);
    }

    #[test]
    fn every_sequence_of_keys_leaves_focus_on_something() {
        // A small exhaustive walk: whatever is pressed, focus is on a thing
        // that exists.
        let lengths = [2, 0, 3, 1];
        let keys = [Key::Up, Key::Down, Key::Left, Key::Right, Key::Enter];
        let mut sequence = [0_usize; 6];
        loop {
            let mut focus = Focus::new(&lengths);
            for &index in &sequence {
                focus.press(keys[index]);
                let here = focus.position().expect("something is in focus");
                assert!(here.column < lengths[here.row]);
            }
            let mut digit = 0;
            loop {
                if digit == sequence.len() {
                    return;
                }
                sequence[digit] += 1;
                if sequence[digit] < keys.len() {
                    break;
                }
                sequence[digit] = 0;
                digit += 1;
            }
        }
    }
}
