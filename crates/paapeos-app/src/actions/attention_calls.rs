//! Saying that something was stopped on purpose, and taking it back (ADR 63).

use super::catalog::ATTENTION_STOP;
use super::{done, json_of, read, Ran, Refused};
use crate::on_purpose::PurposeError;
use crate::Service;
use paapeos_core::api::actions::{ErrorBody, ErrorKind};
use paapeos_core::model::Principal;
use serde::Deserialize;
use serde_json::{json, Map, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stop {
    id: String,
    hours: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resume {
    id: String,
}

fn refused(error: PurposeError) -> ErrorBody {
    match error {
        PurposeError::NotFound => ErrorBody::new(
            ErrorKind::NotFound,
            "nothing that needs attention has that id: GET /api/v1/overview lists them",
        ),
        PurposeError::Unavailable(message) => ErrorBody::new(ErrorKind::Unavailable, message),
    }
}

impl Service {
    pub(super) async fn run_attention(
        &self,
        actor: &Principal,
        id: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Ran, Refused> {
        if !actor.role.may_act() {
            return Err(ErrorBody::new(
                ErrorKind::Forbidden,
                "saying what was stopped on purpose needs the role operator",
            )
            .needs("role operator")
            .into());
        }
        if id == ATTENTION_STOP {
            let stop: Stop = read(arguments)?;
            let mark = self.stop_on_purpose(actor, &stop.id, stop.hours).await;
            return Ok(done(json_of(&mark.map_err(refused)?)));
        }
        let resume: Resume = read(arguments)?;
        self.resume_attention(actor, &resume.id)
            .await
            .map_err(refused)?;
        Ok(done(json!({ "id": resume.id })))
    }
}
