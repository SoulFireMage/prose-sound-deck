//! Numeric fixtures: hand-calculated expected values for the P0 signals.

use super::*;
use crate::lexicon::tests::mini;
use crate::phon::parse_pron;

fn lex() -> Lexicon {
    let mut lx = mini();
    // Give the toy dictionary a realistic onset table for the alliteration fixtures.
    for c in ["S T R", "S P R", "T R", "S T", "S P", "S", "T", "K", "D", "B L", "B", "L", "R", "P", "P L", "G L"] {
        lx.legal_onsets.insert(parse_pron(c).unwrap().iter().map(|x| x.id).collect());
    }
    lx
}

fn cfg() -> Config {
    Config { streams: vec![Stream::All], smooth: 1, ..Config::default() }
}

fn values(r: &Report, id: &str, stream: &str) -> Vec<Option<f64>> {
    r.signals[id].streams[stream].samples.iter().map(|s| s.value).collect()
}

fn one(r: &Report, id: &str) -> Option<f64> {
    let v = values(r, id, "all");
    assert_eq!(v.len(), 1, "{id} should have exactly one sample, got {v:?}");
    v[0]
}

fn approx(a: Option<f64>, b: f64) {
    let a = a.expect("value should not be null");
    assert!((a - b).abs() < 1e-6, "expected {b}, got {a}");
}

#[test]
fn consonant_texture() {
    // black = B L AE1 K, cat = K AE1 T: consonants B L K K T; stops B K K T; sonorant L.
    let c = Config { window_words: 2, window_stride: 2, ..cfg() };
    let r = analyze("black cat", &lex(), &c).unwrap();
    approx(one(&r, "sound.hardness"), (4.0 - 1.0) / 5.0);
    approx(one(&r, "sound.stop_frac"), 0.8);
    approx(one(&r, "sound.sonorant_frac"), 0.2);
    approx(one(&r, "sound.fric_frac"), 0.0);
    approx(one(&r, "sound.sibilant_frac"), 0.0);
    let s = &r.signals["sound.hardness"].streams["all"].samples[0];
    assert_eq!(s.n, 5);
    assert_eq!(s.coverage.as_ref().unwrap()["dict"], 2);
}

#[test]
fn too_few_consonants_is_null_not_zero() {
    let c = Config { window_words: 2, window_stride: 2, ..cfg() };
    let r = analyze("a tree", &lex(), &c).unwrap(); // T R: 2 consonants < 4
    assert_eq!(one(&r, "sound.hardness"), None);
}

#[test]
fn assonance_distance_weighted() {
    // the(stop) cat(AE) black(AE) dog(AO): pairs cat-black d=1 match, cat-dog d=2, black-dog d=1.
    // R = 1 / (1 + 0.5 + 1) = 0.4
    let c = Config { window_words: 4, window_stride: 4, ..cfg() };
    let r = analyze("the cat black dog", &lex(), &c).unwrap();
    approx(one(&r, "sound.assonance"), 0.4);
    assert_eq!(r.signals["sound.assonance"].streams["all"].samples[0].n, 3);
    approx(one(&r, "sound.assonance_same_word"), 0.0);
}

#[test]
fn same_word_pairs_are_separate() {
    // dark dark dark: assonance has no eligible pairs (same word); same_word R = 1.
    let c = Config { window_words: 4, window_stride: 4, ..cfg() };
    let r = analyze("dark dark dark", &lex(), &c).unwrap();
    assert_eq!(one(&r, "sound.assonance"), None);
    approx(one(&r, "sound.assonance_same_word"), 1.0);
}

#[test]
fn alliteration_stressed_onsets() {
    // street (S T R), strong (S T R), string (S T R): every pair matches fully.
    let c = Config { window_words: 3, window_stride: 3, ..cfg() };
    let r = analyze("street strong string", &lex(), &c).unwrap();
    approx(one(&r, "sound.alliteration"), 1.0);
    // street (S T R), spray (S P R), tree (T R):
    // street-spray d=1 first phoneme only = 0.5; street-tree d=2 = 0; spray-tree d=1 = 0.
    // R = 0.5 / (1 + 0.5 + 1) = 0.2
    let r = analyze("street spray tree", &lex(), &c).unwrap();
    approx(one(&r, "sound.alliteration"), 0.2);
    // Word-initial baseline: S, S, T -> street-spray match (d=1): 1 / 2.5 = 0.4
    approx(one(&r, "sound.alliteration_initial"), 0.4);
}

