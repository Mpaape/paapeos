//! The applications that sign people in with paapeOS, and what one may ask
//! when it sends a browser here (OpenID Connect, ADR 85).
//!
//! `[openid_provider.clients.<id>]` declares each application: where it may
//! be sent back to, whose rule of `[access]` says who enters, and whether a
//! code of an authenticator app is asked. [`OpenIdProvider::read`] looks at
//! a request before anybody is looked for, and says whether what is wrong
//! with it may be told to the application or to the person alone.
//!
//! No I/O, no transport and no product here.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::openid::{OpenIdProvider, Refused};
//!
//! let apps: OpenIdProvider = toml::from_str(r#"
//!     [clients.models]
//!     name = "Models"
//!     secret_file = "/run/secrets/models"
//!     redirect_uris = ["https://models.home.example.org/callback"]
//!     link = "models"
//! "#).unwrap();
//! apps.validate().unwrap();
//!
//! let asked = |redirect: &str| {
//!     [
//!         ("client_id", "models"),
//!         ("redirect_uri", redirect),
//!         ("response_type", "code"),
//!         ("scope", "openid email"),
//!         ("code_challenge", "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"),
//!         ("code_challenge_method", "S256"),
//!     ]
//!     .map(|(name, value)| (name.to_string(), value.to_string()))
//! };
//! let good = asked("https://models.home.example.org/callback");
//! assert_eq!(apps.read(&good).unwrap().client_id, "models");
//! // An address that is not one of the application's is never gone to.
//! let elsewhere = asked("https://models.home.example.org/callback/..");
//! assert!(matches!(apps.read(&elsewhere), Err(Refused::Here(_))));
//! ```

use crate::access::Resource;
use crate::config::Config;
use crate::forward_auth::missing_from;
use crate::sections::check_text;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The longest time a code is good for, in hours: thirty days.
pub const MAX_ASK_AGAIN_HOURS: u64 = 720;
/// After how many hours a code is asked again when nothing else is said.
pub const ASK_AGAIN_HOURS: u64 = 12;
/// The longest `state` and `nonce` that are kept and sent back.
const WORD_MAX: usize = 2048;

/// `[openid_provider]`: the applications that sign people in with paapeOS.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenIdProvider {
    /// `[openid_provider.clients.<id>]`: the id is the `client_id` that the
    /// application is given.
    #[serde(default)]
    pub clients: BTreeMap<String, Client>,
}

/// One application. Exactly one of `link`, `service` and `app` says whose
/// rule of `[access]` decides who enters.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Client {
    /// Its name on the pages of signing in; the id when absent.
    #[serde(default)]
    pub name: Option<String>,
    /// The file with its secret.
    pub secret_file: PathBuf,
    /// Where a browser is sent back to: whole addresses, compared letter by
    /// letter.
    pub redirect_uris: Vec<String>,
    /// Where a browser may go on to after signing out here.
    #[serde(default)]
    pub sign_out_uris: Vec<String>,
    /// The slug of a link of `[[apps]]`.
    #[serde(default)]
    pub link: Option<String>,
    /// The id of a service.
    #[serde(default)]
    pub service: Option<String>,
    /// The id of an installed app.
    #[serde(default)]
    pub app: Option<String>,
    /// Whether a code of an authenticator app is asked for this application.
    #[serde(default = "asked")]
    pub second_factor: bool,
    /// For how many hours who signed in is not asked again; `0` asks at every
    /// entry. Absent: [`ASK_AGAIN_HOURS`] with `second_factor`, and as long as
    /// the session lasts without it.
    #[serde(default)]
    pub ask_again_hours: Option<u64>,
}

fn asked() -> bool {
    true
}

impl Client {
    /// Its name for people.
    #[must_use]
    pub fn shown<'a>(&'a self, id: &'a str) -> &'a str {
        self.name.as_deref().unwrap_or(id)
    }

    /// What the rules of `[access]` are asked about; `None` when it names
    /// none or several, which [`OpenIdProvider::validate`] refuses.
    #[must_use]
    pub fn resource(&self) -> Option<Resource<'_>> {
        Resource::named(
            self.link.as_deref(),
            self.service.as_deref(),
            self.app.as_deref(),
        )
    }

    /// How old, in seconds, what a person proved may be when they enter with
    /// `request`: the shorter of what the operator and the application say.
    /// `None` for as old as their session.
    #[must_use]
    pub fn proof_lasts(&self, request: &Request<'_>) -> Option<u64> {
        let ours = self
            .ask_again_hours
            .or(self.second_factor.then_some(ASK_AGAIN_HOURS))
            .map(|hours| hours.saturating_mul(3600));
        match (ours, request.max_age) {
            (Some(ours), Some(theirs)) => Some(ours.min(theirs)),
            (ours, theirs) => ours.or(theirs),
        }
    }
}

