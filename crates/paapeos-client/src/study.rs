//! The caller's own study decks (`/api/v1/study...`, ADR 26). A refusal
//! comes back as [`ClientError`] with the status and the server's sentence.

use crate::{Client, ClientError};
use paapeos_core::presentation::ui::Screen;
use paapeos_core::study::{
    Card, CardId, Deck, DeckId, Grade, NewCard, NewDeck, ReviewRequest, StudyView, UpdateCard,
};
use reqwest::Method;

impl Client {
    /// `GET /api/v1/study`: the caller's decks.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn study(&self) -> Result<StudyView, ClientError> {
        self.get("api/v1/study").await
    }

    /// `GET /api/v1/study/ui`: the caller's decks as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn study_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/study/ui").await
    }

    /// `POST /api/v1/study/decks`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn create_deck(&self, name: &str) -> Result<Deck, ClientError> {
        let body = NewDeck {
            name: name.to_string(),
        };
        self.send_json(Method::POST, "api/v1/study/decks", Some(&body))
            .await
    }

    /// `DELETE /api/v1/study/decks/{id}`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn delete_deck(&self, deck: DeckId) -> Result<(), ClientError> {
        self.no_content(Method::DELETE, &format!("api/v1/study/decks/{}", deck.0))
            .await
    }

    /// `GET /api/v1/study/decks/{id}/cards`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn deck_cards(&self, deck: DeckId) -> Result<Vec<Card>, ClientError> {
        self.get(&format!("api/v1/study/decks/{}/cards", deck.0))
            .await
    }

    /// `POST /api/v1/study/decks/{id}/cards`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn add_card(
        &self,
        deck: DeckId,
        front: &str,
        back: &str,
    ) -> Result<Card, ClientError> {
        let body = NewCard {
            front: front.to_string(),
            back: back.to_string(),
        };
        self.send_json(
            Method::POST,
            &format!("api/v1/study/decks/{}/cards", deck.0),
            Some(&body),
        )
        .await
    }

    /// `GET /api/v1/study/decks/{id}/due`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn due_cards(&self, deck: DeckId) -> Result<Vec<Card>, ClientError> {
        self.get(&format!("api/v1/study/decks/{}/due", deck.0))
            .await
    }

    /// `GET /api/v1/study/decks/{id}/due/ui`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn due_screen(&self, deck: DeckId) -> Result<Screen, ClientError> {
        self.get(&format!("api/v1/study/decks/{}/due/ui", deck.0))
            .await
    }

    /// `PUT /api/v1/study/cards/{id}`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn update_card(
        &self,
        card: CardId,
        front: &str,
        back: &str,
    ) -> Result<Card, ClientError> {
        let body = UpdateCard {
            front: front.to_string(),
            back: back.to_string(),
        };
        self.send_json(
            Method::PUT,
            &format!("api/v1/study/cards/{}", card.0),
            Some(&body),
        )
        .await
    }

    /// `POST /api/v1/study/cards/{id}/review`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn review_card(&self, card: CardId, grade: Grade) -> Result<Card, ClientError> {
        self.send_json(
            Method::POST,
            &format!("api/v1/study/cards/{}/review", card.0),
            Some(&ReviewRequest { grade }),
        )
        .await
    }

    /// `DELETE /api/v1/study/cards/{id}`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn delete_card(&self, card: CardId) -> Result<(), ClientError> {
        self.no_content(Method::DELETE, &format!("api/v1/study/cards/{}", card.0))
            .await
    }

    async fn no_content(&self, method: Method, path: &str) -> Result<(), ClientError> {
        let (status, text) = self.send(method, path, None).await?;
        if status.is_success() {
            Ok(())
        } else {
            Err(ClientError::from_status(status.as_u16(), path, &text))
        }
    }
}
