//! Deterministic transforms (spec §8.4): registered, editorially-classed rewrite rules that need
//! no LLM. Every rule obeys the invariants:
//!
//! 1. Protected spans (locked literals, numbers, project names, Markdown syntax) are masked
//!    before matching and never edited.
//! 2. Ambiguity means skip: a rule that cannot decide does not fire, and logs the case.
//! 3. Lexical and `tag.*` rules edit narration only unless dialogue is opted in.
//! 4. Rules are idempotent, and replacements within a pass never cascade.
//! 5. A repair pass (a/an, capitals, spaces) runs after deletions and replacements.
//! 6. Rules run in a fixed order; every edit is logged with its span, rule and before/after.

use crate::analysis::{detect_names, possessive_base};
use crate::lexicon::{Lexicon, Source};
use crate::text::{self, Doc, QuoteRole, QuoteStyle, SPEECH_VERBS};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Safety {
    /// On by default.
    Safe,
    /// Off by default.
    Opinionated,
    /// Runs only with a user-supplied table.
    User,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleMeta {
    pub id: &'static str,
    pub safety: Safety,
    /// The phase that implements it (2 = needs the POS tagger).
    pub phase: u8,
    /// Edits words, so it is narration-only by default and is followed by the repair pass.
    pub lexical: bool,
    pub description: &'static str,
}

const fn r(id: &'static str, safety: Safety, phase: u8, lexical: bool, description: &'static str) -> RuleMeta {
    RuleMeta { id, safety, phase, lexical, description }
}

/// Every transform, in the fixed order they run.
pub const RULES: &[RuleMeta] = &[
    r("typo.whitespace", Safety::Safe, 1, false, "Collapse repeated spaces, trim trailing space (keeping Markdown hard breaks), one blank line around scene breaks."),
    r("typo.dashes_ellipses", Safety::Safe, 1, false, "-- to an em dash, ... to an ellipsis, with optional house dash spacing."),
    r("typo.curly_quotes", Safety::Safe, 1, false, "Straight quotes and apostrophes to curly ones. Skips measurements and leading elisions."),
    r("typo.quote_style", Safety::Opinionated, 1, false, "Convert double-quote dialogue to single or back, swapping nested quotes. Skips ambiguous paragraphs."),
    r("lex.phrase_map", Safety::User, 1, true, "A user find-and-replace table: whole words, case-preserving, no cascading."),
    r("tag.said_bookism", Safety::Opinionated, 1, true, "Replace fancy dialogue-tag verbs (retorted, opined) with said, from an explicit table."),
    r("tag.drop_adverb", Safety::Opinionated, 1, true, "Remove a manner adverb directly after a dialogue tag verb (said softly)."),
    r("lex.contractions", Safety::Opinionated, 1, true, "Expand or contract from explicit tables. 's and 'd are never touched."),
    r("punct.parens_to_dashes", Safety::Opinionated, 1, true, "A mid-sentence (aside) becomes a dashed aside."),
    r("punct.semicolon_to_stop", Safety::Opinionated, 2, true, "A semicolon between two main clauses of a statement becomes a full stop."),
    r("lex.intensifiers", Safety::Opinionated, 2, true, "Delete very/really/rather/somewhat before a gradable adjective or adverb."),
    r("para.split_speaker", Safety::Opinionated, 1, false, "Start a new paragraph when a different named speaker begins talking."),
    r("para.split_long", Safety::Opinionated, 1, false, "Split narration paragraphs over split_long_words at the sentence boundary nearest the middle."),
];

pub fn rule(id: &str) -> Option<&'static RuleMeta> {
    RULES.iter().find(|m| m.id == id)
}

/// The phase the engine currently implements. Phase-2 rules also need the POS model at run time.
pub const IMPLEMENTED_PHASE: u8 = 2;

