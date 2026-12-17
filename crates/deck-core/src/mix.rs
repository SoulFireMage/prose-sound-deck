//! One-shot mixing core (spec §8.5). Everything here is deterministic and does no I/O: planning
//! (transforms, re-analysis, flagged paragraphs, islands, batches), prompt rendering, reply
//! parsing and the score gate. The network calls live in the `deck-mix` crate.

use crate::analysis::Report;
use crate::preset::{Preset, Scope};
use crate::profile::{median_mad, MAD_SCALE};
use crate::stats::round;
use crate::text::{self, Doc, QuoteRole, Stream, SPEECH_VERBS};
use crate::transform::{self, TransformOutput};
use crate::{analyze, Config, Lexicon};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const MIX_SCHEMA: &str = "prosedeck.mix/0.1";

// ---------------------------------------------------------------------------------------------
// Targets and the objective
// ---------------------------------------------------------------------------------------------

/// A target with its band frozen against the original chapter.
#[derive(Debug, Clone, Serialize)]
pub struct Resolved {
    pub signal: String,
    pub stream: Stream,
    pub delta: f64,
    pub weight: f64,
    pub tolerance: f64,
    /// Robust scale (1.4826 · MAD of the original's samples; SD if MAD is zero).
    pub sigma: f64,
    /// Chapter location (mean of samples) in the original.
    pub original: f64,
    pub center: f64,
    pub band: [f64; 2],
}

/// A non-target signal watched for collateral drift.
#[derive(Debug, Clone)]
struct Monitor {
    signal: String,
    stream: Stream,
    center: f64,
    sigma: f64,
}

fn values(report: &Report, signal: &str, stream: Stream) -> Vec<f64> {
    report
        .signals
        .get(signal)
        .and_then(|s| s.streams.get(stream.as_str()))
        .map(|s| s.samples.iter().filter_map(|x| x.value).collect())
        .unwrap_or_default()
}

/// Chapter location of a signal: the mean of its samples.
pub fn location(report: &Report, signal: &str, stream: Stream) -> Option<f64> {
    let v = values(report, signal, stream);
    if v.is_empty() {
        None
    } else {
        Some(v.iter().sum::<f64>() / v.len() as f64)
    }
}

fn robust_sigma(v: &[f64]) -> Option<f64> {
    let (_, mad) = median_mad(v);
    let s = mad.map(|m| MAD_SCALE * m).unwrap_or(0.0);
    if s > 0.0 {
        return Some(s);
    }
    if v.len() > 1 {
        let m = v.iter().sum::<f64>() / v.len() as f64;
        let sd = (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64).sqrt();
        if sd > 0.0 {
            return Some(sd);
        }
    }
    None
}

/// Mean of the samples that overlap [a, b), and how many there were.
fn local(report: &Report, signal: &str, stream: Stream, a: usize, b: usize) -> (Option<f64>, usize) {
    let Some(series) = report.signals.get(signal).and_then(|s| s.streams.get(stream.as_str())) else {
        return (None, 0);
    };
    let v: Vec<f64> = series.samples.iter().filter(|s| s.span[0] < b && s.span[1] > a).filter_map(|s| s.value).collect();
    if v.is_empty() {
        (None, 0)
    } else {
        (Some(v.iter().sum::<f64>() / v.len() as f64), v.len())
    }
}

/// Distance outside a band, in sigmas (0 inside).
fn outside(x: f64, t: &Resolved) -> f64 {
    ((x - t.center).abs() / t.sigma - t.tolerance).max(0.0)
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct Objective {
    pub local: f64,
    pub edit: f64,
    pub total: f64,
}

fn objective(report: &Report, targets: &[Resolved], edit_cost: f64, lambda: f64) -> Objective {
    let mut local = 0.0;
    for t in targets {
        // A signal that disappears (no samples) counts as far outside its band.
        let d = location(report, &t.signal, t.stream).map(|x| outside(x, t)).unwrap_or(10.0);
        local += t.weight * d * d;
    }
    Objective { local: round(local), edit: round(edit_cost), total: round(local + lambda * edit_cost) }
}

// ---------------------------------------------------------------------------------------------
// Plan
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct Island {
    pub id: usize,
    /// Paragraph indices (inclusive) in the post-transform text.
    pub paras: [usize; 2],
    pub scene: usize,
    pub words: usize,
    /// Sum of weighted gaps (how far from target), used to rank islands.
    pub score: f64,
    /// Sent whole as part of a full-scope chunk.
    pub full: bool,
    /// Indices of the targets this island is flagged for.
    pub targets: Vec<usize>,
    /// Plain-language notes for the brief.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Batch {
    pub id: usize,
    pub islands: Vec<usize>,
    /// Read-only context paragraphs.
    pub context: Vec<usize>,
    pub rewrite_words: usize,
    /// Full scope: the previous chunk in the same scene (its rewritten tail is used as context).
    pub prev: Option<usize>,
}

pub struct Plan {
    pub preset: Preset,
    pub original: String,
    pub post: String,
    pub transforms: TransformOutput,
    pub report_original: Report,
    pub report_post: Report,
    pub targets: Vec<Resolved>,
    monitors: Vec<Monitor>,
    /// Every target already in its band after the transforms: no LLM calls.
    pub met: bool,
    pub doc: Doc,
    pub islands: Vec<Island>,
    /// Islands dropped by max_islands.
    pub dropped: Vec<usize>,
    pub batches: Vec<Batch>,
    pub brief: String,
    pub warnings: Vec<String>,
    cfg: Config,
}

fn advice(signal: &str, up: bool) -> &'static str {
    match (signal, up) {
        ("sentence.length", true) => "Lengthen sentences: join short, related sentences into longer, flowing ones.",
        ("sentence.length", false) => "Shorten sentences: break long sentences into shorter ones.",
        ("sentence.contrast", true) => "Vary sentence length sharply: set short, punchy sentences against long ones.",
        ("sentence.contrast", false) => "Even out sentence lengths; avoid abrupt swings between very short and very long.",
        ("pause.density", true) => "Add more internal pauses: commas, dashes, semicolons and colons inside sentences.",
        ("pause.density", false) => "Use fewer internal pauses; let clauses run cleanly without so many commas and dashes.",
        ("pause.comma", true) => "Use more commas to pace the sentences.",
        ("pause.comma", false) => "Use fewer commas; restructure rather than stack clauses.",
        ("pause.semicolon", true) => "Use semicolons to join closely linked clauses.",
        ("pause.semicolon", false) => "Replace semicolons with full stops or conjunctions.",
        ("pause.colon", true) => "Use colons to set up reveals or lists.",
        ("pause.colon", false) => "Use fewer colons.",
        ("pause.dash", true) => "Use dashes for asides and sharp turns.",
        ("pause.dash", false) => "Use fewer dashes; fold asides into the sentence or cut them.",
        ("pause.paren", true) => "Use brackets for asides.",
        ("pause.paren", false) => "Remove bracketed asides; fold them in or cut them.",
        ("pause.ellipsis", true) => "Use ellipses for trailing or hesitant moments.",
        ("pause.ellipsis", false) => "Use fewer ellipses.",
        ("pause.span_mean", true) => "Let more words run between pauses: fewer, longer phrases.",
        ("pause.span_mean", false) => "Break long runs of words with more pauses: shorter phrases.",
        ("echo.near", false) | ("echo.exact_near", false) => {
            "Remove nearby repetition: where the same word (or the same root) recurs within a few lines, vary or cut it."
        }
        ("echo.near", true) | ("echo.exact_near", true) => "Repeat key words close together, deliberately, for rhythm and emphasis.",
        ("echo.far", false) => "Vary word choice across the passage; avoid reusing the same distinctive words.",
        ("echo.far", true) => "Bring back key words across the passage as motifs.",
        ("lex.concreteness", true) => "Make it more concrete: prefer specific, sensory nouns and verbs over abstractions.",
        ("lex.concreteness", false) => "Make it more abstract and reflective: more ideas and states, fewer physical specifics.",
        ("page.dialogue_frac", true) => "Carry more of the passage through speech where the content allows.",
        ("page.dialogue_frac", false) => "Carry more of the passage through narration.",
        ("page.para_words", true) => "Give paragraphs more room: fuller, longer paragraphs.",
        ("page.para_words", false) => "Shorter paragraphs: split long paragraphs in two (with a blank line) at natural turns.",
        ("page.dialogue_paras_per_1k", true) => "Break more speech into its own paragraphs.",
        ("page.dialogue_paras_per_1k", false) => "Fewer separate speech paragraphs.",
        ("sound.hardness", true) | ("sound.stop_frac", true) => "Harder, more percussive sound: favour words with k, t, p, b, d, g and clipped consonants.",
        ("sound.hardness", false) | ("sound.stop_frac", false) => {
            "Softer, more fluid sound: favour words with l, m, n, r, w and fewer hard stops (k, t, p, b, d, g)."
        }
        ("sound.fric_frac", true) => "More breathy, rushing sound: favour f, v, th, s, z, sh, h.",
        ("sound.fric_frac", false) => "Less breathy sound: fewer f, v, th, s, z, sh, h sounds.",
        ("sound.sonorant_frac", true) => "More resonant, flowing sound: favour l, m, n, r, w, y.",
        ("sound.sonorant_frac", false) => "Less liquid sound: fewer l, m, n, r, w sounds.",
        ("sound.sibilant_frac", true) => "More hiss: favour s, z, sh sounds.",
        ("sound.sibilant_frac", false) => "Less hiss: fewer s, z, sh sounds.",
        ("sound.assonance", true) => "Echo stressed vowel sounds between nearby words (internal near-rhyme).",
        ("sound.assonance", false) => "Reduce repeated stressed vowel sounds among nearby words.",
        ("sound.assonance_same_word", true) => "Repeat words close together for an incantatory effect.",
        ("sound.assonance_same_word", false) => "Avoid repeating the same word within a few words.",
        ("sound.alliteration", true) | ("sound.alliteration_initial", true) => {
            "Add alliteration: let nearby stressed syllables start with the same consonant sound."
        }
        ("sound.alliteration", false) | ("sound.alliteration_initial", false) => "Reduce alliteration among nearby words.",
        ("sound.consonance", true) => "Let nearby words end on the same consonant sounds.",
        ("sound.consonance", false) => "Vary the final consonants of nearby words.",
        ("word.syllables_mean", true) => "Use longer, more Latinate words where they fit.",
        ("word.syllables_mean", false) => "Prefer short, plain words over long Latinate ones.",
        ("word.mono_frac", true) => "Use more one-syllable words.",
        ("word.mono_frac", false) => "Use fewer one-syllable words; more varied word lengths.",
        _ => "Adjust the prose in the requested direction.",
    }
}

