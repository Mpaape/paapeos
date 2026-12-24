//! The challenge's record written with a DNS UPDATE (RFC 2136) signed with
//! TSIG (RFC 8945), over TCP, to the server that holds the zone. `BIND`,
//! Knot, `PowerDNS` and others take such updates.
//!
//! The server's answer is believed only when it is signed with the same key.
//! A refusal often comes unsigned: it is reported, never taken as done.

use super::dns01::{absolute, DnsChallenge};
use crate::dns::over_tcp;
use crate::http::secret;
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hickory_proto::op::update_message::{append, delete_by_rdata};
use hickory_proto::op::{Message, MessageType, OpCode, ResponseCode};
use hickory_proto::rr::rdata::tsig::TsigAlgorithm;
use hickory_proto::rr::rdata::TXT;
use hickory_proto::rr::{Name, RData, Record, RecordSet, TSigner};
use paapeos_core::config::resolver_address;
use paapeos_core::ports::{ProviderError, ProviderResult};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The time to live, in seconds, of the records it writes.
const TTL: u32 = 60;
/// How far apart, in seconds, the two clocks may be (RFC 8945, section 10).
const FUDGE: u16 = 300;

/// A zone on a server that takes signed updates.
pub struct Rfc2136 {
    server: String,
    zone: Name,
    key_name: Name,
    algorithm: TsigAlgorithm,
    token_file: PathBuf,
    timeout: Duration,
}

impl Rfc2136 {
    /// The zone `zone` on `server` (an address or a host name, with its port
    /// when it is not 53), written with the TSIG key `key_name`.
    ///
    /// `algorithm` is `hmac-sha256`, `hmac-sha384` or `hmac-sha512`.
    /// `token_file` holds the key's secret in base64, as a `BIND` key file
    /// writes it.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Invalid`] for another algorithm, or a zone or key name
    /// that is not a DNS name.
    pub fn new(
        server: &str,
        zone: &str,
        key_name: &str,
        algorithm: &str,
        token_file: PathBuf,
        timeout: Duration,
    ) -> ProviderResult<Rfc2136> {
        let algorithm = match algorithm {
            "hmac-sha256" => TsigAlgorithm::HmacSha256,
            "hmac-sha384" => TsigAlgorithm::HmacSha384,
            "hmac-sha512" => TsigAlgorithm::HmacSha512,
            _ => {
                return Err(ProviderError::Invalid(format!(
                    "rfc2136: unknown TSIG algorithm {algorithm}: use hmac-sha256, hmac-sha384 or hmac-sha512"
                )))
            }
        };
        let server = match resolver_address(server) {
            Some(address) => address.to_string(),
            None if server.contains(':') => server.to_string(),
            None => format!("{server}:53"),
        };
        Ok(Rfc2136 {
            server,
            zone: absolute(zone)?,
            key_name: absolute(key_name)?,
            algorithm,
            token_file,
            timeout,
        })
    }

    /// The signer, with the secret as the file holds it now.
    async fn signer(&self) -> ProviderResult<TSigner> {
        let text = secret(&self.token_file, "TSIG key").await?;
        // Neither error carries what the file holds.
        let unusable =
            || ProviderError::Invalid("rfc2136: the TSIG key file is not base64".to_string());
        let key = STANDARD.decode(text).map_err(|_| unusable())?;
        if key.is_empty() {
            return Err(unusable());
        }
        TSigner::new(key, self.algorithm.clone(), self.key_name.clone(), FUDGE)
            .map_err(|_| ProviderError::Invalid("rfc2136: the TSIG key cannot be used".to_string()))
    }

    /// The one `TXT` record at `name` with `value`, which must be in the zone.
    fn record(&self, name: &str, value: &str) -> ProviderResult<RecordSet> {
        let name = absolute(name)?;
        if !self.zone.zone_of(&name) {
            return Err(ProviderError::Invalid(format!(
                "rfc2136: {name} is not in the zone {}",
                self.zone
            )));
        }
        let text = TXT::try_from(value.to_string()).map_err(|_| {
            ProviderError::Invalid("rfc2136: the value is too long for a TXT record".to_string())
        })?;
        Ok(Record::from_rdata(name, TTL, RData::TXT(text)).into())
    }

