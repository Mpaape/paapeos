//! The vault (ADR 88): whether it answers, and the last day of it. paapeOS
//! reads nothing that is in it.

use super::inside::site;
use super::Texts;
use crate::Vault;
use paapeos_core::model::{time, Health, HealthSample, Module};
use paapeos_core::presentation::figure::{Figure, Span};
use paapeos_core::presentation::i18n::TextKey;
use paapeos_core::presentation::ui::{Block, Fact, Screen};
use paapeos_core::section::Failure;
use paapeos_core::service::{Capability, ServiceStatus};
use paapeos_core::whereabouts::Found;
use paapeos_core::Section;

const DAY: u64 = 86_400;

/// What is kept of the health of the vault over the last day.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    /// The reading's time, seconds since 1970, UTC.
    pub now: u64,
    /// The kind of program the vault is, for its mark.
    pub program: Option<String>,
    /// The samples, oldest first: when, and whether it answered; `None` for
    /// one that says neither.
    pub samples: Vec<(u64, Option<bool>)>,
}

impl Kept {
    /// What `samples`, the newest first, say of the day that ends `now`.
    #[must_use]
    pub fn of(now: u64, program: Option<String>, samples: &[HealthSample]) -> Kept {
        let from = now.saturating_sub(DAY);
        let read = |sample: &HealthSample| {
            let at = time::unix(&sample.at)?;
            let answered = match sample.health {
                Health::Up | Health::Degraded => Some(true),
                Health::Down => Some(false),
                Health::Unknown => None,
            };
            Some((at, answered))
        };
        let mut samples: Vec<_> = samples.iter().filter_map(read).collect();
        samples.reverse();
        // The one before the day says how it began.
        let first = samples.iter().rposition(|(at, _)| *at <= from).unwrap_or(0);
        samples.drain(..first);
        Kept {
            now,
            program,
            samples,
        }
    }

    /// From when it is known, when that is within the day; `now` when
    /// nothing is.
    fn since(&self) -> Option<u64> {
        let known = self.samples.iter().find(|(_, answered)| answered.is_some());
        let first = known.map_or(self.now, |(at, _)| *at);
        (first > self.now.saturating_sub(DAY)).then_some(first)
    }

    /// Each time it did not answer: when that began, and when it was over.
    fn failures(&self) -> Vec<(u64, Option<u64>)> {
        let mut found: Vec<(u64, Option<u64>)> = Vec::new();
        for (at, answered) in &self.samples {
            let open = found.last_mut().filter(|(_, to)| to.is_none());
            match (answered, open) {
                (Some(false), None) => found.push((*at, None)),
                (Some(true), Some(last)) => last.1 = Some(*at),
                _ => {}
            }
        }
        found
    }
}

/// `42 min`, `6h09`, `24h`: at most a day.
fn clock(seconds: u64) -> String {
    let minutes = seconds.min(DAY) / 60;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{} min", minutes.max(1)),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h{minutes:02}"),
    }
}

fn joined(parts: impl IntoIterator<Item = Option<String>>) -> String {
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    parts.join(" ")
}

/// The vault screen: whether the password vault answers, for how long, and
/// the way to it. Of the `services`, the vault's own says what opens it: this
/// server may ask it at an address that only a cluster reaches, and then
/// there is no way to offer.
pub fn vault(tx: &Texts, data: &Vault, kept: &Kept, services: &[ServiceStatus]) -> Screen {
    let mut own = services.iter().map(|one| (&one.service, &one.found));
    let own = own.find(|(service, _)| service.capabilities.contains(&Capability::Vault));
    let nothing = Found::default();
    let found = own.map_or(&nothing, |(_, found)| found);
    let bare = Figure::Day {
        now: 0,
        since: None,
        program: None,
        slots: Vec::new(),
        spans: Vec::new(),
    };
    let blocks = match &data.status {
        Section::NotConfigured => {
            let (none, note) = (tx.t("vault.none"), tx.t("vault.none_note"));
            let mut blocks = tx.nothing(bare, none, note, true);
            blocks.push(tx.not_configured(String::new(), tx.hint_for(Capability::Vault)));
            blocks
        }
        Section::Failed(failure) => off(tx, bare, failure, kept),
        Section::Ready(status) => {
            let mut blocks = answers(tx, status.version.as_deref(), kept);
            if let Some(url) = found.address(Some(&status.url)) {
                let name =
                    own.map_or_else(|| super::host_of(url), |(service, _)| service.name.as_str());
                blocks.extend(site(name, tx.t("vault.open"), url));
            }
            blocks
        }
    };
    tx.screen(Module::Vault, blocks)
}

