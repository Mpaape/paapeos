//! The people who sign in, as the settings screens show them (ADR 30):
//! the ways in the configuration gives, the sessions, the credentials. It
//! reuses what exists (ADR 12, 17, 22): the composition root hands the
//! web's authentication over as a [`Directory`]; nothing here signs anyone
//! in.

use crate::sso::Link;
use paapeos_core::async_trait;
use paapeos_core::credentials::{ActorKind, CredentialRecord};
use paapeos_core::model::{time, AuditEvent, Principal, Role};
use paapeos_core::session::SessionRecord;

/// A way in the configuration file gives: a token of `[auth]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileToken {
    /// Who holds it.
    pub name: String,
    /// Its role.
    pub role: Role,
}

/// How people sign in, as the file sets it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WaysIn {
    /// The tokens of `[[auth.tokens]]`.
    pub tokens: Vec<FileToken>,
    /// The identity provider's name, when single sign-on is on.
    pub provider: Option<String>,
    /// Whether the provider lets an operator in: some group of it makes
    /// one, or an operator of the roster signed in with an account there.
    pub provider_operators: bool,
    /// The accounts at the provider the people signed in with (ADR 84).
    pub links: Vec<Link>,
}

/// The sessions and credentials, kept by authentication.
#[async_trait]
pub trait Directory: Send + Sync {
    /// How people sign in.
    fn ways_in(&self) -> WaysIn;
    /// The live sessions `viewer` may see.
    ///
    /// # Errors
    ///
    /// When they cannot be read.
    async fn sessions(&self, viewer: &Principal) -> Result<Vec<SessionRecord>, String>;
    /// Ends the session `id` and the devices it approved; `None` when
    /// `by` sees no such session.
    ///
    /// # Errors
    ///
    /// When it cannot be ended or recorded.
    async fn end_session(&self, by: &Principal, id: &str) -> Result<Option<AuditEvent>, String>;
    /// The live sessions of televisions, whoever signed in there, the one
    /// used last first.
    ///
    /// # Errors
    ///
    /// When they cannot be read.
    async fn televisions(&self) -> Result<Vec<SessionRecord>, String>;
    /// Remembers that the session `id` is a television's application.
    ///
    /// # Errors
    ///
    /// When it cannot be written.
    async fn mark_television(&self, id: &str) -> Result<(), String>;
    /// The name people read of the person `name`; never an address.
    fn shown_name(&self, name: &str) -> String;
    /// Everybody who signs in, each with their role: whom the rules of
    /// `[access]` may be asked about.
    fn principals(&self) -> Vec<Principal>;
    /// The credentials issued, for an operator.
    ///
    /// # Errors
    ///
    /// When they cannot be read, or `by` may not list them.
    async fn credentials(&self, by: &Principal) -> Result<Vec<CredentialRecord>, String>;
    /// Revokes the credential `id`; `None` when there is none.
    ///
    /// # Errors
    ///
    /// When it cannot be revoked or recorded.
    async fn revoke_credential(
        &self,
        by: &Principal,
        id: &str,
    ) -> Result<Option<AuditEvent>, String>;
    /// Unlinks the account `address` of the person `name`: the sessions
    /// opened with it end, the address stays theirs, and the next verified
    /// sign-in with it links anew. `None` when it was not linked.
    ///
    /// # Errors
    ///
    /// When it cannot be unlinked or recorded.
    async fn unlink_account(
        &self,
        by: &Principal,
        name: &str,
        address: &str,
    ) -> Result<Option<AuditEvent>, String>;
}

/// Whether revoking the credential `id` would leave no operator a way in:
/// no operator token in the file, no provider group that makes one, and
/// no other live operator credential a person uses (a client) left.
#[must_use]
pub fn last_way_in(ways: &WaysIn, credentials: &[CredentialRecord], id: &str) -> bool {
    let now = time::now_unix();
    let file = ways.tokens.iter().any(|token| token.role == Role::Operator);
    let provider = ways.provider.is_some() && ways.provider_operators;
    let target_is_a_way_in = credentials.iter().any(|credential| {
        credential.id == id && credential.role == Role::Operator && credential.live(now)
    });
    let others = credentials.iter().any(|credential| {
        credential.id != id
            && credential.role == Role::Operator
            && credential.kind == ActorKind::Client
            && credential.live(now)
    });
    target_is_a_way_in && !file && !provider && !others
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::session::SecretDigest;

    fn credential(id: &str, kind: ActorKind, role: Role) -> CredentialRecord {
        CredentialRecord {
            id: id.into(),
            name: format!("program-{id}"),
            kind,
            role,
            reads: Vec::new(),
            owner: "ops".into(),
            created_at: 0,
            expires_at: None,
            secret: SecretDigest([0; 32]),
            last_used_at: None,
            owner_generation: None,
            sso: None,
            came_of: None,
        }
    }

    #[test]
    fn the_last_operator_way_in_is_kept() {
        let phone = credential("a", ActorKind::Client, Role::Operator);
        let reader = credential("b", ActorKind::Agent, Role::Viewer);
        let none = WaysIn::default();
        assert!(last_way_in(&none, &[phone.clone(), reader.clone()], "a"));
        // A viewer's credential is never the way in of an operator.
        assert!(!last_way_in(&none, &[phone.clone(), reader.clone()], "b"));
        let token = WaysIn {
            tokens: vec![FileToken {
                name: "ops".into(),
                role: Role::Operator,
            }],
            ..WaysIn::default()
        };
        assert!(!last_way_in(&token, std::slice::from_ref(&phone), "a"));
        let provider = WaysIn {
            provider: Some("Example ID".into()),
            provider_operators: true,
            ..WaysIn::default()
        };
        assert!(!last_way_in(&provider, std::slice::from_ref(&phone), "a"));
        let second = credential("c", ActorKind::Client, Role::Operator);
        assert!(!last_way_in(&none, &[phone, second], "a"));
    }
}
