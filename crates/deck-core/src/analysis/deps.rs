//! Families 7 and 8, syntactic depth and root position (spec §6, P4, experimental), from a
//! dependency parser outside the core: the caller passes a [`DepParser`] (the CLI's runs a pinned
//! spaCy script). The core only builds the units and reads the parses, so it stays deterministic.
//!
//! A **unit** is one part of a sentence: its narration or its dialogue, parsed apart (spec: "the
//! attribution tag is parsed apart from the quote"). Units of fewer than [`MIN_WORDS`] words are
//! not measured.

use super::*;

/// One unit as sent to the parser: its text and deck's words in it, as half-open *character*
/// offsets into that text.
#[derive(Debug, Clone, Serialize)]
pub struct UnitText {
    pub text: String,
    pub words: Vec<(usize, usize)>,
}

/// The parse of one unit, one entry per word: its head word's index in the unit (−1 for the
/// root), the dependency label and the coarse POS (Universal Dependencies labels).
#[derive(Debug, Clone, Default)]
pub struct UnitParse {
    pub head: Vec<i64>,
    pub dep: Vec<String>,
    pub pos: Vec<String>,
}

/// A dependency parser. `parse` returns one parse per unit, in order, and a short description of
/// the parser (name and versions) for the report.
pub trait DepParser {
    fn parse(&self, units: &[UnitText]) -> Result<(Vec<UnitParse>, String), String>;
}

pub(super) const MIN_WORDS: usize = 3;
pub(super) const IDS: [&str; 4] = ["syntax.depth", "syntax.depth_resid", "syntax.subord_frac", "syntax.root_pos"];
/// Clausal dependents counted as subordinate clauses. Non-finite complements (xcomp) are not.
const SUBORDINATE: [&str; 6] = ["advcl", "ccomp", "csubj", "csubjpass", "acl", "relcl"];
/// Fewest measured units in a stream for the depth-on-length fit behind `depth_resid`.
const MIN_FIT: usize = 10;

/// A unit: its sentence and its words (global indices, contiguous).
pub(super) struct Unit {
    pub sentence: usize,
    pub words: Vec<usize>,
    pub dialogue: bool,
}

/// Every sentence split into maximal runs of narration or dialogue words.
pub(super) fn units(doc: &Doc) -> Vec<Unit> {
    let mut out = Vec::new();
    for (si, s) in doc.sentences.iter().enumerate() {
        let mut cur: Option<Unit> = None;
        for (i, w) in doc.words.iter().enumerate().take(s.words.1).skip(s.words.0) {
            let d = w.dialogue;
            match &mut cur {
                Some(u) if u.dialogue == d => u.words.push(i),
                _ => {
                    out.extend(cur.take());
                    cur = Some(Unit { sentence: si, words: vec![i], dialogue: d });
                }
            }
        }
        out.extend(cur);
    }
    out
}

/// The text the parser sees for a unit: its words as deck reads them (markup removed), with the
/// punctuation and spacing between them, Markdown removed (link targets, HTML, emphasis marks).
pub(super) fn unit_text(gaps: &mut text::GapCleaner, doc: &Doc, u: &Unit) -> UnitText {
    let mut text = String::new();
    let mut n = 0usize; // characters so far
    let mut words = Vec::with_capacity(u.words.len());
    for (k, &i) in u.words.iter().enumerate() {
        if k > 0 {
            let gap = gaps.gap(doc.words[u.words[k - 1]].span.1, doc.words[i].span.0);
            n += gap.chars().count();
            text.push_str(&gap);
        }
        let w = &doc.words[i].text;
        let a = n;
        n += w.chars().count();
        text.push_str(w);
        words.push((a, n));
    }
    UnitText { text, words }
}

/// What the signals need from one parse; None if the parse is malformed (wrong length, a head out
/// of range, not exactly one root, a cycle).
pub(super) struct Measured {
    depth: usize,
    subord: usize,
    clauses: usize,
    root_pos: Option<f64>,
}

fn is_verb(pos: &str) -> bool {
    pos == "VERB" || pos == "AUX"
}

pub(super) fn measure(p: &UnitParse, n: usize) -> Option<Measured> {
    if p.head.len() != n || p.dep.len() != n || p.pos.len() != n || n < 2 {
        return None;
    }
    if p.head.iter().any(|&h| h < -1 || h >= n as i64) {
        return None;
    }
    let roots: Vec<usize> = (0..n).filter(|&w| p.head[w] == -1).collect();
    let [root] = roots[..] else { return None };
    // Depth of each word (the root is 1), refusing cycles.
    let mut depth = vec![0usize; n];
    for w in 0..n {
        let mut chain = Vec::new();
        let mut x = w;
        while depth[x] == 0 {
            if chain.len() > n {
                return None;
            }
            chain.push(x);
            if p.head[x] == -1 {
                depth[x] = 1;
                chain.pop();
                break;
            }
            x = p.head[x] as usize;
        }
        while let Some(y) = chain.pop() {
            depth[y] = depth[p.head[y] as usize] + 1;
        }
    }
    let subord = (0..n).filter(|&w| SUBORDINATE.contains(&p.dep[w].as_str())).count();
    let coord = (0..n)
        .filter(|&w| p.dep[w] == "conj" && is_verb(&p.pos[w]) && p.head[w] >= 0 && is_verb(&p.pos[p.head[w] as usize]))
        .count();
    let root_pos = if is_verb(&p.pos[root]) { Some(root as f64 / (n - 1) as f64) } else { None };
    Some(Measured { depth: depth.into_iter().max().unwrap_or(1), subord, clauses: 1 + subord + coord, root_pos })
}

