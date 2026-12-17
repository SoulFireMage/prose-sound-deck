//! The analysis engine: turns a parsed document into signal series (spec §5–6).

use crate::catalogue::{self, SignalMeta};
use crate::config::{BreakAt, Config};
use crate::lexicon::{AssetHashes, Lexicon, Pron, Source};
use crate::phon::{self, Class, Phone};
use crate::stats::{self, round, Summary};
use crate::text::{self, Doc, QuoteStyle, Stream};
use rust_stemmers::{Algorithm, Stemmer};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

mod deps;
mod stress;

pub use deps::{parse_units, DepParser, UnitParse, UnitReport, UnitText};

pub const SCHEMA: &str = "prosedeck.analysis/0.1";

#[derive(Debug, Clone, Serialize)]
pub struct Sample {
    pub span: [usize; 2],
    pub sentences: [usize; 2],
    pub paragraphs: [usize; 2],
    pub scene: usize,
    pub value: Option<f64>,
    pub n: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coverage: Option<BTreeMap<&'static str, usize>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Series {
    pub summary: Summary,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<Sample>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub smoothed: Vec<Option<f64>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SignalOut {
    pub meta: &'static SignalMeta,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<&'static str>,
    pub streams: BTreeMap<&'static str, Series>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VersionBlock {
    pub schema: &'static str,
    pub engine: &'static str,
    pub assets: AssetHashes,
    pub parser: String,
    pub config_hash: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocSummary {
    pub bytes: usize,
    pub words: usize,
    pub sentences: usize,
    pub paragraphs: usize,
    pub scenes: usize,
    pub headings_skipped: usize,
    pub quote_style: QuoteStyle,
    pub dialogue_word_frac: Option<f64>,
    /// Pronunciation sources over all words.
    pub coverage: BTreeMap<&'static str, usize>,
    /// The most frequent words whose pronunciation was guessed: candidates for pronounce.toml.
    pub guessed_words: Vec<(String, usize)>,
    /// Proper nouns detected and masked (when exclude_names is on).
    pub names: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub version: VersionBlock,
    pub config: Config,
    pub document: DocSummary,
    pub resources: BTreeMap<&'static str, &'static str>,
    pub signals: BTreeMap<&'static str, SignalOut>,
}

/// Per-word facts computed once.
struct WordInfo {
    pron: Pron,
    content: bool,
    name: bool,
    syllables: usize,
    /// Stressed vowel phoneme id.
    stressed_vowel: Option<u8>,
    onset: Vec<u8>,
    first_cons: Option<u8>,
    last_cons: Option<u8>,
    stem: String,
}

struct Ctx<'a> {
    doc: &'a Doc,
    cfg: &'a Config,
    info: Vec<WordInfo>,
    /// One POS tag per word, when the model is loaded.
    tags: Option<Vec<u8>>,
}

/// Run the whole analysis.
pub fn analyze(src: &str, lex: &Lexicon, cfg: &Config) -> Result<Report, String> {
    analyze_with(src, lex, cfg, None)
}

/// The analysis, plus the experimental syntax signals (families 7 and 8) when a dependency
/// parser is given. Without one, those signals are left out of the report.
pub fn analyze_with(src: &str, lex: &Lexicon, cfg: &Config, parser: Option<&dyn DepParser>) -> Result<Report, String> {
    cfg.validate()?;
    let doc = text::parse(src, cfg.quote_style);
    let info = word_info(&doc, lex, cfg);
    let tags = lex.tagger().map(|t| t.tag_doc(&doc, src));
    let ctx = Ctx { doc: &doc, cfg, info, tags };

    // The dependency parses, when asked for: only the units of at least MIN_WORDS words go to the
    // parser (shorter ones are never measured).
    let parsed = match parser {
        None => None,
        Some(p) => {
            let units = deps::units(&doc);
            let wanted: Vec<usize> = (0..units.len()).filter(|&k| units[k].words.len() >= deps::MIN_WORDS).collect();
            let mut gaps = text::GapCleaner::new(src);
            let texts: Vec<UnitText> = wanted.iter().map(|&k| deps::unit_text(&mut gaps, &doc, &units[k])).collect();
            let (parses, name) = p.parse(&texts)?;
            if parses.len() != texts.len() {
                return Err(format!("the dependency parser returned {} parses for {} units", parses.len(), texts.len()));
            }
            let mut measured: Vec<Option<deps::Measured>> = (0..units.len()).map(|_| None).collect();
            for (&k, parse) in wanted.iter().zip(&parses) {
                measured[k] = deps::measure(parse, units[k].words.len());
            }
            Some((units, measured, name))
        }
    };
    let mut signals: BTreeMap<&'static str, SignalOut> = BTreeMap::new();
    let mut put = |id: &'static str, stream: Stream, series: Series| {
        let meta = catalogue::meta(id).expect("signal in catalogue");
        signals
            .entry(id)
            .or_insert_with(|| SignalOut { meta, unavailable: None, streams: BTreeMap::new() })
            .streams
            .insert(stream.as_str(), series);
    };

