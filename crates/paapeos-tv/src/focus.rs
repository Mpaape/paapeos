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
    /// The first row is the bar of places, and this its current place.
    bar: Option<usize>,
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
            bar: None,
        }
    }

    /// Focus on a screen whose first row is the bar of places, where
    /// `current` is the place on the screen. Focus starts under the bar, up
    /// from the first row reaches the current place, and down goes back to
    /// where focus was. Only a screen with nothing else has focus in the
    /// bar from the start.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_tv::focus::{Focus, Key, Outcome, Position};
    ///
    /// // Five places, the third on the screen, then a row of four things.
    /// let mut focus = Focus::under_bar(&[5, 4], 2);
    /// focus.press(Key::Right);
    /// assert_eq!(focus.position(), Some(Position { row: 1, column: 1 }));
    /// assert_eq!(
    ///     focus.press(Key::Up),
    ///     Outcome::Moved(Position { row: 0, column: 2 })
    /// );
    /// assert_eq!(
    ///     focus.press(Key::Down),
    ///     Outcome::Moved(Position { row: 1, column: 1 })
    /// );
    /// ```
    #[must_use]
    pub fn under_bar(lengths: &[usize], current: usize) -> Focus {
        let mut focus = Focus::new(lengths);
        focus.bar = Some(current);
        if let Some(column) = focus.columns.first_mut() {
            *column = current;
        }
        focus.row = focus.nearest_row(0).unwrap_or(0);
        focus
    }

    /// Whether focus is in the bar of places.
    #[must_use]
    pub fn in_bar(&self) -> bool {
        self.bar.is_some() && self.row == 0
    }

    /// Where focus is on the place itself: under the bar, when it is in it.
    #[must_use]
    pub fn on_place(&self) -> Position {
        let row = if self.in_bar() {
            self.nearest_row(0).unwrap_or(0)
        } else {
            self.row
        };
        Position {
            row,
            column: self.column_of(row),
        }
    }

    /// Puts focus on exactly this thing; `false` when it is not there.
    pub fn go(&mut self, at: Position) -> bool {
        let there = self.lengths.get(at.row).is_some_and(|n| at.column < *n);
        if there {
            self.row = at.row;
            self.columns[at.row] = at.column;
        }
        there
    }

    /// Where a row was left, or is entered.
    #[must_use]
    pub fn column_of(&self, row: usize) -> usize {
        let last = self.lengths.get(row).map_or(0, |n| n.saturating_sub(1));
        self.columns.get(row).map_or(0, |column| *column.min(&last))
    }

    /// Makes focus enter a row at this thing, without moving it.
    pub fn enter_at(&mut self, at: Position) {
        if let Some(column) = self.columns.get_mut(at.row) {
            *column = at.column;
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
    /// a screen drawn again may have fewer rows or shorter ones. The bar of
    /// places is not returned to.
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
        let mut next = match self.bar {
            Some(current) => Focus::under_bar(lengths, current),
            None => Focus::new(lengths),
        };
        for (row, column) in self.columns.iter().enumerate().take(lengths.len()) {
            next.columns[row] = *column;
        }
        if let Some(position) = self.position() {
            // In the bar because there was nothing else: it goes to what came.
            let waiting = self.in_bar()
                && self.bar == Some(position.column)
                && self.lengths.iter().skip(1).all(|&n| n == 0);
            if self.in_bar() && !waiting {
                next.go(Position {
                    column: position.column.min(next.lengths[0].saturating_sub(1)),
                    ..position
                });
            } else {
                next.restore(position);
            }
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
                if let (0, Some(current)) = (row, self.bar) {
                    self.columns[0] = current;
                }
                self.moved()
            }
            None => Outcome::Stayed,
        }
    }

    fn moved(&self) -> Outcome {
        self.position().map_or(Outcome::Ignored, Outcome::Moved)
    }

    /// The row with something to focus that is nearest to `row`: itself,
    /// else the nearest above, else the nearest below, else the bar.
    fn nearest_row(&self, row: usize) -> Option<usize> {
        let last = self.lengths.len().checked_sub(1)?;
        let row = row.min(last);
        let first = usize::from(self.bar.is_some());
        (first..=row)
            .rev()
            .chain(row + 1..=last)
            .chain(0..first)
            .find(|&candidate| self.lengths[candidate] > 0)
    }
}

/// How far a screen slides up to show a row whole, with `margin` of the next
/// one under it. `tops` are the tops of the rows down to that one, `bottom`
/// its end, `view` what is seen at once and `whole` all there is. It stops
/// where a row begins, so that none is cut at the top.
///
/// # Examples
///
/// ```
/// use paapeos_tv::focus::slide_up;
///
/// // The second row is in view already; the third is not.
/// assert_eq!(slide_up(&[0, 540], 880, 980, 96, 1300), 0);
/// assert_eq!(slide_up(&[0, 540, 900], 1240, 980, 96, 1300), 540);
/// ```
#[must_use]
pub fn slide_up(tops: &[i32], bottom: i32, view: i32, margin: i32, whole: i32) -> i32 {
    let beyond = bottom + margin - view;
    if beyond <= 0 || whole <= view {
        return 0;
    }
    tops.iter()
        .copied()
        .find(|top| *top >= beyond)
        .or(tops.last().copied())
        .unwrap_or(0)
        .max(0)
}

