//! Where the person has been, the places behind the one on screen, and
//! which places the menus offer them.
//!
//! The return key goes back one place, with focus where it was left there.
//! At the first place there is nothing behind, and the application asks to
//! be closed.
//!
//! A menu offers only what the signed-in account may open ([`Account`]).

use crate::focus::Position;
use paapeos_core::model::{Module, Role};
use serde::Deserialize;

/// A page the menus offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// The media catalogue.
    Library,
    /// Find a title and ask for it.
    Request,
    /// The server's screen of apps.
    Apps,
    /// The second menu.
    More,
    /// The server's screen of what the media services are doing.
    Activity,
    /// The server's overview of the house's machinery.
    System,
    /// The checks of this television.
    Diagnosis,
}

impl Entry {
    /// The module whose screen of the server this page is; `None` for a page
    /// made of other routes, or of the television's own.
    #[must_use]
    pub fn module(self) -> Option<Module> {
        match self {
            Entry::Apps => Some(Module::Apps),
            Entry::Activity => Some(Module::Media),
            Entry::System => Some(Module::Overview),
            Entry::Library | Entry::Request | Entry::More | Entry::Diagnosis => None,
        }
    }

    /// The page that is the screen of `module`, when a menu has one.
    #[must_use]
    pub fn of_module(module: Module) -> Option<Entry> {
        [Entry::Apps, Entry::Activity, Entry::System]
            .into_iter()
            .find(|entry| entry.module() == Some(module))
    }
}

/// The answer of `GET /api/v1/whoami`, as far as the menus need it.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Whoami {
    /// Whether somebody signed in. It is required, so that the body of a
    /// refusal is not read as an answer.
    pub signed_in: bool,
    /// Their role.
    pub role: Option<Role>,
}

/// What the signed-in account may open, as far as the server has said.
/// Before it says anything, every page is offered.
///
/// # Examples
///
/// ```
/// use paapeos_core::model::Role;
/// use paapeos_tv::nav::{Account, Entry};
///
/// let mut account = Account::default();
/// assert!(account.home().contains(&Entry::Apps));
/// account.signed_in_as(Some(Role::Member));
/// assert_eq!(account.home(), [Entry::Library, Entry::Request, Entry::More]);
/// assert_eq!(account.more(), [Entry::Diagnosis]);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    role: Option<Role>,
    refused: Vec<Entry>,
}

impl Account {
    /// Takes the role the server says the credential has.
    pub fn signed_in_as(&mut self, role: Option<Role>) {
        self.role = role;
    }

    /// Takes a refusal: the server does not show `entry` to this account.
    pub fn refuse(&mut self, entry: Entry) {
        if !self.refused.contains(&entry) {
            self.refused.push(entry);
        }
    }

    /// Whether `entry` is offered. A module's screen is for its audience
    /// (ADR 22), and a member is in that of none.
    #[must_use]
    pub fn may_open(&self, entry: Entry) -> bool {
        !self.refused.contains(&entry)
            && entry
                .module()
                .is_none_or(|module| self.role.is_none_or(|role| role.reaches(module.audience())))
    }

    /// The menu of the home screen.
    #[must_use]
    pub fn home(&self) -> Vec<Entry> {
        self.offered(&[Entry::Library, Entry::Request, Entry::Apps, Entry::More])
    }

    /// The second menu.
    #[must_use]
    pub fn more(&self) -> Vec<Entry> {
        self.offered(&[Entry::Activity, Entry::System, Entry::Diagnosis])
    }

    fn offered(&self, entries: &[Entry]) -> Vec<Entry> {
        entries
            .iter()
            .copied()
            .filter(|entry| self.may_open(*entry))
            .collect()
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

    const HOME: [Entry; 4] = [Entry::Library, Entry::Request, Entry::Apps, Entry::More];
    const MORE: [Entry; 3] = [Entry::Activity, Entry::System, Entry::Diagnosis];

    #[test]
    fn a_member_is_offered_no_screen_of_the_house() {
        let answer: Whoami =
            serde_json::from_str(r#"{"signed_in":true,"name":"kid","role":"member"}"#).unwrap();
        let mut account = Account::default();
        account.signed_in_as(answer.role);
        assert_eq!(
            account.home(),
            [Entry::Library, Entry::Request, Entry::More]
        );
        assert_eq!(account.more(), [Entry::Diagnosis]);
        assert!(!account.may_open(Entry::Activity));
    }

    #[test]
    fn viewers_operators_and_open_mode_are_offered_every_page() {
        for role in [Some(Role::Viewer), Some(Role::Operator), None] {
            let mut account = Account::default();
            account.signed_in_as(role);
            assert_eq!(account.home(), HOME, "{role:?}");
            assert_eq!(account.more(), MORE, "{role:?}");
        }
    }

    #[test]
    fn a_page_the_server_refused_is_not_offered_again() {
        let mut account = Account::default();
        for entry in [Entry::of_module(Module::Media), Some(Entry::Request)]
            .into_iter()
            .flatten()
        {
            account.refuse(entry);
        }
        // Who is signed in is asked again, and the refusal stands.
        account.signed_in_as(Some(Role::Viewer));
        assert_eq!(account.home(), [Entry::Library, Entry::Apps, Entry::More]);
        assert_eq!(account.more(), [Entry::System, Entry::Diagnosis]);
        assert_eq!(Entry::of_module(Module::Infra), None);
    }

    #[test]
    fn the_body_of_a_refusal_is_no_answer_about_who_is_signed_in() {
        assert!(serde_json::from_str::<Whoami>(r#"{"error":"sign in"}"#).is_err());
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
