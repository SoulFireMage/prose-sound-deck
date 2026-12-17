#![allow(clippy::field_reassign_with_default)]

use super::*;
use crate::lexicon::tests::mini;
use crate::preset::{Preset, Target};

const CHAPTER: &str = "\
The rain fell. The wind rose. She ran home. The door was shut. She knocked twice.

He waited by the old stone gate for a long time, watching the road and thinking about the long winter that was coming down the valley.

It was 5 miles. The cart broke. They walked on. The sky was dark. Night came fast.

She stood at the window of the cold room for most of the night, listening to the storm and wondering whether anyone would come for them at all.
";

fn preset(delta: f64) -> Preset {
    let mut p = Preset::default();
    p.name = "test".into();
    p.targets = vec![Target { signal: "sentence.length".into(), delta, ..Target::default() }];
    p.provider.model = "test-model".into();
    p
}

fn plan_for(delta: f64) -> Plan {
    plan(CHAPTER, &mini(), &Config::default(), &preset(delta)).unwrap()
}

#[test]
fn plan_flags_short_sentence_paragraphs() {
    let p = plan_for(1.0);
    assert!(!p.met);
    let paras: Vec<[usize; 2]> = p.islands.iter().map(|i| i.paras).collect();
    assert_eq!(paras, vec![[0, 0], [2, 2]]);
    assert!(p.islands.iter().all(|i| !i.full));
    assert_eq!(p.batches.len(), 1);
    assert_eq!(p.batches[0].islands, vec![0, 1]);
    // Context: the neighbours that are not being rewritten.
    assert_eq!(p.batches[0].context, vec![1, 3]);
    let pr = p.render(0, &BTreeMap::new(), &BTreeMap::new());
    assert_eq!(pr.ids, vec![1, 3]);
    assert!(pr.user.contains("<p id=\"1\">The rain fell."));
    assert!(pr.user.contains("<c id=\"2\">He waited"));
    assert!(pr.user.contains("Lengthen sentences"));
    assert!(pr.user.contains("Do not change any words inside quotation marks"));
}

#[test]
fn met_targets_make_no_calls() {
    let p = plan_for(0.0);
    assert!(p.met);
    assert!(p.islands.is_empty() && p.batches.is_empty());
    assert_eq!(p.estimate().calls, 0);
}

#[test]
fn scope_full_sends_whole_scenes() {
    let mut pr = preset(1.0);
    pr.mix.scope = crate::preset::Scope::Full;
    let p = plan(CHAPTER, &mini(), &Config::default(), &pr).unwrap();
    assert_eq!(p.islands.len(), 1);
    assert!(p.islands[0].full);
    assert_eq!(p.islands[0].paras, [0, 3]);
}

#[test]
fn reply_parsing_reverts_rather_than_guesses() {
    let (ok, probs) = parse_reply("<p id=\"1\">One.</p>\n<p id=\"3\">Three.</p>", &[1, 3]);
    assert_eq!(ok.len(), 2);
    assert!(probs.is_empty());
    let (ok, probs) = parse_reply("```\n<p id='1'>One.</p><p id=\"1\">Again.</p><p id=\"9\">Nine.</p>\n```", &[1, 3]);
    assert!(ok.is_empty());
    assert_eq!(probs[&1], "duplicated paragraph id");
    assert_eq!(probs[&3], "missing paragraph id");
    assert!(probs[&BATCH_PROBLEM].contains("unexpected paragraph tag"));
    // A sloppy id is not read as its leading digits, and an unknown id spoils the batch.
    let (_, probs) = parse_reply("<p id=\"1xyz\">Rewritten.</p>", &[1]);
    assert!(probs.contains_key(&BATCH_PROBLEM) && probs[&1] == "missing paragraph id");
    let (ok, probs) = parse_reply("<p id=\"1\">Rewritten.</p><p id=\"99\">Dropped.</p>", &[1]);
    assert_eq!(ok.len(), 1);
    assert!(probs.contains_key(&BATCH_PROBLEM));
    // Stray text between paragraphs is a batch problem; a preamble is not.
    let (_, probs) = parse_reply("Here you go:\n<p id=\"1\">A.</p> and also <p id=\"2\">B.</p>", &[1, 2]);
    assert!(probs[&BATCH_PROBLEM].contains("between"));
    let (ok, probs) = parse_reply("<p id=\"1\">Broken", &[1]);
    assert!(ok.is_empty());
    assert_eq!(probs[&1], "unterminated paragraph");
}

