//! The deterministic fallback chain for words not in the dictionary (spec §4):
//! UK→US spelling variants, orthographic stem recovery with suffix allomorphs, and
//! letter-to-sound rules with a fallback stress rule.

use crate::phon::{parse_pron, Phone};

/// UK→US spelling candidates, used for lookup only. Over-generation is harmless:
/// a candidate is used only if the dictionary contains it.
pub fn uk_variants(w: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if s != w && !out.contains(&s) {
            out.push(s);
        }
    };
    let rules: &[(&str, &str)] = &[
        ("our", "or"),
        ("ise", "ize"),
        ("isi", "izi"),
        ("isa", "iza"),
        ("yse", "yze"),
        ("ysi", "yzi"),
        ("tre", "ter"),
        ("ogue", "og"),
        ("ae", "e"),
        ("oe", "e"),
        ("ence", "ense"),
        ("grey", "gray"),
        ("plough", "plow"),
        ("sceptic", "skeptic"),
        ("mould", "mold"),
        ("smoulder", "smolder"),
        ("pyjama", "pajama"),
        ("tyre", "tire"),
        ("kerb", "curb"),
        ("aluminium", "aluminum"),
    ];
    let mut all = w.to_string();
    for (a, b) in rules {
        if w.contains(a) {
            push(w.replacen(a, b, 1));
            all = all.replacen(a, b, 1);
        }
    }
    // travelled → traveled, cancelling → canceling
    for suf in ["lled", "lling", "ller", "llers"] {
        if let Some(stem) = w.strip_suffix(suf) {
            push(format!("{stem}{}", &suf[1..]));
        }
    }
    push(all);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suffix {
    S,      // plural / 3rd person / possessive 's
    Ed,
    Ing,
    Ings,
    Ly,
    Er,
    Ers,
    Est,
    Ness,
    Less,
    Ful,
    Ment,
    Able,
    /// Plural possessive (dogs'): no extra sound.
    Bare,
}

/// Prefixes recovered in front of a dictionary word (unfindable, rekindle), with their sounds.
pub const PREFIX_SOUNDS: &[(&str, &str)] = &[
    ("un", "AH0 N"),
    ("re", "R IY0"),
    ("dis", "D IH0 S"),
    ("mis", "M IH0 S"),
    ("non", "N AA0 N"),
    ("pre", "P R IY0"),
];

const SUFFIXES: &[(&str, Suffix)] = &[
    ("able", Suffix::Able),
    ("ings", Suffix::Ings),
    ("ness", Suffix::Ness),
    ("less", Suffix::Less),
    ("ment", Suffix::Ment),
    ("ing", Suffix::Ing),
    ("ers", Suffix::Ers),
    ("est", Suffix::Est),
    ("ful", Suffix::Ful),
    ("'s", Suffix::S),
    ("s'", Suffix::Bare),
    ("ed", Suffix::Ed),
    ("es", Suffix::S),
    ("ly", Suffix::Ly),
    ("er", Suffix::Er),
    ("s", Suffix::S),
];

fn is_cons(c: char) -> bool {
    c.is_ascii_alphabetic() && !"aeiou".contains(c)
}

/// Candidate (stem, suffix, drop_le) triples for a word, in priority order.
/// `drop_le` marks the gentle→gently case, where the stem's final syllabic L is replaced.
pub fn stem_candidates(w: &str) -> Vec<(String, Suffix, bool)> {
    let mut out = Vec::new();
    for &(suf, kind) in SUFFIXES {
        let Some(stem) = w.strip_suffix(suf) else { continue };
        if stem.chars().count() < 2 {
            continue;
        }
        if kind == Suffix::Bare {
            out.push((format!("{stem}s"), Suffix::Bare, false));
            continue;
        }
        let mut cands: Vec<(String, bool)> = vec![(stem.to_string(), false)];
        let chars: Vec<char> = stem.chars().collect();
        let last = *chars.last().unwrap();
        if is_cons(last) {
            cands.push((format!("{stem}e"), false)); // glid → glide
        }
        if chars.len() >= 3 && chars[chars.len() - 1] == chars[chars.len() - 2] && is_cons(last) {
            cands.push((chars[..chars.len() - 1].iter().collect(), false)); // stopp → stop
        }
        if last == 'i' {
            cands.push((format!("{}y", &stem[..stem.len() - 1]), false)); // happi → happy
        }
        if kind == Suffix::Ly {
            cands.push((format!("{stem}le"), true)); // gent → gentle
        }
        for (c, le) in cands {
            out.push((c, kind, le));
        }
    }
    out
}

