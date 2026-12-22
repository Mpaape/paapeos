//! Body weight and workouts of a wger Workout Manager, through its REST API
//! v2, with a permanent API key sent as `Authorization: Token`.
//!
//! Written from wger's official API documentation ("Using the API",
//! <https://wger.readthedocs.io/en/latest/api/api.html>, source in
//! <https://github.com/wger-project/docs>) and the serializers of wger
//! 2.7 (`wger/weight/api/serializers.py`, `wger/manager/api/serializers.py`,
//! `wger/core/api/serializers.py` in <https://github.com/wger-project/wger>),
//! and tried against wger 2.7 (`.github/live/personal/wger.sh`):
//!
//! - `GET /api/v2/userprofile/`: `weight_unit` (`kg` or `lb`), the unit every
//!   weight is returned in. Nothing else of the profile is kept.
//! - `GET /api/v2/weightentry/?ordering=-date&limit=N`: `results[]` with
//!   `date` and `weight`, a decimal written as text.
//! - `GET /api/v2/workoutsession/?ordering=-datetime_start,-date&limit=N`:
//!   `results[]` with `datetime_start` (`date` before 2.7; a server ignores
//!   the one it does not have in `ordering`, and by itself answers the
//!   oldest first) and `impression` (`"1"` bad, `"2"` neutral, `"3"` good).
//!   Notes are never read.
//!
//! The data is sensitive (ADR 25): no value, date or answer body ever
//! reaches an error, and nothing is logged here.

use crate::http::{base, json_capped, secret};
use async_trait::async_trait;
use paapeos_core::personal::fitness::{Fitness, Impression, Weighing, WeightUnit, Workout};
use paapeos_core::personal::money::Decimal;
use paapeos_core::ports::{FitnessProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

/// The adapter's name, in errors.
const NAME: &str = "wger";
/// Weighings read.
const WEIGHINGS: &str = "30";
/// Workouts read.
const WORKOUTS: &str = "20";
/// The longest answer read.
const ANSWER_MAX: usize = 2 * 1024 * 1024;

/// A wger server.
pub struct Wger {
    client: Client,
    url: String,
    name: String,
    key_file: PathBuf,
}

impl Wger {
    /// A server at `url`, asked with the permanent API key in `key_file`.
    pub fn new(client: Client, url: &str, name: Option<&str>, key_file: PathBuf) -> Wger {
        Wger {
            client,
            url: base(url),
            name: name.unwrap_or("Health").to_string(),
            key_file,
        }
    }

    async fn get(&self, key: &str, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .query(query)
            .header("Authorization", format!("Token {key}"))
            .header("Accept", "application/json");
        json_capped(request, NAME, ANSWER_MAX).await
    }
}

#[async_trait]
impl FitnessProvider for Wger {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn fitness(&self) -> ProviderResult<Fitness> {
        // Read on every call, so a rotated key is picked up.
        let key = secret(&self.key_file, "API key").await?;
        let (profile, weights, sessions) = futures::try_join!(
            self.get(&key, "/api/v2/userprofile/", &[]),
            self.get(
                &key,
                "/api/v2/weightentry/",
                &[("ordering", "-date"), ("limit", WEIGHINGS)]
            ),
            self.get(
                &key,
                "/api/v2/workoutsession/",
                &[("ordering", "-datetime_start,-date"), ("limit", WORKOUTS)]
            ),
        )?;
        Ok(Fitness {
            unit: parse_unit(&profile),
            weighings: parse_weighings(&weights)?,
            workouts: parse_workouts(&sessions)?,
        })
    }
}

/// `weight_unit` of `GET /api/v2/userprofile/`: an object, or the
/// first of `results`.
#[must_use]
pub fn parse_unit(body: &Value) -> WeightUnit {
    let profile = body
        .get("results")
        .and_then(Value::as_array)
        .and_then(|results| results.first())
        .unwrap_or(body);
    match profile.get("weight_unit").and_then(Value::as_str) {
        Some("kg") => WeightUnit::Kg,
        Some("lb") => WeightUnit::Lb,
        _ => WeightUnit::Unknown,
    }
}

fn results<'a>(body: &'a Value, what: &str) -> ProviderResult<&'a Vec<Value>> {
    body.get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::Invalid(format!("{NAME}: unexpected response, no {what} list"))
        })
}

/// `YYYY-MM-DD` from a date or a date and time.
fn day(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    let day = text.get(..10)?;
    let bytes = day.as_bytes();
    let shape = bytes.iter().enumerate().all(|(index, byte)| match index {
        4 | 7 => *byte == b'-',
        _ => byte.is_ascii_digit(),
    });
    shape.then(|| day.to_string())
}

/// The weighings of `GET /api/v2/weightentry/`, newest first.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the answer has no `results` list, or an
/// entry has no date or a weight that is not a decimal number. The error
/// never carries the value at fault.
pub fn parse_weighings(body: &Value) -> ProviderResult<Vec<Weighing>> {
    let mut weighings = results(body, "weight")?
        .iter()
        .map(|entry| {
            let date = day(entry.get("date")).ok_or_else(|| {
                ProviderError::Invalid(format!("{NAME}: a weight entry has no date"))
            })?;
            let weight: Decimal = entry
                .get("weight")
                .and_then(Value::as_str)
                .and_then(|text| text.parse().ok())
                .ok_or_else(|| {
                    ProviderError::Invalid(format!(
                        "{NAME}: a weight entry's weight is not a decimal number"
                    ))
                })?;
            Ok(Weighing { date, weight })
        })
        .collect::<ProviderResult<Vec<_>>>()?;
    weighings.sort_by(|a, b| b.date.cmp(&a.date));
    Ok(weighings)
}