    for &stream in &cfg.streams {
        for (id, series) in grain1(&ctx, stream) {
            put(id, stream, series);
        }
        for (id, series) in grain2(&ctx, stream) {
            put(id, stream, series);
        }
        for (id, series) in grain3(&ctx, lex, stream) {
            put(id, stream, series);
        }
        for (id, series) in sentence_pairs(&ctx, stream) {
            put(id, stream, series);
        }
        for (id, series) in ornament(&ctx, stream) {
            put(id, stream, series);
        }
        for (id, series) in stress::stress(&ctx, stream) {
            put(id, stream, series);
        }
        if let Some((units, measured, _)) = &parsed {
            for (id, series) in deps::syntax(&doc, units, measured, stream, cfg.smooth) {
                put(id, stream, series);
            }
        }
        if stream == Stream::All {
            for (id, series) in page(&ctx) {
                put(id, stream, series);
            }
        }
    }
    let mut resources = BTreeMap::new();
    resources.insert("pronunciation", "ok");
    if ctx.tags.is_some() {
        resources.insert("pos", "ok");
    } else {
        resources.insert("pos", "resource_unavailable");
        for m in catalogue::CATALOGUE.iter().filter(|m| m.needs == "pos") {
            signals.insert(m.id, SignalOut { meta: m, unavailable: Some("resource_unavailable"), streams: BTreeMap::new() });
        }
    }
    if parsed.is_some() {
        resources.insert("deps", "ok");
    }
    if lex.has_concreteness() {
        resources.insert("concreteness", "ok");
    } else {
        resources.insert("concreteness", "resource_unavailable");
        signals.insert(
            "lex.concreteness",
            SignalOut {
                meta: catalogue::meta("lex.concreteness").unwrap(),
                unavailable: Some("resource_unavailable"),
                streams: BTreeMap::new(),
            },
        );
    }
    signals.retain(|id, _| cfg.wants(id));
    if !cfg.include_samples {
        for s in signals.values_mut() {
            for series in s.streams.values_mut() {
                series.samples.clear();
                series.smoothed.clear();
            }
        }
    }

    let document = doc_summary(&ctx);
    Ok(Report {
        version: VersionBlock {
            schema: SCHEMA,
            engine: env!("CARGO_PKG_VERSION"),
            assets: lex.hashes.clone(),
            parser: {
                let pos = match (ctx.tags.is_some(), lex.tagger()) {
                    (true, Some(t)) => format!("pos-perceptron/1 ({})", t.source()),
                    _ => "none (tier 1 only)".into(),
                };
                match &parsed {
                    Some((_, _, name)) => format!("{pos}; deps: {name}"),
                    None => pos,
                }
            },
            config_hash: crate::lexicon::short_hash(&cfg.analysis_key()),
        },
        config: cfg.clone(),
        document,
        resources,
        signals,
    })
}

pub(crate) fn possessive_base(lower: &str) -> &str {
    lower.strip_suffix("'s").or_else(|| lower.strip_suffix('\'')).unwrap_or(lower)
}

/// Two passes (spec §4): tokens capitalised mid-sentence anywhere in the chapter are names,
/// and are then masked wherever they appear capitalised. Plus the project's names.
pub(crate) fn detect_names(doc: &Doc, lex: &Lexicon) -> HashSet<String> {
    let mut names: HashSet<String> = lex.project_names.clone();
    for w in &doc.words {
        if w.capitalised && !w.sentence_initial && !w.all_caps && !w.is_number {
            let base = possessive_base(&w.lower);
            if base != "i" && !base.starts_with("i'") && !lex.is_stopword(base) {
                names.insert(base.to_string());
            }
        }
    }
    names
}

