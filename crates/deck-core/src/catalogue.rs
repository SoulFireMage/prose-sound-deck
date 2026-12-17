//! The signal catalogue (spec §5.1 and §6): every P0 signal and what it means.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct SignalMeta {
    pub id: &'static str,
    pub family: &'static str,
    pub unit: &'static str,
    pub range: [Option<f64>; 2],
    /// What a higher value means.
    pub direction: &'static str,
    pub grain: &'static str,
    pub tier: u8,
    pub status: &'static str,
    pub needs: &'static str,
    /// What the sample's `n` counts.
    pub n: &'static str,
    /// Streams the signal is computed for.
    pub streams: &'static str,
    pub description: &'static str,
}

#[allow(clippy::too_many_arguments)] // a table-row constructor; named fields would triple the table
const fn m(
    id: &'static str,
    family: &'static str,
    unit: &'static str,
    lo: Option<f64>,
    hi: Option<f64>,
    direction: &'static str,
    grain: &'static str,
    n: &'static str,
    streams: &'static str,
    description: &'static str,
) -> SignalMeta {
    SignalMeta {
        id,
        family,
        unit,
        range: [lo, hi],
        direction,
        grain,
        tier: 1,
        status: "core",
        needs: "none",
        n,
        streams,
        description,
    }
}

const W: &str = "word window (window_words, window_stride)";
const P: &str = "passage window (passage_words)";
const ANY: &str = "all, narration, dialogue";
const U: &str = "parse unit (a sentence's narration or dialogue part)";

