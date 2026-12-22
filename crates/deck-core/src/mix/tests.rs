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
    assert!(f1.reasons.iter().any(|r| r.ends_with("numbers changed (5 → 6)")), "{:?}", f1.reasons);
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
    assert_eq!(quantities("It was 5 miles at 3:15, then 2.5."), vec!["5", "3:15", "2.5"]);
    // Signs and order matter.
    assert_ne!(quantities("It fell to −5 degrees."), quantities("It fell to 5 degrees."));
    assert_ne!(quantities("She paid 20 and received 5."), quantities("She paid 5 and received 20."));
    assert_eq!(quantities("Pages 3-5."), vec!["3", "5"]);
    assert_eq!(quantities("Half: ½."), vec!["½"]);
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
    assert_ne!(quantities("It was .5 of it."), quantities("It was 5 of it."));
    assert_ne!(quantities("Up 5% today."), quantities("Up 5 today."));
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
    let call = |cost: Option<f64>| CallLog { batch: 0, round: 0, ok: true, cached: false, billed: true, in_tokens: 100, out_tokens: 50, cost, error: None, reply_problems: BTreeMap::new() };
    let both = p.report(&mini(), &BTreeMap::new(), Vec::new(), vec![call(Some(0.01)), call(Some(0.02))], false);
    assert_eq!(both.actual.cost, Some(0.03));
    let partial = p.report(&mini(), &BTreeMap::new(), Vec::new(), vec![call(Some(0.01)), call(None)], false);
    assert_eq!(partial.actual.cost, None, "an unpriced billed call makes the total unknown");
    // A billed failure (a truncated reply, no prices) counts as a call and makes the cost unknown;
    // a cached reply's tokens are not billed usage.
    let failed = CallLog { ok: false, error: Some("truncated".into()), cost: None, ..call(None) };
    let cached = CallLog { cached: true, billed: false, ..call(None) };
    let u = p.actual_usage(&[failed, cached]);
    assert_eq!((u.calls, u.cached, u.in_tokens, u.cost), (1, 1, 100, None));
    let unsent = CallLog { ok: false, billed: false, in_tokens: 0, out_tokens: 0, error: Some("max_calls reached".into()), ..call(None) };
    assert_eq!(p.actual_usage(&[unsent]).calls, 0);
}

/// A profile of long-sentenced prose, built with the default configuration.
fn long_profile() -> crate::profile::Profile {
    let lex = mini();
    let mut cfg = Config::default();
    cfg.include_samples = true;
    let long = "He waited by the old stone gate for a long time, watching the road and thinking about the long winter that was coming down the valley. She stood at the window of the cold room for most of the night, listening to the storm and wondering whether anyone would come for them at all.\n\n".repeat(6);
    let r = crate::analyze(&long, &lex, &cfg).unwrap();
    crate::profile::build("long", &[("a".into(), &r)]).unwrap()
}

fn profile_preset() -> Preset {
    let mut p = preset(0.0);
    p.targets = vec![Target { signal: "sentence.length".into(), kind: TargetKind::Profile, profile: Some("long".into()), ..Target::default() }];
    p
}

#[test]
fn a_profile_target_aims_at_the_profile_and_keeps_its_envelope() {
    let lex = mini();
    let profiles: BTreeMap<String, Profile> = [("long".to_string(), long_profile())].into();
    let p = plan_with(CHAPTER, &lex, &Config::default(), &profile_preset(), &profiles).unwrap();
    let t = &p.targets[0];
    // The profile's sentences are longer than this chapter's: the target pushes up.
    assert!(t.delta > 0.0 && t.center > t.original, "{t:?}");
    // The centre is the profile's mean of windows, like the chapter's own location.
    assert_eq!(t.center, profiles["long"].signals["sentence.length"]["all"].mean.unwrap());
    assert!(t.envelope.is_some());
    // Every paragraph is shorter-sentenced than the profile, so each is flagged as low, and the
    // brief names the profile.
    let notes: Vec<&String> = p.islands.iter().flat_map(|i| &i.notes).collect();
    assert!(notes.iter().any(|n| n.contains("¶1") && n.ends_with("is low")), "{notes:?}");
    assert!(!notes.iter().any(|n| n.ends_with("is high")), "{notes:?}");
    assert!(p.brief.contains("the profile's typical value") && p.brief.contains("natural variation"), "{}", p.brief);
    let report = p.report(&lex, &BTreeMap::new(), Vec::new(), Vec::new(), true);
    assert!(report.targets[0].envelope.is_some());
    assert!(report.objective["post_transform"].envelope >= 0.0);
    // The profile must be loaded, and built with the same configuration.
    assert!(plan(CHAPTER, &lex, &Config::default(), &profile_preset()).err().unwrap().contains("not loaded"));
    let other = Config { window_words: 6, ..Config::default() };
    assert!(plan_with(CHAPTER, &lex, &other, &profile_preset(), &profiles).err().unwrap().contains("configuration"));
}

