//! ARPAbet phonemes, classes, syllables, stress and stressed-syllable onsets.

use std::collections::HashSet;

pub const PHONES: [&str; 39] = [
    "AA", "AE", "AH", "AO", "AW", "AY", "B", "CH", "D", "DH", "EH", "ER", "EY", "F", "G", "HH", "IH", "IY", "JH", "K",
    "L", "M", "N", "NG", "OW", "OY", "P", "R", "S", "SH", "T", "TH", "UH", "UW", "V", "W", "Y", "Z", "ZH",
];

/// Stress value used for consonants.
pub const NO_STRESS: u8 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Phone {
    pub id: u8,
    /// 0, 1, 2 for vowels (none, primary, secondary); NO_STRESS for consonants.
    pub stress: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Vowel,
    Stop,
    Affricate,
    Fricative,
    Nasal,
    Liquid,
    Glide,
}

impl Phone {
    /// Parse "AH0", "K", "ER1". A vowel without a digit gets stress 0.
    pub fn parse(s: &str) -> Option<Phone> {
        let (base, digit) = match s.chars().last() {
            Some(c) if c.is_ascii_digit() => (&s[..s.len() - 1], Some(c as u8 - b'0')),
            _ => (s, None),
        };
        let base = base.to_ascii_uppercase();
        let id = PHONES.iter().position(|p| *p == base)? as u8;
        let mut p = Phone { id, stress: NO_STRESS };
        if p.is_vowel() {
            p.stress = digit.unwrap_or(0).min(2);
        }
        Some(p)
    }

    pub fn name(&self) -> &'static str {
        PHONES[self.id as usize]
    }

    pub fn class(&self) -> Class {
        match self.name() {
            "AA" | "AE" | "AH" | "AO" | "AW" | "AY" | "EH" | "ER" | "EY" | "IH" | "IY" | "OW" | "OY" | "UH" | "UW" => {
                Class::Vowel
            }
            "P" | "B" | "T" | "D" | "K" | "G" => Class::Stop,
            "CH" | "JH" => Class::Affricate,
            "F" | "V" | "TH" | "DH" | "S" | "Z" | "SH" | "ZH" | "HH" => Class::Fricative,
            "M" | "N" | "NG" => Class::Nasal,
            "L" | "R" => Class::Liquid,
            _ => Class::Glide, // W, Y
        }
    }

    pub fn is_vowel(&self) -> bool {
        self.class() == Class::Vowel
    }
    pub fn is_consonant(&self) -> bool {
        !self.is_vowel()
    }
    pub fn is_sonorant(&self) -> bool {
        matches!(self.class(), Class::Nasal | Class::Liquid | Class::Glide)
    }
    pub fn is_sibilant(&self) -> bool {
        matches!(self.name(), "S" | "Z" | "SH" | "ZH")
    }
    pub fn is_voiceless(&self) -> bool {
        matches!(self.name(), "P" | "T" | "K" | "F" | "TH" | "S" | "SH" | "CH" | "HH")
    }
}

pub fn parse_pron(s: &str) -> Option<Vec<Phone>> {
    let v: Option<Vec<Phone>> = s.split_whitespace().map(Phone::parse).collect();
    v.filter(|v| !v.is_empty())
}

pub fn pron_to_string(p: &[Phone]) -> String {
    p.iter()
        .map(|x| if x.is_vowel() { format!("{}{}", x.name(), x.stress) } else { x.name().to_string() })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn syllables(p: &[Phone]) -> usize {
    p.iter().filter(|x| x.is_vowel()).count()
}

/// Index of the primary-stressed vowel: the first stress-1 vowel, else the first stress-2, else the first vowel.
pub fn stressed_vowel(p: &[Phone]) -> Option<usize> {
    p.iter()
        .position(|x| x.is_vowel() && x.stress == 1)
        .or_else(|| p.iter().position(|x| x.is_vowel() && x.stress == 2))
        .or_else(|| p.iter().position(|x| x.is_vowel()))
}

/// The onset of the primary-stressed syllable by maximal-onset syllabification:
/// the longest run of consonants immediately before the stressed vowel that is a legal onset.
/// Empty when the stressed syllable starts with a vowel.
pub fn stressed_onset(p: &[Phone], legal: &HashSet<Vec<u8>>) -> Vec<Phone> {
    let Some(k) = stressed_vowel(p) else { return Vec::new() };
    let mut start = k;
    while start > 0 && p[start - 1].is_consonant() {
        start -= 1;
    }
    for s in start..k {
        let ids: Vec<u8> = p[s..k].iter().map(|x| x.id).collect();
        if legal.contains(&ids) {
            return p[s..k].to_vec();
        }
    }
    Vec::new()
}

/// Build the legal-onset table from word-initial consonant clusters attested in the dictionary
/// (clusters seen in at least `min_count` words).
pub fn legal_onsets<'a>(prons: impl Iterator<Item = &'a Vec<Phone>>, min_count: usize) -> HashSet<Vec<u8>> {
    let mut counts: std::collections::HashMap<Vec<u8>, usize> = std::collections::HashMap::new();
    for p in prons {
        let cl: Vec<u8> = p.iter().take_while(|x| x.is_consonant()).map(|x| x.id).collect();
        if !cl.is_empty() && cl.len() < p.len() {
            *counts.entry(cl).or_insert(0) += 1;
        }
    }
    counts.into_iter().filter(|(_, c)| *c >= min_count).map(|(k, _)| k).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_classes() {
        let p = parse_pron("S T R IY1 T").unwrap();
        assert_eq!(p.len(), 5);
        assert_eq!(syllables(&p), 1);
        assert!(p[0].is_sibilant() && p[0].is_voiceless());
        assert_eq!(p[2].class(), Class::Liquid);
        assert_eq!(pron_to_string(&p), "S T R IY1 T");
        assert!(parse_pron("XX").is_none());
    }

    #[test]
    fn onset_maximal() {
        let mut legal = HashSet::new();
        for c in ["S T R", "T R", "R", "T", "S", "S T", "P", "L"] {
            legal.insert(parse_pron(c).unwrap().iter().map(|x| x.id).collect::<Vec<u8>>());
        }
        // "destroy" D IH0 S T R OY1: stressed onset is S T R
        let p = parse_pron("D IH0 S T R OY1").unwrap();
        assert_eq!(pron_to_string(&stressed_onset(&p, &legal)), "S T R");
        // "apple" AE1 P AH0 L: vowel-initial stressed syllable
        let p = parse_pron("AE1 P AH0 L").unwrap();
        assert!(stressed_onset(&p, &legal).is_empty());
        // "prevent" P R IH0 V EH1 N T: onset V not in this toy table -> empty
        let p = parse_pron("P R IH0 V EH1 N T").unwrap();
        assert!(stressed_onset(&p, &legal).is_empty());
    }
}