    /// Signs `update`, sends it and checks the server's answer.
    async fn send(&self, mut update: Message) -> ProviderResult<()> {
        let invalid = |what: &str| ProviderError::Invalid(format!("rfc2136: {what}"));
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| invalid("the clock is before 1970"))?
            .as_secs();
        let mut verifier = update
            .finalize(&self.signer().await?, now)
            .ok()
            .flatten()
            .ok_or_else(|| invalid("the update cannot be signed"))?;
        let bytes = update
            .to_vec()
            .map_err(|_| invalid("the update cannot be written"))?;
        let answer = tokio::time::timeout(self.timeout, over_tcp(self.server.as_str(), &bytes))
            .await
            .map_err(|_| ProviderError::Timeout("rfc2136: timed out".to_string()))?
            .map_err(|error| {
                ProviderError::Unreachable(format!(
                    "rfc2136: the server did not answer: {}",
                    error.kind()
                ))
            })?;
        let read = Message::from_vec(&answer).map_err(|_| invalid("the answer cannot be read"))?;
        if read.id != update.id
            || read.message_type != MessageType::Response
            || read.op_code != OpCode::Update
        {
            return Err(invalid("the server answered another message"));
        }
        match read.response_code {
            ResponseCode::NoError => {}
            code @ (ResponseCode::NotAuth | ResponseCode::Refused) => {
                return Err(ProviderError::Unauthorized(format!(
                    "rfc2136: the server refused the update ({code}): check the key's name, secret and algorithm, what it may change, and both clocks"
                )))
            }
            code => return Err(invalid(&format!("the server refused the update ({code})"))),
        }
        verifier
            .verify(&answer)
            .map_err(|_| invalid("the answer is not signed with the key"))?;
        Ok(())
    }
}

#[async_trait]
impl DnsChallenge for Rfc2136 {
    async fn present(&self, name: &str, value: &str) -> ProviderResult<()> {
        // Appending leaves the values already at the name.
        let record = self.record(name, value)?;
        self.send(append(record, self.zone.clone(), false, false))
            .await
    }

