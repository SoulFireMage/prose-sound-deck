use super::*;

const DICT: &str = "\
a AH0
an AE1 N
the DH AH0
old OW1 L D
man M AE1 N
hour AW1 ER0
house HH AW1 S
elegant EH1 L AH0 G AH0 N T
answer AE1 N S ER0
reply R IH0 P L AY1
said S EH1 D
";

fn lex() -> Lexicon {
    Lexicon::from_cmudict(DICT).unwrap()
}

fn cfg_only(ids: &[&str]) -> TransformConfig {
    TransformConfig { only: Some(ids.iter().map(|s| s.to_string()).collect()), ..TransformConfig::default() }
}

fn run_with(src: &str, cfg: &TransformConfig) -> String {
    let out = run(src, &lex(), cfg, QuoteStyle::Auto).unwrap();
    // Invariant 4: idempotent.
    let again = run(&out.text, &lex(), cfg, QuoteStyle::Auto).unwrap();
    assert_eq!(again.text, out.text, "not idempotent for {:?}", cfg.only);
    out.text
}

fn only(ids: &[&str], src: &str) -> String {
    run_with(src, &cfg_only(ids))
}

// --- registry and configuration ---------------------------------------------------------------

#[test]
fn defaults_are_the_safe_rules() {
    let on: Vec<&str> = TransformConfig::default().enabled().unwrap().iter().map(|m| m.id).collect();
    assert_eq!(on, vec!["typo.whitespace", "typo.dashes_ellipses", "typo.curly_quotes"]);
}

#[test]
fn config_errors_name_the_problem() {
    let bad = TransformConfig { enable: vec!["typo.nope".into()], ..Default::default() };
    assert!(bad.enabled().unwrap_err().contains("typo.nope"));
    let qs = TransformConfig { enable: vec!["typo.quote_style".into()], ..Default::default() };
    assert!(qs.enabled().unwrap_err().contains("quote_style"));
    let pos = TransformConfig {
        phrase_map: vec![PhraseEntry { find: "fall".into(), replace: "autumn".into(), pos: Some("NOUNISH".into()), ..Default::default() }],
        ..Default::default()
    };
    assert!(pos.enabled().unwrap_err().contains("NOUNISH"));
}

// --- rules that need the POS tagger -----------------------------------------------------------

/// A lexicon with a lookup tagger: these words get these tags, the rest are NOUN.
fn pos_lex() -> Lexicon {
    let mut l = lex();
    let tags: &[(&str, &str)] = &[
        ("very", "ADV"), ("really", "ADV"), ("rather", "ADV"), ("somewhat", "ADV"), ("quite", "ADV"),
        ("old", "ADJ"), ("tired", "ADJ"), ("slowly", "ADV"), ("good", "ADJ"), ("best", "ADJ"), ("much", "ADV"), ("well", "ADV"),
        ("a", "DET"), ("an", "DET"), ("the", "DET"), ("his", "PRON"), ("not", "PART"), ("was", "AUX"), ("is", "AUX"),
        ("he", "PRON"), ("she", "PRON"), ("it", "PRON"), ("they", "PRON"), ("i", "PRON"), ("you", "PRON"),
        ("ran", "VERB"), ("left", "VERB"), ("stayed", "VERB"), ("liked", "VERB"), ("thank", "VERB"), ("walked", "VERB"), ("go", "VERB"),
        ("and", "CCONJ"), ("which", "PRON"), ("because", "SCONJ"), ("running", "VERB"), ("to", "PART"), ("home", "ADV"),
        ("never", "ADV"), ("see", "VERB"), ("would", "AUX"), ("two", "NUM"), ("nothing", "PRON"), ("came", "VERB"),
        ("did", "AUX"), ("run", "VERB"), ("stay", "VERB"), ("waited", "VERB"), ("written", "VERB"), ("3", "NUM"), ("men", "NOUN"),
        ("where", "ADV"), ("lived", "VERB"), ("house", "NOUN"),
        ("walk", "VERB"), ("than", "ADP"), ("or", "CCONJ"), ("all", "DET"), ("day", "NOUN"),
        ("eggs", "NOUN"), ("milk", "NOUN"), ("bread", "NOUN"), ("fall", "NOUN"), ("leaves", "NOUN"), ("in", "ADP"),
    ];
    l.set_tagger(crate::pos::Tagger::from_dict(tags));
    l
}