fn curve_preset(points: &[(&str, f64)]) -> Preset {
    let mut p = preset(0.0);
    p.targets = vec![Target {
        signal: "sentence.length".into(),
        kind: TargetKind::Curve,
        points: points.iter().map(|(at, d)| crate::preset::CurvePoint { at: at.to_string(), delta: *d }).collect(),
        ..Target::default()
    }];
    p
}

#[test]
fn a_curve_asks_for_different_moves_along_the_chapter() {
    // Longer sentences at the start, shorter at the end.
    let p = plan(CHAPTER, &mini(), &Config::default(), &curve_preset(&[("start", 2.0), ("end", -2.0)])).unwrap();
    let t = &p.targets[0];
    assert!(t.is_curve() && t.delta == 0.0);
    assert!(t.center_at(0.0) > t.original && t.center_at(1.0) < t.original);
    assert!((t.center_at(0.5) - t.original).abs() < 1e-6);
    // The short first paragraph is too low; the long last one too high.
    let notes: Vec<&String> = p.islands.iter().flat_map(|i| &i.notes).collect();
    assert!(notes.iter().any(|n| n.starts_with("¶1:") && n.ends_with("is low")), "{notes:?}");
    // (A long sentence now counts in every stretch it covers, so the short middle paragraph sits
    // above the falling curve too and may join the run.)
    assert!(notes.iter().any(|n| (n.contains("¶4") || n.contains("–4")) && n.ends_with("is high")), "{notes:?}");
    assert!(p.brief.contains("varies along the chapter") && p.brief.contains("Lengthen") && p.brief.contains("Shorten"), "{}", p.brief);
    assert!(!p.met);
    // A flat curve at the chapter's own level is judged stretch by stretch, so this chapter's
    // swings between short and long paragraphs still miss it.
    let flat = plan(CHAPTER, &mini(), &Config::default(), &curve_preset(&[("start", 0.0)])).unwrap();
    assert!(target_loss(&flat.report_post, &flat.targets[0]).is_some_and(|l| l > 0.0));
}

#[test]
fn curve_points_resolve_by_paragraph_and_scene() {
    let src = "One two three four five six. Seven eight nine ten.\n\nEleven twelve thirteen fourteen fifteen.\n\n* * *\n\nSixteen seventeen eighteen nineteen twenty.\n";
    let doc = text::parse(src, crate::text::QuoteStyle::Double);
    let none = TransformOutput { text: src.to_string(), rules: Vec::new() };
    let f2 = at_frac("¶2", &doc, &none).unwrap();
    let s2 = at_frac("scene 2", &doc, &none).unwrap();
    assert!(0.0 < f2 && f2 < s2 && s2 < 1.0, "{f2} {s2}");
    assert!(at_frac("¶9", &doc, &none).unwrap_err().contains("paragraphs"));
    assert!(at_frac("scene 5", &doc, &none).unwrap_err().contains("scene 5"));
    // A transform that shortens the first paragraph carries scene 2's point with it.
    let cut = src.replacen("One two three four five six. ", "", 1);
    let shortened = TransformOutput {
        text: cut.clone(),
        rules: vec![crate::transform::RuleLog {
            rule: "test",
            applied: 1,
            edits: vec![crate::transform::Edit { rule: "test", span: [0, 29], before: src[..29].to_string(), after: String::new() }],
            skipped: Vec::new(),
        }],
    };
    let s2_after = at_frac("scene 2", &doc, &shortened).unwrap();
    let scene2_start = cut.find("Sixteen").unwrap() as f64 / cut.len() as f64;
    assert!((s2_after - scene2_start).abs() < 1e-9, "{s2_after} {scene2_start}");
    // A position inside an edited stretch goes to its start.
    assert_eq!(map_through(10, &shortened), 0);
}