/// A short plain name for a signal, for the brief and the notes.
fn label(signal: &str) -> String {
    match signal {
        "sound.stop_frac" => "the share of stop consonants (p, b, t, d, k, g)",
        "sound.fric_frac" => "the share of fricatives (f, v, th, s, z, sh)",
        "sound.sonorant_frac" => "the share of soft consonants (l, r, m, n, w, y)",
        "sound.sibilant_frac" => "the amount of hiss (s, z, sh)",
        "sound.hardness" => "consonant hardness",
        "sound.assonance" => "vowel echo (assonance)",
        "sound.assonance_same_word" => "vowel echo from repeated words",
        "sound.alliteration" => "alliteration on stressed syllables",
        "sound.alliteration_initial" => "word-initial alliteration",
        "sound.consonance" => "repeated final consonants (consonance)",
        "word.syllables_mean" => "syllables per word",
        "word.mono_frac" => "the share of one-syllable words",
        "sentence.length" => "sentence length (words)",
        "sentence.contrast" => "the change in length between neighbouring sentences",
        "pause.density" => "pauses per 100 words",
        "pause.comma" => "commas per 100 words",
        "pause.semicolon" => "semicolons per 100 words",
        "pause.colon" => "colons per 100 words",
        "pause.dash" => "dashes per 100 words",
        "pause.paren" => "brackets per 100 words",
        "pause.ellipsis" => "ellipses per 100 words",
        "pause.span_mean" => "words between pauses",
        "echo.near" => "nearby repetition of word stems",
        "echo.far" => "long-range word repetition",
        "echo.exact_near" => "nearby repetition of exact words",
        "lex.concreteness" => "concreteness of vocabulary (1–5)",
        "page.dialogue_frac" => "the share of text in dialogue",
        "page.para_words" => "paragraph length (words)",
        "page.dialogue_paras_per_1k" => "dialogue paragraphs per 1,000 words",
        other => other,
    }
    .to_string()
}

/// "¶3, ¶5–7" from sorted 0-based paragraph indices.
fn para_ranges(paras: &[usize]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < paras.len() {
        let mut j = i;
        while j + 1 < paras.len() && paras[j + 1] == paras[j] + 1 {
            j += 1;
        }
        out.push(if j > i { format!("¶{}–{}", paras[i] + 1, paras[j] + 1) } else { format!("¶{}", paras[i] + 1) });
        i = j + 1;
    }
    out.join(", ")
}

fn fmt_num(x: f64) -> String {
    if x.abs() >= 10.0 {
        format!("{x:.0}")
    } else if x.abs() >= 1.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.2}")
    }
}

/// Is the paragraph a list item or quotation block (not ordinary prose)?
fn structural(text: &str, span: (usize, usize)) -> bool {
    let t = text[span.0..span.1].trim_start();
    t.starts_with('>') || t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ")
}

