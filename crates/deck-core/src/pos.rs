//! Part-of-speech tagging (spec §6 families 9 and 13, and the POS-checked transforms).
//!
//! A greedy averaged perceptron over the 17 Universal Dependencies tags, in the style of
//! Honnibal's "A good POS tagger in about 200 lines". Features are hashed to 64 bits (FNV-1a),
//! so the model is a flat table of `hash → (tag, weight)` entries. It tags the engine's own
//! words (contractions and hyphenated compounds are one word), with the punctuation around
//! each word as features, so training and use see the same units.
//!
//! This module does no I/O: the model arrives as bytes, and training takes sentences in memory.
//! The trained weights derive from Universal Dependencies treebanks (EWT is CC BY-SA 4.0; GUM
//! and LinES, used only on request, are CC BY-NC-SA 4.0), carry a note saying which, and are
//! never redistributed.

use std::collections::HashMap;

use crate::text::Doc;

pub const TAGS: [&str; 17] = [
    "ADJ", "ADP", "ADV", "AUX", "CCONJ", "DET", "INTJ", "NOUN", "NUM", "PART", "PRON", "PROPN", "PUNCT", "SCONJ", "SYM", "VERB", "X",
];
const NT: usize = TAGS.len();

pub fn tag_id(name: &str) -> Option<u8> {
    TAGS.iter().position(|t| *t == name).map(|i| i as u8)
}

pub const ADJ: u8 = 0;
pub const ADP: u8 = 1;
pub const ADV: u8 = 2;
pub const AUX: u8 = 3;
pub const CCONJ: u8 = 4;
pub const DET: u8 = 5;
pub const NOUN: u8 = 7;
pub const NUM: u8 = 8;
pub const PART: u8 = 9;
pub const PRON: u8 = 10;
pub const PROPN: u8 = 11;
pub const SCONJ: u8 = 13;
pub const VERB: u8 = 15;

/// Coarse classes for parallelism: nominal, verbal, modifier, function, other.
pub fn coarse(tag: u8) -> u8 {
    match tag {
        NOUN | PROPN | PRON | NUM => b'N',
        VERB | AUX => b'V',
        ADJ | ADV => b'M',
        ADP | DET | CCONJ | SCONJ | PART => b'F',
        _ => b'O',
    }
}

/// One word to tag: its text, the punctuation directly after it (or ' '), and whether it
/// opens its sentence.
#[derive(Debug, Clone)]
pub struct TagToken {
    pub text: String,
    pub punct_after: char,
    pub initial: bool,
}

/// Map a punctuation mark to its feature class.
fn punct_class(c: char) -> char {
    match c {
        '“' | '”' | '"' | '‘' | '’' | '\'' => '"',
        '—' | '–' | '-' => '-',
        '…' => '.',
        '(' | '[' | '{' => '(',
        ')' | ']' | '}' => ')',
        c if c.is_whitespace() => ' ',
        c => c,
    }
}

/// The punctuation that follows each word of a parsed document, up to the next word.
pub fn tokens_for(doc: &Doc, src: &str) -> Vec<Vec<TagToken>> {
    let mut out = Vec::with_capacity(doc.sentences.len());
    for s in &doc.sentences {
        let (a, b) = s.words;
        let mut sent = Vec::with_capacity(b - a);
        for i in a..b {
            let w = &doc.words[i];
            // The last word looks only as far as its own sentence's end, not into a heading or
            // the next paragraph.
            let end = if i + 1 < b { doc.words[i + 1].span.0 } else { s.span.1.min(src.len()) };
            let gap = src.get(w.span.1..end.max(w.span.1)).unwrap_or("");
            let p = gap.chars().find(|c| !c.is_whitespace() && *c != '*' && *c != '_').map(punct_class).unwrap_or(' ');
            sent.push(TagToken { text: w.text.clone(), punct_after: p, initial: i == a });
        }
        out.push(sent);
    }
    out
}

fn normalise(word: &str) -> String {
    let lower = word.to_lowercase().replace('’', "'");
    if lower.len() == 4 && lower.chars().all(|c| c.is_ascii_digit()) {
        return "!YEAR".into();
    }
    if lower.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return "!DIGITS".into();
    }
    if lower.contains('-') && !lower.starts_with('-') {
        return lower;
    }
    lower
}