/// What an application asks for, once it is known to be one of ours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request<'a> {
    /// The id of the application.
    pub client_id: &'a str,
    /// The application.
    pub client: &'a Client,
    /// Where the browser goes back to: one of its addresses.
    pub redirect_uri: &'a str,
    /// What it sent to recognise its own request by.
    pub state: Option<&'a str>,
    /// What the ID token repeats.
    pub nonce: Option<&'a str>,
    /// The SHA-256 of the secret that comes with the code (PKCE).
    pub challenge: &'a str,
    /// What it asked to be told.
    pub scopes: Scopes,
    /// That nothing be shown: an answer at once, or none.
    pub silent: bool,
    /// That whoever is there proves again who they are.
    pub again: bool,
    /// How long ago, in seconds, that may have been.
    pub max_age: Option<u64>,
}

/// What an application is told of a person besides who they are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Scopes {
    /// Their name.
    pub profile: bool,
    /// Their address.
    pub email: bool,
    /// Their role.
    pub groups: bool,
}

impl Scopes {
    /// Every scope there is, as an application writes them.
    pub const ALL: [&'static str; 4] = ["openid", "profile", "email", "groups"];

    /// The scopes that `text` names; `None` without `openid`. One that is
    /// not known is left out, as the protocol says.
    #[must_use]
    pub fn read(text: &str) -> Option<Scopes> {
        let has = |name| text.split(' ').any(|scope| scope == name);
        has("openid").then(|| Scopes {
            profile: has("profile"),
            email: has("email"),
            groups: has("groups"),
        })
    }

    /// The same as an application writes them.
    #[must_use]
    pub fn names(self) -> Vec<&'static str> {
        let given = [true, self.profile, self.email, self.groups];
        let all = Scopes::ALL.into_iter().zip(given);
        all.filter_map(|(name, given)| given.then_some(name))
            .collect()
    }
}

/// Why a request is not answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused<'a> {
    /// The person is told, and goes nowhere: it is not known whose request it
    /// is, or where it asks to go is not that application's.
    Here(Unknown),
    /// The application is told, at its own address.
    There {
        /// One of its addresses.
        redirect_uri: &'a str,
        /// What it sent to recognise its own request by.
        state: Option<&'a str>,
        /// The error as the protocol names it.
        error: &'static str,
        /// What is wrong, for whoever reads the application's log.
        why: &'static str,
    },
}

/// What is not known of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unknown {
    /// No application has this id.
    Client,
    /// The application has no such address.
    Address,
}

/// What a parameter of a request says.
fn only<'a>(sent: &'a [(String, String)], name: &str) -> Result<Option<&'a str>, ()> {
    let mut values = sent.iter().filter(|(known, _)| known == name);
    let value = values.next().map(|(_, value)| value.as_str());
    if values.next().is_some() {
        return Err(());
    }
    Ok(value.filter(|value| !value.is_empty()))
}