#[test]
fn consonance_final_consonants() {
    // cat (T), street (T), dog (G): cat-street d=1 match; cat-dog d=2; street-dog d=1. R = 0.4
    let c = Config { window_words: 3, window_stride: 3, ..cfg() };
    let r = analyze("cat street dog", &lex(), &c).unwrap();
    approx(one(&r, "sound.consonance"), 0.4);
}

#[test]
fn syllabic_weight() {
    // the(1, stopword) distant(2) happy(2) cat(1): content mean = 5/3; mono = 2/4.
    let c = Config { window_words: 4, window_stride: 4, ..cfg() };
    let r = analyze("the distant happy cat", &lex(), &c).unwrap();
    approx(one(&r, "word.syllables_mean"), 5.0 / 3.0);
    approx(one(&r, "word.mono_frac"), 0.5);
}

#[test]
fn sentence_length_and_contrast() {
    // Lengths 2, 4, 1. contrast(1) = |4-2| / mean(2,4) = 2/3; contrast(2) = |1-4| / mean(2,4,1) = 9/7.
    let r = analyze("One two. One two three four. One.", &lex(), &cfg()).unwrap();
    let len = values(&r, "sentence.length", "all");
    assert_eq!(len, vec![Some(2.0), Some(4.0), Some(1.0)]);
    let con = values(&r, "sentence.contrast", "all");
    assert_eq!(con[0], None);
    approx(con[1], 2.0 / 3.0);
    approx(con[2], 9.0 / 7.0);
}

#[test]
fn contrast_resets_at_scene_breaks() {
    let r = analyze("One two.\n\n***\n\nOne two three four.", &lex(), &cfg()).unwrap();
    assert_eq!(values(&r, "sentence.contrast", "all"), vec![None, None]);
}

#[test]
fn pause_density_weighted() {
    // 3 words, comma (1.0) + semicolon (1.5) = 2.5 weighted -> 2.5 * 100 / 3.
    let r = analyze("Cold, sharp; done.", &lex(), &cfg()).unwrap();
    approx(values(&r, "pause.density", "all")[0], 250.0 / 3.0);
    approx(values(&r, "pause.comma", "all")[0], 100.0 / 3.0);
    approx(values(&r, "pause.span_mean", "all")[0], 1.0);
}

#[test]
fn echo_bands() {
    // stone at 0 and 5: distance 5 is inside the near band (5..30). 6 eligible words.
    let c = Config { passage_words: 10, ..cfg() };
    let r = analyze("stone dark deep cat dog stone", &lex(), &c).unwrap();
    approx(one(&r, "echo.near"), 1.0 / 6.0);
    approx(one(&r, "echo.exact_near"), 1.0 / 6.0);
    approx(one(&r, "echo.far"), 0.0);
    // Distance 4 is too close to count as an echo.
    let r = analyze("stone dark deep cat stone", &lex(), &c).unwrap();
    approx(one(&r, "echo.near"), 0.0);
    // Stems match across inflections; exact forms do not.
    let r = analyze("stones dark deep cat dog stone", &lex(), &c).unwrap();
    approx(one(&r, "echo.near"), 1.0 / 6.0);
    approx(one(&r, "echo.exact_near"), 0.0);
}

#[test]
fn concreteness_mean_and_unavailable() {
    let c = Config { passage_words: 10, ..cfg() };
    let r = analyze("stone truth glide stone truth", &lex(), &c).unwrap();
    assert_eq!(r.resources["concreteness"], "resource_unavailable");
    assert_eq!(r.signals["lex.concreteness"].unavailable, Some("resource_unavailable"));

    let mut lx = lex();
    lx.load_concreteness("Word\tBigram\tConc.M\nstone\t0\t4.97\ntruth\t0\t1.96\nglide\t0\t3.5\na1\t0\t1\na2\t0\t1\na3\t0\t1\na4\t0\t1\na5\t0\t1\na6\t0\t1\na7\t0\t1\n").unwrap();
    let r = analyze("stone truth glide stone truth", &lx, &c).unwrap();
    approx(one(&r, "lex.concreteness"), (4.97 + 1.96 + 3.5 + 4.97 + 1.96) / 5.0);
}