fn off(tx: &Texts, bare: Figure, failure: &Failure, kept: &Kept) -> Vec<Block> {
    let failures = kept.failures();
    let since = failures.last().filter(|(_, to)| to.is_none());
    let since = since.map(|(from, _)| {
        let time = tx.lasting(kept.now.saturating_sub(*from));
        tx.with("vault.off_since", &[("time", &time)])
    });
    let why = since.unwrap_or_else(|| tx.why(failure));
    let note = joined([Some(why), Some(tx.t("vault.off_note"))]);
    let said = (tx.t("vault.off"), Some(note));
    tx.silent(bare, said, failure, Some(Module::Vault))
}

fn answers(tx: &Texts, version: Option<&str>, kept: &Kept) -> Vec<Block> {
    let since = kept.since();
    let failures = kept.failures();
    let last = failures.last().copied();
    let span = |(from, to): &(u64, Option<u64>)| Span {
        name: tx.t(Module::Vault.text_key()),
        from: *from,
        to: *to,
        solved: to.is_some(),
        target: None,
    };
    let figure = Figure::Day {
        now: kept.now,
        since,
        program: kept.program.clone(),
        slots: Vec::new(),
        spans: failures.iter().map(span).collect(),
    };
    let unknown = since == Some(kept.now);
    // It answers now: the last failure is over by this reading at the latest.
    let well = kept.now.saturating_sub(match last {
        Some((_, to)) => to.unwrap_or(kept.now),
        None => since.unwrap_or(kept.now.saturating_sub(DAY)),
    });
    let failed = last.map(|(from, to)| {
        let to = to.unwrap_or(kept.now);
        tx.with(
            "vault.failed",
            &[
                ("duration", &tx.lasting(to.saturating_sub(from))),
                ("time", &tx.lasting(kept.now.saturating_sub(to))),
            ],
        )
    });
    let note = joined([
        failed,
        unknown.then(|| tx.t("vault.no_history")),
        version.map(|version| tx.with("vault.is_version", &[("version", version)])),
        Some(tx.t("vault.note")),
    ]);
    let headline = tx.t("vault.answers");
    let fact = Fact {
        value: clock(well),
        label: tx.t("vault.well"),
    };
    vec![
        figure.block(&headline),
        Block::Hero {
            eyebrow: note,
            headline,
            health: Health::Up,
            facts: if unknown { Vec::new() } else { vec![fact] },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::VaultStatus;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::section::FailureKind;

    const NOW: u64 = 1_800_000_000;

    /// A sample every five minutes back from now; `down` says which.
    fn samples(hours: u64, down: impl Fn(u64) -> bool) -> Vec<HealthSample> {
        (0..hours * 12)
            .map(|at| HealthSample {
                at: time::rfc3339(NOW - at * 300),
                health: if down(at) { Health::Down } else { Health::Up },
            })
            .collect()
    }

    fn drawn(status: Section<VaultStatus>, samples: &[HealthSample]) -> Screen {
        drawn_with(status, samples, &[])
    }

    fn drawn_with(
        status: Section<VaultStatus>,
        samples: &[HealthSample],
        services: &[ServiceStatus],
    ) -> Screen {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let kept = Kept::of(NOW, Some("vaultwarden".into()), samples);
        vault(&tx, &Vault { status, read: None }, &kept, services)
    }

    fn ready() -> Section<VaultStatus> {
        Section::Ready(VaultStatus {
            url: "https://vault.example.org".into(),
            version: Some("2026.6.0".into()),
        })
    }

    fn answer(screen: &Screen) -> (String, String, Option<String>) {
        let hero = screen.blocks.iter().find_map(|block| match block {
            Block::Hero {
                headline,
                eyebrow,
                facts,
                ..
            } => Some((headline, eyebrow, facts.first())),
            _ => None,
        });
        let (headline, note, fact) = hero.unwrap();
        (
            headline.clone(),
            note.clone(),
            fact.map(|fact| fact.value.clone()),
        )
    }

    fn day(screen: &Screen) -> (Option<u64>, Vec<Span>) {
        match &screen.blocks[0] {
            Block::Figure {
                figure: Figure::Day { since, spans, .. },
                ..
            } => (*since, spans.clone()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_last_day_is_what_was_kept_and_no_more() {
        // Fifteen minutes without an answer, six hours ago.
        let screen = drawn(ready(), &samples(48, |at| (73..76).contains(&at)));
        let (headline, note, value) = answer(&screen);
        assert_eq!(headline, "The vault answers");
        assert_eq!(value.as_deref(), Some("6h"));
        assert!(
            note.starts_with("It did not answer for 15 min, 6 h ago."),
            "{note}"
        );
        assert!(note.contains("2026.6.0"), "{note}");
        let (since, spans) = day(&screen);
        assert_eq!((since, spans.len()), (None, 1));
        assert!(spans[0].solved && spans[0].to == Some(NOW - 72 * 300));

        // Two hours are kept: the rest of the day is not said to be good.
        let screen = drawn(ready(), &samples(2, |_| false));
        assert_eq!(day(&screen), (Some(NOW - 23 * 300), Vec::new()));
        assert_eq!(answer(&screen).2.as_deref(), Some("1h55"));

        // Nothing is kept: no day is claimed, and no number.
        let screen = drawn(ready(), &[]);
        assert_eq!(day(&screen).0, Some(NOW));
        let (_, note, value) = answer(&screen);
        assert_eq!(value, None);
        assert!(note.contains("no history is kept"), "{note}");
    }

    #[test]
    fn the_way_to_the_vault_is_the_button() {
        let screen = drawn(ready(), &[]);
        let main = screen
            .blocks
            .iter()
            .position(|b| *b == Block::Main)
            .unwrap();
        let Block::Cards { cards, .. } = &screen.blocks[main + 1] else {
            panic!("{:?}", screen.blocks)
        };
        let action = cards[0].action.as_ref().unwrap();
        assert_eq!(action.url, "https://vault.example.org");
        assert_eq!(cards[0].title, "vault.example.org");
    }

    #[test]
    fn the_vault_opens_at_its_front_door_or_not_at_all() {
        let url = "http://vault.home.svc:80";
        let ready = || {
            Section::Ready(VaultStatus {
                url: url.into(),
                version: None,
            })
        };
        let mut own = ServiceStatus {
            service: paapeos_core::service::ServiceInfo {
                id: "vault".into(),
                name: "VAULT".into(),
                adapter: "web".into(),
                capabilities: vec![Capability::Vault],
                modules: vec![Module::Vault],
                url: Some(url.into()),
                runs_on: None,
                place: None,
                health_url: None,
                url_is_page: true,
            },
            health: Health::Up,
            found: Found::default(),
            checked_at: None,
            on_purpose: false,
        };
        let opens = |one: &ServiceStatus| {
            let screen = drawn_with(ready(), &[], std::slice::from_ref(one));
            let cards = screen.blocks.iter().find_map(|block| match block {
                Block::Cards { cards, .. } => Some(cards),
                _ => None,
            });
            let action = cards.and_then(|cards| cards[0].action.as_ref());
            // A button is drawn only for a way that is there.
            let main = screen.blocks.contains(&Block::Main);
            assert_eq!(main, action.is_some(), "{:?}", screen.blocks);
            action.map(|action| action.url.clone())
        };
        assert_eq!(opens(&own), None);
        own.found.opens = Some("https://vault.example.org".into());
        assert_eq!(opens(&own).as_deref(), Some("https://vault.example.org"));
    }

    #[test]
    fn a_vault_that_does_not_answer_says_since_when_and_what_still_works() {
        let failed = Failure::new(FailureKind::Unreachable, "vault: connection refused");
        let screen = drawn(Section::Failed(failed), &samples(48, |at| at < 5));
        assert!(matches!(&screen.blocks[0], Block::Figure { figure, .. } if figure.is_bare()));
        let (headline, note, value) = answer(&screen);
        assert_eq!(
            (headline.as_str(), value),
            ("The vault does not answer", None)
        );
        assert!(
            note.contains("20 min") && note.contains("still work"),
            "{note}"
        );
        // What the program said is behind it, and is not the sentence.
        assert!(
            matches!(screen.blocks.last(), Some(Block::Notice { code: Some(code), .. })
            if code == "vault: connection refused")
        );
        assert!(!note.contains("refused"));
    }
}
