//! Cron schedules in words.
//!
//! [`parse`] reads the five-field cron expressions that can be said exactly:
//! steps of minutes, a minute of every hour, a time every day, a time on one
//! weekday and a time on one day of every month. Everything else, including
//! ranges and lists, stays as it came. An optional `CRON_TZ=` or `TZ=` prefix
//! is kept and shown with the time.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::cron::{parse, Cron};
//! use paapeos_core::presentation::i18n::{I18n, Lang};
//!
//! let texts = I18n::load().unwrap();
//! assert_eq!(
//!     parse("*/10 * * * *").words(&texts, Lang::Pt),
//!     "A cada 10 minutos"
//! );
//! assert_eq!(
//!     parse("23 4 * * *").words(&texts, Lang::Pt),
//!     "Todo dia às 04:23"
//! );
//! assert_eq!(parse("not cron"), Cron::Raw("not cron".into()));
//! ```

use crate::presentation::i18n::{I18n, Lang};

/// A day of the week, Monday first as people say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weekday {
    /// Monday.
    Mon,
    /// Tuesday.
    Tue,
    /// Wednesday.
    Wed,
    /// Thursday.
    Thu,
    /// Friday.
    Fri,
    /// Saturday.
    Sat,
    /// Sunday.
    Sun,
}

impl Weekday {
    fn text_key(self) -> &'static str {
        match self {
            Weekday::Mon => "jobs.cron.weekday.mon",
            Weekday::Tue => "jobs.cron.weekday.tue",
            Weekday::Wed => "jobs.cron.weekday.wed",
            Weekday::Thu => "jobs.cron.weekday.thu",
            Weekday::Fri => "jobs.cron.weekday.fri",
            Weekday::Sat => "jobs.cron.weekday.sat",
            Weekday::Sun => "jobs.cron.weekday.sun",
        }
    }
}

/// What a cron expression says, when it can be said exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cron {
    /// Every `minutes` minutes, when the step divides the hour.
    EveryMinutes {
        /// Minutes between runs.
        minutes: u8,
        /// The time zone the source gave, if any.
        zone: Option<String>,
    },
    /// Every hour at minute `minute`.
    EveryHour {
        /// The minute of the hour, from 0 to 59.
        minute: u8,
        /// The time zone the source gave, if any.
        zone: Option<String>,
    },
    /// Every day at `hour`:`minute`.
    EveryDay {
        /// The hour of the day, from 0 to 23.
        hour: u8,
        /// The minute of the hour, from 0 to 59.
        minute: u8,
        /// The time zone the source gave, if any.
        zone: Option<String>,
    },
    /// On one weekday at `hour`:`minute`.
    OnWeekday {
        /// The day of the week.
        weekday: Weekday,
        /// The hour of the day, from 0 to 23.
        hour: u8,
        /// The minute of the hour, from 0 to 59.
        minute: u8,
        /// The time zone the source gave, if any.
        zone: Option<String>,
    },
    /// On one day of every month at `hour`:`minute`.
    OnMonthDay {
        /// The day of the month, from 1 to 31.
        day: u8,
        /// The hour of the day, from 0 to 23.
        hour: u8,
        /// The minute of the hour, from 0 to 59.
        minute: u8,
        /// The time zone the source gave, if any.
        zone: Option<String>,
    },
    /// Anything else, exactly as it came.
    Raw(String),
}

impl Cron {
    /// [`parse`] as a method.
    #[must_use]
    pub fn parse(text: &str) -> Cron {
        parse(text)
    }

    /// How many seconds pass between two runs, when this form says it.
    /// `None` for a form it cannot say exactly or a day of a month, whose
    /// period is not one number.
    #[must_use]
    pub fn period_seconds(&self) -> Option<u64> {
        match self {
            Cron::EveryMinutes { minutes, .. } => Some(u64::from(*minutes).saturating_mul(60)),
            Cron::EveryHour { .. } => Some(3600),
            Cron::EveryDay { .. } => Some(86_400),
            Cron::OnWeekday { .. } => Some(7 * 86_400),
            Cron::OnMonthDay { .. } => Some(30 * 86_400),
            Cron::Raw(_) => None,
        }
    }

