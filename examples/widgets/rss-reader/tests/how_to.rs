//! Every snippet the native widget guide marks as compiled
//! (`<!-- compiled: <file> -->` before its fence) is in that file, word for
//! word but for indentation, in the English guide and its translation. The
//! files are compiled and tested by this crate, so a snippet that would no
//! longer compile fails here instead of in a reader's hands.

use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// The lines of `text`, without their indentation.
fn lines(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).collect()
}

/// `(file, snippet)` for every marked snippet of a guide.
fn marked(guide: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut lines = guide.lines();
    while let Some(line) = lines.next() {
        let Some(file) = line
            .strip_prefix("<!-- compiled: ")
            .and_then(|rest| rest.strip_suffix(" -->"))
        else {
            continue;
        };
        let fence = lines.next().expect("a fence after the mark");
        assert!(
            fence.starts_with("```"),
            "{file}: the mark is not before a fence"
        );
        let body: Vec<&str> = lines
            .by_ref()
            .take_while(|line| !line.starts_with("```"))
            .collect();
        found.push((file.to_string(), body.join("\n")));
    }
    found
}

#[test]
fn every_compiled_snippet_of_the_guide_is_in_the_code() {
    for guide in [
        "docs/how-to/build-a-native-widget.md",
        "docs/how-to/build-a-native-widget.pt-BR.md",
    ] {
        let text = std::fs::read_to_string(root().join(guide)).unwrap();
        let snippets = marked(&text);
        assert_eq!(
            snippets.len(),
            5,
            "{guide}: the marks of steps 2, 4, 5 and 6"
        );
        for (file, snippet) in snippets {
            let code = std::fs::read_to_string(root().join(&file))
                .unwrap_or_else(|error| panic!("{guide}: {file}: {error}"));
            let (code, snippet) = (lines(&code), lines(&snippet));
            assert!(
                code.windows(snippet.len())
                    .any(|window| window == snippet.as_slice()),
                "{guide}: a snippet marked as compiled is not in {file}:\n{}",
                snippet.join("\n")
            );
        }
    }
}

#[test]
fn the_adapter_is_the_whole_snippet_of_step_five() {
    let text =
        std::fs::read_to_string(root().join("docs/how-to/build-a-native-widget.md")).unwrap();
    let (_, adapter) = marked(&text)
        .into_iter()
        .find(|(file, _)| file.ends_with("rss_reader.rs"))
        .unwrap();
    let code = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/rss_reader.rs"),
    )
    .unwrap();
    // A checkout on Windows may end the lines with `\r\n`; the guide's
    // snippet is compared line by line, whatever ends them.
    assert_eq!(
        code.replace("\r\n", "\n").trim_end(),
        adapter.replace("\r\n", "\n").trim_end()
    );
}