fn word_info(doc: &Doc, lex: &Lexicon, cfg: &Config) -> Vec<WordInfo> {
    let names = detect_names(doc, lex);
    let stemmer = Stemmer::create(Algorithm::English);
    let mut cache: HashMap<(String, bool), Pron> = HashMap::new();
    doc.words
        .iter()
        .map(|w| {
            // Names are never split into prefixes or compounds (detection is independent of exclude_names).
            let split = !(w.capitalised && names.contains(possessive_base(&w.lower)));
            let pron = cache.entry((w.lower.clone(), split)).or_insert_with(|| lex.pron_opts(&w.lower, split)).clone();
            let alpha = w.lower.chars().any(|c| c.is_alphabetic());
            let content = alpha && !w.is_number && !lex.is_stopword(&w.lower);
            let name = cfg.exclude_names && w.capitalised && names.contains(possessive_base(&w.lower));
            let p = &pron.phones;
            let stressed_vowel = phon::stressed_vowel(p).map(|i| p[i].id);
            let onset: Vec<u8> = phon::stressed_onset(p, &lex.legal_onsets).iter().map(|x| x.id).collect();
            let first_cons = p.first().filter(|x| x.is_consonant()).map(|x| x.id);
            let last_cons = p.last().filter(|x| x.is_consonant()).map(|x| x.id);
            let plain: String = possessive_base(&w.lower).chars().filter(|c| c.is_alphanumeric() || *c == '-').collect();
            let stem = stemmer.stem(&plain).to_string();
            WordInfo { syllables: phon::syllables(p), pron, content, name, stressed_vowel, onset, first_cons, last_cons, stem }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Runs and windows
// ---------------------------------------------------------------------------------------------

/// Contiguous runs of word indices in a stream. Runs break at scenes, at paragraphs when asked,
/// and at excluded material for filtered streams unless `bridge` is set.
fn word_runs(doc: &Doc, stream: Stream, break_at_para: bool, bridge: bool) -> Vec<Vec<usize>> {
    let mut runs = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    for (i, w) in doc.words.iter().enumerate() {
        if !w.in_stream(stream) {
            if !bridge && !cur.is_empty() {
                runs.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if let Some(&l) = cur.last() {
            let lw = &doc.words[l];
            if lw.scene != w.scene || (break_at_para && lw.para != w.para) {
                runs.push(std::mem::take(&mut cur));
            }
        }
        cur.push(i);
    }
    if !cur.is_empty() {
        runs.push(cur);
    }
    runs
}

/// Windows of `size` words with `stride`. No padding: a final partial window is kept only if it
/// holds at least half the window size.
fn windows(run: &[usize], size: usize, stride: usize) -> Vec<&[usize]> {
    let len = run.len();
    let mut out = Vec::new();
    if len < size {
        if len * 2 >= size && len > 0 {
            out.push(run);
        }
        return out;
    }
    let mut start = 0;
    while start + size <= len {
        out.push(&run[start..start + size]);
        start += stride;
    }
    if start < len && start + size > len && (len - start) * 2 >= size {
        let last_end = start - stride + size;
        if len > last_end {
            out.push(&run[start..]);
        }
    }
    out
}

fn window_sample(doc: &Doc, ws: &[usize], value: Option<f64>, n: usize) -> Sample {
    let a = &doc.words[ws[0]];
    let b = &doc.words[ws[ws.len() - 1]];
    Sample {
        span: [a.span.0, b.span.1],
        sentences: [a.sentence, b.sentence],
        paragraphs: [a.para, b.para],
        scene: a.scene,
        value: value.map(round),
        n,
        coverage: None,
    }
}

fn finish(samples: Vec<Sample>, k: usize) -> Series {
    let values: Vec<Option<f64>> = samples.iter().map(|s| s.value).collect();
    let groups: Vec<usize> = samples.iter().map(|s| s.scene).collect();
    Series { summary: stats::summarise(&values), smoothed: stats::smooth(&values, &groups, k), samples }
}

/// Distance-weighted pair recurrence R = Σ w·match / Σ w over eligible pairs, w = 1/d.
/// `f` returns None for a pair that is not eligible. Returns (R, number of eligible pairs).
fn recurrence(idx: &[usize], f: impl Fn(usize, usize) -> Option<f64>) -> (Option<f64>, usize) {
    let mut num = 0.0;
    let mut den = 0.0;
    let mut pairs = 0;
    for a in 0..idx.len() {
        for b in a + 1..idx.len() {
            let (i, j) = (idx[a], idx[b]);
            if let Some(m) = f(i, j) {
                let w = 1.0 / (j - i) as f64;
                num += w * m;
                den += w;
                pairs += 1;
            }
        }
    }
    if pairs == 0 {
        (None, 0)
    } else {
        (Some(num / den), pairs)
    }
}

// ---------------------------------------------------------------------------------------------
// Grain 1: sound and word weight, over word windows
// ---------------------------------------------------------------------------------------------

const G1: &[&str] = &[
    "sound.stop_frac",
    "sound.fric_frac",
    "sound.sonorant_frac",
    "sound.sibilant_frac",
    "sound.hardness",
    "sound.assonance",
    "sound.assonance_same_word",
    "sound.alliteration",
    "sound.alliteration_initial",
    "sound.consonance",
    "word.syllables_mean",
    "word.mono_frac",
];

fn coverage(ctx: &Ctx, ws: &[usize]) -> BTreeMap<&'static str, usize> {
    let mut c: BTreeMap<&'static str, usize> = BTreeMap::new();
    for k in ["dict", "override", "reconstructed", "guessed", "missing", "ambiguous"] {
        c.insert(k, 0);
    }
    for &i in ws {
        let p = &ctx.info[i].pron;
        let key = match p.source {
            Source::Dict => "dict",
            Source::Override => "override",
            Source::Reconstructed => "reconstructed",
            Source::Guessed => "guessed",
            Source::Missing => "missing",
        };
        *c.get_mut(key).unwrap() += 1;
        if p.ambiguous {
            *c.get_mut("ambiguous").unwrap() += 1;
        }
    }
    c
}

fn grain1(ctx: &Ctx, stream: Stream) -> Vec<(&'static str, Series)> {
    let doc = ctx.doc;
    let cfg = ctx.cfg;
    let info = &ctx.info;
    let mut out: Vec<Vec<Sample>> = vec![Vec::new(); G1.len()];
    let runs = word_runs(doc, stream, cfg.window_break_at == BreakAt::Paragraph, cfg.stream_bridge);
    for run in &runs {
        for ws in windows(run, cfg.window_words, cfg.window_stride) {
            let cov = coverage(ctx, ws);
            // Consonant texture over every word with a pronunciation.
            let (mut stop, mut fric, mut son, mut sib, mut total) = (0usize, 0usize, 0usize, 0usize, 0usize);
            for &i in ws {
                for p in info[i].pron.phones.iter().filter(|p| p.is_consonant()) {
                    total += 1;
                    match p.class() {
                        Class::Stop | Class::Affricate => stop += 1,
                        Class::Fricative => fric += 1,
                        _ if p.is_sonorant() => son += 1,
                        _ => {}
                    }
                    if p.is_sibilant() {
                        sib += 1;
                    }
                }
            }
            let frac = |x: usize| if total >= 4 { Some(x as f64 / total as f64) } else { None };
            let hard = if total >= 4 { Some((stop as f64 - son as f64) / total as f64) } else { None };

            // Recurrence eligibility.
            let elig: Vec<usize> = ws
                .iter()
                .copied()
                .filter(|&i| {
                    let w = &info[i];
                    w.pron.source != Source::Missing
                        && !w.name
                        && (w.content || (!cfg.exclude_stopwords && w.pron.phones.iter().any(Phone::is_vowel)))
                })
                .collect();
            let same = |i: usize, j: usize| doc.words[i].lower == doc.words[j].lower;
            let (asso, n_asso) = recurrence(&elig, |i, j| {
                if same(i, j) {
                    return None;
                }
                let (a, b) = (info[i].stressed_vowel?, info[j].stressed_vowel?);
                Some(if a == b { 1.0 } else { 0.0 })
            });
            let (asso_same, n_same) = recurrence(&elig, |i, j| Some(if same(i, j) { 1.0 } else { 0.0 }));
            let (allit, n_allit) = recurrence(&elig, |i, j| {
                if same(i, j) || info[i].onset.is_empty() || info[j].onset.is_empty() {
                    return None;
                }
                let (a, b) = (&info[i].onset, &info[j].onset);
                Some(if a == b {
                    1.0
                } else if a[0] == b[0] {
                    0.5
                } else {
                    0.0
                })
            });
            let (allit0, n_allit0) = recurrence(&elig, |i, j| {
                if same(i, j) {
                    return None;
                }
                let (a, b) = (info[i].first_cons?, info[j].first_cons?);
                Some(if a == b { 1.0 } else { 0.0 })
            });
            let (cons, n_cons) = recurrence(&elig, |i, j| {
                if same(i, j) {
                    return None;
                }
                let (a, b) = (info[i].last_cons?, info[j].last_cons?);
                Some(if a == b { 1.0 } else { 0.0 })
            });

            // Syllabic weight.
            let content_syl: Vec<usize> = ws
                .iter()
                .filter(|&&i| info[i].content && !info[i].name && info[i].syllables > 0)
                .map(|&i| info[i].syllables)
                .collect();
            let syl_mean = if content_syl.is_empty() {
                None
            } else {
                Some(content_syl.iter().sum::<usize>() as f64 / content_syl.len() as f64)
            };
            let pron_words: Vec<usize> = ws.iter().filter(|&&i| info[i].syllables > 0).map(|&i| info[i].syllables).collect();
            let mono = if pron_words.is_empty() {
                None
            } else {
                Some(pron_words.iter().filter(|&&s| s == 1).count() as f64 / pron_words.len() as f64)
            };

            let values: [(Option<f64>, usize); 12] = [
                (frac(stop), total),
                (frac(fric), total),
                (frac(son), total),
                (frac(sib), total),
                (hard, total),
                (asso, n_asso),
                (asso_same, n_same),
                (allit, n_allit),
                (allit0, n_allit0),
                (cons, n_cons),
                (syl_mean, content_syl.len()),
                (mono, pron_words.len()),
            ];
            for (k, (v, n)) in values.into_iter().enumerate() {
                let mut s = window_sample(doc, ws, v, n);
                s.coverage = Some(cov.clone());
                out[k].push(s);
            }
        }
    }
    G1.iter().zip(out).map(|(id, s)| (*id, finish(s, cfg.smooth))).collect()
}

// ---------------------------------------------------------------------------------------------
// Grain 2: sentences
// ---------------------------------------------------------------------------------------------

fn grain2(ctx: &Ctx, stream: Stream) -> Vec<(&'static str, Series)> {
    let doc = ctx.doc;
    let cfg = ctx.cfg;
    let pw = &cfg.pause_weights;
    let ids = [
        "sentence.length",
        "sentence.contrast",
        "pause.density",
        "pause.comma",
        "pause.semicolon",
        "pause.colon",
        "pause.dash",
        "pause.paren",
        "pause.ellipsis",
        "pause.span_mean",
    ];
    let mut out: Vec<Vec<Sample>> = vec![Vec::new(); ids.len()];
    let mut run: Vec<usize> = Vec::new(); // lengths in the current run, for contrast
    let mut prev: Option<usize> = None;
    for (si, s) in doc.sentences.iter().enumerate() {
        if !s.in_stream(stream) {
            continue;
        }
        let breaks = match prev {
            None => true,
            Some(p) => {
                doc.sentences[p].scene != s.scene || (stream != Stream::All && !cfg.stream_bridge && p + 1 != si)
            }
        };
        if breaks {
            run.clear();
        }
        let len = s.len();
        let contrast = run.last().map(|&pl| {
            let k = cfg.contrast_window.min(run.len() + 1);
            let tail: Vec<usize> = run.iter().rev().take(k - 1).copied().chain(std::iter::once(len)).collect();
            let mean = tail.iter().sum::<usize>() as f64 / tail.len() as f64;
            (len as f64 - pl as f64).abs() / mean
        });
        run.push(len);
        prev = Some(si);
        let per100 = |x: usize| x as f64 * 100.0 / len as f64;
        let p = &s.pauses;
        let weighted = p.comma as f64 * pw.comma
            + p.semicolon as f64 * pw.semicolon
            + p.colon as f64 * pw.colon
            + p.dash as f64 * pw.dash
            + p.paren as f64 * pw.paren
            + p.ellipsis as f64 * pw.ellipsis;
        let values = [
            Some(len as f64),
            contrast,
            Some(weighted * 100.0 / len as f64),
            Some(per100(p.comma)),
            Some(per100(p.semicolon)),
            Some(per100(p.colon)),
            Some(per100(p.dash)),
            Some(per100(p.paren)),
            Some(per100(p.ellipsis)),
            Some(len as f64 / (p.total() + 1) as f64),
        ];
        for (k, v) in values.into_iter().enumerate() {
            out[k].push(Sample {
                span: [s.span.0, s.span.1],
                sentences: [si, si],
                paragraphs: [s.para, s.para],
                scene: s.scene,
                value: v.map(round),
                n: len,
                coverage: None,
            });
        }
    }
    ids.iter().zip(out).map(|(id, s)| (*id, finish(s, cfg.smooth))).collect()
}

// ---------------------------------------------------------------------------------------------
// Grain 3: echo, concreteness, dialogue share, over passage windows
// ---------------------------------------------------------------------------------------------

struct EchoFlags {
    eligible: Vec<bool>,
    near: Vec<bool>,
    far: Vec<bool>,
    exact_near: Vec<bool>,
}

/// Per-word echo flags. Distances are original word positions within the scene, so filtered
/// streams do not compress them.
fn echo_flags(ctx: &Ctx) -> EchoFlags {
    let doc = ctx.doc;
    let cfg = ctx.cfg;
    let n = doc.words.len();
    let mut f = EchoFlags { eligible: vec![false; n], near: vec![false; n], far: vec![false; n], exact_near: vec![false; n] };
    let mut stems: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut forms: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut scene = usize::MAX;
    let hit = |pos: &Vec<usize>, p: usize, lo: usize, hi: usize| -> bool {
        // Any earlier position q with lo <= p - q <= hi.
        // Positions are ascending, so walk back only as far as the band reaches.
        pos.iter().rev().take_while(|&&q| p - q <= hi).any(|&q| p - q >= lo)
    };
    for (p, w) in doc.words.iter().enumerate() {
        if w.scene != scene {
            stems.clear();
            forms.clear();
            scene = w.scene;
        }
        let wi = &ctx.info[p];
        let eligible = wi.content && !wi.name && w.lower.chars().filter(|c| c.is_alphabetic()).count() >= 3;
        if !eligible {
            continue;
        }
        f.eligible[p] = true;
        let sp = stems.entry(wi.stem.as_str()).or_default();
        f.near[p] = hit(sp, p, cfg.echo_near_min, cfg.echo_near_max);
        f.far[p] = hit(sp, p, cfg.echo_near_max + 1, cfg.echo_far_max);
        sp.push(p);
        let fp = forms.entry(w.lower.as_str()).or_default();
        f.exact_near[p] = hit(fp, p, cfg.echo_near_min, cfg.echo_near_max);
        fp.push(p);
    }
    f
}

fn grain3(ctx: &Ctx, lex: &Lexicon, stream: Stream) -> Vec<(&'static str, Series)> {
    let doc = ctx.doc;
    let cfg = ctx.cfg;
    let flags = echo_flags(ctx);
    let mut near = Vec::new();
    let mut far = Vec::new();
    let mut exact = Vec::new();
    let mut conc = Vec::new();
    let mut dlg = Vec::new();
    for run in word_runs(doc, stream, false, cfg.stream_bridge) {
        for ws in windows(&run, cfg.passage_words, cfg.passage_words) {
            let elig: Vec<usize> = ws.iter().copied().filter(|&i| flags.eligible[i]).collect();
            let e = elig.len();
            let rate = |v: &Vec<bool>| if e >= 5 { Some(elig.iter().filter(|&&i| v[i]).count() as f64 / e as f64) } else { None };
            near.push(window_sample(doc, ws, rate(&flags.near), e));
            far.push(window_sample(doc, ws, rate(&flags.far), e));
            exact.push(window_sample(doc, ws, rate(&flags.exact_near), e));

            if lex.has_concreteness() {
                let mut found = Vec::new();
                let mut missing = 0;
                for &i in ws {
                    let wi = &ctx.info[i];
                    if !wi.content || wi.name {
                        continue;
                    }
                    match lex.concreteness(&doc.words[i].lower) {
                        Some(v) => found.push(v as f64),
                        None => missing += 1,
                    }
                }
                let v = if found.len() >= 3 { Some(found.iter().sum::<f64>() / found.len() as f64) } else { None };
                let mut s = window_sample(doc, ws, v, found.len());
                let mut c = BTreeMap::new();
                c.insert("found", found.len());
                c.insert("missing", missing);
                s.coverage = Some(c);
                conc.push(s);
            }
            if stream == Stream::All {
                let d = ws.iter().filter(|&&i| doc.words[i].dialogue).count();
                dlg.push(window_sample(doc, ws, Some(d as f64 / ws.len() as f64), ws.len()));
            }
        }
    }
    let k = cfg.smooth;
    let mut out = vec![("echo.near", finish(near, k)), ("echo.far", finish(far, k)), ("echo.exact_near", finish(exact, k))];
    if lex.has_concreteness() {
        out.push(("lex.concreteness", finish(conc, k)));
    }
    if stream == Stream::All {
        out.push(("page.dialogue_frac", finish(dlg, k)));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Sentence pairs: parallelism (family 9) and rhetorical echo (11b)
// ---------------------------------------------------------------------------------------------

/// syntax.pos_parallel compares at most this many opening words of each sentence.
const PARALLEL_SPAN: usize = 12;

/// Edit distance between two sequences.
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

/// Shared leading words of two word-index ranges (lowercase), counted only when the share is
/// two or more words, or one content word: a shared "The" or "He" is not rhetoric.
fn shared_run(ctx: &Ctx, a: &[usize], b: &[usize]) -> usize {
    let k = a.iter().zip(b).take_while(|(&x, &y)| ctx.doc.words[x].lower == ctx.doc.words[y].lower).count();
    if k >= 2 || (k == 1 && ctx.info[a[0]].content) {
        k
    } else {
        0
    }
}

fn sentence_pairs(ctx: &Ctx, stream: Stream) -> Vec<(&'static str, Series)> {
    let doc = ctx.doc;
    let cfg = ctx.cfg;
    let mut par = Vec::new();
    let mut ana = Vec::new();
    let mut epi = Vec::new();
    let mut prev: Option<usize> = None;
    for (si, s) in doc.sentences.iter().enumerate() {
        if !s.in_stream(stream) || s.is_empty() {
            continue;
        }
        let linked = prev.filter(|&p| {
            doc.sentences[p].scene == s.scene && (stream == Stream::All || cfg.stream_bridge || p + 1 == si)
        });
        prev = Some(si);
        let sample = |value: Option<f64>, n: usize| Sample {
            span: [s.span.0, s.span.1],
            sentences: [si, si],
            paragraphs: [s.para, s.para],
            scene: s.scene,
            value: value.map(round),
            n,
            coverage: None,
        };
        let cur: Vec<usize> = (s.words.0..s.words.1).collect();
        let Some(p) = linked else {
            par.push(sample(None, cur.len()));
            ana.push(sample(None, 0));
            epi.push(sample(None, 0));
            continue;
        };
        let ps = &doc.sentences[p];
        let before: Vec<usize> = (ps.words.0..ps.words.1).collect();
        if let Some(tags) = &ctx.tags {
            let ca: Vec<u8> = before.iter().map(|&i| crate::pos::coarse(tags[i])).collect();
            let cb: Vec<u8> = cur.iter().map(|&i| crate::pos::coarse(tags[i])).collect();
            // Equal-length openings are compared, so the measure is about shape, not length
            // (which sentence.contrast already tracks).
            let m = ca.len().min(cb.len()).min(PARALLEL_SPAN);
            let v = (m >= 3).then(|| 1.0 - levenshtein(&ca[..m], &cb[..m]) as f64 / m as f64);
            par.push(sample(v, cur.len()));
        }
        let open = shared_run(ctx, &before, &cur);
        let rb: Vec<usize> = before.iter().rev().copied().collect();
        let rc: Vec<usize> = cur.iter().rev().copied().collect();
        let close = shared_run(ctx, &rb, &rc);
        ana.push(sample(Some((open as f64 / 3.0).min(1.0)), open));
        epi.push(sample(Some((close as f64 / 3.0).min(1.0)), close));
    }
    let k = cfg.smooth;
    let mut out = vec![("echo.anaphora", finish(ana, k)), ("echo.epistrophe", finish(epi, k))];
    if ctx.tags.is_some() {
        out.push(("syntax.pos_parallel", finish(par, k)));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Ornament (family 13): adjectives and adverbs per 100 content words, over passage windows
// ---------------------------------------------------------------------------------------------

/// -ly adverbs that are not manner adverbs: sentence, degree, focus and time adverbs.
const NOT_MANNER: &[&str] = &[
    "only", "really", "finally", "actually", "probably", "certainly", "nearly", "early", "likely", "simply", "usually",
    "suddenly", "immediately", "exactly", "completely", "entirely", "fully", "merely", "mostly", "possibly", "clearly",
    "obviously", "apparently", "especially", "particularly", "barely", "hardly", "scarcely", "surely", "truly",
    "absolutely", "totally", "utterly", "highly", "fairly", "rarely", "recently", "lately", "eventually", "currently",
    "previously", "originally", "initially", "generally", "basically", "literally", "definitely", "presumably",
    "supposedly", "evidently", "seemingly", "honestly", "frankly", "naturally", "unfortunately", "fortunately",
    "hopefully", "luckily", "largely", "partly", "slightly", "deeply", "terribly", "awfully", "incredibly", "extremely",
    "relatively", "approximately", "roughly", "almost", "directly", "instantly", "shortly", "briefly", "daily",
    "weekly", "yearly", "family", "ugly", "holy", "jolly", "lonely", "lovely", "friendly", "silly", "belly",
];

fn ornament(ctx: &Ctx, stream: Stream) -> Vec<(&'static str, Series)> {
    let Some(tags) = &ctx.tags else { return Vec::new() };
    let doc = ctx.doc;
    let cfg = ctx.cfg;
    let mut adj = Vec::new();
    let mut adv = Vec::new();
    let mut manner = Vec::new();
    for run in word_runs(doc, stream, false, cfg.stream_bridge) {
        for ws in windows(&run, cfg.passage_words, cfg.passage_words) {
            // Family 13 counts content words by word class (noun, verb, adjective, adverb), so
            // the numerators are always a subset of the denominator.
            let content: Vec<usize> = ws
                .iter()
                .copied()
                .filter(|&i| !doc.words[i].is_number && matches!(tags[i], crate::pos::NOUN | crate::pos::PROPN | crate::pos::VERB | crate::pos::ADJ | crate::pos::ADV))
                .collect();
            let n = content.len();
            let per100 = |pred: &dyn Fn(usize) -> bool| {
                (n >= 10).then(|| content.iter().filter(|&&i| pred(i)).count() as f64 * 100.0 / n as f64)
            };
            adj.push(window_sample(doc, ws, per100(&|i| tags[i] == crate::pos::ADJ), n));
            adv.push(window_sample(doc, ws, per100(&|i| tags[i] == crate::pos::ADV), n));
            let is_manner = |i: usize| {
                let w = &doc.words[i].lower;
                tags[i] == crate::pos::ADV && w.len() > 4 && w.ends_with("ly") && !NOT_MANNER.contains(&w.as_str())
            };
            manner.push(window_sample(doc, ws, per100(&is_manner), n));
        }
    }
    let k = cfg.smooth;
    vec![("orn.adj_density", finish(adj, k)), ("orn.adv_density", finish(adv, k)), ("orn.manner_adv_density", finish(manner, k))]
}

// ---------------------------------------------------------------------------------------------
// Page air: paragraphs (all stream only)
// ---------------------------------------------------------------------------------------------

fn page(ctx: &Ctx) -> Vec<(&'static str, Series)> {
    let doc = ctx.doc;
    let cfg = ctx.cfg;
    let mut para_words = Vec::new();
    for (pi, p) in doc.paragraphs.iter().enumerate() {
        let n = p.words.1 - p.words.0;
        if n == 0 {
            continue;
        }
        para_words.push(Sample {
            span: [p.span.0, p.span.1],
            sentences: [p.sentences.0, p.sentences.1.saturating_sub(1).max(p.sentences.0)],
            paragraphs: [pi, pi],
            scene: p.scene,
            value: Some(n as f64),
            n,
            coverage: None,
        });
    }
    let mut per1k = Vec::new();
    for run in word_runs(doc, Stream::All, false, false) {
        for ws in windows(&run, cfg.page_window_words, cfg.page_window_words) {
            let starts: Vec<usize> = ws
                .iter()
                .copied()
                .filter(|&i| doc.paragraphs[doc.words[i].para].words.0 == i)
                .map(|i| doc.words[i].para)
                .collect();
            let with_dialogue = starts.iter().filter(|&&p| doc.paragraphs[p].dialogue_words > 0).count();
            let v = with_dialogue as f64 * 1000.0 / ws.len() as f64;
            per1k.push(window_sample(doc, ws, Some(v), starts.len()));
        }
    }
    vec![("page.para_words", finish(para_words, cfg.smooth)), ("page.dialogue_paras_per_1k", finish(per1k, cfg.smooth))]
}

// ---------------------------------------------------------------------------------------------
// Document summary
// ---------------------------------------------------------------------------------------------

fn doc_summary(ctx: &Ctx) -> DocSummary {
    let doc = ctx.doc;
    let mut coverage: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut guessed: HashMap<&str, usize> = HashMap::new();
    let mut names: Vec<String> = Vec::new();
    for (w, i) in doc.words.iter().zip(&ctx.info) {
        let key = match i.pron.source {
            Source::Dict => "dict",
            Source::Override => "override",
            Source::Reconstructed => "reconstructed",
            Source::Guessed => "guessed",
            Source::Missing => "missing",
        };
        *coverage.entry(key).or_insert(0) += 1;
        if i.pron.source == Source::Guessed {
            *guessed.entry(w.lower.as_str()).or_insert(0) += 1;
        }
        if i.name {
            let b = possessive_base(&w.lower).to_string();
            if !names.contains(&b) {
                names.push(b);
            }
        }
    }
    let mut guessed: Vec<(String, usize)> = guessed.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    guessed.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    guessed.truncate(40);
    names.sort();
    let dw = doc.words.iter().filter(|w| w.dialogue).count();
    DocSummary {
        bytes: doc.len,
        words: doc.words.len(),
        sentences: doc.sentences.len(),
        paragraphs: doc.paragraphs.len(),
        scenes: doc.scenes,
        headings_skipped: doc.headings_skipped,
        quote_style: doc.quote_style,
        dialogue_word_frac: if doc.words.is_empty() { None } else { Some(round(dw as f64 / doc.words.len() as f64)) },
        coverage,
        guessed_words: guessed,
        names,
    }
}

#[cfg(test)]
mod tests;
