//! One-shot fixtures (spec §10): recorded replies replayed through the whole run, including a
//! malformed reply and a harmful island that must be reverted.

#![allow(clippy::field_reassign_with_default)]

use super::*;
use deck_core::preset::{ProviderKind, Target};
use provider::{CallError, Completion, Replay};

const CHAPTER: &str = "\
The rain fell. The wind rose. She ran home. The door was shut. She knocked twice.

He waited by the old stone gate for a long time, watching the road and thinking about the long winter that was coming down the valley.

It was 5 miles. The cart broke. They walked on. The sky was dark. Night came fast.

She stood at the window of the cold room for most of the night, listening to the storm and wondering whether anyone would come for them at all.
";

const DICT: &str = "the DH AH0\nrain R EY1 N\nfell F EH1 L\nwind W IH1 N D\nrose R OW1 Z\nshe SH IY1\nran R AE1 N\nhome HH OW1 M\ndoor D AO1 R\nshut SH AH1 T\nold OW1 L D\ngate G EY1 T\n";

fn lex() -> Lexicon {
    Lexicon::from_cmudict(DICT).unwrap()
}

fn preset() -> Preset {
    let mut p = Preset::default();
    p.targets = vec![Target { signal: "sentence.length".into(), delta: 1.0, ..Target::default() }];
    p.provider.name = ProviderKind::Replay;
    p.provider.replay_file = Some("unused".into());
    p.provider.price_in_per_mtok = Some(1.0);
    p.provider.price_out_per_mtok = Some(2.0);
    p
}

fn run(replies: &str, p: &Preset) -> MixOutput {
    let mut r = Replay::from_json(replies).unwrap();
    oneshot_with(CHAPTER, &lex(), &Config::default(), p, &RunOptions::default(), Some(&mut r)).unwrap()
}

#[test]
fn good_island_kept_harmful_island_reverted() {
    let reply = r#"["<p id=\"1\">The rain fell and the wind rose, so she ran home, but the door was shut and she knocked twice.</p>\n<p id=\"3\">It was 6 miles, and the cart broke, so they walked on while the sky was dark and night came fast.</p>"]"#;
    let out = run(reply, &preset());
    assert!(out.text.starts_with("The rain fell and the wind rose"));
    assert!(out.text.contains("It was 5 miles. The cart broke."));
    let fates: Vec<&str> = out.report.islands.iter().map(|f| f.fate.as_str()).collect();
    assert_eq!(fates, vec!["kept", "reverted"]);
    assert_eq!(out.report.actual.calls, 1);
    assert!(out.report.actual.cost.is_some());
    assert!(out.report.objective["final"].local <= out.report.objective["post_transform"].local);
}

#[test]
fn malformed_reply_reverts_without_guessing() {
    let reply = r#"["<p id=\"1\">The rain fell and the wind rose, so she ran home, but the door was shut and she knocked twice.</p><p id=\"1\">Again.</p>"]"#;
    let out = run(reply, &preset());
    assert_eq!(out.text, CHAPTER);
    assert!(out.report.islands.iter().all(|f| f.fate == "reverted"));
    assert!(out.report.islands[0].reasons[0].contains("duplicated"));
    assert!(out.report.islands[1].reasons[0].contains("missing"));
}

#[test]
fn repair_round_fixes_a_reverted_island() {
    let mut p = preset();
    p.mix.repair = 1;
    // A larger move, so that both islands are needed to reach the band.
    p.targets[0].delta = 2.0;
    let replies = r#"{
        "0": "<p id=\"1\">The rain fell and the wind rose, so she ran home, but the door was shut and she knocked twice.</p><p id=\"3\">It was 6 miles and the cart broke.</p>",
        "repair:0": "<p id=\"3\">It was 5 miles and then the cart broke. They walked on while the sky was dark and night came fast.</p>"
    }"#;
    let out = run(replies, &p);
    let fates: Vec<&str> = out.report.islands.iter().map(|f| f.fate.as_str()).collect();
    assert_eq!(fates, vec!["kept", "repaired"]);
    assert!(out.text.contains("It was 5 miles and then the cart broke."));
    assert_eq!(out.report.calls.len(), 2);
}