pub const CATALOGUE: &[SignalMeta] = &[
    m("sound.stop_frac", "1 consonant texture", "fraction", Some(0.0), Some(1.0), "more stops and affricates (P B T D K G CH JH)", W, "consonant phonemes", ANY, "Stops and affricates as a share of all consonants."),
    m("sound.fric_frac", "1 consonant texture", "fraction", Some(0.0), Some(1.0), "more fricatives (F V TH DH S Z SH ZH HH)", W, "consonant phonemes", ANY, "Fricatives as a share of all consonants."),
    m("sound.sonorant_frac", "1 consonant texture", "fraction", Some(0.0), Some(1.0), "more sonorants (L R M N NG W Y)", W, "consonant phonemes", ANY, "Nasals, liquids and glides as a share of all consonants."),
    m("sound.sibilant_frac", "1 consonant texture", "fraction", Some(0.0), Some(1.0), "more hiss (S Z SH ZH)", W, "consonant phonemes", ANY, "Sibilants as a share of all consonants."),
    m("sound.hardness", "1 consonant texture", "index", Some(-1.0), Some(1.0), "harder, more percussive", W, "consonant phonemes", ANY, "(stops + affricates − sonorants) / all consonants."),
    m("sound.assonance", "2 vowel resonance", "R", Some(0.0), Some(1.0), "more internal vowel echo", W, "eligible word pairs", ANY, "Distance-weighted (1/d) share of eligible word pairs whose stressed vowels match. Pairs of the same word are excluded."),
    m("sound.assonance_same_word", "2 vowel resonance", "R", Some(0.0), Some(1.0), "more repetition of the same word", W, "eligible word pairs", ANY, "Distance-weighted share of eligible word pairs that are the same word (dark, dark, dark)."),
    m("sound.alliteration", "3 consonant percussion", "R", Some(0.0), Some(1.0), "more alliteration on stressed syllables", W, "eligible word pairs", ANY, "Distance-weighted matching of stressed-syllable onsets: full cluster = 1, first phoneme only = 0.5."),
    m("sound.alliteration_initial", "3 consonant percussion", "R", Some(0.0), Some(1.0), "more word-initial consonant repetition", W, "eligible word pairs", ANY, "Baseline: distance-weighted matching of word-initial consonant phonemes."),
    m("sound.consonance", "3 consonant percussion", "R", Some(0.0), Some(1.0), "more repeated word-final consonants", W, "eligible word pairs", ANY, "Distance-weighted matching of word-final consonant phonemes."),
    SignalMeta {
        status: "experimental",
        ..m("stress.npvi", "4 lexical stress regularity", "nPVI", Some(0.0), Some(200.0), "more uneven gaps between stressed syllables", "syllable window (whole words, up to stress_window_syllables, disjoint)", "syllables", ANY, "Normalised pairwise variability of the gaps between beats (syllables of prominence 0.5 or more): 0 is a perfectly even beat. Function words are demoted; names keep their stress; pronunciations may be guessed (see coverage). A run's final window is kept if it holds at least half the window; a word longer than the window is a window of its own. Null with fewer than three gaps. Measured only (not a mix target).")
    },
    SignalMeta {
        status: "experimental",
        ..m("stress.ac2", "4 lexical stress regularity", "autocorrelation", Some(-1.0), Some(1.0), "a stronger two-syllable beat (da-DUM da-DUM)", "syllable window (whole words, up to stress_window_syllables, disjoint)", "syllables", ANY, "Autocorrelation of syllable prominence at lag 2 (content words: primary 1, secondary 0.5, else 0; one-syllable function words 0; longer function words 0.5 on their primary stress, else 0). Null for a flat window or one under 4 syllables. Measured only (not a mix target).")
    },
    SignalMeta {
        status: "experimental",
        ..m("stress.ac3", "4 lexical stress regularity", "autocorrelation", Some(-1.0), Some(1.0), "a stronger three-syllable beat (DUM-da-da DUM-da-da)", "syllable window (whole words, up to stress_window_syllables, disjoint)", "syllables", ANY, "Like stress.ac2, at lag 3 (null under 5 syllables).")
    },
    m("word.syllables_mean", "5 syllabic weight", "syllables", Some(1.0), None, "longer words", W, "content words", ANY, "Mean syllables per content word."),
    m("word.mono_frac", "5 syllabic weight", "fraction", Some(0.0), Some(1.0), "more one-syllable words", W, "words with a pronunciation", ANY, "One-syllable words as a share of all words."),
    m("sentence.length", "6 sentence shape", "words", Some(1.0), None, "longer sentences", "sentence", "words", ANY, "Words per sentence."),
    m("sentence.contrast", "6 sentence shape", "ratio", Some(0.0), None, "sharper length changes between neighbours", "sentence", "words", ANY, "|len(i) − len(i−1)| / mean length of the trailing contrast_window sentences (including i). Null for the first sentence of a run."),
    m("pause.density", "10 pause friction", "weighted pauses per 100 words", Some(0.0), None, "more interrupted phrasing", "sentence", "words", ANY, "Weighted commas, semicolons, colons, dashes, brackets and mid-sentence ellipses per 100 words."),
    m("pause.comma", "10 pause friction", "per 100 words", Some(0.0), None, "more commas", "sentence", "words", ANY, "Commas per 100 words."),
    m("pause.semicolon", "10 pause friction", "per 100 words", Some(0.0), None, "more semicolons", "sentence", "words", ANY, "Semicolons per 100 words."),
    m("pause.colon", "10 pause friction", "per 100 words", Some(0.0), None, "more colons", "sentence", "words", ANY, "Colons per 100 words."),
    m("pause.dash", "10 pause friction", "per 100 words", Some(0.0), None, "more dashes", "sentence", "words", ANY, "Dashes per 100 words."),
    m("pause.paren", "10 pause friction", "per 100 words", Some(0.0), None, "more brackets", "sentence", "words", ANY, "Opening brackets per 100 words."),
    m("pause.ellipsis", "10 pause friction", "per 100 words", Some(0.0), None, "more trailing-off", "sentence", "words", ANY, "Mid-sentence ellipses per 100 words."),
    m("pause.span_mean", "10 pause friction", "words", Some(0.0), None, "longer unbroken runs", "sentence", "words", ANY, "Mean words between pauses: words / (pauses + 1)."),
    m("echo.near", "11 echo", "fraction", Some(0.0), Some(1.0), "more nearby repetition of word stems", P, "eligible content words", ANY, "Share of content words whose Snowball stem occurred echo_near_min..echo_near_max words earlier in the scene."),
    m("echo.far", "11 echo", "fraction", Some(0.0), Some(1.0), "more long-range callbacks", P, "eligible content words", ANY, "Share of content words whose stem occurred echo_near_max+1..echo_far_max words earlier in the scene."),
    m("echo.exact_near", "11 echo", "fraction", Some(0.0), Some(1.0), "more nearby exact word repetition", P, "eligible content words", ANY, "Like echo.near, but matching the exact word form."),
    m("lex.concreteness", "12 concreteness", "Brysbaert 1–5", Some(1.0), Some(5.0), "more concrete, physical vocabulary", P, "content words found in the lexicon", ANY, "Mean concreteness rating of content words (lemma lookup by stem recovery). Needs the user-supplied lexicon."),
    SignalMeta {
        needs: "pos",
        tier: 2,
        ..m("syntax.pos_parallel", "9 parallelism", "similarity", Some(0.0), Some(1.0), "sentences built like their neighbour", "sentence", "words", ANY, "How alike a sentence's coarse word-class sequence (noun, verb, modifier, function word) is to the previous sentence's: 1 − normalised edit distance between their openings (the first m words of each, m = the shorter length, at most 12). Length itself is left to sentence.contrast. Null for the first sentence of a run or when either has under 3 words. Needs the POS model.")
    },
    SignalMeta {
        status: "experimental",
        ..m("echo.anaphora", "11b rhetorical echo", "share", Some(0.0), Some(1.0), "sentences opening the same way as the one before", "sentence", "shared opening words", ANY, "Shared opening words with the previous sentence (two or more, or one content word), as a share of three, capped at 1. Null for the first sentence of a run.")
    },
    SignalMeta {
        status: "experimental",
        ..m("echo.epistrophe", "11b rhetorical echo", "share", Some(0.0), Some(1.0), "sentences ending the same way as the one before", "sentence", "shared closing words", ANY, "Like echo.anaphora, for the closing words.")
    },
    SignalMeta {
        needs: "pos",
        tier: 2,
        ..m("orn.adj_density", "13 ornament", "per 100 content words", Some(0.0), None, "more adjectives", P, "content words", ANY, "Adjectives per 100 content words (words tagged noun, verb, adjective or adverb). Null under 10 content words. Needs the POS model.")
    },
    SignalMeta {
        needs: "pos",
        tier: 2,
        ..m("orn.adv_density", "13 ornament", "per 100 content words", Some(0.0), None, "more adverbs", P, "content words", ANY, "Adverbs per 100 content words (words tagged noun, verb, adjective or adverb). Null under 10 content words. Needs the POS model.")
    },
    SignalMeta {
        needs: "pos",
        tier: 2,
        status: "experimental",
        ..m("orn.manner_adv_density", "13 ornament", "per 100 content words", Some(0.0), None, "more manner adverbs (slowly, softly)", P, "content words", ANY, "Adverbs ending in -ly, other than sentence, degree and time adverbs (really, finally, only…), per 100 content words. Needs the POS model.")
    },
    SignalMeta {
        needs: "deps",
        tier: 3,
        status: "experimental",
        ..m("syntax.depth", "7 syntactic depth", "levels", Some(1.0), None, "more deeply nested sentences", U, "words", ANY, "Depth of the dependency tree: the main word (the root, usually the main verb) is level 1. Measured per unit: a sentence's narration or dialogue part, parsed apart; units under 3 words are skipped. Needs a dependency parser (deck analyze --deps-python with --deps-script, experimental).")
    },
    SignalMeta {
        needs: "deps",
        tier: 3,
        status: "experimental",
        ..m("syntax.depth_resid", "7 syntactic depth", "levels", None, None, "deeper than usual for the unit's length", U, "words", ANY, "syntax.depth minus the depth predicted from the unit's length (least squares of depth on ln(words), fitted on this document's parsed units in the stream; null with under 10 parsed units, or when they are all one length). Needs a dependency parser.")
    },
    SignalMeta {
        needs: "deps",
        tier: 3,
        status: "experimental",
        ..m("syntax.subord_frac", "7 syntactic depth", "fraction", Some(0.0), Some(1.0), "more subordinate clauses", U, "clauses", ANY, "Subordinate clauses (advcl, ccomp, csubj, csubjpass, acl, relcl; not xcomp) as a share of all clauses: 1 + subordinate + coordinated verb clauses (conj between verbs or auxiliaries). Needs a dependency parser.")
    },
    SignalMeta {
        needs: "deps",
        tier: 3,
        status: "experimental",
        ..m("syntax.root_pos", "8 root position", "position", Some(0.0), Some(1.0), "the main verb comes later in the unit", U, "words", ANY, "Where the main verb (the dependency root) falls: 0 = first word, 1 = last. Null when the root is not a verb or auxiliary. Needs a dependency parser.")
    },
    m("page.dialogue_frac", "14 page air", "fraction", Some(0.0), Some(1.0), "more of the text is dialogue", P, "words", "all", "Share of words inside quotation marks."),
    m("page.para_words", "14 page air", "words", Some(1.0), None, "longer paragraphs, less white space", "paragraph", "words", "all", "Words per paragraph."),
    m("page.dialogue_paras_per_1k", "14 page air", "per 1,000 words", Some(0.0), None, "more paragraphs containing dialogue", "window (page_window_words)", "paragraphs starting in the window", "all", "Paragraphs that contain dialogue, per 1,000 words. A proxy for dialogue pace, not an exact count of speaker turns."),
];

pub fn meta(id: &str) -> Option<&'static SignalMeta> {
    CATALOGUE.iter().find(|m| m.id == id)
}
