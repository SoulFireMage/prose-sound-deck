//! Golden tests for the preprocessor: segmentation, quotes, streams, markup and spans.

use super::*;

fn sents(src: &str, style: QuoteStyle) -> Vec<String> {
    let d = parse(src, style);
    (0..d.sentences.len()).map(|i| d.sentence_text(src, i).to_string()).collect()
}

fn auto(src: &str) -> Vec<String> {
    sents(src, QuoteStyle::Auto)
}

fn dialogue_words(src: &str, style: QuoteStyle) -> Vec<String> {
    parse(src, style).words.iter().filter(|w| w.dialogue).map(|w| w.text.clone()).collect()
}

/// (input, expected sentences) under auto quote style.
const SEGMENTATION: &[(&str, &[&str])] = &[
    ("He ran. She followed.", &["He ran.", "She followed."]),
    ("Yes. No. Maybe.", &["Yes.", "No.", "Maybe."]),
    ("Room No. 5 was empty. Good.", &["Room No. 5 was empty.", "Good."]),
    ("What? No!", &["What?", "No!"]),
    ("The end?! Surely not.", &["The end?!", "Surely not."]),
    ("\"Really?\" he asked.", &["\"Really?\" he asked."]),
    ("\"Really?\" Mara asked.", &["\"Really?\" Mara asked."]),
    ("\"Run!\" I shouted.", &["\"Run!\" I shouted."]),
    ("\"Who's there?\" a voice called.", &["\"Who's there?\" a voice called."]),
    ("\"Leave.\" She sighed.", &["\"Leave.\"", "She sighed."]),
    ("\"Run!\" Then silence.", &["\"Run!\"", "Then silence."]),
    ("\"Stop!\" \"No.\"", &["\"Stop!\"", "\"No.\""]),
    ("\"No, no, no.\" He shook his head.", &["\"No, no, no.\"", "He shook his head."]),
    ("\"Fine,\" she sighed. \"Have it your way.\"", &["\"Fine,\" she sighed.", "\"Have it your way.\""]),
    (
        "\"Wait,\" Kaelen said, grabbing her arm. \"Did you hear that?\"",
        &["\"Wait,\" Kaelen said, grabbing her arm.", "\"Did you hear that?\""],
    ),
    ("She said, \"Go now.\" Then she left.", &["She said, \"Go now.\"", "Then she left."]),
    ("“Curly quotes?” she asked. “Yes.”", &["“Curly quotes?” she asked.", "“Yes.”"]),
    ("\"I—\" He stopped.", &["\"I—\"", "He stopped."]),
    ("\"I—\" she began.", &["\"I—\" she began."]),
    ("\"I--\" He stopped.", &["\"I--\"", "He stopped."]),
    ("Mr. Vey waited. He was late.", &["Mr. Vey waited.", "He was late."]),
    ("Mrs. Danvers smiled. The house was quiet.", &["Mrs. Danvers smiled.", "The house was quiet."]),
    ("I saw Capt. Rhys. He waved.", &["I saw Capt. Rhys.", "He waved."]),
    ("J. R. R. Tolkien wrote it.", &["J. R. R. Tolkien wrote it."]),
    ("The U.S. Navy arrived.", &["The U.S. Navy arrived."]),
    ("At 3 a.m. the bells rang.", &["At 3 a.m. the bells rang."]),
    ("Dr. Smith met him at 5 p.m. on Tuesday.", &["Dr. Smith met him at 5 p.m. on Tuesday."]),
    ("The year was 1999. It rained.", &["The year was 1999.", "It rained."]),
    ("It cost 5.50 crowns. Cheap.", &["It cost 5.50 crowns.", "Cheap."]),
    ("Wait... what was that?", &["Wait... what was that?"]),
    ("It was gone... Then it came back.", &["It was gone...", "Then it came back."]),
    ("It was gone… Then it came back.", &["It was gone…", "Then it came back."]),
    ("Well... I suppose so.", &["Well... I suppose so."]),
    ("He paused (it was late). Then he spoke.", &["He paused (it was late).", "Then he spoke."]),
    ("He paused. (It was late.) Then he spoke.", &["He paused.", "(It was late.)", "Then he spoke."]),
    ("He said it -- quietly -- and left.", &["He said it -- quietly -- and left."]),
    ("She looked up—and froze.", &["She looked up—and froze."]),
    ("Hello?", &["Hello?"]),
    ("She was 5'11\" tall. Nobody argued.", &["She was 5'11\" tall.", "Nobody argued."]),
    ("Rock 'n' roll never dies. Ever.", &["Rock 'n' roll never dies.", "Ever."]),
    ("\"Go to the dogs' bowls,\" she said.", &["\"Go to the dogs' bowls,\" she said."]),
    ("'Don't,' she said. 'Don't start.'", &["'Don't,' she said.", "'Don't start.'"]),
    ("‘Single curly,’ she said. ‘Fine.’", &["‘Single curly,’ she said.", "‘Fine.’"]),
    ("'Really?' Mara asked. 'Now?'", &["'Really?' Mara asked.", "'Now?'"]),
    ("'Leave.' She sighed.", &["'Leave.'", "She sighed."]),
];