    async fn clean(&self, name: &str, value: &str) -> ProviderResult<()> {
        // Deletes by value: the other records at the name stay.
        let record = self.record(name, value)?;
        self.send(delete_by_rdata(record, self.zone.clone(), false))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acme::dns01::{clean_up, propagated};
    use hickory_proto::rr::{DNSClass, TSigResponseContext};
    use std::collections::BTreeSet;
    use std::net::SocketAddr;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const SECRET: &[u8] = b"a secret only this test knows!!!";
    const NAME: &str = "_acme-challenge.example.org";
    const FIRST: &str = "first-value-of-the-challenge-0123456789abcd";
    const SECOND: &str = "second-value-of-the-challenge-0123456789abc";

    /// How the fake server signs what it answers to an update it accepted.
    #[derive(Clone, Copy)]
    enum Signs {
        WithItsKey,
        Nothing,
        WithAnotherKey,
    }

    type Records = Arc<Mutex<BTreeSet<(String, String)>>>;

    fn signer(algorithm: TsigAlgorithm, key: &[u8]) -> TSigner {
        let name = Name::from_ascii("paapeos.").unwrap();
        TSigner::new(key.to_vec(), algorithm, name, FUDGE).unwrap()
    }

    fn values(txt: &TXT) -> String {
        String::from_utf8(txt.txt_data.concat()).unwrap()
    }

    /// The answer of an authoritative server: an update is applied only when
    /// its TSIG verifies; a question is answered from what was applied.
    fn answer(bytes: &[u8], signer: &TSigner, signs: Signs, records: &Records) -> Vec<u8> {
        let message = Message::from_vec(bytes).unwrap();
        let mut reply = Message::response(message.id, message.op_code);
        if message.op_code == OpCode::Query {
            let asked = &message.queries[0];
            for (name, value) in records.lock().unwrap().iter() {
                if *name == asked.name.to_ascii() {
                    let data = RData::TXT(TXT::try_from(value.clone()).unwrap());
                    reply.add_answer(Record::from_rdata(asked.name.clone(), TTL, data));
                }
            }
            return reply.to_vec().unwrap();
        }
        let Ok((mac, time, _)) = signer.verify_message_byte(bytes, None, true) else {
            reply.metadata.response_code = ResponseCode::NotAuth;
            return reply.to_vec().unwrap();
        };
        assert_eq!(message.queries[0].name.to_ascii(), "example.org.");
        for record in &message.authorities {
            let RData::TXT(txt) = &record.data else {
                panic!("not a TXT record: {record}");
            };
            let entry = (record.name.to_ascii(), values(txt));
            match record.dns_class {
                DNSClass::IN => records.lock().unwrap().insert(entry),
                DNSClass::NONE => records.lock().unwrap().remove(&entry),
                other => panic!("class {other}"),
            };
        }
        let signing = match signs {
            Signs::Nothing => return reply.to_vec().unwrap(),
            Signs::WithItsKey => signer.clone(),
            Signs::WithAnotherKey => self::signer(signer.algorithm().clone(), b"another"),
        };
        let unsigned = reply.to_vec().unwrap();
        let context = TSigResponseContext::new(message.id, time, signing, mac, None);
        reply.set_signature(context.sign(&unsigned).unwrap());
        reply.to_vec().unwrap()
    }

    async fn server(algorithm: TsigAlgorithm, signs: Signs) -> (SocketAddr, Records) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let records = Records::default();
        let kept = records.clone();
        let signer = signer(algorithm, SECRET);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut length = [0; 2];
                stream.read_exact(&mut length).await.unwrap();
                let mut bytes = vec![0; usize::from(u16::from_be_bytes(length))];
                stream.read_exact(&mut bytes).await.unwrap();
                let reply = answer(&bytes, &signer, signs, &kept);
                let length = u16::try_from(reply.len()).unwrap().to_be_bytes();
                stream.write_all(&length).await.unwrap();
                stream.write_all(&reply).await.unwrap();
            }
        });
        (address, records)
    }

    /// A key file of its own for one test.
    fn key_file(files: &tempfile::TempDir, name: &str, secret: &[u8]) -> PathBuf {
        let path = files
            .path()
            .join(format!("paapeos-tsig-{}-{name}", std::process::id()));
        std::fs::write(&path, format!("{}\n", STANDARD.encode(secret))).unwrap();
        path
    }

    fn client(address: SocketAddr, algorithm: &str, key: PathBuf) -> Rfc2136 {
        let server = address.to_string();
        let limit = Duration::from_secs(5);
        Rfc2136::new(&server, "example.org", "paapeos", algorithm, key, limit).unwrap()
    }

    fn held(records: &Records) -> Vec<String> {
        records
            .lock()
            .unwrap()
            .iter()
            .map(|(_, value)| value.clone())
            .collect()
    }

    #[tokio::test]
    async fn signed_updates_add_two_values_and_remove_one_at_a_time() {
        let files = tempfile::TempDir::with_prefix("paapeos-tsig-").unwrap();
        for (name, algorithm) in [
            ("hmac-sha256", TsigAlgorithm::HmacSha256),
            ("hmac-sha384", TsigAlgorithm::HmacSha384),
            ("hmac-sha512", TsigAlgorithm::HmacSha512),
        ] {
            let (address, records) = server(algorithm, Signs::WithItsKey).await;
            let key = key_file(&files, name, SECRET);
            let dns = client(address, name, key.clone());
            dns.present(NAME, FIRST).await.unwrap();
            dns.present(NAME, SECOND).await.unwrap();
            assert_eq!(held(&records), [FIRST, SECOND]);
            for value in [FIRST, SECOND] {
                let limit = Duration::from_secs(5);
                propagated(address, NAME, value, limit, Duration::from_millis(10))
                    .await
                    .unwrap();
            }
            dns.clean(NAME, FIRST).await.unwrap();
            assert_eq!(held(&records), [SECOND]);
            dns.clean(NAME, SECOND).await.unwrap();
            assert_eq!(held(&records), Vec::<String>::new());
        }
    }

    #[tokio::test]
    async fn a_wrong_key_is_refused_and_the_key_is_read_on_every_call() {
        let files = tempfile::TempDir::with_prefix("paapeos-tsig-").unwrap();
        let (address, records) = server(TsigAlgorithm::HmacSha256, Signs::WithItsKey).await;
        let key = key_file(&files, "wrong", b"not the server's secret");
        let dns = client(address, "hmac-sha256", key.clone());
        let error = dns.present(NAME, FIRST).await.unwrap_err();
        assert!(matches!(error, ProviderError::Unauthorized(_)), "{error}");
        assert_eq!(held(&records), Vec::<String>::new());

        // The right secret written to the same file: no restart needed.
        key_file(&files, "wrong", SECRET);
        dns.present(NAME, FIRST).await.unwrap();
        assert_eq!(held(&records), [FIRST]);
    }

    #[tokio::test]
    async fn an_answer_that_is_not_signed_with_the_key_is_not_believed() {
        let files = tempfile::TempDir::with_prefix("paapeos-tsig-").unwrap();
        for (name, signs) in [
            ("unsigned", Signs::Nothing),
            ("forged", Signs::WithAnotherKey),
        ] {
            let (address, _) = server(TsigAlgorithm::HmacSha256, signs).await;
            let key = key_file(&files, name, SECRET);
            let dns = client(address, "hmac-sha256", key.clone());
            let error = dns.present(NAME, FIRST).await.unwrap_err();
            assert!(error.message().contains("not signed"), "{error}");
        }
    }

    #[tokio::test]
    async fn a_failed_clean_is_reported_and_fails_nothing() {
        let files = tempfile::TempDir::with_prefix("paapeos-tsig-").unwrap();
        let (address, records) = server(TsigAlgorithm::HmacSha256, Signs::WithItsKey).await;
        let key = key_file(&files, "clean", SECRET);
        let dns = client(address, "hmac-sha256", key.clone());
        dns.present(NAME, FIRST).await.unwrap();
        key_file(&files, "clean", b"the key was changed meanwhile");

        let left = clean_up(&dns, &[(NAME, FIRST), (NAME, SECOND)]).await;

        assert_eq!(left.len(), 2, "every record is tried: {left:?}");
        assert!(
            left[0].contains(NAME) && left[0].contains("refused"),
            "{left:?}"
        );
        assert_eq!(held(&records), [FIRST]);
    }

    #[tokio::test]
    async fn a_record_that_never_appears_ends_at_the_limit() {
        let (address, _) = server(TsigAlgorithm::HmacSha256, Signs::WithItsKey).await;
        let error = propagated(
            address,
            NAME,
            FIRST,
            Duration::from_millis(300),
            Duration::from_millis(20),
        )
        .await
        .unwrap_err();
        assert!(matches!(error, ProviderError::Timeout(_)), "{error}");
        assert!(error.message().contains("not there"), "{error}");
    }

    #[tokio::test]
    async fn what_cannot_work_is_said_without_the_secret() {
        let file = PathBuf::from("/nowhere/tsig");
        let limit = Duration::from_secs(1);
        let new = |algorithm: &str| {
            Rfc2136::new(
                "192.0.2.1",
                "example.org",
                "paapeos",
                algorithm,
                file.clone(),
                limit,
            )
        };
        assert!(new("hmac-md5").is_err());
        let dns = new("hmac-sha256").unwrap();
        assert_eq!(dns.server, "192.0.2.1:53");
        let outside = dns.present("_acme-challenge.example.net", FIRST).await;
        assert!(outside.unwrap_err().message().contains("not in the zone"));

        let path = tempfile::TempDir::with_prefix("paapeos-tsig-").unwrap();
        let path = path.path().join("d");
        std::fs::write(&path, "hidden words, not base64").unwrap();
        let dns = client("127.0.0.1:9".parse().unwrap(), "hmac-sha256", path.clone());
        let error = dns.present(NAME, FIRST).await.unwrap_err();
        assert!(error.message().contains("not base64"), "{error}");
        assert!(!error.message().contains("hidden"), "{error}");
    }
}
