//! `paapeos app index` (ADR 59): an app's own index, written where the app
//! lives, so that nobody writes `index.json` by hand with sizes and sums.
//!
//! [`write()`] is pure: the caller reads the manifest and the previous index,
//! and writes what it gives back. The format and its rules are those of
//! [`paapeos_core::updates::index`].

use paapeos_core::apps::{Manifest, Translations, Version};
use paapeos_core::updates::index::{
    is_index_address, Entry, EntryKind, Index, IndexFile, ServerRange, BY_HAND, FORMAT, PROJECT,
};
use sha2::{Digest, Sha256};

/// What the index of an app is written from.
#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    /// The text of the app's manifest.
    pub manifest: &'a str,
    /// The index's id.
    pub id: &'a str,
    /// The index's name in English.
    pub name: &'a str,
    /// The address the files will be served from.
    pub base: &'a str,
    /// The index published before, if any.
    pub previous: Option<&'a Index>,
}

/// What to publish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    /// The index.
    pub index: Index,
    /// The index as `index.json` holds it.
    pub json: String,
    /// The app's id.
    pub app: String,
    /// The app's version.
    pub version: Version,
    /// The name of the manifest file to publish beside the index.
    pub file: String,
    /// What that file holds: the manifest, with lines ended by `\n` so that
    /// its sum is the same from a checkout on any system.
    pub text: String,
}

