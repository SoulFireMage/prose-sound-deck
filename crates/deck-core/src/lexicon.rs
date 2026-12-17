//! Resources (spec §4): pronunciation dictionary, project overrides, the stoplist, names,
//! and the optional concreteness lexicon. All loaded from text supplied by the caller (no file I/O).

use crate::g2p::{self, Suffix};
use crate::phon::{self, parse_pron, Phone};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Dict,
    Override,
    Reconstructed,
    Guessed,
    Missing,
}

#[derive(Debug, Clone)]
pub struct Pron {
    pub phones: Vec<Phone>,
    pub source: Source,
    /// The dictionary lists more than one pronunciation (read, wind, lead).
    pub ambiguous: bool,
}

pub fn short_hash(text: &str) -> String {
    let h = Sha256::digest(text.as_bytes());
    h.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

pub const STOPLIST_VERSION: &str = "stoplist-v1";

/// Closed-class words that are not "content words" (articles, pronouns, prepositions, conjunctions,
/// auxiliaries, determiners, common function adverbs, and their contractions).
pub const STOPWORDS: &[&str] = &[
    "a", "an", "the", "this", "that", "these", "those", "some", "any", "no", "every", "each", "either", "neither",
    "all", "both", "few", "many", "much", "more", "most", "less", "least", "other", "another", "such", "own", "same",
    "i", "me", "my", "mine", "myself", "we", "us", "our", "ours", "ourselves", "you", "your", "yours", "yourself",
    "yourselves", "he", "him", "his", "himself", "she", "her", "hers", "herself", "it", "its", "itself", "they",
    "them", "their", "theirs", "themselves", "who", "whom", "whose", "which", "what", "whatever", "whoever",
    "whichever", "one", "ones", "someone", "something", "anyone", "anything", "everyone", "everything", "nobody",
    "nothing", "somebody", "anybody", "everybody", "none", "of", "in", "on", "at", "by", "for", "with", "without",
    "about", "against", "between", "into", "through", "during", "before", "after", "above", "below", "to", "from",
    "up", "down", "out", "off", "over", "under", "again", "further", "then", "once", "here", "there", "when",
    "where", "why", "how", "upon", "onto", "within", "toward", "towards", "across", "along", "among", "around",
    "behind", "beside", "besides", "beyond", "despite", "except", "inside", "near", "outside", "past", "since",
    "than", "till", "until", "unto", "via", "per", "and", "but", "or", "nor", "so", "yet", "if", "because", "as",
    "while", "although", "though", "unless", "whether", "whereas", "is", "am", "are", "was", "were", "be", "been",
    "being", "have", "has", "had", "having", "do", "does", "did", "doing", "will", "would", "shall", "should",
    "can", "could", "may", "might", "must", "ought", "not", "only", "just", "very", "too", "also", "even", "still",
    "now", "ever", "never", "always", "quite", "rather", "really", "almost", "perhaps", "maybe", "yes", "oh", "ah",
    "well", "like", "don't", "doesn't", "didn't", "isn't", "aren't", "wasn't", "weren't", "won't", "wouldn't",
    "can't", "cannot", "couldn't", "shouldn't", "mustn't", "haven't", "hasn't", "hadn't", "i'm", "i've", "i'll",
    "i'd", "you're", "you've", "you'll", "you'd", "he's", "he'll", "he'd", "she's", "she'll", "she'd", "it's",
    "it'll", "it'd", "we're", "we've", "we'll", "we'd", "they're", "they've", "they'll", "they'd", "that's",
    "there's", "here's", "what's", "who's", "where's", "let's", "o'clock", "'em",
];

pub struct Lexicon {
    dict: HashMap<String, Vec<Phone>>,
    ambiguous: HashSet<String>,
    overrides: HashMap<String, Vec<Phone>>,
    pub legal_onsets: HashSet<Vec<u8>>,
    concreteness: Option<HashMap<String, f32>>,
    /// The part-of-speech tagger, when its model file is present.
    tagger: Option<crate::pos::Tagger>,
    stop: HashSet<&'static str>,
    /// Names from the project files (lowercase).
    pub project_names: HashSet<String>,
    pub hashes: AssetHashes,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AssetHashes {
    pub cmudict: String,
    pub concreteness: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pos: Option<String>,
    pub pronounce: Option<String>,
    pub names: Option<String>,
    pub stoplist: String,
}

impl Lexicon {
    /// Load CMUdict in either the classic (`WORD  P1 P2`) or the cmusphinx `.dict` format
    /// (`word p1 p2`, variants as `word(2)`, `#` comments). The first variant is used.
    pub fn from_cmudict(text: &str) -> Result<Self, String> {
        let mut dict: HashMap<String, Vec<Phone>> = HashMap::new();
        let mut ambiguous = HashSet::new();
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with(";;;") {
                continue;
            }
            let mut parts = line.splitn(2, char::is_whitespace);
            let head = parts.next().unwrap_or("").to_lowercase();
            let rest = parts.next().unwrap_or("").trim();
            let (word, variant) = match head.find('(') {
                Some(k) => (head[..k].to_string(), true),
                None => (head.clone(), false),
            };
            let Some(p) = parse_pron(rest) else { continue };
            if variant {
                ambiguous.insert(word);
            } else {
                dict.entry(word).or_insert(p);
            }
        }
        if dict.len() < 10 {
            return Err("pronunciation dictionary is empty or unreadable".into());
        }
        let legal_onsets = phon::legal_onsets(dict.values(), 3);
        Ok(Lexicon {
            dict,
            ambiguous,
            overrides: HashMap::new(),
            legal_onsets,
            concreteness: None,
            tagger: None,
            stop: STOPWORDS.iter().copied().collect(),
            project_names: HashSet::new(),
            hashes: AssetHashes { cmudict: short_hash(text), stoplist: STOPLIST_VERSION.into(), ..Default::default() },
        })
    }

    /// Project pronunciation overrides (`pronounce.toml`): `Word = "P H O N E S"`, either at the top
    /// level or under `[words]`. Keys starting with a capital letter are also treated as names.
    pub fn load_overrides(&mut self, toml_text: &str) -> Result<(), String> {
        let table: toml::Table = toml_text.parse().map_err(|e| format!("pronounce file: {e}"))?;
        let entries = match table.get("words") {
            Some(toml::Value::Table(t)) => t.clone(),
            _ => table,
        };
        for (k, v) in entries {
            let Some(s) = v.as_str() else { continue };
            let mut p = parse_pron(s).ok_or_else(|| format!("pronounce file: bad phonemes for '{k}': {s}"))?;
            if !p.iter().any(|x| x.is_vowel() && x.stress == 1) {
                g2p::assign_fallback_stress(&k.to_lowercase(), &mut p);
            }
            if k.chars().next().is_some_and(|c| c.is_uppercase()) {
                self.project_names.insert(k.to_lowercase());
            }
            self.overrides.insert(k.to_lowercase(), p);
        }
        self.hashes.pronounce = Some(short_hash(toml_text));
        Ok(())
    }

    /// A names list: one name per line, `#` comments allowed.
    pub fn load_names(&mut self, text: &str) {
        for line in text.lines() {
            let t = line.split('#').next().unwrap_or("").trim();
            if !t.is_empty() {
                for part in t.split_whitespace() {
                    self.project_names.insert(part.to_lowercase());
                }
            }
        }
        self.hashes.names = Some(short_hash(text));
    }

    /// Brysbaert et al. (2014) format (tab-separated with a `Conc.M` column), or a simple
    /// `word,score` / `word<TAB>score` file. Two-word entries are skipped.
    pub fn load_concreteness(&mut self, text: &str) -> Result<(), String> {
        let mut lines = text.lines();
        let header = lines.next().ok_or("concreteness file is empty")?;
        let delim = if header.contains('\t') { '\t' } else { ',' };
        let cols: Vec<String> = header.split(delim).map(|c| c.trim().to_lowercase()).collect();
        let (score_col, has_header) = match cols.iter().position(|c| c == "conc.m") {
            Some(i) => (i, true),
            None => (1, header.split(delim).nth(1).is_some_and(|v| v.trim().parse::<f32>().is_err())),
        };
        let bigram_col = cols.iter().position(|c| c == "bigram");
        let mut map = HashMap::new();
        let mut parse_line = |line: &str| {
            let f: Vec<&str> = line.split(delim).collect();
            if f.len() <= score_col {
                return;
            }
            if let Some(b) = bigram_col {
                if f.get(b).is_some_and(|v| v.trim() == "1") {
                    return;
                }
            }
            let w = f[0].trim().to_lowercase();
            if w.is_empty() || w.contains(' ') {
                return;
            }
            if let Ok(v) = f[score_col].trim().parse::<f32>() {
                map.insert(w, v);
            }
        };
        if !has_header {
            parse_line(header);
        }
        for line in lines {
            parse_line(line);
        }
        if map.len() < 10 {
            return Err("concreteness file has no usable rows".into());
        }
        self.concreteness = Some(map);
        self.hashes.concreteness = Some(short_hash(text));
        Ok(())
    }

    /// Load the POS model (`pos.bin`, built by deck-train).
    pub fn load_tagger(&mut self, bytes: &[u8]) -> Result<(), String> {
        let t = crate::pos::Tagger::from_bytes(bytes)?;
        let h = Sha256::digest(bytes);
        self.hashes.pos = Some(h.iter().take(8).map(|b| format!("{b:02x}")).collect());
        self.tagger = Some(t);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn set_tagger(&mut self, t: crate::pos::Tagger) {
        self.tagger = Some(t);
    }

    pub fn tagger(&self) -> Option<&crate::pos::Tagger> {
        self.tagger.as_ref()
    }

    pub fn has_concreteness(&self) -> bool {
        self.concreteness.is_some()
    }

    pub fn is_stopword(&self, lower: &str) -> bool {
        self.stop.contains(lower)
    }

    pub fn dict_len(&self) -> usize {
        self.dict.len()
    }

    fn lookup_direct(&self, w: &str) -> Option<(Vec<Phone>, Source)> {
        if let Some(p) = self.overrides.get(w) {
            return Some((p.clone(), Source::Override));
        }
        if let Some(p) = self.dict.get(w) {
            return Some((p.clone(), Source::Dict));
        }
        for v in g2p::uk_variants(w) {
            if let Some(p) = self.dict.get(&v) {
                return Some((p.clone(), Source::Dict));
            }
        }
        None
    }

    fn lookup_reconstructed(&self, w: &str) -> Option<Vec<Phone>> {
        for (stem, suffix, drop_le) in g2p::stem_candidates(w) {
            if let Some((p, _)) = self.lookup_direct(&stem) {
                return Some(g2p::attach(&p, suffix, drop_le));
            }
        }
        None
    }

    /// Direct lookup or stem recovery (no compounds), used for the parts of a compound.
    fn lookup_part(&self, w: &str) -> Option<Vec<Phone>> {
        self.lookup_direct(w).map(|(p, _)| p).or_else(|| self.lookup_reconstructed(w))
    }

    /// Closed compounds (streetlamp, strongbox): the longest dictionary first part whose
    /// remainder also resolves. Both parts must be at least 3 letters.
    fn lookup_compound(&self, w: &str) -> Option<Vec<Phone>> {
        if !w.is_ascii() || w.len() < 6 {
            return None;
        }
        for k in (3..=w.len() - 3).rev() {
            let (left, right) = w.split_at(k);
            if let Some((lp, _)) = self.lookup_direct(left) {
                if let Some(rp) = self.lookup_part(right) {
                    let mut p = lp;
                    p.extend(rp);
                    return Some(p);
                }
            }
        }
        None
    }

    /// A known prefix in front of a resolvable word (unfindable, misread).
    fn lookup_prefixed(&self, w: &str) -> Option<Vec<Phone>> {
        for (pre, sound) in g2p::PREFIX_SOUNDS {
            if let Some(rest) = w.strip_prefix(pre) {
                if rest.len() >= 3 {
                    if let Some(rp) = self.lookup_part(rest) {
                        let mut p = parse_pron(sound).unwrap_or_default();
                        p.extend(rp);
                        return Some(p);
                    }
                }
            }
        }
        None
    }

    fn pron_simple(&self, w: &str, split: bool) -> Pron {
        let ambiguous = self.ambiguous.contains(w);
        if let Some((phones, source)) = self.lookup_direct(w) {
            return Pron { phones, source, ambiguous };
        }
        let rebuilt = self.lookup_reconstructed(w).or_else(|| {
            if split {
                self.lookup_prefixed(w).or_else(|| self.lookup_compound(w))
            } else {
                None
            }
        });
        if let Some(phones) = rebuilt {
            return Pron { phones, source: Source::Reconstructed, ambiguous: false };
        }
        let phones = g2p::letter_to_sound(w);
        Pron { phones, source: Source::Guessed, ambiguous: false }
    }

    /// The full chain (spec §4): override / dictionary / UK variant → hyphen split →
    /// stem recovery with allomorphs → letter-to-sound with fallback stress.
    /// `lower` must be lowercase with ' as the apostrophe.
    pub fn pron(&self, lower: &str) -> Pron {
        self.pron_opts(lower, true)
    }

    /// As [`pron`](Self::pron); `split = false` turns off prefix and closed-compound splitting,
    /// which would otherwise build invented names from short dictionary entries (Kaelen → kae + len).
    pub fn pron_opts(&self, lower: &str, split: bool) -> Pron {
        if !lower.chars().any(|c| c.is_alphabetic()) || lower.chars().any(|c| c.is_ascii_digit()) {
            return Pron { phones: Vec::new(), source: Source::Missing, ambiguous: false };
        }
        if let Some((phones, source)) = self.lookup_direct(lower) {
            return Pron { phones, source, ambiguous: self.ambiguous.contains(lower) };
        }
        if lower.contains('-') {
            let mut phones = Vec::new();
            let mut worst = Source::Reconstructed;
            for part in lower.split('-').filter(|p| !p.is_empty()) {
                let p = self.pron_simple(part, split);
                if p.source == Source::Guessed {
                    worst = Source::Guessed;
                }
                phones.extend(p.phones);
            }
            return Pron { phones, source: worst, ambiguous: false };
        }
        self.pron_simple(lower, split)
    }

    /// Concreteness rating: direct, UK variant, or a recovered stem. Possessive 's is ignored.
    pub fn concreteness(&self, lower: &str) -> Option<f32> {
        let map = self.concreteness.as_ref()?;
        let w = lower.strip_suffix("'s").unwrap_or(lower);
        if let Some(v) = map.get(w) {
            return Some(*v);
        }
        for v in g2p::uk_variants(w) {
            if let Some(x) = map.get(&v) {
                return Some(*x);
            }
        }
        for (stem, suffix, _) in g2p::stem_candidates(w) {
            if suffix == Suffix::Bare {
                continue;
            }
            if let Some(x) = map.get(&stem) {
                return Some(*x);
            }
            for v in g2p::uk_variants(&stem) {
                if let Some(x) = map.get(&v) {
                    return Some(*x);
                }
            }
        }
        None
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::phon::pron_to_string;

    /// A tiny dictionary for unit tests (cmusphinx format).
    pub const MINI_DICT: &str = "\
a AH0
a(2) EY1
the DH AH0
cat K AE1 T
cats K AE1 T S
dog D AO1 G
want W AA1 N T
glide G L AY1 D
stop S T AA1 P
happy HH AE1 P IY0
gentle JH EH1 N T AH0 L
color K AH1 L ER0
blood B L AH1 D
slick S L IH1 K
read R EH1 D
read(2) R IY1 D
dark D AA1 R K
deep D IY1 P
distant D IH1 S T AH0 N T
stone S T OW1 N
street S T R IY1 T
strong S T R AO1 NG
string S T R IH1 NG
tree T R IY1
true T R UW1
train T R EY1 N
spin S P IH1 N
spray S P R EY1
play P L EY1
blue B L UW1
black B L AE1 K
";

    pub fn mini() -> Lexicon {
        Lexicon::from_cmudict(MINI_DICT).unwrap()
    }

    #[test]
    fn chain_sources() {
        let lx = mini();
        assert_eq!(lx.pron("cat").source, Source::Dict);
        assert!(lx.pron("read").ambiguous);
        let p = lx.pron("wanted");
        assert_eq!(p.source, Source::Reconstructed);
        assert_eq!(pron_to_string(&p.phones), "W AA1 N T IH0 D");
        assert_eq!(pron_to_string(&lx.pron("gliding").phones), "G L AY1 D IH0 NG");
        assert_eq!(pron_to_string(&lx.pron("stopped").phones), "S T AA1 P T");
        assert_eq!(lx.pron("colour").source, Source::Dict);
        let b = lx.pron("blood-slicked");
        assert_eq!(b.source, Source::Reconstructed);
        assert_eq!(pron_to_string(&b.phones), "B L AH1 D S L IH1 K T");
        assert_eq!(lx.pron("kaelen").source, Source::Guessed);
        assert_eq!(lx.pron("1990").source, Source::Missing);
        assert_eq!(pron_to_string(&lx.pron("cat's").phones), "K AE1 T S");
        assert_eq!(pron_to_string(&lx.pron("cats'").phones), "K AE1 T S");
        // Closed compounds, prefixes and -able.
        assert_eq!(pron_to_string(&lx.pron("streetstone").phones), "S T R IY1 T S T OW1 N");
        assert_eq!(lx.pron("streetstone").source, Source::Reconstructed);
        assert_eq!(pron_to_string(&lx.pron("unhappy").phones), "AH0 N HH AE1 P IY0");
        assert_eq!(pron_to_string(&lx.pron("stoppable").phones), "S T AA1 P AH0 B AH0 L");
    }

    #[test]
    fn overrides_and_names() {
        let mut lx = mini();
        lx.load_overrides("[words]\nKaelen = \"K EY1 L AH0 N\"\nvorn = \"V AO R N\"\n").unwrap();
        let p = lx.pron("kaelen");
        assert_eq!(p.source, Source::Override);
        assert!(lx.project_names.contains("kaelen"));
        assert!(!lx.project_names.contains("vorn"));
        // Stress assigned to an override that had none.
        assert_eq!(pron_to_string(&lx.pron("vorn").phones), "V AO1 R N");
    }

    #[test]
    fn concreteness_lookup() {
        let mut lx = mini();
        lx.load_concreteness("Word\tBigram\tConc.M\tConc.SD\nstone\t0\t4.97\t0.1\ncolor\t0\t4.0\t1\ntruth\t0\t1.96\t1\nrun up\t1\t3\t1\nglide\t0\t3.5\t1\na\t0\t1.5\t1\nb\t0\t1\t1\nc\t0\t1\t1\nd\t0\t1\t1\ne\t0\t1\t1\nf\t0\t1\t1\n").unwrap();
        assert_eq!(lx.concreteness("stone"), Some(4.97));
        assert_eq!(lx.concreteness("stones"), Some(4.97));
        assert_eq!(lx.concreteness("colour"), Some(4.0));
        assert_eq!(lx.concreteness("gliding"), Some(3.5));
        assert_eq!(lx.concreteness("run up"), None);
        assert_eq!(lx.concreteness("zzz"), None);
    }
}