fn rw(pi: usize, t: &str) -> Rewrite {
    let mut m = BTreeMap::new();
    m.insert(pi, t.to_string());
    m
}

#[test]
fn gate_keeps_good_islands_and_reverts_harmful_ones() {
    let p = plan_for(1.0);
    let lex = mini();
    let mut cands = BTreeMap::new();
    cands.insert(0, rw(0, "The rain fell and the wind rose, so she ran home, but the door was shut and she knocked twice."));
    // Changes a number: a hard failure.
    cands.insert(1, rw(2, "It was 6 miles, and the cart broke, so they walked on while the sky was dark and night came fast."));
    let (accepted, fates) = p.gate(&lex, &BTreeMap::new(), &cands);
    assert_eq!(accepted.keys().copied().collect::<Vec<_>>(), vec![0]);
    let f0 = fates.iter().find(|f| f.island == 0).unwrap();
    assert_eq!(f0.fate, "kept", "{:?}", f0.reasons);
    let f1 = fates.iter().find(|f| f.island == 1).unwrap();
    assert_eq!(f1.fate, "reverted");
    assert!(f1.reasons.iter().any(|r| r.ends_with("numbers changed")), "{:?}", f1.reasons);
    // The output never scores worse than the transformed text.
    let report = p.report(&lex, &accepted, fates, Vec::new(), false);
    assert!(report.objective["final"].local <= report.objective["post_transform"].local);
    assert!(report.targets[0].final_.unwrap() > report.targets[0].post_transform.unwrap());
}

#[test]
fn gate_reverts_unmoved_summarised_and_dialogue_changes() {
    let p = plan_for(1.0);
    let lex = mini();
    let mut cands = BTreeMap::new();
    // Unchanged text does not move the target.
    cands.insert(0, rw(0, "The rain fell. The wind rose. She ran home. The door was shut. She knocked twice."));
    // Summarised: far too short.
    cands.insert(1, rw(2, "It was 5 miles to walk."));
    let (accepted, fates) = p.gate(&lex, &BTreeMap::new(), &cands);
    assert!(accepted.is_empty());
    assert!(fates[0].reasons.iter().any(|r| r.contains("did not move")), "{:?}", fates[0].reasons);
    assert!(fates[1].reasons.iter().any(|r| r.contains("length changed")), "{:?}", fates[1].reasons);
}

#[test]
fn dialogue_is_protected() {
    let src = "\"Stop. Wait. Now,\" she said. He ran. It was late. The road was long. The dark came down.\n\nThe long grey road went on and on through the hills for many miles past the old farms and the river.\n";
    let p = plan(src, &mini(), &Config::default(), &preset(1.0)).unwrap();
    assert_eq!(p.islands.len(), 1);
    let lex = mini();
    let mut cands = BTreeMap::new();
    cands.insert(0, rw(0, "\"Stop, wait, now,\" she said, and he ran because it was late and the road was long and the dark came down."));
    let (_, fates) = p.gate(&lex, &BTreeMap::new(), &cands);
    assert!(fates[0].reasons.iter().any(|r| r.ends_with("dialogue wording changed")), "{:?}", fates[0].reasons);
}

fn page_preset(delta: f64) -> Preset {
    let mut p = preset(delta);
    p.targets = vec![Target { signal: "page.para_words".into(), delta, ..Target::default() }];
    p
}

const TWO: &str = "She slowly carried the last heavy crate across the cold empty yard.\n\nThe river ran quietly beneath the old bridge.\n";

#[test]
fn gate_rejects_copying_a_neighbour() {
    let p = plan(TWO, &mini(), &Config::default(), &page_preset(-1.0)).unwrap();
    let lex = mini();
    let isl = p.islands.iter().position(|i| i.paras == [0, 0]).expect("paragraph 1 flagged");
    let mut cands = BTreeMap::new();
    cands.insert(isl, rw(0, "The river ran quietly beneath the old bridge."));
    let (acc, fates) = p.gate(&lex, &BTreeMap::new(), &cands);
    assert!(acc.is_empty());
    assert!(fates[0].reasons.iter().any(|r| r.contains("copies ¶2")), "{:?}", fates[0].reasons);
}