fn shape(word: &str) -> &'static str {
    let first = word.chars().next().unwrap_or(' ');
    let caps = word.chars().filter(|c| c.is_uppercase()).count();
    if word.chars().any(|c| c.is_ascii_digit()) {
        "d"
    } else if caps > 1 && caps == word.chars().filter(|c| c.is_alphabetic()).count() {
        "XX"
    } else if first.is_uppercase() {
        "Xx"
    } else {
        "x"
    }
}

fn suffix(w: &str, n: usize) -> &str {
    let start = w.char_indices().rev().nth(n.saturating_sub(1)).map(|(i, _)| i).unwrap_or(0);
    &w[start..]
}

fn prefix(w: &str) -> &str {
    w.char_indices().nth(1).map(|(i, _)| &w[..i]).unwrap_or(w)
}

/// FNV-1a over the parts of one feature.
fn h(parts: &[&str]) -> u64 {
    let mut x: u64 = 0xcbf29ce484222325;
    for (k, p) in parts.iter().enumerate() {
        if k > 0 {
            x ^= 0x1f;
            x = x.wrapping_mul(0x100000001b3);
        }
        for b in p.bytes() {
            x ^= b as u64;
            x = x.wrapping_mul(0x100000001b3);
        }
    }
    x
}

const START: [&str; 2] = ["-START-", "-START2-"];
const END: [&str; 2] = ["-END-", "-END2-"];

/// Context for one sentence: normalised words padded with start and end markers.
struct Ctx {
    words: Vec<String>,
    raw: Vec<String>,
    punct: Vec<char>,
    initial: Vec<bool>,
}

impl Ctx {
    fn new(sent: &[TagToken]) -> Self {
        let mut words: Vec<String> = START.iter().map(|s| s.to_string()).collect();
        words.extend(sent.iter().map(|t| normalise(&t.text)));
        words.extend(END.iter().map(|s| s.to_string()));
        Ctx {
            words,
            raw: sent.iter().map(|t| t.text.clone()).collect(),
            punct: sent.iter().map(|t| t.punct_after).collect(),
            initial: sent.iter().map(|t| t.initial).collect(),
        }
    }

    /// Features for word `i` (0-based in the sentence), given the two previous tags.
    fn features(&self, i: usize, p1: &str, p2: &str, out: &mut Vec<u64>) {
        out.clear();
        let w = &self.words[i + 2];
        let raw = &self.raw[i];
        let pa = self.punct[i].to_string();
        let pb = if i > 0 { self.punct[i - 1].to_string() } else { "^".into() };
        let caps_mid = if !self.initial[i] && raw.chars().next().is_some_and(|c| c.is_uppercase()) { "1" } else { "0" };
        out.push(h(&["bias"]));
        out.push(h(&["w", w]));
        out.push(h(&["s3", suffix(w, 3)]));
        out.push(h(&["s2", suffix(w, 2)]));
        out.push(h(&["s4", suffix(w, 4)]));
        out.push(h(&["t-1s3", p1, suffix(w, 3)]));
        out.push(h(&["w-1,w+1", &self.words[i + 1], &self.words[i + 3]]));
        out.push(h(&["t-1,w+1", p1, &self.words[i + 3]]));
        out.push(h(&["p1", prefix(w)]));
        out.push(h(&["shape", shape(raw)]));
        out.push(h(&["capmid", caps_mid]));
        out.push(h(&["init", if self.initial[i] { "1" } else { "0" }]));
        out.push(h(&["pa", &pa]));
        out.push(h(&["pb", &pb]));
        out.push(h(&["w+pa", w, &pa]));
        out.push(h(&["t-1", p1]));
        out.push(h(&["t-2", p2]));
        out.push(h(&["t-1t-2", p1, p2]));
        out.push(h(&["t-1w", p1, w]));
        out.push(h(&["w-1", &self.words[i + 1]]));
        out.push(h(&["s3-1", suffix(&self.words[i + 1], 3)]));
        out.push(h(&["w-2", &self.words[i]]));
        out.push(h(&["w+1", &self.words[i + 3]]));
        out.push(h(&["s3+1", suffix(&self.words[i + 3], 3)]));
        out.push(h(&["w+2", &self.words[i + 4]]));
        out.push(h(&["w,w+1", w, &self.words[i + 3]]));
        out.push(h(&["w-1,w", &self.words[i + 1], w]));
        if w.contains('-') {
            out.push(h(&["hyph-last", w.rsplit('-').next().unwrap_or("")]));
        }
        if let Some(pos) = w.find('\'') {
            out.push(h(&["clitic", &w[pos..]]));
        }
    }
}