#[test]
fn dialogue_share_and_paragraph_rate() {
    let c = Config { passage_words: 10, page_window_words: 10, ..cfg() };
    // 10 words, 4 inside quotes.
    let r = analyze("\"Go now, please go,\" she said to him at last.", &lex(), &c).unwrap();
    approx(one(&r, "page.dialogue_frac"), 0.4);
    // Paragraph 0 (4 words, dialogue) and paragraph 1 (7 words) -> window of 10 words holds
    // both paragraph starts, one with dialogue: 1 * 1000 / 10.
    let r = analyze("\"Hi,\" she said loudly.\n\nThe room was dark and very cold.", &lex(), &c).unwrap();
    approx(one(&r, "page.dialogue_paras_per_1k"), 100.0);
    assert_eq!(values(&r, "page.para_words", "all"), vec![Some(4.0), Some(7.0)]);
}

#[test]
fn names_are_detected_and_masked() {
    let c = Config { window_words: 4, window_stride: 4, ..cfg() };
    let r = analyze("Kaelen ran. Then Kaelen stopped.", &lex(), &c).unwrap();
    assert_eq!(r.document.names, vec!["kaelen".to_string()]);
    let r2 = analyze("Kaelen ran. Then Kaelen stopped.", &lex(), &Config { exclude_names: false, ..c }).unwrap();
    assert!(r2.document.names.is_empty());
}

#[test]
fn filtered_streams_do_not_straddle_excluded_text() {
    // Narration words: "she said" (2) and "and then she left" (4). With an 8-word window
    // neither run reaches half the window... so use 4: only the second run gives a window.
    let c = Config { window_words: 4, window_stride: 4, streams: vec![Stream::Narration], ..cfg() };
    let src = "\"Go now please go\" she said \"and you too\" and then she left";
    let r = analyze(src, &lex(), &c).unwrap();
    let s = &r.signals["word.mono_frac"].streams["narration"].samples;
    // Run 1 "she said" has 2 words = half of 4, so it is kept; run 2 has 4 words.
    assert_eq!(s.len(), 2);
    assert_eq!(&src[s[0].span[0]..s[0].span[1]], "she said");
    assert_eq!(&src[s[1].span[0]..s[1].span[1]], "and then she left");
    // With bridging, the narration words form one run of 6.
    let r = analyze(src, &lex(), &Config { stream_bridge: true, ..c }).unwrap();
    assert_eq!(r.signals["word.mono_frac"].streams["narration"].samples.len(), 2);
    assert_eq!(r.signals["word.mono_frac"].streams["narration"].samples[0].n, 4);
}

#[test]
fn page_signals_only_for_all_stream() {
    let r = analyze("Some words here.", &lex(), &Config::default()).unwrap();
    let s = &r.signals["page.para_words"].streams;
    assert!(s.contains_key("all") && !s.contains_key("narration"));
}

#[test]
fn signal_filter_and_no_samples() {
    let c = Config { signals: vec!["sentence.".into()], include_samples: false, ..cfg() };
    let r = analyze("One two. Three.", &lex(), &c).unwrap();
    assert_eq!(r.signals.keys().copied().collect::<Vec<_>>(), vec!["sentence.contrast", "sentence.length"]);
    assert!(r.signals["sentence.length"].streams["all"].samples.is_empty());
    assert_eq!(r.signals["sentence.length"].streams["all"].summary.samples, 2);
}

#[test]
fn config_rejects_unknown_keys_and_bad_values() {
    assert!(toml::from_str::<Config>("windw_words = 3").is_err());
    let bad = Config { window_words: 1, ..Config::default() };
    assert!(analyze("x", &lex(), &bad).is_err());
}

#[test]
fn config_hash_ignores_output_only_fields() {
    let a = analyze("One.", &lex(), &cfg()).unwrap();
    let b = analyze("One.", &lex(), &Config { include_samples: false, signals: vec!["x".into()], ..cfg() }).unwrap();
    let c = analyze("One.", &lex(), &Config { window_words: 9, ..cfg() }).unwrap();
    assert_eq!(a.version.config_hash, b.version.config_hash);
    assert_ne!(a.version.config_hash, c.version.config_hash);
}

