//! Accounts and balances of a Firefly III server, through its API v1, with a
//! Personal Access Token sent as `Authorization: Bearer`.
//!
//! Written from the official API specification, Firefly III API v6.7.8
//! (`firefly-iii-v6.7.8-v1.yaml`, published at
//! <https://api-docs.firefly-iii.org/> and in
//! <https://github.com/firefly-iii/api-docs>): `GET /api/v1/accounts` with
//! `type=asset`, paged with `page` and `limit` and `meta.pagination`. Every
//! amount is a string (`format: amount`), read as an exact decimal. Tried
//! against Firefly III 6.7.23 (`.github/live/personal/firefly-iii.sh`).
//!
//! The data is sensitive (ADR 25): no amount, name or answer body ever
//! reaches an error, and nothing is logged here.

use crate::http::{base, json_capped, secret};
use async_trait::async_trait;
use paapeos_core::personal::finance::{Account, AccountKind, Finance};
use paapeos_core::personal::money::{Currency, Decimal, Money};
use paapeos_core::ports::{FinanceProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

/// The adapter's name, in errors.
const NAME: &str = "firefly-iii";
/// Accounts asked per page.
const PER_PAGE: &str = "100";
/// Pages read at most: 2 000 accounts.
const PAGES_MAX: u64 = 20;
/// The longest answer read.
const ANSWER_MAX: usize = 4 * 1024 * 1024;

/// A Firefly III server.
pub struct Firefly {
    client: Client,
    url: String,
    name: String,
    token_file: PathBuf,
}

impl Firefly {
    /// A server at `url`, asked with the Personal Access Token in
    /// `token_file`.
    pub fn new(client: Client, url: &str, name: Option<&str>, token_file: PathBuf) -> Firefly {
        Firefly {
            client,
            url: base(url),
            name: name.unwrap_or("Finance").to_string(),
            token_file,
        }
    }

    async fn page(&self, token: &str, page: u64) -> ProviderResult<Value> {
        let request = self
            .client
            .get(format!("{}/api/v1/accounts", self.url))
            .query(&[
                ("type", "asset"),
                ("limit", PER_PAGE),
                ("page", &page.to_string()),
            ])
            .bearer_auth(token)
            .header("Accept", "application/vnd.api+json");
        json_capped(request, NAME, ANSWER_MAX).await
    }
}

#[async_trait]
impl FinanceProvider for Firefly {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn finance(&self) -> ProviderResult<Finance> {
        // Read on every call, so a rotated token is picked up.
        let token = secret(&self.token_file, "Personal Access Token").await?;
        let mut accounts = Vec::new();
        let mut page = 1;
        loop {
            let body = self.page(&token, page).await?;
            accounts.extend(parse_accounts(&body)?);
            let pages = total_pages(&body);
            if page >= pages || page >= PAGES_MAX {
                break;
            }
            page += 1;
        }
        Finance::new(accounts)
            .map_err(|_| ProviderError::Invalid(format!("{NAME}: a total is too large")))
    }
}

/// `meta.pagination.total_pages`, 1 when the answer does not say.
#[must_use]
pub fn total_pages(body: &Value) -> u64 {
    body.pointer("/meta/pagination/total_pages")
        .and_then(Value::as_u64)
        .unwrap_or(1)
}

/// The active accounts of one page of `GET /api/v1/accounts`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the answer has no `data` list, or an
/// active account has no name, no currency, or a balance that is not a
/// decimal number. The error never carries the value at fault.
pub fn parse_accounts(body: &Value) -> ProviderResult<Vec<Account>> {
    let items = body.get("data").and_then(Value::as_array).ok_or_else(|| {
        ProviderError::Invalid(format!("{NAME}: unexpected response, no account list"))
    })?;
    let invalid = |what: &str| ProviderError::Invalid(format!("{NAME}: an account {what}"));
    let mut accounts = Vec::new();
    for item in items {
        let attributes = item
            .get("attributes")
            .ok_or_else(|| invalid("has no attributes"))?;
        let field = |key: &str| attributes.get(key).and_then(Value::as_str);
        if attributes.get("active").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let name = field("name")
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| invalid("has no name"))?;
        let amount: Decimal = field("current_balance")
            .ok_or_else(|| invalid("has no balance"))?
            .parse()
            .map_err(|_| invalid("has a balance that is not a decimal number"))?;
        let currency = field("currency_code")
            .and_then(|code| Currency::new(code).ok())
            .ok_or_else(|| invalid("has no currency"))?;
        let places = attributes
            .get("currency_decimal_places")
            .and_then(Value::as_u64)
            .and_then(|places| u32::try_from(places).ok())
            .filter(|places| *places <= 18)
            .unwrap_or(2);
        accounts.push(Account {
            name: name.chars().take(120).collect(),
            kind: kind(field("account_role")),
            balance: Money {
                amount,
                currency,
                places,
            },
            counted: attributes
                .get("include_net_worth")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        });
    }
    Ok(accounts)
}

