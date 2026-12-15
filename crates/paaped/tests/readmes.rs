//! The three top-level READMEs (English, Portuguese, Spanish) keep the same
//! sections, so a translation cannot silently fall behind.

const EN: &str = include_str!("../../../README.md");
const PT: &str = include_str!("../../../README.pt-BR.md");
const ES: &str = include_str!("../../../README.es.md");

/// How many second-level headings, code blocks and table rows a README has.
fn shape(text: &str) -> (usize, usize, usize) {
    let headings = text.lines().filter(|line| line.starts_with("## ")).count();
    let fences = text.lines().filter(|line| line.starts_with("```")).count();
    let rows = text.lines().filter(|line| line.starts_with('|')).count();
    (headings, fences, rows)
}

#[test]
fn the_translations_have_the_same_sections_as_the_english_readme() {
    let english = shape(EN);
    assert_eq!(shape(PT), english, "README.pt-BR.md differs from README.md");
    assert_eq!(shape(ES), english, "README.es.md differs from README.md");
}

#[test]
fn every_readme_links_to_the_other_two() {
    assert!(EN.contains("(README.pt-BR.md)") && EN.contains("(README.es.md)"));
    assert!(PT.contains("(README.md)") && PT.contains("(README.es.md)"));
    assert!(ES.contains("(README.md)") && ES.contains("(README.pt-BR.md)"));
}