/// Plan a one-shot mix: transforms, re-analysis, targets, flagged paragraphs, islands, batches.
pub fn plan(src: &str, lex: &Lexicon, cfg: &Config, preset: &Preset) -> Result<Plan, String> {
    preset.validate(true)?;
    let mut cfg = cfg.clone();
    cfg.include_samples = true;
    cfg.signals = Vec::new();
    cfg.streams = vec![Stream::All, Stream::Narration, Stream::Dialogue];
    let report_original = analyze(src, lex, &cfg)?;
    let transforms = transform::run(src, lex, &preset.transforms, cfg.quote_style)?;
    let post = transforms.text.clone();
    let report_post = analyze(&post, lex, &cfg)?;
    let mut warnings = Vec::new();

    // Freeze the targets against the original.
    let mut targets = Vec::new();
    for t in &preset.targets {
        let v = values(&report_original, &t.signal, t.stream);
        let original = location(&report_original, &t.signal, t.stream)
            .ok_or_else(|| format!("target '{}' ({}): no samples in this chapter", t.signal, t.stream.as_str()))?;
        let sigma = robust_sigma(&v).ok_or_else(|| format!("target '{}' ({}): the signal does not vary in this chapter", t.signal, t.stream.as_str()))?;
        let center = original + t.delta * sigma;
        targets.push(Resolved {
            signal: t.signal.clone(),
            stream: t.stream,
            delta: t.delta,
            weight: t.weight,
            tolerance: t.tolerance,
            sigma: round(sigma),
            original: round(original),
            center: round(center),
            band: [round(center - t.tolerance * sigma), round(center + t.tolerance * sigma)],
        });
    }
    let target_keys: BTreeSet<(String, Stream)> = targets.iter().map(|t| (t.signal.clone(), t.stream)).collect();
    let mut monitors = Vec::new();
    for (id, sig) in &report_original.signals {
        for stream in [Stream::All, Stream::Narration, Stream::Dialogue] {
            if !sig.streams.contains_key(stream.as_str()) || target_keys.contains(&(id.to_string(), stream)) {
                continue;
            }
            let v = values(&report_original, id, stream);
            if let (Some(c), Some(s)) = (location(&report_original, id, stream), robust_sigma(&v)) {
                monitors.push(Monitor { signal: id.to_string(), stream, center: c, sigma: s });
            }
        }
    }
    let met = targets.iter().all(|t| location(&report_post, &t.signal, t.stream).is_some_and(|x| outside(x, t) == 0.0));

    // Flag paragraphs.
    let doc = text::parse(&post, cfg.quote_style);
    let m = &preset.mix;
    let np = doc.paragraphs.len();
    let mut flags: Vec<Vec<(usize, f64)>> = vec![Vec::new(); np];
    if !met {
        for (ti, t) in targets.iter().enumerate() {
            if t.delta == 0.0 {
                continue;
            }
            let dir = t.delta.signum();
            for (pi, p) in doc.paragraphs.iter().enumerate() {
                let words = p.words.1 - p.words.0;
                let narration = words - p.dialogue_words;
                if words < m.min_para_words || (!m.rewrite_dialogue && narration < 5) || structural(&post, p.span) {
                    continue;
                }
                let (v, _) = local(&report_post, &t.signal, t.stream, p.span.0, p.span.1);
                if let Some(v) = v {
                    let gap = (t.center - v) * dir / t.sigma;
                    if gap > t.tolerance {
                        flags[pi].push((ti, gap * t.weight));
                    }
                }
            }
        }
    }

    // Islands: contiguous runs of flagged paragraphs within a scene; whole scenes in full scope.
    let mut islands: Vec<Island> = Vec::new();
    let para_words = |pi: usize| doc.paragraphs[pi].words.1 - doc.paragraphs[pi].words.0;
    let mk = |paras: [usize; 2], full: bool, flags: &Vec<Vec<(usize, f64)>>| -> Island {
        let mut tset = BTreeSet::new();
        let mut score = 0.0;
        let mut by_target: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (pi, flagged) in flags.iter().enumerate().take(paras[1] + 1).skip(paras[0]) {
            for &(ti, g) in flagged {
                tset.insert(ti);
                score += g;
                by_target.entry(ti).or_default().push(pi);
            }
        }
        let notes = by_target
            .iter()
            .map(|(&ti, ps)| {
                let t = &targets[ti];
                let stream = if t.stream == Stream::All { String::new() } else { format!(" in the {}", t.stream.as_str()) };
                format!("{}: {}{stream} is {}", para_ranges(ps), label(&t.signal), if t.delta > 0.0 { "low" } else { "high" })
            })
            .collect();
        Island {
            id: 0,
            paras,
            scene: doc.paragraphs[paras[0]].scene,
            words: (paras[0]..=paras[1]).map(para_words).sum(),
            score: round(score),
            full,
            targets: tset.into_iter().collect(),
            notes,
        }
    };
    if !met {
        let scenes = doc.paragraphs.last().map_or(0, |p| p.scene + 1);
        for sc in 0..scenes {
            let ps: Vec<usize> = (0..np).filter(|&i| doc.paragraphs[i].scene == sc).collect();
            if ps.is_empty() {
                continue;
            }
            let total: usize = ps.iter().map(|&i| para_words(i)).sum();
            let flagged: usize = ps.iter().filter(|&&i| !flags[i].is_empty()).map(|&i| para_words(i)).sum();
            if flagged == 0 {
                continue;
            }
            let full = m.scope == Scope::Full || flagged as f64 > m.auto_full_frac * total as f64;
            if full {
                // Chunks of about chunk_words, at paragraph boundaries.
                let mut start = ps[0];
                let mut acc = 0;
                for &pi in &ps {
                    if acc > 0 && acc + para_words(pi) > m.chunk_words {
                        islands.push(mk([start, pi - 1], true, &flags));
                        start = pi;
                        acc = 0;
                    }
                    acc += para_words(pi);
                }
                islands.push(mk([start, *ps.last().unwrap()], true, &flags));
            } else {
                let mut run: Option<[usize; 2]> = None;
                for &pi in &ps {
                    if flags[pi].is_empty() {
                        if let Some(r) = run.take() {
                            islands.push(mk(r, false, &flags));
                        }
                    } else {
                        run = Some(match run {
                            Some([a, _]) => [a, pi],
                            None => [pi, pi],
                        });
                    }
                }
                if let Some(r) = run {
                    islands.push(mk(r, false, &flags));
                }
            }
        }
    }
    for (i, isl) in islands.iter_mut().enumerate() {
        isl.id = i;
    }
    // Spend only on the worst islands.
    let mut dropped = Vec::new();
    if m.max_islands > 0 && islands.len() > m.max_islands {
        let mut order: Vec<usize> = (0..islands.len()).collect();
        order.sort_by(|&a, &b| islands[b].score.partial_cmp(&islands[a].score).unwrap().then(a.cmp(&b)));
        dropped = order[m.max_islands..].to_vec();
        dropped.sort();
    }

    // Batches.
    let mut batches: Vec<Batch> = Vec::new();
    let in_island = |pi: usize| islands.iter().any(|i| i.paras[0] <= pi && pi <= i.paras[1]);
    let mut cur: Option<Batch> = None;
    let mut last_full_in_scene: BTreeMap<usize, usize> = BTreeMap::new();
    for isl in islands.iter().filter(|i| !dropped.contains(&i.id)) {
        if isl.full {
            if let Some(b) = cur.take() {
                batches.push(b);
            }
            let id = batches.len();
            let prev = last_full_in_scene.get(&isl.scene).copied();
            let context: Vec<usize> = (isl.paras[0].saturating_sub(m.context_before)..isl.paras[0])
                .filter(|&pi| doc.paragraphs[pi].scene == isl.scene)
                .collect();
            batches.push(Batch { id, islands: vec![isl.id], context, rewrite_words: isl.words, prev });
            last_full_in_scene.insert(isl.scene, id);
            continue;
        }
        let fits = cur.as_ref().is_some_and(|b| {
            b.rewrite_words + isl.words <= m.batch_words && islands[*b.islands.last().unwrap()].scene == isl.scene
        });
        if !fits {
            if let Some(b) = cur.take() {
                batches.push(b);
            }
            cur = Some(Batch { id: 0, islands: Vec::new(), context: Vec::new(), rewrite_words: 0, prev: None });
        }
        let b = cur.as_mut().unwrap();
        b.islands.push(isl.id);
        b.rewrite_words += isl.words;
    }
    if let Some(b) = cur.take() {
        batches.push(b);
    }
    for (i, b) in batches.iter_mut().enumerate() {
        b.id = i;
        if b.prev.is_none() && !islands[b.islands[0]].full {
            let mut ctx = BTreeSet::new();
            for &ii in &b.islands {
                let isl = &islands[ii];
                for pi in isl.paras[0].saturating_sub(m.context_before)..isl.paras[0] {
                    ctx.insert(pi);
                }
                for pi in isl.paras[1] + 1..(isl.paras[1] + 1 + m.context_after).min(np) {
                    ctx.insert(pi);
                }
            }
            b.context = ctx.into_iter().filter(|&pi| !in_island(pi) && doc.paragraphs[pi].scene == islands[b.islands[0]].scene).collect();
        }
    }

    // The brief.
    let mut brief = String::new();
    for t in &targets {
        if t.delta == 0.0 {
            continue;
        }
        let now = location(&report_post, &t.signal, t.stream).unwrap_or(t.original);
        let stream = if t.stream == Stream::All { String::new() } else { format!(" (in the {})", t.stream.as_str()) };
        brief.push_str(&format!(
            "- {}{} Measured: {} averages about {} now; aim for about {}.\n",
            advice(&t.signal, t.delta > 0.0),
            stream,
            label(&t.signal),
            fmt_num(now),
            fmt_num(t.center)
        ));
    }
    if targets.iter().any(|t| t.signal.starts_with("sound.") || t.signal.starts_with("word.")) {
        warnings.push("sound and word-weight targets are hard for a model to hit by instruction; expect more reverts".into());
    }
    Ok(Plan {
        preset: preset.clone(),
        original: src.to_string(),
        post,
        transforms,
        report_original,
        report_post,
        targets,
        monitors,
        met,
        doc,
        islands,
        dropped,
        batches,
        brief,
        warnings,
        cfg,
    })
}