#[test]
fn every_catalogue_signal_is_produced() {
    let mut lx = lex();
    lx.load_concreteness("w,s\nstone,5\ncat,5\ndog,5\nd1,1\nd2,1\nd3,1\nd4,1\nd5,1\nd6,1\nd7,1\n").unwrap();
    // Without a dependency parser, everything but the syntax signals (needs = deps).
    let r = analyze("The cat sat. The dog ran.", &lx, &Config::default()).unwrap();
    for m in crate::catalogue::CATALOGUE {
        assert_eq!(r.signals.contains_key(m.id), m.needs != "deps", "{}", m.id);
    }
    // With one, every signal in the catalogue.
    let p = Canned { parses: vec![], seen: Default::default() };
    let r = analyze_with("The cat sat. The dog ran.", &lx, &Config::default(), Some(&p)).unwrap();
    assert_eq!(r.signals.len(), crate::catalogue::CATALOGUE.len());
}

#[test]
fn deterministic_output() {
    let src = "\"Wait,\" Kaelen said. The stone stairs stank of tallow and old smoke.";
    let a = serde_json::to_string(&analyze(src, &lex(), &Config::default()).unwrap()).unwrap();
    let b = serde_json::to_string(&analyze(src, &lex(), &Config::default()).unwrap()).unwrap();
    assert_eq!(a, b);
}

// --- POS and rhetorical-echo signals -----------------------------------------------------------

fn tagged(entries: &[(&str, &str)]) -> Lexicon {
    let mut l = lex();
    l.set_tagger(crate::pos::Tagger::from_dict(entries));
    l
}

#[test]
fn pos_signals_are_unavailable_without_the_model() {
    let r = analyze("The cat sat. The dog ran.", &lex(), &cfg()).unwrap();
    assert_eq!(r.resources["pos"], "resource_unavailable");
    for id in ["syntax.pos_parallel", "orn.adj_density", "orn.adv_density", "orn.manner_adv_density"] {
        assert_eq!(r.signals[id].unavailable, Some("resource_unavailable"), "{id}");
    }
    // The rhetorical echo needs no model.
    assert!(r.signals["echo.anaphora"].unavailable.is_none());
}

#[test]
fn anaphora_and_epistrophe() {
    // "the" alone is not rhetoric; two shared words, or one content word, are.
    let r = analyze("We shall fight on the beaches. We shall fight in the hills. The end came. The war ended.", &lex(), &cfg()).unwrap();
    let a = values(&r, "echo.anaphora", "all");
    assert_eq!(a, vec![None, Some(1.0), Some(0.0), Some(0.0)], "three shared opening words → 1; a shared 'The' → 0");
    let r = analyze("He walked to the sea. She ran to the sea. It rained.", &lex(), &cfg()).unwrap();
    let e = values(&r, "echo.epistrophe", "all");
    approx(e[1], 1.0);
    approx(e[2], 0.0);
}

#[test]
fn pos_parallel_compares_openings() {
    // NOUN VERB ADP DET NOUN, twice: identical shape. Then a different shape.
    let l = tagged(&[("cats", "NOUN"), ("dogs", "NOUN"), ("sat", "VERB"), ("ran", "VERB"), ("on", "ADP"), ("in", "ADP"), ("the", "DET"), ("mat", "NOUN"), ("park", "NOUN"), ("quickly", "ADV"), ("very", "ADV"), ("old", "ADJ")]);
    let r = analyze("Cats sat on the mat. Dogs ran in the park. Very quickly old dogs ran.", &l, &cfg()).unwrap();
    assert_eq!(r.resources["pos"], "ok");
    let v = values(&r, "syntax.pos_parallel", "all");
    assert_eq!(v[0], None);
    approx(v[1], 1.0);
    // M M M N V vs N V F F N: every position differs (edit distance 5 of 5) → 0.
    approx(v[2], 0.0);
}

