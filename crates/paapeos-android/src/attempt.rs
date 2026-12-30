//! One attempt to sign in to a server: from its address to the shell, or to
//! the next question for the person. The window runs it on a thread of its own
//! and shows what it says.
//!
//! What it needs to go on after Android ended the application is kept as it
//! goes: the address of a server that asks for a sign-in, the name typed, and
//! a request that waits for approval ([`auth::waiting`]). The password is not.

use crate::auth::{self, FinishError, Given, Next};
use crate::entry::Entry;
use crate::page::{Problem, Screen};
use crate::place;
use crate::update::Newer;
use paapeos_core::session::PasswordSignIn;
use paapeos_desktop::signin::{
    AsksCode, CodeError, CodeRefused, PasswordError, Refused, TypedCode, Wake,
};
use paapeos_desktop::vault::Vault;
use std::path::Path;

/// How the person signs in to a server that asks for it.
#[derive(Debug)]
pub enum Way {
    /// As far as what is known goes: with the request that waits there, or
    /// the name kept from the last time; else they are asked.
    Known,
    /// They are asked who signs in, whatever is known.
    Asked,
    /// With their name and their password.
    Password(PasswordSignIn),
    /// With the code typed after them, for a user with a second factor (ADR
    /// 90).
    Code {
        /// The sign-in that waits for it.
        asks: AsksCode,
        /// What was typed.
        typed: TypedCode,
        /// On the page of a recovery code.
        recovery: bool,
    },
    /// With another device, which lets in whoever has this name.
    Device(String),
}

/// How an attempt is made.
#[derive(Debug)]
pub struct Attempt {
    /// The server, or an invitation of it.
    pub entry: Entry,
    /// Where the address came from.
    pub given: Given,
    /// How the person signs in.
    pub way: Way,
    /// The name kept from the last time.
    pub kept: Option<String>,
    /// The server let everybody in until a moment ago.
    pub now: bool,
}

/// What an attempt came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Came {
    /// To the shell, with the credential when the server wants one.
    In(Option<String>),
    /// To a question for the person.
    To(Box<Screen>),
}

