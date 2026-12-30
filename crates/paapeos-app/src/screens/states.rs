//! What a place with a figure says when it has nothing yet, and when what it
//! reads from does not answer (ADR 88): one sentence in the reader's words,
//! what is missing, and the button that changes it.

use super::Texts;
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::figure::Figure;
use paapeos_core::presentation::ui::{Block, Card, CardStyle, Command, Fact, Status, Target};
use paapeos_core::section::{Failure, FailureKind};
use paapeos_core::settings::SettingsPart;

/// An answer: its number with its unit, its sentence, and the detail under
/// them.
pub(super) struct Answer {
    pub(super) number: Option<(String, String)>,
    pub(super) sentence: String,
    pub(super) detail: String,
    pub(super) health: Health,
}

impl Answer {
    pub(super) fn block(self) -> Block {
        Block::Hero {
            eyebrow: self.detail,
            headline: self.sentence,
            health: self.health,
            facts: self
                .number
                .into_iter()
                .map(|(value, label)| Fact { value, label })
                .collect(),
        }
    }
}

/// The words of `kind`, after `place.off_`.
pub(super) fn why(kind: FailureKind) -> &'static str {
    match kind {
        FailureKind::Unreachable => "place.off_unreachable",
        FailureKind::Timeout => "place.off_timeout",
        FailureKind::Unauthorized => "place.off_unauthorized",
        FailureKind::NotFound => "place.off_not_found",
        FailureKind::Invalid => "place.off_invalid",
        _ => "place.off_other",
    }
}

impl Texts<'_> {
    /// A button of the screen's answer: the first is its main one, a second
    /// a lesser one beside it.
    pub(super) fn press(&self, submit: String, command: Command) -> [Block; 2] {
        [
            Block::Main,
            Block::Form {
                title: String::new(),
                note: None,
                command,
                fields: Vec::new(),
                submit,
                error: None,
            },
        ]
    }

    /// The same for one that opens `target`.
    pub(super) fn goes(&self, submit: String, target: Target) -> [Block; 2] {
        let target = Box::new(target);
        self.press(submit, Command::Open { target })
    }

    /// The button that opens where a service is added, for who may add one.
    pub(super) fn add_service(&self) -> Vec<Block> {
        let part = SettingsPart::Services;
        let target = Target::Settings { part, item: None };
        self.caller
            .is_some_and(|caller| caller.role.may_act())
            .then(|| self.goes(self.t("place.services"), target))
            .into_iter()
            .flatten()
            .collect()
    }

    /// The place of `figure` with nothing in it: what is missing.
    pub(super) fn hollow(&self, figure: Figure, sentence: String, detail: String) -> Vec<Block> {
        self.without(figure, sentence, detail, Health::Unknown)
    }

    /// The place of `figure` whose module is turned off.
    pub(super) fn closed(&self, figure: Figure, sentence: String, detail: String) -> Vec<Block> {
        self.without(figure, sentence, detail, Health::Down)
    }

    fn without(
        &self,
        figure: Figure,
        sentence: String,
        detail: String,
        health: Health,
    ) -> Vec<Block> {
        let answer = Answer {
            number: None,
            sentence,
            detail,
            health,
        };
        vec![figure.block(&answer.sentence), answer.block()]
    }

    /// The place of `figure` when `name`, what it is read from, does not
    /// answer: said once, in the reader's words. `again` is the place
    /// itself. What the program answered is the last block.
    pub(super) fn off(
        &self,
        figure: Figure,
        name: &str,
        error: &Failure,
        again: Target,
    ) -> Vec<Block> {
        let sentence = self.t("place.off").replace("{name}", name);
        let answer = Answer {
            number: None,
            sentence,
            detail: self.t(why(error.kind)),
            health: Health::Down,
        };
        let mut blocks = vec![figure.block(&answer.sentence), answer.block()];
        blocks.extend(self.goes(self.t("place.again"), again));
        let services = Target::Module {
            module: Module::Services,
        };
        blocks.extend(self.goes(self.t("place.see"), services));
        blocks.push(self.failed(name.to_string(), error));
        blocks
    }
}

/// The rows of a list, under `title`.
pub(super) fn rows(title: String, cards: Vec<Card>) -> Option<Block> {
    let style = CardStyle::Row;
    (!cards.is_empty()).then_some(Block::Cards {
        title,
        style,
        cards,
    })
}

/// A state that is said on a row; nothing for what is in order.
pub(super) fn said(health: Health, label: String) -> Option<Status> {
    (health != Health::Up).then_some(Status { health, label })
}
