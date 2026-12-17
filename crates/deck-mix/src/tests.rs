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
    let mut f = Failing(Billed::Usage { in_tokens: 100, out_tokens: 50, cost: None }, false, 0);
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

/// A provider answering from a function of the request key and prompt.
struct Fake<F: FnMut(&str, &str) -> String> {
    f: F,
    keys: Vec<String>,
}

impl<F: FnMut(&str, &str) -> String> Provider for Fake<F> {
    fn complete(&mut self, key: &str, system: &str, user: &str, _max_tokens: usize) -> Result<Completion, CallError> {
        self.keys.push(key.to_string());
        let text = (self.f)(key, user);
        Ok(Completion { in_tokens: mix::est_tokens(system) + mix::est_tokens(user), out_tokens: mix::est_tokens(&text), usage_known: true, text, cost: None, cached: false })
    }
}

const GOOD_1A: &str = "The rain fell and the wind rose, so she ran home, but the door was shut and she knocked twice.";
const GOOD_1B: &str = "The rain fell, and the wind rose as she ran home; the door was shut, and she knocked twice.";
const GOOD_3: &str = "It was 5 miles, and the cart broke, so they walked on while the sky was dark and night came fast.";
const BAD_3: &str = "It was 6 miles, and the cart broke, so they walked on while the sky was dark and night came fast.";

fn review_fake() -> Fake<impl FnMut(&str, &str) -> String> {
    Fake {
        f: |key: &str, user: &str| -> String {
            match key {
                // Candidate 1 (light): a good first island, a number changed in the second.
                "review:0:0" => format!("<p id=\"1\">{GOOD_1A}</p><p id=\"3\">{BAD_3}</p>"),
                "review:0:1" => format!("<p id=\"1\">{GOOD_1B}</p><p id=\"3\">{GOOD_3}</p>"),
                // The judge objects to the semicolon version only.
                k if k.starts_with("judge:") => {
                    if user.contains("as she ran home;") {
                        r#"{"keeps_meaning": false, "issues": [{"kind": "chronology", "note": "the running and the wind now happen together"}]}"#.into()
                    } else {
                        r#"{"keeps_meaning": true, "issues": []}"#.into()
                    }
                }
                k => panic!("unexpected request {k}"),
            }
        },
        keys: Vec::new(),
    }
}

fn review_preset() -> Preset {
    let mut p = preset();
    p.mix.mode = deck_core::preset::Mode::Review;
    p.mix.candidates = 2;
    p
}

#[test]
fn review_ranks_candidates_judges_them_and_keeps_refusals() {
    let mut fake = review_fake();
    let out = review_with(CHAPTER, &lex(), &Config::default(), &review_preset(), &RunOptions::default(), Some(&mut fake)).unwrap();
    let set = &out.patches;
    let ids: Vec<&str> = set.patches.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["1.1", "1.2", "2.1"], "{:?}", set.rejected);
    // Each patch addresses its island's text exactly.
    for p in &set.patches {
        assert_eq!(&CHAPTER[p.span[0]..p.span[1]], p.expected);
        assert!(p.objective_delta < 0.0);
    }
    // The changed number was refused, with the reason.
    assert!(set.rejected.iter().any(|r| r.island == 2 && r.approach == "light" && r.reasons.iter().any(|x| x.contains("numbers"))));
    // The judge read both of island 1's candidates and island 2's one.
    let judged: Vec<bool> = set.patches.iter().map(|p| p.judge.as_ref().unwrap().keeps_meaning).collect();
    assert_eq!(judged.iter().filter(|k| !**k).count(), 1);
    assert_eq!(fake.keys.iter().filter(|k| k.starts_with("judge:")).count(), 3);
    assert_eq!(out.actual.calls, 5);
    // A dry run makes no calls and estimates candidates and the judge.
    let dry = review_with(CHAPTER, &lex(), &Config::default(), &review_preset(), &RunOptions { dry_run: true, ..Default::default() }, None).unwrap();
    assert!(dry.patches.patches.is_empty() && dry.calls.is_empty());
    assert_eq!(dry.estimate.calls, 2 + 2 * 2);
}