#[test]
fn ornament_densities() {
    // 10 content words (nouns, verbs, adjectives, adverbs), 2 adjectives, 2 adverbs, 1 manner adverb.
    let l = tagged(&[("old", "ADJ"), ("red", "ADJ"), ("softly", "ADV"), ("finally", "ADV"), ("man", "NOUN"), ("door", "NOUN"), ("house", "NOUN"), ("closed", "VERB"), ("walked", "VERB"), ("home", "NOUN"), ("the", "DET")]);
    let c = Config { passage_words: 12, ..cfg() };
    let r = analyze("The old man softly closed the red door finally walked home house.", &l, &c).unwrap();
    let n = r.signals["orn.adj_density"].streams["all"].samples[0].n;
    assert_eq!(n, 10);
    approx(one(&r, "orn.adj_density"), 20.0);
    approx(one(&r, "orn.adv_density"), 20.0);
    approx(one(&r, "orn.manner_adv_density"), 10.0);
}

// ---------------------------------------------------------------------------------------------
// Family 4: stress regularity
// ---------------------------------------------------------------------------------------------

fn verse_lex() -> Lexicon {
    Lexicon::from_cmudict("the DH AH0\nof AH1 V\nabout AH0 B AW1 T\nwithout W IH0 TH AW1 T\nlemonade L EH2 M AH0 N EY1 D\ninto IH2 N T UW1\nhuge HH Y UW1 JH\nsupercalifragilistic S UW2 P ER0 K AE2 L AH0 F R AE2 JH AH0 L IH0 S T IH1 K AH0 L\ncat K AE1 T\ndog D AO1 G\nrat R AE1 T\nbat B AE1 T\nhill HH IH1 L\nmill M IH1 L\nwater W AO1 T ER0\nyellow Y EH1 L OW0\n")
        .unwrap()
}

#[test]
fn stress_measures_by_hand() {
    use super::stress::{autocorr, npvi};
    // da-DUM ×4: gaps 2, 2, 2 → nPVI 0; lag 2 matches perfectly, lag 3 is opposite.
    let iamb = [0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0];
    approx(npvi(&iamb), 0.0);
    // mean 0.5, deviations ±0.5: lag 2 → 6 × 0.25 / (8 × 0.25) = 0.75; lag 3 → −5 × 0.25 / 2 = −0.625.
    approx(autocorr(&iamb, 2), 0.75);
    approx(autocorr(&iamb, 3), -0.625);
    // Beats at 0, 1, 3, 6: gaps 1, 2, 3 → (|1−2|/1.5 + |2−3|/2.5) / 2 × 100.
    let x = [1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0];
    approx(npvi(&x), 100.0 * (1.0 / 1.5 + 1.0 / 2.5) / 2.0);
    // Too few gaps, or a flat window: null, not zero.
    assert_eq!(npvi(&[1.0, 0.0, 1.0, 0.0, 1.0]), None);
    assert_eq!(autocorr(&[1.0; 10], 2), None);
}

#[test]
fn a_regular_beat_reads_as_regular_and_function_words_are_demoted() {
    let c = Config { stress_window_syllables: 12, ..cfg() };
    // the CAT the DOG …: one-syllable function words demoted → 0 1 0 1 …
    let r = analyze("the cat the dog the rat the bat the hill the mill", &verse_lex(), &c).unwrap();
    approx(one(&r, "stress.npvi"), 0.0);
    assert!(one(&r, "stress.ac2").unwrap() > 0.7);
    assert!(one(&r, "stress.ac3").unwrap() < 0.0);
    // CAT of the DOG of the …: a three-syllable beat.
    let r = analyze("cat of the dog of the rat of the bat of the", &verse_lex(), &c).unwrap();
    approx(one(&r, "stress.npvi"), 0.0);
    assert!(one(&r, "stress.ac3").unwrap() > 0.5, "{:?}", one(&r, "stress.ac3"));
    assert!(one(&r, "stress.ac2").unwrap() < 0.0);
}