#[test]
fn golden_segmentation() {
    let mut failures = Vec::new();
    for (input, expected) in SEGMENTATION {
        let got = auto(input);
        if got.iter().map(String::as_str).collect::<Vec<_>>() != *expected {
            failures.push(format!("input:    {input}\nexpected: {expected:?}\ngot:      {got:?}"));
        }
    }
    assert!(failures.is_empty(), "{} segmentation failures:\n\n{}", failures.len(), failures.join("\n\n"));
}

#[test]
fn paragraphs_always_end_sentences() {
    let s = auto("He ran\n\nShe followed");
    assert_eq!(s, vec!["He ran", "She followed"]);
    // A single newline inside a paragraph is just a space.
    let d = parse("He ran\nand ran.", QuoteStyle::Auto);
    assert_eq!(d.sentences.len(), 1);
    assert_eq!(d.paragraphs.len(), 1);
}

#[test]
fn double_quote_streams() {
    let src = "\"Wait,\" Kaelen said, grabbing her arm. \"Did you hear that?\"";
    assert_eq!(dialogue_words(src, QuoteStyle::Auto), vec!["Wait", "Did", "you", "hear", "that"]);
    let d = parse(src, QuoteStyle::Auto);
    assert_eq!(d.quote_style, QuoteStyle::Double);
    assert_eq!(d.sentences[0].stream(), Stream::Narration); // 1 of 6 words is dialogue
    assert_eq!(d.sentences[1].stream(), Stream::Dialogue);
}

#[test]
fn single_quote_streams_and_apostrophes() {
    let src = "'Don't,' she said. 'Don't start.'";
    assert_eq!(dialogue_words(src, QuoteStyle::Single), vec!["Don't", "Don't", "start"]);
    // Weak closer with no strong closer later: it closes the quote.
    assert_eq!(dialogue_words("'I love you' she said.", QuoteStyle::Single), vec!["I", "love", "you"]);
    // Plural possessive inside single-quote dialogue stays part of the speech.
    let src = "'Go to the dogs' bowls,' she said.";
    assert_eq!(dialogue_words(src, QuoteStyle::Single), vec!["Go", "to", "the", "dogs'", "bowls"]);
    assert_eq!(parse(src, QuoteStyle::Auto).quote_style, QuoteStyle::Single);
}

#[test]
fn auto_style_per_paragraph_fallback() {
    let src = "\"Hello,\" he said.\n\n'Don't,' she said.";
    let d = parse(src, QuoteStyle::Auto);
    assert_eq!(d.quote_style, QuoteStyle::Double);
    let dl: Vec<&str> = d.words.iter().filter(|w| w.dialogue).map(|w| w.text.as_str()).collect();
    assert_eq!(dl, vec!["Hello", "Don't"]);
    // Forced double style does not apply the fallback.
    let d = parse(src, QuoteStyle::Double);
    assert_eq!(d.words.iter().filter(|w| w.dialogue).count(), 1);
}

#[test]
fn words_and_apostrophes() {
    let d = parse("Mara's dogs' 'cause rock 'n' roll, don't we?", QuoteStyle::Double);
    let w: Vec<&str> = d.words.iter().map(|w| w.lower.as_str()).collect();
    assert_eq!(w, vec!["mara's", "dogs'", "'cause", "rock", "'n'", "roll", "don't", "we"]);
    let d = parse("Mara’s blood-slicked half-light", QuoteStyle::Double);
    let w: Vec<&str> = d.words.iter().map(|w| w.lower.as_str()).collect();
    assert_eq!(w, vec!["mara's", "blood-slicked", "half-light"]);
}

#[test]
fn markdown_is_stripped_and_spans_map_back() {
    let src = "# Title\n\n*She* ran **fast** to [the gate](http://example.com).\n";
    let d = parse(src, QuoteStyle::Auto);
    assert_eq!(d.headings_skipped, 1);
    let w: Vec<&str> = d.words.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(w, vec!["She", "ran", "fast", "to", "the", "gate"]);
    for word in &d.words {
        assert_eq!(&src[word.span.0..word.span.1], word.text, "span of {}", word.text);
    }
    // The sentence span covers the original bytes, markup included.
    assert_eq!(d.sentence_text(src, 0), "She* ran **fast** to [the gate](http://example.com).");
}