    /// Writes this schedule in `lang`, through the translations of
    /// `locales/`. A [`Cron::Raw`] is returned as it came. A time zone given
    /// by the source is written after the time, in parentheses.
    #[must_use]
    pub fn words(&self, texts: &I18n, lang: Lang) -> String {
        match self {
            Cron::EveryMinutes { minutes, zone } => {
                let words = texts.count(lang, "jobs.cron.every_minutes", u64::from(*minutes));
                with_zone(words, zone)
            }
            Cron::EveryHour { minute, zone } => {
                let words = texts
                    .t(lang, "jobs.cron.every_hour")
                    .replace("{minute}", &minute.to_string());
                with_zone(words, zone)
            }
            Cron::EveryDay { hour, minute, zone } => {
                let words = texts
                    .t(lang, "jobs.cron.every_day")
                    .replace("{time}", &clock(*hour, *minute));
                with_zone(words, zone)
            }
            Cron::OnWeekday {
                weekday,
                hour,
                minute,
                zone,
            } => {
                let day = texts.t(lang, weekday.text_key());
                let words = texts
                    .t(lang, "jobs.cron.on_weekday")
                    .replace("{weekday}", day)
                    .replace("{time}", &clock(*hour, *minute));
                with_zone(words, zone)
            }
            Cron::OnMonthDay {
                day,
                hour,
                minute,
                zone,
            } => {
                let words = texts
                    .t(lang, "jobs.cron.on_month_day")
                    .replace("{day}", &day.to_string())
                    .replace("{time}", &clock(*hour, *minute));
                with_zone(words, zone)
            }
            Cron::Raw(text) => text.clone(),
        }
    }
}

/// Reads `text` as one of the exact forms, or keeps it as [`Cron::Raw`].
///
/// Only the five fields `minute hour day-of-month month day-of-week` are
/// read, with an optional `CRON_TZ=` or `TZ=` prefix. A step of minutes is
/// only every `N` minutes when `N` divides 60, and ranges, lists and other
/// forms stay raw.
#[must_use]
pub fn parse(text: &str) -> Cron {
    let mut tokens: Vec<&str> = text.split_whitespace().collect();
    let zone = match tokens.first().copied().and_then(|token| {
        token
            .strip_prefix("CRON_TZ=")
            .or_else(|| token.strip_prefix("TZ="))
    }) {
        Some(zone) => {
            if zone.is_empty() {
                return Cron::Raw(text.to_string());
            }
            let zone = Some(zone.to_string());
            tokens.remove(0);
            zone
        }
        None => None,
    };
    if tokens.len() != 5 {
        return Cron::Raw(text.to_string());
    }
    let (minute, hour, day_of_month, month, day_of_week) =
        (tokens[0], tokens[1], tokens[2], tokens[3], tokens[4]);
    let raw = || Cron::Raw(text.to_string());
    if month != "*" {
        return raw();
    }
    if minute == "*" || minute.starts_with("*/") {
        if hour != "*" || day_of_month != "*" || day_of_week != "*" {
            return raw();
        }
        let minutes = if minute == "*" {
            1
        } else {
            match minute_step(minute) {
                Some(minutes) if 60 % minutes == 0 => minutes,
                _ => return raw(),
            }
        };
        return Cron::EveryMinutes { minutes, zone };
    }
    let Some(minute) = number(minute).filter(|minute| *minute < 60) else {
        return raw();
    };
    if hour == "*" {
        if day_of_month == "*" && day_of_week == "*" {
            return Cron::EveryHour { minute, zone };
        }
        return raw();
    }
    let Some(hour) = number(hour).filter(|hour| *hour < 24) else {
        return raw();
    };
    if day_of_month == "*" {
        if day_of_week == "*" {
            return Cron::EveryDay { hour, minute, zone };
        }
        if let Some(weekday) = weekday(day_of_week) {
            return Cron::OnWeekday {
                weekday,
                hour,
                minute,
                zone,
            };
        }
        return raw();
    }
    if day_of_week == "*" {
        if let Some(day) = number(day_of_month).filter(|day| (1..=31).contains(day)) {
            return Cron::OnMonthDay {
                day,
                hour,
                minute,
                zone,
            };
        }
    }
    raw()
}