/// The kind of an asset account, from its `account_role`.
fn kind(role: Option<&str>) -> AccountKind {
    match role {
        Some("defaultAsset") => AccountKind::Checking,
        Some("savingAsset") => AccountKind::Savings,
        Some("ccAsset") => AccountKind::CreditCard,
        Some("cashWalletAsset") => AccountKind::Cash,
        Some("sharedAsset") => AccountKind::Shared,
        _ => AccountKind::Other,
    }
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
            "{}/tests/fixtures/firefly-iii/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn accounts_are_read_exactly() {
        let accounts = parse_accounts(&fixture("accounts-1")).unwrap();
        assert_eq!(accounts.len(), 2, "the inactive account is left out");
        assert_eq!(accounts[0].name, "Everyday");
        assert_eq!(accounts[0].kind, AccountKind::Checking);
        assert_eq!(accounts[0].balance.amount.to_string(), "1234.56");
        assert_eq!(accounts[0].balance.currency.as_str(), "EUR");
        assert_eq!(accounts[1].kind, AccountKind::Savings);
        assert!(!accounts[1].counted);
        assert_eq!(total_pages(&fixture("accounts-1")), 2);
    }

    #[test]
    fn a_bad_answer_is_an_error_that_carries_no_value() {
        assert!(parse_accounts(&serde_json::json!({"message": "x"})).is_err());
        let bad = serde_json::json!({"data": [{"attributes": {
            "name": "Secret name", "current_balance": "12,34 SECRET", "currency_code": "EUR"
        }}]});
        let error = parse_accounts(&bad).unwrap_err().to_string();
        assert!(
            !error.contains("SECRET") && !error.contains("12,34"),
            "{error}"
        );
        assert!(!error.contains("Secret name"), "{error}");
        let float = serde_json::json!({"data": [{"attributes": {
            "name": "A", "current_balance": 0.1, "currency_code": "EUR"
        }}]});
        assert!(
            parse_accounts(&float).is_err(),
            "a number is refused: it may have lost digits already"
        );
    }

    /// A Firefly III server that answers two pages of accounts, and keeps
    /// every request's query and `Authorization` header.
    async fn fake() -> (String, Arc<Mutex<Vec<(String, String)>>>) {
        let asked: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let log = asked.clone();
        let app = Router::new().route(
            "/api/v1/accounts",
            get(
                move |Query(query): Query<HashMap<String, String>>, headers: HeaderMap| {
                    let log = log.clone();
                    async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or_default()
                            .to_string();
                        let mut query: Vec<_> = query.into_iter().collect();
                        query.sort();
                        let query: Vec<String> =
                            query.iter().map(|(k, v)| format!("{k}={v}")).collect();
                        let page = query.contains(&"page=2".to_string());
                        log.lock().unwrap().push((query.join("&"), auth));
                        Json(fixture(if page { "accounts-2" } else { "accounts-1" }))
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{address}/"), asked)
    }

    #[tokio::test]
    async fn every_page_is_read_and_totals_are_per_currency() {
        let (url, asked) = fake().await;
        let dir = std::env::temp_dir().join(format!("paapeos-firefly-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let token = dir.join("token");
        std::fs::write(&token, "pat-123\n").unwrap();
        let firefly = Firefly::new(Client::new(), &url, Some("Money"), token);
        assert_eq!(firefly.name(), "Money");
        let finance = firefly.finance().await.unwrap();
        let asked = asked.lock().unwrap().clone();
        assert_eq!(
            asked,
            vec![
                (
                    "limit=100&page=1&type=asset".to_string(),
                    "Bearer pat-123".to_string()
                ),
                (
                    "limit=100&page=2&type=asset".to_string(),
                    "Bearer pat-123".to_string()
                ),
            ]
        );
        assert_eq!(finance.accounts.len(), 4);
        let totals: Vec<String> = finance
            .totals
            .iter()
            .map(|t| format!("{} {}", t.amount, t.currency.as_str()))
            .collect();
        // 1234.56 + 0.1 + 0.2 counted in EUR; the savings are not counted.
        assert_eq!(totals, ["1234.86 EUR"]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn a_refused_token_is_unauthorized() {
        let app = Router::new().route(
            "/api/v1/accounts",
            get(|| async { (axum::http::StatusCode::UNAUTHORIZED, "{\"message\":\"no\"}") }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("paapeos-firefly-401-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("token"), "wrong").unwrap();
        let firefly = Firefly::new(
            Client::new(),
            &format!("http://{address}"),
            None,
            dir.join("token"),
        );
        let error = firefly.finance().await.unwrap_err();
        assert!(matches!(error, ProviderError::Unauthorized(_)), "{error}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn failures_are_typed() {
        let routes = || {
            vec![(
                "GET /api/v1/accounts",
                crate::fake::Reply::fixture("firefly-iii", "accounts-2.json"),
            )]
        };
        crate::fake::check_failures(routes, 0, ANSWER_MAX, |client, url, token| async move {
            Firefly::new(client, &url, None, token).finance().await
        })
        .await;
    }
}