/// Contractions have a fixed tag: a negated auxiliary (didn't, won't, can't) is AUX, and a
/// pronoun with a clitic (I'd, she's, they've, that's) is PRON. The treebank has too few of the
/// joined forms for the model to learn them reliably.
fn fixed(w: &str) -> Option<u8> {
    let (head, tail) = w.split_once('\'')?;
    if w.ends_with("n't") {
        return Some(AUX);
    }
    const PRONOUNS: &[&str] = &["i", "you", "he", "she", "it", "we", "they", "that", "there", "what", "who", "this", "let"];
    if PRONOUNS.contains(&head) && matches!(tail, "d" | "m" | "s" | "ve" | "ll" | "re") {
        return Some(if head == "let" { VERB } else { PRON });
    }
    None
}

fn tag_name(t: Option<u8>, k: usize) -> &'static str {
    match t {
        Some(t) => TAGS[t as usize],
        None => START[k],
    }
}

/// A trained tagger: hashed feature weights and a dictionary of unambiguous frequent words, plus
/// a note of the data it was trained on (and that data's licence), carried in the model file.
#[derive(Debug, Default)]
pub struct Tagger {
    weights: HashMap<u64, Vec<(u8, f32)>>,
    tagdict: HashMap<String, u8>,
    source: String,
}

/// Version 1 files carry no training note, and some were trained on non-commercial data, so
/// what went into one is unknown.
const MAGIC_V1: &[u8; 8] = b"DECKPOS1";
const MAGIC: &[u8; 8] = b"DECKPOS2";
pub const UNKNOWN_SOURCE: &str = "unknown training data (an older model without a note: retrain it)";

impl Tagger {
    pub fn tag(&self, sent: &[TagToken]) -> Vec<u8> {
        let ctx = Ctx::new(sent);
        let mut tags = Vec::with_capacity(sent.len());
        let mut feats = Vec::new();
        for i in 0..sent.len() {
            let w = &ctx.words[i + 2];
            if let Some(t) = fixed(w).or_else(|| self.tagdict.get(w).copied()) {
                tags.push(t);
                continue;
            }
            let p1 = tag_name(i.checked_sub(1).map(|j| tags[j]), 0);
            let p2 = tag_name(i.checked_sub(2).map(|j| tags[j]), 1);
            ctx.features(i, p1, p2, &mut feats);
            let mut scores = [0f32; NT];
            for f in &feats {
                if let Some(ws) = self.weights.get(f) {
                    for &(t, x) in ws {
                        scores[t as usize] += x;
                    }
                }
            }
            tags.push(argmax(&scores));
        }
        tags
    }

    /// Tags for every word of a parsed document, in word order.
    pub fn tag_doc(&self, doc: &Doc, src: &str) -> Vec<u8> {
        let mut out = vec![crate::pos::NOUN; doc.words.len()];
        for (s, sent) in doc.sentences.iter().zip(tokens_for(doc, src)) {
            for (k, t) in self.tag(&sent).into_iter().enumerate() {
                out[s.words.0 + k] = t;
            }
        }
        out
    }

    /// What the model was trained on, e.g. "UD English-EWT (CC BY-SA 4.0)".
    pub fn source(&self) -> &str {
        &self.source
    }

    /// False for an older model that does not record what it was trained on.
    pub fn has_note(&self) -> bool {
        self.source != UNKNOWN_SOURCE
    }