#[test]
fn gate_rejects_chapter_overshoot() {
    // A tiny requested move with a tight band: cutting two words runs past its far edge.
    let mut pr = page_preset(-0.05);
    pr.targets[0].tolerance = 0.01;
    let p = plan(TWO, &mini(), &Config::default(), &pr).unwrap();
    let lex = mini();
    let isl = p.islands.iter().position(|i| i.paras == [0, 0]).expect("paragraph 1 flagged");
    let mut cands = BTreeMap::new();
    cands.insert(isl, rw(0, "She carried the last heavy crate across the cold yard."));
    let (acc, fates) = p.gate(&lex, &BTreeMap::new(), &cands);
    assert!(acc.is_empty(), "{:?}", fates[0]);
    assert!(fates[0].reasons.iter().any(|r| r.contains("overshot")), "{:?}", fates[0].reasons);
}

#[test]
fn gate_checks_mixed_quote_styles_and_unicode_names() {
    // Paragraph 1 uses single-quote dialogue in a chapter that is otherwise double-quoted.
    let src = "‘Stay,’ she said as she slowly pushed the heavy wooden door shut behind her.\n\n“Fine,” he answered before walking down the long road.\n";
    let p = plan(src, &mini(), &Config::default(), &page_preset(-1.0)).unwrap();
    let mut lex = mini();
    lex.load_names("Éva");
    let isl = p.islands.iter().position(|i| i.paras[0] == 0).expect("paragraph 1 flagged");
    let mut r: Rewrite = (p.islands[isl].paras[0]..=p.islands[isl].paras[1]).map(|pi| (pi, p.para_text(pi).to_string())).collect();
    r.insert(0, "‘Leave,’ she said, pushing the wooden door shut.".into());
    let mut cands = BTreeMap::new();
    cands.insert(isl, r);
    let (_, fates) = p.gate(&lex, &BTreeMap::new(), &cands);
    // The only changed paragraph fails, so the whole island is reverted.
    assert!(fates[0].reasons.iter().any(|r| r.contains("dialogue wording changed")), "{:?}", fates[0].reasons);
    let names: std::collections::HashSet<String> = ["éva".to_string()].into_iter().collect();
    assert_eq!(name_sequence("Éva slowly carried it; Éva's crate.", &names), vec!["éva", "éva"]);
    assert!(name_sequence("Ada carried it.", &names).is_empty());
}

#[test]
fn unclosed_quotations_are_protected() {
    let d = |t: &str| crate::text::parse(t, crate::text::QuoteStyle::Double);
    let a = "“First paragraph of a long speech that goes on.";
    let b = "“First paragraph of a speech.";
    assert_ne!(quoted(&d(a), a), quoted(&d(b), b));
}

#[test]
fn assemble_replaces_only_chosen_paragraphs() {
    let p = plan_for(1.0);
    let mut chosen = BTreeMap::new();
    chosen.insert(1, rw(2, "Replaced."));
    let (t, spans) = p.assemble(&chosen);
    assert!(t.contains("Replaced.\n\nShe stood"));
    assert!(t.starts_with("The rain fell."));
    assert_eq!(&t[spans[&1][0]..spans[&1][1]], "Replaced.");
}

#[test]
fn levenshtein_basics() {
    assert_eq!(levenshtein(&['k', 'i', 't', 't', 'e', 'n'], &['s', 'i', 't', 't', 'i', 'n', 'g']), 3);
    assert_eq!(numbers("It was 5 miles at 3:15, then 2.5."), vec!["5", "3:15", "2.5"]);
    // Signs and order matter.
    assert_ne!(numbers("It fell to −5 degrees."), numbers("It fell to 5 degrees."));
    assert_ne!(numbers("She paid 20 and received 5."), numbers("She paid 5 and received 20."));
    assert_eq!(numbers("Pages 3-5."), vec!["3", "5"]);
    assert_eq!(numbers("Half: ½."), vec!["½"]);
}

