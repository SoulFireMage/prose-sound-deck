use super::*;

const CONLLU: &str = "\
# text = I don't like well-known songs.
1\tI\tI\tPRON\t_\t_\t_\t_\t_\t_
2\tdo\tdo\tAUX\t_\t_\t_\t_\t_\tSpaceAfter=No
3\tn't\tnot\tPART\t_\t_\t_\t_\t_\t_
4\tlike\tlike\tVERB\t_\t_\t_\t_\t_\t_
5\twell\twell\tADV\t_\t_\t_\t_\t_\tSpaceAfter=No
6\t-\t-\tPUNCT\t_\t_\t_\t_\t_\tSpaceAfter=No
7\tknown\tknow\tADJ\t_\t_\t_\t_\t_\t_
8\tsongs\tsong\tNOUN\t_\t_\t_\t_\t_\tSpaceAfter=No
9\t.\t.\tPUNCT\t_\t_\t_\t_\t_\t_

# text = The dog's bowl was 3.5 inches wide, she said.
1\tThe\tthe\tDET\t_\t_\t_\t_\t_\t_
2\tdog\tdog\tNOUN\t_\t_\t_\t_\t_\tSpaceAfter=No
3\t's\t's\tPART\t_\t_\t_\t_\t_\t_
4\tbowl\tbowl\tNOUN\t_\t_\t_\t_\t_\t_
5\twas\tbe\tAUX\t_\t_\t_\t_\t_\t_
6\t3.5\t3.5\tNUM\t_\t_\t_\t_\t_\t_
7\tinches\tinch\tNOUN\t_\t_\t_\t_\t_\t_
8\twide\twide\tADJ\t_\t_\t_\t_\t_\tSpaceAfter=No
9\t,\t,\tPUNCT\t_\t_\t_\t_\t_\t_
10\tshe\tshe\tPRON\t_\t_\t_\t_\t_\t_
11\tsaid\tsay\tVERB\t_\t_\t_\t_\t_\tSpaceAfter=No
12\t.\t.\tPUNCT\t_\t_\t_\t_\t_\t_
";

fn tags(e: &Example) -> Vec<&'static str> {
    e.tags.iter().map(|&t| TAGS[t as usize]).collect()
}

#[test]
fn conllu_becomes_engine_words() {
    let ex = examples_from_conllu(CONLLU);
    assert_eq!(ex.len(), 2);
    let words: Vec<&str> = ex[0].tokens.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(words, ["I", "don't", "like", "well-known", "songs"]);
    assert_eq!(tags(&ex[0]), ["PRON", "AUX", "VERB", "ADJ", "NOUN"]);
    assert!(ex[0].tokens[0].initial && !ex[0].tokens[1].initial);
    assert_eq!(ex[0].tokens[4].punct_after, '.');
    let words: Vec<&str> = ex[1].tokens.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(words, ["The", "dog's", "bowl", "was", "3.5", "inches", "wide", "she", "said"]);
    assert_eq!(tags(&ex[1]), ["DET", "NOUN", "NOUN", "AUX", "NUM", "NOUN", "ADJ", "PRON", "VERB"]);
    assert_eq!(ex[1].tokens[6].punct_after, ',');
}

#[test]
fn training_is_deterministic_and_the_model_round_trips() {
    let ex = examples_from_conllu(CONLLU);
    let a = train(&ex, 5, |_, _| {});
    let b = train(&ex, 5, |_, _| {});
    assert_eq!(a.to_bytes(), b.to_bytes());
    let back = Tagger::from_bytes(&a.to_bytes()).unwrap();
    assert_eq!(back.to_bytes(), a.to_bytes());
    // It learns its own training data.
    let (acc, _) = evaluate(&back, &ex);
    assert!(acc > 0.9, "{acc}");
}

