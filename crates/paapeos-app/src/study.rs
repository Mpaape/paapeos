//! Study (ADR 26): a person's decks and cards, reviewed with SM-2
//! ([`paapeos_core::study::review`]). Every call is for the caller's own
//! decks; a caller with no name has none.

use crate::Service;
use paapeos_core::model::{time, Principal, Role};
use paapeos_core::ports::ProviderError;
use paapeos_core::study::{
    clean_text, review, Card, CardId, Deck, DeckId, DeckSummary, Grade, StudyRefusal,
    StudyRefusalKind, StudyStore, StudyView, MAX_CARDS, MAX_DECKS, NAME_MAX, SESSION, SIDE_MAX,
};
use std::sync::Arc;

fn refused(kind: StudyRefusalKind, message: impl Into<String>) -> StudyRefusal {
    StudyRefusal::new(kind, message)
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

    /// The store, and the person `caller` is.
    fn studying<'a>(
        &self,
        caller: Option<&'a Principal>,
    ) -> Result<(&Arc<dyn StudyStore>, &'a str), StudyRefusal> {
        let Some(store) = &self.study else {
            return Err(refused(
                StudyRefusalKind::Unavailable,
                "study has no store on this server",
            ));
        };
        match caller {
            Some(caller) if matches!(caller.role, Role::Viewer | Role::Operator) => {
                Ok((store, caller.name.as_str()))
            }
            _ => Err(refused(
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
    pub async fn study(&self, caller: Option<&Principal>) -> Result<StudyView, StudyRefusal> {
        let now = time::now_unix();
        let (store, owner) = self.studying(caller)?;
        let mut decks = store.decks(owner).await.map_err(|e| unavailable(&e))?;
        decks.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        let mut summaries = Vec::with_capacity(decks.len());
        for deck in decks {
            let cards = store
                .cards(owner, deck.id)
                .await
                .map_err(|e| unavailable(&e))?
                .unwrap_or_default();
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
            });
        }
        Ok(StudyView {
            person: Some(owner.to_string()),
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
    pub async fn create_deck(
        &self,
        caller: Option<&Principal>,
        name: &str,
    ) -> Result<Deck, StudyRefusal> {
        let (store, owner) = self.studying(caller)?;
        let name = clean_text(name, NAME_MAX, "a deck's name")
            .map_err(|reason| refused(StudyRefusalKind::Invalid, reason))?;
        if store.decks(owner).await.map_err(|e| unavailable(&e))?.len() >= MAX_DECKS {
            return Err(refused(
                StudyRefusalKind::Full,
                format!("a person keeps at most {MAX_DECKS} decks"),
            ));
        }
        store
            .create_deck(owner, &name, time::now_unix())
            .await
            .map_err(|e| unavailable(&e))
    }

    /// Removes one of the caller's decks and its cards.
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, not the caller's deck, or the store
    /// failed.
    pub async fn delete_deck(
        &self,
        caller: Option<&Principal>,
        deck: DeckId,
    ) -> Result<(), StudyRefusal> {
        let (store, owner) = self.studying(caller)?;
        if store
            .delete_deck(owner, deck)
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
    pub async fn deck_cards(
        &self,
        caller: Option<&Principal>,
        deck: DeckId,
    ) -> Result<Vec<Card>, StudyRefusal> {
        let (store, owner) = self.studying(caller)?;
        store
            .cards(owner, deck)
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
    pub async fn due_cards(
        &self,
        caller: Option<&Principal>,
        deck: DeckId,
    ) -> Result<Vec<Card>, StudyRefusal> {
        let now = time::now_unix();
        let mut cards: Vec<Card> = self
            .deck_cards(caller, deck)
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
        caller: Option<&Principal>,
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
        if self.deck_cards(caller, deck).await?.len() >= MAX_CARDS {
            return Err(refused(
                StudyRefusalKind::Full,
                format!("a deck holds at most {MAX_CARDS} cards"),
            ));
        }
        let (store, owner) = self.studying(caller)?;
        store
            .add_card(owner, deck, &front, &back, time::now_unix())
            .await
            .map_err(|e| unavailable(&e))?
            .ok_or_else(|| refused(StudyRefusalKind::NotFound, "you have no such deck"))
    }

    /// Answers one of the caller's cards: its schedule moves by SM-2.
    ///
    /// # Errors
    ///
    /// A [`StudyRefusal`]: anonymous, not the caller's card, or the store
    /// failed.
    pub async fn review_card(
        &self,
        caller: Option<&Principal>,
        card: CardId,
        grade: Grade,
    ) -> Result<Card, StudyRefusal> {
        let (store, owner) = self.studying(caller)?;
        let not_found = || refused(StudyRefusalKind::NotFound, "you have no such card");
        let mut found = store
            .card(owner, card)
            .await
            .map_err(|e| unavailable(&e))?
            .ok_or_else(not_found)?;
        found.schedule = review(&found.schedule, grade, time::now_unix());
        if store
            .reschedule(owner, card, found.schedule)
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
    pub async fn delete_card(
        &self,
        caller: Option<&Principal>,
        card: CardId,
    ) -> Result<(), StudyRefusal> {
        let (store, owner) = self.studying(caller)?;
        if store
            .delete_card(owner, card)
            .await
            .map_err(|e| unavailable(&e))?
        {
            Ok(())
        } else {
            Err(refused(StudyRefusalKind::NotFound, "you have no such card"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Providers;
    use paapeos_store::MemoryStore;
    use std::time::Duration;

    fn who(name: &str) -> Principal {
        Principal {
            name: name.into(),
            role: Role::Viewer,
        }
    }

    #[tokio::test]
    async fn each_person_studies_their_own_decks() {
        let service = Service::new(Providers::default(), Vec::new(), Duration::from_secs(1))
            .with_study(Arc::new(MemoryStore::default()));
        let ana = who("ana");
        let deck = service.create_deck(Some(&ana), " Spanish ").await.unwrap();
        assert_eq!(deck.name, "Spanish");
        let card = service
            .add_card(Some(&ana), deck.id, "hola", "hello")
            .await
            .unwrap();
        let view = service.study(Some(&ana)).await.unwrap();
        assert_eq!(
            (view.decks[0].cards, view.decks[0].due, view.decks[0].new),
            (1, 1, 1)
        );
        let due = service.due_cards(Some(&ana), deck.id).await.unwrap();
        assert_eq!(due, std::slice::from_ref(&card));
        let answered = service
            .review_card(Some(&ana), card.id, Grade::Good)
            .await
            .unwrap();
        assert_eq!(answered.schedule.interval_days, 1);
        assert!(service
            .due_cards(Some(&ana), deck.id)
            .await
            .unwrap()
            .is_empty());
        // Someone else, an operator included, reaches none of it.
        let root = Principal {
            name: "root".into(),
            role: Role::Operator,
        };
        assert!(service.study(Some(&root)).await.unwrap().decks.is_empty());
        for refusal in [
            service.due_cards(Some(&root), deck.id).await.unwrap_err(),
            service
                .review_card(Some(&root), card.id, Grade::Easy)
                .await
                .unwrap_err(),
            service.delete_deck(Some(&root), deck.id).await.unwrap_err(),
            service
                .add_card(Some(&root), deck.id, "x", "y")
                .await
                .unwrap_err(),
        ] {
            assert_eq!(refusal.kind, StudyRefusalKind::NotFound);
        }
        assert_eq!(
            service.study(None).await.unwrap_err().kind,
            StudyRefusalKind::Anonymous
        );
        assert_eq!(
            service.create_deck(Some(&ana), "").await.unwrap_err().kind,
            StudyRefusalKind::Invalid
        );
    }
}