/// Does this rule need the POS tagger?
pub fn needs_pos(m: &RuleMeta) -> bool {
    m.phase >= 2
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DashSpacing {
    /// Leave spacing as written; new dashes follow the chapter's majority.
    #[default]
    Keep,
    /// word—word
    Closed,
    /// word — word
    Spaced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ContractionMode {
    #[default]
    Expand,
    Contract,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct PhraseEntry {
    pub find: String,
    pub replace: String,
    /// Allow a single-word entry (otherwise only multi-word phrases apply).
    pub force: bool,
    /// Part-of-speech constraint on the first word, e.g. "NOUN" (a Universal Dependencies tag).
    /// A constrained single word applies without `force`. Needs the POS model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pos: Option<String>,
    /// Also edit inside dialogue.
    pub dialogue: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TransformConfig {
    /// Rules to switch on in addition to the safe ones.
    pub enable: Vec<String>,
    /// Rules to switch off.
    pub disable: Vec<String>,
    /// Run exactly these rules (overrides enable/disable).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only: Option<Vec<String>>,
    /// Lexical rules allowed to edit dialogue too (character voice is protected by default).
    pub dialogue: Vec<String>,
    /// para.split_long: paragraphs longer than this (in words) are split.
    pub split_long_words: usize,
    pub dash_spacing: DashSpacing,
    /// typo.quote_style: the style to convert to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote_style: Option<QuoteStyle>,
    pub contractions: ContractionMode,
    /// tag.said_bookism table (empty = the built-in table).
    pub bookisms: BTreeMap<String, String>,
    /// tag.drop_adverb list (empty = the built-in list).
    pub manner_adverbs: Vec<String>,
    /// lex.phrase_map table.
    pub phrase_map: Vec<PhraseEntry>,
    /// Literal strings that are never edited.
    pub locked: Vec<String>,
}

impl Default for TransformConfig {
    fn default() -> Self {
        TransformConfig {
            enable: Vec::new(),
            disable: Vec::new(),
            only: None,
            dialogue: Vec::new(),
            split_long_words: 120,
            dash_spacing: DashSpacing::Keep,
            quote_style: None,
            contractions: ContractionMode::Expand,
            bookisms: BTreeMap::new(),
            manner_adverbs: Vec::new(),
            phrase_map: Vec::new(),
            locked: Vec::new(),
        }
    }
}

impl TransformConfig {
    /// The rules that will run, in order. Errors name unknown rules, rules from a later phase,
    /// and settings a rule needs but lacks.
    pub fn enabled(&self) -> Result<Vec<&'static RuleMeta>, String> {
        let check = |ids: &[String]| -> Result<(), String> {
            for id in ids {
                match rule(id) {
                    None => return Err(format!("unknown transform '{id}'")),
                    Some(m) if m.phase > IMPLEMENTED_PHASE => {
                        return Err(format!("transform '{id}' needs the POS tagger (phase P{}); not available yet", m.phase))
                    }
                    _ => {}
                }
            }
            Ok(())
        };
        check(&self.enable)?;
        check(&self.disable)?;
        check(&self.dialogue)?;
        if let Some(o) = &self.only {
            check(o)?;
        }
        for e in &self.phrase_map {
            if let Some(t) = &e.pos {
                if crate::pos::tag_id(&t.to_uppercase()).is_none() {
                    return Err(format!("phrase_map entry '{}': unknown POS tag '{t}' (use NOUN, VERB, ADJ, ADV …)", e.find));
                }
            }
            if e.find.split_whitespace().next().is_none() {
                return Err("phrase_map entry with an empty 'find'".into());
            }
            // The repair pass rewrites a/an after every lexical edit; a table entry for them would
            // fire again on the next run.
            let toks: Vec<String> = e.find.split_whitespace().map(|t| t.to_lowercase()).collect();
            if toks.len() == 1 && (toks[0] == "a" || toks[0] == "an") {
                return Err(format!("phrase_map entry '{}': the articles a/an are managed by the repair pass", e.find));
            }
        }
        if self.split_long_words < 20 {
            return Err("split_long_words must be at least 20".into());
        }
        let on: Vec<&'static RuleMeta> = RULES
            .iter()
            .filter(|m| m.phase <= IMPLEMENTED_PHASE)
            .filter(|m| match &self.only {
                Some(o) => o.iter().any(|x| x == m.id),
                None => {
                    let by_default = match m.safety {
                        Safety::Safe => true,
                        Safety::Opinionated => false,
                        Safety::User => !self.phrase_map.is_empty(),
                    };
                    (by_default || self.enable.iter().any(|x| x == m.id)) && !self.disable.iter().any(|x| x == m.id)
                }
            })
            .collect();
        if on.iter().any(|m| m.id == "typo.quote_style") && self.quote_style.is_none() {
            return Err("typo.quote_style needs quote_style = \"double\" or \"single\"".into());
        }
        if self.quote_style == Some(QuoteStyle::Auto) {
            return Err("quote_style for typo.quote_style must be double or single".into());
        }
        Ok(on)
    }
}

// ---------------------------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Edit {
    pub rule: &'static str,
    /// Half-open byte span in the text this rule ran on.
    pub span: [usize; 2],
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Skip {
    pub rule: &'static str,
    pub span: [usize; 2],
    pub text: String,
    pub reason: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleLog {
    pub rule: &'static str,
    pub applied: usize,
    pub edits: Vec<Edit>,
    pub skipped: Vec<Skip>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransformOutput {
    pub text: String,
    pub rules: Vec<RuleLog>,
}

impl TransformOutput {
    pub fn edits(&self) -> usize {
        self.rules.iter().map(|r| r.applied).sum()
    }
}

// ---------------------------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------------------------

const BOOKISMS: &[(&str, &str)] = &[
    ("retorted", "said"),
    ("opined", "said"),
    ("exclaimed", "said"),
    ("declared", "said"),
    ("stated", "said"),
    ("interjected", "said"),
    ("quipped", "said"),
    ("remarked", "said"),
    ("responded", "said"),
    ("uttered", "said"),
    ("expounded", "said"),
    ("proclaimed", "said"),
    ("asserted", "said"),
    ("averred", "said"),
    ("ejaculated", "said"),
];

/// Manner adverbs that tag.drop_adverb may remove. "quietly" is deliberately absent (stealth),
/// as are focus adverbs such as "finally" and "only".
const MANNER_ADVERBS: &[&str] = &[
    "softly", "angrily", "sadly", "happily", "gently", "coldly", "sharply", "firmly", "brightly", "cheerfully",
    "bitterly", "harshly", "sternly", "calmly", "nervously", "impatiently", "sarcastically", "dryly", "drily",
    "wearily", "tiredly", "eagerly", "excitedly", "furiously", "irritably", "gruffly", "flatly", "smugly", "sweetly",
    "warmly", "tersely", "curtly", "icily", "menacingly", "playfully", "teasingly", "thoughtfully", "hesitantly",
    "uncertainly", "anxiously", "worriedly", "solemnly", "grimly", "mockingly", "defensively", "innocently",
    "casually", "fiercely", "coolly", "testily", "petulantly", "haughtily", "airily", "breezily", "earnestly",
];

/// Prepositions after which a tag verb is not a plain speech verb ("barked at her").
const NOT_TO_PREPS: &[&str] = &[
    "at", "with", "into", "from", "over", "through", "toward", "towards", "across", "on", "in", "upon", "against",
    "about", "under", "for", "off", "out", "up", "down", "back", "around",
];

const CONTRACTIONS: &[(&str, &str)] = &[
    ("don't", "do not"),
    ("doesn't", "does not"),
    ("didn't", "did not"),
    ("can't", "cannot"),
    ("couldn't", "could not"),
    ("won't", "will not"),
    ("wouldn't", "would not"),
    ("shouldn't", "should not"),
    ("isn't", "is not"),
    ("aren't", "are not"),
    ("wasn't", "was not"),
    ("weren't", "were not"),
    ("hasn't", "has not"),
    ("haven't", "have not"),
    ("hadn't", "had not"),
    ("mustn't", "must not"),
    ("needn't", "need not"),
    ("i'm", "i am"),
    ("you're", "you are"),
    ("we're", "we are"),
    ("they're", "they are"),
    ("i've", "i have"),
    ("you've", "you have"),
    ("we've", "we have"),
    ("they've", "they have"),
    ("i'll", "i will"),
    ("you'll", "you will"),
    ("he'll", "he will"),
    ("she'll", "she will"),
    ("we'll", "we will"),
    ("they'll", "they will"),
    ("it'll", "it will"),
];

const PRONOUNS: &[&str] = &["he", "she", "they", "i", "we", "you", "it", "his", "her", "their"];

const LABEL_WORDS: &[&str] = &["chapter", "see", "cf", "e.g", "i.e", "fig", "figure", "page", "p", "pp", "part", "book", "vol", "ch", "note"];

// ---------------------------------------------------------------------------------------------
// The pass context and masks
// ---------------------------------------------------------------------------------------------

struct Pass<'a> {
    text: &'a str,
    doc: Doc,
    mask: Vec<(usize, usize)>,
    cfg: &'a TransformConfig,
    names: HashSet<String>,
    /// This rule may edit dialogue.
    dialogue_ok: bool,
    nl: &'static str,
    /// POS tags per word, for the rules that need them.
    tags: Option<Vec<u8>>,
}

impl Pass<'_> {
    fn masked(&self, a: usize, b: usize) -> bool {
        masked(&self.mask, a, b)
    }
    fn snippet(&self, a: usize, b: usize) -> String {
        snippet(self.text, a, b)
    }
    fn skip(&self, rule: &'static str, a: usize, b: usize, reason: &'static str) -> Skip {
        Skip { rule, span: [a, b], text: self.snippet(a, b), reason }
    }
    fn edit(&self, rule: &'static str, a: usize, b: usize, after: impl Into<String>) -> Edit {
        Edit { rule, span: [a, b], before: self.text[a..b].to_string(), after: after.into() }
    }
    /// Only whitespace (no punctuation or markup) between two byte positions.
    fn gap_is_space(&self, a: usize, b: usize) -> bool {
        a <= b && self.text[a..b].chars().all(|c| c == ' ' || c == '\t' || c == '\n' || c == '\r') && a < b
    }
}

fn snippet(text: &str, a: usize, b: usize) -> String {
    let mut lo = a.saturating_sub(20);
    while !text.is_char_boundary(lo) {
        lo -= 1;
    }
    let mut hi = (b + 20).min(text.len());
    while !text.is_char_boundary(hi) {
        hi += 1;
    }
    text[lo..hi].replace(['\n', '\r'], " ")
}

/// Does [a, b) overlap a protected range? A zero-width position is protected when strictly inside one.
fn masked(mask: &[(usize, usize)], a: usize, b: usize) -> bool {
    let i = mask.partition_point(|r| r.1 <= a);
    match mask.get(i) {
        None => false,
        Some(&(s, e)) => {
            if a == b {
                s < a && a < e
            } else {
                s < b && a < e
            }
        }
    }
}

/// Is the whole of [a, b) inside one protected range?
fn fully_masked(mask: &[(usize, usize)], a: usize, b: usize) -> bool {
    let i = mask.partition_point(|r| r.1 < b);
    mask.get(i).is_some_and(|&(s, e)| s <= a && b <= e)
}

/// Line spans (start, end without the line ending).
fn lines(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    // A byte-order mark is not part of the first line.
    let mut start = if text.starts_with('\u{feff}') { '\u{feff}'.len_utf8() } else { 0 };
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            let end = if i > start && text.as_bytes()[i - 1] == b'\r' { i - 1 } else { i };
            out.push((start, end));
            start = i + 1;
        }
    }
    out.push((start, text.len()));
    out
}

/// Protected byte ranges, sorted and merged (invariant 1).
fn protected(text: &str, doc: &Doc, lex: &Lexicon, locked: &[String]) -> Vec<(usize, usize)> {
    let mut r: Vec<(usize, usize)> = Vec::new();
    let mut in_fence: Option<usize> = None;
    let mut in_comment: Option<usize> = None;
    for (s, e) in lines(text) {
        let line = &text[s..e];
        let t = line.trim();
        if let Some(fs) = in_fence {
            if t.starts_with("```") {
                r.push((fs, e));
                in_fence = None;
            }
            continue;
        }
        // Where inline scanning of this line starts (after a comment that closes on it).
        let mut from = 0;
        if let Some(cs) = in_comment {
            match line.find("-->") {
                Some(k) => {
                    r.push((cs, s + k + 3));
                    in_comment = None;
                    from = k + 3;
                }
                None => continue,
            }
        }
        if from == 0 && t.starts_with("```") {
            in_fence = Some(s);
            continue;
        }
        if from == 0 && t.starts_with("<!--") && !t.contains("-->") {
            in_comment = Some(s);
            continue;
        }
        if from == 0 && text::is_heading(line) || text::is_scene_break(line) || (!t.is_empty() && t.chars().all(|c| c == '=')) {
            r.push((s, e));
            continue;
        }
        // Inline: code spans, HTML tags and comments, link targets, URLs.
        let b = line.as_bytes();
        let mut i = from;
        while i < b.len() {
            match b[i] {
                b'`' => {
                    let run = b[i..].iter().take_while(|&&c| c == b'`').count();
                    let fence = &line[i..i + run];
                    if let Some(k) = line[i + run..].find(fence) {
                        r.push((s + i, s + i + run + k + run));
                        i += run + k + run;
                        continue;
                    }
                    r.push((s + i, s + i + run));
                    i += run;
                    continue;
                }
                b'<' if line[i..].starts_with("<!--") => {
                    // A comment runs to "-->", which may contain '>' or be on a later line.
                    match line[i + 4..].find("-->") {
                        Some(k) => {
                            r.push((s + i, s + i + 4 + k + 3));
                            i += 4 + k + 3;
                            continue;
                        }
                        None => {
                            r.push((s + i, e));
                            in_comment = Some(e);
                            break;
                        }
                    }
                }
                b'<' if b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'/' || *c == b'!') => {
                    if let Some(k) = line[i..].find('>') {
                        r.push((s + i, s + i + k + 1));
                        i += k + 1;
                        continue;
                    }
                }
                b']' if b.get(i + 1) == Some(&b'(') => {
                    if let Some(k) = line[i..].find(')') {
                        r.push((s + i, s + i + k + 1));
                        i += k + 1;
                        continue;
                    }
                }
                b'h' if line[i..].starts_with("http://") || line[i..].starts_with("https://") => {
                    let k = line[i..].find(|c: char| c.is_whitespace() || c == ')' || c == '>').unwrap_or(line.len() - i);
                    r.push((s + i, s + i + k));
                    i += k;
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
    }
    if let Some(fs) = in_fence {
        r.push((fs, text.len()));
    }
    if let Some(cs) = in_comment {
        r.push((cs, text.len()));
    }
    // Numbers, with measurement marks directly after them (5'11"). A straight mark that the
    // parser resolved as closing a quotation ("Meet me at 5") is not a measurement.
    let closing: std::collections::HashSet<usize> = doc.quotes.iter().filter(|q| q.role == text::QuoteRole::Close).map(|q| q.span.0).collect();
    for w in &doc.words {
        if w.text.chars().any(|c| c.is_ascii_digit()) {
            let mut end = w.span.1;
            while let Some(c) = text[end..].chars().next() {
                if ("'\"′″".contains(c) && !closing.contains(&end)) || c.is_ascii_digit() {
                    end += c.len_utf8();
                } else {
                    break;
                }
            }
            r.push((w.span.0, end));
        }
    }
    // Project names.
    for w in &doc.words {
        if w.capitalised && lex.project_names.contains(possessive_base(&w.lower)) {
            r.push((w.span.0, w.span.1));
        }
    }
    // HTML character references (&amp; &#38; &#x26;): their semicolons are not punctuation.
    {
        let b = text.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'&' {
                let mut j = i + 1;
                if b.get(j) == Some(&b'#') {
                    j += 1;
                    if matches!(b.get(j), Some(b'x' | b'X')) {
                        j += 1;
                    }
                }
                let start = j;
                while j < b.len() && j - start < 32 && b[j].is_ascii_alphanumeric() {
                    j += 1;
                }
                if j > start && b.get(j) == Some(&b';') {
                    r.push((i, j + 1));
                    i = j + 1;
                    continue;
                }
            }
            i += 1;
        }
    }
    // Locked literals.
    for lit in locked.iter().filter(|l| !l.is_empty()) {
        let mut from = 0;
        while let Some(k) = text[from..].find(lit.as_str()) {
            r.push((from + k, from + k + lit.len()));
            from += k + lit.len();
        }
    }
    r.sort();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (a, b) in r {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

// ---------------------------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------------------------

/// Apply the enabled transforms in order. `style` is the analysis quote style.
pub fn run(src: &str, lex: &Lexicon, cfg: &TransformConfig, style: QuoteStyle) -> Result<TransformOutput, String> {
    let rules = cfg.enabled()?;
    if lex.tagger().is_none() {
        let want = rules.iter().find(|m| needs_pos(m) || (m.id == "lex.phrase_map" && cfg.phrase_map.iter().any(|e| e.pos.is_some())));
        if let Some(m) = want {
            return Err(format!("transform '{}' needs the POS model (pos-ewt.bin), which is not installed; see the README to build it", m.id));
        }
    }
    let mut text = src.to_string();
    let mut logs = Vec::new();
    let mut style = style;
    for meta in rules {
        let parse_style = if meta.id == "typo.quote_style" { QuoteStyle::Auto } else { style };
        let doc = text::parse(&text, parse_style);
        let mask = protected(&text, &doc, lex, &cfg.locked);
        let names = detect_names(&doc, lex);
        let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let dialogue_ok = cfg.dialogue.iter().any(|d| d == meta.id) || !meta.lexical;
        let wants_tags = needs_pos(meta) || (meta.id == "lex.phrase_map" && cfg.phrase_map.iter().any(|e| e.pos.is_some()));
        let tags = if wants_tags { lex.tagger().map(|t| t.tag_doc(&doc, &text)) } else { None };
        let p = Pass { text: &text, doc, mask, cfg, names, dialogue_ok, nl, tags };
        let (edits, mut skipped) = match meta.id {
            "typo.whitespace" => r_whitespace(&p),
            "typo.dashes_ellipses" => r_dashes(&p),
            "typo.curly_quotes" => r_curly(&p),
            "typo.quote_style" => r_quote_style(&p),
            "lex.phrase_map" => r_phrase_map(&p),
            "tag.said_bookism" => r_bookism(&p),
            "tag.drop_adverb" => r_drop_adverb(&p),
            "lex.contractions" => r_contractions(&p),
            "punct.parens_to_dashes" => r_parens(&p),
            "punct.semicolon_to_stop" => r_semicolon(&p),
            "lex.intensifiers" => r_intensifiers(&p),
            "para.split_speaker" => r_split_speaker(&p),
            "para.split_long" => r_split_long(&p),
            other => return Err(format!("transform '{other}' is not implemented")),
        };
        let (new_text, applied, sites, rejected) = apply(&text, &p.mask, edits);
        skipped.extend(rejected);
        logs.push(RuleLog { rule: meta.id, applied: applied.len(), edits: applied.clone(), skipped });
        let changed = !applied.is_empty();
        text = new_text;
        if meta.lexical && changed {
            let doc = text::parse(&text, style);
            let mask = protected(&text, &doc, lex, &cfg.locked);
            let fixes = repair(&text, &sites, lex);
            let (t2, applied2, _, rejected2) = apply(&text, &mask, fixes);
            if !applied2.is_empty() || !rejected2.is_empty() {
                logs.push(RuleLog { rule: "repair", applied: applied2.len(), edits: applied2, skipped: rejected2 });
            }
            text = t2;
        }
        if meta.id == "typo.quote_style" && changed {
            style = cfg.quote_style.unwrap_or(style);
        }
    }
    Ok(TransformOutput { text, rules: logs })
}

/// A site in the new text where a replacement landed, plus what it replaced.
#[derive(Debug, Clone)]
struct Site {
    start: usize,
    end: usize,
    before: String,
}

/// Apply non-overlapping edits. Returns the new text, the applied edits (old coordinates), the
/// sites in new coordinates, and the edits rejected as overlapping or protected.
fn apply(text: &str, mask: &[(usize, usize)], mut edits: Vec<Edit>) -> (String, Vec<Edit>, Vec<Site>, Vec<Skip>) {
    edits.sort_by(|a, b| a.span[0].cmp(&b.span[0]).then(a.span[1].cmp(&b.span[1])));
    let mut out = String::with_capacity(text.len());
    let mut applied = Vec::new();
    let mut sites = Vec::new();
    let mut rejected = Vec::new();
    let mut last = 0usize;
    let mut last_was_insert_at: Option<usize> = None;
    for e in edits {
        let [a, b] = e.span;
        if e.before == e.after {
            continue;
        }
        if a < last || (a == b && last_was_insert_at == Some(a)) {
            rejected.push(Skip { rule: e.rule, span: e.span, text: snippet(text, a, b), reason: "overlaps another edit" });
            continue;
        }
        if masked(mask, a, b) {
            rejected.push(Skip { rule: e.rule, span: e.span, text: snippet(text, a, b), reason: "protected" });
            continue;
        }
        out.push_str(&text[last..a]);
        let start = out.len();
        out.push_str(&e.after);
        sites.push(Site { start, end: out.len(), before: e.before.clone() });
        last = b;
        last_was_insert_at = if a == b { Some(a) } else { None };
        applied.push(e);
    }
    out.push_str(&text[last..]);
    (out, applied, sites, rejected)
}

// ---------------------------------------------------------------------------------------------
// Repair pass (invariant 5)
// ---------------------------------------------------------------------------------------------

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '\'' || c == '’' || c == '-'
}

/// The word ending at or before `pos` (skipping spaces): (start, end).
fn word_before(text: &str, pos: usize) -> Option<(usize, usize)> {
    let head = &text[..pos];
    let mut trimmed = head.trim_end_matches(' ');
    // Opening marks between the article and the edit ("a *very old*") are skipped too, but only
    // when a space comes before them: a mark straight after a word closes it ("A" very).
    let marks = trimmed.trim_end_matches(|c: char| OPENING_MARKS.contains(c));
    if marks.len() < trimmed.len() && marks.ends_with(' ') {
        trimmed = marks.trim_end_matches(' ');
    }
    let end = trimmed.len();
    let start = trimmed.char_indices().rev().take_while(|(_, c)| is_word_char(*c)).last().map(|(i, _)| i)?;
    Some((start, end))
}

/// Inline marks that may sit between an article and its word.
const OPENING_MARKS: &str = "*_“‘\"'";

/// The word starting at or after `pos` (skipping spaces and opening marks).
fn word_after(text: &str, pos: usize) -> Option<(usize, usize)> {
    let rest = &text[pos..];
    let off = rest.find(|c: char| !(c == ' ' || "*_“‘\"'(".contains(c)))?;
    let start = pos + off;
    let len: usize = text[start..].chars().take_while(|c| is_word_char(*c)).map(char::len_utf8).sum();
    if len == 0 {
        None
    } else {
        Some((start, start + len))
    }
}

/// Does the word start with a vowel sound? None if unknown (numbers, unknown words).
fn vowel_sound(lex: &Lexicon, word: &str) -> Option<bool> {
    let first = word.chars().next()?;
    if !first.is_alphabetic() {
        return None;
    }
    let lower = word.to_lowercase().replace('’', "'");
    let p = lex.pron(possessive_base(&lower));
    if p.source == Source::Missing || p.source == Source::Guessed {
        return None;
    }
    p.phones.first().map(|ph| ph.is_vowel())
}

fn repair(text: &str, sites: &[Site], lex: &Lexicon) -> Vec<Edit> {
    let mut fixes: BTreeMap<usize, Edit> = BTreeMap::new();
    let mut add = |a: usize, b: usize, after: String| {
        fixes.entry(a).or_insert(Edit { rule: "repair", span: [a, b], before: text[a..b].to_string(), after });
    };
    let article = |a0: usize, a1: usize, w0: usize, w1: usize| -> Option<(usize, usize, String)> {
        let art = &text[a0..a1];
        let lower = art.to_lowercase();
        // "a (obviously) …": the article agrees with what follows the brackets, not the aside.
        if lower != "a" && lower != "an" || text[a1..w0].contains('(') {
            return None;
        }
        let want_an = vowel_sound(lex, &text[w0..w1])?;
        if (lower == "an") == want_an || art.chars().all(|c| c.is_uppercase()) && art.len() > 1 {
            return None;
        }
        let cap = art.starts_with(|c: char| c.is_uppercase());
        let new = match (want_an, cap) {
            (true, true) => "An",
            (true, false) => "an",
            (false, true) => "A",
            (false, false) => "a",
        };
        Some((a0, a1, new.to_string()))
    };
    for s in sites {
        // a/an before the site, when the site changed the following word.
        if let Some((a0, a1)) = word_before(text, s.start) {
            let gap = &text[a1..s.start];
            let opening_only = gap.starts_with(' ') && gap.chars().all(|c| c == ' ' || OPENING_MARKS.contains(c));
            if gap.chars().all(|c| c == ' ') || opening_only {
                if let Some((w0, w1)) = word_after(text, s.start) {
                    if let Some((x, y, n)) = article(a0, a1, w0, w1) {
                        add(x, y, n);
                    }
                }
            }
        }
        // a/an at the end of the replacement itself.
        if s.end > s.start {
            if let Some((a0, a1)) = word_before(text, s.end) {
                if a0 >= s.start && a1 == s.end {
                    if let Some((w0, w1)) = word_after(text, s.end) {
                        if let Some((x, y, n)) = article(a0, a1, w0, w1) {
                            add(x, y, n);
                        }
                    }
                }
            }
        }
        // Spaces after a deletion: no doubled space, no space before punctuation, and no
        // leading space at the start of a line or after an opening quote.
        let line_start = s.start == 0 || text[..s.start].ends_with(['\n', '“', '‘', '"', '(']);
        if s.start == s.end && s.start > 0 && text.as_bytes()[s.start - 1] == b' ' {
            if let Some(c) = text[s.start..].chars().next() {
                if c == ' ' || ",.;:!?".contains(c) {
                    add(s.start - 1, s.start, String::new());
                }
            }
        } else if s.start == s.end && line_start && text[s.start..].starts_with(' ') {
            let n = text[s.start..].len() - text[s.start..].trim_start_matches(' ').len();
            add(s.start, s.start + n, String::new());
        }
        // A deleted capitalised sentence opener: capitalise what now starts the sentence. Only at
        // a real sentence start (not a capitalised name deleted mid-sentence).
        let before_cap = s.before.trim_start().starts_with(|c: char| c.is_uppercase());
        let head = text[..s.start].trim_end_matches([' ', '“', '‘', '"']);
        let sentence_start = head.is_empty() || head.ends_with(['.', '!', '?', '\n', '…']);
        if before_cap && s.start == s.end && sentence_start {
            if let Some((w0, _)) = word_after(text, s.start) {
                let c = text[w0..].chars().next().unwrap();
                if c.is_lowercase() {
                    add(w0, w0 + c.len_utf8(), c.to_uppercase().collect());
                }
            }
        }
    }
    fixes.into_values().collect()
}

// ---------------------------------------------------------------------------------------------
// Case helpers
// ---------------------------------------------------------------------------------------------

fn match_case(original: &str, replacement: &str) -> String {
    let letters: Vec<char> = original.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        return replacement.to_uppercase();
    }
    if letters.first().is_some_and(|c| c.is_uppercase()) {
        let mut cs = replacement.chars();
        return match cs.next() {
            Some(f) => f.to_uppercase().collect::<String>() + cs.as_str(),
            None => String::new(),
        };
    }
    replacement.to_string()
}

/// "i" on its own is always "I".
fn fix_pronoun_i(s: &str) -> String {
    s.split(' ').map(|w| if w == "i" { "I".to_string() } else { w.replace("i'", "I'") }).collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------------------------------------
// typo.whitespace
// ---------------------------------------------------------------------------------------------

fn looks_like_heading(line: &str) -> bool {
    let t = line.trim();
    t.chars().count() <= 60 && !t.ends_with(['.', '!', '?', '"', '”', '’', '\'', '…', ',', ';', ':'])
}

fn r_whitespace(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "typo.whitespace";
    let text = p.text;
    let ls = lines(text);
    let mut edits = Vec::new();
    let blank = |i: usize| text[ls[i].0..ls[i].1].trim().is_empty();
    // A '=' or '-' underline under a text line is a Markdown heading, not a scene break.
    let setext = |li: usize| {
        let t = text[ls[li].0..ls[li].1].trim();
        li > 0 && {
            let prev = &text[ls[li - 1].0..ls[li - 1].1];
            !prev.trim().is_empty() && (t.chars().all(|c| c == '=') || (t.chars().all(|c| c == '-') && looks_like_heading(prev)))
        }
    };
    // Blank lines that the scene-break collapsing below deletes: no separate trim edits for them,
    // so the two never overlap (which would need a second pass to settle).
    let mut deleted = vec![false; ls.len()];
    for li in 0..ls.len() {
        if !text::is_scene_break(&text[ls[li].0..ls[li].1]) || setext(li) {
            continue;
        }
        if li > 0 && blank(li - 1) {
            let mut k = li - 1;
            while k > 0 && blank(k - 1) {
                k -= 1;
            }
            for d in deleted.iter_mut().take(li - 1).skip(k) {
                *d = true;
            }
        }
        if li + 1 < ls.len() && blank(li + 1) {
            let mut k = li + 1;
            while k + 1 < ls.len() && blank(k + 1) {
                k += 1;
            }
            if k + 1 < ls.len() {
                for d in deleted.iter_mut().take(k + 1).skip(li + 2) {
                    *d = true;
                }
            }
        }
    }
    let mut in_fence = false;
    for (li, &(s, e)) in ls.iter().enumerate() {
        let line = &text[s..e];
        let t = line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || fully_masked(&p.mask, s, e) && !text::is_scene_break(line) {
            continue;
        }
        // Trailing whitespace (a two-space Markdown hard break before a non-blank line is kept).
        let body_end = s + line.trim_end_matches([' ', '\t']).len();
        let trailing = e - body_end;
        if trailing > 0 && !deleted[li] {
            let hard_break = trailing == 2 && &line[line.len() - 2..] == "  " && !t.is_empty() && li + 1 < ls.len() && !blank(li + 1);
            if !hard_break {
                edits.push(p.edit(R, body_end, e, ""));
            }
        }
        // Interior runs of spaces (not leading indentation, not tables).
        if !t.starts_with('|') {
            let lead = line.len() - line.trim_start().len();
            let b = text.as_bytes();
            let mut i = s + lead;
            while i < body_end {
                if b[i] == b' ' && i + 1 < body_end && b[i + 1] == b' ' {
                    let mut j = i;
                    while j < body_end && b[j] == b' ' {
                        j += 1;
                    }
                    edits.push(p.edit(R, i, j, " "));
                    i = j;
                } else {
                    i += 1;
                }
            }
        }
        // One blank line before and after a scene break.
        if text::is_scene_break(line) {
            if setext(li) {
                continue;
            }
            if li > 0 {
                let prev = &text[ls[li - 1].0..ls[li - 1].1];
                if !prev.trim().is_empty() {
                    edits.push(p.edit(R, s, s, p.nl));
                } else {
                    // Collapse several blank lines into one.
                    let mut k = li - 1;
                    while k > 0 && blank(k - 1) {
                        k -= 1;
                    }
                    if k < li - 1 {
                        edits.push(p.edit(R, ls[k].0, ls[li - 1].0, ""));
                    }
                }
            }
            if li + 1 < ls.len() {
                let next_blank = blank(li + 1);
                if !next_blank {
                    edits.push(p.edit(R, ls[li + 1].0, ls[li + 1].0, p.nl));
                } else {
                    let mut k = li + 1;
                    while k + 1 < ls.len() && blank(k + 1) {
                        k += 1;
                    }
                    if k > li + 1 && k + 1 < ls.len() {
                        edits.push(p.edit(R, ls[li + 2].0, ls[k + 1].0, ""));
                    }
                }
            }
        }
    }
    (edits, Vec::new())
}

// ---------------------------------------------------------------------------------------------
// typo.dashes_ellipses
// ---------------------------------------------------------------------------------------------

fn r_dashes(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "typo.dashes_ellipses";
    let text = p.text;
    let b = text.as_bytes();
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    let spacing = match p.cfg.dash_spacing {
        DashSpacing::Keep => None,
        s => Some(s),
    };
    let mut i = 0;
    while i < b.len() {
        // Hyphen runs.
        if b[i] == b'-' {
            let run = b[i..].iter().take_while(|&&c| c == b'-').count();
            if p.masked(i, i + run) {
                i += run;
                continue;
            }
            if run == 2 {
                edits.push(dash_edit(p, R, i, i + 2, spacing.map(|s| s == DashSpacing::Spaced)));
            } else if run > 2 {
                skipped.push(p.skip(R, i, i + run, "hyphen run"));
            }
            i += run;
            continue;
        }
        // Existing em dashes: spacing only.
        if text[i..].starts_with('—') {
            let run = text[i..].chars().take_while(|&c| c == '—').count() * '—'.len_utf8();
            if let Some(sp) = spacing {
                if !p.masked(i, i + run) {
                    let e = dash_edit(p, R, i, i + run, Some(sp == DashSpacing::Spaced));
                    if e.before != e.after {
                        edits.push(e);
                    }
                }
            }
            i += run;
            continue;
        }
        // Ellipses.
        if b[i] == b'.' {
            let run = b[i..].iter().take_while(|&&c| c == b'.').count();
            if run == 1 && text[i..].starts_with(". . .") && !text[i + 5..].starts_with(" .") {
                if !p.masked(i, i + 5) {
                    edits.push(p.edit(R, i, i + 5, "…"));
                }
                i += 5;
                continue;
            }
            if !p.masked(i, i + run) {
                match run {
                    3 => edits.push(p.edit(R, i, i + 3, "…")),
                    4 => edits.push(p.edit(R, i, i + 4, ".…")),
                    r if r > 4 => skipped.push(p.skip(R, i, i + run, "more than four dots")),
                    _ => {}
                }
            }
            i += run;
            continue;
        }
        i += text[i..].chars().next().map_or(1, char::len_utf8);
    }
    (edits, skipped)
}

/// An edit turning the dash at [a, b) into an em dash, re-spacing it when `spaced` is Some.
/// Dashes at a line edge or next to a quote mark (interrupted speech) keep their spacing.
fn dash_edit(p: &Pass, rule: &'static str, a: usize, b: usize, spaced: Option<bool>) -> Edit {
    let text = p.text;
    let before = &text[..a];
    let after = &text[b..];
    let sp_before = before.len() - before.trim_end_matches(' ').len();
    let sp_after = after.len() - after.trim_start_matches(' ').len();
    let prev = before.trim_end_matches(' ').chars().last();
    let next = after.trim_start_matches(' ').chars().next();
    let prev_ok = prev.is_some_and(|c| c.is_alphanumeric() || ",;:…’*_)".contains(c));
    let next_ok = next.is_some_and(|c| c.is_alphanumeric() || "*_(".contains(c));
    let inner = prev_ok && next_ok && sp_before <= 1 && sp_after <= 1;
    match spaced {
        Some(true) if inner => p.edit(rule, a - sp_before, b + sp_after, " — "),
        Some(false) if inner => p.edit(rule, a - sp_before, b + sp_after, "—"),
        _ => p.edit(rule, a, b, "—"),
    }
}

// ---------------------------------------------------------------------------------------------// typo.curly_quotes
// ---------------------------------------------------------------------------------------------

fn r_curly(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "typo.curly_quotes";
    let text = p.text;
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    // Straight marks count as quote context too, so nested quotes resolve in one pass.
    let opener = |c: Option<char>| c.is_none_or(|c| c.is_whitespace() || "([{—–-/“‘*_\"'".contains(c));
    let closer = |c: Option<char>| c.is_none_or(|c| c.is_whitespace() || ".,;:!?)]}—–-…’”*_\"'".contains(c));
    // Whether a double quotation is open in this paragraph: ambiguous marks pair up with it.
    let mut inside = false;
    for k in 0..chars.len() {
        let (i, c) = chars[k];
        match c {
            // A paragraph ends at a blank line; a single newline only wraps the line.
            '\n' => {
                if chars[k + 1..].iter().map(|x| x.1).take_while(|&c| c != '\n').all(|c| c == ' ' || c == '\t' || c == '\r') {
                    inside = false;
                }
                continue;
            }
            '“' => inside = true,
            '”' => inside = false,
            _ => {}
        }
        if c != '"' && c != '\'' {
            continue;
        }
        if p.masked(i, i + 1) {
            continue;
        }
        let prev = if k > 0 { Some(chars[k - 1].1) } else { None };
        let next = chars.get(k + 1).map(|x| x.1);
        if c == '"' {
            if prev.is_some_and(|x| x.is_ascii_digit()) {
                skipped.push(p.skip(R, i, i + 1, "measurement"));
                continue;
            }
            let open = match (opener(prev), closer(next)) {
                (true, false) => Some(true),
                (false, true) => Some(false),
                // Both or neither: pair with the quotation state (a mark after "I—" closes).
                (true, true) => Some(!inside),
                (false, false) => None,
            };
            match open {
                Some(o) => {
                    edits.push(p.edit(R, i, i + 1, if o { "“" } else { "”" }));
                    inside = o;
                }
                None => skipped.push(p.skip(R, i, i + 1, "ambiguous quote direction")),
            }
            continue;
        }
        // Single mark.
        let p_alnum = prev.is_some_and(|x| x.is_alphanumeric());
        let n_alnum = next.is_some_and(|x| x.is_alphanumeric());
        // rock 'n' roll
        if text[i..].starts_with("'n'") && !p_alnum || (k >= 2 && text[..i + 1].ends_with("'n'") && prev == Some('n') && !chars[k - 2].1.is_alphanumeric() && chars[k - 2].1 == '\'') {
            skipped.push(p.skip(R, i, i + 1, "leading elision"));
            continue;
        }
        if prev.is_some_and(|x| x.is_ascii_digit()) && !next.is_some_and(|x| x.is_alphabetic()) {
            skipped.push(p.skip(R, i, i + 1, "measurement"));
            continue;
        }
        if p_alnum && n_alnum {
            edits.push(p.edit(R, i, i + 1, "’"));
        } else if !p_alnum && n_alnum && opener(prev) {
            let word: String = chars[k + 1..].iter().map(|x| x.1).take_while(|x| x.is_alphanumeric()).collect::<String>().to_lowercase();
            let decade = word.len() >= 2 && word.chars().take(2).all(|x| x.is_ascii_digit());
            if text::ELISIONS.contains(&word.as_str()) || decade {
                skipped.push(p.skip(R, i, i + 1, "leading elision"));
            } else {
                edits.push(p.edit(R, i, i + 1, "‘"));
            }
        } else if !p_alnum && opener(prev) && next.is_some_and(|x| x == '"' || x == '“') {
            // An outer single quote opening straight into a double one: '"Run," he said.'
            edits.push(p.edit(R, i, i + 1, "‘"));
        } else if (p_alnum || prev.is_some_and(|x| ".,!?;:—…”\"".contains(x))) && closer(next) {
            edits.push(p.edit(R, i, i + 1, "’"));
        } else {
            skipped.push(p.skip(R, i, i + 1, "ambiguous apostrophe or quote"));
        }
    }
    (edits, skipped)
}

// ---------------------------------------------------------------------------------------------
// typo.quote_style
// ---------------------------------------------------------------------------------------------

fn swap_quote(c: &str, to_double: bool) -> Option<&'static str> {
    Some(match (c, to_double) {
        ("'", true) => "\"",
        ("‘", true) => "“",
        ("’", true) => "”",
        ("\"", false) => "'",
        ("“", false) => "‘",
        ("”", false) => "’",
        _ => return None,
    })
}

fn r_quote_style(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "typo.quote_style";
    let target = p.cfg.quote_style.unwrap_or(QuoteStyle::Double);
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    for (pi, para) in p.doc.paragraphs.iter().enumerate() {
        if para.style == target {
            continue;
        }
        let from_double = para.style == QuoteStyle::Double;
        let marks: Vec<_> = p.doc.quotes.iter().filter(|q| q.para == pi).collect();
        if marks.is_empty() {
            continue;
        }
        let primary = |q: &&text::QuoteMark| q.double == from_double;
        let opens = marks.iter().filter(|q| primary(q) && q.role == QuoteRole::Open).count();
        let closes = marks.iter().filter(|q| primary(q) && q.role == QuoteRole::Close).count();
        // Unresolved primary marks, or unresolved single marks next to double-quote dialogue, are
        // ambiguous. In single-quote paragraphs, unresolved double marks are nested quotes.
        let ambiguous = marks.iter().any(|q| q.role == QuoteRole::Unresolved && (primary(q) || !q.double));
        if ambiguous || opens != closes {
            skipped.push(p.skip(R, para.span.0, para.span.0.min(para.span.1), if ambiguous { "ambiguous quote pairing" } else { "unbalanced quotes" }));
            continue;
        }
        let mut para_edits = Vec::new();
        for q in &marks {
            let cur = &p.text[q.span.0..q.span.1];
            let new = if primary(q) && matches!(q.role, QuoteRole::Open | QuoteRole::Close) {
                swap_quote(cur, !from_double)
            } else if !from_double && q.double {
                // Nested double quotes inside single-quote dialogue become single.
                swap_quote(cur, false)
            } else {
                None
            };
            if let Some(n) = new {
                para_edits.push(p.edit(R, q.span.0, q.span.1, n));
            }
        }
        if para_edits.iter().any(|e| p.masked(e.span[0], e.span[1])) {
            skipped.push(p.skip(R, para.span.0, para.span.0, "protected quote in paragraph"));
            continue;
        }
        edits.extend(para_edits);
    }
    (edits, skipped)
}

// ---------------------------------------------------------------------------------------------
// Word helpers
// ---------------------------------------------------------------------------------------------

impl Pass<'_> {
    /// Next word in the same sentence, if only whitespace separates them.
    fn next_tight(&self, i: usize) -> Option<usize> {
        let w = &self.doc.words[i];
        let n = self.doc.words.get(i + 1)?;
        (n.sentence == w.sentence && self.gap_is_space(w.span.1, n.span.0)).then_some(i + 1)
    }
    /// Like prev_tight, but also across inline emphasis marks (* and _).
    fn prev_loose(&self, i: usize) -> Option<usize> {
        let w = &self.doc.words[i];
        let pw = self.doc.words.get(i.checked_sub(1)?)?;
        let gap = self.text.get(pw.span.1..w.span.0)?;
        (pw.sentence == w.sentence && gap.chars().all(|c| c == ' ' || c == '*' || c == '_')).then_some(i - 1)
    }
    fn prev_tight(&self, i: usize) -> Option<usize> {
        let w = &self.doc.words[i];
        let pw = self.doc.words.get(i.checked_sub(1)?)?;
        (pw.sentence == w.sentence && self.gap_is_space(pw.span.1, w.span.0)).then_some(i - 1)
    }
    fn sentence_has_dialogue(&self, i: usize) -> bool {
        self.doc.sentences[self.doc.words[i].sentence].dialogue_words > 0
    }
    fn editable(&self, i: usize) -> bool {
        self.dialogue_ok || !self.doc.words[i].dialogue
    }
}

// ---------------------------------------------------------------------------------------------
// lex.phrase_map
// ---------------------------------------------------------------------------------------------

fn r_phrase_map(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "lex.phrase_map";
    let mut skipped = Vec::new();
    let mut entries: Vec<(Vec<String>, &PhraseEntry)> = Vec::new();
    for e in &p.cfg.phrase_map {
        let toks: Vec<String> = e.find.split_whitespace().map(|t| t.to_lowercase().replace('’', "'")).collect();
        if toks.len() == 1 && !e.force && e.pos.is_none() {
            skipped.push(Skip { rule: R, span: [0, 0], text: e.find.clone(), reason: "single-word entry without force" });
            continue;
        }
        entries.push((toks, e));
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e.0.len()));
    let words = &p.doc.words;
    let mut edits = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let mut matched = None;
        'entry: for (toks, e) in &entries {
            let mut k = i;
            for (n, t) in toks.iter().enumerate() {
                if n > 0 {
                    match p.next_tight(k) {
                        Some(x) => k = x,
                        None => continue 'entry,
                    }
                }
                if &words[k].lower != t {
                    continue 'entry;
                }
            }
            if let Some(t) = &e.pos {
                let want = crate::pos::tag_id(&t.to_uppercase());
                if p.tags.as_ref().map(|tags| tags[i]) != want {
                    continue;
                }
            }
            let dlg_ok = e.dialogue || p.dialogue_ok;
            if !dlg_ok && (i..=k).any(|x| words[x].dialogue) {
                continue;
            }
            matched = Some((k, *e));
            break;
        }
        match matched {
            Some((k, e)) => {
                let (a, b) = (words[i].span.0, words[k].span.1);
                let orig = &p.text[a..b];
                edits.push(p.edit(R, a, b, match_case(orig, &e.replace)));
                i = k + 1;
            }
            None => i += 1,
        }
    }
    (edits, skipped)
}