/// The next index: the previous one with this app's entry added or replaced.
///
/// The server range is what `app.paapeos` says; without it, from the version
/// of this command on.
///
/// # Errors
///
/// A sentence when the id is the project's or that of apps installed by
/// hand, the base address is one a server refuses, the manifest is not
/// valid, the previous index has another id, the version is not newer while
/// the manifest changed, or the result is not an index a server reads.
pub fn write(inputs: &Inputs<'_>) -> Result<Written, String> {
    let id = inputs.id;
    if id == PROJECT || id == BY_HAND {
        return Err(format!(
            "the id {id:?} is paapeOS's own: give your index another one"
        ));
    }
    let base = inputs.base.trim_end_matches('/');
    if !is_index_address(inputs.base) || base.contains(['?', '#']) {
        return Err(format!(
            "a server would refuse files at {:?}: --base must be an https address (http only to this computer), without credentials, query or fragment",
            inputs.base
        ));
    }
    if let Some(previous) = inputs.previous.filter(|previous| previous.id != id) {
        return Err(format!(
            "the previous index is {:?}, not {id:?}: an index keeps its id",
            previous.id
        ));
    }

    let text = inputs.manifest.replace("\r\n", "\n");
    let manifest = Manifest::from_toml(&text).map_err(|error| error.to_string())?;
    let app = manifest.app;
    let key = app.id.to_string();
    let (min, before) = match &app.paapeos {
        None => {
            let own = env!("CARGO_PKG_VERSION");
            (own.parse().map_err(|error| format!("{own}: {error}"))?, None)
        }
        Some(requirement) => requirement.range().ok_or_else(|| {
            format!(
                "app.paapeos \"{requirement}\" must be \">=a\" or \">=a, <b\": an index cannot say any other"
            )
        })?,
    };
    let file = format!("app-{key}-{}.toml", app.version);
    let listed = IndexFile {
        platform: "any".to_string(),
        url: format!("{base}/{file}"),
        size: text.len() as u64,
        sha256: Sha256::digest(text.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    };
    let old = inputs.previous.and_then(|index| index.entry(&key));
    if let Some(old) = old {
        let same = old
            .file("any")
            .is_some_and(|old| old.sha256 == listed.sha256);
        if app.version < old.version || (app.version == old.version && !same) {
            return Err(format!(
                "{key} {} is in the previous index and this is {}: raise app.version",
                old.version, app.version
            ));
        }
    }
    let entry = Entry {
        key: key.clone(),
        kind: EntryKind::App,
        name: app.name,
        names: given(app.names),
        description: app.summary.unwrap_or_default(),
        descriptions: given(app.summaries),
        version: app.version.clone(),
        server: ServerRange { min, before },
        page: None,
        files: vec![listed],
    };

    let mut entries = inputs
        .previous
        .map(|index| index.entries.clone())
        .unwrap_or_default();
    match entries.iter_mut().find(|old| old.key == key) {
        Some(old) => *old = entry,
        None => entries.push(entry),
    }
    let index = Index {
        format: FORMAT,
        id: id.to_string(),
        name: inputs.name.to_string(),
        // Translations of another name would be of the wrong one.
        names: inputs
            .previous
            .filter(|previous| previous.name == inputs.name)
            .map(|previous| previous.names.clone())
            .unwrap_or_default(),
        release: None,
        entries,
    };
    let mut json = serde_json::to_string_pretty(&index).map_err(|error| error.to_string())?;
    json.push('\n');
    // Read back as a server reads it, the size of the file included.
    Index::from_json(json.as_bytes()).map_err(|error| error.to_string())?;
    if let Some(previous) = inputs.previous {
        previous
            .successor(&index)
            .map_err(|error| error.to_string())?;
    }
    Ok(Written {
        index,
        json,
        app: key,
        version: app.version,
        file,
        text,
    })
}

/// The translations that say something: an empty one is left out.
fn given(translations: Translations) -> Translations {
    let said = |text: Option<String>| text.filter(|text| !text.trim().is_empty());
    Translations {
        es: said(translations.es),
        pt: said(translations.pt),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(version: &str, name: &str) -> String {
        format!(
            "manifest_version = 1\n\n[app]\nid = \"notes\"\nversion = \"{version}\"\nname = \"{name}\"\nnames = {{ es = \"Notas\" }}\nsection = \"apps\"\nicon = \"apps\"\nlevels = [\"shortcut\"]\npaapeos = \">=0.10.0, <2.0.0\"\n\n[entry]\nkind = \"link\"\nurl = \"https://notes.example.org\"\n"
        )
    }

    fn index(manifest: &str, previous: Option<&Index>) -> Result<Written, String> {
        write(&Inputs {
            manifest,
            id: "home",
            name: "Home apps",
            base: "https://downloads.example.org/notes/",
            previous,
        })
    }

    #[test]
    fn the_first_index_of_an_app_lists_the_bytes_published() {
        let text = manifest("1.0.0", "Notes");
        let written = index(&text.replace('\n', "\r\n"), None).unwrap();
        assert_eq!(written.text, text);
        assert_eq!(written.file, "app-notes-1.0.0.toml");
        let entry = written.index.entry("notes").unwrap();
        assert_eq!(entry.kind, EntryKind::App);
        assert_eq!(entry.names.es.as_deref(), Some("Notas"));
        assert_eq!(entry.server.min.to_string(), "0.10.0");
        assert_eq!(entry.server.before.as_ref().unwrap().to_string(), "2.0.0");
        let file = entry.file("any").unwrap();
        assert_eq!(
            file.url,
            "https://downloads.example.org/notes/app-notes-1.0.0.toml"
        );
        assert_eq!(file.size, text.len() as u64);
        assert_eq!(Index::from_json(written.json.as_bytes()), Ok(written.index));
    }

    #[test]
    fn without_a_requirement_the_app_needs_the_version_of_this_command() {
        let text = manifest("1.0.0", "Notes").replace("paapeos = \">=0.10.0, <2.0.0\"\n", "");
        let written = index(&text, None).unwrap();
        let entry = written.index.entry("notes").unwrap();
        assert_eq!(entry.server.min.to_string(), env!("CARGO_PKG_VERSION"));
        assert_eq!(entry.server.before, None);
    }

    #[test]
    fn a_newer_version_replaces_the_entry_and_keeps_the_others() {
        let mut first = index(&manifest("1.0.0", "Notes"), None).unwrap().index;
        let mut other = first.entries[0].clone();
        other.key = "other".to_string();
        first.entries.push(other.clone());

        let next = index(&manifest("1.1.0", "Notes"), Some(&first)).unwrap();
        assert_eq!(
            next.index.entry("notes").unwrap().version.to_string(),
            "1.1.0"
        );
        assert_eq!(next.index.entry("other"), Some(&other));
        assert_eq!(next.index.entries.len(), 2);
        // The same manifest again is the same index.
        let again = index(&manifest("1.1.0", "Notes"), Some(&next.index)).unwrap();
        assert_eq!(again.json, next.json);
    }

    #[test]
    fn what_a_server_would_refuse_is_refused_with_a_sentence() {
        let first = index(&manifest("1.0.0", "Notes"), None).unwrap().index;
        let changed = index(&manifest("1.0.0", "Other"), Some(&first)).unwrap_err();
        assert!(changed.contains("raise app.version"), "{changed}");
        let lower = index(&manifest("0.9.0", "Notes"), Some(&first)).unwrap_err();
        assert!(lower.contains("raise app.version"), "{lower}");

        let text = manifest("1.0.0", "Notes");
        let base = Inputs {
            manifest: &text,
            id: "home",
            name: "Home apps",
            base: "https://downloads.example.org",
            previous: None,
        };
        for id in [PROJECT, BY_HAND] {
            let refused = write(&Inputs { id, ..base }).unwrap_err();
            assert!(refused.contains(id), "{refused}");
        }
        let plain = write(&Inputs {
            base: "http://downloads.example.org",
            ..base
        })
        .unwrap_err();
        assert!(plain.contains("https"), "{plain}");
        let other = write(&Inputs {
            id: "work",
            previous: Some(&first),
            ..base
        })
        .unwrap_err();
        assert!(other.contains("keeps its id"), "{other}");
    }
}
