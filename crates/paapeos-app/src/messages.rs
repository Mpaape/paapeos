//! A person's messages (ADR 26): their inboxes, one conversation, marking
//! read and replying.
//!
//! An inbox is shown only to the person it names, whatever their role (a
//! member as much as an operator, ADR 31): an operator does not read
//! another person's messages, and a program reads them only when its
//! credential was granted them by that person. Nothing a message
//! says is kept, cached, published or audited: a reply or a mark is audited
//! as `messages.reply` or `messages.read`, with the inbox's id and the
//! outcome, and no room, sender or text. Encrypted conversations are said
//! to be encrypted, and a reply to one is refused.

use crate::{Admission, Service};
use paapeos_core::messages::{
    clean_reply, is_conversation_id, InboxEntry, InboxProvider, MessagesRefusal,
    MessagesRefusalKind, MessagesView, ReadRequest, Replied, ReplyRequest, Thread,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::people::{Asker, Own};
use paapeos_core::ports::{ProviderError, Sourced};
use paapeos_core::section::Failure;
use paapeos_core::service::Capability;
use paapeos_core::Section;
use std::time::Instant;

/// Why an inbox granted for reading takes no reply and no mark (ADR 49).
const READ_ONLY: &str = "you are granted to read this inbox, not to write in it";

/// The audit name of a reply.
pub const REPLY_ACTION: &str = "messages.reply";
/// The audit name of marking a conversation read.
pub const READ_ACTION: &str = "messages.read";

fn refused(kind: MessagesRefusalKind, message: impl Into<String>) -> MessagesRefusal {
    MessagesRefusal::new(kind, message)
}

/// A provider's error, as the person reads it. The adapters' messages never
/// quote a message.
fn failed(error: &ProviderError) -> MessagesRefusal {
    match error {
        ProviderError::NotFound(_) => refused(
            MessagesRefusalKind::NotFound,
            "the inbox has no such conversation",
        ),
        other => refused(MessagesRefusalKind::Failed, other.to_string()),
    }
}

impl Service {
    /// The inboxes of the person whose messages `asker` reads, in
    /// configuration order; none for anyone else (ADR 31).
    fn own_inboxes(&self, asker: &Asker) -> Vec<Sourced<dyn InboxProvider>> {
        let Some(person) = asker.owner(Own::Messages) else {
            return Vec::new();
        };
        self.providers
            .inboxes
            .iter()
            .filter(|inbox| inbox.person() == person)
            .cloned()
            .collect()
    }

    /// The inbox `id` `asker` reads, with who acts on it.
    fn own_inbox<'a>(
        &self,
        asker: &'a Asker,
        id: &str,
    ) -> Result<(Sourced<dyn InboxProvider>, &'a Principal), MessagesRefusal> {
        let (Some(who), Some(_)) = (asker.principal(), asker.owner(Own::Messages)) else {
            return Err(refused(
                MessagesRefusalKind::Anonymous,
                "sign in to read your messages",
            ));
        };
        // Whether the inbox exists for someone else is not said.
        self.own_inboxes(asker)
            .into_iter()
            .find(|inbox| inbox.id() == id)
            .map(|inbox| (inbox, who))
            .ok_or_else(|| {
                refused(
                    MessagesRefusalKind::NotFound,
                    "you have no inbox with this id",
                )
            })
    }

    /// The inboxes `asker` reads, read now; nobody else's.
    pub async fn messages(&self, asker: &Asker) -> MessagesView {
        let inboxes = self.own_inboxes(asker);
        let reads = inboxes.iter().map(|inbox| async move {
            let read = match tokio::time::timeout(self.limit, inbox.inbox()).await {
                Ok(Ok(inbox)) => Section::Ready(inbox),
                Ok(Err(error)) => Section::Failed(Failure::from(&error)),
                Err(_) => Section::Failed(Failure::new(
                    paapeos_core::section::FailureKind::Timeout,
                    "timed out",
                )),
            };
            InboxEntry {
                id: inbox.id(),
                name: inbox.name(),
                inbox: read,
            }
        });
        MessagesView {
            person: asker.owner(Own::Messages).map(str::to_string),
            inboxes: futures::future::join_all(reads).await,
        }
    }

    /// One conversation of the inbox `inbox` that `asker` reads.
    ///
    /// # Errors
    ///
    /// A [`MessagesRefusal`]: anonymous, not the caller's inbox, not a
    /// conversation id, or the server failed.
    pub async fn thread(
        &self,
        asker: &Asker,
        inbox: &str,
        conversation: &str,
    ) -> Result<Thread, MessagesRefusal> {
        let (provider, _) = self.own_inbox(asker, inbox)?;
        if !is_conversation_id(conversation) {
            return Err(refused(
                MessagesRefusalKind::Invalid,
                "this is not a conversation id",
            ));
        }
        match tokio::time::timeout(self.limit, provider.thread(conversation)).await {
            Ok(Ok(thread)) => Ok(thread),
            Ok(Err(error)) => Err(failed(&error)),
            Err(_) => Err(refused(MessagesRefusalKind::Failed, "timed out")),
        }
    }

    /// Writes one audit event of `caller` on `inbox`; a refusal that could
    /// not be written is still a refusal, said as unavailable.
    async fn audit_messages(
        &self,
        caller: &Principal,
        action: &str,
        inbox: &str,
        outcome: AuditOutcome,
    ) -> Result<(), MessagesRefusal> {
        let Some(audit) = &self.audit_log else {
            return Err(refused(
                MessagesRefusalKind::Failed,
                "no audit log is configured, so nothing is sent",
            ));
        };
        let event = AuditEvent {
            at: time::rfc3339(time::now_unix()),
            actor: caller.name.clone(),
            action: action.to_string(),
            target: format!(
                "inbox {}",
                inbox.escape_default().take(64).collect::<String>()
            ),
            outcome,
            id: String::new(),
            via: None,
            reason: None,
            operation: None,
        };
        audit.record(event).await.map_err(|error| {
            refused(
                MessagesRefusalKind::Failed,
                format!("the audit log could not be written, so nothing was done: {error}"),
            )
        })
    }

    /// Admits one write of `caller` under the actions' limit.
    async fn admit_messages(
        &self,
        caller: &Principal,
        action: &str,
        inbox: &str,
    ) -> Result<(), MessagesRefusal> {
        match self
            .throttle
            .admit(&caller.name, self.action_limit, Instant::now())
        {
            Admission::Allowed => Ok(()),
            Admission::FirstOver(_) => {
                self.audit_messages(
                    caller,
                    action,
                    inbox,
                    AuditOutcome::Refused("too many actions in a short time".to_string()),
                )
                .await?;
                Err(refused(
                    MessagesRefusalKind::TooMany,
                    "too many actions in a short time",
                ))
            }
            Admission::Over(_) => Err(refused(
                MessagesRefusalKind::TooMany,
                "too many actions in a short time",
            )),
        }
    }

    /// Sends a reply from `caller`'s inbox `inbox`. Audited as
    /// [`REPLY_ACTION`] without the text or the conversation.
    ///
    /// # Errors
    ///
    /// A [`MessagesRefusal`]: anonymous, not the caller's inbox, an invalid
    /// conversation or text, an encrypted conversation, too many, or the
    /// server failed.
    pub async fn reply(
        &self,
        asker: &Asker,
        inbox: &str,
        request: &ReplyRequest,
    ) -> Result<Replied, MessagesRefusal> {
        let (provider, caller) = self.own_inbox(asker, inbox)?;
        self.admit_messages(caller, REPLY_ACTION, inbox).await?;
        let refuse = |kind, reason: &str| {
            let reason = reason.to_string();
            async move {
                self.audit_messages(
                    caller,
                    REPLY_ACTION,
                    inbox,
                    AuditOutcome::Refused(reason.clone()),
                )
                .await?;
                Err(refused(kind, reason))
            }
        };
        if !self.operates(&provider.source, Capability::Messages) {
            return refuse(MessagesRefusalKind::Invalid, READ_ONLY).await;
        }
        let text = match clean_reply(&request.text) {
            Ok(text) => text,
            Err(reason) => return refuse(MessagesRefusalKind::Invalid, &reason).await,
        };
        if !is_conversation_id(&request.conversation) {
            return refuse(
                MessagesRefusalKind::Invalid,
                "this is not a conversation id",
            )
            .await;
        }
        let thread =
            match tokio::time::timeout(self.limit, provider.thread(&request.conversation)).await {
                Ok(Ok(thread)) => thread,
                Ok(Err(error)) => {
                    let refusal = failed(&error);
                    return refuse(refusal.kind, &refusal.message).await;
                }
                Err(_) => return refuse(MessagesRefusalKind::Failed, "timed out").await,
            };
        if thread.conversation.encrypted {
            return refuse(
                MessagesRefusalKind::Encrypted,
                "the conversation is end-to-end encrypted, which paapeOS cannot write to",
            )
            .await;
        }
        self.audit_messages(caller, REPLY_ACTION, inbox, AuditOutcome::Requested)
            .await?;
        let sent =
            tokio::time::timeout(self.limit, provider.reply(&request.conversation, &text)).await;
        let (outcome, answer) = match sent {
            Ok(Ok(message)) => (AuditOutcome::Succeeded, Ok(Replied { message })),
            Ok(Err(error)) => (AuditOutcome::Failed(error.to_string()), Err(failed(&error))),
            Err(_) => (
                AuditOutcome::Failed("timed out".to_string()),
                Err(refused(
                    MessagesRefusalKind::Failed,
                    "timed out: the reply may have been sent",
                )),
            ),
        };
        self.audit_messages(caller, REPLY_ACTION, inbox, outcome)
            .await?;
        answer
    }

    /// Marks a conversation of `caller`'s inbox `inbox` read, up to the
    /// message named, or its newest. Audited as [`READ_ACTION`].
    ///
    /// # Errors
    ///
    /// As [`reply`](Self::reply), but for encryption: an encrypted
    /// conversation can be marked read.
    pub async fn mark_read(
        &self,
        asker: &Asker,
        inbox: &str,
        request: &ReadRequest,
    ) -> Result<(), MessagesRefusal> {
        let (provider, caller) = self.own_inbox(asker, inbox)?;
        self.admit_messages(caller, READ_ACTION, inbox).await?;
        if !self.operates(&provider.source, Capability::Messages) {
            self.audit_messages(
                caller,
                READ_ACTION,
                inbox,
                AuditOutcome::Refused(READ_ONLY.to_string()),
            )
            .await?;
            return Err(refused(MessagesRefusalKind::Invalid, READ_ONLY));
        }
        if !is_conversation_id(&request.conversation)
            || request
                .message
                .as_deref()
                .is_some_and(|message| !is_conversation_id(message))
        {
            return Err(refused(
                MessagesRefusalKind::Invalid,
                "this is not a conversation or message id",
            ));
        }
        let message = match &request.message {
            Some(message) => message.clone(),
            None => {
                let thread =
                    match tokio::time::timeout(self.limit, provider.thread(&request.conversation))
                        .await
                    {
                        Ok(Ok(thread)) => thread,
                        Ok(Err(error)) => return Err(failed(&error)),
                        Err(_) => return Err(refused(MessagesRefusalKind::Failed, "timed out")),
                    };
                match thread.conversation.last.or(thread.messages.last().cloned()) {
                    Some(last) => last.id,
                    // Nothing to mark.
                    None => return Ok(()),
                }
            }
        };
        let outcome = match tokio::time::timeout(
            self.limit,
            provider.mark_read(&request.conversation, &message),
        )
        .await
        {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(failed(&error)),
            Err(_) => Err(refused(MessagesRefusalKind::Failed, "timed out")),
        };
        let audited = match &outcome {
            Ok(()) => AuditOutcome::Succeeded,
            Err(refusal) => AuditOutcome::Failed(refusal.message.clone()),
        };
        self.audit_messages(caller, READ_ACTION, inbox, audited)
            .await?;
        outcome
    }
}