#[test]
fn curve_points_at_the_same_place_must_agree() {
    let e = plan(CHAPTER, &mini(), &Config::default(), &curve_preset(&[("start", -1.0), ("0", 1.0)])).err().unwrap();
    assert!(e.contains("same place"), "{e}");
    assert!(plan(CHAPTER, &mini(), &Config::default(), &curve_preset(&[("start", 1.0), ("0", 1.0), ("end", 0.0)])).is_ok());
}

/// A profile whose sentences vary a lot, around about 15 words.
fn varied_profile() -> crate::profile::Profile {
    let lex = mini();
    let mut cfg = Config::default();
    cfg.include_samples = true;
    let mut text = String::new();
    for i in 0..30 {
        let n = if i % 2 == 0 { 6 } else { 24 };
        let words: Vec<&str> = std::iter::repeat_n("word", n).collect();
        text.push_str(&format!("The {}.\n\n", words.join(" ")));
    }
    let r = crate::analyze(&text, &lex, &cfg).unwrap();
    crate::profile::build("varied", &[("a".into(), &r)]).unwrap()
}

#[test]
fn a_flat_chapter_is_far_from_a_varied_profiles_envelope() {
    let lex = mini();
    let profiles: BTreeMap<String, Profile> = [("varied".to_string(), varied_profile())].into();
    let mut pr = profile_preset();
    pr.targets[0].profile = Some("varied".into());
    // Every sentence the same length, at the profile's average.
    let flat: String = (0..30).map(|_| format!("The {}.\n\n", vec!["word"; 15].join(" "))).collect();
    // The flat chapter has no spread of its own, but a profile target needs only the profile's.
    let p = plan_with(&flat, &lex, &Config::default(), &pr, &profiles).unwrap();
    let t = &p.targets[0];
    let env = envelope_loss(&p.report_post, t);
    assert!(env > 5.0, "a flat chapter must score far from a varied envelope, got {env}");
    assert!(!target_met(&p.report_post, t));
    // In the band on average, but too even: the plan asks for more variation.
    assert!(p.brief.contains("too even"), "{}", p.brief);
    assert!(p.islands.iter().flat_map(|i| &i.notes).any(|n| n.ends_with("too even")));
}

#[test]
fn the_gate_judges_a_curve_island_by_its_own_direction() {
    let mut pr = curve_preset(&[("start", 2.0), ("end", -2.0)]);
    pr.mix.auto_full_frac = 1.0;
    let p = plan(CHAPTER, &mini(), &Config::default(), &pr).unwrap();
    let lex = mini();
    let isl = p.islands.iter().find(|i| i.paras[0] <= 3 && i.paras[1] >= 3).expect("the last paragraph is in an island");
    let last = isl.id;
    // The island's other paragraphs come back unchanged.
    let whole = |text: &str| -> Rewrite { (isl.paras[0]..=isl.paras[1]).map(|pi| (pi, if pi == 3 { text.to_string() } else { p.para_text(pi).to_string() })).collect() };
    let rw = |_: usize, text: &str| whole(text);
    // Shortening the last paragraph's sentence is the right way here.
    let mut cands = BTreeMap::new();
    cands.insert(last, rw(3, "She stood at the window of the cold room. It was most of the night. She listened to the storm. She wondered whether anyone would come for them at all."));
    let (accepted, fates) = p.gate(&lex, &BTreeMap::new(), &cands);
    assert!(accepted.contains_key(&last), "{:?}", fates);
    // Lengthening it instead goes away from the curve.
    let mut cands = BTreeMap::new();
    cands.insert(last, rw(3, "She stood at the window of the cold room for most of the long night, listening to the storm on the glass and wondering, as the fire died, whether anyone would come for them at all."));
    let (accepted, fates) = p.gate(&lex, &BTreeMap::new(), &cands);
    assert!(!accepted.contains_key(&last));
    assert!(fates[0].reasons.iter().any(|r| r.contains("away from its curve") || r.contains("did not move")), "{:?}", fates[0].reasons);
}