#[test]
fn spans_are_exact_with_multibyte_text() {
    let src = "“Café?” she asked — naïvely.\r\nYes.";
    let d = parse(src, QuoteStyle::Auto);
    for word in &d.words {
        assert_eq!(&src[word.span.0..word.span.1], word.text);
    }
}

#[test]
fn scenes_and_breaks() {
    let src = "A one.\n\n***\n\nB two.\n\n* * *\n\nC three.\n\n#\n\nD four.";
    let d = parse(src, QuoteStyle::Auto);
    assert_eq!(d.scenes, 4);
    let scenes: Vec<usize> = d.paragraphs.iter().map(|p| p.scene).collect();
    assert_eq!(scenes, vec![0, 1, 2, 3]);
    // A break before any text does not create an empty scene.
    let d = parse("***\n\nA one.", QuoteStyle::Auto);
    assert_eq!(d.scenes, 1);
}

#[test]
fn comments_and_code_are_skipped() {
    let src = "<!-- a note\nover lines -->\nReal text.\n\n```\nlet x = 1;\n```\nMore.";
    let d = parse(src, QuoteStyle::Auto);
    let w: Vec<&str> = d.words.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(w, vec!["Real", "text", "More"]);
}

#[test]
fn setext_heading_is_skipped() {
    let d = parse("Chapter One\n===========\n\nIt began.", QuoteStyle::Auto);
    assert_eq!(d.headings_skipped, 1);
    assert_eq!(d.words.len(), 2);
}

#[test]
fn pauses_counted_per_sentence() {
    let d = parse("Cold, sharp, sudden—then gone; (briefly) it returned... and stayed: there.", QuoteStyle::Auto);
    assert_eq!(d.sentences.len(), 1);
    let p = &d.sentences[0].pauses;
    assert_eq!((p.comma, p.dash, p.semicolon, p.paren, p.ellipsis, p.colon), (2, 1, 1, 1, 1, 1));
}

#[test]
fn review_fixes() {
    // A closing interruption dash is the terminal, not a pause; a mid-sentence dash still counts.
    let d = parse("\"I—\" He stopped. She looked up—and froze.", QuoteStyle::Auto);
    assert_eq!(d.sentences[0].pauses.dash, 0);
    assert_eq!(d.sentences[2].pauses.dash, 1);
    // `---` straight after a prose line is a scene break, not a setext underline.
    let d = parse("She left.\n---\nMorning came.", QuoteStyle::Auto);
    assert_eq!((d.words.len(), d.scenes, d.headings_skipped), (4, 2, 0));
    let d = parse("Chapter One\n---\n\nIt began.", QuoteStyle::Auto);
    assert_eq!((d.words.len(), d.headings_skipped), (2, 1));
    // A UTF-8 BOM does not hide the first heading.
    let src = "\u{feff}# Chapter One\n\nText here.";
    let d = parse(src, QuoteStyle::Auto);
    assert_eq!((d.headings_skipped, d.words.len()), (1, 2));
    assert_eq!(&src[d.words[0].span.0..d.words[0].span.1], "Text");
    // "I." ends a sentence.
    assert_eq!(auto("It was I. Then he left."), vec!["It was I.", "Then he left."]);
    // A trailing scene break does not add a scene.
    assert_eq!(parse("A one.\n\n***\n", QuoteStyle::Auto).scenes, 1);
    // A capital after a colon or bracket counts as initial (not a name candidate).
    let d = parse("One rule: Stay close (Always) now.", QuoteStyle::Auto);
    assert!(d.words.iter().find(|w| w.text == "Stay").unwrap().sentence_initial);
    assert!(d.words.iter().find(|w| w.text == "Always").unwrap().sentence_initial);
    // Single-quote speech opening with an elision.
    assert_eq!(
        dialogue_words("'Cause I said so,' she said.", QuoteStyle::Single),
        vec!["'Cause", "I", "said", "so"]
    );
    // ...but a narration elision with no closing quote stays narration.
    assert!(dialogue_words("'Cause it rained, we stayed.", QuoteStyle::Single).is_empty());
}

#[test]
fn sentence_initial_flags() {
    let d = parse("She said, \"Kaelen is here.\" Mara nodded.", QuoteStyle::Auto);
    let flags: Vec<(&str, bool)> = d.words.iter().map(|w| (w.text.as_str(), w.sentence_initial)).collect();
    assert_eq!(flags[0], ("She", true));
    assert_eq!(flags[2], ("Kaelen", true)); // first word after an opening quote
    assert_eq!(flags[5], ("Mara", true));
}