#[test]
fn stress_windows_are_disjoint_and_break_at_unpronounceable_words() {
    let c = Config { stress_window_syllables: 8, ..cfg() };
    // 16 syllables of two-syllable words → two disjoint windows of 8.
    let r = analyze("water yellow water yellow water yellow water yellow", &verse_lex(), &c).unwrap();
    let s = &r.signals["stress.ac2"].streams["all"].samples;
    assert_eq!(s.len(), 2);
    assert_eq!((s[0].n, s[1].n), (8, 8));
    assert!(s[0].span[1] <= s[1].span[0], "windows overlap");
    // A number has no pronunciation and splits the run: 6 + 6 syllables, each kept (≥ half of 8),
    // and neither window's span contains the number.
    let text = "the cat the dog the rat 1999 the bat the hill the mill";
    let r = analyze(text, &verse_lex(), &c).unwrap();
    let s = &r.signals["stress.ac2"].streams["all"].samples;
    assert_eq!(s.len(), 2);
    assert_eq!((s[0].n, s[1].n), (6, 6));
    let num = text.find("1999").unwrap();
    assert!(s[0].span[1] <= num && s[1].span[0] >= num + 4, "{:?} {:?}", s[0].span, s[1].span);
}

#[test]
fn stress_windows_never_split_a_word_and_drop_short_tails() {
    let c = Config { stress_window_syllables: 9, ..cfg() };
    // Two-syllable words: a window closes at 8 rather than split the fifth word; the last two
    // words (4 syllables) are under half of 9 and dropped.
    let r = analyze("water yellow water yellow water yellow", &verse_lex(), &c).unwrap();
    let s = &r.signals["stress.ac2"].streams["all"].samples;
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].n, 8);
    // A window closed early before a long word is kept even under half the size; the long word
    // (9 syllables, over the window of 8) is a window of its own.
    let c8 = Config { stress_window_syllables: 8, ..cfg() };
    let r = analyze("the cat huge supercalifragilistic", &verse_lex(), &c8).unwrap();
    let s = &r.signals["stress.ac2"].streams["all"].samples;
    assert_eq!(s.iter().map(|x| x.n).collect::<Vec<_>>(), vec![3, 9]);
    // Too short for any window at all.
    let r = analyze("the cat", &verse_lex(), &c).unwrap();
    assert!(r.signals["stress.ac2"].streams["all"].samples.is_empty());
}

#[test]
fn stress_smoothing_stays_inside_an_unbroken_stretch() {
    // Two segments split by a number: smoothing over 3 must not mix their values.
    let c = Config { stress_window_syllables: 8, smooth: 3, ..cfg() };
    let r = analyze("the cat the dog the rat the bat 1999 cat of the dog of the rat of", &verse_lex(), &c).unwrap();
    let series = &r.signals["stress.ac2"].streams["all"];
    assert_eq!(series.samples.len(), 2);
    let raw: Vec<Option<f64>> = series.samples.iter().map(|s| s.value).collect();
    assert_eq!(series.smoothed, raw);
}

#[test]
fn prominence_follows_stress_digits_and_demotes_function_words() {
    // lemonade (content): secondary 0.5, unstressed 0, primary 1. about (function): 0, 0.5.
    // the (function, one syllable): 0. Window: 0.5 0 1 | 0 0.5 | 0 | 0.5 0 1 → beats at 0, 2, 4,
    // 6, 8: four even gaps → nPVI 0.
    let c = Config { stress_window_syllables: 9, ..cfg() };
    let r = analyze("lemonade about the lemonade", &verse_lex(), &c).unwrap();
    let s = &r.signals["stress.npvi"].streams["all"].samples;
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].n, 9);
    approx(s[0].value, 0.0);
    // The exact prominences: lag-2 autocorrelation of 0.5 0 1 0 0.5 0 0.5 0 1.
    approx(one(&r, "stress.ac2"), super::stress::autocorr(&[0.5, 0.0, 1.0, 0.0, 0.5, 0.0, 0.5, 0.0, 1.0], 2).unwrap());
    // A function word's secondary stress counts 0, its primary 0.5 (into: IH2 N T UW1 → 0 0.5).
    let r = analyze("lemonade into lemonade", &verse_lex(), &Config { stress_window_syllables: 8, ..cfg() }).unwrap();
    approx(one(&r, "stress.ac2"), super::stress::autocorr(&[0.5, 0.0, 1.0, 0.0, 0.5, 0.5, 0.0, 1.0], 2).unwrap());
    // Without its 0.5 on "about", the gap pattern changes: beats 0, 2, 6, 8 → gaps 2, 4, 2.
    let r = analyze("lemonade the the the lemonade", &verse_lex(), &c).unwrap();
    approx(one(&r, "stress.npvi"), 100.0 * (2.0 / 3.0 + 2.0 / 3.0) / 2.0);
}