#[test]
fn removing_every_measurement_of_a_stretch_is_vetoed() {
    let p = plan(CHAPTER, &mini(), &Config::default(), &curve_preset(&[("start", 2.0), ("end", -2.0)])).unwrap();
    let before = p.report_post.clone();
    assert!(p.lost_measurement(&before, &before).is_none());
    // Drop the samples in the first tenth of the chapter.
    let mut after = before.clone();
    let cut = p.post.len() / 10;
    for sig in after.signals.values_mut() {
        for series in sig.streams.values_mut() {
            series.samples.retain(|s| s.span[0] > cut);
        }
    }
    let lost = p.lost_measurement(&before, &after).expect("a stretch lost its samples");
    assert!(lost.contains("stretch"), "{lost}");
}

#[test]
fn measurements_after_a_longer_island_are_placed_back() {
    let p = plan_for(1.0);
    let lex = mini();
    // The first island grows; everything after it shifts in the assembled text.
    let chosen: BTreeMap<usize, Rewrite> = [(0, rw(0, "The rain fell and the wind rose, so she ran home through the dark, but the door was shut and she knocked twice."))].into();
    let (text, _) = p.assemble(&chosen);
    let raw = p.analyze_text(&text, &lex);
    let framed = p.framed(&raw, &chosen);
    assert_eq!(framed.document.bytes, p.post.len());
    // The last sentence ends where it ends in the transformed text.
    let last = |r: &Report| r.signals["sentence.length"].streams["all"].samples.last().unwrap().span[1];
    assert_eq!(last(&framed), last(&p.report_post));
    assert!(last(&raw) > last(&p.report_post));
}

#[test]
fn one_sample_has_no_spread_and_flat_runs_no_autocorrelation() {
    let lex = mini();
    let profiles: BTreeMap<String, Profile> = [("varied".to_string(), varied_profile())].into();
    let mut pr = profile_preset();
    pr.targets[0].profile = Some("varied".into());
    let p = plan_with(CHAPTER, &lex, &Config::default(), &pr, &profiles).unwrap();
    let t = &p.targets[0];
    // A chapter of one 15-word sentence: no spread, so far from a varied envelope.
    let one = crate::analyze("The word word word word word word word word word word word word word word.\n", &lex, &p.cfg).unwrap();
    assert!(envelope_loss(&one, t) > 5.0, "{}", envelope_loss(&one, t));
    // Identical values that floating point does not add up exactly have no autocorrelation.
    let s = |i: usize| crate::analysis::Sample { span: [i * 10, i * 10 + 10], sentences: [0, 0], paragraphs: [0, 0], scene: 0, value: Some(0.1), n: 1, coverage: None };
    let v: Vec<crate::analysis::Sample> = (0..7).map(s).collect();
    assert_eq!(profile::ac1(&[profile::disjoint(&v)]), None);
}

#[test]
fn envelope_weight_zero_turns_the_envelope_off() {
    let lex = mini();
    let profiles: BTreeMap<String, Profile> = [("varied".to_string(), varied_profile())].into();
    let mut pr = profile_preset();
    pr.targets[0].profile = Some("varied".into());
    pr.mix.envelope_weight = 0.0;
    let flat: String = (0..30).map(|_| format!("The {}.\n\n", vec!["word"; 15].join(" "))).collect();
    let p = plan_with(&flat, &lex, &Config::default(), &pr, &profiles).unwrap();
    // In range and nothing else asked: met, nothing sent, no "too even".
    assert!(p.targets[0].envelope.is_none());
    assert!(p.met && p.islands.is_empty(), "{}", p.brief);
}