#[test]
fn caps_and_dry_run_make_no_calls() {
    let mut p = preset();
    p.mix.max_cost = Some(0.0);
    let out = run("[]", &p);
    assert_eq!(out.report.actual.calls, 0);
    assert!(out.report.islands.iter().all(|f| f.fate == "not_sent"));
    let mut r = Replay::from_json("[]").unwrap();
    let dry = oneshot_with(CHAPTER, &lex(), &Config::default(), &preset(), &RunOptions { dry_run: true, ..Default::default() }, Some(&mut r)).unwrap();
    assert!(dry.report.dry_run);
    assert_eq!(dry.report.estimate.calls, 1);
    assert!(dry.report.estimate.cost.is_some());
    assert!(dry.report.calls.is_empty());
}

/// Fails every call with the given billing state.
struct Failing(Billed, bool, usize);

impl Provider for Failing {
    fn complete(&mut self, _key: &str, _system: &str, _user: &str, _max_tokens: usize) -> Result<Completion, CallError> {
        self.2 += 1;
        Err(CallError { message: "truncated".into(), fatal: self.1, billed: self.0 })
    }
}

#[test]
fn billed_failures_count_against_the_caps() {
    let mut p = preset();
    p.mix.repair = 1;
    p.mix.max_calls = 1;
    // A truncated reply was still billed: it uses up the one allowed call, so the repair round
    // is not sent.
    let mut f = Failing(Billed::Usage { in_tokens: 100, out_tokens: 50 }, false, 0);
    let out = oneshot_with(CHAPTER, &lex(), &Config::default(), &p, &RunOptions::default(), Some(&mut f)).unwrap();
    assert_eq!(f.2, 1);
    assert_eq!(out.report.actual.calls, 1);
    assert_eq!(out.report.actual.in_tokens, 100);
    assert!(out.report.actual.cost.unwrap() > 0.0);
    // Unknown billing is charged at the reservation.
    let mut f = Failing(Billed::Unknown, false, 0);
    let out = oneshot_with(CHAPTER, &lex(), &Config::default(), &p, &RunOptions::default(), Some(&mut f)).unwrap();
    assert!(out.report.actual.cost.unwrap() > 0.0);
    // A fatal error stops the run even with calls to spare.
    p.mix.max_calls = 0;
    let mut f = Failing(Billed::No, true, 0);
    let out = oneshot_with(CHAPTER, &lex(), &Config::default(), &p, &RunOptions::default(), Some(&mut f)).unwrap();
    assert_eq!(f.2, 1);
    assert_eq!(out.report.actual.calls, 0);
    assert!(out.text == CHAPTER);
}

#[test]
fn reservation_covers_the_whole_output_allowance() {
    // At $1/$2 per MTok, a cap of $0.000001 is below any call's worst case: nothing is sent.
    let mut p = preset();
    p.mix.max_cost = Some(0.000001);
    let mut r = Replay::from_json("[]").unwrap();
    let out = oneshot_with(CHAPTER, &lex(), &Config::default(), &p, &RunOptions::default(), Some(&mut r)).unwrap();
    assert!(out.report.islands.iter().all(|f| f.fate == "not_sent"));
    assert!(out.report.islands[0].reasons[0].contains("max_cost"));
}

#[test]
fn one_failing_paragraph_is_restored_not_the_whole_island() {
    // Full scope: one island of four paragraphs. ¶3 changes a number (fails), ¶1 is a good
    // rewrite, ¶2 and ¶4 are unchanged; ¶3 is put back and ¶1 kept.
    let mut p = preset();
    p.mix.scope = deck_core::preset::Scope::Full;
    let reply = r#"["<p id=\"1\">The rain fell and the wind rose, so she ran home, but the door was shut and she knocked twice.</p><p id=\"2\">He waited by the old stone gate for a long time, watching the road and thinking about the long winter that was coming down the valley.</p><p id=\"3\">It was 6 miles, and the cart broke, so they walked on while the sky was dark and night came fast.</p><p id=\"4\">She stood at the window of the cold room for most of the night, listening to the storm and wondering whether anyone would come for them at all.</p>"]"#;
    let out = run(reply, &p);
    assert_eq!(out.report.islands.len(), 1);
    let f = &out.report.islands[0];
    assert_eq!(f.fate, "kept", "{:?}", f.reasons);
    assert!(f.warnings.iter().any(|w| w.contains("¶3 kept as it was")), "{:?}", f.warnings);
    assert!(out.text.starts_with("The rain fell and the wind rose"));
    assert!(out.text.contains("It was 5 miles. The cart broke."));
}
