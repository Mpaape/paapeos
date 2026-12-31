//! The public contract of the API (ADR 21): its version, the features a
//! server announces, the error envelope, and the JSON Schema of the public
//! JSON types with the check that keeps it additive.
//!
//! The schema is derived from the core's types (`schemars`), never written
//! by hand: a field added to [`Screen`] is in the schema the moment it
//! compiles. [`breaking_changes`] compares two schemas and lists what an
//! older reader or writer would no longer understand; the test
//! `tests/schema_snapshot.rs` runs it against the snapshot in
//! `schema/api-v1.schema.json`.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::contract::{breaking_changes, schema};
//!
//! let now = schema();
//! assert!(now["$defs"]["Screen"].is_object());
//! assert!(breaking_changes(&now, &now).is_empty());
//! ```

use crate::events::{Event, EventPage, Notification};
use crate::presentation::ui::Screen;
use crate::sections::SectionDeclaration;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// The major version of the contract: routes live under `/api/v1/`.
pub const API: u32 = 1;

/// The oldest client (and command line) a server of this build serves in
/// full. Raised only when a deprecated part of the contract is removed.
pub const MIN_CLIENT: &str = "0.10.0";

/// The first version of the applications and of the command line that asks
/// for the code of a second factor (ADR 90). An older one says that the
/// password was not accepted.
pub const SECOND_FACTOR_CLIENT: &str = "0.19.0";

/// What a server can do, as words a client checks before using it.
pub mod feature {
    /// A parameter of an app's action that takes several of its choices
    /// (ADR 65).
    pub const APP_FIELD_MANY: &str = "app_field_many";
    /// A field of an app's form shown only while another has one of some
    /// values (ADR 65).
    pub const APP_FIELD_WHEN: &str = "app_field_when";
    /// The fields of an app's form that take a day, an exact number, an
    /// amount, a photograph or a file, and an app's pictures (ADR 87).
    pub const APP_FIELDS: &str = "app_fields";
    /// The marks of an app's rows, its boards of days, charts by calendar
    /// periods and notices for one person (ADR 87).
    pub const APP_MARKS: &str = "app_marks";
    /// Installed apps, `/api/v1/apps/...`.
    pub const APPS: &str = "apps";
    /// The communications layer, `/api/v1/comms/...`.
    pub const COMMS: &str = "comms";
    /// The reference at `/api/v1/docs` and as MCP resources.
    pub const DOCS: &str = "docs";
    /// The event log, the stream and the notification centre.
    pub const EVENTS: &str = "events";
    /// MCP at `/mcp`.
    pub const MCP: &str = "mcp";
    /// Signing in with a name and a password, `/api/v1/session/password`.
    /// Announced while some user of the server has a password.
    pub const PASSWORD: &str = "password";
    /// The machine pool and the agent protocol.
    pub const POOL: &str = "pool";
    /// The screens of an app as places (ADR 87).
    pub const APP_PLACES: &str = "app_places";
    /// The JSON Schema at `/api/v1/schema`.
    pub const SCHEMA: &str = "schema";
    /// A code of an authenticator app after the password, for the users who
    /// turned it on: `/api/v1/session/code` (ADR 90).
    pub const SECOND_FACTOR: &str = "second_factor";
    /// Sections as data, `/api/v1/sections`.
    pub const SECTIONS: &str = "sections";
}

/// Every feature a server of this build always announces, sorted.
pub const FEATURES: [&str; 14] = [
    feature::APP_FIELD_MANY,
    feature::APP_FIELD_WHEN,
    feature::APP_FIELDS,
    feature::APP_MARKS,
    feature::APP_PLACES,
    feature::APPS,
    feature::COMMS,
    feature::DOCS,
    feature::EVENTS,
    feature::MCP,
    feature::POOL,
    feature::SCHEMA,
    feature::SECOND_FACTOR,
    feature::SECTIONS,
];