// ---------------------------------------------------------------------------------------------
// Families 7 and 8: syntax from a dependency parser (a scripted stand-in here)
// ---------------------------------------------------------------------------------------------

/// Replies with canned parses, keyed by unit text; records what it was sent.
/// (unit text, heads, labels, POS)
type CannedParse = (&'static str, Vec<i64>, Vec<&'static str>, Vec<&'static str>);

struct Canned {
    parses: Vec<CannedParse>,
    seen: std::cell::RefCell<Vec<UnitText>>,
}

impl DepParser for Canned {
    fn parse(&self, units: &[UnitText]) -> Result<(Vec<UnitParse>, String), String> {
        self.seen.borrow_mut().extend(units.iter().cloned());
        let out = units
            .iter()
            .map(|u| match self.parses.iter().find(|p| p.0 == u.text) {
                Some((_, h, d, p)) => UnitParse { head: h.clone(), dep: d.iter().map(|s| s.to_string()).collect(), pos: p.iter().map(|s| s.to_string()).collect() },
                None => UnitParse::default(),
            })
            .collect();
        Ok((out, "canned".into()))
    }
}

fn syn_cfg() -> Config {
    Config { streams: vec![Stream::All, Stream::Narration, Stream::Dialogue], smooth: 1, ..Config::default() }
}

#[test]
fn syntax_measures_by_hand() {
    // "the man who came here saw it": saw is the root (5); man ← saw; the ← man; came ← man
    // (relcl); who ← came; here ← came; it ← saw. Depths: saw 1, man/it 2, the/came 3, who/here 4.
    let p = Canned {
        parses: vec![(
            "the man who came here saw it",
            vec![1, 5, 3, 1, 3, -1, 5],
            vec!["det", "nsubj", "nsubj", "relcl", "advmod", "ROOT", "dobj"],
            vec!["DET", "NOUN", "PRON", "VERB", "ADV", "VERB", "PRON"],
        )],
        seen: Default::default(),
    };
    let r = analyze_with("the man who came here saw it", &lex(), &cfg(), Some(&p)).unwrap();
    approx(one(&r, "syntax.depth"), 4.0);
    // One relative clause: 1 / (1 + 1).
    approx(one(&r, "syntax.subord_frac"), 0.5);
    // Root at word 5 of 0..6.
    approx(one(&r, "syntax.root_pos"), 5.0 / 6.0);
    // Too few units for the depth-on-length fit: null, not zero.
    assert_eq!(one(&r, "syntax.depth_resid"), None);
    assert!(r.version.parser.ends_with("; deps: canned"));
    assert_eq!(r.resources["deps"], "ok");
    // The parser saw the unit's own text, with character offsets for each word.
    let seen = p.seen.borrow();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].words[1], (4, 7));
}

#[test]
fn dialogue_and_its_tag_are_parsed_apart_and_short_units_are_skipped() {
    // The quote (4 words) and the narration after it (3 words) are separate units; the tag "she
    // said" (2 words) in the second sentence is too short and never sent.
    let src = "\u{201c}I will go now,\u{201d} she said quietly. \u{201c}Leave the door open,\u{201d} she said.";
    let p = Canned { parses: vec![], seen: Default::default() };
    let r = analyze_with(src, &lex(), &syn_cfg(), Some(&p)).unwrap();
    let texts: Vec<String> = p.seen.borrow().iter().map(|u| u.text.clone()).collect();
    assert_eq!(texts, vec!["I will go now", "she said quietly", "Leave the door open"]);
    // Unparseable replies (empty here) give null values, never zero, in the right streams.
    let d = &r.signals["syntax.depth"].streams;
    assert_eq!(d["dialogue"].samples.len(), 2);
    assert_eq!(d["narration"].samples.len(), 1);
    assert_eq!(d["all"].samples.len(), 3);
    assert!(d["all"].samples.iter().all(|s| s.value.is_none()));
}

