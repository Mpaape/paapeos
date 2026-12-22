//! What a way of writing the challenge's record has to do, and the check that
//! the record can be seen before the authority is told to look.
//!
//! The check asks the resolver the operator configured, over TCP, which every
//! resolver answers (RFC 7766). A resolver follows a `CNAME`, so a challenge
//! name the owner points at another zone is checked the same way.

use crate::dns::over_tcp;
use async_trait::async_trait;
use hickory_proto::op::{Message, MessageType, OpCode, Query, ResponseCode};
use hickory_proto::rr::{Name, RData, RecordType};
use paapeos_core::ports::{ProviderError, ProviderResult};
use std::net::SocketAddr;
use std::time::Duration;

/// Longest one question to the resolver may take, so that one that is lost
/// does not use up the whole limit.
const ASK_LIMIT: Duration = Duration::from_secs(5);

/// Writes and removes the `TXT` records of DNS-01 challenges.
#[async_trait]
pub trait DnsChallenge: Send + Sync {
    /// Publishes `value` in a `TXT` record at `name`, next to any value
    /// already there: a domain and its wildcard are proved at the same name.
    async fn present(&self, name: &str, value: &str) -> ProviderResult<()>;

    /// Removes the record at `name` that holds `value`, and no other. A
    /// record that is not there is not an error.
    async fn clean(&self, name: &str, value: &str) -> ProviderResult<()>;
}

/// Removes the records of `(name, value)` pairs, every one of them even when
/// some fail.
///
/// The answer is what to report, one sentence for each record left behind.
/// It is not a `Result`: a record left in a zone is no reason to throw away a
/// certificate that was issued.
pub async fn clean_up(challenge: &dyn DnsChallenge, records: &[(&str, &str)]) -> Vec<String> {
    let mut left = Vec::new();
    for (name, value) in records {
        if let Err(error) = challenge.clean(name, value).await {
            left.push(format!(
                "the TXT record at {name} could not be removed: {error}"
            ));
        }
    }
    left
}

/// Waits until `resolver` answers a `TXT` record at `name` that holds
/// `value`, asking again after `pause`.
///
/// # Errors
///
/// [`ProviderError::Timeout`] when `limit` passes first, with what the last
/// question found; [`ProviderError::Invalid`] when `name` is not a name.
pub async fn propagated(
    resolver: SocketAddr,
    name: &str,
    value: &str,
    limit: Duration,
    pause: Duration,
) -> ProviderResult<()> {
    let name = absolute(name)?;
    let mut last = "the resolver did not answer";
    let asking = async {
        loop {
            match tokio::time::timeout(ASK_LIMIT, txt(resolver, &name)).await {
                Ok(Ok(values)) if values.iter().any(|found| found == value.as_bytes()) => return,
                Ok(Ok(_)) => last = "the record is not there",
                Ok(Err(reason)) => last = reason,
                Err(_) => last = "the resolver did not answer",
            }
            tokio::time::sleep(pause).await;
        }
    };
    match tokio::time::timeout(limit, asking).await {
        Ok(()) => Ok(()),
        Err(_) => Err(ProviderError::Timeout(format!(
            "the TXT record at {name} was not seen in {} seconds: {last}",
            limit.as_secs()
        ))),
    }
}

/// The values of the `TXT` records `resolver` answers for `name`.
async fn txt(resolver: SocketAddr, name: &Name) -> Result<Vec<Vec<u8>>, &'static str> {
    let mut question = Message::query();
    question.metadata.recursion_desired = true;
    question.add_query(Query::query(name.clone(), RecordType::TXT));
    let bytes = question.to_vec().map_err(|_| "invalid name")?;
    let answer = over_tcp(resolver, &bytes)
        .await
        .map_err(|_| "the resolver did not answer")?;
    let answer = Message::from_vec(&answer).map_err(|_| "the resolver's answer cannot be read")?;
    if answer.id != question.id
        || answer.message_type != MessageType::Response
        || answer.op_code != OpCode::Query
    {
        return Err("the resolver answered another question");
    }
    match answer.response_code {
        ResponseCode::NoError | ResponseCode::NXDomain => {}
        _ => return Err("the resolver reported an error"),
    }
    Ok(answer
        .answers
        .iter()
        .filter_map(|record| match &record.data {
            RData::TXT(txt) => Some(txt.txt_data.concat()),
            _ => None,
        })
        .collect())
}

/// `name` as a fully qualified DNS name.
pub(super) fn absolute(name: &str) -> ProviderResult<Name> {
    let mut parsed = Name::from_ascii(name)
        .map_err(|_| ProviderError::Invalid(format!("not a DNS name: {name}")))?;
    parsed.set_fqdn(true);
    Ok(parsed)
}