#[test]
fn a_skewed_profile_band_keeps_room_on_both_sides() {
    let lex = mini();
    let mut cfg = Config::default();
    cfg.include_samples = true;
    // Mostly short sentences with a few very long ones: the mean sits above p75.
    let mut text = String::new();
    for i in 0..40 {
        let n = if i % 10 == 0 { 60 } else { 8 };
        text.push_str(&format!("The {}.\n\n", vec!["word"; n].join(" ")));
    }
    let r = crate::analyze(&text, &lex, &cfg).unwrap();
    let prof = crate::profile::build("skew", &[("a".into(), &r)]).unwrap();
    let st = &prof.signals["sentence.length"]["all"];
    assert!(st.mean.unwrap() > st.p75.unwrap(), "{st:?}");
    let profiles: BTreeMap<String, Profile> = [("skew".to_string(), prof)].into();
    let mut pr = profile_preset();
    pr.targets[0].profile = Some("skew".into());
    // The profile's own text meets its own profile.
    let p = plan_with(&text, &lex, &Config::default(), &pr, &profiles).unwrap();
    let t = &p.targets[0];
    assert!(t.hi > 0.0 && t.lo > 0.0, "{t:?}");
    assert_eq!(outside(location(&p.report_post, &t.signal, t.stream).unwrap(), t), 0.0);
}

#[test]
fn framing_an_unchanged_chapter_changes_nothing() {
    let mut pr = curve_preset(&[("start", 2.0), ("end", -2.0)]);
    pr.mix.auto_full_frac = 1.0;
    let p = plan(CHAPTER, &mini(), &Config::default(), &pr).unwrap();
    // Every island "rewritten" to its own text: the assembly is the transformed text.
    let same: BTreeMap<usize, Rewrite> = p.islands.iter().map(|i| (i.id, (i.paras[0]..=i.paras[1]).map(|pi| (pi, p.para_text(pi).to_string())).collect())).collect();
    let f = p.framed(&p.report_post, &same);
    let spans = |r: &Report| -> Vec<[usize; 2]> { r.signals.values().flat_map(|s| s.streams.values()).flat_map(|s| s.samples.iter().map(|x| x.span)).collect() };
    assert_eq!(spans(&f), spans(&p.report_post));
    assert_eq!(p.objective_of(&f, &BTreeMap::new()), p.baseline_objective());
}

#[test]
fn an_unchanged_paragraph_inside_a_growing_island_stays_put() {
    let mut pr = preset(1.0);
    pr.mix.scope = crate::preset::Scope::Full;
    let p = plan(CHAPTER, &mini(), &Config::default(), &pr).unwrap();
    assert_eq!(p.islands[0].paras, [0, 3]);
    // Only the first paragraph grows; the second is returned as it was.
    let mut rw: Rewrite = (0..=3).map(|pi| (pi, p.para_text(pi).to_string())).collect();
    rw.insert(0, "The rain fell and the wind rose, so she ran home through the long dark, but the door was shut and she knocked twice.".into());
    let chosen: BTreeMap<usize, Rewrite> = [(0, rw)].into();
    let (text, _) = p.assemble(&chosen);
    let f = p.framed(&p.analyze_text(&text, &mini()), &chosen);
    let in_para = |r: &Report, pi: usize| -> Vec<[usize; 2]> {
        let (a, b) = p.doc.paragraphs[pi].span;
        r.signals["sentence.length"].streams["all"].samples.iter().map(|s| s.span).filter(|s| s[0] >= a && s[1] <= b).collect()
    };
    assert!(!in_para(&p.report_post, 1).is_empty());
    assert_eq!(in_para(&f, 1), in_para(&p.report_post, 1));
}

#[test]
fn a_sample_still_touching_a_stretch_keeps_it_covered() {
    let p = plan(CHAPTER, &mini(), &Config::default(), &curve_preset(&[("start", 2.0), ("end", -2.0)])).unwrap();
    let mut after = p.report_post.clone();
    // Every sample in the first tenth stretched to end just past it (as if joined with the next):
    // its middle may leave the tenth, but it still covers it.
    let cut = p.post.len() / 10;
    for sig in after.signals.values_mut() {
        for series in sig.streams.values_mut() {
            for s in &mut series.samples {
                if s.span[0] < cut {
                    s.span[1] = s.span[1].max(3 * cut);
                }
            }
        }
    }
    assert!(p.lost_measurement(&p.report_post, &after).is_none());
}