fn pos_only(ids: &[&str], src: &str) -> String {
    let l = pos_lex();
    let cfg = cfg_only(ids);
    let out = run(src, &l, &cfg, QuoteStyle::Auto).unwrap();
    let again = run(&out.text, &l, &cfg, QuoteStyle::Auto).unwrap();
    assert_eq!(again.text, out.text, "not idempotent");
    out.text
}

#[test]
fn pos_rules_need_the_model() {
    let cfg = cfg_only(&["lex.intensifiers"]);
    let err = run("A very old man.", &lex(), &cfg, QuoteStyle::Auto).unwrap_err();
    assert!(err.contains("POS model"), "{err}");
    let pm = TransformConfig {
        phrase_map: vec![PhraseEntry { find: "fall".into(), replace: "autumn".into(), pos: Some("NOUN".into()), ..Default::default() }],
        ..Default::default()
    };
    assert!(run("The fall.", &lex(), &pm, QuoteStyle::Auto).unwrap_err().contains("POS model"));
}

#[test]
fn intensifiers() {
    let r = |s| pos_only(&["lex.intensifiers"], s);
    assert_eq!(r("He was very tired."), "He was tired.");
    assert_eq!(r("It was a very old house."), "It was an old house.");
    assert_eq!(r("Really slowly, she walked home."), "Slowly, she walked home.");
    assert_eq!(r("He was not very tired."), "He was not very tired.");
    assert_eq!(r("The very best man."), "The very best man.");
    assert_eq!(r("I liked it very much."), "I liked it very much.");
    assert_eq!(r("Very well."), "Very well.");
    assert_eq!(r("It was quite good."), "It was quite good.");
    assert_eq!(r("He really liked eggs."), "He really liked eggs.");
    assert_eq!(r("He was very very tired."), "He was very very tired.");
    assert_eq!(r("I would rather go home."), "I would rather go home.");
    assert_eq!(r("I would rather never see it."), "I would rather never see it.");
    assert_eq!(r("I'd rather never see it."), "I'd rather never see it.");
    assert_eq!(r("He was very, very tired."), "He was very, very tired.");
    assert_eq!(r("It was really very old."), "It was really very old.");
    assert_eq!(r("Really rather slowly, she walked home."), "Really rather slowly, she walked home.");
    assert_eq!(r("He was tired, or rather old."), "He was tired, or rather old.");
    assert_eq!(r("She would rather slowly walk than run."), "She would rather slowly walk than run.");
    assert_eq!(r("He was rather slowly walked than run."), "He was rather slowly walked than run.");
    assert_eq!(r("She was really home."), "She was really home.");
    assert_eq!(r("I would much rather slowly walk."), "I would much rather slowly walk.");
    assert_eq!(r("He found \"a\" very old."), "He found \"a\" old.");
    assert_eq!(r("Nothing very good came."), "Nothing very good came.");
    assert_eq!(r("He was (very tired) all day."), "He was (tired) all day.");
    assert_eq!(r("It was a *very old* house."), "It was an *old* house.");
    assert_eq!(r("He found \"A\" very old."), "He found \"A\" old.");
    assert_eq!(r("He was not *very tired*."), "He was not *very tired*.");
    assert_eq!(r("She would *rather slowly walk*."), "She would *rather slowly walk*.");
    assert_eq!(r("\"It was very good,\" she said."), "\"It was very good,\" she said.");
}

