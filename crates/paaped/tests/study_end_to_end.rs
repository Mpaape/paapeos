//! Study end to end (ADR 26): the real `paaped` binary keeps each person's
//! decks in its own database, schedules answers with SM-2, keeps them over
//! a restart, and lets nobody else reach them, operators included.

mod support;

use paapeos_client::ClientError;
use paapeos_core::presentation::ui::{Block, Screen};
use paapeos_core::study::{DeckId, Grade, DAY};
use support::{Lab, LabOptions};

fn status(error: &ClientError) -> Option<u16> {
    match error {
        ClientError::Status { status, .. } => Some(*status),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_person_studies_their_own_decks_over_a_restart() {
    let extra = r#"
[[sections]]
id = "study"
icon = "study"
order = 18
names = { en = "Study", es = "Estudio", pt = "Estudo" }
"#;
    let mut lab = Lab::start_with(
        "study",
        LabOptions {
            extra: extra.to_string(),
            ..LabOptions::default()
        },
    )
    .await;

    let deck = lab.viewer.create_deck("Castellano B1").await.unwrap();
    let card = lab
        .viewer
        .add_card(deck.id, "la llave", "the key")
        .await
        .unwrap();
    let due = lab.viewer.due_cards(deck.id).await.unwrap();
    assert_eq!(due.len(), 1);
    let answered = lab.viewer.review_card(card.id, Grade::Good).await.unwrap();
    assert_eq!(answered.schedule.interval_days, 1);
    assert!(answered.schedule.due >= answered.schedule.last.unwrap() + DAY);
    assert!(lab.viewer.due_cards(deck.id).await.unwrap().is_empty());
    let edited = lab
        .viewer
        .update_card(card.id, "la llave!", "the key!")
        .await
        .unwrap();
    assert_eq!(
        (edited.front.as_str(), edited.back.as_str()),
        ("la llave!", "the key!")
    );
    assert_eq!(edited.schedule, answered.schedule);

    // The operator reaches none of it, not even by id.
    assert!(lab.operator.study().await.unwrap().decks.is_empty());
    for refused in [
        lab.operator.deck_cards(deck.id).await.unwrap_err(),
        lab.operator
            .review_card(card.id, Grade::Again)
            .await
            .unwrap_err(),
        lab.operator
            .update_card(card.id, "x", "y")
            .await
            .unwrap_err(),
        lab.operator.delete_deck(deck.id).await.unwrap_err(),
        lab.operator.add_card(deck.id, "x", "y").await.unwrap_err(),
    ] {
        assert_eq!(status(&refused), Some(404), "{refused}");
    }
    let tool = lab
        .operator
        .call_tool("study_due", serde_json::json!({ "deck": deck.id.0 }))
        .await
        .unwrap();
    assert!(tool.is_error && !tool.text.contains("the key"));

    // Kept over a restart, with its schedule.
    lab.restart().await;
    let view = lab.viewer.study().await.unwrap();
    assert_eq!(view.decks.len(), 1);
    assert_eq!((view.decks[0].cards, view.decks[0].due), (1, 0));
    let cards = lab.viewer.deck_cards(DeckId(deck.id.0)).await.unwrap();
    assert_eq!(cards[0].schedule, answered.schedule);
    assert_eq!(
        (cards[0].front.as_str(), cards[0].back.as_str()),
        ("la llave!", "the key!")
    );

    // The section shows the person's own decks.
    let screen: Screen = lab.viewer.get("api/v1/sections/study/apps").await.unwrap();
    let column = |block: &Block| {
        let found = serde_json::to_value(block).unwrap();
        found["figure"]["kind"] == "decks" && found["figure"]["decks"][0]["name"] == "Castellano B1"
    };
    assert!(screen.blocks.iter().any(column), "{screen:?}");
    assert!(
        screen
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Hero { .. })),
        "{screen:?}"
    );
    let theirs: Screen = lab
        .operator
        .get("api/v1/sections/study/apps")
        .await
        .unwrap();
    assert!(!serde_json::to_string(&theirs)
        .unwrap()
        .contains("Castellano B1"));
}