// ---------------------------------------------------------------------------------------------
// tag.said_bookism and tag.drop_adverb
// ---------------------------------------------------------------------------------------------

/// Is word i within three words of dialogue in its sentence (a tag position)?
fn near_dialogue(p: &Pass, i: usize) -> bool {
    let words = &p.doc.words;
    let s = words[i].sentence;
    let lo = i.saturating_sub(3);
    let hi = (i + 3).min(words.len() - 1);
    (lo..=hi).any(|j| j != i && words[j].sentence == s && words[j].dialogue)
}

fn r_bookism(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "tag.said_bookism";
    let table: BTreeMap<String, String> = if p.cfg.bookisms.is_empty() {
        BOOKISMS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    } else {
        p.cfg.bookisms.iter().map(|(a, b)| (a.to_lowercase(), b.clone())).collect()
    };
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    for (i, w) in p.doc.words.iter().enumerate() {
        let Some(to) = table.get(&w.lower) else { continue };
        if !p.editable(i) || !p.sentence_has_dialogue(i) || !near_dialogue(p, i) {
            continue;
        }
        if let Some(n) = p.next_tight(i) {
            if NOT_TO_PREPS.contains(&p.doc.words[n].lower.as_str()) {
                skipped.push(p.skip(R, w.span.0, w.span.1, "followed by a preposition"));
                continue;
            }
        }
        if !tag_shape(p.text, w.span.0, w.span.1) {
            skipped.push(p.skip(R, w.span.0, w.span.1, "not a dialogue tag (object or quoted term follows)"));
            continue;
        }
        edits.push(p.edit(R, w.span.0, w.span.1, match_case(&w.text, to)));
    }
    (edits, skipped)
}

