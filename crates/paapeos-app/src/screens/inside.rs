//! What several places with a figure say in the same way: the button to the
//! pages of a program, why a source gave nothing, and its row beside others.

use super::states::{said, why, Answer};
use super::Texts;
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::figure::Figure;
use paapeos_core::presentation::ui::{Action, Block, Card, CardStyle, Target};
use paapeos_core::section::Failure;

/// The answer of a screen that has no number.
pub(super) fn sentence(health: Health, sentence: String, detail: String) -> Block {
    let answer = Answer {
        number: None,
        sentence,
        detail,
        health,
    };
    answer.block()
}

/// A button of an answer, that opens the pages of the program `name`.
pub(super) fn site(name: &str, label: String, url: &str) -> [Block; 2] {
    let card = Card {
        title: name.to_string(),
        action: Some(Action {
            label,
            url: url.to_string(),
            target: None,
        }),
        ..Card::default()
    };
    let cards = Block::Cards {
        title: String::new(),
        style: CardStyle::Panel,
        cards: vec![card],
    };
    [Block::Main, cards]
}

impl Texts<'_> {
    /// Why a source gave nothing, in words, by the kind of its failure.
    pub(super) fn why(&self, failure: &Failure) -> String {
        self.t(why(failure.kind))
    }

    /// The way to the services, for who reads them.
    pub(super) fn see_services(&self) -> Vec<Block> {
        let module = Module::Services;
        if !module.audience().admits(self.caller) {
            return Vec::new();
        }
        self.goes(self.t("place.see"), Target::Module { module })
            .to_vec()
    }

    /// A place with nothing in it yet: `figure` hollow, what is missing and,
    /// when a service would change that, where one is added.
    pub(super) fn nothing(
        &self,
        figure: Figure,
        headline: String,
        note: String,
        service: bool,
    ) -> Vec<Block> {
        let mut blocks = self.hollow(figure, headline, note);
        if service {
            blocks.extend(self.add_service());
        }
        blocks
    }

    /// A place whose source does not answer: `figure` hollow and cut, which
    /// thing it is, and what the program itself said one step behind. `place`
    /// is the module to read again; `note` stands in for why it failed.
    pub(super) fn silent(
        &self,
        figure: Figure,
        (headline, note): (String, Option<String>),
        failure: &Failure,
        place: Option<Module>,
    ) -> Vec<Block> {
        let note = note.unwrap_or_else(|| self.why(failure));
        let mut blocks = vec![
            figure.block(&headline),
            sentence(Health::Down, headline, note),
        ];
        if let Some(module) = place {
            blocks.extend(self.goes(self.t("place.again"), Target::Module { module }));
        }
        blocks.extend(self.see_services());
        blocks.push(self.failed(String::new(), failure));
        blocks
    }

    /// The row of a source that does not answer, beside others that do.
    pub(super) fn silent_row(&self, name: &str, failure: &Failure) -> Card {
        Card {
            title: self.with("place.off", &[("name", name)]),
            subtitle: Some(self.why(failure)),
            lines: vec![failure.message.clone()],
            status: said(Health::Down, self.t("figure.part_silent")),
            ..Card::default()
        }
    }
}