// ---------------------------------------------------------------------------------------------
// Prompts
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct Prompt {
    pub batch: usize,
    pub system: String,
    pub user: String,
    /// Paragraph ids (1-based) the reply must contain.
    pub ids: Vec<usize>,
    pub est_in_tokens: usize,
    pub est_out_tokens: usize,
}

pub const SYSTEM: &str = "You are a meticulous fiction line editor. You revise prose to change how it sounds and flows while keeping its meaning: the same events in the same order, the same facts, names and numbers, the same point of view, tense and voice. You never summarise, add events, or drop details. You reply only in the requested format.";

/// Estimated tokens for a piece of text (about four characters a token).
pub fn est_tokens(s: &str) -> usize {
    s.chars().count().div_ceil(4)
}

impl Plan {
    fn para_text(&self, pi: usize) -> &str {
        let (a, b) = self.doc.paragraphs[pi].span;
        &self.post[a..b]
    }

    /// Render a batch's prompt. `rewritten` holds already-rewritten paragraph text (1-based ids),
    /// used as context for full-scope chunks. `reasons` adds repair notes per island.
    pub fn render(&self, batch: usize, rewritten: &BTreeMap<usize, String>, reasons: &BTreeMap<usize, Vec<String>>) -> Prompt {
        self.render_batch(&self.batches[batch], rewritten, reasons)
    }

    /// Batches for a repair round: the original batches restricted to the given islands.
    pub fn repair_batches(&self, islands: &[usize]) -> Vec<Batch> {
        self.batches
            .iter()
            .filter_map(|b| {
                let isl: Vec<usize> = b.islands.iter().copied().filter(|i| islands.contains(i)).collect();
                if isl.is_empty() {
                    return None;
                }
                let words = isl.iter().map(|&i| self.islands[i].words).sum();
                Some(Batch { id: b.id, islands: isl, context: b.context.clone(), rewrite_words: words, prev: None })
            })
            .collect()
    }

    pub fn render_batch(&self, b: &Batch, rewritten: &BTreeMap<usize, String>, reasons: &BTreeMap<usize, Vec<String>>) -> Prompt {
        let batch = b.id;
        let m = &self.preset.mix;
        let mut u = String::from("Revise the paragraphs inside <rewrite> according to the brief.\n\n<brief>\n");
        u.push_str(&self.brief);
        u.push_str("Constraints:\n- Keep every name, number and fact, and who does what, in the same order.\n");
        u.push_str("- Keep the point of view, tense and the author's voice.\n");
        if !m.rewrite_dialogue {
            u.push_str("- Do not change any words inside quotation marks. Revise only the narration around them.\n");
        }
        u.push_str("- Keep Markdown emphasis (*italics*) on the same words.\n");
        u.push_str(&format!(
            "- Keep each paragraph between {:.0}% and {:.0}% of its original length.\n",
            m.length_ratio[0] * 100.0,
            m.length_ratio[1] * 100.0
        ));
        u.push_str("- You may split a paragraph in two with a blank line, but never merge paragraphs or move text between them.\n</brief>\n\n");
        let notes: Vec<&String> = b.islands.iter().flat_map(|&i| self.islands[i].notes.iter()).collect();
        if !notes.is_empty() {
            u.push_str("Where the gaps are:\n");
            for n in notes.iter().take(40) {
                u.push_str(&format!("- {n}\n"));
            }
            u.push('\n');
        }
        let rs: Vec<&String> = b.islands.iter().filter_map(|i| reasons.get(i)).flatten().collect();
        if !rs.is_empty() {
            u.push_str("A previous attempt at these paragraphs was rejected because:\n");
            for r in rs {
                u.push_str(&format!("- {r}\n"));
            }
            u.push('\n');
        }
        if !b.context.is_empty() {
            u.push_str("<context note=\"read-only: do not rewrite or repeat\">\n");
            for &pi in &b.context {
                let t = rewritten.get(&(pi + 1)).map(String::as_str).unwrap_or_else(|| self.para_text(pi));
                u.push_str(&format!("<c id=\"{}\">{}</c>\n", pi + 1, t));
            }
            u.push_str("</context>\n\n");
        }
        u.push_str("<rewrite>\n");
        let mut ids = Vec::new();
        for &ii in &b.islands {
            let isl = &self.islands[ii];
            for pi in isl.paras[0]..=isl.paras[1] {
                u.push_str(&format!("<p id=\"{}\">{}</p>\n", pi + 1, self.para_text(pi)));
                ids.push(pi + 1);
            }
        }
        u.push_str("</rewrite>\n\nReply with each paragraph from <rewrite>, in order, as <p id=\"N\">revised text</p>. Include every id exactly once. Output nothing else.");
        let est_out = (b.rewrite_words as f64 * 1.45) as usize + 12 * ids.len() + 16;
        Prompt { batch, est_in_tokens: est_tokens(SYSTEM) + est_tokens(&u), system: SYSTEM.to_string(), user: u, ids, est_out_tokens: est_out }
    }
}

/// Problems that cannot be tied to one expected paragraph are filed under this id; any entry
/// here means the whole batch is reverted.
pub const BATCH_PROBLEM: usize = 0;

