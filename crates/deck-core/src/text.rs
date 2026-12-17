//! Preprocessing (spec §3): markup removal with an offset map back to the original bytes,
//! tokenisation, quote resolution (narration/dialogue streams) and fiction-aware sentence segmentation.
//!
//! The original text is never changed. Every word, sentence and paragraph carries a half-open
//! UTF-8 byte span into the original document.

use serde::{Deserialize, Serialize};

pub type Span = (usize, usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum QuoteStyle {
    Double,
    Single,
    #[default]
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stream {
    All,
    Narration,
    Dialogue,
}

impl Stream {
    pub fn as_str(&self) -> &'static str {
        match self {
            Stream::All => "all",
            Stream::Narration => "narration",
            Stream::Dialogue => "dialogue",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Word {
    /// Text as written (markup removed, curly apostrophes kept).
    pub text: String,
    /// Lowercase, with ’ normalised to '.
    pub lower: String,
    pub span: Span,
    pub para: usize,
    pub sentence: usize,
    pub scene: usize,
    pub dialogue: bool,
    /// First word of a sentence, or first word after an opening quote, a colon or an opening bracket.
    pub sentence_initial: bool,
    pub capitalised: bool,
    pub all_caps: bool,
    pub is_number: bool,
}

impl Word {
    pub fn in_stream(&self, s: Stream) -> bool {
        match s {
            Stream::All => true,
            Stream::Narration => !self.dialogue,
            Stream::Dialogue => self.dialogue,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pauses {
    pub comma: usize,
    pub semicolon: usize,
    pub colon: usize,
    pub dash: usize,
    pub paren: usize,
    pub ellipsis: usize,
}

impl Pauses {
    pub fn total(&self) -> usize {
        self.comma + self.semicolon + self.colon + self.dash + self.paren + self.ellipsis
    }
}

#[derive(Debug, Clone)]
pub struct Sentence {
    pub span: Span,
    pub para: usize,
    pub scene: usize,
    /// Half-open range of global word indices.
    pub words: (usize, usize),
    pub dialogue_words: usize,
    pub pauses: Pauses,
}

impl Sentence {
    pub fn len(&self) -> usize {
        self.words.1 - self.words.0
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// A sentence belongs to the dialogue stream when more than half its words are dialogue.
    pub fn stream(&self) -> Stream {
        if self.dialogue_words * 2 > self.len() {
            Stream::Dialogue
        } else {
            Stream::Narration
        }
    }
    pub fn in_stream(&self, s: Stream) -> bool {
        s == Stream::All || self.stream() == s
    }
}

#[derive(Debug, Clone)]
pub struct Paragraph {
    pub span: Span,
    pub scene: usize,
    /// Quote style this paragraph was resolved with (single-quote fallback in auto mode).
    pub style: QuoteStyle,
    pub words: (usize, usize),
    pub sentences: (usize, usize),
    pub dialogue_words: usize,
}

/// What a quote mark does, after quote resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum QuoteRole {
    Open,
    Close,
    /// A single mark that is really an apostrophe (dogs', runnin').
    Apostrophe,
    /// Not resolved: a nested quote or an unpaired mark.
    Unresolved,
}

/// A quote character in the original text (double or single, straight or curly).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuoteMark {
    pub span: Span,
    pub para: usize,
    pub double: bool,
    pub role: QuoteRole,
}

#[derive(Debug, Clone)]
pub struct Doc {
    pub len: usize,
    pub quote_style: QuoteStyle,
    /// Every quote mark token, in order.
    pub quotes: Vec<QuoteMark>,
    pub paragraphs: Vec<Paragraph>,
    pub sentences: Vec<Sentence>,
    pub words: Vec<Word>,
    pub scenes: usize,
    pub headings_skipped: usize,
}

// ---------------------------------------------------------------------------------------------
// Block parsing
// ---------------------------------------------------------------------------------------------

/// A paragraph as a list of (start, end) byte ranges of its source lines.
type RawPara = Vec<(usize, usize)>;

enum Block {
    Para(RawPara),
    SceneBreak,
}

pub(crate) fn is_scene_break(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() {
        return false;
    }
    if matches!(t, "#" | "◇" | "◆" | "⁂" | "§") {
        return true;
    }
    let chars: Vec<char> = t.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3
        && chars.iter().all(|&c| c == chars[0])
        && matches!(chars[0], '*' | '-' | '_' | '~' | '#' | '=' | '•' | '·')
}

pub(crate) fn is_heading(line: &str) -> bool {
    let t = line.trim_start();
    let hashes = t.chars().take_while(|&c| c == '#').count();
    (1..=6).contains(&hashes) && t[hashes..].starts_with(' ')
}

fn lines_with_offsets(src: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    // Skip a UTF-8 byte-order mark (Notepad's default) so the first line is classified correctly.
    let mut start = if src.starts_with('\u{feff}') { 3 } else { 0 };
    for (i, b) in src.bytes().enumerate().skip(start) {
        if b == b'\n' {
            let mut end = i;
            if end > start && src.as_bytes()[end - 1] == b'\r' {
                end -= 1;
            }
            out.push((start, end));
            start = i + 1;
        }
    }
    if start < src.len() {
        out.push((start, src.len()));
    }
    out
}

fn parse_blocks(src: &str, headings: &mut usize) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut cur: RawPara = Vec::new();
    let mut in_comment = false;
    let mut in_fence = false;
    let flush = |cur: &mut RawPara, blocks: &mut Vec<Block>| {
        if !cur.is_empty() {
            blocks.push(Block::Para(std::mem::take(cur)));
        }
    };
    for (s, e) in lines_with_offsets(src) {
        let line = &src[s..e];
        let t = line.trim();
        if in_comment {
            if t.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if in_fence {
            if t.starts_with("```") {
                in_fence = false;
            }
            continue;
        }
        if t.starts_with("```") {
            flush(&mut cur, &mut blocks);
            in_fence = true;
            continue;
        }
        if t.starts_with("<!--") {
            flush(&mut cur, &mut blocks);
            if !t.contains("-->") {
                in_comment = true;
            }
            continue;
        }
        if t.is_empty() {
            flush(&mut cur, &mut blocks);
            continue;
        }
        if is_heading(line) {
            flush(&mut cur, &mut blocks);
            *headings += 1;
            continue;
        }
        // Setext heading underline directly under a single line: the line was a heading.
        // `---` only counts when that line looks like a heading (short, no closing punctuation);
        // otherwise it is a scene break straight after the last line of a scene.
        let looks_like_heading = cur.len() == 1 && {
            let prev = src[cur[0].0..cur[0].1].trim();
            prev.chars().count() <= 60 && !prev.ends_with(['.', '!', '?', '"', '”', '’', '\'', '…', ',', ';', ':'])
        };
        let setext = t.len() >= 2
            && cur.len() == 1
            && (t.chars().all(|c| c == '=') || (t.chars().all(|c| c == '-') && looks_like_heading));
        if setext {
            cur.clear();
            *headings += 1;
            continue;
        }
        if is_scene_break(line) {
            flush(&mut cur, &mut blocks);
            blocks.push(Block::SceneBreak);
            continue;
        }
        cur.push((s, e));
    }
    flush(&mut cur, &mut blocks);
    blocks
}

/// One character of cleaned paragraph text with its location in the original.
#[derive(Debug, Clone, Copy)]
struct CChar {
    c: char,
    off: usize,
    len: usize,
}

/// Remove inline Markdown (emphasis, code ticks, links, inline HTML, escapes) and join lines.
fn clean_paragraph(src: &str, lines: &RawPara) -> Vec<CChar> {
    let mut out: Vec<CChar> = Vec::new();
    for (li, &(s, e)) in lines.iter().enumerate() {
        if li > 0 {
            out.push(CChar { c: ' ', off: s.saturating_sub(1), len: 0 });
        }
        let line = &src[s..e];
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let mut i = 0;
        // Blockquote markers.
        while i < chars.len() && (chars[i].1 == '>' || (chars[i].1 == ' ' && i > 0 && chars[i - 1].1 == '>')) {
            i += 1;
        }
        while i < chars.len() {
            let (bi, c) = chars[i];
            let prev = if i > 0 { Some(chars[i - 1].1) } else { None };
            let next = chars.get(i + 1).map(|x| x.1);
            match c {
                '\\' if next.is_some() => {
                    let (nbi, nc) = chars[i + 1];
                    out.push(CChar { c: nc, off: s + nbi, len: nc.len_utf8() });
                    i += 2;
                    continue;
                }
                '*' | '`' => {
                    i += 1;
                    continue;
                }
                '_' => {
                    let p_alnum = prev.is_some_and(|p| p.is_alphanumeric());
                    let n_alnum = next.is_some_and(|n| n.is_alphanumeric());
                    if !(p_alnum && n_alnum) {
                        i += 1;
                        continue;
                    }
                }
                '[' => {
                    i += 1;
                    continue;
                }
                ']' => {
                    if next == Some('(') {
                        // Skip the link target.
                        let mut j = i + 2;
                        while j < chars.len() && chars[j].1 != ')' {
                            j += 1;
                        }
                        i = j + 1;
                    } else {
                        i += 1;
                    }
                    continue;
                }
                '<' if next.is_some_and(|n| n.is_ascii_alphabetic() || n == '/' || n == '!') => {
                    if let Some(rel) = chars[i..].iter().position(|x| x.1 == '>') {
                        i += rel + 1;
                        continue;
                    }
                }
                _ => {}
            }
            out.push(CChar { c, off: s + bi, len: c.len_utf8() });
            i += 1;
        }
    }
    out
}

/// Cleans the gaps between words as the tokenizer saw them: inline Markdown removed as in a
/// paragraph, and every run of whitespace (line breaks included) reduced to one space. The lines
/// around a gap are cleaned whole (so a mid-line '>' is not a blockquote marker, and '_' sees its
/// neighbours), once per stretch of lines, and kept for the next gap.
pub(crate) struct GapCleaner<'a> {
    src: &'a str,
    /// The source's lines, as paragraphs were built from them (line breaks and '\r' left out).
    lines: Vec<(usize, usize)>,
    /// (first line, last line) and the cleaned characters of those lines.
    cache: std::collections::HashMap<(usize, usize), Vec<CChar>>,
}

impl<'a> GapCleaner<'a> {
    pub(crate) fn new(src: &'a str) -> Self {
        GapCleaner { src, lines: lines_with_offsets(src), cache: Default::default() }
    }

    /// The source between byte offsets s and e, cleaned.
    pub(crate) fn gap(&mut self, s: usize, e: usize) -> String {
        let (src, lines) = (self.src, &self.lines);
        // The first line whose end (its '\r' included) is at or after s, and the last starting at
        // or before e.
        let a = lines.partition_point(|l| l.1 + 1 < s);
        let b = lines.partition_point(|l| l.0 <= e).saturating_sub(1).max(a).min(lines.len().saturating_sub(1));
        let chars = self.cache.entry((a, b)).or_insert_with(|| {
            let para: RawPara = lines.get(a..=b).map(<[_]>::to_vec).unwrap_or_default();
            clean_paragraph(src, &para)
        });
        // Characters come in source order, so the gap is one slice of them.
        let from = chars.partition_point(|ch| ch.off < s);
        let to = chars.partition_point(|ch| ch.off < e);
        let mut out = String::new();
        for ch in &chars[from..to] {
            if ch.c.is_whitespace() {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            } else {
                out.push(ch.c);
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Tokenisation
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Q {
    Double,
    Single,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    Open,
    Close,
    Ambig,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum TK {
    Word,
    Term(char),
    Comma,
    Semicolon,
    Colon,
    Dash,
    ParenOpen,
    ParenClose,
    Quote(Q, Dir),
    Other,
}

#[derive(Debug, Clone)]
struct Tok {
    kind: TK,
    /// Range in the cleaned char vector.
    a: usize,
    b: usize,
    /// For quote marks: the previous character was a letter or digit (a "weak" closer).
    after_alnum: bool,
}

pub(crate) const ELISIONS: &[&str] = &[
    "cause", "cos", "coz", "em", "til", "tis", "twas", "bout", "cept", "fore", "n", "nuff", "round", "scuse",
];

fn is_apos(c: char) -> bool {
    c == '\'' || c == '’'
}

fn tokenize(cs: &[CChar]) -> Vec<Tok> {
    let n = cs.len();
    let ch = |i: usize| -> Option<char> { if i < n { Some(cs[i].c) } else { None } };
    let mut toks = Vec::new();
    let mut i = 0;
    while i < n {
        let c = cs[i].c;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let prev = if i > 0 { Some(cs[i - 1].c) } else { None };
        // Leading elision: 'cause, 'em, '90s
        if is_apos(c) && !prev.is_some_and(|p| p.is_alphanumeric()) && ch(i + 1).is_some_and(|x| x.is_alphanumeric()) {
            let mut j = i + 1;
            while j < n && cs[j].c.is_alphanumeric() {
                j += 1;
            }
            let word: String = cs[i + 1..j].iter().map(|x| x.c).collect::<String>().to_lowercase();
            let digits = word.chars().all(|x| x.is_ascii_digit()) && word.len() == 2;
            let ends_ok = j >= n || !cs[j].c.is_alphanumeric();
            if ends_ok && (ELISIONS.contains(&word.as_str()) || digits) {
                // Not an elision if a closing apostrophe follows the word directly ('n' is "and").
                if word != "n" || ch(j).is_some_and(is_apos) {
                    let end = if word == "n" { j + 1 } else { j };
                    toks.push(Tok { kind: TK::Word, a: i, b: end, after_alnum: false });
                    i = end;
                    continue;
                }
            }
        }
        if c.is_alphanumeric() {
            let a = i;
            let mut j = i + 1;
            loop {
                match ch(j) {
                    Some(x) if x.is_alphanumeric() => j += 1,
                    Some(x) if is_apos(x) && ch(j + 1).is_some_and(|y| y.is_alphabetic()) => j += 2,
                    Some('-') if ch(j + 1).is_some_and(|y| y.is_alphanumeric()) => j += 2,
                    Some('.') | Some(',')
                        if cs[j - 1].c.is_ascii_digit() && ch(j + 1).is_some_and(|y| y.is_ascii_digit()) =>
                    {
                        j += 2
                    }
                    _ => break,
                }
            }
            toks.push(Tok { kind: TK::Word, a, b: j, after_alnum: false });
            i = j;
            continue;
        }
        let after_alnum = prev.is_some_and(|p| p.is_alphanumeric());
        let next = ch(i + 1);
        let prev_space = prev.is_none_or(|p| p.is_whitespace() || "([{—–-\"“‘'".contains(p));
        let next_space = next.is_none_or(|x| x.is_whitespace() || ".,;:!?)—–-…\"”’'".contains(x));
        let dir = if prev_space && !next_space {
            Dir::Open
        } else if !prev_space && next_space {
            Dir::Close
        } else {
            Dir::Ambig
        };
        let (kind, len) = match c {
            '.' => {
                // ... or . . .
                let mut j = i;
                let mut dots = 0;
                while j < n && (cs[j].c == '.' || (cs[j].c == ' ' && ch(j + 1) == Some('.') && dots > 0)) {
                    if cs[j].c == '.' {
                        dots += 1;
                    }
                    j += 1;
                }
                if dots >= 3 {
                    (TK::Term('…'), j - i)
                } else {
                    (TK::Term('.'), 1)
                }
            }
            '…' => (TK::Term('…'), 1),
            '?' | '!' => {
                let mut j = i;
                while j < n && (cs[j].c == '?' || cs[j].c == '!') {
                    j += 1;
                }
                (TK::Term(c), j - i)
            }
            ',' => (TK::Comma, 1),
            ';' => (TK::Semicolon, 1),
            ':' => (TK::Colon, 1),
            '—' | '―' => {
                let mut j = i;
                while j < n && (cs[j].c == '—' || cs[j].c == '―') {
                    j += 1;
                }
                (TK::Dash, j - i)
            }
            '–' => {
                if prev.is_none_or(|p| p.is_whitespace()) || next.is_none_or(|x| x.is_whitespace()) || next == Some('"') || next == Some('”') {
                    (TK::Dash, 1)
                } else {
                    (TK::Other, 1)
                }
            }
            '-' => {
                let mut j = i;
                while j < n && cs[j].c == '-' {
                    j += 1;
                }
                if j - i >= 2 || prev.is_none_or(|p| p.is_whitespace()) && next.is_none_or(|x| x.is_whitespace()) {
                    (TK::Dash, j - i)
                } else if next.is_some_and(|x| "\"”’'".contains(x)) {
                    // Cut-off speech written with a hyphen: "I-"
                    (TK::Dash, 1)
                } else {
                    (TK::Other, 1)
                }
            }
            '(' => (TK::ParenOpen, 1),
            ')' => (TK::ParenClose, 1),
            '"' => {
                if prev.is_some_and(|p| p.is_ascii_digit()) {
                    (TK::Other, 1) // inch mark: 5'11"
                } else {
                    (TK::Quote(Q::Double, dir), 1)
                }
            }
            '“' => (TK::Quote(Q::Double, Dir::Open), 1),
            '”' => (TK::Quote(Q::Double, Dir::Close), 1),
            '‘' => (TK::Quote(Q::Single, Dir::Open), 1),
            '’' | '\'' => {
                if prev.is_some_and(|p| p.is_ascii_digit()) {
                    (TK::Other, 1) // foot mark
                } else if c == '’' && dir != Dir::Open {
                    (TK::Quote(Q::Single, Dir::Close), 1)
                } else {
                    (TK::Quote(Q::Single, dir), 1)
                }
            }
            _ => (TK::Other, 1),
        };
        toks.push(Tok { kind, a: i, b: i + len, after_alnum });
        i += len;
    }
    toks
}

// ---------------------------------------------------------------------------------------------
// Quote resolution
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    None,
    Open,
    Close,
    /// A single-quote mark that is really an apostrophe attached to the preceding word.
    Apostrophe,
}

/// Returns (dialogue flag per token, role per token).
fn resolve_quotes(cs: &[CChar], toks: &[Tok], style: QuoteStyle) -> (Vec<bool>, Vec<Role>) {
    let n = toks.len();
    let mut dlg = vec![false; n];
    let mut role = vec![Role::None; n];
    let primary = if style == QuoteStyle::Single { Q::Single } else { Q::Double };
    let mut inside = false;
    for i in 0..n {
        match toks[i].kind {
            TK::Quote(q, d) if q == primary => {
                if primary == Q::Double {
                    let open = match d {
                        Dir::Open => true,
                        Dir::Close => false,
                        Dir::Ambig => !inside,
                    };
                    role[i] = if open { Role::Open } else { Role::Close };
                    inside = open;
                } else if !inside {
                    if d == Dir::Open {
                        role[i] = Role::Open;
                        inside = true;
                    } else if toks[i].after_alnum {
                        role[i] = Role::Apostrophe;
                    }
                } else if d == Dir::Open {
                    // Unclosed quote followed by another opener: treat as a new opening.
                    role[i] = Role::Open;
                } else if !toks[i].after_alnum {
                    role[i] = Role::Close;
                    inside = false;
                } else {
                    // Weak closer (after a letter): an apostrophe if a strong closer follows
                    // before the next opener; otherwise the closing quote.
                    let mut strong_later = false;
                    for t in &toks[i + 1..] {
                        if let TK::Quote(Q::Single, d2) = t.kind {
                            if d2 == Dir::Open {
                                break;
                            }
                            if !t.after_alnum {
                                strong_later = true;
                                break;
                            }
                        }
                    }
                    if strong_later {
                        role[i] = Role::Apostrophe;
                    } else {
                        role[i] = Role::Close;
                        inside = false;
                    }
                }
            }
            TK::Quote(Q::Single, _) if primary == Q::Double && toks[i].after_alnum => {
                // In double-quote prose a single mark after a letter is an apostrophe (dogs', runnin'),
                // unless it is clearly closing a nested quotation that opened earlier in this paragraph.
                let nested_open = toks[..i]
                    .iter()
                    .rev()
                    .take_while(|t| !matches!(t.kind, TK::Quote(Q::Double, _)))
                    .any(|t| t.kind == TK::Quote(Q::Single, Dir::Open));
                if !nested_open {
                    role[i] = Role::Apostrophe;
                }
            }
            TK::Word => {
                // Single-quote speech that opens with an elision ('Cause I said so,' she said):
                // the tokenizer merged the opening quote into the word, so open the quote here
                // when a strong closing quote follows before any other opener.
                if primary == Q::Single && !inside && is_apos(cs[toks[i].a].c) {
                    let strong_close_later = toks[i + 1..]
                        .iter()
                        .take_while(|t| t.kind != TK::Quote(Q::Single, Dir::Open))
                        .any(|t| matches!(t.kind, TK::Quote(Q::Single, Dir::Close | Dir::Ambig)) && !t.after_alnum);
                    if strong_close_later {
                        inside = true;
                    }
                }
                dlg[i] = inside
            }
            _ => {}
        }
        if !matches!(toks[i].kind, TK::Word) {
            dlg[i] = inside || role[i] == Role::Close;
        }
    }
    (dlg, role)
}

fn detect_style(paras: &[Vec<Tok>]) -> QuoteStyle {
    let mut double_start = 0;
    let mut single_start = 0;
    let mut double_total = 0;
    for toks in paras {
        for t in toks {
            if matches!(t.kind, TK::Quote(Q::Double, _)) {
                double_total += 1;
            }
        }
        match toks.first().map(|t| t.kind) {
            Some(TK::Quote(Q::Double, Dir::Open | Dir::Ambig)) => double_start += 1,
            Some(TK::Quote(Q::Single, Dir::Open)) => single_start += 1,
            _ => {}
        }
    }
    if single_start > double_start || (double_total == 0 && single_start > 0) {
        QuoteStyle::Single
    } else {
        QuoteStyle::Double
    }
}

// ---------------------------------------------------------------------------------------------
// Sentence segmentation
// ---------------------------------------------------------------------------------------------

const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "st", "prof", "sr", "jr", "vs", "etc", "capt", "col", "gen", "lt", "sgt", "mt", "no",
    "rev", "hon", "gov", "sen", "rep", "cpl", "pvt", "maj", "cmdr", "adm", "insp", "det", "fig", "approx", "dept",
    "e.g", "i.e", "a.m", "p.m", "u.s", "u.k", "ft", "ave", "rd", "esq",
];

pub const SPEECH_VERBS: &[&str] = &[
    "said", "says", "asked", "asks", "replied", "whispered", "shouted", "muttered", "murmured", "called", "cried",
    "yelled", "answered", "snapped", "added", "continued", "began", "demanded", "breathed", "hissed", "growled",
    "sighed", "laughed", "admitted", "insisted", "repeated", "stammered", "offered", "agreed", "protested", "warned",
    "explained", "suggested", "told", "exclaimed", "retorted", "barked", "screamed", "mumbled", "interrupted",
    "conceded", "countered", "prompted", "pressed", "ventured", "echoed", "finished", "managed", "croaked", "rasped",
    "shrieked", "groaned", "grunted", "teased", "joked", "pleaded", "begged", "corrected", "noted", "observed",
    "announced", "declared", "remarked", "responded", "wondered", "thought", "sang", "roared", "bellowed", "gasped",
];

fn word_text(cs: &[CChar], t: &Tok) -> String {
    cs[t.a..t.b].iter().map(|x| x.c).collect()
}

fn starts_upper(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_uppercase() || c.is_ascii_digit())
}

/// Is the word at token index j (capitalised) the start of a speech tag: Name/pronoun + speech verb?
fn is_speech_tag(cs: &[CChar], toks: &[Tok], j: usize) -> bool {
    let mut words = toks[j..].iter().filter(|t| t.kind == TK::Word).take(3).map(|t| word_text(cs, t).to_lowercase());
    let _first = words.next();
    words.take(2).any(|w| SPEECH_VERBS.contains(&w.as_str()))
}

fn is_abbrev(cs: &[CChar], toks: &[Tok], i: usize) -> bool {
    if i == 0 || toks[i - 1].kind != TK::Word || toks[i - 1].b != toks[i].a {
        return false;
    }
    let w = word_text(cs, &toks[i - 1]);
    let lw = w.to_lowercase();
    if lw == "no" {
        // "No. 5" is an abbreviation; "No. Never." is a sentence.
        return toks.get(i + 1).is_some_and(|t| t.kind == TK::Word && cs[t.a].c.is_ascii_digit());
    }
    if ABBREVIATIONS.contains(&lw.as_str()) {
        return true;
    }
    // Initials: a single capital letter ("J. R. R. Tolkien").
    // ("I." ends a sentence: "It was I.")
    w != "I" && w.chars().count() == 1 && w.chars().all(|c| c.is_uppercase())
}

/// Returns sentence ranges as half-open token ranges.
fn segment(cs: &[CChar], toks: &[Tok], role: &[Role]) -> Vec<(usize, usize)> {
    let n = toks.len();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < n {
        let term = match toks[i].kind {
            TK::Term(c) => Some(c),
            // Interrupted speech: "I—" followed by the closing quote.
            TK::Dash if i + 1 < n && role[i + 1] == Role::Close => Some('—'),
            _ => None,
        };
        let Some(c) = term else {
            i += 1;
            continue;
        };
        let mut j = i + 1;
        let mut closed_quote = false;
        while j < n {
            match toks[j].kind {
                TK::ParenClose | TK::Term(_) => j += 1,
                _ if role[j] == Role::Close => {
                    closed_quote = true;
                    j += 1
                }
                _ => break,
            }
        }
        if j >= n {
            break;
        }
        let boundary = if c == '.' && is_abbrev(cs, toks, i) {
            false
        } else {
            match toks[j].kind {
                TK::Word => {
                    let w = word_text(cs, &toks[j]);
                    if !starts_upper(&w) {
                        false
                    } else if closed_quote && c != '.' && is_speech_tag(cs, toks, j) {
                        // "Really?" Mara asked.  (After a full stop a capitalised word starts an action beat.)
                        false
                    } else if c == '…' && !closed_quote {
                        let lw = w.to_lowercase();
                        !(lw == "i" || lw.starts_with("i'") || lw.starts_with("i’"))
                    } else {
                        true
                    }
                }
                TK::Dash => c != '—',
                _ => true,
            }
        };
        if boundary {
            out.push((start, j));
            start = j;
        }
        i = j;
    }
    if start < n {
        out.push((start, n));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Document assembly
// ---------------------------------------------------------------------------------------------

pub fn parse(src: &str, style: QuoteStyle) -> Doc {
    let mut headings = 0;
    let blocks = parse_blocks(src, &mut headings);

    // Clean and tokenise every paragraph first, so quote style can be detected chapter-wide.
    let mut paras: Vec<(Vec<CChar>, Vec<Tok>, usize)> = Vec::new(); // (chars, tokens, scene)
    let mut scene = 0usize;
    let mut scene_has_content = false;
    for b in &blocks {
        match b {
            Block::SceneBreak => {
                if scene_has_content {
                    scene += 1;
                    scene_has_content = false;
                }
            }
            Block::Para(lines) => {
                let cs = clean_paragraph(src, lines);
                let toks = tokenize(&cs);
                if toks.iter().any(|t| t.kind == TK::Word) {
                    paras.push((cs, toks, scene));
                    scene_has_content = true;
                }
            }
        }
    }
    let requested = style;
    let style = match style {
        QuoteStyle::Auto => detect_style(&paras.iter().map(|p| p.1.clone()).collect::<Vec<_>>()),
        s => s,
    };

    let mut doc = Doc {
        len: src.len(),
        quote_style: style,
        quotes: Vec::new(),
        paragraphs: Vec::new(),
        sentences: Vec::new(),
        words: Vec::new(),
        // From the last paragraph, so a trailing scene break does not add an empty scene.
        scenes: paras.last().map_or(0, |p| p.2 + 1),
        headings_skipped: headings,
    };

    for (pi, (cs, toks, scene)) in paras.iter().enumerate() {
        // In auto mode, a paragraph with no double quotes that opens with a single quote is
        // resolved as single-quote dialogue even in a mostly double-quote chapter.
        let para_style = if requested == QuoteStyle::Auto
            && style == QuoteStyle::Double
            && !toks.iter().any(|t| matches!(t.kind, TK::Quote(Q::Double, _)))
            && matches!(toks.first().map(|t| t.kind), Some(TK::Quote(Q::Single, Dir::Open)))
        {
            QuoteStyle::Single
        } else {
            style
        };
        let (dlg, role) = resolve_quotes(cs, toks, para_style);
        let sents = segment(cs, toks, &role);
        let span_of = |a: usize, b: usize| -> Span {
            let s = cs[a].off;
            let e = cs[b - 1].off + cs[b - 1].len;
            (s, e.max(s))
        };
        for (k, t) in toks.iter().enumerate() {
            if let TK::Quote(q, _) = t.kind {
                let role = match role[k] {
                    Role::Open => QuoteRole::Open,
                    Role::Close => QuoteRole::Close,
                    Role::Apostrophe => QuoteRole::Apostrophe,
                    Role::None => QuoteRole::Unresolved,
                };
                doc.quotes.push(QuoteMark { span: span_of(t.a, t.b), para: pi, double: q == Q::Double, role });
            }
        }
        let pw0 = doc.words.len();
        let ps0 = doc.sentences.len();
        let mut para_dialogue = 0;
        for &(ta, tb) in &sents {
            let sw0 = doc.words.len();
            let si = doc.sentences.len();
            let mut pauses = Pauses::default();
            let mut dwords = 0;
            let mut after_open = true;
            // The final terminal of the sentence is not a pause.
            let last_term = (ta..tb).rev().find(|&k| matches!(toks[k].kind, TK::Term(_)));
            for k in ta..tb {
                let t = &toks[k];
                match t.kind {
                    TK::Word => {
                        let mut text = word_text(cs, t);
                        let mut span = span_of(t.a, t.b);
                        // Attach an apostrophe-role mark that directly follows (dogs', runnin').
                        if k + 1 < tb && role[k + 1] == Role::Apostrophe && toks[k + 1].a == t.b {
                            text.push(cs[toks[k + 1].a].c);
                            span = span_of(t.a, toks[k + 1].b);
                        }
                        let lower = text.to_lowercase().replace('’', "'");
                        let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
                        let capitalised = letters.first().is_some_and(|c| c.is_uppercase());
                        let all_caps = letters.len() > 1 && letters.iter().all(|c| c.is_uppercase());
                        let is_number = text.chars().next().is_some_and(|c| c.is_ascii_digit());
                        if dlg[k] {
                            dwords += 1;
                        }
                        doc.words.push(Word {
                            text,
                            lower,
                            span,
                            para: pi,
                            sentence: si,
                            scene: *scene,
                            dialogue: dlg[k],
                            sentence_initial: after_open,
                            capitalised,
                            all_caps,
                            is_number,
                        });
                        after_open = false;
                    }
                    TK::Comma => pauses.comma += 1,
                    TK::Semicolon => pauses.semicolon += 1,
                    // A colon or opening bracket is followed by a word that may be capitalised
                    // for style ("One rule: Stay close."), so it is not taken as a name.
                    TK::Colon => {
                        pauses.colon += 1;
                        after_open = true;
                    }
                    TK::Dash => {
                        // An interruption dash that ends the speech ("I—") is the sentence's
                        // terminal, not a pause.
                        let terminal = k + 1 < toks.len()
                            && role[k + 1] == Role::Close
                            && !toks[k + 1..tb].iter().any(|t| t.kind == TK::Word);
                        if !terminal {
                            pauses.dash += 1;
                        }
                    }
                    TK::ParenOpen => {
                        pauses.paren += 1;
                        after_open = true;
                    }
                    TK::Term('…') if Some(k) != last_term => pauses.ellipsis += 1,
                    _ => {}
                }
                if role[k] == Role::Open {
                    after_open = true;
                }
            }
            let sw1 = doc.words.len();
            if sw1 == sw0 {
                continue; // punctuation-only fragment
            }
            para_dialogue += dwords;
            doc.sentences.push(Sentence {
                span: span_of(toks[ta].a, toks[tb - 1].b),
                para: pi,
                scene: *scene,
                words: (sw0, sw1),
                dialogue_words: dwords,
                pauses,
            });
        }
        let first = &toks[0];
        let last = &toks[toks.len() - 1];
        doc.paragraphs.push(Paragraph {
            span: span_of(first.a, last.b),
            scene: *scene,
            style: para_style,
            words: (pw0, doc.words.len()),
            sentences: (ps0, doc.sentences.len()),
            dialogue_words: para_dialogue,
        });
    }
    doc
}

impl Doc {
    /// The text of a sentence, for tests and reports.
    pub fn sentence_text<'a>(&self, src: &'a str, i: usize) -> &'a str {
        let (s, e) = self.sentences[i].span;
        &src[s..e]
    }
}

#[cfg(test)]
mod tests;