/// How far a row slides sideways: the thing before the one in focus stays in
/// sight at the start, and the last one ends where the screen's margin is.
/// `before` is where the thing before starts, `whole` the length of the row.
#[must_use]
pub fn slide_along(before: i32, whole: i32, view: i32) -> i32 {
    before.min(whole - view).max(0)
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
    fn the_bar_of_places_is_reached_from_the_first_row_and_left_to_it() {
        let mut focus = Focus::under_bar(&[6, 0, 2, 5], 1);
        assert_eq!(focus.position(), Some(at(2, 0)));
        focus.press(Key::Right);
        focus.press(Key::Down);
        assert_eq!(focus.press(Key::Up), Outcome::Moved(at(2, 1)));
        assert!(!focus.in_bar());
        assert_eq!(focus.press(Key::Up), Outcome::Moved(at(0, 1)));
        assert!(focus.in_bar());
        assert_eq!(focus.press(Key::Up), Outcome::Stayed);
        focus.press(Key::Right);
        focus.press(Key::Right);
        assert_eq!(focus.on_place(), at(2, 1));
        assert_eq!(focus.press(Key::Down), Outcome::Moved(at(2, 1)));
        // It is entered at the current place, wherever it was left.
        assert_eq!(focus.press(Key::Up), Outcome::Moved(at(0, 1)));
    }

    #[test]
    fn focus_returns_to_the_place_and_not_to_its_bar() {
        let mut focus = Focus::under_bar(&[6, 0, 2], 3);
        focus.restore(at(0, 4));
        assert_eq!(focus.position(), Some(at(2, 0)));
        assert!(focus.go(at(0, 4)), "a pointer may");
        assert!(!focus.go(at(1, 0)));
        assert_eq!(focus.position(), Some(at(0, 4)));
        // A place with nothing to focus leaves only the bar.
        assert_eq!(Focus::under_bar(&[6, 0], 3).position(), Some(at(0, 3)));
        // A row that went is looked for below before the bar.
        let mut focus = Focus::under_bar(&[6, 2, 2], 0);
        focus.press(Key::Right);
        assert_eq!(focus.resized(&[6, 0, 2]).position(), Some(at(2, 0)));
    }

    #[test]
    fn what_arrives_takes_focus_from_a_bar_nobody_moved_in() {
        let waiting = Focus::under_bar(&[4, 0], 0);
        assert_eq!(waiting.position(), Some(at(0, 0)));
        assert_eq!(waiting.resized(&[6, 2, 5]).position(), Some(at(1, 0)));
        // Somebody is choosing another place: it stays there.
        let mut moved = waiting.clone();
        moved.press(Key::Right);
        assert_eq!(moved.resized(&[6, 2, 5]).position(), Some(at(0, 1)));
        // The place is drawn again while focus is in its bar.
        let mut in_bar = Focus::under_bar(&[6, 2], 0);
        in_bar.press(Key::Up);
        assert_eq!(in_bar.resized(&[6, 2, 1]).position(), Some(at(0, 0)));
    }

    #[test]
    fn a_row_is_entered_at_the_thing_in_use() {
        let mut focus = Focus::under_bar(&[6, 1, 8], 0);
        focus.enter_at(at(2, 4));
        assert_eq!(focus.position(), Some(at(1, 0)));
        assert_eq!(focus.press(Key::Down), Outcome::Moved(at(2, 4)));
        // Beyond the row: its last thing. Beyond the screen: nothing.
        focus.enter_at(at(2, 40));
        focus.enter_at(at(9, 1));
        assert_eq!(focus.position(), Some(at(2, 7)));
    }

    #[test]
    fn rows_slide_by_whole_things() {
        // Everything is in view: nothing slides, even with no room for the
        // margin.
        assert_eq!(slide_up(&[0, 500], 950, 980, 96, 975), 0);
        // Small rows slide by one, not by a screen.
        let tops: Vec<i32> = (0..20).map(|row| row * 100).collect();
        assert_eq!(slide_up(&tops[..=9], 1000, 980, 96, 2000), 200);
        // A row larger than the screen starts at its own top.
        assert_eq!(slide_up(&[0, 300], 2000, 980, 96, 2000), 300);
        assert_eq!(slide_up(&[], 2000, 980, 96, 2000), 0);

        assert_eq!(slide_along(0, 3000, 1728), 0);
        assert_eq!(slide_along(368, 3000, 1728), 368);
        assert_eq!(slide_along(2600, 3000, 1728), 1272);
        assert_eq!(slide_along(368, 1000, 1728), 0, "a short row never moves");
    }

    #[test]
    fn every_sequence_of_keys_leaves_focus_on_something() {
        // A small exhaustive walk: whatever is pressed, focus is on a thing
        // that exists.
        let lengths = [2, 0, 3, 1];
        let keys = [Key::Up, Key::Down, Key::Left, Key::Right, Key::Enter];
        let mut sequence = [0_usize; 6];
        loop {
            for mut focus in [Focus::new(&lengths), Focus::under_bar(&lengths, 1)] {
                for &index in &sequence {
                    focus.press(keys[index]);
                    let here = focus.position().expect("something is in focus");
                    assert!(here.column < lengths[here.row]);
                }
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