/// Whether `text` is the SHA-256 of a secret as PKCE writes it.
fn is_challenge(text: &str) -> bool {
    text.len() == 43
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

impl OpenIdProvider {
    /// What the parameters `sent` with a browser ask for.
    ///
    /// # Errors
    ///
    /// [`Refused`], with who may be told.
    pub fn read<'a>(&'a self, sent: &'a [(String, String)]) -> Result<Request<'a>, Refused<'a>> {
        let found = only(sent, "client_id").ok().flatten();
        let (client_id, client) = found
            .and_then(|id| self.clients.get_key_value(id))
            .ok_or(Refused::Here(Unknown::Client))?;
        let redirect_uri = only(sent, "redirect_uri").ok().flatten();
        let redirect_uri = redirect_uri
            .filter(|uri| client.redirect_uris.iter().any(|known| known == uri))
            .ok_or(Refused::Here(Unknown::Address))?;
        // From here on the application is told, at an address of its own.
        let state = only(sent, "state").ok().flatten();
        let no = |error, why| Refused::There {
            redirect_uri,
            state: state.filter(|state| state.len() <= WORD_MAX),
            error,
            why,
        };
        let bad = |why| no("invalid_request", why);
        let one = |name| only(sent, name).map_err(|()| bad("a parameter was sent twice"));
        one("state")?;
        if state.is_some_and(|state| state.len() > WORD_MAX) {
            return Err(bad("state is too long"));
        }
        if one("request")?.is_some() {
            return Err(no("request_not_supported", "request is not read here"));
        }
        if one("request_uri")?.is_some() {
            return Err(no(
                "request_uri_not_supported",
                "request_uri is not read here",
            ));
        }
        match one("response_type")? {
            Some("code") => {}
            Some(_) => {
                return Err(no(
                    "unsupported_response_type",
                    "only response_type=code is answered",
                ))
            }
            None => return Err(bad("response_type is missing")),
        }
        if one("response_mode")?.is_some_and(|mode| mode != "query") {
            return Err(bad("only response_mode=query is answered"));
        }
        let scopes = Scopes::read(one("scope")?.unwrap_or_default())
            .ok_or_else(|| no("invalid_scope", "scope must have openid"))?;
        if one("code_challenge_method")? != Some("S256") {
            return Err(bad("PKCE is required: code_challenge_method=S256"));
        }
        let challenge = one("code_challenge")?
            .filter(|challenge| is_challenge(challenge))
            .ok_or_else(|| bad("PKCE is required: code_challenge is missing or no SHA-256"))?;
        let nonce = one("nonce")?;
        if nonce.is_some_and(|nonce| nonce.len() > WORD_MAX) {
            return Err(bad("nonce is too long"));
        }
        let max_age = one("max_age")?
            .map(str::parse)
            .transpose()
            .map_err(|_| bad("max_age is no number of seconds"))?;
        let prompts: Vec<&str> = one("prompt")?.unwrap_or_default().split(' ').collect();
        let silent = prompts.contains(&"none");
        if silent && prompts.len() > 1 {
            return Err(bad("prompt=none stands alone"));
        }
        Ok(Request {
            client_id,
            client,
            redirect_uri,
            state,
            nonce,
            challenge,
            scopes,
            silent,
            again: prompts
                .iter()
                .any(|prompt| matches!(*prompt, "login" | "select_account")),
            max_age,
        })
    }

    /// Whether a browser that signed out here may go on to `address`, one of
    /// those of `client_id`, or of any application when it does not say which.
    #[must_use]
    pub fn may_go_on_to(&self, client_id: Option<&str>, address: &str) -> bool {
        self.clients
            .iter()
            .filter(|(id, _)| client_id.is_none_or(|asked| asked == id.as_str()))
            .any(|(_, client)| client.sign_out_uris.iter().any(|known| known == address))
    }

    /// Checks what this section says by itself.
    ///
    /// # Errors
    ///
    /// A sentence naming the first key that breaks a rule.
    pub fn validate(&self) -> Result<(), String> {
        for (id, client) in &self.clients {
            let key = format!("openid_provider.clients.{id}");
            if !crate::credentials::valid_name(id) {
                return Err(format!(
                    "{key}: not a valid id (1 to 64 letters, digits, - _ .)"
                ));
            }
            if let Some(name) = &client.name {
                check_text(name, 1, 60).map_err(|rule| format!("{key}.name {rule}"))?;
            }
            if client.redirect_uris.is_empty() {
                return Err(format!(
                    "{key}.redirect_uris: name the address the application is sent back to"
                ));
            }
            for (list, addresses) in [
                ("redirect_uris", &client.redirect_uris),
                ("sign_out_uris", &client.sign_out_uris),
            ] {
                if let Some(bad) = addresses.iter().find(|address| !good_address(address)) {
                    return Err(format!(
                        "{key}.{list}: \"{}\" is not one whole https:// address, without a wildcard, a user or a fragment (http:// only for localhost)",
                        bad.escape_debug()
                    ));
                }
            }
            if client.resource().is_none() {
                return Err(format!(
                    "{key}: give exactly one of link, service and app, whose rule of [access] decides who gets in"
                ));
            }
            if client
                .ask_again_hours
                .is_some_and(|hours| hours > MAX_ASK_AGAIN_HOURS)
            {
                return Err(format!(
                    "{key}.ask_again_hours must be from 0 to {MAX_ASK_AGAIN_HOURS}"
                ));
            }
        }
        Ok(())
    }

    /// Checks this section against the rest of the configuration: `config`,
    /// once every service is in it, whether the server is `open` to who did
    /// not sign in, and its `public_url`.
    ///
    /// # Errors
    ///
    /// A sentence naming the first key that breaks a rule.
    pub fn check(
        &self,
        config: &Config,
        open: bool,
        public_url: Option<&str>,
    ) -> Result<(), String> {
        if open {
            return Err(
                "[openid_provider] needs auth.mode = \"token\" (or \"oidc\"): an open server knows nobody"
                    .to_string(),
            );
        }
        if !public_url.is_some_and(|url| url.trim().starts_with("https://")) {
            return Err(
                "[openid_provider] needs server.public_url, an https:// address: it is the name the applications know this server by"
                    .to_string(),
            );
        }
        for (id, client) in &self.clients {
            let key = format!("openid_provider.clients.{id}");
            if let Some(missing) = missing_from(config, &key, client.resource()) {
                return Err(missing);
            }
        }
        Ok(())
    }
}

/// Whether `address` is one a browser may be sent to with a code: `https`, or
/// `http` on the same machine, with nothing that two readers read
/// differently.
fn good_address(address: &str) -> bool {
    let (rest, secure) = match (
        address.strip_prefix("https://"),
        address.strip_prefix("http://"),
    ) {
        (Some(rest), _) => (rest, true),
        (_, Some(rest)) => (rest, false),
        _ => return false,
    };
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    let host = match authority.rsplit_once(':') {
        // The colons of an IPv6 address are inside its brackets.
        Some((host, port)) if !port.contains(']') => {
            if port.parse::<u16>().is_err() {
                return false;
            }
            host
        }
        _ => authority,
    };
    !host.is_empty()
        && (secure || matches!(host, "localhost" | "127.0.0.1" | "[::1]"))
        && address.bytes().all(|c| c.is_ascii_graphic())
        && !address.contains(['#', '\\', '*', '"', '<', '>'])
        && !authority.contains('@')
}

#[cfg(test)]
mod tests;
