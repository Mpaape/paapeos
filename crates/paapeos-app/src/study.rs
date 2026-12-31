//! Study (ADR 26): a person's decks and cards, reviewed with SM-2
//! ([`paapeos_core::study::review`]). Every call is for the decks of the
//! person the asker reads for (ADR 31): a person's own, of any role, or
//! their granter's for a program granted study; nobody else has any.

use crate::Service;
use paapeos_core::model::{time, AuditEvent, AuditOutcome};
use paapeos_core::people::{Asker, Own};
use paapeos_core::ports::ProviderError;
use paapeos_core::study::{
    clean_text, review, Card, CardId, Deck, DeckId, DeckSummary, Grade, StudyRefusal,
    StudyRefusalKind, StudyStore, StudyView, MAX_CARDS, MAX_DECKS, NAME_MAX, SESSION, SIDE_MAX,
};
use std::sync::Arc;

fn refused(kind: StudyRefusalKind, message: impl Into<String>) -> StudyRefusal {
    StudyRefusal::new(kind, message)
}

/// The audit names of what changes a person's decks (ADR 32): what was
/// made, answered or removed, by its number, never what a card says.
pub mod actions {
    /// A deck made.
    pub const DECK_CREATE: &str = "study.deck.create";
    /// A deck removed with its cards.
    pub const DECK_DELETE: &str = "study.deck.delete";
    /// A card added.
    pub const CARD_ADD: &str = "study.card.add";
    /// A card's sides changed.
    pub const CARD_UPDATE: &str = "study.card.update";
    /// A card answered.
    pub const CARD_REVIEW: &str = "study.card.review";
    /// A card removed.
    pub const CARD_DELETE: &str = "study.card.delete";
}

fn unavailable(error: &ProviderError) -> StudyRefusal {
    refused(StudyRefusalKind::Unavailable, error.to_string())
}

impl Service {
    /// Where decks and cards are kept. Without it, study says it is not
    /// configured.
    #[must_use]
    pub fn with_study(mut self, store: Arc<dyn StudyStore>) -> Service {
        self.study = Some(store);
        self
    }

    /// Runs `work` and records its outcome in the audit log, when there is
    /// one, as `action` on `target` by who asks; a caller nobody knows
    /// changes nothing and is not recorded.
    async fn audited_study<T>(
        &self,
        asker: &Asker,
        action: &str,
        target: impl Fn(&T) -> String,
        refused_target: String,
        work: impl std::future::Future<Output = Result<T, StudyRefusal>>,
    ) -> Result<T, StudyRefusal> {
        let done = work.await;
        let (Some(audit), Some(who)) = (&self.audit_log, asker.principal()) else {
            return done;
        };
        let (outcome, what) = match &done {
            Ok(value) => (AuditOutcome::Succeeded, target(value)),
            Err(refusal) if refusal.kind == StudyRefusalKind::Anonymous => return done,
            Err(refusal) => (
                AuditOutcome::Refused(refusal.message.clone()),
                refused_target,
            ),
        };
        let event = AuditEvent {
            at: time::rfc3339(time::now_unix()),
            actor: who.name.clone(),
            action: action.to_string(),
            target: what,
            outcome,
            id: String::new(),
            via: None,
            reason: None,
            operation: None,
        };
        // The change is the person's own and stands; a log that cannot be
        // written is said by the log's own health, not by undoing it.
        let _ = audit.record(event).await;
        done
    }