#[test]
fn reply_tags_must_be_exact() {
    let (_, probs) = parse_reply("<pid=\"1\">A.</p>", &[1]);
    assert!(probs.contains_key(&BATCH_PROBLEM));
    let (_, probs) = parse_reply("<p id=\"1\">A.</p></p>", &[1]);
    assert!(probs.contains_key(&BATCH_PROBLEM));
}

#[test]
fn numbers_keep_units_and_leading_points() {
    assert_ne!(numbers("It was .5 of it."), numbers("It was 5 of it."));
    assert_ne!(numbers("Up 5% today."), numbers("Up 5 today."));
    let names: std::collections::HashSet<String> = ["éva".to_string()].into_iter().collect();
    assert_eq!(name_sequence("ÉVA’S crate.", &names), vec!["éva"]);
}

#[test]
fn repeated_paragraphs_are_not_copies() {
    // The chapter repeats a paragraph; leaving both alone must not count as copying.
    let src = "She slowly carried the last heavy crate across the cold empty yard.\n\nThe river ran quietly beneath the old bridge.\n\nThe river ran quietly beneath the old bridge.\n";
    let mut pr = page_preset(-1.0);
    pr.mix.scope = crate::preset::Scope::Full;
    let p = plan(src, &mini(), &Config::default(), &pr).unwrap();
    let lex = mini();
    let isl = p.islands.iter().position(|i| i.paras[0] == 0).expect("an island");
    let mut r: Rewrite = (p.islands[isl].paras[0]..=p.islands[isl].paras[1]).map(|pi| (pi, p.para_text(pi).to_string())).collect();
    r.insert(0, "She carried the last heavy crate across the cold yard.".into());
    let mut cands = BTreeMap::new();
    cands.insert(isl, r);
    let (_, fates) = p.gate(&lex, &BTreeMap::new(), &cands);
    assert!(!fates[0].reasons.iter().chain(&fates[0].warnings).any(|r| r.contains("copies")), "{:?}", fates[0]);
}

#[test]
fn infinite_and_nan_preset_numbers_are_rejected() {
    let mut p = preset(1.0);
    p.targets[0].weight = f64::INFINITY;
    assert!(p.validate(true).is_err());
    let mut p = preset(1.0);
    p.mix.drift_veto = f64::NAN;
    assert!(p.validate(true).is_err());
    let mut p = preset(1.0);
    p.mix.length_ratio[1] = f64::INFINITY;
    assert!(p.validate(true).is_err());
}

#[test]
fn a_second_opener_keeps_the_first_quotation() {
    let d = |t: &str| crate::text::parse(t, crate::text::QuoteStyle::Double);
    let old = "“Original.";
    let new = "“Hallucinated.\n\n“Original.";
    assert_ne!(quoted(&d(old), old), quoted(&d(new), new));
}

#[test]
fn every_island_has_a_span_even_when_not_sent() {
    let mut pr = preset(1.0);
    pr.mix.max_islands = 1;
    let p = plan(CHAPTER, &mini(), &Config::default(), &pr).unwrap();
    assert_eq!(p.dropped.len(), 1);
    let report = p.report(&mini(), &BTreeMap::new(), Vec::new(), Vec::new(), true);
    let dropped = report.islands.iter().find(|f| f.fate == "not_sent").unwrap();
    let [a, b] = dropped.span.expect("a dropped island has a span");
    // The span covers that paragraph of the output text.
    let out = p.assemble(&BTreeMap::new()).0;
    let para = &out[a..b];
    assert!(para.starts_with("The rain fell.") || para.starts_with("It was 5 miles."), "{para:?}");
}

#[test]
fn a_partly_priced_run_has_an_unknown_total() {
    let p = plan_for(1.0); // the test preset has no prices
    let call = |cost: Option<f64>| CallLog { batch: 0, round: 0, ok: true, cached: false, in_tokens: 100, out_tokens: 50, cost, error: None, reply_problems: BTreeMap::new() };
    let both = p.report(&mini(), &BTreeMap::new(), Vec::new(), vec![call(Some(0.01)), call(Some(0.02))], false);
    assert_eq!(both.actual.cost, Some(0.03));
    let partial = p.report(&mini(), &BTreeMap::new(), Vec::new(), vec![call(Some(0.01)), call(None)], false);
    assert_eq!(partial.actual.cost, None, "an unpriced billed call makes the total unknown");
}