/// `GET /api/v1/version`: who the server is and what it can do.
///
/// A server older than the contract answers only `name` and `version`; it
/// is read as `api: 1` with no features and no `min_client`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ApiVersion {
    /// Always `paapeos`.
    pub name: String,
    /// The server's own version, for people; never for decisions.
    pub version: String,
    /// The major version of the contract.
    #[serde(default = "first_api")]
    pub api: u32,
    /// The oldest client this server serves in full.
    #[serde(default)]
    pub min_client: Option<String>,
    /// What this server can do.
    #[serde(default)]
    pub features: Vec<String>,
    /// The version of the project's Android client that `/get/android` hands
    /// to whoever asks; absent when it hands none. An older client says so
    /// before anybody signs in on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub android: Option<String>,
}

fn first_api() -> u32 {
    1
}

impl ApiVersion {
    /// The answer of a server of this build, at `version`.
    #[must_use]
    pub fn current(version: &str) -> ApiVersion {
        ApiVersion {
            name: "paapeos".to_string(),
            version: version.to_string(),
            api: API,
            min_client: Some(MIN_CLIENT.to_string()),
            features: FEATURES.iter().map(ToString::to_string).collect(),
            android: None,
        }
    }

    /// The answer with `feature` announced too, for what a server of this
    /// build does only as it is set up.
    #[must_use]
    pub fn with(mut self, feature: &str) -> ApiVersion {
        if !self.has(feature) {
            self.features.push(feature.to_string());
            self.features.sort();
        }
        self
    }

    /// Whether the server announces `feature`.
    #[must_use]
    pub fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|known| known == feature)
    }
}

/// The body of a refusal, on every route of `/api/v1/`.
///
/// `error` is always there, a sentence for people. The routes of apps,
/// the pool and the communications layer add `kind`, a word a program acts
/// on, with `message` (the same sentence) and, for apps, `field`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ErrorEnvelope {
    /// Why, as a sentence for people (or, on a few routes, a word).
    pub error: String,
    /// Why, as a word a program acts on, when the route has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The same sentence as `error`, next to `kind`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The field of the request at fault, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

/// The JSON Schema (draft 2020-12) of the public JSON types, as
/// `GET /api/v1/schema` serves it. Its `$defs` hold [`Screen`] and
/// everything a screen holds, [`Event`], [`EventPage`], [`Notification`],
/// [`SectionDeclaration`], [`ErrorEnvelope`] and [`ApiVersion`].
#[must_use]
pub fn schema() -> Value {
    let mut generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    generator.subschema_for::<Screen>();
    generator.subschema_for::<Event>();
    generator.subschema_for::<EventPage>();
    generator.subschema_for::<Notification>();
    generator.subschema_for::<SectionDeclaration>();
    generator.subschema_for::<ErrorEnvelope>();
    generator.subschema_for::<ApiVersion>();
    let defs: Map<String, Value> = generator.take_definitions(true).into_iter().collect();
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "/api/v1/schema",
        "title": "paapeOS API v1",
        "description": "The public JSON types of paapeOS API v1, derived from its core. Only additive changes are made within v1 (ADR 21).",
        "$defs": defs,
    })
}

/// What `new` breaks of `old`: one line per change an older reader or
/// writer would not survive. Empty when `new` only adds.
///
/// Breaking: a definition, a property, an `enum` value or a variant
/// (`oneOf`, `anyOf`) removed; a `type`, `const` or `$ref` changed; a
/// property that became required or stopped being required. Not
/// breaking: anything added that is optional, and every description.
#[must_use]
pub fn breaking_changes(old: &Value, new: &Value) -> Vec<String> {
    let empty = Map::new();
    let defs = |schema: &Value| -> Map<String, Value> {
        schema
            .get("$defs")
            .and_then(Value::as_object)
            .unwrap_or(&empty)
            .clone()
    };
    let (old_defs, new_defs) = (defs(old), defs(new));
    let mut out = Vec::new();
    for (name, old_def) in &old_defs {
        let path = format!("$defs/{name}");
        match new_defs.get(name) {
            None => out.push(format!("{path}: removed")),
            Some(new_def) => compare(&path, old_def, new_def, &mut out),
        }
    }
    out
}

