//! A person's messages (ADR 26): their inboxes, one conversation, marking
//! read and replying.
//!
//! An inbox is shown only to the person it names, whatever their role: an
//! operator does not read another person's messages. Nothing a message
//! says is kept, cached, published or audited: a reply or a mark is audited
//! as `messages.reply` or `messages.read`, with the inbox's id and the
//! outcome, and no room, sender or text. Encrypted conversations are said
//! to be encrypted, and a reply to one is refused.

use crate::{Admission, Service};
use paapeos_core::messages::{
    clean_reply, is_conversation_id, InboxEntry, InboxProvider, MessagesRefusal,
    MessagesRefusalKind, MessagesView, ReadRequest, Replied, ReplyRequest, Thread,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal, Role};
use paapeos_core::ports::ProviderError;
use paapeos_core::section::Failure;
use paapeos_core::Section;
use std::sync::Arc;
use std::time::Instant;

/// The audit name of a reply.
pub const REPLY_ACTION: &str = "messages.reply";
/// The audit name of marking a conversation read.
pub const READ_ACTION: &str = "messages.read";

/// Whether `caller` is a person who may have an inbox: someone with a
/// name, signed in as a viewer or an operator (never a machine).
fn person(caller: Option<&Principal>) -> Option<&Principal> {
    caller.filter(|caller| matches!(caller.role, Role::Viewer | Role::Operator))
}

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
    /// The inboxes that belong to `caller`, in configuration order.
    fn own_inboxes(&self, caller: Option<&Principal>) -> Vec<Arc<dyn InboxProvider>> {
        let Some(caller) = person(caller) else {
            return Vec::new();
        };
        self.providers
            .inboxes
            .iter()
            .filter(|inbox| inbox.person() == caller.name)
            .cloned()
            .collect()
    }

    /// The inbox `id` of `caller`.
    fn own_inbox<'a>(
        &self,
        caller: Option<&'a Principal>,
        id: &str,
    ) -> Result<(Arc<dyn InboxProvider>, &'a Principal), MessagesRefusal> {
        let Some(who) = person(caller) else {
            return Err(refused(
                MessagesRefusalKind::Anonymous,
                "sign in to read your messages",
            ));
        };
        // Whether the inbox exists for someone else is not said.
        self.own_inboxes(caller)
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

    /// `caller`'s own inboxes, read now; nobody else's.
    pub async fn messages(&self, caller: Option<&Principal>) -> MessagesView {
        let inboxes = self.own_inboxes(caller);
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
            person: person(caller).map(|caller| caller.name.clone()),
            inboxes: futures::future::join_all(reads).await,
        }
    }

    /// One conversation of `caller`'s inbox `inbox`.
    ///
    /// # Errors
    ///
    /// A [`MessagesRefusal`]: anonymous, not the caller's inbox, not a
    /// conversation id, or the server failed.
    pub async fn thread(
        &self,
        caller: Option<&Principal>,
        inbox: &str,
        conversation: &str,
    ) -> Result<Thread, MessagesRefusal> {
        let (provider, _) = self.own_inbox(caller, inbox)?;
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
        caller: Option<&Principal>,
        inbox: &str,
        request: &ReplyRequest,
    ) -> Result<Replied, MessagesRefusal> {
        let (provider, caller) = self.own_inbox(caller, inbox)?;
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
        caller: Option<&Principal>,
        inbox: &str,
        request: &ReadRequest,
    ) -> Result<(), MessagesRefusal> {
        let (provider, caller) = self.own_inbox(caller, inbox)?;
        self.admit_messages(caller, READ_ACTION, inbox).await?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Providers;
    use async_trait::async_trait;
    use paapeos_core::messages::{Conversation, Inbox, Message, MessageKind};
    use paapeos_core::ports::{AuditLog, ProviderResult};
    use paapeos_store::MemoryStore;
    use std::sync::Mutex;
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
            inboxes: vec![inbox.clone()],
            ..Providers::default()
        };
        (
            Service::new(providers, Vec::new(), Duration::from_secs(2)).with_audit(store.clone()),
            inbox,
            store,
        )
    }

    fn who(name: &str, role: Role) -> Principal {
        Principal {
            name: name.into(),
            role,
        }
    }

    #[tokio::test]
    async fn only_the_person_reads_their_inbox_not_even_an_operator() {
        let (service, _inbox, _store) = service();
        let ana = who("ana", Role::Viewer);
        let mine = service.messages(Some(&ana)).await;
        assert_eq!(mine.person.as_deref(), Some("ana"));
        assert_eq!(mine.inboxes.len(), 1);
        for other in [
            Some(who("root", Role::Operator)),
            Some(who("ana", Role::Machine)),
            None,
        ] {
            let view = service.messages(other.as_ref()).await;
            assert!(view.inboxes.is_empty(), "{other:?}");
            let refused = service
                .thread(other.as_ref(), "ana-matrix", "!family:example.org")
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
                Some(&root),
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
                Some(&ana),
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
    async fn an_encrypted_conversation_is_not_written_to_but_can_be_marked_read() {
        let (service, inbox, _store) = service();
        let ana = who("ana", Role::Viewer);
        let refused = service
            .reply(
                Some(&ana),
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
                Some(&ana),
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
}