#[test]
fn semicolon_to_stop() {
    let r = |s| pos_only(&["punct.semicolon_to_stop"], s);
    assert_eq!(r("He ran; she stayed."), "He ran. She stayed.");
    assert_eq!(r("He left; which was good."), "He left; which was good.");
    assert_eq!(r("He left; because she stayed."), "He left; because she stayed.");
    assert_eq!(r("He liked eggs; milk; bread."), "He liked eggs; milk; bread.");
    assert_eq!(r("He ran; running home."), "He ran; running home.");
    assert_eq!(r("He ran (she stayed; he left) home."), "He ran (she stayed; he left) home.");
    assert_eq!(r("He ran &amp; she stayed."), "He ran &amp; she stayed.");
    assert_eq!(r("Did he run; did she stay?"), "Did he run; did she stay?");
    assert_eq!(r("He liked the eggs, which he ran; and the milk, which she stayed."), "He liked the eggs, which he ran; and the milk, which she stayed.");
    assert_eq!(r("He waited; a letter written in haste."), "He waited; a letter written in haste.");
    assert_eq!(r("He ran; 3 men stayed."), "He ran. 3 men stayed.");
    assert_eq!(r("He liked the man who left; the man who'd stayed."), "He liked the man who left; the man who'd stayed.");
    assert_eq!(r("He waited; the house where she lived."), "He waited; the house where she lived.");
    assert_eq!(r("He ran &#38; she stayed; I left."), "He ran &#38; she stayed. I left.");
    assert_eq!(r("I liked two eggs: the eggs which he ran; the eggs which she stayed."), "I liked two eggs: the eggs which he ran; the eggs which she stayed.");
    // The left side has its own main verb before the relative clause, so it stands alone.
    assert_eq!(r("He liked the man which left; she stayed."), "He liked the man which left. She stayed.");
    assert_eq!(r("She stayed; the man which left."), "She stayed; the man which left.");
    assert_eq!(r("\"He ran; she stayed,\" I said."), "\"He ran; she stayed,\" I said.");
}

#[test]
fn phrase_map_with_pos() {
    let l = pos_lex();
    let cfg = TransformConfig {
        phrase_map: vec![PhraseEntry { find: "fall".into(), replace: "autumn".into(), pos: Some("NOUN".into()), ..Default::default() }],
        ..Default::default()
    };
    let mut src = String::from("In the fall the leaves fall.");
    // "fall" is NOUN in the lookup tagger everywhere; tag the second as a verb via a tagger that knows the context.
    let out = run(&src, &l, &cfg, QuoteStyle::Auto).unwrap();
    assert_eq!(out.text, "In the autumn the leaves autumn.");
    src = "In the fall.".into();
    let verb = {
        let mut l = lex();
        l.set_tagger(crate::pos::Tagger::from_dict(&[("fall", "VERB")]));
        l
    };
    assert_eq!(run(&src, &verb, &cfg, QuoteStyle::Auto).unwrap().text, "In the fall.");
}

// --- typo.whitespace --------------------------------------------------------------------------

#[test]
fn whitespace() {
    let w = |s: &str| only(&["typo.whitespace"], s);
    assert_eq!(w("One  two   three.   \nNext."), "One two three.\nNext.");
    // Hard break kept; leading indentation kept.
    assert_eq!(w("Line one  \nline two."), "Line one  \nline two.");
    assert_eq!(w("    indented  text"), "    indented text");
    // Scene breaks get exactly one blank line either side.
    assert_eq!(w("End.\n***\nStart."), "End.\n\n***\n\nStart.");
    assert_eq!(w("End.\n\n\n\n* * *\n\n\nStart."), "End.\n\n* * *\n\nStart.");
    // A setext heading underline is not a scene break.
    assert_eq!(w("Chapter One\n---\nText."), "Chapter One\n---\nText.");
    // Code is untouched.
    assert_eq!(w("```\na  b   \n```\n"), "```\na  b   \n```\n");
    assert_eq!(w("CRLF  text.\r\n***\r\nNext."), "CRLF text.\r\n\r\n***\r\n\r\nNext.");
}

// --- typo.dashes_ellipses ---------------------------------------------------------------------

#[test]
fn dashes_and_ellipses() {
    let d = |s: &str| only(&["typo.dashes_ellipses"], s);
    assert_eq!(d("He paused--then left..."), "He paused—then left…");
    assert_eq!(d("Wait. . . what?"), "Wait… what?");
    assert_eq!(d("It ended...."), "It ended.…");
    // Must not fire: thematic breaks, longer runs, code, comments.
    assert_eq!(d("Text.\n\n---\n\nMore."), "Text.\n\n---\n\nMore.");
    assert_eq!(d("a ---- b"), "a ---- b");
    assert_eq!(d("Run `a--b` now."), "Run `a--b` now.");
    assert_eq!(d("<!-- x -- y -->\nText."), "<!-- x -- y -->\nText.");
    let closed = TransformConfig { only: Some(vec!["typo.dashes_ellipses".into()]), dash_spacing: DashSpacing::Closed, ..Default::default() };
    assert_eq!(run_with("one — two -- three", &closed), "one—two—three");
    let spaced = TransformConfig { dash_spacing: DashSpacing::Spaced, ..closed.clone() };
    assert_eq!(run_with("one—two -- three", &spaced), "one — two — three");
    // Interrupted speech keeps its dash where it is.
    assert_eq!(run_with("\"I—\" he said.", &spaced), "\"I—\" he said.");
}