/// Parse `<p id="N">…</p>` blocks. Returns the texts by id and a list of problems by id
/// (missing, duplicated, malformed). Unknown ids, bad tags and stray text between paragraphs are
/// filed under [`BATCH_PROBLEM`]. Text before the first and after the last paragraph is ignored.
/// Nothing is guessed.
pub fn parse_reply(reply: &str, expected: &[usize]) -> (BTreeMap<usize, String>, BTreeMap<usize, String>) {
    let mut found: BTreeMap<usize, String> = BTreeMap::new();
    let mut problems: BTreeMap<usize, String> = BTreeMap::new();
    let batch = |problems: &mut BTreeMap<usize, String>, msg: String| {
        problems.entry(BATCH_PROBLEM).and_modify(|e| e.push_str(&format!("; {msg}"))).or_insert(msg);
    };
    let mut rest = reply;
    let mut first = true;
    while let Some(k) = rest.find("<p") {
        let between = &rest[..k];
        if !first && !between.trim().is_empty() {
            batch(&mut problems, "text between paragraphs".into());
        }
        first = false;
        let after = &rest[k + 2..];
        // `<p id=…>` exactly: a space must follow `<p` (not `<pid=…>` or `<para>`).
        if !after.starts_with([' ', '\t']) {
            batch(&mut problems, "malformed paragraph tag".into());
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else {
            batch(&mut problems, "unterminated tag".into());
            break;
        };
        // Exactly id="N" or id='N', nothing else.
        let attrs = after[..gt].trim();
        let id = attrs
            .strip_prefix("id=")
            .and_then(|v| v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).or_else(|| v.strip_prefix('\'').and_then(|v| v.strip_suffix('\''))))
            .filter(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
            .and_then(|d| d.parse::<usize>().ok());
        let body_start = &after[gt + 1..];
        let Some(end) = body_start.find("</p>") else {
            match id {
                Some(id) if expected.contains(&id) => {
                    problems.insert(id, "unterminated paragraph".into());
                }
                _ => batch(&mut problems, "unterminated paragraph".into()),
            }
            break;
        };
        let body = body_start[..end].trim().to_string();
        rest = &body_start[end + 4..];
        let Some(id) = id.filter(|i| expected.contains(i)) else {
            batch(&mut problems, format!("unexpected paragraph tag <p {attrs}>"));
            continue;
        };
        if body.contains("<p") || body.contains("<c ") || body.contains("</c>") || body.is_empty() {
            problems.insert(id, "malformed paragraph".into());
            continue;
        }
        if found.contains_key(&id) {
            problems.insert(id, "duplicated paragraph id".into());
            continue;
        }
        found.insert(id, body);
    }
    // Anything tag-like left after the last paragraph (a stray `</p>`) means the reply is not
    // the shape asked for.
    if rest.contains("</p") || rest.contains("<p") {
        batch(&mut problems, "stray paragraph tag after the last paragraph".into());
    }
    for id in expected {
        if !found.contains_key(id) && !problems.contains_key(id) {
            problems.insert(*id, "missing paragraph id".into());
        }
    }
    for id in problems.keys() {
        found.remove(id);
    }
    (found, problems)
}

// ---------------------------------------------------------------------------------------------
// Assembly and the score gate
// ---------------------------------------------------------------------------------------------

/// Replacement paragraphs for one island, by 0-based paragraph index.
pub type Rewrite = BTreeMap<usize, String>;

#[derive(Debug, Clone, Serialize)]
pub struct IslandFate {
    pub island: usize,
    pub paras: [usize; 2],
    pub words: usize,
    /// kept, reverted, not_sent, repaired
    pub fate: String,
    pub reasons: Vec<String>,
    pub warnings: Vec<String>,
    /// Target movement in this island: signal → [before, after] local values.
    pub moves: BTreeMap<String, [Option<f64>; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words_after: Option<usize>,
    /// Where the island sits in the output text (UTF-8 byte offsets), for front ends.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<[usize; 2]>,
}

impl Plan {
    /// Build the text with some islands replaced. Returns it and each island's span in it.
    pub fn assemble(&self, chosen: &BTreeMap<usize, Rewrite>) -> (String, BTreeMap<usize, [usize; 2]>) {
        let mut out = String::with_capacity(self.post.len() + 256);
        let mut spans = BTreeMap::new();
        let mut last = 0;
        let mut repl: BTreeMap<usize, &String> = BTreeMap::new();
        for rw in chosen.values() {
            for (pi, t) in rw {
                repl.insert(*pi, t);
            }
        }
        let starts: BTreeMap<usize, usize> = self.islands.iter().map(|i| (i.paras[0], i.id)).collect();
        let ends: BTreeMap<usize, usize> = self.islands.iter().map(|i| (i.paras[1], i.id)).collect();
        let mut open: Option<(usize, usize)> = None;
        for (pi, p) in self.doc.paragraphs.iter().enumerate() {
            out.push_str(&self.post[last..p.span.0]);
            if let Some(&id) = starts.get(&pi) {
                open = Some((id, out.len()));
            }
            match repl.get(&pi) {
                Some(t) => out.push_str(t),
                None => out.push_str(&self.post[p.span.0..p.span.1]),
            }
            last = p.span.1;
            if let (Some(&id), Some((oid, start))) = (ends.get(&pi), open) {
                if id == oid {
                    spans.insert(id, [start, out.len()]);
                    open = None;
                }
            }
        }
        out.push_str(&self.post[last..]);
        (out, spans)
    }

    fn analyze_text(&self, text: &str, lex: &Lexicon) -> Report {
        analyze(text, lex, &self.cfg).expect("configuration validated in plan")
    }

    fn edit_cost(&self, chosen: &BTreeMap<usize, Rewrite>) -> f64 {
        let total = self.post.chars().count().max(1) as f64;
        let mut cost = 0.0;
        for (ii, rw) in chosen {
            let isl = &self.islands[*ii];
            let old: Vec<&str> = (isl.paras[0]..=isl.paras[1]).map(|pi| self.para_text(pi)).collect();
            let new: Vec<&str> = (isl.paras[0]..=isl.paras[1]).map(|pi| rw.get(&pi).map(String::as_str).unwrap_or(self.para_text(pi))).collect();
            cost += distance(&old.join("\n\n"), &new.join("\n\n"));
        }
        cost / total
    }

    fn objective_of(&self, report: &Report, chosen: &BTreeMap<usize, Rewrite>) -> Objective {
        objective(report, &self.targets, self.edit_cost(chosen), self.preset.mix.edit_cost_weight)
    }

    /// The objective of the post-transform text (nothing rewritten).
    pub fn baseline_objective(&self) -> Objective {
        objective(&self.report_post, &self.targets, 0.0, self.preset.mix.edit_cost_weight)
    }

    /// The score gate. `kept` is already accepted; `candidates` are new rewrites. Returns the
    /// accepted set (kept plus surviving candidates) and a fate for each candidate. The result
    /// never scores worse on the objective than the post-transform text.
    pub fn gate(
        &self,
        lex: &Lexicon,
        kept: &BTreeMap<usize, Rewrite>,
        candidates: &BTreeMap<usize, Rewrite>,
    ) -> (BTreeMap<usize, Rewrite>, Vec<IslandFate>) {
        let m = &self.preset.mix;
        let (base_text, base_spans) = self.assemble(kept);
        let base_report = self.analyze_text(&base_text, lex);
        let base_obj = self.objective_of(&base_report, kept);
        let mut fates = Vec::new();
        let mut passed: Vec<(usize, f64)> = Vec::new(); // (island, objective delta)
        // Candidates after paragraph-level restores (see below).
        let mut patched: BTreeMap<usize, Rewrite> = BTreeMap::new();
        for (&ii, rw) in candidates {
            let isl = &self.islands[ii];
            let mut fate = IslandFate {
                island: ii,
                paras: isl.paras,
                words: isl.words,
                fate: "reverted".into(),
                reasons: Vec::new(),
                warnings: Vec::new(),
                moves: BTreeMap::new(),
                words_after: None,
                span: None,
            };
            let members: Vec<usize> = (isl.paras[0]..=isl.paras[1]).collect();
            if rw.keys().copied().collect::<Vec<_>>() != members {
                fate.reasons.push("the replacement does not match the island's paragraphs".into());
                fates.push(fate);
                continue;
            }
            // Hard checks, paragraph by paragraph. A paragraph that fails one is put back as it
            // was and the rest of the island is judged without it, so one dropped "not" does not
            // throw away a whole scene. The island is reverted outright when the reply is
            // malformed, or when more than half of its changed paragraphs fail.
            let mut rw = rw.clone();
            let mut failed: Vec<(usize, Vec<String>)> = Vec::new();
            for &pi in &members {
                let before = fate.reasons.len();
                self.hard_checks(lex, pi, &rw[&pi], &mut fate);
                if fate.reasons.len() > before {
                    failed.push((pi, fate.reasons.drain(before..).collect()));
                }
            }
            // Two paragraphs rewritten into the same text: the second is a copy.
            {
                let norm = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
                let mut seen: BTreeMap<String, usize> = BTreeMap::new();
                for &pi in &members {
                    let n = norm(&rw[&pi]);
                    if n == norm(self.para_text(pi)) || n.split(' ').count() < 6 {
                        continue;
                    }
                    if let Some(&first) = seen.get(&n) {
                        if !failed.iter().any(|(f, _)| *f == pi) {
                            failed.push((pi, vec![format!("¶{}: same text as the rewritten ¶{}", pi + 1, first + 1)]));
                        }
                    } else {
                        seen.insert(n, pi);
                    }
                }
            }
            let changed = members.iter().filter(|&&pi| rw[&pi].trim() != self.para_text(pi).trim()).count();
            let malformed = failed.iter().any(|(_, rs)| rs.iter().any(|r| r.contains("malformed")));
            if malformed || failed.len() * 2 > changed.max(1) {
                fate.reasons.extend(failed.into_iter().flat_map(|(_, rs)| rs));
                fate.reasons.dedup();
                fates.push(fate);
                continue;
            }
            for (pi, rs) in failed {
                rw.insert(pi, self.para_text(pi).to_string());
                for r in rs {
                    fate.warnings.push(format!("{r}; ¶{} kept as it was", pi + 1));
                }
            }
            let mut trial = kept.clone();
            trial.insert(ii, rw.clone());
            let (text, spans) = self.assemble(&trial);
            let [na, nb] = spans[&ii];
            let [oa, ob] = base_spans[&ii];
            let old_txt = &base_text[oa..ob];
            let new_txt = &text[na..nb];
            let _ = old_txt;
            let new_words = text::parse(new_txt, self.doc.quote_style).words.len();
            fate.words_after = Some(new_words);
            let ratio = new_words as f64 / isl.words.max(1) as f64;
            if ratio < m.length_ratio[0] || ratio > m.length_ratio[1] {
                fate.reasons.push(format!("length changed to {:.0}% of the original (allowed {:.0}–{:.0}%)", ratio * 100.0, m.length_ratio[0] * 100.0, m.length_ratio[1] * 100.0));
            }
            let report = self.analyze_text(&text, lex);
            // Target movement.
            let mut moved_right = false;
            for &ti in &isl.targets {
                let t = &self.targets[ti];
                let (before, _) = local(&base_report, &t.signal, t.stream, oa, ob);
                let (after, _) = local(&report, &t.signal, t.stream, na, nb);
                fate.moves.insert(format!("{}@{}", t.signal, t.stream.as_str()), [before.map(round), after.map(round)]);
                if let (Some(b), Some(a)) = (before, after) {
                    let dir = t.delta.signum();
                    if (a - b) * dir > 1e-9 {
                        moved_right = true;
                    }
                    if (a - b) * dir < -0.25 * t.sigma {
                        fate.reasons.push(format!("moved {} the wrong way", label(&t.signal)));
                    }
                }
                // Overshoot: the chapter value crosses the far edge of the band (judged on the
                // chapter, since a short island can legitimately run past the band locally).
                let dir = t.delta.signum();
                let (cb, ca) = (location(&base_report, &t.signal, t.stream), location(&report, &t.signal, t.stream));
                if let (Some(cb), Some(ca)) = (cb, ca) {
                    let beyond = |x: f64| (x - t.center) * dir > t.tolerance * t.sigma + 1e-12;
                    if beyond(ca) && !beyond(cb) {
                        fate.reasons.push(format!("overshot the {} band", label(&t.signal)));
                    }
                }
            }
            if !isl.targets.is_empty() && !moved_right {
                fate.reasons.push("did not move its target signal in the requested direction".into());
            }
            // Collateral drift.
            for mon in &self.monitors {
                let (b, nb_) = local(&base_report, &mon.signal, mon.stream, oa, ob);
                let (a, na_) = local(&report, &mon.signal, mon.stream, na, nb);
                if nb_ < 3 || na_ < 3 {
                    continue;
                }
                let (Some(b), Some(a)) = (b, a) else { continue };
                let tol = 0.5;
                let d = |x: f64| ((x - mon.center).abs() / mon.sigma - tol).max(0.0);
                if d(a) - d(b) > m.drift_veto {
                    fate.reasons.push(format!("collateral drift: {} ({}) moved {:.1} sigma further out", label(&mon.signal), mon.stream.as_str(), d(a) - d(b)));
                    break;
                }
            }
            // Objective.
            let obj = self.objective_of(&report, &trial);
            if obj.total > base_obj.total + 1e-12 {
                fate.reasons.push(format!("raised the objective ({:.4} → {:.4})", base_obj.total, obj.total));
            }
            if fate.reasons.is_empty() {
                fate.fate = "kept".into();
                passed.push((ii, obj.total - base_obj.total));
                patched.insert(ii, rw);
            }
            fates.push(fate);
        }
        // Combined check: never worse than the post-transform text. Revert worst first.
        let mut accepted = kept.clone();
        for (ii, _) in &passed {
            accepted.insert(*ii, patched[ii].clone());
        }
        // Never worse than the post-transform text, nor than what earlier rounds already kept.
        let floor = self.baseline_objective().total.min(base_obj.total);
        let mut order = passed.clone();
        order.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap().then(a.0.cmp(&b.0)));
        // Islands that each stay inside a band can still carry the chapter past it together.
        let overshoots = |r: &Report| {
            self.targets.iter().any(|t| {
                let dir = t.delta.signum();
                let beyond = |x: f64| (x - t.center) * dir > t.tolerance * t.sigma + 1e-12;
                match (location(&base_report, &t.signal, t.stream), location(r, &t.signal, t.stream)) {
                    (Some(b), Some(a)) => beyond(a) && !beyond(b),
                    _ => false,
                }
            })
        };
        let mut oi = 0;
        loop {
            let (t, _) = self.assemble(&accepted);
            let r = self.analyze_text(&t, lex);
            let obj = self.objective_of(&r, &accepted);
            let over = overshoots(&r);
            if (obj.total <= floor + 1e-12 && !over) || oi >= order.len() {
                if obj.total > floor + 1e-12 || over {
                    // Kept islands from an earlier round push it over: drop everything.
                    for f in fates.iter_mut().filter(|f| f.fate == "kept") {
                        f.fate = "reverted".into();
                        f.reasons.push(if over { "together with the other kept islands it overshot a target band".into() } else { "the combined result scored worse than the transformed text".into() });
                    }
                    accepted = kept.clone();
                }
                break;
            }
            let (worst, _) = order[oi];
            oi += 1;
            accepted.remove(&worst);
            if let Some(f) = fates.iter_mut().find(|f| f.island == worst) {
                f.fate = "reverted".into();
                f.reasons.push(if over { "reverted so the combined chapter does not overshoot a target band".into() } else { "reverted so the combined chapter does not score worse than the transformed text".into() });
            }
        }
        (accepted, fates)
    }

    /// Hard checks for one paragraph `pi` against its replacement `new`.
    fn hard_checks(&self, lex: &Lexicon, pi: usize, new: &str, fate: &mut IslandFate) {
        let m = &self.preset.mix;
        let old = self.para_text(pi);
        let n = pi + 1;
        if new.contains("<p") || new.contains("</p>") || new.trim().is_empty() {
            fate.reasons.push(format!("¶{n}: malformed paragraph text"));
            return;
        }
        // A paragraph must not be replaced by a copy of another one.
        let norm = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let new_n = norm(new);
        let old_n = norm(old);
        // An unchanged paragraph passes every check (the chapter may legitimately repeat one).
        if new_n == old_n {
            return;
        }
        for (qi, _) in self.doc.paragraphs.iter().enumerate() {
            if qi == pi {
                continue;
            }
            let other = norm(self.para_text(qi));
            // A text the paragraph already contained is not a copy.
            if old_n.contains(&other) {
                continue;
            }
            if other.split(' ').count() >= 6 && new_n.contains(&other) {
                fate.reasons.push(format!("¶{n}: copies ¶{} instead of revising its own text", qi + 1));
                break;
            }
        }
        // Per-paragraph length, for paragraphs long enough to measure.
        let (ow, nw) = (old.split_whitespace().count(), new.split_whitespace().count());
        if ow >= m.min_para_words {
            let r = nw as f64 / ow as f64;
            if r < m.length_ratio[0] || r > m.length_ratio[1] {
                fate.reasons.push(format!("¶{n}: length changed to {:.0}% of the original", r * 100.0));
            }
        }
        if numbers(old) != numbers(new) {
            fate.reasons.push(format!("¶{n}: numbers changed"));
        }
        if name_sequence(old, &lex.project_names) != name_sequence(new, &lex.project_names) {
            fate.reasons.push(format!("¶{n}: project names changed or reordered"));
        }
        for lit in &self.preset.transforms.locked {
            if !lit.is_empty() && old.matches(lit.as_str()).count() != new.matches(lit.as_str()).count() {
                fate.reasons.push(format!("¶{n}: locked text '{lit}' changed"));
            }
        }
        // Parse both with the style the chapter resolved for this paragraph.
        let style = self.doc.paragraphs[pi].style;
        let (od, nd) = (text::parse(old, style), text::parse(new, style));
        if m.rewrite_dialogue {
            let opens = |d: &Doc| d.quotes.iter().filter(|q| q.role == QuoteRole::Open).count();
            if opens(&od) != opens(&nd) {
                fate.reasons.push(format!("¶{n}: the number of quotations changed"));
            }
        } else if quoted(&od, old) != quoted(&nd, new) {
            fate.reasons.push(format!("¶{n}: dialogue wording changed"));
        }
        let (n0, n1) = (negations(&od), negations(&nd));
        if n0 != n1 {
            let msg = format!("¶{n}: negation count changed ({n0} → {n1})");
            if m.hard_negation {
                fate.reasons.push(msg);
            } else {
                fate.warnings.push(msg);
            }
        }
        let (a0, a1) = (attributions(&od), attributions(&nd));
        if a0 != a1 {
            let msg = format!("¶{n}: speech attribution count changed ({a0} → {a1})");
            if m.hard_attribution {
                fate.reasons.push(msg);
            } else {
                fate.warnings.push(msg);
            }
        }
        // Other capitalised words (likely names): a warning, including sentence-initial ones.
        let caps = |d: &Doc| {
            let mut v: Vec<String> = d.words.iter().filter(|w| w.capitalised && !(w.sentence_initial && lex.is_stopword(&w.lower))).map(|w| w.lower.clone()).collect();
            v.sort();
            v.dedup();
            v
        };
        let (c0, c1) = (caps(&od), caps(&nd));
        let lost: Vec<&String> = c0.iter().filter(|c| !c1.contains(c)).collect();
        if !lost.is_empty() {
            fate.warnings.push(format!("¶{n}: capitalised words dropped: {}", lost.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
        }
    }
}

/// The text of every quotation (between primary opening and closing marks), whitespace-normalised.
fn quoted(d: &Doc, src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for q in &d.quotes {
        match q.role {
            QuoteRole::Open => {
                // A new opener while one is still open (speech running on across paragraphs):
                // keep what the first one covered rather than losing it.
                if let Some(s) = start.take() {
                    out.push(format!("{}…(open)", src[s..q.span.0].split_whitespace().collect::<Vec<_>>().join(" ").replace('’', "'")));
                }
                start = Some(q.span.1);
            }
            QuoteRole::Close => {
                if let Some(s) = start.take() {
                    out.push(src[s..q.span.0].split_whitespace().collect::<Vec<_>>().join(" ").replace('’', "'"));
                }
            }
            _ => {}
        }
    }
    // An unclosed quotation (speech continuing into the next paragraph) runs to the end.
    if let Some(s) = start {
        out.push(format!("{}…(open)", src[s..].split_whitespace().collect::<Vec<_>>().join(" ").replace('’', "'")));
    }
    out
}

/// Every number in order, with its sign and decimal or thousands separators (Unicode digits and
/// vulgar fractions included). "−5" and "5" differ; so do "20 … 5" and "5 … 20".
fn numbers(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut v = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_numeric() {
            let mut cur = String::new();
            // A sign directly before the number, itself after a space, bracket or the start.
            if i > 0 && matches!(chars[i - 1], '-' | '−' | '–' | '+') && (i < 2 || chars[i - 2].is_whitespace() || "([{\"'“‘".contains(chars[i - 2])) {
                cur.push(if chars[i - 1] == '+' { '+' } else { '-' });
            }
            // A leading decimal point: ".5" is not "5".
            if i > 0 && chars[i - 1] == '.' && (i < 2 || !chars[i - 2].is_numeric()) {
                cur.push('.');
            }
            while i < chars.len() && (chars[i].is_numeric() || (matches!(chars[i], '.' | ',' | ':' | '/') && i + 1 < chars.len() && chars[i + 1].is_numeric())) {
                cur.push(chars[i]);
                i += 1;
            }
            // A unit stuck to the number: "5%" is not "5".
            if i < chars.len() && matches!(chars[i], '%' | '‰' | '°') {
                cur.push(chars[i]);
            }
            v.push(cur);
        } else {
            i += 1;
        }
    }
    v
}

/// The project names in a paragraph, in order (Unicode case-insensitive, possessives stripped).
fn name_sequence(s: &str, names: &std::collections::HashSet<String>) -> Vec<String> {
    if names.is_empty() {
        return Vec::new();
    }
    s.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’' || c == '-'))
        .map(|w| possessive(&w.trim_matches(['\'', '’', '-']).to_lowercase()).to_string())
        .filter(|w| names.contains(w))
        .collect()
}

fn possessive(w: &str) -> &str {
    w.strip_suffix("'s").or_else(|| w.strip_suffix("’s")).unwrap_or(w)
}

const NEGATIONS: &[&str] = &["not", "no", "never", "nothing", "nobody", "none", "nor", "neither", "nowhere", "without", "cannot"];

fn negations(d: &Doc) -> usize {
    d.words.iter().filter(|w| NEGATIONS.contains(&w.lower.as_str()) || w.lower.ends_with("n't")).count()
}

fn attributions(d: &Doc) -> usize {
    d.words
        .iter()
        .filter(|w| !w.dialogue && SPEECH_VERBS.contains(&w.lower.as_str()) && d.sentences[w.sentence].dialogue_words > 0)
        .count()
}

/// Character edit distance (word-level, scaled, for long texts).
fn distance(a: &str, b: &str) -> f64 {
    let (ac, bc): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if ac.len() * bc.len() <= 16_000_000 {
        return levenshtein(&ac, &bc) as f64;
    }
    let (aw, bw): (Vec<&str>, Vec<&str>) = (a.split_whitespace().collect(), b.split_whitespace().collect());
    let avg = ac.len() as f64 / aw.len().max(1) as f64;
    levenshtein(&aw, &bw) as f64 * avg
}

fn levenshtein<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let sub = prev[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

// ---------------------------------------------------------------------------------------------
// Report
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Default)]
pub struct Usage {
    pub calls: usize,
    pub in_tokens: usize,
    pub out_tokens: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    pub cached: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct CallLog {
    pub batch: usize,
    pub round: u8,
    pub ok: bool,
    pub cached: bool,
    pub in_tokens: usize,
    pub out_tokens: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Problems with the reply, by paragraph id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub reply_problems: BTreeMap<usize, String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TargetReport {
    pub signal: String,
    pub stream: Stream,
    pub delta: f64,
    pub band: [f64; 2],
    pub original: Option<f64>,
    pub post_transform: Option<f64>,
    #[serde(rename = "final")]
    pub final_: Option<f64>,
    pub met: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleSummary {
    pub rule: String,
    pub applied: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct MixReport {
    pub schema: &'static str,
    pub engine: &'static str,
    pub preset: String,
    pub mode: &'static str,
    pub provider: String,
    pub model: String,
    pub dry_run: bool,
    pub targets: Vec<TargetReport>,
    pub objective: BTreeMap<&'static str, Objective>,
    pub transforms: Vec<RuleSummary>,
    pub islands: Vec<IslandFate>,
    pub calls: Vec<CallLog>,
    pub estimate: Usage,
    pub actual: Usage,
    pub unmet: Vec<String>,
    pub warnings: Vec<String>,
    pub judge: &'static str,
    /// Analysis summaries (signal → stream → location) at the three stages.
    pub signals: BTreeMap<&'static str, BTreeMap<String, BTreeMap<String, Option<f64>>>>,
}

fn locations(r: &Report) -> BTreeMap<String, BTreeMap<String, Option<f64>>> {
    let mut out: BTreeMap<String, BTreeMap<String, Option<f64>>> = BTreeMap::new();
    for (id, s) in &r.signals {
        for stream in s.streams.keys() {
            let st = match *stream {
                "narration" => Stream::Narration,
                "dialogue" => Stream::Dialogue,
                _ => Stream::All,
            };
            out.entry(id.to_string()).or_default().insert(stream.to_string(), location(r, id, st).map(round));
        }
    }
    out
}

impl Plan {
    /// Estimated usage for every batch (one round, no repair).
    pub fn estimate(&self) -> Usage {
        let mut u = Usage::default();
        let (none, no_reasons) = (BTreeMap::new(), BTreeMap::new());
        for b in &self.batches {
            let p = self.render(b.id, &none, &no_reasons);
            u.calls += 1;
            u.in_tokens += p.est_in_tokens;
            u.out_tokens += p.est_out_tokens;
        }
        u.cost = self.price(u.in_tokens, u.out_tokens);
        u
    }

    /// Price for reports (rounded).
    pub fn price(&self, in_t: usize, out_t: usize) -> Option<f64> {
        self.price_exact(in_t, out_t).map(round)
    }

    /// Unrounded price, for spend caps. None without prices or if the result is not finite.
    pub fn price_exact(&self, in_t: usize, out_t: usize) -> Option<f64> {
        let p = &self.preset.provider;
        match (p.price_in_per_mtok, p.price_out_per_mtok) {
            (Some(a), Some(b)) => Some((in_t as f64 * a + out_t as f64 * b) / 1e6).filter(|c| c.is_finite() && *c >= 0.0),
            _ => None,
        }
    }

    /// Assemble the final report for a finished (or dry) run. `accepted` is what the gate kept;
    /// the final objective uses the same edit cost as the gate.
    pub fn report(&self, lex: &Lexicon, accepted: &BTreeMap<usize, Rewrite>, fates: Vec<IslandFate>, calls: Vec<CallLog>, dry_run: bool) -> MixReport {
        let (final_text, spans) = self.assemble(accepted);
        let final_report = self.analyze_text(&final_text, lex);
        let mut actual = Usage::default();
        // Failed calls count too when they were (or may have been) billed.
        for c in &calls {
            if c.cached {
                actual.cached += 1;
                continue;
            }
            if c.ok || c.cost.is_some() || c.in_tokens + c.out_tokens > 0 {
                actual.calls += 1;
            }
            actual.in_tokens += c.in_tokens;
            actual.out_tokens += c.out_tokens;
        }
        // Each uncached call is priced by the provider's reported cost, else by the preset's
        // prices. If any billed call can be priced neither way, the total is unknown: a partial
        // sum must never pass for the whole.
        let mut total = Some(0.0);
        for c in calls.iter().filter(|c| !c.cached) {
            let billed = c.ok || c.cost.is_some() || c.in_tokens + c.out_tokens > 0;
            if !billed {
                continue;
            }
            total = match (total, c.cost.or_else(|| self.price(c.in_tokens, c.out_tokens))) {
                (Some(t), Some(x)) => Some(t + x),
                _ => None,
            };
        }
        actual.cost = total.map(round);
        let targets: Vec<TargetReport> = self
            .targets
            .iter()
            .map(|t| {
                let f = location(&final_report, &t.signal, t.stream);
                TargetReport {
                    signal: t.signal.clone(),
                    stream: t.stream,
                    delta: t.delta,
                    band: t.band,
                    original: Some(t.original),
                    post_transform: location(&self.report_post, &t.signal, t.stream).map(round),
                    final_: f.map(round),
                    met: f.is_some_and(|x| outside(x, t) == 0.0),
                }
            })
            .collect();
        let unmet = targets.iter().filter(|t| !t.met).map(|t| format!("{} ({})", t.signal, t.stream.as_str())).collect();
        let mut islands = fates;
        for &d in &self.dropped {
            let isl = &self.islands[d];
            islands.push(IslandFate {
                island: d,
                paras: isl.paras,
                words: isl.words,
                fate: "not_sent".into(),
                reasons: vec!["outside max_islands".into()],
                warnings: Vec::new(),
                moves: BTreeMap::new(),
                words_after: None,
                span: None,
            });
        }
        // Every island, sent or not, gets its byte range in the output text.
        for f in &mut islands {
            f.span = spans.get(&f.island).copied();
        }
        islands.sort_by_key(|f| f.island);
        let mut objectives = BTreeMap::new();
        objectives.insert("original", objective_fn(&self.report_original, &self.targets, self.preset.mix.edit_cost_weight));
        objectives.insert("post_transform", self.baseline_objective());
        objectives.insert("final", self.objective_of(&final_report, accepted));
        let mut signals = BTreeMap::new();
        signals.insert("original", locations(&self.report_original));
        signals.insert("post_transform", locations(&self.report_post));
        signals.insert("final", locations(&final_report));
        let mut warnings = self.warnings.clone();
        for c in &calls {
            if let Some(e) = &c.error {
                warnings.push(format!("batch {}: {e}", c.batch));
            }
        }
        MixReport {
            schema: MIX_SCHEMA,
            engine: env!("CARGO_PKG_VERSION"),
            preset: self.preset.name.clone(),
            mode: "oneshot",
            provider: format!("{:?}", self.preset.provider.name).to_lowercase(),
            model: self.preset.provider.model.clone(),
            dry_run,
            targets,
            objective: objectives,
            transforms: self
                .transforms
                .rules
                .iter()
                .map(|r| RuleSummary { rule: r.rule.to_string(), applied: r.applied, skipped: r.skipped.len() })
                .collect(),
            islands,
            calls,
            estimate: self.estimate(),
            actual,
            unmet,
            warnings,
            judge: "off: meaning preservation rests on the hard checks and the score gate",
            signals,
        }
    }
}

fn objective_fn(r: &Report, targets: &[Resolved], lambda: f64) -> Objective {
    objective(r, targets, 0.0, lambda)
}

#[cfg(test)]
mod tests;