#[test]
fn equally_flat_paragraphs_are_picked_across_the_chapter() {
    let pool: Vec<(usize, f64)> = (0..30).map(|i| (i, 0.0)).collect();
    let picked = pick_spread(pool, true);
    assert_eq!(picked.len(), 12);
    assert!(picked.first() == Some(&0) && *picked.last().unwrap() >= 25, "{picked:?}");
    // At most 40%, at least one.
    assert_eq!(pick_spread(vec![(0, 1.0), (1, 2.0), (2, 3.0)], true), vec![0]);
    assert_eq!(pick_spread(vec![(0, 1.0), (1, 2.0), (2, 3.0)], false), vec![2]);
}

#[test]
fn strictly_flatter_paragraphs_are_never_passed_over() {
    // Four tied and one uniquely flattest: the flattest must be among those picked.
    let picked = pick_spread(vec![(0, 1.0), (1, 1.0), (2, 1.0), (3, 1.0), (4, 0.0)], true);
    assert!(picked.contains(&4) && picked.len() == 2, "{picked:?}");
    let picked = pick_spread((0..9).map(|i| (i, 1.0)).chain([(9, 0.0)]).collect(), true);
    assert!(picked.contains(&9) && picked.len() == 4, "{picked:?}");
}


#[test]
fn splitting_a_line_of_dialogue_from_its_tag_is_checked() {
    let src = "\"Stop,\" he said. The rain fell on the road and the wind rose over the hill.\n\nShe ran home.\n";
    let p = plan(src, &mini(), &Config::default(), &preset(1.0)).unwrap();
    let mut fate = IslandFate::default();
    // Only re-spaced into two paragraphs: the attribution is lost, so the checks must see it.
    p.hard_checks(&mini(), 0, "\"Stop,\"\n\nhe said. The rain fell on the road and the wind rose over the hill.", &mut fate);
    assert!(!fate.reasons.is_empty(), "{fate:?}");
    let mut fate = IslandFate::default();
    p.hard_checks(&mini(), 0, "\"Stop,\" he said. The rain fell on the road and the wind rose over the hill.", &mut fate);
    assert!(fate.reasons.is_empty(), "{fate:?}");
}

#[test]
fn profile_figures_out_of_range_are_refused() {
    let lex = mini();
    let mut prof = long_profile();
    for streams in prof.signals.values_mut() {
        for st in streams.values_mut() {
            st.spike_rate = Some(1e200);
        }
    }
    let profiles: BTreeMap<String, Profile> = [("long".to_string(), prof)].into();
    let e = plan_with(CHAPTER, &lex, &Config::default(), &profile_preset(), &profiles).err().expect("refused");
    assert!(e.contains("out of range"), "{e}");
}

#[test]
fn a_patch_set_embeds_only_scoring_figures() {
    let lex = mini();
    let profiles: BTreeMap<String, Profile> = [("long".to_string(), long_profile())].into();
    let p = plan_with(CHAPTER, &lex, &Config::default(), &profile_preset(), &profiles).unwrap();
    let set = p.patch_set(&profiles, Vec::new(), Vec::new(), Vec::new());
    let snap = &set.profiles["long"];
    assert!(snap.chapters.is_empty() && snap.correlations.is_empty());
    assert_eq!(snap.signals.keys().collect::<Vec<_>>(), vec!["sentence.length"]);
    assert!(snap.signals.values().flat_map(|s| s.values()).all(|st| st.chapter_medians.is_empty()));
}