fn compare(path: &str, old: &Value, new: &Value, out: &mut Vec<String>) {
    if old == new {
        return;
    }
    let (Some(o), Some(n)) = (old.as_object(), new.as_object()) else {
        out.push(format!("{path}: changed from {old} to {new}"));
        return;
    };
    for key in ["$ref", "const"] {
        if o.get(key) != n.get(key) {
            out.push(format!(
                "{path}: {key} changed from {} to {}",
                shown(o.get(key)),
                shown(n.get(key))
            ));
        }
    }
    if types(o.get("type")) != types(n.get("type")) {
        out.push(format!(
            "{path}: type changed from {} to {}",
            shown(o.get("type")),
            shown(n.get("type"))
        ));
    }
    if let Some(values) = o.get("enum").and_then(Value::as_array) {
        let kept = n.get("enum").and_then(Value::as_array);
        for value in values {
            if !kept.is_some_and(|kept| kept.contains(value)) {
                out.push(format!("{path}: enum value {value} removed"));
            }
        }
    }
    if let Some(properties) = o.get("properties").and_then(Value::as_object) {
        let kept = n.get("properties").and_then(Value::as_object);
        for (name, schema) in properties {
            let here = format!("{path}/properties/{name}");
            match kept.and_then(|kept| kept.get(name)) {
                None => out.push(format!("{here}: removed")),
                Some(new_schema) => compare(&here, schema, new_schema, out),
            }
        }
    }
    let (was, is) = (names(o.get("required")), names(n.get("required")));
    for name in is.iter().filter(|name| !was.contains(name)) {
        out.push(format!("{path}: property `{name}` became required"));
    }
    for name in was.iter().filter(|name| !is.contains(name)) {
        out.push(format!("{path}: property `{name}` is no longer required"));
    }
    for key in ["items", "additionalProperties"] {
        if let Some(schema) = o.get(key) {
            match n.get(key) {
                None => out.push(format!("{path}/{key}: removed")),
                Some(new_schema) => compare(&format!("{path}/{key}"), schema, new_schema, out),
            }
        }
    }
    for key in ["oneOf", "anyOf", "allOf"] {
        if let Some(variants) = o.get(key).and_then(Value::as_array) {
            let candidates = n
                .get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for (index, variant) in variants.iter().enumerate() {
                compare_variant(&format!("{path}/{key}/{index}"), variant, &candidates, out);
            }
        }
    }
}

/// A variant is kept when some variant of `candidates` accepts what it
/// accepted. When none does, the one with the same tag says what changed.
fn compare_variant(path: &str, variant: &Value, candidates: &[Value], out: &mut Vec<String>) {
    let mut same_tag = None;
    for candidate in candidates {
        let mut found = Vec::new();
        compare(path, variant, candidate, &mut found);
        if found.is_empty() {
            return;
        }
        if tag(variant).is_some() && tag(variant) == tag(candidate) {
            same_tag = Some(found);
        }
    }
    match same_tag {
        Some(found) => out.extend(found),
        None => out.push(format!(
            "{path}: variant {} removed",
            tag(variant).map_or_else(|| variant.to_string(), |tag| tag.to_string())
        )),
    }
}

/// What tells a variant apart: a `const` of its own or of one of its
/// properties (the `type` of a block, the `kind` of an event).
fn tag(variant: &Value) -> Option<&Value> {
    variant.get("const").or_else(|| {
        variant
            .get("properties")?
            .as_object()?
            .values()
            .find_map(|property| property.get("const"))
    })
}

fn types(value: Option<&Value>) -> Vec<String> {
    let mut all: Vec<String> = match value {
        Some(Value::Array(items)) => items.iter().map(ToString::to_string).collect(),
        Some(other) => vec![other.to_string()],
        None => Vec::new(),
    };
    all.sort();
    all
}