impl Service {
    /// One conversation of `inbox` for the asker of `tx`, as a place with
    /// its buttons (ADR 32).
    ///
    /// # Errors
    ///
    /// As [`Service::thread`].
    pub async fn conversation_screen(
        &self,
        tx: &crate::screens::Texts<'_>,
        inbox: &str,
        conversation: &str,
    ) -> Result<paapeos_core::presentation::ui::Screen, MessagesRefusal> {
        let thread = self.thread(tx.asker, inbox, conversation).await?;
        Ok(crate::screens::messages::conversation(tx, inbox, &thread))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Providers;
    use async_trait::async_trait;
    use paapeos_core::credentials::ActorKind;
    use paapeos_core::messages::{Conversation, Inbox, Message, MessageKind};
    use paapeos_core::model::Role;
    use paapeos_core::people::OwnGrant;
    use paapeos_core::ports::{AuditLog, ProviderResult};
    use paapeos_store::MemoryStore;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    const SECRET_TEXT: &str = "the spare key is under the blue pot";

    #[derive(Default)]
    struct FakeInbox {
        sent: Mutex<Vec<(String, String)>>,
        read: Mutex<Vec<(String, String)>>,
    }

    fn conversation(id: &str, encrypted: bool) -> Conversation {
        Conversation {
            id: id.into(),
            name: id.into(),
            unread: 2,
            mentions: 0,
            encrypted,
            last: Some(Message {
                id: "$last".into(),
                sender: "@bo:example.org".into(),
                at: None,
                kind: if encrypted {
                    MessageKind::Encrypted
                } else {
                    MessageKind::Text
                },
                text: (!encrypted).then(|| SECRET_TEXT.to_string()),
                own: false,
            }),
        }
    }

    #[async_trait]
    impl InboxProvider for FakeInbox {
        fn id(&self) -> String {
            "ana-matrix".into()
        }
        fn name(&self) -> String {
            "Ana's messages".into()
        }
        fn person(&self) -> String {
            "ana".into()
        }
        async fn inbox(&self) -> ProviderResult<Inbox> {
            Ok(Inbox {
                conversations: vec![
                    conversation("!family:example.org", false),
                    conversation("!secret:example.org", true),
                ],
            })
        }
        async fn thread(&self, id: &str) -> ProviderResult<Thread> {
            let encrypted = id.starts_with("!secret");
            Ok(Thread {
                conversation: conversation(id, encrypted),
                messages: Vec::new(),
            })
        }
        async fn mark_read(&self, conversation: &str, message: &str) -> ProviderResult<()> {
            self.read
                .lock()
                .unwrap()
                .push((conversation.into(), message.into()));
            Ok(())
        }
        async fn reply(&self, conversation: &str, text: &str) -> ProviderResult<String> {
            self.sent
                .lock()
                .unwrap()
                .push((conversation.into(), text.into()));
            Ok("$new".into())
        }
    }

    fn service() -> (Service, Arc<FakeInbox>, Arc<MemoryStore>) {
        let inbox = Arc::new(FakeInbox::default());
        let store = Arc::new(MemoryStore::default());
        let providers = Providers {
            inboxes: vec![Sourced::new("chat", inbox.clone())],
            ..Providers::default()
        };
        (
            Service::new(providers, Vec::new(), Duration::from_secs(2)).with_audit(store.clone()),
            inbox,
            store,
        )
    }

    fn who(name: &str, role: Role) -> Asker {
        Asker::person(Principal {
            name: name.into(),
            role,
        })
    }

    #[tokio::test]
    async fn only_the_person_reads_their_inbox_not_even_an_operator() {
        let (service, _inbox, _store) = service();
        let ana = who("ana", Role::Viewer);
        let mine = service.messages(&ana).await;
        assert_eq!(mine.person.as_deref(), Some("ana"));
        assert_eq!(mine.inboxes.len(), 1);
        for other in [
            who("root", Role::Operator),
            who("ana", Role::Machine),
            Asker::nobody(),
        ] {
            let view = service.messages(&other).await;
            assert!(view.inboxes.is_empty(), "{other:?}");
            let refused = service
                .thread(&other, "ana-matrix", "!family:example.org")
                .await
                .unwrap_err();
            assert!(
                matches!(
                    refused.kind,
                    MessagesRefusalKind::NotFound | MessagesRefusalKind::Anonymous
                ),
                "{refused:?}"
            );
            assert!(!serde_json::to_string(&view).unwrap().contains(SECRET_TEXT));
        }
        let root = who("root", Role::Operator);
        let refused = service
            .reply(
                &root,
                "ana-matrix",
                &ReplyRequest {
                    conversation: "!family:example.org".into(),
                    text: "hi".into(),
                },
            )
            .await
            .unwrap_err();
        assert_eq!(refused.kind, MessagesRefusalKind::NotFound);
    }

    #[tokio::test]
    async fn a_reply_is_audited_without_what_it_says_or_where() {
        let (service, inbox, store) = service();
        let ana = who("ana", Role::Viewer);
        let replied = service
            .reply(
                &ana,
                "ana-matrix",
                &ReplyRequest {
                    conversation: "!family:example.org".into(),
                    text: format!("  {SECRET_TEXT} "),
                },
            )
            .await
            .unwrap();
        assert_eq!(replied.message, "$new");
        assert_eq!(inbox.sent.lock().unwrap()[0].1, SECRET_TEXT);
        let events = store.recent(10).await.unwrap();
        assert_eq!(events.len(), 2);
        for event in &events {
            assert_eq!(event.action, REPLY_ACTION);
            assert_eq!(event.target, "inbox ana-matrix");
            let text = serde_json::to_string(event).unwrap();
            assert!(
                !text.contains("blue pot") && !text.contains("family"),
                "{text}"
            );
        }
    }

    #[tokio::test]
    async fn an_inbox_granted_for_reading_is_not_written_to() {
        let (service, inbox, _store) = service();
        let rules = toml::from_str("[services.chat]\npeople = { ana = \"read\" }\n").unwrap();
        let service = Arc::new(service.with_access(rules));
        let ana = who("ana", Role::Viewer);
        let subject = paapeos_core::access::Subject::person(ana.principal().unwrap());
        let view = service.viewed(&service.visible_to(&subject));
        assert_eq!(view.messages(&ana).await.inboxes.len(), 1);
        let conversation = "!family:example.org".to_string();
        let reply = ReplyRequest {
            conversation: conversation.clone(),
            text: "hi".into(),
        };
        let read = ReadRequest {
            conversation,
            message: Some("$one".into()),
        };
        for refused in [
            view.reply(&ana, "ana-matrix", &reply).await.unwrap_err(),
            view.mark_read(&ana, "ana-matrix", &read).await.unwrap_err(),
        ] {
            assert_eq!(refused.message, READ_ONLY);
        }
        assert!(inbox.sent.lock().unwrap().is_empty());
        // Whoever no rule holds writes as before.
        service.reply(&ana, "ana-matrix", &reply).await.unwrap();
    }

    #[tokio::test]
    async fn an_encrypted_conversation_is_not_written_to_but_can_be_marked_read() {
        let (service, inbox, _store) = service();
        let ana = who("ana", Role::Viewer);
        let refused = service
            .reply(
                &ana,
                "ana-matrix",
                &ReplyRequest {
                    conversation: "!secret:example.org".into(),
                    text: "hi".into(),
                },
            )
            .await
            .unwrap_err();
        assert_eq!(refused.kind, MessagesRefusalKind::Encrypted);
        assert!(inbox.sent.lock().unwrap().is_empty());
        service
            .mark_read(
                &ana,
                "ana-matrix",
                &ReadRequest {
                    conversation: "!secret:example.org".into(),
                    message: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            inbox.read.lock().unwrap().as_slice(),
            [("!secret:example.org".to_string(), "$last".to_string())]
        );
    }

    #[tokio::test]
    async fn a_member_reads_their_own_inbox_and_a_program_only_what_it_was_granted() {
        let (service, _inbox, _store) = service();
        let member = who("ana", Role::Member);
        assert_eq!(service.messages(&member).await.inboxes.len(), 1);
        let principal = Principal {
            name: "ana".into(),
            role: Role::Viewer,
        };
        // A program with ana's very name but no grant reads nothing.
        let agent = Asker::program(principal.clone(), ActorKind::Agent, None);
        assert!(service.messages(&agent).await.inboxes.is_empty());
        let refused = service
            .thread(&agent, "ana-matrix", "!family:example.org")
            .await
            .unwrap_err();
        assert_eq!(refused.kind, MessagesRefusalKind::Anonymous);
        // Granted study, it still reads no messages.
        let study = Asker::program(
            Principal {
                name: "helper".into(),
                role: Role::Viewer,
            },
            ActorKind::Agent,
            Some(OwnGrant {
                person: "ana".into(),
                reads: vec![Own::Study],
            }),
        );
        assert!(service.messages(&study).await.inboxes.is_empty());
        // Granted ana's messages by ana, it reads hers, as itself.
        let granted = Asker::program(
            Principal {
                name: "helper".into(),
                role: Role::Viewer,
            },
            ActorKind::Agent,
            Some(OwnGrant {
                person: "ana".into(),
                reads: vec![Own::Messages],
            }),
        );
        let view = service.messages(&granted).await;
        assert_eq!(view.inboxes.len(), 1);
        assert_eq!(view.person.as_deref(), Some("ana"));
    }
}
