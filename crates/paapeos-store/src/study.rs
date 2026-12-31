//! Study decks and cards (ADR 26), over the tables every store shares.
//!
//! Keys start with the owner's name and a zero byte, so a person's records
//! are one range and nobody else's are ever read for them:
//!
//! - `study_decks`: owner, 0, deck id → the deck;
//! - `study_cards`: owner, 0, deck id, card id → the card;
//! - `study_card_index`: card id → owner, 0, deck id (to find one card);
//! - `pool_meta` holds the counters `next_study_deck` and `next_study_card`.

use crate::pool::{decode, encode, number, number_key, Table, Tables, TablesMut};
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::study::{Card, CardId, Deck, DeckId, Schedule};
use std::ops::Bound;

const NEXT_DECK: &[u8] = b"next_study_deck";
const NEXT_CARD: &[u8] = b"next_study_card";

fn owner_prefix(owner: &str) -> ProviderResult<Vec<u8>> {
    if owner.is_empty() || owner.as_bytes().contains(&0) {
        return Err(ProviderError::Invalid(
            "state store: study: not a person's name".to_string(),
        ));
    }
    let mut key = owner.as_bytes().to_vec();
    key.push(0);
    Ok(key)
}

fn deck_key(owner: &str, deck: DeckId) -> ProviderResult<Vec<u8>> {
    let mut key = owner_prefix(owner)?;
    key.extend_from_slice(&number_key(deck.0));
    Ok(key)
}

fn card_key(owner: &str, deck: DeckId, card: CardId) -> ProviderResult<Vec<u8>> {
    let mut key = deck_key(owner, deck)?;
    key.extend_from_slice(&number_key(card.0));
    Ok(key)
}

/// Every key that starts with `prefix`.
fn range(tables: &impl Tables, table: Table, prefix: &[u8]) -> ProviderResult<Vec<Vec<u8>>> {
    let mut end = prefix.to_vec();
    end.push(0xff);
    Ok(tables
        .scan(
            table,
            Bound::Included(prefix),
            Bound::Excluded(&end),
            false,
            usize::MAX,
        )?
        .into_iter()
        .filter(|(key, _)| key.starts_with(prefix))
        .map(|(_, value)| value)
        .collect())
}

fn next(tables: &mut impl TablesMut, counter: &[u8]) -> ProviderResult<u64> {
    let value = match tables.get(Table::Meta, counter)? {
        Some(bytes) => number(&bytes, "a study counter")?,
        None => 1,
    };
    tables.put(Table::Meta, counter, &number_key(value.saturating_add(1)))?;
    Ok(value)
}

pub(crate) fn decks(tables: &impl Tables, owner: &str) -> ProviderResult<Vec<Deck>> {
    range(tables, Table::StudyDecks, &owner_prefix(owner)?)?
        .iter()
        .map(|bytes| decode(bytes, "a study deck"))
        .collect()
}

pub(crate) fn create_deck(
    tables: &mut impl TablesMut,
    owner: &str,
    name: &str,
    now: u64,
) -> ProviderResult<Deck> {
    let deck = Deck {
        id: DeckId(next(tables, NEXT_DECK)?),
        owner: owner.to_string(),
        name: name.to_string(),
        created: now,
    };
    tables.put(
        Table::StudyDecks,
        &deck_key(owner, deck.id)?,
        &encode(&deck)?,
    )?;
    Ok(deck)
}

fn has_deck(tables: &impl Tables, owner: &str, deck: DeckId) -> ProviderResult<bool> {
    Ok(tables
        .get(Table::StudyDecks, &deck_key(owner, deck)?)?
        .is_some())
}

pub(crate) fn delete_deck(
    tables: &mut impl TablesMut,
    owner: &str,
    deck: DeckId,
) -> ProviderResult<bool> {
    if !has_deck(tables, owner, deck)? {
        return Ok(false);
    }
    for card in cards_of(tables, owner, deck)? {
        tables.remove(Table::StudyCards, &card_key(owner, deck, card.id)?)?;
        tables.remove(Table::StudyCardIndex, &number_key(card.id.0))?;
    }
    tables.remove(Table::StudyDecks, &deck_key(owner, deck)?)?;
    Ok(true)
}

fn cards_of(tables: &impl Tables, owner: &str, deck: DeckId) -> ProviderResult<Vec<Card>> {
    range(tables, Table::StudyCards, &deck_key(owner, deck)?)?
        .iter()
        .map(|bytes| decode(bytes, "a study card"))
        .collect()
}

pub(crate) fn cards(
    tables: &impl Tables,
    owner: &str,
    deck: DeckId,
) -> ProviderResult<Option<Vec<Card>>> {
    if !has_deck(tables, owner, deck)? {
        return Ok(None);
    }
    cards_of(tables, owner, deck).map(Some)
}

pub(crate) fn add_card(
    tables: &mut impl TablesMut,
    owner: &str,
    deck: DeckId,
    front: &str,
    back: &str,
    now: u64,
) -> ProviderResult<Option<Card>> {
    if !has_deck(tables, owner, deck)? {
        return Ok(None);
    }
    let card = Card {
        id: CardId(next(tables, NEXT_CARD)?),
        deck,
        front: front.to_string(),
        back: back.to_string(),
        schedule: Schedule::new(now),
    };
    tables.put(
        Table::StudyCards,
        &card_key(owner, deck, card.id)?,
        &encode(&card)?,
    )?;
    tables.put(
        Table::StudyCardIndex,
        &number_key(card.id.0),
        &deck_key(owner, deck)?,
    )?;
    Ok(Some(card))
}