    /// Record what the model was trained on; it is written into the model file.
    pub fn with_source(mut self, source: &str) -> Self {
        self.source = source.to_string();
        self
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(MAGIC);
        // At most u16::MAX bytes, cut at a character boundary so the note stays valid UTF-8.
        let mut cut = self.source.len().min(u16::MAX as usize);
        while !self.source.is_char_boundary(cut) {
            cut -= 1;
        }
        let note = &self.source.as_bytes()[..cut];
        b.extend_from_slice(&(note.len() as u16).to_le_bytes());
        b.extend_from_slice(note);
        b.extend_from_slice(&(self.tagdict.len() as u32).to_le_bytes());
        let mut dict: Vec<_> = self.tagdict.iter().collect();
        dict.sort();
        for (w, t) in dict {
            b.extend_from_slice(&(w.len() as u16).to_le_bytes());
            b.extend_from_slice(w.as_bytes());
            b.push(*t);
        }
        b.extend_from_slice(&(self.weights.len() as u32).to_le_bytes());
        let mut keys: Vec<_> = self.weights.keys().copied().collect();
        keys.sort_unstable();
        for k in keys {
            let ws = &self.weights[&k];
            b.extend_from_slice(&k.to_le_bytes());
            b.push(ws.len() as u8);
            for &(t, x) in ws {
                b.push(t);
                b.extend_from_slice(&x.to_le_bytes());
            }
        }
        b
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self, String> {
        let bad = || "the POS model file is damaged or from another version".to_string();
        let mut r = Reader { b, at: 0 };
        let source = match r.take(8).ok_or_else(bad)? {
            m if m == MAGIC_V1 => UNKNOWN_SOURCE.to_string(),
            m if m == MAGIC => {
                let len = r.u16().ok_or_else(bad)? as usize;
                std::str::from_utf8(r.take(len).ok_or_else(bad)?).map_err(|_| bad())?.to_string()
            }
            _ => return Err(bad()),
        };
        let nd = r.u32().ok_or_else(bad)? as usize;
        // Each entry takes at least 3 bytes (dictionary) or 9 bytes (weights): a count larger
        // than the rest of the file allows is damage, refused before anything is reserved.
        if nd > r.remaining() / 3 {
            return Err(bad());
        }
        let mut tagdict = HashMap::new();
        tagdict.try_reserve(nd).map_err(|_| bad())?;
        for _ in 0..nd {
            let len = r.u16().ok_or_else(bad)? as usize;
            let w = std::str::from_utf8(r.take(len).ok_or_else(bad)?).map_err(|_| bad())?.to_string();
            let t = r.u8().ok_or_else(bad)?;
            if t as usize >= NT {
                return Err(bad());
            }
            tagdict.insert(w, t);
        }
        let nw = r.u32().ok_or_else(bad)? as usize;
        if nw > r.remaining() / 9 {
            return Err(bad());
        }
        let mut weights = HashMap::new();
        weights.try_reserve(nw).map_err(|_| bad())?;
        for _ in 0..nw {
            let k = u64::from_le_bytes(r.take(8).ok_or_else(bad)?.try_into().map_err(|_| bad())?);
            let n = r.u8().ok_or_else(bad)? as usize;
            if n > NT {
                return Err(bad());
            }
            let mut ws = Vec::with_capacity(n);
            for _ in 0..n {
                let t = r.u8().ok_or_else(bad)?;
                let x = f32::from_le_bytes(r.take(4).ok_or_else(bad)?.try_into().map_err(|_| bad())?);
                if t as usize >= NT || !x.is_finite() {
                    return Err(bad());
                }
                ws.push((t, x));
            }
            weights.insert(k, ws);
        }
        if r.at != b.len() {
            return Err(bad());
        }
        Ok(Tagger { weights, tagdict, source })
    }

    /// A lookup-only tagger for tests: listed words get their tag, everything else is NOUN.
    #[cfg(test)]
    pub(crate) fn from_dict(entries: &[(&str, &str)]) -> Tagger {
        let mut weights = HashMap::new();
        weights.insert(h(&["bias"]), vec![(NOUN, 1.0)]);
        let tagdict = entries.iter().map(|(w, t)| (w.to_string(), tag_id(t).expect("tag"))).collect();
        Tagger { weights, tagdict, source: "test lookup".into() }
    }

    pub fn len(&self) -> usize {
        self.weights.len()
    }

    pub fn is_empty(&self) -> bool {
        self.weights.is_empty()
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn remaining(&self) -> usize {
        self.b.len() - self.at
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|s| u16::from_le_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
}

fn argmax(scores: &[f32; NT]) -> u8 {
    let mut best = 0;
    for t in 1..NT {
        // Ties go to the lower tag id, so results never depend on hash order.
        if scores[t] > scores[best] {
            best = t;
        }
    }
    best as u8
}

// ---------------------------------------------------------------------------------------------
// Training (used by the separate deck-train tool; pure and deterministic)
// ---------------------------------------------------------------------------------------------

/// One training sentence: words and gold tags.
pub struct Example {
    pub tokens: Vec<TagToken>,
    pub tags: Vec<u8>,
}

#[derive(Default)]
struct Param {
    w: [f32; NT],
    total: [f64; NT],
    stamp: [u32; NT],
}

/// Train an averaged perceptron. Deterministic: the shuffle uses a fixed seed.
pub fn train(examples: &[Example], iterations: usize, mut progress: impl FnMut(usize, f64)) -> Tagger {
    let tagdict = make_tagdict(examples);
    let mut params: HashMap<u64, Param> = HashMap::new();
    let mut step: u32 = 0;
    let mut order: Vec<usize> = (0..examples.len()).collect();
    let mut seed: u64 = 0x5eed;
    let mut feats = Vec::new();
    for it in 0..iterations {
        let (mut right, mut total) = (0usize, 0usize);
        for &e in &order {
            let ex = &examples[e];
            let ctx = Ctx::new(&ex.tokens);
            let mut tags: Vec<u8> = Vec::with_capacity(ex.tags.len());
            for i in 0..ex.tokens.len() {
                let gold = ex.tags[i];
                let guess = if let Some(t) = fixed(&ctx.words[i + 2]).or_else(|| tagdict.get(&ctx.words[i + 2]).copied()) {
                    t
                } else {
                    let p1 = tag_name(i.checked_sub(1).map(|j| tags[j]), 0);
                    let p2 = tag_name(i.checked_sub(2).map(|j| tags[j]), 1);
                    ctx.features(i, p1, p2, &mut feats);
                    let mut scores = [0f32; NT];
                    for f in &feats {
                        if let Some(p) = params.get(f) {
                            for (t, s) in scores.iter_mut().enumerate() {
                                *s += p.w[t];
                            }
                        }
                    }
                    let guess = argmax(&scores);
                    step += 1;
                    if guess != gold {
                        for f in &feats {
                            let p = params.entry(*f).or_default();
                            for (t, d) in [(gold as usize, 1.0f32), (guess as usize, -1.0f32)] {
                                p.total[t] += (step - p.stamp[t]) as f64 * p.w[t] as f64;
                                p.stamp[t] = step;
                                p.w[t] += d;
                            }
                        }
                    }
                    guess
                };
                right += (guess == gold) as usize;
                total += 1;
                tags.push(guess);
            }
        }
        progress(it + 1, right as f64 / total.max(1) as f64);
        // Fisher–Yates with a small LCG: the same order on every machine.
        for i in (1..order.len()).rev() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let j = (seed >> 33) as usize % (i + 1);
            order.swap(i, j);
        }
    }
    // Average, and keep only weights that matter.
    let mut weights = HashMap::new();
    for (k, p) in params {
        let mut ws = Vec::new();
        for t in 0..NT {
            let total = p.total[t] + (step - p.stamp[t]) as f64 * p.w[t] as f64;
            let avg = (total / step.max(1) as f64) as f32;
            if avg.abs() >= 1e-3 {
                ws.push((t as u8, avg));
            }
        }
        if !ws.is_empty() {
            weights.insert(k, ws);
        }
    }
    Tagger { weights, tagdict, source: String::new() }
}

/// Words seen at least 20 times with one tag at least 97% of the time are tagged by lookup.
fn make_tagdict(examples: &[Example]) -> HashMap<String, u8> {
    let mut counts: HashMap<String, [u32; NT]> = HashMap::new();
    for ex in examples {
        for (tok, &t) in ex.tokens.iter().zip(&ex.tags) {
            counts.entry(normalise(&tok.text)).or_insert([0; NT])[t as usize] += 1;
        }
    }
    let mut dict = HashMap::new();
    for (w, c) in counts {
        let n: u32 = c.iter().sum();
        let (best, &m) = c.iter().enumerate().max_by_key(|(i, &x)| (x, std::cmp::Reverse(*i))).unwrap();
        if n >= 20 && m as f64 / n as f64 >= 0.97 {
            dict.insert(w, best as u8);
        }
    }
    dict
}

/// Accuracy over examples: overall, and per gold tag (right, total).
pub fn evaluate(tagger: &Tagger, examples: &[Example]) -> (f64, [(usize, usize); NT]) {
    let mut per = [(0usize, 0usize); NT];
    let (mut right, mut total) = (0, 0);
    for ex in examples {
        let guess = tagger.tag(&ex.tokens);
        for (&g, &t) in guess.iter().zip(&ex.tags) {
            per[t as usize].1 += 1;
            if g == t {
                per[t as usize].0 += 1;
                right += 1;
            }
            total += 1;
        }
    }
    (right as f64 / total.max(1) as f64, per)
}

// ---------------------------------------------------------------------------------------------
// Reading UD treebanks into engine words
// ---------------------------------------------------------------------------------------------

/// Turn CoNLL-U sentences into training examples on the engine's own words. Each sentence is
/// rebuilt as text (honouring SpaceAfter=No) and split by the engine's tokeniser; an engine word
/// takes the tag of its first UD token when the rest are clitics ('s, n't, 're …), else the tag of
/// its last non-punctuation token (well-known → ADJ, 3.5 → NUM).
pub fn examples_from_conllu(src: &str) -> Vec<Example> {
    let mut out = Vec::new();
    let mut toks: Vec<(String, u8, bool)> = Vec::new(); // form, tag, space after
    // A multiword token ("1-2 don't" over "do" + "n't") is kept as its surface form, tagged with
    // its first part: the engine sees "don't" as one word too.
    let mut range: Option<(usize, String, bool, Option<u8>)> = None; // last id, form, space, tag
    let flush = |toks: &mut Vec<(String, u8, bool)>, out: &mut Vec<Example>| {
        if toks.is_empty() {
            return;
        }
        if let Some(e) = example_from_tokens(toks) {
            out.push(e);
        }
        toks.clear();
    };
    for line in src.lines() {
        if line.trim().is_empty() {
            flush(&mut toks, &mut out);
            range = None;
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 10 || cols[0].contains('.') {
            continue; // empty nodes
        }
        let space = !cols[9].split('|').any(|m| m == "SpaceAfter=No");
        if let Some((a, b)) = cols[0].split_once('-') {
            if let (Ok(_), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) {
                range = Some((b, cols[1].to_string(), space, None));
            }
            continue;
        }
        let Ok(id) = cols[0].parse::<usize>() else { continue };
        let Some(tag) = tag_id(cols[3]) else { continue };
        if let Some((last, form, sp, first)) = range.as_mut() {
            if id <= *last {
                first.get_or_insert(tag);
                if id == *last {
                    let t = first.unwrap_or(tag);
                    toks.push((std::mem::take(form), t, *sp));
                    range = None;
                }
                continue;
            }
            range = None;
        }
        toks.push((cols[1].to_string(), tag, space));
    }
    flush(&mut toks, &mut out);
    out
}

fn is_clitic(form: &str) -> bool {
    let f = form.to_lowercase().replace('’', "'");
    f.starts_with('\'') || f == "n't" || f == "nt"
}

fn example_from_tokens(toks: &[(String, u8, bool)]) -> Option<Example> {
    let mut text = String::new();
    let mut ranges = Vec::with_capacity(toks.len());
    for (form, _, space) in toks {
        let a = text.len();
        text.push_str(form);
        ranges.push((a, text.len()));
        if *space {
            text.push(' ');
        }
    }
    // A line that the block parser would read as markup (heading, list, rule) is kept as prose.
    let safe = format!("x {text}");
    let shift = 2;
    let doc = crate::text::parse(&safe, crate::text::QuoteStyle::Auto);
    let toks_sent = tokens_for(&doc, &safe);
    let mut tokens = Vec::new();
    let mut tags = Vec::new();
    for (s, sent) in doc.sentences.iter().zip(toks_sent) {
        for (k, mut tok) in sent.into_iter().enumerate() {
            let w = &doc.words[s.words.0 + k];
            if w.span.0 < shift {
                continue; // the "x" guard word
            }
            let (a, b) = (w.span.0 - shift, w.span.1 - shift);
            let covered: Vec<usize> = (0..toks.len()).filter(|&i| ranges[i].0 < b && ranges[i].1 > a).collect();
            let content: Vec<usize> = covered.iter().copied().filter(|&i| toks[i].1 != tag_id("PUNCT").unwrap()).collect();
            let Some(&first) = content.first() else { continue };
            let tag = if content.len() > 1 && content[1..].iter().all(|&i| is_clitic(&toks[i].0)) {
                toks[first].1
            } else {
                toks[*content.last().unwrap()].1
            };
            tok.initial = tokens.is_empty();
            tokens.push(tok);
            tags.push(tag);
        }
    }
    (!tokens.is_empty()).then_some(Example { tokens, tags })
}

#[cfg(test)]
mod tests;