/// Is the verb at `a..b` in the shape of a dialogue tag? Either after a quotation
/// (`"…," he declared.` / `"…," declared Tom.`) with nothing like an object after it, or
/// introducing one (`He declared, "…"`).
fn tag_shape(text: &str, a: usize, b: usize) -> bool {
    const QUOTES: [char; 4] = ['”', '"', '’', '\''];
    let mut before = text[..a].trim_end_matches(' ');
    if !before.ends_with(QUOTES) {
        // Skip one subject word (a pronoun or a name) between the quotation and the verb.
        let w = before.rsplit(' ').next().unwrap_or("");
        if !w.is_empty() && w.chars().all(char::is_alphabetic) {
            before = before[..before.len() - w.len()].trim_end_matches(' ');
        }
    }
    let quote_before = before.ends_with(QUOTES);
    let after = text[b..].trim_start_matches(' ');
    let leads_quote = (after.starts_with(',') || after.starts_with(':')) && after[1..].trim_start().starts_with(['“', '"', '‘', '\'']);
    if leads_quote {
        return true;
    }
    if !quote_before {
        return false;
    }
    // After a trailing tag: punctuation, the end, or a manner adverb then punctuation.
    if after.is_empty() || after.starts_with(['.', ',', ';', '!', '?', '—', '–', '…', '\n', '\r']) {
        return true;
    }
    let next: String = after.chars().take_while(|c| c.is_alphabetic()).collect();
    let rest = after[next.len()..].trim_start_matches(' ');
    // Inverted tag with a subject: `"…," declared Tom.`
    let subject_then_stop = next.chars().next().is_some_and(char::is_uppercase) || ["he", "she", "they", "i", "we", "you", "it"].contains(&next.to_lowercase().as_str());
    (next.ends_with("ly") || subject_then_stop) && (rest.is_empty() || rest.starts_with(['.', ',', ';', '!', '?', '—', '…']))
}