#[test]
fn apply_splices_accepted_patches_and_refuses_bad_requests() {
    let mut fake = review_fake();
    let out = review_with(CHAPTER, &lex(), &Config::default(), &review_preset(), &RunOptions::default(), Some(&mut fake)).unwrap();
    let set = &out.patches;
    let best1 = set.patches.iter().find(|p| p.id == "1.1").unwrap().replacement.clone();
    let accept = |ids: &[&str]| -> Vec<String> { ids.iter().map(|s| s.to_string()).collect() };
    let done = review::apply(CHAPTER, &lex(), &Config::default(), set, &accept(&["1.1", "2.1"])).unwrap();
    assert!(done.text.contains(&best1) && done.text.contains(GOOD_3));
    assert_eq!(done.report.applied, vec!["1.1", "2.1"]);
    assert!(done.report.objective_after < done.report.objective_before);
    // "*" takes every island's best.
    let all = review::apply(CHAPTER, &lex(), &Config::default(), set, &accept(&["*"])).unwrap();
    assert_eq!(all.text, done.text);
    // Nothing accepted: the transformed text unchanged.
    let none = review::apply(CHAPTER, &lex(), &Config::default(), set, &[]).unwrap();
    assert!(none.report.applied.is_empty());
    // Two alternatives for one passage, an unknown id, or a changed chapter: refused.
    assert!(review::apply(CHAPTER, &lex(), &Config::default(), set, &accept(&["1.1", "1.2"])).unwrap_err().contains("alternatives"));
    assert!(review::apply(CHAPTER, &lex(), &Config::default(), set, &accept(&["9.1"])).unwrap_err().contains("no patch"));
    let edited = CHAPTER.replace("cold room", "cold kitchen");
    assert!(review::apply(&edited, &lex(), &Config::default(), set, &accept(&["1.1"])).unwrap_err().contains("changed"));
    // A patch set survives a round trip through JSON.
    let back: review::PatchSet = serde_json::from_str(&serde_json::to_string(set).unwrap()).unwrap();
    assert_eq!(review::apply(CHAPTER, &lex(), &Config::default(), &back, &accept(&["*"])).unwrap().text, done.text);
}

#[test]
fn oneshot_judge_drops_a_passage_that_changes_meaning() {
    let mut p = preset();
    p.mix.judge = Some(true);
    let mut fake = Fake {
        f: |key: &str, _user: &str| -> String {
            match key {
                "0" => format!("<p id=\"1\">{GOOD_1A}</p><p id=\"3\">{GOOD_3}</p>"),
                // The judge refuses island 1 only.
                "judge:1" => r#"{"keeps_meaning": false, "issues": [{"kind": "chronology", "note": "order changed"}]}"#.into(),
                "judge:2" => r#"{"keeps_meaning": true, "issues": []}"#.into(),
                k => panic!("unexpected request {k}"),
            }
        },
        keys: Vec::new(),
    };
    let out = oneshot_with(CHAPTER, &lex(), &Config::default(), &p, &RunOptions::default(), Some(&mut fake)).unwrap();
    // Together the two overshoot, so only the first is kept at first; the judge refuses it, and
    // the second, re-checked alone, now passes and is judged in its turn.
    let f1 = &out.report.islands[0];
    assert!(!out.text.contains(GOOD_1A) && out.text.contains(GOOD_3), "{}\n{:?}", out.text, out.report.islands);
    assert_eq!(f1.fate, "reverted");
    assert!(f1.reasons.iter().any(|r| r.contains("chronology")), "{:?}", f1.reasons);
    assert_eq!(out.report.islands[1].fate, "kept");
    assert_eq!(fake.keys, vec!["0", "judge:1", "judge:2"]);
    assert!(out.report.judge.starts_with("on"));
}

/// ¶1 has a doubled space; ¶3 is ¶1 already tidied. ¶2 has a phrase whose replacement needs an
/// a/an repair.
const TWIN: &str = "\
The rain fell.  The wind rose. She ran home. The door was shut. She knocked twice.

He waited by a very old stone gate for a long time, watching the road and thinking about the long winter that was coming down the valley.

The rain fell. The wind rose. She ran home. The door was shut. She knocked twice.

She stood at the window of the cold room for most of the night, listening to the storm and wondering whether anyone would come for them at all.
";

fn twin_review() -> review::PatchSet {
    let mut p = review_preset();
    // A phrase map whose edit needs an a/an repair after it.
    p.transforms.enable = vec!["lex.phrase_map".into()];
    p.transforms.phrase_map = vec![deck_core::transform::PhraseEntry { find: "very old".into(), replace: "old".into(), force: false, pos: None, dialogue: false }];
    let mut fake = Fake { f: |_k: &str, _u: &str| -> String { format!("<p id=\"1\">{GOOD_1A}</p><p id=\"3\">{GOOD_3}</p>") }, keys: Vec::new() };
    review_with(TWIN, &lex(), &Config::default(), &p, &RunOptions::default(), Some(&mut fake)).unwrap().patches
}

