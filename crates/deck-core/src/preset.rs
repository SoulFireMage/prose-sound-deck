//! Mix presets (spec §8.3): one file drives every run mode. A host interface saves its sliders
//! here; any mode can then run it. Unknown keys, unknown signals and features from later phases
//! are rejected with an error that names them. Sliders are never silently ignored.

use crate::catalogue;
use crate::text::Stream;
use crate::transform::TransformConfig;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Oneshot,
    Review,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Flagged,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    /// Move the signal by `delta` robust z from the original.
    #[default]
    Relative,
    /// Match a profile: its usual range (p25–p75 around its mean of windows), with its spread,
    /// spike rate and autocorrelation (the envelope) kept too.
    Profile,
    /// Automation curve: a move that varies along the chapter, set by control points.
    Curve,
}

/// The largest move a target may ask for, in robust z (far beyond any useful setting; it keeps
/// the arithmetic finite).
pub const MAX_DELTA: f64 = 50.0;

/// A curve control point: where (`at`) and how far to move there (`delta`, robust z of the
/// original). `at` is "start", "end", a paragraph ("¶12" or "p12"), a scene's start ("scene 2"),
/// or a fraction of the chapter ("0.5"). Between points the move is interpolated linearly; before
/// the first and after the last it holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurvePoint {
    pub at: String,
    pub delta: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Target {
    pub signal: String,
    pub stream: Stream,
    pub kind: TargetKind,
    /// Relative move in robust z (MAD-scaled) of the original chapter's samples.
    pub delta: f64,
    pub weight: f64,
    /// Half-width of the target band in robust z (for a profile target, the band is its p25–p75
    /// and each side is at least half of this times the profile's sigma).
    pub tolerance: f64,
    /// Profile targets: the profile's stored name (on the command line, also a path).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Curve targets: the control points.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<CurvePoint>,
}

