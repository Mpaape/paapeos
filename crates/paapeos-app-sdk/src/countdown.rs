//! A countdown block, for a rest between sets.

use paapeos_core::presentation::ui::{Action, Block};

/// A countdown to `ends_at` (RFC 3339), lasting `seconds`, with a heading
/// and what can be done once it ends. Each front end counts by its own clock
/// from the time of the answer; at the end it says so in words and offers
/// `action` when there is one.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::countdown;
/// use paapeos_app_sdk::ui::{Action, Block};
///
/// let block = countdown(
///     "Rest",
///     "2027-01-01T00:01:30Z",
///     90,
///     Some(Action {
///         label: "Next set".into(),
///         url: "https://gym.example.org/next".into(),
///         target: None,
///     }),
/// );
/// assert!(matches!(block, Block::Countdown { seconds: 90, .. }));
/// ```
#[must_use]
pub fn countdown(
    title: impl Into<String>,
    ends_at: impl Into<String>,
    seconds: u32,
    action: impl Into<Option<Action>>,
) -> Block {
    Block::Countdown {
        title: title.into(),
        ends_at: ends_at.into(),
        seconds,
        action: action.into(),
    }
}