#[test]
fn apply_never_moves_a_patch_onto_a_lookalike_passage() {
    let set = twin_review();
    let p1 = set.patches.iter().find(|p| p.island == 1 && p.rank == 1).expect("a patch for ¶1");
    let accept = |ids: &[&str]| -> Vec<String> { ids.iter().map(|s| s.to_string()).collect() };
    // Without the whitespace fix ¶1 no longer reads as the patch expects; ¶3 does, but is not its
    // passage. The patch is skipped and ¶3 left alone.
    let out = review::apply(TWIN, &lex(), &Config::default(), &set, &accept(&["T:lex.phrase_map", &p1.id])).unwrap();
    assert!(out.report.applied.is_empty(), "{:?}", out.report);
    assert!(out.report.skipped.contains_key(&p1.id));
    assert_eq!(out.text.matches("The rain fell. The wind rose.").count(), 1, "{}", out.text);
    // With every transform, it lands on ¶1, and the objective moves by what review promised.
    let all = review::apply(TWIN, &lex(), &Config::default(), &set, &accept(&["T:*", &p1.id])).unwrap();
    assert_eq!(all.report.applied, vec![p1.id.clone()]);
    assert!(all.text.starts_with(GOOD_1A), "{}", all.text);
    let moved = all.report.objective_after - all.report.objective_before;
    assert!((moved - p1.objective_delta).abs() < 2e-3, "{moved} against {}", p1.objective_delta);
}

#[test]
fn automatic_repairs_ride_with_their_rule() {
    let set = twin_review();
    let ids: Vec<&str> = set.transforms.iter().map(|t| t.id.as_str()).collect();
    assert!(ids.contains(&"T:lex.phrase_map") && !ids.iter().any(|i| i.contains("repair")), "{ids:?}");
    let accept = |ids: &[&str]| -> Vec<String> { ids.iter().map(|s| s.to_string()).collect() };
    // Only the intensifier rule: its a/an repair runs with it.
    let out = review::apply(TWIN, &lex(), &Config::default(), &set, &accept(&["T:lex.phrase_map"])).unwrap();
    assert!(out.text.contains("by an old stone gate") && out.text.contains("fell.  The"), "{}", out.text);
    // Every transform.
    let out = review::apply(TWIN, &lex(), &Config::default(), &set, &accept(&["T:*"])).unwrap();
    assert!(out.text.contains("by an old stone gate") && !out.text.contains("fell.  The"));
    // None: nothing runs, the chapter is unchanged.
    let out = review::apply(TWIN, &lex(), &Config::default(), &set, &[]).unwrap();
    assert_eq!(out.text, TWIN);
}

#[test]
fn a_tampered_patch_set_is_refused() {
    let set = twin_review();
    let accept: Vec<String> = Vec::new();
    // A transform list that hides what the preset does.
    let mut t = set.clone();
    t.transforms.clear();
    assert!(review::apply(TWIN, &lex(), &Config::default(), &t, &accept).unwrap_err().contains("transform list"));
    // The same id twice.
    let mut t = set.clone();
    let mut dup = t.patches[0].clone();
    dup.replacement = "Something else entirely.".into();
    t.patches.push(dup);
    assert!(review::apply(TWIN, &lex(), &Config::default(), &t, &accept).unwrap_err().contains("twice"));
    // A transform entry whose rule is swapped for another's (id and count left alone).
    let mut t = set.clone();
    assert!(t.transforms.len() >= 2, "{:?}", t.transforms);
    t.transforms[1].rule = t.transforms[0].rule.clone();
    assert!(review::apply(TWIN, &lex(), &Config::default(), &t, &accept).unwrap_err().contains("transform list"));
    // A patch that claims another island, or whose paragraph lengths do not fit.
    let mut t = set.clone();
    t.patches[0].paras = [2, 2];
    assert!(review::apply(TWIN, &lex(), &Config::default(), &t, &accept).unwrap_err().contains("paragraphs"));
    let mut t = set.clone();
    t.patches[0].para_lens = vec![1, 2, 3];
    assert!(review::apply(TWIN, &lex(), &Config::default(), &t, &accept).is_err());
    let mut t = set.clone();
    if let Some(n) = t.patches[0].para_lens.first_mut() {
        *n += 1;
    }
    assert!(review::apply(TWIN, &lex(), &Config::default(), &t, &accept).is_err());
    // Paragraph lengths that overflow, or a replacement that empties its passage.
    let mut t = set.clone();
    assert_eq!(t.patches[0].para_lens.len(), 1);
    t.patches[0].para_lens[0] = usize::MAX;
    assert!(review::apply(TWIN, &lex(), &Config::default(), &t, &accept).unwrap_err().contains("paragraph lengths"));
    let mut t = set.clone();
    t.patches[0].replacement = "   ".into();
    t.patches[0].para_lens = Vec::new();
    assert!(review::apply(TWIN, &lex(), &Config::default(), &t, &accept).unwrap_err().contains("empty"));
    // A score too large to add up.
    let mut t = set.clone();
    t.patches[0].objective_delta = 1e300;
    assert!(review::apply(TWIN, &lex(), &Config::default(), &t, &accept).is_err());
    // An empty passage (an insertion), or one that is not at its place.
    let mut t = set.clone();
    t.patches[0].expected = String::new();
    t.patches[0].span = [0, 0];
    assert!(review::apply(TWIN, &lex(), &Config::default(), &t, &accept).is_err());
}