fn r_drop_adverb(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "tag.drop_adverb";
    let list: Vec<String> = if p.cfg.manner_adverbs.is_empty() {
        MANNER_ADVERBS.iter().map(|s| s.to_string()).collect()
    } else {
        p.cfg.manner_adverbs.iter().map(|s| s.to_lowercase()).collect()
    };
    let words = &p.doc.words;
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    for (i, w) in words.iter().enumerate() {
        if !list.contains(&w.lower) || !p.editable(i) || !p.sentence_has_dialogue(i) {
            continue;
        }
        let Some(pi) = p.prev_tight(i) else { continue };
        let pw = &words[pi];
        let speech = |x: usize| SPEECH_VERBS.contains(&words[x].lower.as_str()) && !words[x].dialogue;
        let after_verb = speech(pi)
            || ((pw.capitalised && p.names.contains(possessive_base(&pw.lower)) || PRONOUNS.contains(&pw.lower.as_str()))
                && p.prev_tight(pi).is_some_and(speech));
        if !after_verb {
            continue;
        }
        if let Some(n) = p.next_tight(i) {
            if ["enough", "as", "that", "than", "so", "too"].contains(&words[n].lower.as_str()) {
                skipped.push(p.skip(R, w.span.0, w.span.1, "adverb takes a complement"));
                continue;
            }
            // "softly and warmly": dropping one leaves "said and warmly".
            if ["and", "or", "but", "yet", "nor"].contains(&words[n].lower.as_str()) {
                skipped.push(p.skip(R, w.span.0, w.span.1, "coordinated adverbs"));
                continue;
            }
        }
        edits.push(p.edit(R, pw.span.1, w.span.1, ""));
    }
    (edits, skipped)
}