#[test]
fn the_parser_sees_text_without_markdown_and_offsets_count_characters() {
    // Emphasis, a link target, inline HTML and a line break never reach the parser; the offsets
    // index characters of what it does see, so the accented word counts as one per letter.
    let src = "The *caf\u{e9}* [owner](https://x.example/a) <span>smiled</span>\nat us.";
    let p = Canned { parses: vec![], seen: Default::default() };
    analyze_with(src, &lex(), &syn_cfg(), Some(&p)).unwrap();
    let seen = p.seen.borrow();
    assert_eq!(seen.len(), 1);
    let u = &seen[0];
    assert_eq!(u.text, "The caf\u{e9} owner smiled at us");
    let chars: Vec<char> = u.text.chars().collect();
    let words: Vec<String> = u.words.iter().map(|&(a, b)| chars[a..b].iter().collect()).collect();
    assert_eq!(words, vec!["The", "caf\u{e9}", "owner", "smiled", "at", "us"]);
}

#[test]
fn gaps_are_cleaned_in_their_line_context() {
    // A '>' mid-line is text, not a blockquote marker; one at a line start is a marker.
    let src = "a>b\n> c snake_case";
    let mut g = text::GapCleaner::new(src);
    // Cleaned alone, the gap ">" would read as a blockquote marker; in its line it is text.
    assert_eq!(g.gap(1, 2), ">");
    // The line break and the marker on the next line become one space.
    assert_eq!(g.gap(3, 6), " ");
    // An underscore between letters is kept, as the paragraph kept it, so the words stay apart.
    assert_eq!(g.gap(13, 14), "_");
    // With Windows line endings the '\r' is not text (a trailing backslash stays a backslash).
    let crlf = "a \\\r\nb";
    assert_eq!(text::GapCleaner::new(crlf).gap(1, 5), " \\ ");
    // A gap starting between '\r' and '\n' still holds the line break.
    assert_eq!(text::GapCleaner::new("a\r\nb").gap(2, 3), " ");
}

#[test]
fn malformed_parses_are_refused() {
    use super::deps::measure;
    let p = |h: Vec<i64>| UnitParse { head: h.clone(), dep: vec!["dep".into(); h.len()], pos: vec!["VERB".into(); h.len()] };
    assert!(measure(&p(vec![-1, 0, 1]), 3).is_some());
    assert!(measure(&p(vec![-1, 0]), 3).is_none(), "wrong length");
    assert!(measure(&p(vec![-1, -1, 0]), 3).is_none(), "two roots");
    assert!(measure(&p(vec![1, 2, 0]), 3).is_none(), "no root (a cycle)");
    assert!(measure(&p(vec![-1, 2, 1]), 3).is_none(), "a cycle under the root");
    assert!(measure(&p(vec![-1, 0, 7]), 3).is_none(), "head out of range");
    assert!(measure(&p(vec![-1]), 1).is_none(), "one word has no position to measure");
}

#[test]
fn depth_residual_is_a_least_squares_fit_on_log_length() {
    // Twelve three-word units of depth 2 and twelve four-word units of depth 3: the fit passes
    // through both group means exactly, so every residual is 0.
    let mut src = String::new();
    let mut parses = Vec::new();
    for _ in 0..12 {
        src.push_str("The cat sat. The black cat sat. ");
    }
    parses.push(("The cat sat", vec![1, 2, -1], vec!["det", "nsubj", "ROOT"], vec!["DET", "NOUN", "VERB"]));
    parses.push(("The black cat sat", vec![2, 2, 3, -1], vec!["det", "amod", "nsubj", "ROOT"], vec!["DET", "ADJ", "NOUN", "VERB"]));
    let p = Canned { parses, seen: Default::default() };
    let r = analyze_with(&src, &lex(), &cfg(), Some(&p)).unwrap();
    let v = values(&r, "syntax.depth_resid", "all");
    assert_eq!(v.len(), 24);
    for x in v {
        approx(x, 0.0);
    }
    approx(values(&r, "syntax.depth", "all")[1], 3.0);
}

#[test]
fn without_a_parser_the_syntax_signals_are_left_out() {
    let r = analyze("the man who came here saw it", &lex(), &cfg()).unwrap();
    assert!(!r.signals.contains_key("syntax.depth"));
    assert!(!r.resources.contains_key("deps"));
}