fn ph(s: &str) -> Vec<Phone> {
    parse_pron(s).unwrap_or_default()
}

/// Attach the suffix's phonemes to a stem pronunciation with allomorph rules. The stem's stress is kept.
pub fn attach(stem: &[Phone], suffix: Suffix, drop_le: bool) -> Vec<Phone> {
    let mut p = stem.to_vec();
    if drop_le && p.len() >= 2 && p[p.len() - 1].name() == "L" && p[p.len() - 2].is_vowel() {
        p.truncate(p.len() - 2);
    }
    let last = p.last().copied();
    let last_name = last.map(|x| x.name()).unwrap_or("");
    let add = match suffix {
        Suffix::S => {
            if matches!(last_name, "S" | "Z" | "SH" | "ZH" | "CH" | "JH") {
                ph("IH0 Z")
            } else if last.is_some_and(|x| x.is_voiceless()) {
                ph("S")
            } else {
                ph("Z")
            }
        }
        Suffix::Ed => {
            if matches!(last_name, "T" | "D") {
                ph("IH0 D")
            } else if last.is_some_and(|x| x.is_voiceless()) {
                ph("T")
            } else {
                ph("D")
            }
        }
        Suffix::Ing => ph("IH0 NG"),
        Suffix::Ings => ph("IH0 NG Z"),
        Suffix::Ly => ph("L IY0"),
        Suffix::Er => ph("ER0"),
        Suffix::Ers => ph("ER0 Z"),
        Suffix::Est => ph("AH0 S T"),
        Suffix::Ness => ph("N AH0 S"),
        Suffix::Less => ph("L AH0 S"),
        Suffix::Ful => ph("F AH0 L"),
        Suffix::Ment => ph("M AH0 N T"),
        Suffix::Able => ph("AH0 B AH0 L"),
        Suffix::Bare => Vec::new(),
    };
    p.extend(add);
    p
}

// ---------------------------------------------------------------------------------------------
// Letter-to-sound rules (a compact, deterministic rule set in the spirit of the NRL rules)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Cond {
    Any,
    Start,
    End,
    NotBeforeVowel,
}

const RULES: &[(&str, &str, Cond)] = &[
    ("tion", "SH AH N", Cond::Any),
    ("sion", "ZH AH N", Cond::Any),
    ("ture", "CH ER", Cond::Any),
    ("ough", "AO", Cond::Any),
    ("augh", "AO", Cond::Any),
    ("eigh", "EY", Cond::Any),
    ("igh", "AY", Cond::Any),
    ("tch", "CH", Cond::Any),
    ("dge", "JH", Cond::Any),
    ("sch", "S K", Cond::Any),
    ("chr", "K R", Cond::Any),
    ("eau", "OW", Cond::Any),
    ("kn", "N", Cond::Start),
    ("wr", "R", Cond::Start),
    ("gn", "N", Cond::Start),
    ("ps", "S", Cond::Start),
    ("gh", "", Cond::End),
    ("ch", "CH", Cond::Any),
    ("sh", "SH", Cond::Any),
    ("th", "TH", Cond::Any),
    ("ph", "F", Cond::Any),
    ("wh", "W", Cond::Any),
    ("ck", "K", Cond::Any),
    ("nk", "NG K", Cond::Any),
    ("ng", "NG", Cond::Any),
    ("qu", "K W", Cond::Any),
    ("gh", "G", Cond::Any),
    ("ae", "EY", Cond::Any),
    ("ai", "EY", Cond::Any),
    ("ay", "EY", Cond::Any),
    ("au", "AO", Cond::Any),
    ("aw", "AO", Cond::Any),
    ("ee", "IY", Cond::Any),
    ("ea", "IY", Cond::Any),
    ("ei", "EY", Cond::Any),
    ("ey", "IY", Cond::End),
    ("ey", "EY", Cond::Any),
    ("ie", "IY", Cond::Any),
    ("oa", "OW", Cond::Any),
    ("oe", "OW", Cond::End),
    ("oi", "OY", Cond::Any),
    ("oy", "OY", Cond::Any),
    ("oo", "UW", Cond::Any),
    ("ou", "AW", Cond::Any),
    ("ow", "OW", Cond::End),
    ("ow", "AW", Cond::Any),
    ("ue", "UW", Cond::Any),
    ("ui", "UW", Cond::Any),
    ("ew", "UW", Cond::Any),
    ("uy", "AY", Cond::Any),
    ("ar", "AA R", Cond::NotBeforeVowel),
    ("er", "ER", Cond::NotBeforeVowel),
    ("ir", "ER", Cond::NotBeforeVowel),
    ("ur", "ER", Cond::NotBeforeVowel),
    ("yr", "ER", Cond::NotBeforeVowel),
    ("or", "AO R", Cond::NotBeforeVowel),
];