fn names(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn shown(value: Option<&Value>) -> String {
    value.map_or_else(|| "nothing".to_string(), ToString::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_def(def: Value) -> Value {
        json!({ "$defs": { "Thing": def } })
    }

    fn object(properties: Value, required: &[&str]) -> Value {
        json!({ "type": "object", "properties": properties, "required": required })
    }

    #[test]
    fn an_added_optional_property_is_not_breaking() {
        let old = with_def(object(json!({ "a": { "type": "string" } }), &["a"]));
        let new = with_def(object(
            json!({ "a": { "type": "string" }, "b": { "type": ["string", "null"] } }),
            &["a"],
        ));
        assert!(breaking_changes(&old, &new).is_empty());
    }

    #[test]
    fn a_removed_property_is_breaking() {
        let old = with_def(object(
            json!({ "a": { "type": "string" }, "b": { "type": "string" } }),
            &[],
        ));
        let new = with_def(object(json!({ "a": { "type": "string" } }), &[]));
        assert_eq!(
            breaking_changes(&old, &new),
            ["$defs/Thing/properties/b: removed"]
        );
    }

    #[test]
    fn a_new_required_property_is_breaking() {
        let old = with_def(object(json!({ "a": { "type": "string" } }), &["a"]));
        let new = with_def(object(
            json!({ "a": { "type": "string" }, "b": { "type": "string" } }),
            &["a", "b"],
        ));
        assert_eq!(
            breaking_changes(&old, &new),
            ["$defs/Thing: property `b` became required"]
        );
    }

    #[test]
    fn a_changed_type_is_breaking() {
        let old = with_def(object(json!({ "a": { "type": "string" } }), &[]));
        let new = with_def(object(json!({ "a": { "type": "integer" } }), &[]));
        assert_eq!(breaking_changes(&old, &new).len(), 1);
    }

    #[test]
    fn a_removed_definition_or_enum_value_is_breaking() {
        let old = json!({ "$defs": {
            "Gone": { "type": "string" },
            "Tone": { "type": "string", "enum": ["good", "bad"] }
        }});
        let new = json!({ "$defs": { "Tone": { "type": "string", "enum": ["good"] } } });
        assert_eq!(
            breaking_changes(&old, &new),
            [
                "$defs/Gone: removed",
                "$defs/Tone: enum value \"bad\" removed"
            ]
        );
    }

    #[test]
    fn variants_may_be_added_and_not_removed() {
        let variant = |tag: &str| {
            object(
                json!({ "type": { "type": "string", "const": tag } }),
                &["type"],
            )
        };
        let old = with_def(json!({ "oneOf": [variant("hero"), variant("table")] }));
        let more =
            with_def(json!({ "oneOf": [variant("hero"), variant("table"), variant("map")] }));
        assert!(breaking_changes(&old, &more).is_empty());
        let fewer = with_def(json!({ "oneOf": [variant("hero")] }));
        assert_eq!(
            breaking_changes(&old, &fewer),
            ["$defs/Thing/oneOf/1: variant \"table\" removed"]
        );
    }

    #[test]
    fn a_change_inside_a_variant_is_reported_at_its_tag() {
        let old = with_def(json!({ "oneOf": [object(
            json!({ "type": { "const": "hero" }, "headline": { "type": "string" } }),
            &["type", "headline"],
        )] }));
        let new = with_def(json!({ "oneOf": [object(
            json!({ "type": { "const": "hero" } }),
            &["type"],
        )] }));
        let found = breaking_changes(&old, &new);
        assert!(
            found.iter().any(|line| line.ends_with("headline: removed")),
            "{found:?}"
        );
    }

    #[test]
    fn descriptions_may_change() {
        let old = with_def(json!({ "type": "string", "description": "old words" }));
        let new = with_def(json!({ "type": "string", "description": "new words" }));
        assert!(breaking_changes(&old, &new).is_empty());
    }

    #[test]
    fn the_schema_holds_the_public_types() {
        let schema = schema();
        for name in [
            "Screen",
            "Block",
            "Cell",
            "Event",
            "EventPage",
            "Notification",
            "SectionDeclaration",
            "ErrorEnvelope",
            "ApiVersion",
        ] {
            assert!(schema["$defs"][name].is_object(), "{name} is not in $defs");
        }
    }

    #[test]
    fn an_older_server_reads_as_api_1_without_features() {
        let old: ApiVersion =
            serde_json::from_value(json!({ "name": "paapeos", "version": "0.9.0" })).unwrap();
        assert_eq!(old.api, 1);
        assert!(old.features.is_empty());
        assert!(ApiVersion::current("0.10.0").has(feature::SCHEMA));
        let mut sorted = FEATURES;
        sorted.sort_unstable();
        assert_eq!(sorted, FEATURES);
    }
}