    /// The store, and the person whose decks `asker` reads.
    fn studying<'a>(
        &self,
        asker: &'a Asker,
    ) -> Result<(&Arc<dyn StudyStore>, &'a str, String), StudyRefusal> {
        let Some(store) = &self.study else {
            return Err(refused(
                StudyRefusalKind::Unavailable,
                "study has no store on this server",
            ));
        };
        match asker.owner(Own::Study) {
            Some(person) => Ok((
                store,
                person,
                paapeos_core::roster::state_key(person, asker.generation),
            )),
            None => Err(refused(
                StudyRefusalKind::Anonymous,
                "sign in to study: decks are each person's own",
            )),
        }
    }

    /// The caller's decks with their counts, at `now`.
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, or the store failed.
    pub async fn study(&self, asker: &Asker) -> Result<StudyView, StudyRefusal> {
        let now = time::now_unix();
        let (store, person, owner) = self.studying(asker)?;
        let mut decks = store.decks(&owner).await.map_err(|e| unavailable(&e))?;
        decks.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        let mut summaries = Vec::with_capacity(decks.len());
        for mut deck in decks {
            let cards = store
                .cards(&owner, deck.id)
                .await
                .map_err(|e| unavailable(&e))?
                .unwrap_or_default();
            // Storage is scoped by identity; the public model keeps the name.
            deck.owner = person.to_string();
            let due = cards.iter().filter(|c| c.schedule.due <= now).count() as u64;
            let new = cards.iter().filter(|c| c.schedule.last.is_none()).count() as u64;
            let next_due = (due == 0)
                .then(|| cards.iter().map(|c| c.schedule.due).min())
                .flatten();
            summaries.push(DeckSummary {
                deck,
                cards: cards.len() as u64,
                due,
                new,
                next_due,
                done: paapeos_core::study::done_today(&cards, now),
            });
        }
        Ok(StudyView {
            person: Some(person.to_string()),
            decks: summaries,
            now,
        })
    }

    /// Makes a deck for the caller.
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, an invalid name, too many decks, or
    /// the store failed.
    pub async fn create_deck(&self, asker: &Asker, name: &str) -> Result<Deck, StudyRefusal> {
        self.audited_study(
            asker,
            actions::DECK_CREATE,
            |deck: &Deck| format!("deck {}", deck.id.0),
            "a deck".to_string(),
            self.make_deck(asker, name),
        )
        .await
    }

    async fn make_deck(&self, asker: &Asker, name: &str) -> Result<Deck, StudyRefusal> {
        let (store, person, owner) = self.studying(asker)?;
        let name = clean_text(name, NAME_MAX, "a deck's name")
            .map_err(|reason| refused(StudyRefusalKind::Invalid, reason))?;
        if store
            .decks(&owner)
            .await
            .map_err(|e| unavailable(&e))?
            .len()
            >= MAX_DECKS
        {
            return Err(refused(
                StudyRefusalKind::Full,
                format!("a person keeps at most {MAX_DECKS} decks"),
            ));
        }
        let mut deck = store
            .create_deck(&owner, &name, time::now_unix())
            .await
            .map_err(|e| unavailable(&e))?;
        deck.owner = person.to_string();
        Ok(deck)
    }

    /// Removes one of the caller's decks and its cards.
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, not the caller's deck, or the store
    /// failed.
    pub async fn delete_deck(&self, asker: &Asker, deck: DeckId) -> Result<(), StudyRefusal> {
        let target = format!("deck {}", deck.0);
        self.audited_study(
            asker,
            actions::DECK_DELETE,
            |()| target.clone(),
            target.clone(),
            self.remove_deck(asker, deck),
        )
        .await
    }

    async fn remove_deck(&self, asker: &Asker, deck: DeckId) -> Result<(), StudyRefusal> {
        let (store, _person, owner) = self.studying(asker)?;
        if store
            .delete_deck(&owner, deck)
            .await
            .map_err(|e| unavailable(&e))?
        {
            Ok(())
        } else {
            Err(refused(StudyRefusalKind::NotFound, "you have no such deck"))
        }
    }

    /// Every card of one of the caller's decks.
    ///
    /// # Errors
    ///
    /// As [`delete_deck`](Self::delete_deck).
    pub async fn deck_cards(&self, asker: &Asker, deck: DeckId) -> Result<Vec<Card>, StudyRefusal> {
        let (store, _person, owner) = self.studying(asker)?;
        store
            .cards(&owner, deck)
            .await
            .map_err(|e| unavailable(&e))?
            .ok_or_else(|| refused(StudyRefusalKind::NotFound, "you have no such deck"))
    }

    /// The cards of one of the caller's decks due now, longest overdue
    /// first, at most [`SESSION`].
    ///
    /// # Errors
    ///
    /// As [`delete_deck`](Self::delete_deck).
    pub async fn due_cards(&self, asker: &Asker, deck: DeckId) -> Result<Vec<Card>, StudyRefusal> {
        let now = time::now_unix();
        let mut cards: Vec<Card> = self
            .deck_cards(asker, deck)
            .await?
            .into_iter()
            .filter(|card| card.schedule.due <= now)
            .collect();
        cards.sort_by_key(|card| (card.schedule.due, card.id));
        cards.truncate(SESSION);
        Ok(cards)
    }

    /// Adds a card to one of the caller's decks.
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, not the caller's deck, an invalid
    /// side, a full deck, or the store failed.
    pub async fn add_card(
        &self,
        asker: &Asker,
        deck: DeckId,
        front: &str,
        back: &str,
    ) -> Result<Card, StudyRefusal> {
        self.audited_study(
            asker,
            actions::CARD_ADD,
            |card: &Card| format!("card {} in deck {}", card.id.0, deck.0),
            format!("deck {}", deck.0),
            self.put_card(asker, deck, front, back),
        )
        .await
    }

    async fn put_card(
        &self,
        asker: &Asker,
        deck: DeckId,
        front: &str,
        back: &str,
    ) -> Result<Card, StudyRefusal> {
        let (front, back) = (
            clean_text(front, SIDE_MAX, "a card's front")
                .map_err(|reason| refused(StudyRefusalKind::Invalid, reason))?,
            clean_text(back, SIDE_MAX, "a card's back")
                .map_err(|reason| refused(StudyRefusalKind::Invalid, reason))?,
        );
        if self.deck_cards(asker, deck).await?.len() >= MAX_CARDS {
            return Err(refused(
                StudyRefusalKind::Full,
                format!("a deck holds at most {MAX_CARDS} cards"),
            ));
        }
        let (store, _person, owner) = self.studying(asker)?;
        store
            .add_card(&owner, deck, &front, &back, time::now_unix())
            .await
            .map_err(|e| unavailable(&e))?
            .ok_or_else(|| refused(StudyRefusalKind::NotFound, "you have no such deck"))
    }

    /// Changes what one of the caller's cards asks and answers, keeping its
    /// schedule.
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, not the caller's card, an invalid
    /// side, or the store failed.
    pub async fn update_card(
        &self,
        asker: &Asker,
        card: CardId,
        front: &str,
        back: &str,
    ) -> Result<Card, StudyRefusal> {
        let target = format!("card {}", card.0);
        self.audited_study(
            asker,
            actions::CARD_UPDATE,
            |_: &Card| target.clone(),
            target.clone(),
            self.edit_card(asker, card, front, back),
        )
        .await
    }

    async fn edit_card(
        &self,
        asker: &Asker,
        card: CardId,
        front: &str,
        back: &str,
    ) -> Result<Card, StudyRefusal> {
        let (front, back) = (
            clean_text(front, SIDE_MAX, "a card's front")
                .map_err(|reason| refused(StudyRefusalKind::Invalid, reason))?,
            clean_text(back, SIDE_MAX, "a card's back")
                .map_err(|reason| refused(StudyRefusalKind::Invalid, reason))?,
        );
        let (store, _person, owner) = self.studying(asker)?;
        store
            .update_card(&owner, card, &front, &back)
            .await
            .map_err(|e| unavailable(&e))?
            .ok_or_else(|| refused(StudyRefusalKind::NotFound, "you have no such card"))
    }

    /// Answers one of the caller's cards: its schedule moves by SM-2.
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, not the caller's card, or the store
    /// failed.
    pub async fn review_card(
        &self,
        asker: &Asker,
        card: CardId,
        grade: Grade,
    ) -> Result<Card, StudyRefusal> {
        let target = format!("card {}", card.0);
        self.audited_study(
            asker,
            actions::CARD_REVIEW,
            |_: &Card| target.clone(),
            target.clone(),
            self.answer_card(asker, card, grade),
        )
        .await
    }

    async fn answer_card(
        &self,
        asker: &Asker,
        card: CardId,
        grade: Grade,
    ) -> Result<Card, StudyRefusal> {
        let (store, _person, owner) = self.studying(asker)?;
        let not_found = || refused(StudyRefusalKind::NotFound, "you have no such card");
        let mut found = store
            .card(&owner, card)
            .await
            .map_err(|e| unavailable(&e))?
            .ok_or_else(not_found)?;
        found.schedule = review(&found.schedule, grade, time::now_unix());
        if store
            .reschedule(&owner, card, found.schedule)
            .await
            .map_err(|e| unavailable(&e))?
        {
            Ok(found)
        } else {
            Err(not_found())
        }
    }

    /// Removes one of the caller's cards.
    ///
    /// # Errors
    ///
    /// As [`review_card`](Self::review_card).
    pub async fn delete_card(&self, asker: &Asker, card: CardId) -> Result<(), StudyRefusal> {
        let target = format!("card {}", card.0);
        self.audited_study(
            asker,
            actions::CARD_DELETE,
            |()| target.clone(),
            target.clone(),
            self.remove_card(asker, card),
        )
        .await
    }

    async fn remove_card(&self, asker: &Asker, card: CardId) -> Result<(), StudyRefusal> {
        let (store, _person, owner) = self.studying(asker)?;
        if store
            .delete_card(&owner, card)
            .await
            .map_err(|e| unavailable(&e))?
        {
            Ok(())
        } else {
            Err(refused(StudyRefusalKind::NotFound, "you have no such card"))
        }
    }
}