/// [`Cron::words`] for a value; see there.
#[must_use]
pub fn words(cron: &Cron, texts: &I18n, lang: Lang) -> String {
    cron.words(texts, lang)
}

fn number(field: &str) -> Option<u8> {
    if field.is_empty() || !field.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    field.parse().ok()
}

fn minute_step(field: &str) -> Option<u8> {
    let step = field.strip_prefix("*/")?;
    let minutes = number(step)?;
    (minutes > 0 && minutes < 60).then_some(minutes)
}

fn weekday(field: &str) -> Option<Weekday> {
    const NAMES: [(&str, Weekday); 7] = [
        ("sun", Weekday::Sun),
        ("mon", Weekday::Mon),
        ("tue", Weekday::Tue),
        ("wed", Weekday::Wed),
        ("thu", Weekday::Thu),
        ("fri", Weekday::Fri),
        ("sat", Weekday::Sat),
    ];
    if let Some(day) = number(field) {
        return match day {
            0 | 7 => Some(Weekday::Sun),
            1 => Some(Weekday::Mon),
            2 => Some(Weekday::Tue),
            3 => Some(Weekday::Wed),
            4 => Some(Weekday::Thu),
            5 => Some(Weekday::Fri),
            6 => Some(Weekday::Sat),
            _ => None,
        };
    }
    NAMES
        .into_iter()
        .find(|(name, _)| field.eq_ignore_ascii_case(name))
        .map(|(_, day)| day)
}

fn clock(hour: u8, minute: u8) -> String {
    format!("{hour:02}:{minute:02}")
}