// --- typo.curly_quotes ------------------------------------------------------------------------

#[test]
fn curly_quotes() {
    let c = |s: &str| only(&["typo.curly_quotes"], s);
    assert_eq!(c("\"Don't,\" she said."), "“Don’t,” she said.");
    assert_eq!(c("'Run,' he said."), "‘Run,’ he said.");
    assert_eq!(c("The dogs' bowls."), "The dogs’ bowls.");
    // Must not fire: measurements and leading elisions.
    assert_eq!(c("He was 5'11\" tall."), "He was 5'11\" tall.");
    assert_eq!(c("Back in the '90s, 'cause why not."), "Back in the '90s, 'cause why not.");
    assert_eq!(c("Rock 'n' roll."), "Rock 'n' roll.");
    assert_eq!(c("Use `\"raw\"` here."), "Use `\"raw\"` here.");
}

// --- typo.quote_style -------------------------------------------------------------------------

fn style_cfg(to: QuoteStyle) -> TransformConfig {
    TransformConfig { only: Some(vec!["typo.quote_style".into()]), quote_style: Some(to), ..Default::default() }
}

#[test]
fn quote_style() {
    assert_eq!(run_with("“Don’t go,” she said.", &style_cfg(QuoteStyle::Single)), "‘Don’t go,’ she said.");
    assert_eq!(run_with("‘Don’t go,’ she said.", &style_cfg(QuoteStyle::Double)), "“Don’t go,” she said.");
    // Nested double quotes in single-quote dialogue become single.
    assert_eq!(
        run_with("‘He said “run” to me,’ she said.", &style_cfg(QuoteStyle::Double)),
        "“He said ‘run’ to me,” she said."
    );
    // Must not fire: a double-quote paragraph with a nested single quotation is ambiguous.
    let nested = "“He said ‘run’ to me,” she said.";
    assert_eq!(run_with(nested, &style_cfg(QuoteStyle::Single)), nested);
}

// --- lex.phrase_map ---------------------------------------------------------------------------

fn phrase_cfg(entries: Vec<PhraseEntry>) -> TransformConfig {
    TransformConfig { only: Some(vec!["lex.phrase_map".into()]), phrase_map: entries, ..Default::default() }
}

fn entry(find: &str, replace: &str) -> PhraseEntry {
    PhraseEntry { find: find.into(), replace: replace.into(), ..Default::default() }
}

#[test]
fn phrase_map() {
    let cfg = phrase_cfg(vec![entry("delve into", "explore"), entry("a testament to", "proof of"), entry("tapestry", "weave")]);
    assert_eq!(run_with("They delve into it. Delve into it again.", &cfg), "They explore it. Explore it again.");
    assert_eq!(run_with("It was a testament to her.", &cfg), "It was proof of her.");
    // Single-word entries need force.
    assert_eq!(run_with("A rich tapestry.", &cfg), "A rich tapestry.");
    let forced = phrase_cfg(vec![PhraseEntry { force: true, ..entry("tapestry", "weave") }]);
    assert_eq!(run_with("A rich tapestry.", &forced), "A rich weave.");
    // Dialogue is protected by default.
    assert_eq!(run_with("\"Delve into it,\" she said.", &cfg), "\"Delve into it,\" she said.");
    // Never across punctuation or markup, and no cascading.
    assert_eq!(run_with("delve, into it", &cfg), "delve, into it");
    let cascade = phrase_cfg(vec![entry("big red", "red big"), entry("red big", "big red")]);
    assert_eq!(run("a big red bus", &lex(), &cascade, QuoteStyle::Auto).unwrap().text, "a red big bus");
}

#[test]
fn article_repair() {
    let cfg = phrase_cfg(vec![PhraseEntry { force: true, ..entry("old", "elegant") }, entry("an answer", "a reply")]);
    assert_eq!(run_with("She had a old house.", &cfg), "She had an elegant house.");
    assert_eq!(run_with("He gave an answer.", &cfg), "He gave a reply.");
}