impl Service {
    /// The deck `deck` of the asker of `tx`, as a screen (ADR 32).
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, not the asker's deck, or the store
    /// failed.
    pub async fn study_deck_screen(
        &self,
        tx: &crate::screens::Texts<'_>,
        deck: DeckId,
    ) -> Result<paapeos_core::presentation::ui::Screen, StudyRefusal> {
        let summary = self.deck_summary(tx.asker, deck).await?;
        let cards = self.deck_cards(tx.asker, deck).await?;
        Ok(crate::screens::study::deck(tx, &summary, &cards))
    }

    /// The menu of `deck` of the asker of `tx`, away from its cards (ADR 32).
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, not the asker's deck, or the store
    /// failed.
    pub async fn study_deck_manage_screen(
        &self,
        tx: &crate::screens::Texts<'_>,
        deck: DeckId,
    ) -> Result<paapeos_core::presentation::ui::Screen, StudyRefusal> {
        let summary = self.deck_summary(tx.asker, deck).await?;
        Ok(crate::screens::study::deck_manage(tx, &summary))
    }

    /// One card `card` of `deck` for the asker of `tx`: its front and back,
    /// changing it and removing it (ADR 32).
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, not the asker's deck or card, or the
    /// store failed.
    pub async fn study_card_screen(
        &self,
        tx: &crate::screens::Texts<'_>,
        deck: DeckId,
        card: CardId,
    ) -> Result<paapeos_core::presentation::ui::Screen, StudyRefusal> {
        let summary = self.deck_summary(tx.asker, deck).await?;
        let cards = self.deck_cards(tx.asker, deck).await?;
        let Some(found) = cards.iter().find(|candidate| candidate.id == card) else {
            return Err(refused(StudyRefusalKind::NotFound, "you have no such card"));
        };
        Ok(crate::screens::study::card(tx, &summary, found))
    }