/// Ordinary least squares of y on x; None with too few points or no spread in x.
fn fit(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    if points.len() < MIN_FIT {
        return None;
    }
    let k = points.len() as f64;
    let mx = points.iter().map(|p| p.0).sum::<f64>() / k;
    let my = points.iter().map(|p| p.1).sum::<f64>() / k;
    let sxx: f64 = points.iter().map(|p| (p.0 - mx) * (p.0 - mx)).sum();
    if sxx < 1e-12 {
        return None;
    }
    let b = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>() / sxx;
    Some((my - b * mx, b))
}

/// The four signals for one stream, from the units and their parses (None = not parsed).
pub(super) fn syntax(doc: &Doc, units: &[Unit], parses: &[Option<Measured>], stream: Stream, smooth: usize) -> Vec<(&'static str, Series)> {
    let mut out: Vec<Vec<Sample>> = vec![Vec::new(); IDS.len()];
    let mut fitpts = Vec::new();
    let mut rows = Vec::new();
    for (u, m) in units.iter().zip(parses) {
        let in_stream = match stream {
            Stream::All => true,
            Stream::Narration => !u.dialogue,
            Stream::Dialogue => u.dialogue,
        };
        if !in_stream || u.words.len() < MIN_WORDS {
            continue;
        }
        if let Some(m) = m {
            fitpts.push(((u.words.len() as f64).ln(), m.depth as f64));
        }
        rows.push((u, m));
    }
    let line = fit(&fitpts);
    for (u, m) in rows {
        let n = u.words.len();
        let sample = |v: Option<f64>, k: usize| {
            let a = &doc.words[u.words[0]];
            let b = &doc.words[u.words[n - 1]];
            Sample {
                span: [a.span.0, b.span.1],
                sentences: [u.sentence, u.sentence],
                paragraphs: [a.para, b.para],
                scene: a.scene,
                value: v.map(round),
                n: k,
                coverage: None,
            }
        };
        let depth = m.as_ref().map(|m| m.depth as f64);
        let resid = match (depth, line) {
            (Some(d), Some((a, b))) => Some(d - (a + b * (n as f64).ln())),
            _ => None,
        };
        let subord = m.as_ref().map(|m| m.subord as f64 / m.clauses as f64);
        let clauses = m.as_ref().map_or(0, |m| m.clauses);
        out[0].push(sample(depth, n));
        out[1].push(sample(resid, n));
        out[2].push(sample(subord, clauses));
        out[3].push(sample(m.as_ref().and_then(|m| m.root_pos), n));
    }
    IDS.iter().zip(out).map(|(id, s)| (*id, finish(s, smooth))).collect()
}

/// One parsed unit, for `deck parse`: what the parser said and what the signals read from it.
#[derive(Debug, Clone, Serialize)]
pub struct UnitReport {
    pub sentence: usize,
    pub scene: usize,
    pub dialogue: bool,
    /// Half-open byte range of the unit in the source.
    pub span: [usize; 2],
    pub words: Vec<String>,
    pub head: Vec<i64>,
    pub dep: Vec<String>,
    pub pos: Vec<String>,
    /// None when the parse was malformed.
    pub depth: Option<usize>,
    pub subordinate: Option<usize>,
    pub clauses: Option<usize>,
    pub root_pos: Option<f64>,
}

/// Parse every unit of at least MIN_WORDS words and report it (`deck parse`).
pub fn parse_units(src: &str, quote_style: QuoteStyle, parser: &dyn DepParser) -> Result<(Vec<UnitReport>, String), String> {
    let doc = text::parse(src, quote_style);
    let units: Vec<Unit> = units(&doc).into_iter().filter(|u| u.words.len() >= MIN_WORDS).collect();
    let mut gaps = text::GapCleaner::new(src);
    let texts: Vec<UnitText> = units.iter().map(|u| unit_text(&mut gaps, &doc, u)).collect();
    let (parses, name) = parser.parse(&texts)?;
    if parses.len() != texts.len() {
        return Err(format!("the dependency parser returned {} parses for {} units", parses.len(), texts.len()));
    }
    let out = units
        .iter()
        .zip(parses)
        .map(|(u, p)| {
            let m = measure(&p, u.words.len());
            let a = &doc.words[u.words[0]];
            let b = &doc.words[*u.words.last().unwrap()];
            UnitReport {
                sentence: u.sentence,
                scene: a.scene,
                dialogue: u.dialogue,
                span: [a.span.0, b.span.1],
                words: u.words.iter().map(|&i| doc.words[i].text.clone()).collect(),
                depth: m.as_ref().map(|m| m.depth),
                subordinate: m.as_ref().map(|m| m.subord),
                clauses: m.as_ref().map(|m| m.clauses),
                root_pos: m.as_ref().and_then(|m| m.root_pos),
                head: p.head,
                dep: p.dep,
                pos: p.pos,
            }
        })
        .collect();
    Ok((out, name))
}
