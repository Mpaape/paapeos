//! The `[auth.oidc]` section: single sign-on with an OpenID Connect
//! provider (ADR 17). Off unless `[auth] mode = "oidc"`.
//!
//! ```toml
//! [auth]
//! mode = "oidc"
//!
//! [auth.oidc]
//! provider_name = "Example ID"
//! issuer = "https://id.example.com/realms/lab"
//! client_id = "paapeos"
//! client_secret_file = "/run/secrets/paapeos/oidc-client-secret"
//! operator_groups = ["lab-admins"]
//! viewer_groups = ["family"]
//! member_groups = ["kids"]
//! ```

use paapeos_app::sso::{Confirm, RoleMapping, SsoConfig};
use paapeos_core::roster::Roster;
use serde::Deserialize;
use std::path::PathBuf;

/// The path the provider sends browsers back to.
pub const CALLBACK_PATH: &str = "/login/sso/callback";

/// How paapeOS signs people in with an OpenID Connect provider.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OidcSettings {
    /// The provider's name on the sign-in button: "Sign in with …".
    pub provider_name: String,
    /// The issuer identifier, exactly as the provider writes it in its
    /// metadata (`https://…`; plain `http` only on this machine, for tests).
    pub issuer: String,
    /// paapeOS's client id at the provider.
    pub client_id: String,
    /// A file holding the client secret, read at start. Leave it out for a
    /// public client (PKCE still protects the code).
    #[serde(default)]
    pub client_secret_file: Option<PathBuf>,
    /// Where the provider sends browsers back: by default
    /// `server.public_url` and `/login/sso/callback`.
    #[serde(default)]
    pub redirect_url: Option<String>,
    /// The scopes asked for, besides `openid`. By default `profile` and
    /// `email`; many providers need `groups` too for the role claim.
    #[serde(default = "default_scopes")]
    pub scopes: Vec<String>,
    /// The claim that gives the role: a name, or a dotted path into nested
    /// claims. `groups` by default.
    #[serde(default = "default_role_claim")]
    pub role_claim: String,
    /// Values of the role claim that make someone an operator.
    #[serde(default)]
    pub operator_groups: Vec<String>,
    /// Values of the role claim that make someone a viewer.
    #[serde(default)]
    pub viewer_groups: Vec<String>,
    /// Values of the role claim that make someone a member: a person who
    /// sees only the sections, apps and actions shown to members (ADR 22).
    #[serde(default)]
    pub member_groups: Vec<String>,
    /// The claim that names the person. `preferred_username` by default;
    /// the subject when it is missing.
    #[serde(default = "default_name_claim")]
    pub name_claim: String,
    /// Whether to read the userinfo endpoint too, for providers that keep
    /// groups out of the ID token. Off by default.
    #[serde(default)]
    pub userinfo: bool,
    /// What proves that somebody is at the provider now, before a role that
    /// may act is granted: `authentication` (the default) or `session`.
    #[serde(default)]
    pub confirm: ConfirmBy,
    /// Whether signing out of paapeOS offers signing out at the provider
    /// too, when it supports RP-initiated logout. On by default.
    #[serde(default = "yes")]
    pub logout: bool,
    /// How long one sign-in with the provider is trusted, in hours: the
    /// session it opens, remembered or not, and every device it approves,
    /// ends this long after it. Signing in with the provider again reads
    /// the person's groups again, so a change of group at the provider
    /// reaches paapeOS within this time. 168 (a week) by default; 1 to
    /// 9600.
    #[serde(default = "default_reauthenticate_after_hours")]
    pub reauthenticate_after_hours: u64,
}

/// `[auth.oidc] confirm` ([`Confirm`], ADR 84).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmBy {
    /// They authenticated at the provider again, and it says when.
    #[default]
    Authentication,
    /// They chose the same account at the provider again. Whoever sits at
    /// their unlocked browser can do it too.
    Session,
}

fn default_reauthenticate_after_hours() -> u64 {
    168
}

fn default_scopes() -> Vec<String> {
    vec!["profile".to_string(), "email".to_string()]
}

fn default_role_claim() -> String {
    "groups".to_string()
}

fn default_name_claim() -> String {
    "preferred_username".to_string()
}

fn yes() -> bool {
    true
}

/// Whether `url` is an `https` address, or a plain `http` one on this
/// machine (`localhost`, `127.0.0.1`, `[::1]`), with no query or fragment.
fn acceptable_url(url: &str) -> bool {
    let rest = if let Some(rest) = url.strip_prefix("https://") {
        rest
    } else if let Some(rest) = url.strip_prefix("http://") {
        let host = rest.split(['/', ':']).next().unwrap_or_default();
        let local = matches!(host, "localhost" | "127.0.0.1") || rest.starts_with("[::1]");
        if !local {
            return false;
        }
        rest
    } else {
        return false;
    };
    !rest.is_empty()
        && !rest.starts_with('/')
        && !rest.contains(['?', '#', ' ', '@'])
        && !rest.chars().any(char::is_control)
}