#[test]
fn the_model_carries_its_training_note_and_reads_old_files() {
    let ex = examples_from_conllu(CONLLU);
    let a = train(&ex, 2, |_, _| {}).with_source("UD English-EWT + UD English-GUM (non-commercial)");
    let back = Tagger::from_bytes(&a.to_bytes()).unwrap();
    assert_eq!(back.source(), "UD English-EWT + UD English-GUM (non-commercial)");
    assert!(back.has_note());
    // A version 1 file is the same body behind the old magic, with no note: its data is unknown.
    let v2 = train(&ex, 2, |_, _| {}).with_source("").to_bytes();
    let mut v1 = b"DECKPOS1".to_vec();
    v1.extend_from_slice(&v2[10..]); // drop the new magic and the empty note's length
    let old = Tagger::from_bytes(&v1).unwrap();
    assert!(!old.has_note() && old.source().contains("unknown"));
    assert_eq!(old.len(), back.len());
    // An over-long note is cut at a character boundary and still reads back.
    let long = "a".repeat(65_534) + "é and more";
    let cut = Tagger::from_bytes(&train(&ex, 1, |_, _| {}).with_source(&long).to_bytes()).unwrap();
    assert_eq!(cut.source(), "a".repeat(65_534));
    // A note that runs past the end of the file is damage.
    let mut cut = b"DECKPOS2".to_vec();
    cut.extend_from_slice(&40u16.to_le_bytes());
    cut.extend_from_slice(b"short");
    assert!(Tagger::from_bytes(&cut).is_err());
}

#[test]
fn damaged_models_are_rejected() {
    let ex = examples_from_conllu(CONLLU);
    let bytes = train(&ex, 2, |_, _| {}).to_bytes();
    assert!(Tagger::from_bytes(&bytes[..bytes.len() - 1]).is_err());
    assert!(Tagger::from_bytes(b"NOTAMODEL").is_err());
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(Tagger::from_bytes(&extra).is_err());
}

#[test]
fn document_words_get_punctuation_context() {
    let src = "\"Wait,\" she said. He ran — fast.";
    let doc = crate::text::parse(src, crate::text::QuoteStyle::Auto);
    let sents = tokens_for(&doc, src);
    let flat: Vec<(String, char)> = sents.iter().flatten().map(|t| (t.text.clone(), t.punct_after)).collect();
    assert_eq!(flat[0], ("Wait".into(), ','));
    assert_eq!(flat[2], ("said".into(), '.'));
    assert_eq!(flat[4], ("ran".into(), '-'));
}

#[test]
fn contractions_have_fixed_tags() {
    assert_eq!(fixed("didn't"), Some(AUX));
    assert_eq!(fixed("won't"), Some(AUX));
    assert_eq!(fixed("i'd"), Some(PRON));
    assert_eq!(fixed("that's"), Some(PRON));
    assert_eq!(fixed("let's"), Some(VERB));
    assert_eq!(fixed("dog's"), None);
    assert_eq!(fixed("o'clock"), None);
}

#[test]
fn multiword_ranges_keep_their_surface_form() {
    let src = "1-2\tdon't\t_\t_\t_\t_\t_\t_\t_\t_\n1\tdo\tdo\tAUX\t_\t_\t_\t_\t_\t_\n2\tn't\tnot\tPART\t_\t_\t_\t_\t_\t_\n3\tgo\tgo\tVERB\t_\t_\t_\t_\t_\tSpaceAfter=No\n4\t.\t.\tPUNCT\t_\t_\t_\t_\t_\t_\n";
    let ex = examples_from_conllu(src);
    let words: Vec<&str> = ex[0].tokens.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(words, ["don't", "go"]);
    assert_eq!(tags(&ex[0]), ["AUX", "VERB"]);
}

#[test]
fn hostile_counts_are_refused_without_allocating() {
    let mut b = b"DECKPOS1".to_vec();
    b.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(Tagger::from_bytes(&b).is_err());
    let mut b = b"DECKPOS1".to_vec();
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(Tagger::from_bytes(&b).is_err());
}

#[test]
fn punctuation_context_stops_at_the_sentence_end() {
    let src = "He stopped\n\n# Chapter Two\n\nThe dog ran.";
    let doc = crate::text::parse(src, crate::text::QuoteStyle::Auto);
    let flat: Vec<(String, char)> = tokens_for(&doc, src).into_iter().flatten().map(|t| (t.text, t.punct_after)).collect();
    assert_eq!(flat[1], ("stopped".into(), ' '));
}
