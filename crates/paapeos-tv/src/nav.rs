//! Where the person has been, the places behind the one on screen, and
//! which places the bar offers them.
//!
//! The return key goes back one place, with focus where it was left there.
//! At the first place there is nothing behind, and the application asks to
//! be closed.
//!
//! The bar holds what is done on a television: watch, ask for a title, play.
//! What else paapeOS has is on its other clients. It offers only what the
//! signed-in account may open ([`Account`]).

use crate::focus::Position;
use paapeos_core::model::Role;
use serde::Deserialize;

/// A place the bar offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// What the household watches.
    Home,
    /// The media catalogue: in the bar, one entry for each library.
    Library,
    /// The games of the house.
    Games,
    /// The titles asked for that are on their way.
    Requests,
    /// Find a title and ask for it.
    Request,
    /// This television: who is signed in, the house, signing out.
    ThisTv,
}

/// The answer of `GET /api/v1/whoami`, as far as the television needs it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Whoami {
    /// Whether somebody signed in. It is required, so that the body of a
    /// refusal is not read as an answer.
    pub signed_in: bool,
    /// Who the credential is for: `person/device` for an approved device.
    #[serde(default)]
    pub name: Option<String>,
    /// Their role.
    pub role: Option<Role>,
    /// How the server lets people in: `open` is a house where nobody signs
    /// in.
    #[serde(default)]
    pub mode: Option<String>,
}

impl Whoami {
    /// Whether nobody is signed in where somebody has to be.
    #[must_use]
    pub fn nobody(&self) -> bool {
        !self.signed_in && self.mode.as_deref() != Some("open")
    }
}

/// What the signed-in account may open, as far as the server has said.
/// Before it says anything, every place is offered.
///
/// # Examples
///
/// ```
/// use paapeos_tv::nav::{Account, Entry};
///
/// let mut account = Account::default();
/// assert!(account.bar().contains(&Entry::Games));
/// account.refuse(Entry::Games);
/// assert!(!account.bar().contains(&Entry::Games));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    who: Option<Whoami>,
    refused: Vec<Entry>,
}

impl Account {
    /// Takes who the server says the credential is for.
    pub fn signed_in_as(&mut self, who: Whoami) {
        self.who = Some(who);
    }

    /// Who the server said the credential is for, once it did.
    #[must_use]
    pub fn who(&self) -> Option<&Whoami> {
        self.who.as_ref()
    }

    /// Takes a refusal: the server does not show `entry` to this account.
    pub fn refuse(&mut self, entry: Entry) {
        if !self.refused.contains(&entry) {
            self.refused.push(entry);
        }
    }

    /// Whether `entry` is offered.
    #[must_use]
    pub fn may_open(&self, entry: Entry) -> bool {
        !self.refused.contains(&entry)
    }

    /// The bar of places, on top of every screen but a film's.
    #[must_use]
    pub fn bar(&self) -> Vec<Entry> {
        [
            Entry::Home,
            Entry::Library,
            Entry::Games,
            Entry::Requests,
            Entry::Request,
            Entry::ThisTv,
        ]
        .into_iter()
        .filter(|entry| self.may_open(*entry))
        .collect()
    }
}

/// The most libraries that stand in the bar by their own names.
pub const LIBRARIES: usize = 4;