    /// One step of reviewing `deck` for the asker of `tx`: the next due
    /// card's front, or `card`'s answer and grades.
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, not the asker's deck or card, or the
    /// store failed.
    pub async fn study_review_screen(
        &self,
        tx: &crate::screens::Texts<'_>,
        deck: DeckId,
        card: Option<CardId>,
    ) -> Result<paapeos_core::presentation::ui::Screen, StudyRefusal> {
        let summary = self.deck_summary(tx.asker, deck).await?;
        let screen = match card {
            Some(card) => {
                let cards = self.deck_cards(tx.asker, deck).await?;
                let Some(found) = cards.iter().find(|candidate| candidate.id == card) else {
                    return Err(refused(StudyRefusalKind::NotFound, "you have no such card"));
                };
                crate::screens::study::review(tx, &summary, Some(found), true)
            }
            None => {
                let due = self.due_cards(tx.asker, deck).await?;
                crate::screens::study::review(tx, &summary, due.first(), false)
            }
        };
        Ok(screen)
    }

    /// The summary of one of the asker's decks.
    async fn deck_summary(&self, asker: &Asker, deck: DeckId) -> Result<DeckSummary, StudyRefusal> {
        self.study(asker)
            .await?
            .decks
            .into_iter()
            .find(|summary| summary.deck.id == deck)
            .ok_or_else(|| refused(StudyRefusalKind::NotFound, "you have no such deck"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Providers;
    use paapeos_core::credentials::ActorKind;
    use paapeos_core::model::{Principal, Role};
    use paapeos_core::people::OwnGrant;
    use paapeos_store::MemoryStore;
    use std::time::Duration;

    fn who(name: &str) -> Asker {
        Asker::person(Principal {
            name: name.into(),
            role: Role::Viewer,
        })
    }

    #[tokio::test]
    async fn each_person_studies_their_own_decks() {
        let service = Service::new(Providers::default(), Vec::new(), Duration::from_secs(1))
            .with_study(Arc::new(MemoryStore::default()));
        let ana = who("ana");
        let deck = service.create_deck(&ana, " Spanish ").await.unwrap();
        assert_eq!(deck.name, "Spanish");
        let card = service
            .add_card(&ana, deck.id, "hola", "hello")
            .await
            .unwrap();
        let view = service.study(&ana).await.unwrap();
        assert_eq!(
            (view.decks[0].cards, view.decks[0].due, view.decks[0].new),
            (1, 1, 1)
        );
        let due = service.due_cards(&ana, deck.id).await.unwrap();
        assert_eq!(due, std::slice::from_ref(&card));
        let answered = service
            .review_card(&ana, card.id, Grade::Good)
            .await
            .unwrap();
        assert_eq!(answered.schedule.interval_days, 1);
        assert!(service.due_cards(&ana, deck.id).await.unwrap().is_empty());
        let edited = service
            .update_card(&ana, card.id, "hola!", "hello!")
            .await
            .unwrap();
        assert_eq!(
            (edited.front.as_str(), edited.back.as_str()),
            ("hola!", "hello!")
        );
        assert_eq!(edited.schedule, answered.schedule);
        assert_eq!(
            service
                .update_card(&ana, card.id, " ", "hello!")
                .await
                .unwrap_err()
                .kind,
            StudyRefusalKind::Invalid
        );
        // Someone else, an operator included, reaches none of it.
        let root = Asker::person(Principal {
            name: "root".into(),
            role: Role::Operator,
        });
        assert!(service.study(&root).await.unwrap().decks.is_empty());
        for refusal in [
            service.due_cards(&root, deck.id).await.unwrap_err(),
            service
                .review_card(&root, card.id, Grade::Easy)
                .await
                .unwrap_err(),
            service
                .update_card(&root, card.id, "x", "y")
                .await
                .unwrap_err(),
            service.delete_deck(&root, deck.id).await.unwrap_err(),
            service
                .add_card(&root, deck.id, "x", "y")
                .await
                .unwrap_err(),
        ] {
            assert_eq!(refusal.kind, StudyRefusalKind::NotFound);
        }
        assert_eq!(
            service.study(&Asker::nobody()).await.unwrap_err().kind,
            StudyRefusalKind::Anonymous
        );
        assert_eq!(
            service.create_deck(&ana, "").await.unwrap_err().kind,
            StudyRefusalKind::Invalid
        );
    }

    #[tokio::test]
    async fn a_member_studies_and_a_program_only_with_a_grant() {
        let service = Service::new(Providers::default(), Vec::new(), Duration::from_secs(1))
            .with_study(Arc::new(MemoryStore::default()));
        let member = Asker::person(Principal {
            name: "bo".into(),
            role: Role::Member,
        });
        let deck = service.create_deck(&member, "Birds").await.unwrap();
        let program = |grant: Option<OwnGrant>| {
            Asker::program(
                Principal {
                    name: "bo".into(),
                    role: Role::Viewer,
                },
                ActorKind::Agent,
                grant,
            )
        };
        assert_eq!(
            service.study(&program(None)).await.unwrap_err().kind,
            StudyRefusalKind::Anonymous
        );
        let granted = program(Some(OwnGrant {
            person: "bo".into(),
            reads: vec![Own::Study],
        }));
        assert_eq!(service.study(&granted).await.unwrap().decks[0].deck, deck);
        // The grant covers changing them too, as the approval page says.
        service.delete_deck(&granted, deck.id).await.unwrap();
        assert!(service.study(&member).await.unwrap().decks.is_empty());
    }

    #[tokio::test]
    async fn a_recycled_name_does_not_inherit_the_former_identitys_decks() {
        let store = Arc::new(MemoryStore::default());
        let service = Service::new(Providers::default(), Vec::new(), Duration::from_secs(1))
            .with_study(store.clone());
        let original = who("ana");
        let old = service
            .create_deck(&original, "Old identity")
            .await
            .unwrap();
        assert_eq!(old.owner, "ana");

        let replacement = original.clone().with_generation(2);
        let view = service.study(&replacement).await.unwrap();
        assert_eq!(view.person.as_deref(), Some("ana"));
        assert!(view.decks.is_empty());
        let new = service
            .create_deck(&replacement, "New identity")
            .await
            .unwrap();
        assert_eq!(new.owner, "ana");
        assert_eq!(service.study(&original).await.unwrap().decks[0].deck, old);
        assert_eq!(
            service.study(&replacement).await.unwrap().decks[0].deck,
            new
        );
        assert_eq!(store.decks("ana#2").await.unwrap()[0].owner, "ana#2");
    }

    #[tokio::test]
    async fn what_changes_a_deck_is_audited_without_what_a_card_says() {
        let store = Arc::new(MemoryStore::default());
        let service = Service::new(Providers::default(), Vec::new(), Duration::from_secs(1))
            .with_study(store.clone())
            .with_audit(store.clone());
        let ana = who("ana");
        let deck = service.create_deck(&ana, "Secret plans").await.unwrap();
        let card = service
            .add_card(&ana, deck.id, "the hidden front", "the hidden back")
            .await
            .unwrap();
        service
            .review_card(&ana, card.id, Grade::Good)
            .await
            .unwrap();
        service
            .update_card(&ana, card.id, "the hidden front!", "the hidden back!")
            .await
            .unwrap();
        // Someone else's attempt is recorded as refused.
        assert!(service.delete_deck(&who("bo"), deck.id).await.is_err());
        service.delete_deck(&ana, deck.id).await.unwrap();
        let events = paapeos_core::ports::AuditLog::recent(&*store, 10)
            .await
            .unwrap();
        let actions: Vec<(String, String)> = events
            .iter()
            .rev()
            .map(|event| (event.action.clone(), event.outcome.slug().to_string()))
            .collect();
        assert_eq!(
            actions,
            [
                (actions::DECK_CREATE.to_string(), "succeeded".to_string()),
                (actions::CARD_ADD.to_string(), "succeeded".to_string()),
                (actions::CARD_REVIEW.to_string(), "succeeded".to_string()),
                (actions::CARD_UPDATE.to_string(), "succeeded".to_string()),
                (actions::DECK_DELETE.to_string(), "refused".to_string()),
                (actions::DECK_DELETE.to_string(), "succeeded".to_string()),
            ]
        );
        let text = serde_json::to_string(&events).unwrap();
        assert!(
            !text.contains("hidden") && !text.contains("Secret"),
            "{text}"
        );
    }
}