const PREFIXES: &[&str] = &["re", "un", "de", "be", "a", "in", "dis", "pre", "con", "com", "ex", "mis", "pro"];

fn is_vowel_letter(c: char) -> bool {
    "aeiouy".contains(c)
}

/// Letter-to-sound conversion with the fallback stress rule:
/// primary stress on the first syllable that is not part of a known prefix.
pub fn letter_to_sound(word: &str) -> Vec<Phone> {
    let w: Vec<char> = word.chars().filter(|c| c.is_ascii_alphabetic()).map(|c| c.to_ascii_lowercase()).collect();
    let n = w.len();
    if n == 0 {
        return Vec::new();
    }
    let vowel_letters = w.iter().filter(|&&c| is_vowel_letter(c)).count();
    // Silent final e: consonant + e at the end of a word with another vowel.
    let silent_e = n > 2 && w[n - 1] == 'e' && is_cons(w[n - 2]) && vowel_letters > 1 && w[n - 2] != 'l';
    let eff_n = if silent_e { n - 1 } else { n };
    let mut out: Vec<Phone> = Vec::new();
    let mut i = 0;
    let mut prev_cons: Option<char> = None;
    while i < eff_n {
        let rest: String = w[i..eff_n].iter().collect();
        let mut matched = false;
        for &(g, phs, cond) in RULES {
            if !rest.starts_with(g) {
                continue;
            }
            let after = i + g.len();
            let ok = match cond {
                Cond::Any => true,
                Cond::Start => i == 0,
                Cond::End => after == eff_n,
                Cond::NotBeforeVowel => after >= eff_n || !is_vowel_letter(w[after]),
            };
            if ok {
                out.extend(ph(phs));
                i = after;
                matched = true;
                prev_cons = None;
                break;
            }
        }
        if matched {
            continue;
        }
        // Final consonant + "le" is a syllable of its own (brindle = B R IH N D AH L).
        if i + 2 == eff_n && w[i] == 'l' && w[i + 1] == 'e' && i > 0 && is_cons(w[i - 1]) {
            out.extend(ph("AH L"));
            break;
        }
        let c = w[i];
        let next = if i + 1 < eff_n { Some(w[i + 1]) } else { None };
        // Magic e: vowel + single consonant + silent e.
        let long = silent_e && i + 2 == eff_n && next.is_some_and(is_cons);
        let s = match c {
            'a' => if long { "EY" } else { "AE" },
            'e' => if long { "IY" } else if i + 1 == eff_n && n > 2 { "" } else { "EH" },
            'i' => if long { "AY" } else { "IH" },
            'o' => if long || i + 1 == eff_n { "OW" } else { "AA" },
            'u' => if long { "UW" } else { "AH" },
            'y' => {
                if i == 0 {
                    "Y"
                } else if i + 1 == eff_n {
                    "IY"
                } else {
                    "IH"
                }
            }
            'c' => if next.is_some_and(|x| "eiy".contains(x)) { "S" } else { "K" },
            'g' => if next.is_some_and(|x| "eiy".contains(x)) { "JH" } else { "G" },
            'x' => if i == 0 { "Z" } else { "K S" },
            'j' => "JH",
            'q' => "K",
            'h' => if next.is_some_and(is_vowel_letter) { "HH" } else { "" },
            'b' | 'd' | 'f' | 'k' | 'l' | 'm' | 'n' | 'p' | 'r' | 's' | 't' | 'v' | 'w' | 'z' => {
                if prev_cons == Some(c) {
                    "" // doubled consonant
                } else {
                    match c {
                        'b' => "B",
                        'd' => "D",
                        'f' => "F",
                        'k' => "K",
                        'l' => "L",
                        'm' => "M",
                        'n' => "N",
                        'p' => "P",
                        'r' => "R",
                        's' => "S",
                        't' => "T",
                        'v' => "V",
                        'w' => "W",
                        _ => "Z",
                    }
                }
            }
            _ => "",
        };
        out.extend(ph(s));
        prev_cons = if is_cons(c) { Some(c) } else { None };
        i += 1;
    }
    if !out.iter().any(|p| p.is_vowel()) {
        // Ensure at least one syllable (e.g. "hmm", "brr").
        out.push(Phone::parse("AH0").unwrap());
    }
    assign_fallback_stress(&w.iter().collect::<String>(), &mut out);
    out
}