// ---------------------------------------------------------------------------------------------
// lex.intensifiers and punct.semicolon_to_stop (need the POS tagger)
// ---------------------------------------------------------------------------------------------

const INTENSIFIERS: &[&str] = &["very", "really", "rather", "somewhat"];
/// Words after which an intensifier carries the meaning ("not very", "never really").
const NEGATORS: &[&str] = &["not", "never", "no", "nor", "hardly", "barely", "scarcely", "nothing", "nobody", "none", "neither", "cannot", "without"];
/// Adverbs that are not a degree, so an intensifier before them is doing other work
/// ("really home", "really only", "rather never"): left alone.
const NON_GRADABLE: &[&str] = &[
    "never", "always", "only", "just", "even", "still", "already", "almost", "here", "there", "home", "back", "away", "now",
    "then", "again", "over", "out", "up", "down", "off", "also", "ever", "soon", "later", "yet", "together", "alone", "apart",
    "not", "once", "twice", "today", "tonight", "tomorrow", "yesterday", "everywhere", "nowhere", "somewhere", "anywhere",
];
/// Heads where dropping the intensifier changes the phrase ("very much", "very well", "rather more").
const FIXED_HEADS: &[&str] = &["much", "well", "more", "less", "most", "least", "many", "few", "little", "very", "so", "too", "enough"];
/// Determiners before an emphatic "very" ("the very man", "his very words", "the very best").
const EMPHATIC_DETS: &[&str] = &["the", "this", "that", "these", "those", "his", "her", "its", "their", "my", "your", "our"];

fn r_intensifiers(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "lex.intensifiers";
    let Some(tags) = &p.tags else { return (Vec::new(), Vec::new()) };
    let words = &p.doc.words;
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    for (i, w) in words.iter().enumerate() {
        if !INTENSIFIERS.contains(&w.lower.as_str()) || !p.editable(i) {
            continue;
        }
        let Some(n) = p.next_tight(i) else { continue };
        if !matches!(tags[n], crate::pos::ADJ | crate::pos::ADV) || !p.editable(n) {
            continue;
        }
        if FIXED_HEADS.contains(&words[n].lower.as_str()) || NON_GRADABLE.contains(&words[n].lower.as_str()) {
            skipped.push(p.skip(R, w.span.0, words[n].span.1, "fixed phrase or not a degree"));
            continue;
        }
        // A run of intensifiers ("very, very", "really very", "really rather") is left whole,
        // whatever punctuation separates them, so a second pass finds nothing new.
        let same_sentence = |j: usize| words.get(j).filter(|x| x.sentence == w.sentence);
        let near = |j: Option<&crate::text::Word>| j.is_some_and(|x| INTENSIFIERS.contains(&x.lower.as_str()));
        if near(i.checked_sub(1).and_then(same_sentence)) || near(same_sentence(i + 1)) {
            skipped.push(p.skip(R, w.span.0, words[n].span.1, "repeated intensifier"));
            continue;
        }
        // "rather … than": a comparison, not a degree.
        if w.lower == "rather" && words[n..].iter().take_while(|x| x.sentence == w.sentence).any(|x| x.lower == "than") {
            skipped.push(p.skip(R, w.span.0, words[n].span.1, "rather … than"));
            continue;
        }
        // The word before, looking through inline formatting ("not *very tired*").
        let prev = p.prev_loose(i).map(|x| words[x].lower.as_str());
        // "would rather", "I'd rather", "had rather": a preference. "or rather": a correction.
        // Also two words back: "would much rather", "would you rather", "I'd far rather".
        let prev2 = p.prev_loose(i).and_then(|x| p.prev_loose(x)).map(|x| words[x].lower.as_str());
        let wants = |x: &str| x == "would" || x == "had" || x.ends_with("'d") || x.ends_with("’d");
        if w.lower == "rather" && (prev.is_some_and(|x| wants(x) || x == "or") || prev2.is_some_and(wants)) {
            skipped.push(p.skip(R, w.span.0, words[n].span.1, "preference (would rather)"));
            continue;
        }
        if prev.is_some_and(|x| NEGATORS.contains(&x) || x.ends_with("n't") || x.ends_with("n’t")) {
            skipped.push(p.skip(R, w.span.0, words[n].span.1, "after a negation"));
            continue;
        }
        if w.lower == "very" && (tags[i] == crate::pos::ADJ || prev.is_some_and(|x| EMPHATIC_DETS.contains(&x))) {
            skipped.push(p.skip(R, w.span.0, words[n].span.1, "emphatic very"));
            continue;
        }
        if w.sentence_initial && w.text.starts_with(|c: char| c.is_uppercase()) {
            // "Very slowly, she …" → "Slowly, she …" (a lowercase "very" after a bracket or
            // colon is simply removed).
            let next = &p.text[words[n].span.0..words[n].span.1];
            let mut cs = next.chars();
            let first = cs.next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
            edits.push(p.edit(R, w.span.0, words[n].span.1, format!("{first}{}", cs.as_str())));
        } else {
            edits.push(p.edit(R, w.span.0, words[n].span.0, ""));
        }
    }
    (edits, skipped)
}