#[test]
fn protected_literals_and_numbers() {
    let mut cfg = phrase_cfg(vec![entry("delve into", "explore")]);
    cfg.locked = vec!["delve into the Vault".into()];
    assert_eq!(run_with("They delve into the Vault.", &cfg), "They delve into the Vault.");
    let num = phrase_cfg(vec![PhraseEntry { force: true, ..entry("5", "five") }]);
    assert_eq!(run_with("He had 5 cats.", &num), "He had 5 cats.");
}

// --- dialogue tags ----------------------------------------------------------------------------

#[test]
fn said_bookism() {
    let b = |s: &str| only(&["tag.said_bookism"], s);
    assert_eq!(b("\"No,\" she retorted."), "\"No,\" she said.");
    assert_eq!(b("\"Fine,\" Mara opined. \"Go.\""), "\"Fine,\" Mara said. \"Go.\"");
    // Must not fire: acoustic verbs, a preposition other than "to", no dialogue nearby.
    assert_eq!(b("\"Run!\" he shouted."), "\"Run!\" he shouted.");
    assert_eq!(b("\"Out,\" he declared at her."), "\"Out,\" he declared at her.");
    assert_eq!(b("The king declared war."), "The king declared war.");
}

#[test]
fn drop_adverb() {
    let d = |s: &str| only(&["tag.drop_adverb"], s);
    assert_eq!(d("\"Stay,\" she said softly."), "\"Stay,\" she said.");
    assert_eq!(d("\"Stay,\" said Mara softly, \"please.\""), "\"Stay,\" said Mara, \"please.\"");
    // Must not fire: complement, list exclusions, not a tag.
    assert_eq!(d("\"Stay,\" she said softly enough to calm him."), "\"Stay,\" she said softly enough to calm him.");
    assert_eq!(d("\"Stay,\" she said quietly."), "\"Stay,\" she said quietly.");
    assert_eq!(d("\"Stay,\" she said finally."), "\"Stay,\" she said finally.");
    assert_eq!(d("She smiled softly."), "She smiled softly.");
}

// --- lex.contractions -------------------------------------------------------------------------

#[test]
fn contractions() {
    assert_eq!(only(&["lex.contractions"], "I don't know. She can't go. I'm here."), "I do not know. She cannot go. I am here.");
    // 's and 'd are ambiguous; dialogue is protected.
    assert_eq!(only(&["lex.contractions"], "It's late. He'd gone."), "It's late. He'd gone.");
    assert_eq!(only(&["lex.contractions"], "\"I don't,\" she said."), "\"I don't,\" she said.");
    let c = TransformConfig { only: Some(vec!["lex.contractions".into()]), contractions: ContractionMode::Contract, ..Default::default() };
    assert_eq!(run_with("I do not know. She cannot go.", &c), "I don't know. She can't go.");
    // Stressed position.
    assert_eq!(run_with("Yes, I am. I will not!", &c), "Yes, I am. I will not!");
}

// --- punct.parens_to_dashes -------------------------------------------------------------------

#[test]
fn parens_to_dashes() {
    let p = |s: &str| only(&["punct.parens_to_dashes"], s);
    assert_eq!(p("He went (slowly) home."), "He went—slowly—home.");
    // Must not fire.
    assert_eq!(p("He went home (slowly)."), "He went home (slowly).");
    assert_eq!(p("(He went home.) Then more."), "(He went home.) Then more.");
    assert_eq!(p("See the map (Chapter 3) first."), "See the map (Chapter 3) first.");
    assert_eq!(p("He went—fast—(slowly) home."), "He went—fast—(slowly) home.");
    assert_eq!(p("He went (slowly (very)) home."), "He went (slowly (very)) home.");
    assert_eq!(p("He went (slowly), then ran."), "He went (slowly), then ran.");
}

// --- paragraph splits -------------------------------------------------------------------------