/// Primary stress on the first vowel, or on the second when the word begins with a known prefix
/// that covers the first vowel.
pub fn assign_fallback_stress(word: &str, p: &mut [Phone]) {
    let vowels: Vec<usize> = p.iter().enumerate().filter(|(_, x)| x.is_vowel()).map(|(i, _)| i).collect();
    if vowels.is_empty() {
        return;
    }
    for &v in &vowels {
        p[v].stress = 0;
    }
    let prefixed = vowels.len() >= 2
        && PREFIXES.iter().any(|pre| word.starts_with(pre) && word.len() > pre.len() + 2);
    let target = if prefixed { vowels[1] } else { vowels[0] };
    p[target].stress = 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phon::{pron_to_string, syllables};

    #[test]
    fn uk_spellings() {
        assert!(uk_variants("colour").contains(&"color".to_string()));
        assert!(uk_variants("realised").contains(&"realized".to_string()));
        assert!(uk_variants("centre").contains(&"center".to_string()));
        assert!(uk_variants("travelled").contains(&"traveled".to_string()));
        assert!(uk_variants("defence").contains(&"defense".to_string()));
    }

    #[test]
    fn stem_recovery() {
        let c = stem_candidates("gliding");
        assert!(c.iter().any(|(s, k, _)| s == "glide" && *k == Suffix::Ing));
        let c = stem_candidates("stopped");
        assert!(c.iter().any(|(s, k, _)| s == "stop" && *k == Suffix::Ed));
        let c = stem_candidates("happily");
        assert!(c.iter().any(|(s, k, _)| s == "happy" && *k == Suffix::Ly));
        let c = stem_candidates("gently");
        assert!(c.iter().any(|(s, k, le)| s == "gentle" && *k == Suffix::Ly && *le));
    }

    #[test]
    fn allomorphs() {
        let want = ph("W AA1 N T");
        assert_eq!(pron_to_string(&attach(&want, Suffix::Ed, false)), "W AA1 N T IH0 D");
        let walk = ph("W AO1 K");
        assert_eq!(pron_to_string(&attach(&walk, Suffix::Ed, false)), "W AO1 K T");
        let hum = ph("HH AH1 M");
        assert_eq!(pron_to_string(&attach(&hum, Suffix::Ed, false)), "HH AH1 M D");
        let kiss = ph("K IH1 S");
        assert_eq!(pron_to_string(&attach(&kiss, Suffix::S, false)), "K IH1 S IH0 Z");
        let cat = ph("K AE1 T");
        assert_eq!(pron_to_string(&attach(&cat, Suffix::S, false)), "K AE1 T S");
        let dog = ph("D AO1 G");
        assert_eq!(pron_to_string(&attach(&dog, Suffix::S, false)), "D AO1 G Z");
        let gentle = ph("JH EH1 N T AH0 L");
        assert_eq!(pron_to_string(&attach(&gentle, Suffix::Ly, true)), "JH EH1 N T L IY0");
    }

    #[test]
    fn letter_to_sound_basics() {
        let k = letter_to_sound("kaelen");
        assert_eq!(syllables(&k), 2);
        assert_eq!(pron_to_string(&k), "K EY1 L EH0 N");
        let s = letter_to_sound("shade");
        assert_eq!(pron_to_string(&s), "SH EY1 D");
        assert_eq!(pron_to_string(&letter_to_sound("brindle")), "B R IH1 N D AH0 L");
        let r = letter_to_sound("rekindle");
        assert_eq!(syllables(&r), 3);
        // Prefix "re": stress moves to the second syllable.
        assert_eq!(r.iter().filter(|p| p.is_vowel() && p.stress == 1).count(), 1);
        let first_vowel = r.iter().find(|p| p.is_vowel()).unwrap();
        assert_eq!(first_vowel.stress, 0);
    }
}