fn with_zone(words: String, zone: &Option<String>) -> String {
    match zone {
        Some(zone) => format!("{words} ({zone})"),
        None => words,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_forms_it_can_say() {
        assert_eq!(
            parse("*/10 * * * *"),
            Cron::EveryMinutes {
                minutes: 10,
                zone: None
            }
        );
        assert_eq!(
            parse("* * * * *"),
            Cron::EveryMinutes {
                minutes: 1,
                zone: None
            }
        );
        assert_eq!(
            parse("30 * * * *"),
            Cron::EveryHour {
                minute: 30,
                zone: None
            }
        );
        assert_eq!(
            parse("23 4 * * *"),
            Cron::EveryDay {
                hour: 4,
                minute: 23,
                zone: None
            }
        );
        assert_eq!(
            parse("0 3 * * 1"),
            Cron::OnWeekday {
                weekday: Weekday::Mon,
                hour: 3,
                minute: 0,
                zone: None
            }
        );
        assert_eq!(
            parse("0 3 * * MON"),
            Cron::OnWeekday {
                weekday: Weekday::Mon,
                hour: 3,
                minute: 0,
                zone: None
            }
        );
        assert_eq!(
            parse("0 3 * * 0"),
            Cron::OnWeekday {
                weekday: Weekday::Sun,
                hour: 3,
                minute: 0,
                zone: None
            }
        );
        assert_eq!(
            parse("0 3 * * 7"),
            Cron::OnWeekday {
                weekday: Weekday::Sun,
                hour: 3,
                minute: 0,
                zone: None
            }
        );
        assert_eq!(
            parse("0 2 1 * *"),
            Cron::OnMonthDay {
                day: 1,
                hour: 2,
                minute: 0,
                zone: None
            }
        );
        assert_eq!(
            parse("  CRON_TZ=America/Sao_Paulo  0 3 * * *  "),
            Cron::EveryDay {
                hour: 3,
                minute: 0,
                zone: Some("America/Sao_Paulo".to_string())
            }
        );
        assert_eq!(
            parse("TZ=UTC 0 3 * * *"),
            Cron::EveryDay {
                hour: 3,
                minute: 0,
                zone: Some("UTC".to_string())
            }
        );
    }

    #[test]
    fn keeps_what_it_cannot_say_exact() {
        for raw in [
            "",
            "@daily",
            "23 4 * *",
            "23 4 * * * *",
            "*/7 * * * *",
            "*/0 * * * *",
            "0-30 * * * *",
            "0,30 * * * *",
            "0 3 * * 1-5",
            "0 3 * * 1,2",
            "0 3 15 * 1",
            "0 3 L * *",
            "0 3 * 1 *",
            "0 */2 * * *",
            "30 3 * * MON-FRI",
            "CRON_TZ= 0 3 * * *",
            "not a cron at all",
        ] {
            assert_eq!(parse(raw), Cron::Raw(raw.to_string()), "{raw}");
        }
    }

    #[test]
    fn writes_the_examples_in_three_languages() {
        let texts = I18n::load().unwrap();
        let ten = parse("*/10 * * * *");
        assert_eq!(ten.words(&texts, Lang::Pt), "A cada 10 minutos");
        assert_eq!(ten.words(&texts, Lang::En), "Every 10 minutes");
        assert_eq!(ten.words(&texts, Lang::Es), "Cada 10 minutos");
        let daily = parse("23 4 * * *");
        assert_eq!(daily.words(&texts, Lang::Pt), "Todo dia às 04:23");
        assert_eq!(daily.words(&texts, Lang::En), "Every day at 04:23");
        assert_eq!(daily.words(&texts, Lang::Es), "Todos los días a las 04:23");
        let monday = parse("0 3 * * 1");
        assert_eq!(monday.words(&texts, Lang::Pt), "Toda segunda às 03:00");
        assert_eq!(monday.words(&texts, Lang::En), "Every Monday at 03:00");
        assert_eq!(
            monday.words(&texts, Lang::Es),
            "Todos los lunes a las 03:00"
        );
        let monthly = parse("0 2 1 * *");
        assert_eq!(
            monthly.words(&texts, Lang::Pt),
            "Dia 1 de cada mês às 02:00"
        );
        assert_eq!(
            monthly.words(&texts, Lang::En),
            "Day 1 of every month at 02:00"
        );
        assert_eq!(
            monthly.words(&texts, Lang::Es),
            "Día 1 de cada mes a las 02:00"
        );
    }

    #[test]
    fn writes_hours_weekdays_zones_and_raw() {
        let texts = I18n::load().unwrap();
        let hourly = parse("30 * * * *");
        assert_eq!(hourly.words(&texts, Lang::Pt), "A cada hora aos 30 minutos");
        assert_eq!(hourly.words(&texts, Lang::En), "Every hour at minute 30");
        assert_eq!(hourly.words(&texts, Lang::Es), "Cada hora en el minuto 30");
        let weekend = parse("0 9 * * 6");
        assert_eq!(weekend.words(&texts, Lang::Pt), "Todo sábado às 09:00");
        let zone = parse("CRON_TZ=UTC 0 3 * * *");
        assert_eq!(zone.words(&texts, Lang::Pt), "Todo dia às 03:00 (UTC)");
        let raw = parse("0 3 * * 1-5");
        assert_eq!(raw.words(&texts, Lang::Pt), "0 3 * * 1-5");
        assert_eq!(words(&raw, &texts, Lang::En), "0 3 * * 1-5");
        assert_eq!(Cron::parse("*/10 * * * *"), ten());
    }

    fn ten() -> Cron {
        Cron::EveryMinutes {
            minutes: 10,
            zone: None,
        }
    }
}