#[test]
fn spelled_out_numbers_are_checked() {
    let q = |s: &str| quantities(s);
    let same = |a: &str, b: &str| assert_eq!(q(a), q(b), "{a} / {b}");
    let differ = |a: &str, b: &str| assert_ne!(q(a), q(b), "{a} / {b}");
    differ("She took a third turn.", "She took another turn.");
    differ("Twelve ropes down each side.", "Ten ropes down each side.");
    differ("two towers and five gates", "five towers and two gates");
    differ("2 horses and three riders", "three horses and 2 riders");
    differ("three-fifths of the crew", "three-sixths of the crew");
    differ("two halves", "two");
    differ("twenty-one miles", "twenty miles");
    differ("the twenty-second day", "the twenty-third day");
    differ("the twenty-second day", "the twentieth day");
    differ("a six-foot wall", "a nine-foot wall");
    differ("in her thirties", "in her forties");
    differ("Mara's second try", "Mara's next try");
    differ("half the span", "the span");
    assert_eq!(q("All twenty-four of them, twice."), vec!["twenty", "four", "twice"]);
    assert_eq!(q("On the *second* turn, half the First span."), vec!["second", "half", "first"]);
    assert_eq!(q("the first span, three quarters full"), vec!["first", "three", "quarters"]);
    // Moments, pronouns and set phrases are not numbers.
    assert!(q("For a second, at first, one of them waited once.").is_empty());
    same("The second he opened the door, it rang.", "As he opened the door, it rang.");
    same("At that very second.", "At that second.");
    same("The very second he left.", "The second he left.");
    same("It gave her second thoughts.", "It gave her doubts.");
    same("Mara's second try", "her second try");
    same("They fought at close quarters, half-heartedly.", "They fought close up, reluctantly.");
    same("It was half open and third-rate.", "It was ajar and poor.");
    differ("a twenty-one-year-old", "a twenty-year-old");
    differ("a twenty-second-floor window", "a twenty-floor window");
    differ("a half-mile walk", "a mile walk");
    differ("at half past six", "at six");
    differ("She chose the first.", "She chose the second.");
    differ("the third-floor window", "the fourth-floor window");
    differ("James' second try", "James' next try");
    differ("two and a half miles", "two miles");
    differ("half those ropes", "those ropes");
    same("James' second try", "his second try");
    same("the girls’ first day", "their first day");
    same("Her first, lovely dress", "Her first dress");
    same("a quarter-hour", "a quarter hour");
    same("one-quarter", "a quarter");
    assert_eq!(q("one-quarter"), vec!["quarter"]);
    differ("a quarter past six", "a quarter to six");
    differ("an hour and a quarter later", "an hour later");
    same("one-third of it", "a third of it");
    same("one-and-a-half miles", "one and a half miles");
    same("The second he'd opened the door", "The moment he'd opened the door");
    same("The second those doors opened", "As soon as those doors opened");
    same("a half-open door", "an open door");
    same("the second-hand coat", "the old coat");
    // A neighbour across punctuation is no neighbour.
    same("He looked at her. \"Second time today,\" she said.", "He looked away. \"Second time today,\" she said.");
    same("What was she looking at? First, check the lock.", "What was she watching? First, check the lock.");
}

#[test]
fn a_changed_number_word_restores_only_its_paragraph() {
    let mut pr = preset(1.0);
    pr.mix.scope = crate::preset::Scope::Full;
    let p = plan(CHAPTER, &mini(), &Config::default(), &pr).unwrap();
    assert_eq!(p.islands.len(), 1);
    let mut r: Rewrite = (0..4).map(|pi| (pi, p.para_text(pi).to_string())).collect();
    r.insert(0, "The rain fell and the wind rose. She ran home. The door was shut. She knocked again.".into());
    r.insert(2, "It was 5 miles and the cart broke. They walked on. The sky was dark and night came fast.".into());
    let (kept, fates) = p.gate(&mini(), &BTreeMap::new(), &BTreeMap::from([(p.islands[0].id, r)]));
    assert_eq!(fates[0].fate, "kept", "{:?}", fates[0]);
    let text = p.assemble(&kept).0;
    assert!(text.contains("She knocked twice.") && !text.contains("knocked again"), "{text}");
    assert!(text.contains("It was 5 miles and the cart broke."), "{text}");
    let said = format!("{:?}", fates[0]);
    assert!(said.contains("numbers changed (twice → none)"), "{said}");
}

/// Two plain and two adjective-heavy paragraphs, with a tagger that knows their words.
fn adjective_plan(targets: Vec<Target>) -> Plan {
    let mut l = mini();
    l.set_tagger(crate::pos::Tagger::from_dict(&[
        ("old", "ADJ"), ("little", "ADJ"), ("red", "ADJ"), ("great", "ADJ"), ("man", "NOUN"), ("door", "NOUN"), ("house", "NOUN"),
        ("closed", "VERB"), ("walked", "VERB"), ("road", "NOUN"), ("the", "DET"), ("a", "DET"),
    ]));
    let plain = "The man closed the door. The man walked the road. The door closed. The man walked the house road.";
    let rich = "The little old man closed the great red door. The great old man walked the little red road house.";
    let src = format!("{plain}\n\n{rich}\n\n{plain}\n\n{rich}\n");
    let mut pr = preset(1.0);
    pr.targets = targets;
    plan(&src, &l, &Config { passage_words: 20, ..Config::default() }, &pr).unwrap()
}