#[test]
fn split_speaker() {
    let s = |x: &str| only(&["para.split_speaker"], x);
    assert_eq!(
        s("\"Wait,\" Mara said. \"Why?\" Tom asked. \"Because,\" Mara said."),
        "\"Wait,\" Mara said.\n\n\"Why?\" Tom asked.\n\n\"Because,\" Mara said."
    );
    // A beat by the new speaker moves with them.
    // (Names are words capitalised mid-sentence somewhere in the chapter.)
    assert_eq!(
        s("She saw Tom.\n\n\"Wait,\" Mara said. Tom frowned. \"Why?\""),
        "She saw Tom.\n\n\"Wait,\" Mara said.\n\nTom frowned. \"Why?\""
    );
    // Must not fire: same subject after an action beat.
    let same = "\"Wait,\" Mara said, grabbing his arm. \"Did you hear?\"";
    assert_eq!(s(same), same);
    let beat = "\"Wait,\" Mara said. Mara frowned. \"Did you hear?\"";
    assert_eq!(s(beat), beat);
    // Pronoun tags are ambiguous.
    let pron = "\"Wait,\" Mara said. \"Why?\" he asked.";
    assert_eq!(s(pron), pron);
    // A bare line followed by another person's beat: whose line was it?
    let bare = "She saw Tom.\n\n\"Wait,\" Mara said. \"Why?\" Tom waved. \"Go,\" Tom said.";
    assert_eq!(s(bare), bare);
}

#[test]
fn split_long() {
    let sent = "The rain kept falling on the roofs of the old town all night long.";
    let para = std::iter::repeat_n(sent, 12).collect::<Vec<_>>().join(" ");
    let cfg = TransformConfig { only: Some(vec!["para.split_long".into()]), split_long_words: 60, ..Default::default() };
    let out = run_with(&para, &cfg);
    let parts: Vec<&str> = out.split("\n\n").collect();
    assert_eq!(parts.len(), 4, "{out}");
    assert!(parts.iter().all(|p| p.split_whitespace().count() <= 60));
    // Dialogue paragraphs are never split.
    let dlg = format!("\"{para}\" she said.");
    assert_eq!(run_with(&dlg, &cfg), dlg);
}

// --- the whole safe set -----------------------------------------------------------------------

#[test]
fn safe_defaults_on_a_mixed_chapter() {
    let src = "# Title\n\n\"Wait--please,\" she said...  It's 5'11\" tall.\n\n***\nThe end.";
    let out = run(src, &lex(), &TransformConfig::default(), QuoteStyle::Auto).unwrap();
    assert_eq!(out.text, "# Title\n\n“Wait—please,” she said… It’s 5'11\" tall.\n\n***\n\nThe end.");
    let again = run(&out.text, &lex(), &TransformConfig::default(), QuoteStyle::Auto).unwrap();
    assert_eq!(again.text, out.text);
    assert_eq!(again.edits(), 0);
}

// --- review regressions (P1 review, Neon) -----------------------------------------------------

#[test]
fn parens_never_panic_at_sentence_start_or_after_multibyte() {
    let p = |s: &str| only(&["punct.parens_to_dashes"], s);
    assert_eq!(p("First. (Second) third."), "First. (Second) third.");
    assert_eq!(p("café(slowly) now."), "café(slowly) now.");
    assert_eq!(p("Wait…(slowly) now."), "Wait…(slowly) now.");
}

#[test]
fn curly_quotes_pair_up_after_dashes_italics_and_nesting() {
    let safe = |s: &str| run_with(s, &TransformConfig::default());
    assert_eq!(safe("\"I--\" he said."), "“I—” he said.");
    assert_eq!(safe("\"*Wait,* he said.\""), "“*Wait,* he said.”");
    assert_eq!(safe("\"'Run,' he said.\""), "“‘Run,’ he said.”");
    assert_eq!(safe("\"He said, 'Run.'\""), "“He said, ‘Run.’”");
}

#[test]
fn whitespace_keeps_setext_headings_and_settles_in_one_pass() {
    let w = |s: &str| only(&["typo.whitespace"], s);
    assert_eq!(w("Chapter One\n===\nText."), "Chapter One\n===\nText.");
    assert_eq!(w("End.\n   \n   \n***\nStart."), "End.\n\n***\n\nStart.");
    assert_eq!(w("End.\n\n***\n   \n   \nStart."), "End.\n\n***\n\nStart.");
}