impl Default for Target {
    fn default() -> Self {
        Target { signal: String::new(), stream: Stream::All, kind: TargetKind::Relative, delta: 0.0, weight: 1.0, tolerance: 0.5, profile: None, points: Vec::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MixOptions {
    pub mode: Mode,
    pub scope: Scope,
    /// One more batched call for reverted islands (0 or 1).
    pub repair: u8,
    /// LLM judge of meaning (agency, facts, chronology, implication, viewpoint, voice). Unset: on
    /// in review mode, off in one-shot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judge: Option<bool>,
    /// Review mode: candidate rewrites per island (1–6), each with a different approach.
    pub candidates: usize,
    /// Review mode: how many of each island's best candidates the judge reads.
    pub judge_top: usize,
    /// Spend only on the n worst islands (0 = all).
    pub max_islands: usize,
    /// Stop before more than this many calls (0 = no cap).
    pub max_calls: usize,
    /// Stop before spending more than this (in the provider's price currency; needs prices).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_cost: Option<f64>,
    /// Let the LLM rewrite dialogue. Off: every spoken word must survive unchanged.
    pub rewrite_dialogue: bool,
    /// Allowed rewritten/original word ratio per island.
    pub length_ratio: [f64; 2],
    /// Collateral-drift veto, in robust z.
    pub drift_veto: f64,
    /// Weight of the edit cost in the objective.
    pub edit_cost_weight: f64,
    /// Paragraphs shorter than this are not flagged.
    pub min_para_words: usize,
    /// Send a scene whole when more than this share of its words is flagged.
    pub auto_full_frac: f64,
    /// Rewrite words per batched call (flagged scope).
    pub batch_words: usize,
    /// Words per chunk (full scope).
    pub chunk_words: usize,
    /// Read-only context paragraphs before and after each island.
    pub context_before: usize,
    pub context_after: usize,
    /// Promote the negation-count warning to a hard check (one-shot default: on).
    pub hard_negation: bool,
    /// Promote the attribution-count warning to a hard check (one-shot default: on).
    pub hard_attribution: bool,
    /// Weight of the envelope loss (profile targets) in the objective.
    pub envelope_weight: f64,
}

impl MixOptions {
    /// Whether the judge runs: as set, or by default only in review mode.
    pub fn judge_on(&self) -> bool {
        self.judge.unwrap_or(self.mode == Mode::Review)
    }
}

impl Default for MixOptions {
    fn default() -> Self {
        MixOptions {
            mode: Mode::Oneshot,
            scope: Scope::Flagged,
            repair: 0,
            judge: None,
            candidates: 4,
            judge_top: 2,
            max_islands: 0,
            max_calls: 0,
            max_cost: None,
            rewrite_dialogue: false,
            length_ratio: [0.6, 1.5],
            drift_veto: 1.5,
            edit_cost_weight: 0.1,
            min_para_words: 12,
            auto_full_frac: 0.6,
            batch_words: 1500,
            chunk_words: 2000,
            context_before: 2,
            context_after: 1,
            hard_negation: true,
            hard_attribution: true,
            envelope_weight: 0.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    #[default]
    Openrouter,
    Anthropic,
    /// Any OpenAI-compatible endpoint (set base_url for local servers).
    Openai,
    /// Replies read from a file (testing and replay; no network).
    Replay,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderConfig {
    pub name: ProviderKind,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub temperature: f64,
    /// Output token cap per call (0 = estimate from the batch).
    pub max_tokens: usize,
    /// Prices per million tokens, for estimates and --max-cost.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_in_per_mtok: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_out_per_mtok: Option<f64>,
    /// Replay provider: a JSON file of replies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay_file: Option<String>,
    /// Anthropic only: output_config.effort (low, medium, high, xhigh, max). Unset = the model default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Cache prompts and replies by hash.
    pub cache: bool,
    pub timeout_secs: u64,
    /// Each price was filled in from the list for the model (not given): when the model changes
    /// it is looked up again. Saved with the preset, so a reloaded one still knows.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub price_in_inferred: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub price_out_inferred: bool,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        ProviderConfig {
            name: ProviderKind::Openrouter,
            model: String::new(),
            base_url: None,
            temperature: 0.7,
            max_tokens: 0,
            price_in_per_mtok: None,
            price_out_per_mtok: None,
            replay_file: None,
            effort: None,
            cache: true,
            timeout_secs: 180,
            price_in_inferred: false,
            price_out_inferred: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Preset {
    /// A label for reports.
    pub name: String,
    #[serde(rename = "target")]
    pub targets: Vec<Target>,
    pub transforms: TransformConfig,
    pub mix: MixOptions,
    pub provider: ProviderConfig,
}

/// A model id without its release date, if it carries one.
pub fn undated(model: &str) -> &str {
    model.rsplit_once('-').filter(|(_, d)| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit())).map_or(model, |(m, _)| m)
}

/// Published list prices (USD per million tokens, input and output) for Anthropic models, used
/// when a preset gives none. Checked December 2026; a preset's own prices always win. A dated id
/// (…-20261201) has its model's price.
pub fn anthropic_list_price(model: &str) -> Option<(f64, f64)> {
    Some(match undated(model) {
        "claude-fable-5-2" => (8.0, 40.0),
        "claude-fable-5-1" | "claude-fable-5" => (10.0, 50.0),
        "claude-opus-5-6" | "claude-opus-5-5" => (4.0, 20.0),
        "claude-opus-5" | "claude-opus-4-8" | "claude-opus-4-7" | "claude-opus-4-6" => (5.0, 25.0),
        "claude-sonnet-5-6" | "claude-sonnet-5-5" | "claude-sonnet-5" => (2.0, 10.0),
        "claude-sonnet-4-6" => (3.0, 15.0),
        "claude-haiku-5-5" => (0.10, 0.50),
        "claude-haiku-4-5" => (1.0, 5.0),
        _ => return None,
    })
}

impl Preset {
    pub fn from_toml(text: &str) -> Result<Preset, String> {
        toml::from_str::<Preset>(text).map(Preset::with_defaults).map_err(|e| format!("preset: {e}"))
    }

    /// Parse a curve file: only `[[target]]` tables, each with kind = "curve", and no signal and
    /// stream twice. Anything else is an error, so no setting in it is silently ignored.
    pub fn curve_file(text: &str, json: bool) -> Result<Vec<Target>, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct CurveFile {
            target: Vec<Target>,
        }
        let f: CurveFile = if json { serde_json::from_str(text).map_err(|e| e.to_string())? } else { toml::from_str(text).map_err(|e| e.to_string())? };
        if f.target.is_empty() || f.target.iter().any(|t| t.kind != TargetKind::Curve) {
            return Err("a curve file holds only [[target]] tables with kind = \"curve\"".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for t in &f.target {
            if !seen.insert((t.signal.clone(), t.stream)) {
                return Err(format!("'{}' ({}) appears twice", t.signal, t.stream.as_str()));
            }
        }
        Ok(f.target)
    }

    pub fn from_json(text: &str) -> Result<Preset, String> {
        serde_json::from_str::<Preset>(text).map(Preset::with_defaults).map_err(|e| format!("preset: {e}"))
    }

    /// Fill what every entry point (CLI flags, preset files, --stdio) should agree on: the default
    /// Anthropic model and its list prices when the preset gives none.
    pub fn with_defaults(mut self) -> Preset {
        let p = &mut self.provider;
        if p.name == ProviderKind::Anthropic {
            if p.model.is_empty() {
                p.model = "claude-opus-5-5".into();
            }
            // Filled from the list when none are given; each price that came from the list is
            // looked up again (for this model), and a given one is left alone.
            if p.price_in_per_mtok.is_none() && p.price_out_per_mtok.is_none() {
                p.price_in_inferred = true;
                p.price_out_inferred = true;
            }
            let list = anthropic_list_price(&p.model);
            if p.price_in_inferred {
                p.price_in_per_mtok = list.map(|(i, _)| i);
                p.price_in_inferred = list.is_some();
            }
            if p.price_out_inferred {
                p.price_out_per_mtok = list.map(|(_, o)| o);
                p.price_out_inferred = list.is_some();
            }
        } else {
            // Anthropic's list prices mean nothing for another provider.
            if p.price_in_inferred {
                p.price_in_per_mtok = None;
                p.price_in_inferred = false;
            }
            if p.price_out_inferred {
                p.price_out_per_mtok = None;
                p.price_out_inferred = false;
            }
        }
        self
    }

    /// Validate for the given run. `llm` is true for modes that call a model.
    pub fn validate(&self, llm: bool) -> Result<(), String> {
        self.transforms.enabled()?;
        let mut problems = Vec::new();
        for t in &self.targets {
            match catalogue::meta(&t.signal) {
                None => problems.push(format!("unknown signal '{}'", t.signal)),
                Some(m) if m.tier > 0 && m.status != "core" => problems.push(format!("signal '{}' is not available yet", t.signal)),
                Some(m) => {
                    if !m.streams.contains(t.stream.as_str()) && m.streams != "all, narration, dialogue" {
                        problems.push(format!("signal '{}' is not computed for the {} stream", t.signal, t.stream.as_str()));
                    }
                }
            }
            match t.kind {
                TargetKind::Relative => {
                    if t.profile.is_some() || !t.points.is_empty() {
                        problems.push(format!("target '{}': a relative target takes delta, not profile or points", t.signal));
                    }
                }
                TargetKind::Profile => {
                    if t.profile.as_deref().is_none_or(|p| p.trim().is_empty() || p.trim() != p) {
                        problems.push(format!("target '{}': a profile target needs profile = \"name\"", t.signal));
                    }
                    if t.delta != 0.0 || !t.points.is_empty() {
                        problems.push(format!("target '{}': a profile target takes its centre from the profile, not delta or points", t.signal));
                    }
                }
                TargetKind::Curve => {
                    if t.points.is_empty() {
                        problems.push(format!("target '{}': a curve target needs points = [{{ at = \"start\", delta = 0 }}, ...]", t.signal));
                    }
                    if t.delta != 0.0 || t.profile.is_some() {
                        problems.push(format!("target '{}': a curve target takes points, not delta or profile", t.signal));
                    }
                    for pt in &t.points {
                        if let Err(e) = parse_at(&pt.at) {
                            problems.push(format!("target '{}': {e}", t.signal));
                        }
                        if !(pt.delta.is_finite() && pt.delta.abs() <= MAX_DELTA) {
                            problems.push(format!("target '{}': curve deltas must be between -{MAX_DELTA} and {MAX_DELTA}", t.signal));
                        }
                    }
                }
            }
            // Written as negations so that NaN fails too.
            #[allow(clippy::neg_cmp_op_on_partial_ord)]
            let bad = !(t.weight > 0.0 && t.weight.is_finite()) || !(t.tolerance > 0.0 && t.tolerance.is_finite()) || !(t.delta.is_finite() && t.delta.abs() <= MAX_DELTA);
            if bad {
                problems.push(format!("target '{}': weight and tolerance must be positive and delta between -{MAX_DELTA} and {MAX_DELTA}", t.signal));
            }
        }
        let mut seen = std::collections::HashSet::new();
        for t in &self.targets {
            if !seen.insert((t.signal.clone(), t.stream)) {
                problems.push(format!("target '{}' ({}) is listed twice", t.signal, t.stream.as_str()));
            }
        }
        let m = &self.mix;
        if !(1..=6).contains(&m.candidates) {
            problems.push("candidates must be 1 to 6".into());
        }
        if m.judge_top == 0 {
            problems.push("judge_top must be at least 1".into());
        }
        if m.repair > 1 {
            problems.push("repair must be 0 or 1".into());
        }
        if !(m.length_ratio[0] > 0.0 && m.length_ratio[0] < 1.0 && m.length_ratio[1] > 1.0 && m.length_ratio[1].is_finite()) {
            problems.push("length_ratio must be [low < 1, high > 1]".into());
        }
        if !(m.drift_veto.is_finite() && m.drift_veto >= 0.0)
            || !(m.edit_cost_weight.is_finite() && m.edit_cost_weight >= 0.0)
            || !(m.envelope_weight.is_finite() && m.envelope_weight >= 0.0)
        {
            problems.push("drift_veto, edit_cost_weight and envelope_weight must be finite numbers, zero or more".into());
        }
        if !(m.auto_full_frac > 0.0 && m.auto_full_frac <= 1.0) {
            problems.push("auto_full_frac must be in (0, 1]".into());
        }
        if m.batch_words < 100 || m.chunk_words < 200 {
            problems.push("batch_words must be at least 100 and chunk_words at least 200".into());
        }
        if llm {
            if self.targets.is_empty() {
                problems.push("a mix needs at least one [[target]]".into());
            }
            let p = &self.provider;
            if p.name != ProviderKind::Replay && p.model.trim().is_empty() {
                problems.push("[provider] model is required".into());
            }
            if p.name == ProviderKind::Replay && p.replay_file.is_none() {
                problems.push("the replay provider needs replay_file".into());
            }
            for (what, v) in [("price_in_per_mtok", p.price_in_per_mtok), ("price_out_per_mtok", p.price_out_per_mtok), ("max_cost", m.max_cost)] {
                if v.is_some_and(|x| !x.is_finite() || x < 0.0) {
                    problems.push(format!("{what} must be a finite number, zero or more"));
                }
            }
            if !p.temperature.is_finite() {
                problems.push("temperature must be a finite number".into());
            }
            if m.max_cost.is_some() && (p.price_in_per_mtok.is_none() || p.price_out_per_mtok.is_none()) {
                problems.push("max_cost needs price_in_per_mtok and price_out_per_mtok in [provider]".into());
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    /// Profiles the preset's targets name, each once.
    pub fn profiles(&self) -> Vec<String> {
        let mut v: Vec<String> = self.targets.iter().filter(|t| t.kind == TargetKind::Profile).filter_map(|t| t.profile.clone()).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Parse "signal[@stream]=profile:NAME", the CLI form of a profile target.
    pub fn parse_profile_target(spec: &str) -> Result<Target, String> {
        let (lhs, rhs) = spec.split_once('=').ok_or_else(|| format!("'{spec}': expected signal=profile:NAME"))?;
        let name = rhs.strip_prefix("profile:").filter(|n| !n.trim().is_empty()).ok_or_else(|| format!("'{spec}': expected signal=profile:NAME"))?;
        let mut t = Preset::parse_relative(&format!("{lhs}=0"))?;
        t.kind = TargetKind::Profile;
        t.profile = Some(name.trim().to_string());
        Ok(t)
    }

    /// Parse a CLI shorthand such as "sentence.contrast=+1" or "echo.near@narration=-0.5".
    pub fn parse_relative(spec: &str) -> Result<Target, String> {
        let (lhs, rhs) = spec.split_once('=').ok_or_else(|| format!("'{spec}': expected signal=delta"))?;
        let (signal, stream) = match lhs.split_once('@') {
            Some((s, st)) => (s, serde_json::from_value::<Stream>(serde_json::Value::String(st.to_string())).map_err(|_| format!("'{st}': unknown stream"))?),
            None => (lhs, Stream::All),
        };
        let delta: f64 = rhs.trim_start_matches('+').parse().map_err(|_| format!("'{rhs}': delta must be a number"))?;
        Ok(Target { signal: signal.trim().to_string(), stream, delta, ..Target::default() })
    }
}

/// Where a curve point sits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum At {
    /// A fraction of the chapter, 0 to 1.
    Frac(f64),
    /// The start of a paragraph (1-based).
    Para(usize),
    /// The start of a scene (1-based).
    Scene(usize),
}

/// Parse a curve point's `at`: "start", "end", "¶12"/"p12", "scene 2" or a fraction "0.5".
pub fn parse_at(at: &str) -> Result<At, String> {
    let s = at.trim();
    let lower = s.to_lowercase();
    let num = |t: &str| t.trim().parse::<usize>().ok().filter(|n| *n >= 1);
    if lower == "start" {
        return Ok(At::Frac(0.0));
    }
    if lower == "end" {
        return Ok(At::Frac(1.0));
    }
    if let Some(n) = s.strip_prefix('¶').or_else(|| lower.strip_prefix('p')).and_then(num) {
        return Ok(At::Para(n));
    }
    if let Some(n) = lower.strip_prefix("scene").and_then(num) {
        return Ok(At::Scene(n));
    }
    match s.parse::<f64>() {
        Ok(f) if (0.0..=1.0).contains(&f) => Ok(At::Frac(f)),
        _ => Err(format!("curve point at '{at}': use start, end, ¶N, scene N or a fraction from 0 to 1")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_validate() {
        let p = Preset::from_toml(
            r#"
name = "punchier"
[[target]]
signal = "sentence.contrast"
delta = 1.0
[[target]]
signal = "echo.near"
stream = "narration"
delta = -1.0
[transforms]
enable = ["tag.said_bookism"]
[provider]
name = "openrouter"
model = "some/model"
"#,
        )
        .unwrap();
        assert_eq!(p.targets.len(), 2);
        assert_eq!(p.targets[1].stream, Stream::Narration);
        p.validate(true).unwrap();
    }

    #[test]
    fn rejections_name_the_problem() {
        assert!(Preset::from_toml("[mix]\nbogus = 1").unwrap_err().contains("bogus"));
        let p = Preset::from_toml("[[target]]\nsignal = \"syntax.depth\"\ndelta = 1\n[provider]\nmodel = \"m\"").unwrap();
        assert!(p.validate(true).unwrap_err().contains("syntax.depth"));
        let p = Preset::from_toml("[[target]]\nsignal = \"echo.near\"\ndelta = -1\nkind = \"profile\"\n[provider]\nmodel = \"m\"").unwrap();
        assert!(p.validate(true).unwrap_err().contains("profile = "));
        let p = Preset::from_toml("[[target]]\nsignal = \"echo.near\"\nkind = \"curve\"\npoints = [{ at = \"middle\", delta = 1 }]\n[provider]\nmodel = \"m\"").unwrap();
        assert!(p.validate(true).unwrap_err().contains("middle"));
        // Prices filled from the list follow the model; given prices stay.
        let mut p = Preset::from_toml("[provider]\nname = \"anthropic\"\nmodel = \"claude-haiku-5-5\"").unwrap();
        let haiku = p.provider.price_in_per_mtok;
        p.provider.model = "claude-opus-5-5".into();
        let p = p.with_defaults();
        assert!(p.provider.price_in_per_mtok > haiku);
        // Inferred prices survive a save and reload as inferred.
        let saved = serde_json::to_string(&Preset::from_toml("[provider]\nname = \"anthropic\"\nmodel = \"claude-haiku-5-5\"").unwrap()).unwrap();
        let mut back = Preset::from_json(&saved).unwrap();
        back.provider.model = "claude-opus-5-5".into();
        assert_eq!(back.with_defaults().provider.price_out_per_mtok, Some(20.0));
        // One price given, the other inferred: after a save and reload and a model change, the
        // inferred one follows the model and the given one stays.
        let mut one = Preset::from_toml("[provider]\nname = \"anthropic\"\nmodel = \"claude-haiku-5-5\"").unwrap();
        one.provider.price_in_per_mtok = Some(7.0);
        one.provider.price_in_inferred = false;
        let mut back = Preset::from_json(&serde_json::to_string(&one).unwrap()).unwrap();
        back.provider.model = "claude-opus-5-5".into();
        let b = back.with_defaults().provider;
        assert_eq!((b.price_in_per_mtok, b.price_out_per_mtok), (Some(7.0), Some(20.0)));
        let mut p = Preset::from_toml("[provider]\nname = \"anthropic\"\nmodel = \"claude-haiku-5-5\"\nprice_in_per_mtok = 9\nprice_out_per_mtok = 9").unwrap();
        p.provider.model = "claude-opus-5-5".into();
        assert_eq!(p.with_defaults().provider.price_in_per_mtok, Some(9.0));
        let p = Preset::from_toml("[mix]\nmode = \"review\"").unwrap();
        assert!(p.validate(false).is_ok() && p.mix.judge_on());
        let p = Preset::from_toml("[mix]\ncandidates = 9").unwrap();
        assert!(p.validate(false).unwrap_err().contains("candidates"));
        let p = Preset::from_toml("[[target]]\nsignal = \"page.para_words\"\nstream = \"narration\"\ndelta = 1\n[provider]\nmodel = \"m\"").unwrap();
        assert!(p.validate(true).unwrap_err().contains("narration"));
        let p = Preset::from_toml("[[target]]\nsignal = \"echo.near\"\ndelta = -1\n[mix]\nmax_cost = 0.5\n[provider]\nmodel = \"m\"").unwrap();
        assert!(p.validate(true).unwrap_err().contains("price"));
    }

    #[test]
    fn curve_files_hold_only_curve_targets() {
        let ok = "[[target]]\nsignal = \"sentence.length\"\nkind = \"curve\"\npoints = [{ at = \"start\", delta = 1 }]\n";
        assert_eq!(Preset::curve_file(ok, false).unwrap().len(), 1);
        // Any other section would be silently dropped, so it is refused.
        assert!(Preset::curve_file(&format!("{ok}[mix]\nmax_cost = 0.0\n"), false).is_err());
        assert!(Preset::curve_file(&format!("{ok}{ok}"), false).unwrap_err().contains("twice"));
        assert!(Preset::curve_file("[[target]]\nsignal = \"sentence.length\"\ndelta = 1\n", false).unwrap_err().contains("kind = \"curve\""));
        // Profile names with stray spaces are refused rather than failing to load later.
        let p = Preset {
            targets: vec![Target { signal: "sentence.length".into(), kind: TargetKind::Profile, profile: Some(" mine ".into()), ..Target::default() }],
            ..Preset::default()
        };
        assert!(p.validate(false).is_err());
    }

    #[test]
    fn profile_and_curve_targets() {
        let p = Preset::from_toml(
            r#"
[[target]]
signal = "sentence.length"
kind = "profile"
profile = "mine"
[[target]]
signal = "echo.near"
kind = "curve"
points = [{ at = "start", delta = 0 }, { at = "scene 2", delta = -1 }, { at = "¶40", delta = 0.5 }, { at = "0.9", delta = 0 }]
[provider]
model = "m"
"#,
        )
        .unwrap();
        p.validate(true).unwrap();
        assert_eq!(p.profiles(), vec!["mine".to_string()]);
        assert_eq!(parse_at("¶40").unwrap(), At::Para(40));
        assert_eq!(parse_at("p3").unwrap(), At::Para(3));
        assert_eq!(parse_at("Scene 2").unwrap(), At::Scene(2));
        assert_eq!(parse_at("end").unwrap(), At::Frac(1.0));
        assert!(parse_at("¶0").is_err() && parse_at("1.5").is_err());
        let t = Preset::parse_profile_target("echo.near@narration=profile:mine").unwrap();
        assert_eq!((t.kind, t.stream, t.profile.as_deref()), (TargetKind::Profile, Stream::Narration, Some("mine")));
        assert!(Preset::parse_profile_target("echo.near=mine").is_err());
    }

    #[test]
    fn relative_shorthand() {
        let t = Preset::parse_relative("sentence.contrast=+1").unwrap();
        assert_eq!((t.signal.as_str(), t.stream, t.delta), ("sentence.contrast", Stream::All, 1.0));
        let t = Preset::parse_relative("echo.near@narration=-0.5").unwrap();
        assert_eq!((t.stream, t.delta), (Stream::Narration, -0.5));
        assert!(Preset::parse_relative("echo.near").is_err());
    }
}