impl OidcSettings {
    /// Checks the section and reads the client secret: what the single
    /// sign-on use case takes. `public_base` is `server.public_url`, the
    /// base of the default redirect URL. Nothing is fetched from the
    /// provider here.
    ///
    /// # Errors
    ///
    /// A sentence naming the key: an empty or long provider name; an issuer
    /// or redirect URL that is not `https` (or local `http`); a redirect URL
    /// that does not end in `/login/sso/callback`, or none when
    /// `server.public_url` is unset; an empty client id or claim; a secret
    /// file that cannot be read or is empty. Whether anybody could sign in
    /// depends on the people too: [`OidcSettings::lets_somebody_in`].
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_web::sso::OidcSettings;
    ///
    /// let settings: OidcSettings = toml::from_str(r#"
    ///     provider_name = "Example ID"
    ///     issuer = "https://id.example.com"
    ///     client_id = "paapeos"
    ///     viewer_groups = ["family"]
    /// "#)?;
    /// let config = settings.config(Some("https://paapeos.example.com"))?;
    /// assert_eq!(config.redirect_uri, "https://paapeos.example.com/login/sso/callback");
    /// assert_eq!(config.post_logout_redirect_uri, "https://paapeos.example.com/login");
    /// assert!(settings.config(None).is_err(), "no address to come back to");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn config(&self, public_base: Option<&str>) -> Result<SsoConfig, String> {
        let name = self.provider_name.trim();
        if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
            return Err("auth.oidc.provider_name must be a name of 1 to 40 characters".to_string());
        }
        if !acceptable_url(&self.issuer) {
            return Err(format!(
                "auth.oidc.issuer must be an https:// address, exactly as the provider writes it (got {:?})",
                self.issuer
            ));
        }
        if self.client_id.trim().is_empty() {
            return Err("auth.oidc.client_id is empty".to_string());
        }
        let redirect_uri = match (&self.redirect_url, public_base) {
            (Some(url), _) => url.trim().to_string(),
            (None, Some(base)) => format!("{}{CALLBACK_PATH}", base.trim_end_matches('/')),
            (None, None) => {
                return Err(
                    "auth.oidc needs the address the provider sends browsers back to: set server.public_url, or auth.oidc.redirect_url".to_string(),
                )
            }
        };
        if !acceptable_url(&redirect_uri) || !redirect_uri.ends_with(CALLBACK_PATH) {
            return Err(format!(
                "auth.oidc.redirect_url must be an https:// address ending in {CALLBACK_PATH} (got {redirect_uri:?})"
            ));
        }
        let post_logout_redirect_uri =
            format!("{}/login", redirect_uri.trim_end_matches(CALLBACK_PATH));
        if self.role_claim.trim().is_empty() || self.name_claim.trim().is_empty() {
            return Err("auth.oidc.role_claim and name_claim must not be empty".to_string());
        }
        if !(1..=9600).contains(&self.reauthenticate_after_hours) {
            return Err(format!(
                "auth.oidc.reauthenticate_after_hours must be 1 to 9600 (got {})",
                self.reauthenticate_after_hours
            ));
        }
        let groups = |list: &[String]| -> Vec<String> {
            list.iter()
                .map(|group| group.trim().to_string())
                .filter(|group| !group.is_empty())
                .collect()
        };
        let (operator, viewer, member) = (
            groups(&self.operator_groups),
            groups(&self.viewer_groups),
            groups(&self.member_groups),
        );
        let client_secret = match &self.client_secret_file {
            Some(path) => {
                let secret = std::fs::read_to_string(path).map_err(|error| {
                    format!(
                        "auth.oidc.client_secret_file: cannot read {}: {error}",
                        path.display()
                    )
                })?;
                let secret = secret.trim().to_string();
                if secret.is_empty() {
                    return Err(format!(
                        "auth.oidc.client_secret_file: {} is empty",
                        path.display()
                    ));
                }
                Some(secret)
            }
            None => None,
        };
        Ok(SsoConfig {
            issuer: self.issuer.clone(),
            client_id: self.client_id.trim().to_string(),
            client_secret,
            redirect_uri,
            post_logout_redirect_uri,
            scopes: self
                .scopes
                .iter()
                .map(|scope| scope.trim().to_string())
                .filter(|scope| !scope.is_empty())
                .collect(),
            name_claim: self.name_claim.trim().to_string(),
            roles: RoleMapping {
                claim: self.role_claim.trim().to_string(),
                operator,
                viewer,
                member,
            },
            userinfo: self.userinfo,
            logout: self.logout,
            reauthenticate_after: self.reauthenticate_after_hours * 3600,
            confirm: match self.confirm {
                ConfirmBy::Authentication => Confirm::Authentication,
                ConfirmBy::Session => Confirm::Session,
            },
        })
    }

    /// Whether anybody could sign in with the provider: a group is listed,
    /// or a person of `roster` has an account there.
    ///
    /// # Errors
    ///
    /// A sentence naming the keys, when neither is so.
    pub fn lets_somebody_in(&self, roster: &Roster) -> Result<(), String> {
        let groups = [
            &self.operator_groups,
            &self.viewer_groups,
            &self.member_groups,
        ];
        let listed = groups
            .into_iter()
            .flatten()
            .any(|group| !group.trim().is_empty());
        if listed || roster.has_accounts() {
            return Ok(());
        }
        Err("auth.oidc lists no operator_groups, viewer_groups nor member_groups, and no person has accounts ([people.<name>] accounts): nobody could sign in with the provider".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(extra: &str) -> OidcSettings {
        toml::from_str(&format!(
            "provider_name = \"Example ID\"\nissuer = \"https://id.example.com\"\nclient_id = \"paapeos\"\noperator_groups = [\"lab-admins\"]\n{extra}"
        ))
        .unwrap()
    }

    const BASE: Option<&str> = Some("https://paapeos.example.com/");

    #[test]
    fn defaults_ask_for_profile_and_map_groups() {
        let config = parse("").config(BASE).unwrap();
        assert_eq!(config.scopes, ["profile", "email"]);
        assert_eq!(config.roles.claim, "groups");
        assert_eq!(config.name_claim, "preferred_username");
        assert!(config.client_secret.is_none());
        assert!(config.logout && !config.userinfo);
        assert_eq!(config.reauthenticate_after, 168 * 3600);
        assert_eq!(config.confirm, Confirm::Authentication);
        let session = parse("confirm = \"session\"").config(BASE).unwrap();
        assert_eq!(session.confirm, Confirm::Session);
        assert_eq!(
            parse("reauthenticate_after_hours = 12")
                .config(BASE)
                .unwrap()
                .reauthenticate_after,
            12 * 3600
        );
        for hours in [0, 9601] {
            let refused = parse(&format!("reauthenticate_after_hours = {hours}")).config(BASE);
            assert!(refused.unwrap_err().contains("reauthenticate_after_hours"));
        }
    }

    #[test]
    fn addresses_must_be_https_or_local() {
        for issuer in [
            "http://id.example.com",
            "id.example.com",
            "https://",
            "https://id.example.com?x=1",
            "https://user@id.example.com",
        ] {
            let settings = OidcSettings {
                issuer: issuer.to_string(),
                ..parse("")
            };
            assert!(settings.config(BASE).is_err(), "{issuer}");
        }
        let local = OidcSettings {
            issuer: "http://127.0.0.1:5556/dex".into(),
            ..parse("")
        };
        assert!(local.config(Some("http://localhost:8080")).is_ok());
        assert!(
            parse("redirect_url = \"https://paapeos.example.com/elsewhere\"")
                .config(BASE)
                .is_err()
        );
        let prefixed =
            parse("redirect_url = \"https://lab.example.com/paapeos/login/sso/callback\"")
                .config(None)
                .unwrap();
        assert_eq!(
            prefixed.post_logout_redirect_uri,
            "https://lab.example.com/paapeos/login"
        );
    }

    #[test]
    fn nobody_in_any_group_or_an_unreadable_secret_is_refused() {
        let none = OidcSettings {
            operator_groups: vec![" ".into()],
            ..parse("")
        };
        let roster = |raw: &str| Roster::from_table(&toml::from_str(raw).unwrap()).unwrap();
        let nobody = roster("[people.ana]\nrole = \"operator\"\n");
        let refused = none.lets_somebody_in(&nobody).unwrap_err();
        assert!(refused.contains("nobody"), "{refused}");
        let ana = roster("[people.ana]\nrole = \"member\"\naccounts = [\"ana@example.com\"]\n");
        assert_eq!(none.lets_somebody_in(&ana), Ok(()), "an account is enough");
        assert_eq!(parse("").lets_somebody_in(&nobody), Ok(()), "so is a group");
        let missing = parse("client_secret_file = \"/nonexistent/paapeos-oidc-secret\"");
        assert!(missing.config(BASE).unwrap_err().contains("cannot read"));
        assert!(toml::from_str::<OidcSettings>("provider_name = \"x\"\nissuer = \"https://x\"\nclient_id = \"x\"\nclient_secret = \"inline\"").is_err(), "a secret never goes inline");
    }

    #[test]
    fn the_secret_is_read_from_its_file_and_trimmed() {
        let dir = std::env::temp_dir().join(format!("paapeos-oidc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("secret");
        std::fs::write(&file, "s3cret-from-a-file\n").unwrap();
        let settings = OidcSettings {
            client_secret_file: Some(file.clone()),
            ..parse("")
        };
        let config = settings.config(BASE).unwrap();
        assert_eq!(config.client_secret.as_deref(), Some("s3cret-from-a-file"));
        std::fs::write(&file, "  \n").unwrap();
        assert!(settings.config(BASE).unwrap_err().contains("empty"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
