//! AC-WRITER-5: Define and Thesaurus answer from the production WordNet 3.1 set.

use hearth_lexicon::{Lexicon, PRODUCTION_JSON, PRODUCTION_LICENSE};

const FIXTURE: &str = include_str!("fixtures/ac_writer_5_words.txt");

fn words() -> Vec<&'static str> {
    FIXTURE
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

#[test]
fn ac_writer_5_fixture_words_have_definitions_and_synonyms() {
    let lex = Lexicon::production().expect("the embedded dataset parses");
    let words = words();
    assert_eq!(words.len(), 20, "the fixture names 20 words");
    for word in words {
        let entry = lex
            .lookup(word)
            .unwrap_or_else(|| panic!("{word} is in the production set"));
        assert_eq!(entry.word, word);
        assert!(entry.pos.is_some(), "{word} has a part of speech");
        assert!(!entry.definitions.is_empty(), "{word} has definitions");
        assert!(!entry.synonyms.is_empty(), "{word} has synonyms");
        assert!(
            entry.definitions.iter().all(|d| d.ends_with('.')),
            "{word}: definitions are sentences"
        );
    }
}

#[test]
fn ac_writer_5_answers_come_from_wordnet_not_the_sample() {
    let production = Lexicon::production().unwrap();
    let sample = Lexicon::sample();
    assert!(production.len() > 80_000, "got {}", production.len());
    assert!(production.len() > sample.len() * 1000);
    // WordNet's first sense of "calm", which the CC0 sample does not contain.
    let calm = production.lookup("calm").unwrap();
    assert!(calm.definitions[0].contains("self-possession"), "{calm:?}");
    assert!(!sample.lookup("calm").unwrap().definitions[0].contains("self-possession"));
    // A word only the production set knows, and the stemming rules still apply.
    assert!(sample.lookup("ephemeral").is_none());
    assert!(production.lookup("ephemeral").is_some());
    assert_eq!(production.lookup("travelling").unwrap().word, "travelling");
    assert_eq!(production.lookup("honestly").unwrap().word, "honestly");
    assert_eq!(production.lookup("brightest").unwrap().word, "bright");
}

#[test]
fn ac_writer_5_dataset_states_its_licence() {
    assert!(PRODUCTION_JSON.contains("\"source\": \"wordnet-3.1\""));
    assert!(PRODUCTION_JSON.contains("WordNet 3.1 Copyright 2011 by Princeton University"));
    assert!(PRODUCTION_LICENSE.starts_with("WordNet Release 3.1"));
    assert!(PRODUCTION_LICENSE.contains("WordNet 3.1 Copyright 2011 by Princeton University"));
    assert!(PRODUCTION_LICENSE.contains("PROVIDED \"AS IS\""));
}