/// The workouts of `GET /api/v2/workoutsession/`, newest first.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the answer has no `results` list, or a
/// session has no date.
pub fn parse_workouts(body: &Value) -> ProviderResult<Vec<Workout>> {
    let mut workouts = results(body, "workout session")?
        .iter()
        .map(|session| {
            let date = day(session.get("datetime_start"))
                .or_else(|| day(session.get("date")))
                .ok_or_else(|| {
                    ProviderError::Invalid(format!("{NAME}: a workout session has no date"))
                })?;
            let impression = match session.get("impression").and_then(Value::as_str) {
                Some("1") => Impression::Bad,
                Some("2") => Impression::Neutral,
                Some("3") => Impression::Good,
                _ => Impression::Unknown,
            };
            Ok(Workout { date, impression })
        })
        .collect::<ProviderResult<Vec<_>>>()?;
    workouts.sort_by(|a, b| b.date.cmp(&a.date));
    Ok(workouts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::HeaderMap;
    use axum::routing::get;
    use axum::{Json, Router};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/wger/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn weighings_and_workouts_are_read_exactly_and_notes_never() {
        let weighings = parse_weighings(&fixture("weightentry")).unwrap();
        assert_eq!(weighings.len(), 3);
        assert_eq!(weighings[0].date, "2026-12-15");
        assert_eq!(weighings[0].weight.to_string(), "80.1");
        let workouts = parse_workouts(&fixture("workoutsession")).unwrap();
        assert_eq!(workouts.len(), 3);
        assert_eq!(workouts[0].date, "2026-12-16");
        assert_eq!(workouts[0].impression, Impression::Good);
        assert_eq!(workouts[1].impression, Impression::Bad);
        assert_eq!(workouts[2].date, "2026-11-30", "a session of before 2.7");
        let json = serde_json::to_string(&workouts).unwrap();
        assert!(!json.contains("Knee"), "notes are never read: {json}");
        assert_eq!(parse_unit(&fixture("userprofile")), WeightUnit::Kg);
        assert_eq!(
            parse_unit(&serde_json::json!({"results": [{"weight_unit": "lb"}]})),
            WeightUnit::Lb
        );
    }

    #[test]
    fn a_bad_answer_is_an_error_that_carries_no_value() {
        assert!(parse_weighings(&serde_json::json!({"detail": "x"})).is_err());
        assert!(parse_workouts(&serde_json::json!([])).is_err());
        let bad =
            serde_json::json!({"results": [{"date": "2026-12-01", "weight": "eighty SECRET"}]});
        let error = parse_weighings(&bad).unwrap_err().to_string();
        assert!(
            !error.contains("SECRET") && !error.contains("2026"),
            "{error}"
        );
        let float = serde_json::json!({"results": [{"date": "2026-12-01", "weight": 80.1}]});
        assert!(parse_weighings(&float).is_err());
        let no_date = serde_json::json!({"results": [{"date": "yesterday", "weight": "80"}]});
        assert!(parse_weighings(&no_date).is_err());
    }

    #[tokio::test]
    async fn the_three_calls_carry_the_key_and_ask_for_the_newest() {
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        let route = move |name: &'static str| {
            let log = log.clone();
            get(
                move |Query(query): Query<HashMap<String, String>>, headers: HeaderMap| {
                    let log = log.clone();
                    async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or_default();
                        let mut query: Vec<_> = query.into_iter().collect();
                        query.sort();
                        log.lock().unwrap().push(format!("{name} {query:?} {auth}"));
                        Json(fixture(name))
                    }
                },
            )
        };
        let app = Router::new()
            .route("/api/v2/userprofile/", route("userprofile"))
            .route("/api/v2/weightentry/", route("weightentry"))
            .route("/api/v2/workoutsession/", route("workoutsession"));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("paapeos-wger-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("key"), "key-123\n").unwrap();
        let wger = Wger::new(
            Client::new(),
            &format!("http://{address}/"),
            None,
            dir.join("key"),
        );
        assert_eq!(wger.name(), "Health");
        let fitness = wger.fitness().await.unwrap();
        assert_eq!(fitness.unit, WeightUnit::Kg);
        assert_eq!(fitness.weighings.len(), 3);
        assert_eq!(fitness.workouts.len(), 3);
        let mut asked = asked.lock().unwrap().clone();
        asked.sort();
        assert_eq!(
            asked,
            vec![
                "userprofile [] Token key-123".to_string(),
                "weightentry [(\"limit\", \"30\"), (\"ordering\", \"-date\")] Token key-123"
                    .to_string(),
                "workoutsession [(\"limit\", \"20\"), (\"ordering\", \"-datetime_start,-date\")] Token key-123"
                    .to_string(),
            ]
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn failures_are_typed() {
        let routes = || {
            vec![
                (
                    "GET /api/v2/userprofile/",
                    crate::fake::Reply::fixture("wger", "userprofile.json"),
                ),
                (
                    "GET /api/v2/weightentry/",
                    crate::fake::Reply::fixture("wger", "weightentry.json"),
                ),
                (
                    "GET /api/v2/workoutsession/",
                    crate::fake::Reply::fixture("wger", "workoutsession.json"),
                ),
            ]
        };
        crate::fake::check_failures(routes, 1, ANSWER_MAX, |client, url, key| async move {
            Wger::new(client, &url, None, key).fitness().await
        })
        .await;
    }
}