/// Past participles that are never a past tense: "a letter written in haste" has no finite verb.
const PARTICIPLES: &[&str] = &[
    "written", "taken", "given", "broken", "spoken", "chosen", "forgotten", "fallen", "hidden", "eaten", "driven", "ridden",
    "risen", "stolen", "frozen", "woken", "beaten", "bitten", "shaken", "sworn", "torn", "worn", "born", "borne", "drawn",
    "grown", "known", "shown", "thrown", "flown", "blown", "seen", "done", "gone", "been", "begun", "sung", "rung", "swum",
    "drunk", "sunk", "forbidden", "mistaken", "undertaken", "overtaken", "proven", "sewn", "sown", "slain", "spun",
];

/// Words that open a clause which cannot stand alone as a sentence.
const SUBORDINATE_OPENERS: &[&str] = &[
    "which", "who", "whom", "whose", "that", "where", "when", "while", "whilst", "although", "though", "because", "if",
    "unless", "whereas", "since", "as", "until", "till", "before", "after", "once", "whether", "so",
];

/// Does a clause (word indices) have a finite main verb with a subject before it? A verb after
/// a relative or subordinating word ("the man who stayed") belongs to that inner clause, so the
/// search stops there.
fn finite_clause(p: &Pass, tags: &[u8], idx: &[usize]) -> bool {
    use crate::pos::{AUX, NOUN, NUM, PRON, PROPN, SCONJ, VERB};
    let words = &p.doc.words;
    let mut subject = false;
    for (k, &i) in idx.iter().enumerate() {
        let t = tags[i];
        let w = words[i].lower.as_str();
        // "who'd", "who's", "which'll" introduce a relative clause too.
        let base = w.split(['\'', '’']).next().unwrap_or(w);
        // Relative "where/when/why" are tagged ADV in UD, so they are named here.
        if matches!(base, "who" | "whom" | "whose" | "which" | "where" | "when" | "why" | "wherever" | "whenever" | "whoever" | "whichever" | "whatever")
            || t == SCONJ || (base == "that" && t == PRON && base.len() == w.len()) {
            return false;
        }
        if matches!(t, PRON | NOUN | PROPN | NUM) {
            subject = true;
            continue;
        }
        if !subject {
            continue;
        }
        let after_to = k > 0 && words[idx[k - 1]].lower == "to";
        if t == AUX && !after_to && !matches!(w, "be" | "been" | "being") {
            return true;
        }
        if t == VERB && !after_to && !w.ends_with("ing") && !PARTICIPLES.contains(&w) {
            return true;
        }
    }
    false
}

fn r_semicolon(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "punct.semicolon_to_stop";
    let Some(tags) = &p.tags else { return (Vec::new(), Vec::new()) };
    let words = &p.doc.words;
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    for s in &p.doc.sentences {
        let body = &p.text[s.span.0..s.span.1];
        let semis: Vec<usize> = body.match_indices(';').map(|(k, _)| s.span.0 + k).filter(|&k| !p.masked(k, k + 1)).collect();
        match semis.len() {
            0 => continue,
            1 => {}
            _ => {
                skipped.push(p.skip(R, s.span.0, s.span.1, "two or more semicolons (likely a list)"));
                continue;
            }
        }
        let k = semis[0];
        // Only statements: a question or exclamation keeps its single terminal mark.
        let end = body.trim_end_matches(|c: char| c.is_whitespace() || "\"'”’)]*_".contains(c));
        if !end.ends_with('.') || p.text[k + 1..s.span.1].contains(['?', '!']) {
            skipped.push(p.skip(R, k, k + 1, "not a statement"));
            continue;
        }
        let left: Vec<usize> = (s.words.0..s.words.1).filter(|&i| words[i].span.1 <= k).collect();
        let right: Vec<usize> = (s.words.0..s.words.1).filter(|&i| words[i].span.0 > k).collect();
        let (Some(&l0), Some(&r0)) = (left.first(), right.first()) else { continue };
        if left.iter().chain(&right).any(|&i| !p.editable(i)) {
            continue;
        }
        let gap = &p.text[k + 1..words[r0].span.0];
        if gap.is_empty() || !gap.chars().all(|c| c == ' ') {
            skipped.push(p.skip(R, k, words[r0].span.1, "unusual spacing or punctuation after the semicolon"));
            continue;
        }
        let before = &p.text[s.span.0..k];
        if before.matches('(').count() > before.matches(')').count() {
            skipped.push(p.skip(R, k, k + 1, "inside brackets"));
            continue;
        }
        if before.contains(':') {
            skipped.push(p.skip(R, k, k + 1, "after a colon (likely a list)"));
            continue;
        }
        let opener = |i: usize| SUBORDINATE_OPENERS.contains(&words[i].lower.as_str()) || tags[i] == crate::pos::SCONJ;
        if matches!(words[r0].lower.as_str(), "and" | "or" | "nor") {
            skipped.push(p.skip(R, k, words[r0].span.1, "coordinated list item"));
            continue;
        }
        if opener(l0) || opener(r0) {
            skipped.push(p.skip(R, k, words[r0].span.1, "a clause is subordinate"));
            continue;
        }
        if !finite_clause(p, tags, &left) || !finite_clause(p, tags, &right) {
            skipped.push(p.skip(R, k, words[r0].span.1, "no finite main verb on one side"));
            continue;
        }
        let c0 = p.text[words[r0].span.0..].chars().next().unwrap_or(' ');
        let cap: String = c0.to_uppercase().collect();
        if cap == c0.to_string() {
            // Already a capital (or a number, or a protected name): only the mark changes.
            edits.push(p.edit(R, k, k + 1, "."));
        } else {
            edits.push(p.edit(R, k, words[r0].span.0 + c0.len_utf8(), format!(".{gap}{cap}")));
        }
    }
    (edits, skipped)
}

// ---------------------------------------------------------------------------------------------
// lex.contractions
// ---------------------------------------------------------------------------------------------

fn r_contractions(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "lex.contractions";
    let words = &p.doc.words;
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    match p.cfg.contractions {
        ContractionMode::Expand => {
            for (i, w) in words.iter().enumerate() {
                if !p.editable(i) || w.all_caps {
                    continue;
                }
                if let Some((_, full)) = CONTRACTIONS.iter().find(|(c, _)| *c == w.lower) {
                    edits.push(p.edit(R, w.span.0, w.span.1, fix_pronoun_i(&match_case(&w.text, full))));
                } else if w.lower.ends_with("'s") || w.lower.ends_with("'d") {
                    // 's (is/has/possessive) and 'd (had/would) are ambiguous: never touched.
                }
            }
        }
        ContractionMode::Contract => {
            let apos = if p.text.matches('’').count() > p.text.matches('\'').count() { '’' } else { '\'' };
            let mut i = 0;
            while i < words.len() {
                let w = &words[i];
                if !p.editable(i) || w.all_caps {
                    i += 1;
                    continue;
                }
                // "cannot" is one word.
                let (end_idx, full) = if w.lower == "cannot" {
                    (i, "cannot".to_string())
                } else if let Some(n) = p.next_tight(i).filter(|&n| p.text[w.span.1..words[n].span.0] == *" ") {
                    (n, format!("{} {}", w.lower, words[n].lower))
                } else {
                    i += 1;
                    continue;
                };
                let Some((short, _)) = CONTRACTIONS.iter().find(|(_, f)| *f == full) else {
                    i += 1;
                    continue;
                };
                // "have" contracts only as an auxiliary: "I have gone" → "I've gone", but not
                // "I have to go", "They have three cats" or "Did you have fun?".
                if full.ends_with(" have") {
                    let aux = p.next_tight(end_idx).is_some_and(|n| participle(&words[n].lower));
                    let question = i > 0 && p.prev_tight(i).is_some_and(|q| ["do", "did", "does"].contains(&words[q].lower.as_str()));
                    if !aux || question {
                        skipped.push(p.skip(R, w.span.0, words[end_idx].span.1, "main-verb have"));
                        i += 1;
                        continue;
                    }
                }
                if !p.editable(end_idx) {
                    i += 1;
                    continue;
                }
                // "I will not": prefer the negative contraction (won't) over I'll not.
                if end_idx > i {
                    if let Some(n2) = p.next_tight(end_idx) {
                        let neg = format!("{} {}", words[end_idx].lower, words[n2].lower);
                        if words[n2].lower == "not" && CONTRACTIONS.iter().any(|(_, f)| *f == neg) {
                            i += 1;
                            continue;
                        }
                    }
                }
                let end = words[end_idx].span.1;
                // Stressed position: "Yes, I am." / "I will not!" must not contract.
                let next = p.text[end..].trim_start_matches([' ', '*', '_']).chars().next();
                if next.is_none_or(|c| ".,;:!?—…\"”’'\n\r".contains(c)) {
                    skipped.push(p.skip(R, w.span.0, end, "stressed position"));
                    i = end_idx + 1;
                    continue;
                }
                let a = w.span.0;
                let new = fix_pronoun_i(&match_case(&p.text[a..end], short)).replace('\'', &apos.to_string());
                edits.push(p.edit(R, a, end, new));
                i = end_idx + 1;
            }
        }
    }
    (edits, skipped)
}

/// A likely past participle (for auxiliary "have").
fn participle(w: &str) -> bool {
    const IRREGULAR: &[&str] = &[
        "been", "got", "gotten", "gone", "done", "made", "seen", "had", "said", "taken", "come", "become", "heard", "known", "left", "lost", "found", "felt", "kept",
        "thought", "told", "brought", "bought", "caught", "sent", "spent", "won", "run", "given", "written", "spoken", "broken", "chosen", "forgotten", "eaten", "fallen",
        "driven", "ridden", "risen", "shown", "grown", "drawn", "thrown", "flown", "worn", "torn", "sworn", "hidden", "begun", "sung", "swum", "drunk", "met", "held", "led",
        "read", "put", "let", "set", "cut", "hit", "hurt", "shut", "stood", "understood", "slept", "wept", "built", "meant", "dreamt", "learnt", "burnt", "always", "never",
        "just", "already", "ever", "not", "only", "all", "both", "each",
    ];
    (w.len() > 3 && w.ends_with("ed")) || IRREGULAR.contains(&w)
}