/// The key of one of `owner`'s cards, when it is theirs.
fn own_card_key(
    tables: &impl Tables,
    owner: &str,
    card: CardId,
) -> ProviderResult<Option<Vec<u8>>> {
    let Some(deck_key) = tables.get(Table::StudyCardIndex, &number_key(card.0))? else {
        return Ok(None);
    };
    if !deck_key.starts_with(&owner_prefix(owner)?) || deck_key.len() != owner.len() + 1 + 8 {
        return Ok(None);
    }
    let mut key = deck_key;
    key.extend_from_slice(&number_key(card.0));
    Ok(Some(key))
}

pub(crate) fn card(
    tables: &impl Tables,
    owner: &str,
    card: CardId,
) -> ProviderResult<Option<Card>> {
    let Some(key) = own_card_key(tables, owner, card)? else {
        return Ok(None);
    };
    tables
        .get(Table::StudyCards, &key)?
        .map(|bytes| decode(&bytes, "a study card"))
        .transpose()
}

pub(crate) fn update_card(
    tables: &mut impl TablesMut,
    owner: &str,
    id: CardId,
    front: &str,
    back: &str,
) -> ProviderResult<Option<Card>> {
    let Some(key) = own_card_key(tables, owner, id)? else {
        return Ok(None);
    };
    let Some(bytes) = tables.get(Table::StudyCards, &key)? else {
        return Ok(None);
    };
    let mut card: Card = decode(&bytes, "a study card")?;
    card.front = front.to_string();
    card.back = back.to_string();
    tables.put(Table::StudyCards, &key, &encode(&card)?)?;
    Ok(Some(card))
}

pub(crate) fn reschedule(
    tables: &mut impl TablesMut,
    owner: &str,
    id: CardId,
    schedule: Schedule,
) -> ProviderResult<bool> {
    let Some(key) = own_card_key(tables, owner, id)? else {
        return Ok(false);
    };
    let Some(bytes) = tables.get(Table::StudyCards, &key)? else {
        return Ok(false);
    };
    let mut card: Card = decode(&bytes, "a study card")?;
    card.schedule = schedule;
    tables.put(Table::StudyCards, &key, &encode(&card)?)?;
    Ok(true)
}

pub(crate) fn delete_card(
    tables: &mut impl TablesMut,
    owner: &str,
    id: CardId,
) -> ProviderResult<bool> {
    let Some(key) = own_card_key(tables, owner, id)? else {
        return Ok(false);
    };
    tables.remove(Table::StudyCards, &key)?;
    tables.remove(Table::StudyCardIndex, &number_key(id.0))?;
    Ok(true)
}

#[cfg(test)]
pub(crate) mod contract {
    //! What every store does with decks and cards.

    use paapeos_core::study::{review, CardId, DeckId, Grade, StudyStore};

    pub(crate) async fn study(store: &dyn StudyStore) {
        let deck = store.create_deck("ana", "Spanish", 100).await.unwrap();
        let other = store.create_deck("bo", "Secrets", 100).await.unwrap();
        assert_ne!(deck.id, other.id);
        let card = store
            .add_card("ana", deck.id, "hola", "hello", 100)
            .await
            .unwrap()
            .unwrap();
        store
            .add_card("bo", other.id, "pin", "1234", 100)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            store.decks("ana").await.unwrap(),
            std::slice::from_ref(&deck)
        );
        // Nobody reaches another person's deck or card, even by its id.
        assert!(store.cards("ana", other.id).await.unwrap().is_none());
        assert!(store
            .add_card("ana", other.id, "x", "y", 100)
            .await
            .unwrap()
            .is_none());
        assert!(store.card("bo", card.id).await.unwrap().is_none());
        assert!(store
            .update_card("bo", card.id, "x", "y")
            .await
            .unwrap()
            .is_none());
        let later = review(&card.schedule, Grade::Good, 200);
        assert!(!store.reschedule("bo", card.id, later).await.unwrap());
        assert!(!store.delete_card("bo", card.id).await.unwrap());
        assert!(!store.delete_deck("bo", deck.id).await.unwrap());
        // The owner does.
        assert!(store.reschedule("ana", card.id, later).await.unwrap());
        assert_eq!(
            store.card("ana", card.id).await.unwrap().unwrap().schedule,
            later
        );
        let updated = store
            .update_card("ana", card.id, "hola!", "hello!")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (updated.front.as_str(), updated.back.as_str()),
            ("hola!", "hello!")
        );
        assert_eq!(updated.schedule, later);
        assert_eq!(store.card("ana", card.id).await.unwrap().unwrap(), updated);
        assert_eq!(store.cards("ana", deck.id).await.unwrap().unwrap().len(), 1);
        // A name that is a prefix of another is not that person.
        assert!(store.decks("an").await.unwrap().is_empty());
        assert!(store.card("an", card.id).await.unwrap().is_none());
        assert!(store.delete_deck("ana", deck.id).await.unwrap());
        assert!(store.card("ana", card.id).await.unwrap().is_none());
        assert!(store.cards("ana", DeckId(999)).await.unwrap().is_none());
        assert!(store.card("ana", CardId(999)).await.unwrap().is_none());
        assert_eq!(store.decks("bo").await.unwrap().len(), 1);
    }
}