/// Signs in to the server of `attempt`, saying what to `show` meanwhile. What
/// is kept between starts is in `directory`, and the secrets in `vault`; the
/// wait for an approval asks the server at once whenever `wake` says so. When
/// the server asks for a sign-in and hands out a newer version of this client,
/// `tell` hears of it before any page is shown.
///
/// # Errors
/// What to tell the person when it could not go on.
pub async fn sign_in(
    attempt: Attempt,
    vault: &impl Vault,
    directory: &Path,
    wake: &Wake,
    show: impl Fn(Screen),
    tell: impl Fn(Newer),
) -> Result<Came, Problem> {
    let Attempt {
        entry,
        given,
        way,
        mut kept,
        now,
    } = attempt;
    let server = entry.server.as_str();
    if let Some(ticket) = entry.ticket() {
        let credential = auth::redeem_invitation(server, ticket, vault)
            .await
            .map_err(|error| Problem::finish(server, &error, 0))?;
        // Not remembering it only means seeing the form once more.
        let _ = place::used(directory, ticket);
        return Ok(Came::In(Some(credential)));
    }
    let password = |name: String, refused| {
        Came::To(Box::new(Screen::Password {
            url: server.to_owned(),
            name,
            refused,
            now,
        }))
    };
    let code = |asks, recovery, refused: Option<CodeRefused>| {
        Came::To(Box::new(Screen::Code {
            url: server.to_owned(),
            asks,
            recovery,
            refused,
        }))
    };
    let (known, typed) = match way {
        Way::Known => (true, None),
        Way::Asked => (false, None),
        Way::Device(name) => (false, Some(name)),
        Way::Password(ask) => {
            let name = ask.name.clone();
            // Not remembering it only means typing it again.
            let _ = place::save_name(directory, &name);
            match auth::with_password(server, ask, vault).await {
                Ok(credential) => return Ok(Came::In(Some(credential))),
                Err(FinishError::Password(PasswordError::Refused(refused))) => {
                    return Ok(password(name, Some(refused)));
                }
                Err(FinishError::Password(PasswordError::AsksCode(asks))) => {
                    // The next start goes on with it.
                    let _ = place::save(directory, &entry.server);
                    return Ok(code(asks, false, None));
                }
                // Nobody has one any more: what the server offers now follows.
                Err(FinishError::Password(PasswordError::NotOffered)) => {
                    kept = Some(name);
                    (false, None)
                }
                Err(error) => return Err(Problem::finish(server, &error, 0)),
            }
        }
        Way::Code {
            asks,
            typed,
            recovery,
        } => {
            return match auth::with_code(server, &asks, typed, vault).await {
                Ok(credential) => Ok(Came::In(Some(credential))),
                Err(FinishError::Code(CodeError::Refused(refused))) => {
                    Ok(code(asks, recovery, Some(refused)))
                }
                Err(FinishError::Code(CodeError::Over)) => {
                    Ok(password(asks.name, Some(Refused::Over)))
                }
                Err(error) => Err(Problem::finish(server, &error, 0)),
            };
        }
    };
    let next = auth::next(Some(server), given, vault).await;
    let answered = match &next {
        Next::Shell(_) | Next::Ask => false,
        // What it answered may be of a time this client does not know.
        Next::Failed(error) => {
            !error.untrusted_authority()
                && !error.failure().is_some_and(|(kind, _)| kind.recovers())
        }
        Next::Password | Next::Approve | Next::Confirm | Next::Revoked => true,
    };
    // Not of a server a link brought: any page may hold one, and a stranger's
    // would offer its own package in this application's name.
    if answered && given != Given::Linked {
        if let Some(newer) = auth::newer(server).await {
            tell(newer);
        }
    }
    match &next {
        Next::Shell(credential) => return Ok(Came::In(credential.clone())),
        Next::Confirm => {
            return Ok(Came::To(Box::new(Screen::Address {
                value: entry.link(),
                problem: None,
            })))
        }
        Next::Revoked => return Err(Problem::Revoked),
        Next::Failed(error) => return Err(Problem::client(server, error)),
        Next::Ask | Next::Password | Next::Approve => {}
    }
    if given != Given::Linked {
        // It answered, and asks who comes. Android may end the application
        // while the person looks a password up or has the request approved.
        let _ = place::save(directory, &entry.server);
    }
    if known && given != Given::Linked {
        // The application was ended while the person read the code.
        if let Some(asks) = auth::asks_code(server, vault) {
            return Ok(code(asks, false, None));
        }
    }
    let waiting = if known && given != Given::Linked {
        auth::waiting(server, vault)
    } else {
        None
    };
    let approval = match waiting {
        Some(approval) => {
            // It may have been approved long ago.
            wake.now();
            approval
        }
        None => {
            let name = match (&next, typed) {
                (_, Some(name)) => {
                    let _ = place::save_name(directory, &name);
                    name
                }
                (Next::Password, None) => return Ok(password(kept.unwrap_or_default(), None)),
                (_, None) => match auth::who(None, kept.clone().filter(|_| known), given) {
                    Some(name) => name,
                    None => {
                        return Ok(Came::To(Box::new(Screen::Name {
                            url: server.to_owned(),
                            name: kept.unwrap_or_default(),
                            wrong: false,
                        })))
                    }
                },
            };
            auth::request_approval(server, &name, vault)
                .await
                .map_err(|error| Problem::client(server, &error))?
        }
    };
    show(Screen::Approval {
        url: server.to_owned(),
        verification: approval.verification.clone(),
        user_code: approval.user_code.clone(),
        verification_uri: approval.verification_uri.clone(),
        link: approval.verification_uri_complete.clone(),
        expires_in: approval.expires_in,
        now,
    });
    auth::finish_approval(server, &approval, vault, wake)
        .await
        .map(|credential| Came::In(Some(credential)))
        .map_err(|error| Problem::finish(server, &error, approval.expires_in))
}

#[cfg(test)]
mod tests;