#[test]
fn a_zero_cap_sends_nothing_even_at_zero_prices() {
    // Prices of nothing would make every reservation free: the cap of nothing still holds.
    struct Never(usize);
    impl Provider for Never {
        fn complete(&mut self, _k: &str, _s: &str, _u: &str, _m: usize) -> Result<Completion, CallError> {
            self.0 += 1;
            Err(CallError { message: "should not be called".into(), fatal: false, billed: provider::Billed::No })
        }
    }
    let mut p = review_preset();
    p.mix.max_cost = Some(0.0);
    p.provider.price_in_per_mtok = Some(0.0);
    p.provider.price_out_per_mtok = Some(0.0);
    let mut n = Never(0);
    let out = review_with(CHAPTER, &lex(), &Config::default(), &p, &RunOptions::default(), Some(&mut n)).unwrap();
    assert_eq!(n.0, 0);
    assert!(out.patches.patches.is_empty());
    assert!(out.patches.warnings.iter().any(|w| w.contains("max_cost is 0")), "{:?}", out.patches.warnings);
}

#[test]
fn a_cap_with_prices_of_nothing_sends_nothing() {
    struct Never(usize);
    impl Provider for Never {
        fn complete(&mut self, _k: &str, _s: &str, _u: &str, _m: usize) -> Result<Completion, CallError> {
            self.0 += 1;
            Err(CallError { message: "should not be called".into(), fatal: false, billed: provider::Billed::No })
        }
    }
    let mut p = review_preset();
    p.mix.max_cost = Some(0.01);
    p.provider.price_in_per_mtok = Some(0.0);
    p.provider.price_out_per_mtok = Some(0.0);
    let mut n = Never(0);
    let out = review_with(CHAPTER, &lex(), &Config::default(), &p, &RunOptions::default(), Some(&mut n)).unwrap();
    assert_eq!(n.0, 0);
    assert!(out.patches.warnings.iter().any(|w| w.contains("prices are 0")), "{:?}", out.patches.warnings);
}

#[test]
fn cached_replies_are_served_after_the_cap() {
    // A cache that already holds every reply, and a cap of one call: all of them still come back.
    struct Cache(Vec<String>);
    impl Provider for Cache {
        fn complete(&mut self, key: &str, _s: &str, _u: &str, _m: usize) -> Result<Completion, CallError> {
            self.0.push(key.to_string());
            Err(CallError { message: "network".into(), fatal: false, billed: provider::Billed::No })
        }
        fn peek(&mut self, key: &str, _s: &str, user: &str, _m: usize) -> Option<Completion> {
            let mut f = review_fake();
            Some(Completion { text: (f.f)(key, user), in_tokens: 10, out_tokens: 10, usage_known: true, cost: None, cached: true })
        }
    }
    let mut p = review_preset();
    p.mix.max_cost = Some(0.0);
    let mut c = Cache(Vec::new());
    let out = review_with(CHAPTER, &lex(), &Config::default(), &p, &RunOptions::default(), Some(&mut c)).unwrap();
    assert!(c.0.is_empty(), "nothing should go out: {:?}", c.0);
    assert!(!out.patches.patches.is_empty());
    assert_eq!((out.actual.calls, out.actual.in_tokens), (0, 0));
    assert!(out.actual.cached > 0);
}