#[test]
fn mask_covers_comments_and_bom_and_not_closing_quotes() {
    let safe = |s: &str| run_with(s, &TransformConfig::default());
    assert_eq!(safe("<!-- a > b -- c -->\nText."), "<!-- a > b -- c -->\nText.");
    assert_eq!(safe("Text. <!-- start\nfoo -- bar\n-->\nMore."), "Text. <!-- start\nfoo -- bar\n-->\nMore.");
    assert_eq!(safe("\u{feff}# Title -- here\n\nText."), "\u{feff}# Title -- here\n\nText.");
    let to_single = style_cfg(QuoteStyle::Single);
    assert_eq!(run_with("“Meet me at 5,” she said.", &to_single), "‘Meet me at 5,’ she said.");
}

#[test]
fn repair_respects_sentence_starts_and_brackets() {
    let gone = phrase_cfg(vec![PhraseEntry { force: true, ..entry("old house", "") }, entry("in order", ""), entry("option one", "plan a")]);
    assert_eq!(run_with("She visited the Old House yesterday.", &gone), "She visited the yesterday.");
    assert_eq!(run_with("In order to win, he ran.", &gone), "To win, he ran.");
    assert_eq!(run_with("First.\n\nIn order to win.", &gone), "First.\n\nTo win.");
    assert_eq!(run_with("He chose option one (obviously).", &gone), "He chose plan a (obviously).");
}

#[test]
fn tag_rules_leave_non_tags_alone() {
    let b = |s: &str| only(&["tag.said_bookism"], s);
    assert_eq!(b("He declared \"victory\" and left."), "He declared \"victory\" and left.");
    assert_eq!(b("\"No,\" he declared war."), "\"No,\" he declared war.");
    assert_eq!(b("\"No,\" declared Tom."), "\"No,\" said Tom.");
    assert_eq!(b("She declared, \"We go.\""), "She said, \"We go.\"");
    let d = |s: &str| only(&["tag.drop_adverb"], s);
    assert_eq!(d("\"Stay,\" she said softly and warmly."), "\"Stay,\" she said softly and warmly.");
    let c = TransformConfig { only: Some(vec!["lex.contractions".into()]), contractions: ContractionMode::Contract, ..Default::default() };
    assert_eq!(run_with("Did you have fun? I have to go. They have three cats.", &c), "Did you have fun? I have to go. They have three cats.");
    assert_eq!(run_with("I have gone home.", &c), "I've gone home.");
}

#[test]
fn split_speaker_needs_a_speaking_subject() {
    let s = |t: &str| only(&["para.split_speaker"], t);
    let a = "She saw Mara and Tom.\n\n\"Wait,\" Mara said. She grabbed Tom's arm. \"Did you hear?\"";
    assert_eq!(s(a), a);
    let b = "She met Mara and Tom.\n\nMara called him a \"fool.\" Tom thought it was \"nonsense.\"";
    assert_eq!(s(b), b);
}

// --- re-check regressions (P1 re-check, Astra) ------------------------------------------------

#[test]
fn masking_resumes_after_a_comment_closes_mid_line() {
    let safe = |s: &str| run_with(s, &TransformConfig::default());
    let src = "He waved. <!-- wait\nend --> [see](https://site.example/a--b)";
    assert_eq!(safe(src), src);
}

#[test]
fn quotes_pair_across_wrapped_lines() {
    let safe = |s: &str| run_with(s, &TransformConfig::default());
    assert_eq!(safe("\"We really\nmust--\" he said."), "“We really\nmust—” he said.");
}

#[test]
fn double_quotes_nested_in_straight_singles() {
    let safe = |s: &str| run_with(s, &TransformConfig::default());
    assert_eq!(safe("'He said, \"Run.\"'"), "‘He said, “Run.”’");
    assert_eq!(safe("'\"Run,\" he said.'"), "‘“Run,” he said.’");
}

#[test]
fn phrase_map_may_not_target_articles() {
    let cfg = TransformConfig { phrase_map: vec![PhraseEntry { find: "a".into(), replace: "one".into(), force: true, ..Default::default() }], ..Default::default() };
    assert!(cfg.enabled().unwrap_err().contains("repair"));
}

#[test]
fn dialogue_questions_keep_their_mark() {
    let l = pos_lex();
    let cfg = TransformConfig { dialogue: vec!["punct.semicolon_to_stop".into()], ..cfg_only(&["punct.semicolon_to_stop"]) };
    let src = "\"Did he run; did she stay?\" she said.";
    assert_eq!(run(src, &l, &cfg, QuoteStyle::Auto).unwrap().text, src);
}