/// How many of `count` libraries the bar names, with `others` more places in
/// it (Games, Requests). When not all of them, one more entry leads to every
/// library, and takes the room of a name.
///
/// # Examples
///
/// ```
/// use paapeos_tv::nav::named;
///
/// assert_eq!(named(4, 0), 4);
/// assert_eq!(named(6, 0), 4);
/// assert_eq!(named(6, 2), 2);
/// ```
#[must_use]
pub fn named(count: usize, others: usize) -> usize {
    let room = (LIBRARIES + 1).saturating_sub(others).max(2);
    if count <= room.min(LIBRARIES) {
        count
    } else {
        room - 1
    }
}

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
    /// history.open("a film", left_at);
    /// assert_eq!(*history.current(), "a film");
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

    /// The place on screen and those behind it, the nearest first.
    pub fn trail(&self) -> impl Iterator<Item = &P> {
        std::iter::once(&self.current).chain(self.behind.iter().rev().map(|(place, _)| place))
    }

    /// Turns to `place` from the bar of places: only the first place stays
    /// behind it, however deep the person was. Answers where focus was left
    /// when `place` is that first place.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_tv::focus::Position;
    /// use paapeos_tv::nav::History;
    ///
    /// let mut history = History::new("home");
    /// let left_at = Position { row: 1, column: 2 };
    /// history.open("a film", left_at);
    /// assert_eq!(history.turn("series", Position::default()), None);
    /// assert_eq!(history.depth(), 1);
    /// assert_eq!(history.turn("home", Position::default()), Some(left_at));
    /// assert_eq!(history.depth(), 0);
    /// ```
    pub fn turn(&mut self, place: P, left_at: Position) -> Option<Position>
    where
        P: PartialEq,
    {
        let from = std::mem::replace(&mut self.current, place);
        self.behind.push((from, left_at));
        self.behind.truncate(1);
        let at = self
            .behind
            .first()
            .filter(|(first, _)| *first == self.current)
            .map(|(_, at)| *at);
        if at.is_some() {
            self.behind.clear();
        }
        at
    }

    /// Goes back one place when `open` says that somebody may be there, else
    /// stays and asks to leave: from the sign-in place, back never leads to
    /// a place that would only ask for the sign-in again.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_tv::focus::Position;
    /// use paapeos_tv::nav::{Back, History};
    ///
    /// let mut history = History::new("home");
    /// history.open("sign in", Position::default());
    /// assert_eq!(history.back_if(|place| *place != "home"), Back::Leave);
    /// assert_eq!(*history.current(), "sign in");
    /// ```
    pub fn back_if(&mut self, open: impl FnOnce(&P) -> bool) -> Back {
        if self.behind.last().is_some_and(|(place, _)| open(place)) {
            self.back()
        } else {
            Back::Leave
        }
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
    fn the_bar_holds_what_is_done_on_a_television_and_nothing_else() {
        for role in ["member", "viewer", "operator"] {
            let answer = format!(r#"{{"signed_in":true,"name":"ana/tv","role":"{role}"}}"#);
            let mut account = Account::default();
            account.signed_in_as(serde_json::from_str(&answer).unwrap());
            assert_eq!(
                account.bar(),
                [
                    Entry::Home,
                    Entry::Library,
                    Entry::Games,
                    Entry::Requests,
                    Entry::Request,
                    Entry::ThisTv,
                ],
                "{role}"
            );
        }
    }

    #[test]
    fn a_place_the_server_refused_is_not_offered_again() {
        let mut account = Account::default();
        account.refuse(Entry::Request);
        // Who is signed in is asked again, and the refusal stands.
        let open: Whoami =
            serde_json::from_str(r#"{"signed_in":false,"name":null,"role":null}"#).unwrap();
        account.signed_in_as(open.clone());
        assert!(!account.bar().contains(&Entry::Request));
        assert!(account.may_open(Entry::ThisTv));
        assert_eq!(account.who(), Some(&open));
    }

    #[test]
    fn nobody_is_missing_where_nobody_signs_in() {
        let who = |json: &str| serde_json::from_str::<Whoami>(json).unwrap();
        assert!(who(r#"{"mode":"token","signed_in":false}"#).nobody());
        assert!(who(r#"{"signed_in":false}"#).nobody());
        assert!(!who(r#"{"mode":"open","signed_in":false}"#).nobody());
        assert!(!who(r#"{"mode":"token","signed_in":true}"#).nobody());
    }

    #[test]
    fn the_body_of_a_refusal_is_no_answer_about_who_is_signed_in() {
        assert!(serde_json::from_str::<Whoami>(r#"{"error":"sign in"}"#).is_err());
    }

    #[test]
    fn libraries_give_way_to_the_other_places_of_the_bar() {
        // Every library has a name in the bar, or one entry leads to all.
        for (others, most) in [(0, 4), (1, 4), (2, 3)] {
            for count in 0..=most {
                assert_eq!(named(count, others), count, "{count} with {others}");
            }
            assert_eq!(
                named(most + 1, others),
                if others == 0 { 4 } else { most - 1 }
            );
            assert_eq!(named(40, others), named(most + 1, others));
        }
    }

    #[test]
    fn from_signing_in_back_leads_only_where_nobody_has_to_be_signed_in() {
        let left_at = Position { row: 3, column: 0 };
        let mut history = History::new("home");
        history.open("this television", left_at);
        history.open("sign in", left_at);
        let open = |place: &&str| *place == "this television";
        assert_eq!(history.back_if(open), Back::Returned(left_at));
        history.open("a library", left_at);
        history.open("sign in", left_at);
        assert_eq!(history.back_if(open), Back::Leave);
        assert_eq!((*history.current(), history.depth()), ("sign in", 3));
    }

    #[test]
    fn the_bar_leaves_only_the_first_place_behind() {
        let left = |row| Position { row, column: 0 };
        let mut history = History::new(0);
        history.open(1, left(5));
        history.open(2, left(6));
        assert_eq!(history.trail().copied().collect::<Vec<_>>(), [2, 1, 0]);
        assert_eq!(history.turn(3, left(7)), None);
        assert_eq!(history.trail().copied().collect::<Vec<_>>(), [3, 0]);
        // The first place itself: with focus where it was left there.
        assert_eq!(history.turn(0, left(8)), Some(left(5)));
        assert_eq!(history.back(), Back::Leave);
        // From the first place to itself, as asking for it again.
        assert_eq!(history.turn(0, left(9)), Some(left(9)));
        assert_eq!(history.turn(4, left(3)), None);
        assert_eq!(history.back(), Back::Returned(left(3)));
    }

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