// ---------------------------------------------------------------------------------------------
// punct.parens_to_dashes
// ---------------------------------------------------------------------------------------------

fn r_parens(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "punct.parens_to_dashes";
    let text = p.text;
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    let spaced = match p.cfg.dash_spacing {
        DashSpacing::Spaced => true,
        DashSpacing::Closed => false,
        DashSpacing::Keep => text.matches(" — ").count() * 2 > text.matches('—').count() && text.contains(" — "),
    };
    for (si, s) in p.doc.sentences.iter().enumerate() {
        let (sa, sb) = s.span;
        let st = &text[sa..sb];
        let Some(rel) = st.find('(') else { continue };
        let open = sa + rel;
        let Some(rel_close) = text[open + 1..sb].find(')') else {
            skipped.push(p.skip(R, open, open + 1, "unclosed bracket"));
            continue;
        };
        let close = open + 1 + rel_close;
        let inner = &text[open + 1..close];
        if inner.contains('(') || text[close + 1..sb].contains('(') {
            skipped.push(p.skip(R, open, close + 1, "nested or several brackets"));
            continue;
        }
        if st.contains('—') || st.contains('–') || st.contains("--") || st.contains(" - ") {
            skipped.push(p.skip(R, open, close + 1, "sentence already has a dash"));
            continue;
        }
        if inner.contains(['.', '?', '!']) {
            skipped.push(p.skip(R, open, close + 1, "bracketed sentence"));
            continue;
        }
        let first = inner.split_whitespace().next().unwrap_or("").trim_end_matches('.').to_lowercase();
        if inner.trim().is_empty() || inner.starts_with(|c: char| c.is_ascii_digit()) || LABEL_WORDS.contains(&first.as_str()) {
            skipped.push(p.skip(R, open, close + 1, "label"));
            continue;
        }
        // Mid-sentence only: a word before, and a word (not punctuation) after.
        // Byte checks only: `open - 1` is a char boundary when that byte is an ASCII space.
        let before_ok = open > sa && text.as_bytes()[open - 1] == b' ' && text[sa..open - 1].chars().any(char::is_alphanumeric);
        let after = &text[close + 1..];
        let after_ok = after.starts_with(' ') && after[1..].starts_with(|c: char| c.is_alphanumeric());
        if !before_ok || !after_ok {
            skipped.push(p.skip(R, open, close + 1, "not mid-sentence"));
            continue;
        }
        let words_inside = p.doc.words[s.words.0..s.words.1].iter().filter(|w| w.span.0 > open && w.span.1 <= close);
        if !p.dialogue_ok && words_inside.clone().any(|w| w.dialogue) {
            continue;
        }
        let _ = si;
        let new = if spaced { format!(" — {inner} — ") } else { format!("—{inner}—") };
        edits.push(p.edit(R, open - 1, close + 2, new));
    }
    (edits, skipped)
}

// ---------------------------------------------------------------------------------------------
// para.split_speaker and para.split_long
// ---------------------------------------------------------------------------------------------

fn structural_para(text: &str, span: (usize, usize)) -> bool {
    let t = text[span.0..span.1].trim_start();
    t.starts_with('>')
        || t.starts_with("- ")
        || t.starts_with("* ")
        || t.starts_with("+ ")
        || t.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// Primary quotes balanced (not inside a quotation) at byte position `pos` of paragraph `pi`.
fn outside_quotes(p: &Pass, pi: usize, pos: usize) -> bool {
    let double = p.doc.paragraphs[pi].style != QuoteStyle::Single;
    let mut depth = 0i32;
    for q in p.doc.quotes.iter().filter(|q| q.para == pi && q.double == double && q.span.0 < pos) {
        match q.role {
            QuoteRole::Open => depth += 1,
            QuoteRole::Close => depth -= 1,
            _ => {}
        }
    }
    depth == 0
}

/// Replace the whitespace between sentence b-1 and sentence b with a paragraph break.
fn break_before(p: &Pass, rule: &'static str, b: usize) -> Option<Edit> {
    let e = p.doc.sentences[b - 1].span.1;
    let s = p.doc.sentences[b].span.0;
    if !p.gap_is_space(e, s) {
        return None;
    }
    Some(p.edit(rule, e, s, format!("{}{}", p.nl, p.nl)))
}

fn r_split_speaker(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "para.split_speaker";
    let doc = &p.doc;
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    #[derive(PartialEq)]
    enum Prev {
        None,
        Beat(String, usize),
        PureDialogue,
        Other,
    }
    for (pi, para) in doc.paragraphs.iter().enumerate() {
        let (s0, s1) = para.sentences;
        if s1 - s0 < 2 || para.dialogue_words == 0 || structural_para(p.text, para.span) {
            continue;
        }
        let mut cur: Option<String> = None;
        let mut seen = false;
        let mut prev = Prev::None;
        let mut splits: Vec<usize> = Vec::new();
        let mut abort = false;
        for j in s0..s1 {
            let s = &doc.sentences[j];
            let narr: Vec<usize> = (s.words.0..s.words.1).filter(|&k| !doc.words[k].dialogue).collect();
            let speechy = |k: usize| SPEECH_VERBS.contains(&doc.words[k].lower.as_str());
            // A name speaks or acts only as the subject: first in the narration, or right next to a
            // speech verb ("Tom said", "said Tom"). "grabbed Tom's arm" is not Tom's line.
            let name = narr.iter().enumerate().find_map(|(x, &k)| {
                let w = &doc.words[k];
                let base = possessive_base(&w.lower);
                let subject = x == 0 || (x > 0 && speechy(narr[x - 1])) || narr.get(x + 1).is_some_and(|&q| speechy(q));
                (subject && w.capitalised && w.lower == base && p.names.contains(base) && !PRONOUNS.contains(&base)).then(|| base.to_string())
            });
            let pronoun = narr.iter().take(3).any(|&k| PRONOUNS.contains(&doc.words[k].lower.as_str()));
            // Speech, not an inline quoted term: the sentence opens with the quotation or has a
            // speech verb.
            // Speech, not an inline quoted term: the sentence opens with the quotation, or a
            // quotation follows a comma or colon (`Mara said, "Go."`), not a word (`a "fool."`).
            let introduced = (s.words.0 + 1..s.words.1).any(|k| {
                doc.words[k].dialogue && !doc.words[k - 1].dialogue && p.text[doc.words[k - 1].span.1..doc.words[k].span.0].contains([',', ':'])
            });
            let speech = s.dialogue_words > 0 && (doc.words[s.words.0].dialogue || introduced);
            if !speech {
                match name {
                    Some(n) => {
                        if prev == Prev::PureDialogue && cur.as_ref().is_some_and(|c| *c != n) {
                            abort = true; // whose was the bare line before this beat?
                            break;
                        }
                        prev = Prev::Beat(n, j);
                    }
                    None => prev = Prev::Other,
                }
                continue;
            }
            let eff = match (&name, narr.is_empty()) {
                (Some(n), _) => Some(n.clone()),
                (None, true) => match &prev {
                    Prev::Beat(n, bj) if *bj + 1 == j => Some(n.clone()),
                    _ => cur.clone(),
                },
                (None, false) if pronoun => None,
                (None, false) => cur.clone(),
            };
            if eff.is_none() && seen {
                abort = true;
                break;
            }
            if seen && eff.is_some() && cur.is_some() && eff != cur {
                let b = match &prev {
                    Prev::Beat(n, bj) if Some(n) == eff.as_ref() && *bj + 1 == j => *bj,
                    _ => j,
                };
                if b > s0 {
                    splits.push(b);
                }
            }
            cur = eff;
            seen = true;
            prev = if narr.is_empty() { Prev::PureDialogue } else { Prev::Other };
        }
        if abort {
            skipped.push(p.skip(R, para.span.0, para.span.0, "ambiguous speaker"));
            continue;
        }
        for b in splits {
            let pos = doc.sentences[b].span.0;
            if !outside_quotes(p, pi, pos) {
                skipped.push(p.skip(R, pos, pos, "inside a quotation"));
                continue;
            }
            match break_before(p, R, b) {
                Some(e) => edits.push(e),
                None => skipped.push(p.skip(R, pos, pos, "no space between sentences")),
            }
        }
    }
    (edits, skipped)
}

fn r_split_long(p: &Pass) -> (Vec<Edit>, Vec<Skip>) {
    const R: &str = "para.split_long";
    let doc = &p.doc;
    let max = p.cfg.split_long_words;
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    for para in &doc.paragraphs {
        let n = para.words.1 - para.words.0;
        if n <= max || para.dialogue_words > 0 || structural_para(p.text, para.span) {
            continue;
        }
        // Recursively split [s0, s1) at the sentence boundary nearest the middle (by words).
        let mut stack = vec![para.sentences];
        while let Some((s0, s1)) = stack.pop() {
            let words = doc.sentences[s1 - 1].words.1 - doc.sentences[s0].words.0;
            if words <= max {
                continue;
            }
            if s1 - s0 < 2 {
                skipped.push(p.skip(R, doc.sentences[s0].span.0, doc.sentences[s0].span.0, "single long sentence"));
                continue;
            }
            let start = doc.sentences[s0].words.0;
            let best = (s0 + 1..s1)
                .min_by_key(|&b| ((doc.sentences[b].words.0 - start) as i64 * 2 - words as i64).abs())
                .unwrap();
            match break_before(p, R, best) {
                Some(e) => edits.push(e),
                None => skipped.push(p.skip(R, doc.sentences[best].span.0, doc.sentences[best].span.0, "no space between sentences")),
            }
            stack.push((s0, best));
            stack.push((best, s1));
        }
    }
    (edits, skipped)
}

#[cfg(test)]
mod tests;
