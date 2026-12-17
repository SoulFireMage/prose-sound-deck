//! Analysis configuration: every slider is a key here (spec §9). Unknown keys are rejected.

use crate::text::{QuoteStyle, Stream};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BreakAt {
    #[default]
    Scene,
    Paragraph,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PauseWeights {
    pub comma: f64,
    pub semicolon: f64,
    pub colon: f64,
    pub dash: f64,
    pub paren: f64,
    pub ellipsis: f64,
}

impl Default for PauseWeights {
    fn default() -> Self {
        PauseWeights { comma: 1.0, semicolon: 1.5, colon: 1.5, dash: 1.5, paren: 1.0, ellipsis: 1.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// double | single | auto
    pub quote_style: QuoteStyle,
    /// Streams to compute: all, narration, dialogue.
    pub streams: Vec<Stream>,
    /// Signal id prefixes to output (empty = all), e.g. ["sound.", "sentence.length"].
    pub signals: Vec<String>,
    /// Grain 1 (sound and word) window size in words.
    pub window_words: usize,
    /// Grain 1 window stride in words (stride = size gives disjoint windows).
    pub window_stride: usize,
    /// Whether word windows break at scenes only, or at paragraphs too.
    pub window_break_at: BreakAt,
    /// Grain 3 (echo, concreteness, dialogue share) window size in words (disjoint).
    pub passage_words: usize,
    /// Window for page.dialogue_paras_per_1k, in words (disjoint).
    pub page_window_words: usize,
    /// Centred moving-average width for the smoothed series (1 = no smoothing).
    pub smooth: usize,
    /// Trailing sentences used for the local mean in sentence.contrast.
    pub contrast_window: usize,
    /// Mask detected proper nouns out of recurrence, syllable, echo and concreteness signals.
    pub exclude_names: bool,
    /// Exclude stopwords from the sound-recurrence signals (assonance, alliteration, consonance).
    pub exclude_stopwords: bool,
    /// Let filtered-stream windows and sentence adjacency bridge excluded material.
    pub stream_bridge: bool,
    /// Echo distance bands, in words back: near = [near_min, near_max], far = [near_max+1, far_max].
    pub echo_near_min: usize,
    pub echo_near_max: usize,
    pub echo_far_max: usize,
    pub pause_weights: PauseWeights,
    /// Syllables per disjoint window for the stress-regularity signals (family 4).
    pub stress_window_syllables: usize,
    /// Include per-sample arrays in the output (false = summaries only).
    pub include_samples: bool,
}

/// The spec's stress window (§6, family 4).
pub const STRESS_WINDOW: usize = 30;

impl Default for Config {
    fn default() -> Self {
        Config {
            quote_style: QuoteStyle::Auto,
            streams: vec![Stream::All, Stream::Narration, Stream::Dialogue],
            signals: Vec::new(),
            window_words: 8,
            window_stride: 8,
            window_break_at: BreakAt::Scene,
            passage_words: 150,
            page_window_words: 500,
            smooth: 5,
            contrast_window: 5,
            exclude_names: true,
            exclude_stopwords: true,
            stream_bridge: false,
            echo_near_min: 5,
            echo_near_max: 30,
            echo_far_max: 300,
            pause_weights: PauseWeights::default(),
            stress_window_syllables: STRESS_WINDOW,
            include_samples: true,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if self.window_words < 2 {
            return Err("window_words must be at least 2".into());
        }
        if self.window_stride == 0 {
            return Err("window_stride must be at least 1".into());
        }
        if self.passage_words < 10 || self.page_window_words < 10 {
            return Err("passage_words and page_window_words must be at least 10".into());
        }
        if self.smooth == 0 || self.contrast_window == 0 {
            return Err("smooth and contrast_window must be at least 1".into());
        }
        if !(self.echo_near_min <= self.echo_near_max && self.echo_near_max < self.echo_far_max) {
            return Err("echo bands must satisfy echo_near_min <= echo_near_max < echo_far_max".into());
        }
        if !(8..=500).contains(&self.stress_window_syllables) {
            return Err("stress_window_syllables must be between 8 and 500".into());
        }
        if self.streams.is_empty() {
            return Err("at least one stream is required".into());
        }
        let w = &self.pause_weights;
        if [w.comma, w.semicolon, w.colon, w.dash, w.paren, w.ellipsis].iter().any(|x| !x.is_finite() || *x < 0.0) {
            return Err("pause_weights must be finite numbers, zero or more".into());
        }
        Ok(())
    }

    /// The fields that change measured values (used for the configuration hash).
    pub fn analysis_key(&self) -> String {
        let mut c = self.clone();
        c.streams = Vec::new();
        c.signals = Vec::new();
        c.include_samples = true;
        let s = serde_json::to_string(&c).unwrap_or_default();
        // Keys added after profiles were first saved leave the hash alone at their default, so
        // profiles built before them still match (field order is kept: only the key goes).
        if c.stress_window_syllables == STRESS_WINDOW {
            return s.replacen(&format!(",\"stress_window_syllables\":{STRESS_WINDOW}"), "", 1);
        }
        s
    }

    pub fn wants(&self, id: &str) -> bool {
        self.signals.is_empty() || self.signals.iter().any(|p| id.starts_with(p.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stress_window_at_its_default_leaves_the_configuration_hash_alone() {
        // The key as it was before stress_window_syllables existed.
        let before = r#""pause_weights":{"comma":1.0,"semicolon":1.5,"colon":1.5,"dash":1.5,"paren":1.0,"ellipsis":1.0},"include_samples":true}"#;
        assert!(Config::default().analysis_key().ends_with(before), "{}", Config::default().analysis_key());
        let c = Config { stress_window_syllables: 24, ..Config::default() };
        assert!(c.analysis_key().contains(r#""stress_window_syllables":24"#));
        assert!(Config { stress_window_syllables: 4, ..Config::default() }.validate().is_err());
    }

    #[test]
    fn pause_weights_must_be_finite() {
        let mut c = Config::default();
        assert!(c.validate().is_ok());
        c.pause_weights.comma = f64::NAN;
        assert!(c.validate().unwrap_err().contains("pause_weights"));
        c.pause_weights.comma = -1.0;
        assert!(c.validate().is_err());
    }
}