#[test]
fn trimming_adjectives_protects_images() {
    let adj = |delta: f64| Target { signal: "orn.adj_density".into(), delta, ..Target::default() };
    let down = adjective_plan(vec![adj(-1.0)]).brief;
    assert!(down.contains("Use fewer adjectives") && down.contains(ADJECTIVE_CARE), "{down}");
    assert!(!down.contains("orn.adj_density"), "{down}");
    let up = adjective_plan(vec![adj(1.0)]).brief;
    assert!(up.contains("Use more adjectives") && !up.contains(ADJECTIVE_CARE), "{up}");
    assert!(!plan_for(1.0).brief.contains(ADJECTIVE_CARE));
    // Whenever the brief asks for fewer adjectives, the limits come with it: with another target
    // alongside, and along a curve that goes both ways.
    let both = adjective_plan(vec![adj(-1.0), Target { signal: "sentence.length".into(), delta: 1.0, ..Target::default() }]).brief;
    assert!(both.contains("Lengthen") && both.contains("Use fewer adjectives") && both.contains(ADJECTIVE_CARE), "{both}");
    let curve = Target {
        kind: TargetKind::Curve,
        points: [("start", 2.0), ("end", -2.0)].iter().map(|(at, d)| crate::preset::CurvePoint { at: at.to_string(), delta: *d }).collect(),
        ..adj(0.0)
    };
    let curve = adjective_plan(vec![curve]).brief;
    assert_eq!(curve.contains("Use fewer adjectives"), curve.contains(ADJECTIVE_CARE), "{curve}");
    assert!(curve.contains(ADJECTIVE_CARE), "{curve}");
}

#[test]
fn an_unreachable_adjective_target_is_not_stated() {
    let adj = |delta: f64| vec![Target { signal: "orn.adj_density".into(), delta, ..Target::default() }];
    let near = adjective_plan(adj(-0.6));
    assert!(near.targets[0].center > 0.0 && near.brief.contains("the target is about"), "{}", near.brief);
    let far = adjective_plan(adj(-50.0));
    assert!(far.targets[0].center <= 0.0 && !far.brief.contains("the target is about"), "{}", far.brief);
    assert!(far.brief.contains(ADJECTIVE_CARE));
}

#[test]
fn adjective_limits_follow_what_the_brief_asks() {
    let set = |v: &[i8]| v.iter().copied().collect::<BTreeSet<i8>>();
    let t = |need, pushes: &[i8]| trims_adjectives("orn.adj_density", need, &set(pushes));
    // A move is stated even when none of this target's paragraphs is flagged.
    assert!(t(Need::Move(-1.0), &[]) && !t(Need::Move(1.0), &[1]));
    assert!(t(Need::Vary, &[]) && t(Need::Tame, &[2]) && t(Need::Tame, &[-1, 1]) && !t(Need::Tame, &[1]));
    assert!(t(Need::Curve, &[-1, 1]) && !t(Need::Curve, &[1]) && !t(Need::Curve, &[]) && !t(Need::Nothing, &[]));
    assert!(!trims_adjectives("sentence.length", Need::Move(-1.0), &set(&[-1])));
}

#[test]
fn every_mixable_signal_has_its_own_advice_and_name() {
    let mut mixable = 0;
    for s in crate::catalogue::CATALOGUE.iter() {
        if !NOT_MONITORED.iter().any(|p| s.id.starts_with(p)) {
            assert_ne!(label(s.id), s.id, "{} has no plain name", s.id);
            for up in [true, false] {
                assert_ne!(advice(s.id, up), GENERIC_ADVICE, "{} has no advice", s.id);
            }
        }
        let mut pr = preset(1.0);
        pr.targets[0].signal = s.id.into();
        if pr.validate(true).is_ok() {
            mixable += 1;
            assert!(!NOT_MONITORED.iter().any(|p| s.id.starts_with(p)), "{} was not checked", s.id);
        }
    }
    assert!(mixable >= 25, "only {mixable} signals can be targets");
}
