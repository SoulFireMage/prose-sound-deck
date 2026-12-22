//! One-shot mixing core (spec §8.5). Everything here is deterministic and does no I/O: planning
//! (transforms, re-analysis, flagged paragraphs, islands, batches), prompt rendering, reply
//! parsing and the score gate. The network calls live in the `deck-mix` crate.

use crate::analysis::Report;
use crate::preset::{parse_at, At, MixOptions, Mode, Preset, Scope, TargetKind};
use crate::profile::{self, median_mad, Profile, MAD_SCALE};
use crate::stats::round;
use crate::text::{self, Doc, QuoteRole, Stream, SPEECH_VERBS};
use crate::transform::{self, TransformOutput};
use crate::{analyze, Config, Lexicon};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const MIX_SCHEMA: &str = "prosedeck.mix/0.1";

// ---------------------------------------------------------------------------------------------
// Targets and the objective
// ---------------------------------------------------------------------------------------------

/// A target with its band frozen against the original chapter.
#[derive(Debug, Clone, Serialize)]
pub struct Resolved {
    pub signal: String,
    pub stream: Stream,
    pub kind: TargetKind,
    /// The move in robust z: as asked (relative), or the distance from the original to the
    /// profile's mean of windows (profile); 0 for a curve, whose move varies along the chapter.
    pub delta: f64,
    pub weight: f64,
    pub tolerance: f64,
    /// Robust scale (1.4826 · MAD of the original's samples, or of the profile's for a profile
    /// target; SD if MAD is zero).
    pub sigma: f64,
    /// Chapter location (mean of samples) in the original.
    pub original: f64,
    pub center: f64,
    /// How far the band reaches below and above the centre, in signal units: tolerance · sigma,
    /// or for a profile target the distance to its p25 and p75 (spec §8.2), stretched to hold the
    /// centre and at least 0.5 · tolerance · the profile's sigma on each side.
    pub lo: f64,
    pub hi: f64,
    /// The band the chapter location must reach (for a curve: the span of its bands).
    pub band: [f64; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Curve: (fraction of the chapter, centre there), sorted by fraction.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub curve: Vec<[f64; 2]>,
    /// Profile: the envelope to keep (spread, spike rate, autocorrelation).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub envelope: Option<Envelope>,
    /// Curve: which of the chapter's stretches had samples after the transforms. A stretch that
    /// loses all its samples counts as far off the curve, so dropping a sentence cannot win.
    #[serde(skip)]
    pub covered: Vec<bool>,
    /// Curve: the points placed on the original text (for scoring the original).
    #[serde(skip)]
    curve_original: Vec<[f64; 2]>,
    /// Relative and profile: the way the transformed chapter still has to move to reach the
    /// band (+1, -1, or 0 when its location is already inside). Judged after the transforms,
    /// which may have carried it past the band.
    #[serde(skip)]
    pub post_dir: f64,
}

/// A profile's envelope for one signal and stream: how much its windows vary, how often they
/// spike outside p05–p95, and how much each window follows the last.
#[derive(Debug, Clone, Serialize)]
pub struct Envelope {
    pub sigma: f64,
    pub p05: Option<f64>,
    pub p95: Option<f64>,
    pub spike_rate: Option<f64>,
    pub ac1: Option<f64>,
}

impl Resolved {
    pub fn is_curve(&self) -> bool {
        !self.curve.is_empty()
    }

    /// The target centre at a fraction of the chapter (constant except for a curve).
    pub fn center_at(&self, frac: f64) -> f64 {
        let c = &self.curve;
        if c.is_empty() {
            return self.center;
        }
        if frac <= c[0][0] {
            return c[0][1];
        }
        for w in c.windows(2) {
            let ([x0, y0], [x1, y1]) = (w[0], w[1]);
            if frac <= x1 {
                return if x1 > x0 { y0 + (y1 - y0) * (frac - x0) / (x1 - x0) } else { y1 };
            }
        }
        c[c.len() - 1][1]
    }

    /// The direction a single-direction target pushes (+1 up, -1 down, 0 none): from where the
    /// transformed chapter is towards the band. 0 for a curve, and once the band is reached.
    fn dir(&self) -> f64 {
        if self.is_curve() {
            0.0
        } else {
            self.post_dir
        }
    }

    /// Judged by its loss rather than by a direction: a curve (whose direction changes along
    /// the chapter) and a profile target (whose envelope has no direction).
    fn loss_based(&self) -> bool {
        self.kind != TargetKind::Relative
    }
}

/// A profile target counts as met when its location is in the band and its envelope loss is at
/// most this (for example, a spread within about half to double the profile's).
pub const ENVELOPE_OK: f64 = 0.5;

/// The share of a too-even target's in-band paragraphs that are asked to vary.
const VARY_SHARE: f64 = 0.4;

/// A non-target signal watched for collateral drift.
#[derive(Debug, Clone)]
struct Monitor {
    signal: String,
    stream: Stream,
    center: f64,
    sigma: f64,
}

fn values(report: &Report, signal: &str, stream: Stream) -> Vec<f64> {
    report
        .signals
        .get(signal)
        .and_then(|s| s.streams.get(stream.as_str()))
        .map(|s| s.samples.iter().filter_map(|x| x.value).collect())
        .unwrap_or_default()
}

/// Chapter location of a signal: the mean of its samples.
pub fn location(report: &Report, signal: &str, stream: Stream) -> Option<f64> {
    let v = values(report, signal, stream);
    if v.is_empty() {
        None
    } else {
        Some(v.iter().sum::<f64>() / v.len() as f64)
    }
}

fn robust_sigma(v: &[f64]) -> Option<f64> {
    let (_, mad) = median_mad(v);
    let s = mad.map(|m| MAD_SCALE * m).unwrap_or(0.0);
    let m = v.iter().sum::<f64>() / v.len().max(1) as f64;
    // Floating-point noise from identical values is not variation.
    let noise = 1e-9 * m.abs().max(1.0);
    if s > noise {
        return Some(s);
    }
    if v.len() > 1 {
        let sd = (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64).sqrt();
        if sd > noise {
            return Some(sd);
        }
    }
    None
}

/// Mean of the samples that overlap [a, b), and how many there were.
fn local(report: &Report, signal: &str, stream: Stream, a: usize, b: usize) -> (Option<f64>, usize) {
    let Some(series) = report.signals.get(signal).and_then(|s| s.streams.get(stream.as_str())) else {
        return (None, 0);
    };
    let v: Vec<f64> = series.samples.iter().filter(|s| s.span[0] < b && s.span[1] > a).filter_map(|s| s.value).collect();
    if v.is_empty() {
        (None, 0)
    } else {
        (Some(v.iter().sum::<f64>() / v.len() as f64), v.len())
    }
}

/// Distance outside the band around `center`, in sigmas (0 inside).
fn outside_at(x: f64, center: f64, t: &Resolved) -> f64 {
    let d = if x < center - t.lo {
        center - t.lo - x
    } else if x > center + t.hi {
        x - center - t.hi
    } else {
        0.0
    };
    // Stored profile figures are rounded to six decimals; a chapter that matches its own profile
    // must not land a rounding error outside the band. A non-finite value is never in a band.
    if !d.is_finite() || !x.is_finite() {
        return f64::INFINITY;
    }
    if d <= 1e-6 * center.abs().max(1.0) {
        return 0.0;
    }
    d / t.sigma
}

/// Distance outside the band, in sigmas (0 inside), for a single-centre target.
fn outside(x: f64, t: &Resolved) -> f64 {
    outside_at(x, t.center, t)
}

/// Segments a curve is checked over: the chapter split into this many equal stretches.
const CURVE_SEGMENTS: usize = 10;

/// Samples by tenth of the chapter: (position as a fraction, value).
type Bins = Vec<Vec<(f64, f64)>>;

/// The samples in each tenth of the chapter, with their values and positions. A sample spanning
/// several tenths counts in each, placed at the middle of its part in that tenth, so a long
/// sentence or window is judged against the curve wherever it lies (and joining sentences
/// across a boundary cannot empty a tenth without its value being scored there).
fn curve_bins(report: &Report, t: &Resolved) -> Option<Bins> {
    let series = report.signals.get(t.signal.as_str()).and_then(|s| s.streams.get(t.stream.as_str()))?;
    let len = report.document.bytes.max(1);
    let mut bins = vec![Vec::new(); CURVE_SEGMENTS];
    for smp in &series.samples {
        let Some(v) = smp.value else { continue };
        for (k, frac) in sample_parts(smp.span, len) {
            bins[k].push((frac, v));
        }
    }
    Some(bins)
}

/// The tenths a sample's span overlaps, each with the position (as a fraction of the chapter)
/// of the middle of its part in that tenth. An empty span is one point, in one tenth.
fn sample_parts(span: [usize; 2], len: usize) -> Vec<(usize, f64)> {
    let lenf = len as f64;
    if span[1] <= span[0] {
        let (a, _) = tenth_range(span, len);
        return vec![(a, span[0] as f64 / lenf)];
    }
    let (a, b) = tenth_range(span, len);
    let n = CURVE_SEGMENTS as f64;
    (a..=b)
        .map(|k| {
            let lo = (k as f64 * lenf / n).max(span[0] as f64);
            let hi = ((k + 1) as f64 * lenf / n).min(span[1] as f64);
            (k, (lo + hi.max(lo)) / 2.0 / lenf)
        })
        .collect()
}

/// The first and last tenth a byte span overlaps (tenth k is [k·len/10, (k+1)·len/10)).
fn tenth_range(span: [usize; 2], len: usize) -> (usize, usize) {
    let n = CURVE_SEGMENTS as u128;
    let a = ((span[0] as u128 * n / len as u128) as usize).min(CURVE_SEGMENTS - 1);
    if span[1] <= span[0] {
        return (a, a);
    }
    let b = ((span[1] as u128 * n - 1) / len as u128) as usize;
    (a, b.clamp(a, CURVE_SEGMENTS - 1))
}

/// Which tenths of the chapter any valued sample touches (by its span, not just its middle), so
/// a sentence joined across a boundary or a window that slides a little still counts as there.
fn tenths_touched(report: &Report, t: &Resolved) -> Option<Vec<bool>> {
    let series = report.signals.get(t.signal.as_str()).and_then(|s| s.streams.get(t.stream.as_str()))?;
    let len = report.document.bytes.max(1);
    let mut touched = vec![false; CURVE_SEGMENTS];
    for smp in &series.samples {
        if smp.value.is_none() {
            continue;
        }
        let (a, b) = tenth_range(smp.span, len);
        for x in &mut touched[a..=b.max(a)] {
            *x = true;
        }
    }
    Some(touched)
}

/// The penalty for a measurement that disappears (a signal or a curve stretch with no samples
/// left), in squared sigmas: as if it were ten sigmas out.
const MISSING: f64 = 100.0;

/// How far a target is from its band, squared, in sigmas: from the chapter location, or for a
/// curve, the mean over the chapter's tenths of how far each tenth sits from the curve (each
/// sample compared with the curve at its own position, so a narrow peak is not missed). A tenth
/// that had samples after the transforms and has none now counts as [`MISSING`]. None when the
/// signal has no samples.
pub fn target_loss(report: &Report, t: &Resolved) -> Option<f64> {
    if !t.is_curve() {
        return location(report, &t.signal, t.stream).map(|x| outside(x, t).powi(2));
    }
    let bins = curve_bins(report, t)?;
    if bins.iter().all(Vec::is_empty) {
        return None;
    }
    // Over all ten tenths, so a tenth that gains its first sample does not dilute the others.
    let touched = tenths_touched(report, t).unwrap_or_default();
    let mut total = 0.0;
    for (k, bin) in bins.iter().enumerate() {
        match curve_residual(bin, t) {
            Some(r) => total += outside_at(r, 0.0, t).powi(2),
            None if t.covered.get(k).copied().unwrap_or(false) && !touched.get(k).copied().unwrap_or(false) => total += MISSING,
            None => {}
        }
    }
    Some(total / CURVE_SEGMENTS as f64)
}

/// Which way a paragraph should move for a curve, and how much it matters: each of its samples
/// that sits in a tenth that is off the curve, on the same side as its tenth, votes for moving
/// back, weighted by how far off the tenth is. Returns the (up, down) votes; None when no sample
/// votes.
fn curve_push(report: &Report, t: &Resolved, bins: &Bins, a: usize, b: usize) -> Option<(f64, f64)> {
    let series = report.signals.get(t.signal.as_str()).and_then(|s| s.streams.get(t.stream.as_str()))?;
    let len = report.document.bytes.max(1);
    let (mut up, mut down) = (0.0, 0.0);
    for smp in series.samples.iter().filter(|s| s.span[0] < b && s.span[1] > a) {
        let Some(v) = smp.value else { continue };
        // In every tenth the sample covers, at the same positions curve_bins scores it.
        for (k, frac) in sample_parts(smp.span, len) {
            let Some(r) = curve_residual(&bins[k], t) else { continue };
            let off = outside_at(r, 0.0, t);
            if off > 0.0 && (v - t.center_at(frac)) * r > 0.0 {
                if r < 0.0 {
                    up += off;
                } else {
                    down += off;
                }
            }
        }
    }
    if up == 0.0 && down == 0.0 {
        None
    } else {
        Some((up, down))
    }
}

/// Choose at most [`VARY_SHARE`] of the candidate paragraphs (at least one): those scoring
/// lowest (or highest), taking equal scores evenly across the chapter rather than from its start.
fn pick_spread(mut pool: Vec<(usize, f64)>, lowest: bool) -> Vec<usize> {
    if pool.is_empty() {
        return Vec::new();
    }
    let keep = ((pool.len() as f64 * VARY_SHARE).floor() as usize).max(1);
    pool.sort_by(|a, b| if lowest { a.1.total_cmp(&b.1) } else { b.1.total_cmp(&a.1) }.then(a.0.cmp(&b.0)));
    // Every candidate strictly better than the cut-off is taken; the remaining places go to
    // those tied with it, spread evenly in chapter order.
    let cut = pool[keep - 1].1;
    let tied = |x: f64| (x - cut).abs() <= 1e-12;
    let better = |x: f64| !tied(x) && if lowest { x < cut } else { x > cut };
    let mut out: Vec<usize> = pool.iter().filter(|x| better(x.1)).map(|x| x.0).collect();
    let mut ties: Vec<usize> = pool.iter().filter(|x| tied(x.1)).map(|x| x.0).collect();
    ties.sort_unstable();
    let left = keep - out.len();
    out.extend((0..left).map(|i| ties[i * ties.len() / left]));
    out.sort_unstable();
    out
}

/// The values of a target's samples that overlap a byte range.
fn sample_values(report: &Report, t: &Resolved, a: usize, b: usize) -> Vec<f64> {
    report
        .signals
        .get(t.signal.as_str())
        .and_then(|s| s.streams.get(t.stream.as_str()))
        .map(|series| series.samples.iter().filter(|s| s.span[0] < b && s.span[1] > a).filter_map(|s| s.value).collect())
        .unwrap_or_default()
}

/// How far a tenth's samples sit from the curve on average (each at its own position).
fn curve_residual(bin: &[(f64, f64)], t: &Resolved) -> Option<f64> {
    (!bin.is_empty()).then(|| bin.iter().map(|(f, v)| v - t.center_at(*f)).sum::<f64>() / bin.len() as f64)
}

/// Is the target met: inside its band, along its curve, or for a profile target inside the
/// band with an envelope close to the profile's ([`ENVELOPE_OK`])?
pub fn target_met(report: &Report, t: &Resolved) -> bool {
    target_loss(report, t).is_some_and(|l| l == 0.0) && (t.envelope.is_none() || envelope_loss(report, t) <= ENVELOPE_OK)
}

/// A target's loss as the gate judges loss-based targets: its distance plus its weighted
/// envelope loss.
fn shaped_loss(report: &Report, t: &Resolved, m: &MixOptions) -> f64 {
    target_loss(report, t).unwrap_or(MISSING) + m.envelope_weight * envelope_loss(report, t)
}

/// What a profile target in its band but with its envelope off asks for, from whichever part of
/// the envelope is furthest off: its spread (too even or too wide), its spikes (too few or too
/// many passages beyond the profile's usual range) or its autocorrelation (passages that follow
/// each other too closely: vary more). A chapter that alternates more than the profile is left
/// alone: there is no plain instruction for it.
fn envelope_need(report: &Report, t: &Resolved) -> Need {
    let Some(env) = t.envelope.as_ref() else { return Need::Nothing };
    let Some(series) = report.signals.get(t.signal.as_str()).and_then(|s| s.streams.get(t.stream.as_str())) else { return Need::Nothing };
    let v: Vec<f64> = series.samples.iter().filter_map(|x| x.value).collect();
    if v.is_empty() || env.sigma <= 0.0 {
        return Need::Nothing;
    }
    let seq = vec![profile::disjoint(&series.samples)];
    let ratio = if v.len() >= 2 { robust_sigma(&v).unwrap_or(0.0) } else { 0.0 }.max(0.05 * env.sigma) / env.sigma;
    let spread = ratio.ln().powi(2);
    let spike = match (env.p05, env.p95, env.spike_rate) {
        (Some(a), Some(b), Some(sp)) => profile::spike_rate(&seq, a, b).map(|s| (s - sp, ((s - sp) / 0.1).powi(2))),
        _ => None,
    };
    // Only a chapter more autocorrelated than the profile can be helped (by varying it); one
    // less so is not something a rewrite brief can ask for, so it does not decide the need.
    let ac = env.ac1.map(|ap| {
        let a = profile::ac1(&seq).unwrap_or(0.0);
        (a - ap, ((a - ap) / 0.3).powi(2))
    }).filter(|a| a.0 > 0.0);
    let worst = spread.max(spike.map_or(0.0, |s| s.1)).max(ac.map_or(0.0, |a| a.1));
    // Nothing a rewrite can fix is far enough off to be worth sending (the rest, such as a
    // chapter less autocorrelated than the profile, gets a warning instead).
    if worst <= ENVELOPE_OK {
        return Need::Nothing;
    }
    if worst == spread {
        if ratio < 1.0 { Need::Vary } else { Need::Tame }
    } else if spike.is_some_and(|s| s.1 == worst) {
        if spike.unwrap().0 > 0.0 { Need::Tame } else { Need::Vary }
    } else if ac.is_some() {
        Need::Vary
    } else {
        Need::Nothing
    }
}

/// How far the chapter's envelope is from a profile target's: the squared log ratio of the
/// spreads, the spike-rate gap in tenths and the autocorrelation gap in units of 0.3, averaged
/// over the terms both sides have. 0 for other targets.
pub fn envelope_loss(report: &Report, t: &Resolved) -> f64 {
    let Some(env) = &t.envelope else { return 0.0 };
    let Some(series) = report.signals.get(t.signal.as_str()).and_then(|s| s.streams.get(t.stream.as_str())) else { return 0.0 };
    let v: Vec<f64> = series.samples.iter().filter_map(|x| x.value).collect();
    let seq = vec![profile::disjoint(&series.samples)];
    let mut terms = Vec::new();
    // A flat chapter has no measurable spread: it is not excused, it is as far off as a spread
    // a twentieth of the profile's (about 9 squared log units). One sample has no spread either.
    if !v.is_empty() && env.sigma > 0.0 {
        let sd = if v.len() >= 2 { robust_sigma(&v).unwrap_or(0.0) } else { 0.0 };
        terms.push((sd.max(0.05 * env.sigma) / env.sigma).ln().powi(2));
    }
    if let (Some(p05), Some(p95), Some(sp)) = (env.p05, env.p95, env.spike_rate) {
        if let Some(s) = profile::spike_rate(&seq, p05, p95) {
            terms.push(((s - sp) / 0.1).powi(2));
        }
    }
    if let (Some(ap), false) = (env.ac1, v.is_empty()) {
        // Autocorrelation is undefined for a flat or too short run; count it as none.
        let a = profile::ac1(&seq).unwrap_or(0.0);
        terms.push(((a - ap) / 0.3).powi(2));
    }
    if terms.is_empty() {
        0.0
    } else {
        terms.iter().sum::<f64>() / terms.len() as f64
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct Objective {
    pub local: f64,
    /// Envelope loss of profile targets (0 without them).
    pub envelope: f64,
    pub edit: f64,
    pub total: f64,
}

fn objective(report: &Report, targets: &[Resolved], edit_cost: f64, m: &MixOptions) -> Objective {
    let mut local = 0.0;
    let mut envelope = 0.0;
    for t in targets {
        // A signal that disappears (no samples) counts as far outside its band.
        local += t.weight * target_loss(report, t).unwrap_or(100.0);
        envelope += t.weight * envelope_loss(report, t);
    }
    Objective {
        local: round(local),
        envelope: round(envelope),
        edit: round(edit_cost),
        total: round(local + m.envelope_weight * envelope + m.edit_cost_weight * edit_cost),
    }
}

// ---------------------------------------------------------------------------------------------
// Plan
// ---------------------------------------------------------------------------------------------

/// What a target asks of the paragraphs after the transforms.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Need {
    Nothing,
    /// Move every flagged paragraph this way (+1 up, -1 down).
    Move(f64),
    /// Follow the curve: each paragraph towards the curve where it sits.
    Curve,
    /// A profile target in its band but flatter than the profile: vary more.
    Vary,
    /// A profile target in its band but spikier than the profile: bring the extremes in.
    Tame,
}

#[derive(Debug, Clone, Serialize)]
pub struct Island {
    pub id: usize,
    /// Paragraph indices (inclusive) in the post-transform text.
    pub paras: [usize; 2],
    pub scene: usize,
    pub words: usize,
    /// Sum of weighted gaps (how far from target), used to rank islands.
    pub score: f64,
    /// Sent whole as part of a full-scope chunk.
    pub full: bool,
    /// Indices of the targets this island is flagged for.
    pub targets: Vec<usize>,
    /// Plain-language notes for the brief.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Batch {
    pub id: usize,
    pub islands: Vec<usize>,
    /// Read-only context paragraphs.
    pub context: Vec<usize>,
    pub rewrite_words: usize,
    /// Full scope: the previous chunk in the same scene (its rewritten tail is used as context).
    pub prev: Option<usize>,
}

pub struct Plan {
    pub preset: Preset,
    pub original: String,
    pub post: String,
    pub transforms: TransformOutput,
    pub report_original: Report,
    pub report_post: Report,
    pub targets: Vec<Resolved>,
    targets_original: Vec<Resolved>,
    monitors: Vec<Monitor>,
    /// Every target already in its band after the transforms: no LLM calls.
    pub met: bool,
    pub doc: Doc,
    pub islands: Vec<Island>,
    /// Islands dropped by max_islands.
    pub dropped: Vec<usize>,
    pub batches: Vec<Batch>,
    pub brief: String,
    pub warnings: Vec<String>,
    cfg: Config,
}

/// Limits on trimming adjectives: the count alone would take images and voice with the filler.
const ADJECTIVE_CARE: &str = "\
- When cutting adjectives, cut only filler: stock words that add no picture, such as little, great or lovely.
  - Before each cut, ask whether the line loses a picture, a feeling, a fact, a contrast or a beat. If it does, or you are unsure, leave the word in.
  - Leave comparisons and their details alone (a simile keeps its adjectives), and colours.
  - Leave deliberate emphasis alone. Even a stock word stays where the narrator leans on it: in a short line, or in the closing words a sentence builds up to.
  - Missing the adjective target is fine; losing an image or the voice is not. The other points of this brief still apply.
";

/// Whether the brief may ask for fewer adjectives for this target: moved down, varied or evened
/// out, or marked high somewhere (`pushes`: the directions its flagged paragraphs need).
fn trims_adjectives(signal: &str, need: Need, pushes: &BTreeSet<i8>) -> bool {
    signal == "orn.adj_density"
        && match need {
            Need::Nothing => false,
            Need::Move(d) => d < 0.0,
            Need::Vary => true,
            Need::Curve | Need::Tame => pushes.iter().any(|&p| p != 1),
        }
}

/// Every signal that can be a target should have advice of its own; this is the last resort.
const GENERIC_ADVICE: &str = "Adjust the prose in the requested direction.";

fn advice(signal: &str, up: bool) -> &'static str {
    match (signal, up) {
        ("sentence.length", true) => "Lengthen sentences: join short, related sentences into longer, flowing ones.",
        ("sentence.length", false) => "Shorten sentences: break long sentences into shorter ones.",
        ("sentence.contrast", true) => "Vary sentence length sharply: set short, punchy sentences against long ones.",
        ("sentence.contrast", false) => "Even out sentence lengths; avoid abrupt swings between very short and very long.",
        ("pause.density", true) => "Add more internal pauses: commas, dashes, semicolons and colons inside sentences.",
        ("pause.density", false) => "Use fewer internal pauses; let clauses run cleanly without so many commas and dashes.",
        ("pause.comma", true) => "Use more commas to pace the sentences.",
        ("pause.comma", false) => "Use fewer commas; restructure rather than stack clauses.",
        ("pause.semicolon", true) => "Use semicolons to join closely linked clauses.",
        ("pause.semicolon", false) => "Replace semicolons with full stops or conjunctions.",
        ("pause.colon", true) => "Use colons to set up reveals or lists.",
        ("pause.colon", false) => "Use fewer colons.",
        ("pause.dash", true) => "Use dashes for asides and sharp turns.",
        ("pause.dash", false) => "Use fewer dashes; fold asides into the sentence or cut them.",
        ("pause.paren", true) => "Use brackets for asides.",
        ("pause.paren", false) => "Remove bracketed asides; fold them in or cut them.",
        ("pause.ellipsis", true) => "Use ellipses for trailing or hesitant moments.",
        ("pause.ellipsis", false) => "Use fewer ellipses.",
        ("pause.span_mean", true) => "Let more words run between pauses: fewer, longer phrases.",
        ("pause.span_mean", false) => "Break long runs of words with more pauses: shorter phrases.",
        ("echo.near", false) | ("echo.exact_near", false) => {
            "Remove nearby repetition: where the same word (or the same root) recurs within a few lines, vary or cut it."
        }
        ("echo.near", true) | ("echo.exact_near", true) => "Repeat key words close together, deliberately, for rhythm and emphasis.",
        ("echo.far", false) => "Vary word choice across the passage; avoid reusing the same distinctive words.",
        ("echo.far", true) => "Bring back key words across the passage as motifs.",
        ("lex.concreteness", true) => "Make it more concrete: prefer specific, sensory nouns and verbs over abstractions.",
        ("lex.concreteness", false) => "Make it more abstract and reflective: more ideas and states, fewer physical specifics.",
        ("page.dialogue_frac", true) => "Carry more of the passage through speech where the content allows.",
        ("page.dialogue_frac", false) => "Carry more of the passage through narration.",
        ("page.para_words", true) => "Give paragraphs more room: fuller, longer paragraphs.",
        ("page.para_words", false) => "Shorter paragraphs: split long paragraphs in two (with a blank line) at natural turns.",
        ("page.dialogue_paras_per_1k", true) => "Break more speech into its own paragraphs.",
        ("page.dialogue_paras_per_1k", false) => "Fewer separate speech paragraphs.",
        ("sound.hardness", true) | ("sound.stop_frac", true) => "Harder, more percussive sound: favour words with k, t, p, b, d, g and clipped consonants.",
        ("sound.hardness", false) | ("sound.stop_frac", false) => {
            "Softer, more fluid sound: favour words with l, m, n, r, w and fewer hard stops (k, t, p, b, d, g)."
        }
        ("sound.fric_frac", true) => "More breathy, rushing sound: favour f, v, th, s, z, sh, h.",
        ("sound.fric_frac", false) => "Less breathy sound: fewer f, v, th, s, z, sh, h sounds.",
        ("sound.sonorant_frac", true) => "More resonant, flowing sound: favour l, m, n, r, w, y.",
        ("sound.sonorant_frac", false) => "Less liquid sound: fewer l, m, n, r, w sounds.",
        ("sound.sibilant_frac", true) => "More hiss: favour s, z, sh sounds.",
        ("sound.sibilant_frac", false) => "Less hiss: fewer s, z, sh sounds.",
        ("sound.assonance", true) => "Echo stressed vowel sounds between nearby words (internal near-rhyme).",
        ("sound.assonance", false) => "Reduce repeated stressed vowel sounds among nearby words.",
        ("sound.assonance_same_word", true) => "Repeat words close together for an incantatory effect.",
        ("sound.assonance_same_word", false) => "Avoid repeating the same word within a few words.",
        ("sound.alliteration", true) | ("sound.alliteration_initial", true) => {
            "Add alliteration: let nearby stressed syllables start with the same consonant sound."
        }
        ("sound.alliteration", false) | ("sound.alliteration_initial", false) => "Reduce alliteration among nearby words.",
        ("sound.consonance", true) => "Let nearby words end on the same consonant sounds.",
        ("sound.consonance", false) => "Vary the final consonants of nearby words.",
        ("word.syllables_mean", true) => "Use longer, more Latinate words where they fit.",
        ("word.syllables_mean", false) => "Prefer short, plain words over long Latinate ones.",
        ("word.mono_frac", true) => "Use more one-syllable words.",
        ("word.mono_frac", false) => "Use fewer one-syllable words; more varied word lengths.",
        ("stress.npvi", false) => "Even out the rhythm: space the stressed syllables more regularly, so the sentences fall into a steadier beat.",
        ("stress.npvi", true) => "Break up the rhythm: vary the spacing of stressed syllables, so the prose does not fall into a beat.",
        ("stress.ac2", true) => "Lean towards a da-DUM da-DUM rhythm, alternating light and stressed syllables.",
        ("stress.ac2", false) => "Avoid a sing-song da-DUM da-DUM rhythm; vary the stress pattern.",
        ("stress.ac3", true) => "Lean towards a rolling DUM-da-da rhythm (two light syllables between stresses).",
        ("stress.ac3", false) => "Avoid a rolling DUM-da-da rhythm; vary the stress pattern.",
        ("orn.adj_density", true) => "Use more adjectives where they sharpen a picture.",
        ("orn.adj_density", false) => "Use fewer adjectives, by cutting filler.",
        ("orn.adv_density", true) => "Use more adverbs where they add something the verb does not.",
        ("orn.adv_density", false) => "Use fewer adverbs: cut the ones that add nothing, starting with intensifiers and hedges.",
        ("orn.manner_adv_density", true) => "Use more -ly adverbs of manner where they add something the verb does not.",
        ("orn.manner_adv_density", false) => "Use fewer -ly adverbs of manner: cut the ones the verb already implies.",
        ("syntax.pos_parallel", true) => "Give neighbouring sentences a more similar grammatical shape.",
        ("syntax.pos_parallel", false) => "Vary the grammatical shape of neighbouring sentences.",
        ("echo.anaphora", true) => "Let some neighbouring sentences open with the same words, deliberately.",
        ("echo.anaphora", false) => "Avoid opening neighbouring sentences with the same words.",
        ("echo.epistrophe", true) => "Let some neighbouring sentences close on the same words, deliberately.",
        ("echo.epistrophe", false) => "Avoid closing neighbouring sentences on the same words.",
        _ => GENERIC_ADVICE,
    }
}

/// Signal prefixes never used as collateral-drift monitors (experimental, unvalidated).
const NOT_MONITORED: [&str; 4] = ["stress.", "syntax.depth", "syntax.subord_frac", "syntax.root_pos"];

/// A short plain name for a signal, for the brief and the notes.
fn label(signal: &str) -> String {
    match signal {
        "sound.stop_frac" => "the share of stop consonants (p, b, t, d, k, g)",
        "sound.fric_frac" => "the share of fricatives (f, v, th, s, z, sh)",
        "sound.sonorant_frac" => "the share of soft consonants (l, r, m, n, w, y)",
        "sound.sibilant_frac" => "the amount of hiss (s, z, sh)",
        "sound.hardness" => "consonant hardness",
        "sound.assonance" => "vowel echo (assonance)",
        "sound.assonance_same_word" => "vowel echo from repeated words",
        "sound.alliteration" => "alliteration on stressed syllables",
        "sound.alliteration_initial" => "word-initial alliteration",
        "sound.consonance" => "repeated final consonants (consonance)",
        "word.syllables_mean" => "syllables per word",
        "word.mono_frac" => "the share of one-syllable words",
        "stress.npvi" => "the unevenness of the gaps between stressed syllables",
        "stress.ac2" => "the strength of a two-syllable beat",
        "stress.ac3" => "the strength of a three-syllable beat",
        "sentence.length" => "sentence length (words)",
        "sentence.contrast" => "the change in length between neighbouring sentences",
        "pause.density" => "pauses per 100 words",
        "pause.comma" => "commas per 100 words",
        "pause.semicolon" => "semicolons per 100 words",
        "pause.colon" => "colons per 100 words",
        "pause.dash" => "dashes per 100 words",
        "pause.paren" => "brackets per 100 words",
        "pause.ellipsis" => "ellipses per 100 words",
        "pause.span_mean" => "words between pauses",
        "echo.near" => "nearby repetition of word stems",
        "echo.far" => "long-range word repetition",
        "echo.exact_near" => "nearby repetition of exact words",
        "lex.concreteness" => "concreteness of vocabulary (1–5)",
        "page.dialogue_frac" => "the share of text in dialogue",
        "page.para_words" => "paragraph length (words)",
        "page.dialogue_paras_per_1k" => "dialogue paragraphs per 1,000 words",
        "orn.adj_density" => "adjectives per 100 content words",
        "orn.adv_density" => "adverbs per 100 content words",
        "orn.manner_adv_density" => "-ly adverbs of manner per 100 content words",
        "syntax.pos_parallel" => "the likeness in shape of neighbouring sentences",
        "echo.anaphora" => "repeated sentence openings",
        "echo.epistrophe" => "repeated sentence endings",
        other => other,
    }
    .to_string()
}

/// "¶3, ¶5–7" from sorted 0-based paragraph indices.
fn para_ranges(paras: &[usize]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < paras.len() {
        let mut j = i;
        while j + 1 < paras.len() && paras[j + 1] == paras[j] + 1 {
            j += 1;
        }
        out.push(if j > i { format!("¶{}–{}", paras[i] + 1, paras[j] + 1) } else { format!("¶{}", paras[i] + 1) });
        i = j + 1;
    }
    out.join(", ")
}

fn fmt_num(x: f64) -> String {
    if x.abs() >= 10.0 {
        format!("{x:.0}")
    } else if x.abs() >= 1.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.2}")
    }
}

/// Is the paragraph a list item or quotation block (not ordinary prose)?
fn structural(text: &str, span: (usize, usize)) -> bool {
    let t = text[span.0..span.1].trim_start();
    t.starts_with('>') || t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ")
}

/// Plan a one-shot mix: transforms, re-analysis, targets, flagged paragraphs, islands, batches.
pub fn plan(src: &str, lex: &Lexicon, cfg: &Config, preset: &Preset) -> Result<Plan, String> {
    plan_with(src, lex, cfg, preset, &BTreeMap::new())
}

/// Sort curve points by position; two at the same place must agree, and are merged.
fn coalesce(mut pts: Vec<[f64; 2]>, sigma: f64) -> Result<Vec<[f64; 2]>, String> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut merged: Vec<[f64; 2]> = Vec::new();
    for p in pts {
        match merged.last() {
            Some(q) if (q[0] - p[0]).abs() < 1e-9 => {
                if (q[1] - p[1]).abs() > 1e-9 * sigma.max(1.0) {
                    return Err(format!("two curve points fall at the same place ({:.3} of the chapter) with different deltas", p[0]));
                }
            }
            _ => merged.push(p),
        }
    }
    Ok(merged)
}

/// Where a curve point falls, as a fraction of the transformed chapter. Paragraph and scene
/// points name the original's paragraphs and scenes; their positions are carried through the
/// transforms' edits, so a transform that shortens scene 1 does not move scene 2's point.
fn at_frac(at: &str, doc: &Doc, transforms: &TransformOutput) -> Result<f64, String> {
    let post_len = transforms.text.len().max(1) as f64;
    let start = match parse_at(at)? {
        At::Frac(f) => return Ok(f),
        At::Para(n) => doc.paragraphs.get(n - 1).ok_or_else(|| format!("curve point {at}: the chapter has {} paragraphs", doc.paragraphs.len()))?.span.0,
        At::Scene(n) => doc.paragraphs.iter().find(|p| p.scene == n - 1).ok_or_else(|| format!("curve point {at}: the chapter has no scene {n}"))?.span.0,
    };
    Ok(map_through(start, transforms) as f64 / post_len)
}

/// A byte position in the original, carried through each transform rule's edits in turn. A
/// position inside an edited stretch goes to the stretch's start.
fn map_through(pos: usize, transforms: &TransformOutput) -> usize {
    let mut pos = pos as i64;
    for rule in &transforms.rules {
        let mut shift = 0i64;
        let mut inside = None;
        for e in &rule.edits {
            let (a, b) = (e.span[0] as i64, e.span[1] as i64);
            if b <= pos {
                shift += e.after.len() as i64 - (b - a);
            } else if a < pos && pos < b {
                inside = Some(a + shift);
            }
        }
        pos = inside.unwrap_or(pos + shift).max(0);
    }
    pos as usize
}

/// As [`plan`], with the profiles that profile targets name (by name), loaded by the caller.
pub fn plan_with(src: &str, lex: &Lexicon, cfg: &Config, preset: &Preset, profiles: &BTreeMap<String, Profile>) -> Result<Plan, String> {
    plan_inner(src, lex, cfg, preset, profiles, true)
}

/// The plan, checking the provider settings only when a model will be called (`llm`).
pub(crate) fn plan_inner(src: &str, lex: &Lexicon, cfg: &Config, preset: &Preset, profiles: &BTreeMap<String, Profile>, llm: bool) -> Result<Plan, String> {
    preset.validate(llm)?;
    // Profile statistics may come from another program (a patch set): only finite, in-range
    // figures are scored.
    for (name, p) in profiles {
        for (sig, streams) in &p.signals {
            for (st, x) in streams {
                let finite = [x.median, x.mad, x.p05, x.p25, x.p50, x.p75, x.p95, x.mean, x.sd].iter().flatten().all(|v| v.is_finite() && v.abs() < 1e12);
                let rate_ok = x.spike_rate.is_none_or(|r| (0.0..=1.0).contains(&r));
                let ac_ok = x.ac1.is_none_or(|r| (-1.0..=1.0).contains(&r));
                if !finite || !rate_ok || !ac_ok || x.chapter_medians.iter().any(|v| !v.is_finite()) {
                    return Err(format!("profile '{name}': the statistics for {sig} ({st}) are out of range"));
                }
            }
        }
    }
    let mut cfg = cfg.clone();
    cfg.include_samples = true;
    cfg.signals = Vec::new();
    cfg.streams = vec![Stream::All, Stream::Narration, Stream::Dialogue];
    let report_original = analyze(src, lex, &cfg)?;
    let transforms = transform::run(src, lex, &preset.transforms, cfg.quote_style)?;
    let post = transforms.text.clone();
    let report_post = analyze(&post, lex, &cfg)?;
    let mut warnings = Vec::new();

    // Freeze the targets against the original.
    let mut targets: Vec<Resolved> = Vec::new();
    let odoc = text::parse(src, cfg.quote_style);
    let config_hash = crate::lexicon::short_hash(&cfg.analysis_key());
    for t in &preset.targets {
        let what = format!("target '{}' ({})", t.signal, t.stream.as_str());
        let v = values(&report_original, &t.signal, t.stream);
        let original = location(&report_original, &t.signal, t.stream).ok_or_else(|| format!("{what}: no samples in this chapter"))?;
        let own_sigma = || robust_sigma(&v).ok_or_else(|| format!("{what}: the signal does not vary in this chapter"));
        let tol_of = |sigma: f64| (t.tolerance * sigma, t.tolerance * sigma);
        let mut orig_pts: Vec<[f64; 2]> = Vec::new();
        let untransformed = TransformOutput { text: src.to_string(), rules: Vec::new() };
        let (delta, sigma, center, curve, envelope, (lo, hi)) = match t.kind {
            TargetKind::Relative => {
                let sigma = own_sigma()?;
                (t.delta, sigma, original + t.delta * sigma, Vec::new(), None, tol_of(sigma))
            }
            TargetKind::Profile => {
                let name = t.profile.clone().unwrap_or_default();
                let prof = profiles.get(&name).ok_or_else(|| format!("{what}: profile '{name}' is not loaded"))?;
                if prof.schema != profile::PROFILE_SCHEMA {
                    return Err(format!("{what}: profile '{name}' has schema '{}', not '{}'; rebuild it", prof.schema, profile::PROFILE_SCHEMA));
                }
                if prof.config_hash != config_hash {
                    return Err(format!("{what}: profile '{name}' was built with configuration {} but this run uses {config_hash}; use the same deck.toml", prof.config_hash));
                }
                if crate::catalogue::meta(&t.signal).is_some_and(|m| m.needs == "pos") && prof.pos_model != lex.hashes.pos {
                    return Err(format!("{what}: profile '{name}' was tagged with a different POS model (or none); rebuild it with this one"));
                }
                match &prof.assets {
                    Some(a) => {
                        let h = &lex.hashes;
                        let differ: Vec<&str> = [
                            ("the pronouncing dictionary", a.cmudict == h.cmudict),
                            ("the concreteness ratings", a.concreteness == h.concreteness),
                            ("the pronunciation overrides", a.pronounce == h.pronounce),
                            ("the project names", a.names == h.names),
                            ("the stoplist", a.stoplist == h.stoplist),
                        ]
                        .into_iter()
                        .filter(|(_, same)| !same)
                        .map(|(n, _)| n)
                        .collect();
                        if !differ.is_empty() {
                            return Err(format!("{what}: profile '{name}' was measured with different {}; rebuild it with these", differ.join(", ")));
                        }
                    }
                    None => {
                        let w = format!("profile '{name}' does not record which dictionaries measured it (an older profile): rebuild it to have that checked");
                        if !warnings.contains(&w) {
                            warnings.push(w);
                        }
                    }
                }
                let st = prof.signals.get(&t.signal).and_then(|m| m.get(t.stream.as_str())).ok_or_else(|| format!("{what}: profile '{name}' has no figures for it"))?;
                // The chapter's location is the mean of its windows, so the profile's centre is
                // the mean of its windows too (not the median, which a skewed signal sits apart
                // from).
                let center = st.mean.or(st.median).ok_or_else(|| format!("{what}: profile '{name}' has no samples for it"))?;
                let noise = 1e-9 * center.abs().max(1.0);
                let psigma = st.mad.map(|m| MAD_SCALE * m).filter(|s| *s > noise).or(st.sd.filter(|s| *s > noise)).ok_or_else(|| format!("{what}: the signal does not vary in profile '{name}'"))?;
                if !(psigma.is_finite() && psigma > 1e-9 * center.abs().max(1.0)) {
                    return Err(format!("{what}: the signal does not vary in profile '{name}'"));
                }
                // With envelope_weight = 0 the envelope is neither scored nor required.
                let envelope = (preset.mix.envelope_weight > 0.0).then_some(Envelope { sigma: psigma, p05: st.p05, p95: st.p95, spike_rate: st.spike_rate, ac1: st.ac1 });
                // The band is the profile's middle half (p25–p75, spec §8.2), stretched to hold
                // the centre when a skewed signal puts its mean outside it (or its quartiles are
                // equal, as with a signal that is usually zero).
                // Each side is at least half the tolerance times the profile's spread, so a centre
                // stretched to the band's edge still has room on that side.
                let floor = 0.5 * t.tolerance * psigma;
                let band = match (st.p25, st.p75) {
                    (Some(a), Some(b)) if b >= a => ((center - a.min(center)).max(floor), (b.max(center) - center).max(floor)),
                    _ => tol_of(psigma),
                };
                ((center - original) / psigma, psigma, center, Vec::new(), envelope, band)
            }
            TargetKind::Curve => {
                let sigma = own_sigma()?;
                let mut pts: Vec<[f64; 2]> = Vec::new();
                for pt in &t.points {
                    pts.push([at_frac(&pt.at, &odoc, &transforms).map_err(|e| format!("{what}: {e}"))?, original + pt.delta * sigma]);
                    orig_pts.push([at_frac(&pt.at, &odoc, &untransformed).map_err(|e| format!("{what}: {e}"))?, original + pt.delta * sigma]);
                }
                let merged = coalesce(pts, sigma).map_err(|e| format!("{what}: {e}"))?;
                orig_pts = coalesce(std::mem::take(&mut orig_pts), sigma).map_err(|e| format!("{what}: {e}"))?;
                (0.0, sigma, original, merged, None, tol_of(sigma))
            }
        };
        if !(sigma.is_finite() && sigma > 0.0) {
            return Err(format!("{what}: the signal does not vary enough to set a target"));
        }
        if !(center.is_finite() && lo.is_finite() && hi.is_finite() && curve.iter().all(|c| c[0].is_finite() && c[1].is_finite())) {
            return Err(format!("{what}: the target works out to a value that is not a finite number"));
        }
        let band = if curve.is_empty() {
            [center - lo, center + hi]
        } else {
            let a = curve.iter().map(|c| c[1]).fold(f64::INFINITY, f64::min);
            let b = curve.iter().map(|c| c[1]).fold(f64::NEG_INFINITY, f64::max);
            [a - lo, b + hi]
        };
        targets.push(Resolved {
            signal: t.signal.clone(),
            stream: t.stream,
            kind: t.kind,
            delta,
            weight: t.weight,
            tolerance: t.tolerance,
            sigma,
            original,
            center,
            lo,
            hi,
            band,
            profile: t.profile.clone(),
            curve,
            envelope,
            covered: Vec::new(),
            curve_original: orig_pts,
            post_dir: 0.0,
        });
    }
    // Judged after the transforms: which tenths of the chapter a curve can be measured in, and
    // which way a profile target still has to move.
    for t in &mut targets {
        if t.is_curve() {
            t.covered = tenths_touched(&report_post, t).unwrap_or_default();
        }
        if !t.is_curve() {
            if let Some(x) = location(&report_post, &t.signal, t.stream) {
                if outside(x, t) > 0.0 {
                    t.post_dir = (t.center - x).signum();
                }
            }
        }
    }
    let target_keys: BTreeSet<(String, Stream)> = targets.iter().map(|t| (t.signal.clone(), t.stream)).collect();
    let mut monitors = Vec::new();
    for (id, sig) in &report_original.signals {
        for stream in [Stream::All, Stream::Narration, Stream::Dialogue] {
            if !sig.streams.contains_key(stream.as_str()) || target_keys.contains(&(id.to_string(), stream)) {
                continue;
            }
            // Measures added in P4 are unvalidated experiments: they never veto a rewrite.
            if NOT_MONITORED.iter().any(|p| id.starts_with(p)) {
                continue;
            }
            let v = values(&report_original, id, stream);
            if let (Some(c), Some(s)) = (location(&report_original, id, stream), robust_sigma(&v)) {
                monitors.push(Monitor { signal: id.to_string(), stream, center: c, sigma: s });
            }
        }
    }
    // The same targets as they apply to the original text, for scoring it.
    let targets_original: Vec<Resolved> = targets
        .iter()
        .map(|t| {
            let mut o = t.clone();
            if o.is_curve() {
                o.curve = o.curve_original.clone();
                o.covered = tenths_touched(&report_original, &o).unwrap_or_default();
            }
            o
        })
        .collect();
    let met = targets.iter().all(|t| target_met(&report_post, t));

    // Flag paragraphs.
    let doc = text::parse(&post, cfg.quote_style);
    let m = &preset.mix;
    let np = doc.paragraphs.len();
    // What each target asks of the paragraphs.
    let needs: Vec<Need> = targets
        .iter()
        .map(|t| match t.kind {
            TargetKind::Curve if target_met(&report_post, t) => Need::Nothing,
            TargetKind::Curve => Need::Curve,
            TargetKind::Relative if t.dir() != 0.0 => Need::Move(t.dir()),
            TargetKind::Relative => Need::Nothing,
            TargetKind::Profile if target_met(&report_post, t) => Need::Nothing,
            TargetKind::Profile if t.post_dir != 0.0 => Need::Move(t.post_dir),
            // In the band, but its envelope is off: plan for the part that is off.
            TargetKind::Profile => envelope_need(&report_post, t),
        })
        .collect();
    let curve_bins_post: BTreeMap<usize, Bins> = targets.iter().enumerate().filter(|(_, t)| t.is_curve()).filter_map(|(i, t)| curve_bins(&report_post, t).map(|b| (i, b))).collect();
    // Candidates for "vary more", by target: (paragraph, distance from the centre in sigmas).
    let mut vary_pool: BTreeMap<usize, Vec<(usize, f64)>> = BTreeMap::new();
    let mut tame_pool: BTreeMap<usize, Vec<(usize, f64)>> = BTreeMap::new();
    // Per paragraph: (target, weighted gap, push: +1 up, -1 down, 0 vary more, 2 even out).
    let mut flags: Vec<Vec<(usize, f64, i8)>> = vec![Vec::new(); np];
    let post_len = post.len().max(1) as f64;
    if !met {
        for (ti, t) in targets.iter().enumerate() {
            if needs[ti] == Need::Nothing {
                continue;
            }
            for (pi, p) in doc.paragraphs.iter().enumerate() {
                let words = p.words.1 - p.words.0;
                let narration = words - p.dialogue_words;
                if words < m.min_para_words || (!m.rewrite_dialogue && narration < 5) || structural(&post, p.span) {
                    continue;
                }
                let (v, _) = local(&report_post, &t.signal, t.stream, p.span.0, p.span.1);
                let Some(v) = v else { continue };
                let mid = (p.span.0 + p.span.1) as f64 / 2.0 / post_len;
                let c = t.center_at(mid);
                let gap = outside_at(v, c, t);
                let push = |up: bool| if up { 1 } else { -1 };
                match needs[ti] {
                    // A curve is judged by tenths of the chapter: only a paragraph in a tenth that
                    // is off the curve is flagged, the way its tenth must move, and only if the
                    // paragraph itself is on the wrong side.
                    Need::Curve => {
                        if let Some((up, down)) = curve_bins_post.get(&ti).and_then(|b| curve_push(&report_post, t, b, p.span.0, p.span.1)) {
                            // A paragraph that straddles stretches can need both ways: say so
                            // unless one side is minor.
                            let major = up.max(down);
                            if up > 0.0 && up >= 0.5 * major {
                                flags[pi].push((ti, up * t.weight, 1));
                            }
                            if down > 0.0 && down >= 0.5 * major {
                                flags[pi].push((ti, down * t.weight, -1));
                            }
                        }
                    }
                    Need::Move(d) if gap > 0.0 && (c - v) * d > 0.0 => flags[pi].push((ti, gap * t.weight, push(d > 0.0))),
                    // Too even: the paragraphs sitting in the band are candidates to vary; the most
                    // even of them are chosen below.
                    Need::Vary if gap == 0.0 => {
                        // The flattest paragraphs first: the smallest spread of their own samples.
                        let own = sample_values(&report_post, t, p.span.0, p.span.1);
                        let flat = if own.len() >= 2 { robust_sigma(&own).unwrap_or(0.0) / t.sigma } else { (v - c).abs() / t.sigma };
                        vary_pool.entry(ti).or_default().push((pi, flat));
                    }
                    // Too spiky: the paragraphs beyond the profile's usual range come back.
                    Need::Tame => {
                        // Any of the paragraph's own samples beyond the profile's usual range, not just
                        // its average: a paragraph can swing both ways and average out.
                        let env = t.envelope.as_ref().expect("profile targets have an envelope to tame");
                        let (lo, hi) = (env.p05.unwrap_or(t.center - 2.0 * t.sigma), env.p95.unwrap_or(t.center + 2.0 * t.sigma));
                        let own = sample_values(&report_post, t, p.span.0, p.span.1);
                        let below: f64 = own.iter().filter(|&&x| x < lo).map(|x| (lo - x) / t.sigma).sum();
                        let above: f64 = own.iter().filter(|&&x| x > hi).map(|x| (x - hi) / t.sigma).sum();
                        if below > 0.0 || above > 0.0 {
                            flags[pi].push((ti, below.max(above) * t.weight, if below > above { 1 } else { -1 }));
                        } else if let Some(sp) = (own.len() >= 2).then(|| robust_sigma(&own)).flatten() {
                            // Wide, but no single value beyond the usual range: the most spread
                            // paragraphs are candidates (used below only if nothing is beyond it),
                            // asked to even out.
                            tame_pool.entry(ti).or_default().push((pi, sp / t.sigma));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // "Vary more" goes to at most VARY_SHARE of the candidates, the most even first, spread
    // through the chapter rather than rewriting all of it.
    // "Vary more" goes to the flattest paragraphs, "even out" to the most spread; at most
    // VARY_SHARE of the candidates (at least one), spread through the chapter.
    for (pools, push, flattest) in [(vary_pool, 0i8, true), (tame_pool, 2i8, false)] {
        for (ti, pool) in pools {
            let t = &targets[ti];
            if push == 2 && flags.iter().flatten().any(|f| f.0 == ti) {
                continue;
            }
            for pi in pick_spread(pool, flattest) {
                flags[pi].push((ti, 0.5 * t.weight, push));
            }
        }
    }
    for (ti, t) in targets.iter().enumerate() {
        if !met && !target_met(&report_post, t) && !flags.iter().flatten().any(|f| f.0 == ti) {
            warnings.push(format!("{} ({}) is not met, but no paragraph is clearly the place to change it; nothing is sent for it", label(&t.signal), t.stream.as_str()));
        }
    }

    // Islands: contiguous runs of flagged paragraphs within a scene; whole scenes in full scope.
    let mut islands: Vec<Island> = Vec::new();
    let para_words = |pi: usize| doc.paragraphs[pi].words.1 - doc.paragraphs[pi].words.0;
    let mk = |paras: [usize; 2], full: bool, flags: &Vec<Vec<(usize, f64, i8)>>| -> Island {
        let mut tset = BTreeSet::new();
        let mut score = 0.0;
        let mut by_target: BTreeMap<(usize, i8), Vec<usize>> = BTreeMap::new();
        for (pi, flagged) in flags.iter().enumerate().take(paras[1] + 1).skip(paras[0]) {
            for &(ti, g, up) in flagged {
                tset.insert(ti);
                score += g;
                by_target.entry((ti, up)).or_default().push(pi);
            }
        }
        let notes = by_target
            .iter()
            .map(|(&(ti, up), ps)| {
                let t = &targets[ti];
                let stream = if t.stream == Stream::All { String::new() } else { format!(" in the {}", t.stream.as_str()) };
                format!("{}: {}{stream} is {}", para_ranges(ps), label(&t.signal), match up {
                    1 => "low",
                    -1 => "high",
                    2 => "too uneven",
                    _ => "too even",
                })
            })
            .collect();
        Island {
            id: 0,
            paras,
            scene: doc.paragraphs[paras[0]].scene,
            words: (paras[0]..=paras[1]).map(para_words).sum(),
            score: round(score),
            full,
            targets: tset.into_iter().collect(),
            notes,
        }
    };
    if !met {
        let scenes = doc.paragraphs.last().map_or(0, |p| p.scene + 1);
        for sc in 0..scenes {
            let ps: Vec<usize> = (0..np).filter(|&i| doc.paragraphs[i].scene == sc).collect();
            if ps.is_empty() {
                continue;
            }
            let total: usize = ps.iter().map(|&i| para_words(i)).sum();
            let flagged: usize = ps.iter().filter(|&&i| !flags[i].is_empty()).map(|&i| para_words(i)).sum();
            if flagged == 0 {
                continue;
            }
            // "Vary more" alone never sends a whole scene: it is spread out on purpose.
            let directed: usize = ps.iter().filter(|&&i| flags[i].iter().any(|f| f.2 == 1 || f.2 == -1)).map(|&i| para_words(i)).sum();
            let full = m.scope == Scope::Full || directed as f64 > m.auto_full_frac * total as f64;
            if full {
                // Chunks of about chunk_words, at paragraph boundaries.
                let mut start = ps[0];
                let mut acc = 0;
                for &pi in &ps {
                    if acc > 0 && acc + para_words(pi) > m.chunk_words {
                        islands.push(mk([start, pi - 1], true, &flags));
                        start = pi;
                        acc = 0;
                    }
                    acc += para_words(pi);
                }
                islands.push(mk([start, *ps.last().unwrap()], true, &flags));
            } else {
                let mut run: Option<[usize; 2]> = None;
                for &pi in &ps {
                    if flags[pi].is_empty() {
                        if let Some(r) = run.take() {
                            islands.push(mk(r, false, &flags));
                        }
                    } else {
                        run = Some(match run {
                            Some([a, _]) => [a, pi],
                            None => [pi, pi],
                        });
                    }
                }
                if let Some(r) = run {
                    islands.push(mk(r, false, &flags));
                }
            }
        }
    }
    for (i, isl) in islands.iter_mut().enumerate() {
        isl.id = i;
    }
    // Spend only on the worst islands.
    let mut dropped = Vec::new();
    if m.max_islands > 0 && islands.len() > m.max_islands {
        let mut order: Vec<usize> = (0..islands.len()).collect();
        order.sort_by(|&a, &b| islands[b].score.total_cmp(&islands[a].score).then(a.cmp(&b)));
        dropped = order[m.max_islands..].to_vec();
        dropped.sort();
    }

    // Batches.
    let mut batches: Vec<Batch> = Vec::new();
    let in_island = |pi: usize| islands.iter().any(|i| i.paras[0] <= pi && pi <= i.paras[1]);
    let mut cur: Option<Batch> = None;
    let mut last_full_in_scene: BTreeMap<usize, usize> = BTreeMap::new();
    for isl in islands.iter().filter(|i| !dropped.contains(&i.id)) {
        if isl.full {
            if let Some(b) = cur.take() {
                batches.push(b);
            }
            let id = batches.len();
            let prev = last_full_in_scene.get(&isl.scene).copied();
            let context: Vec<usize> = (isl.paras[0].saturating_sub(m.context_before)..isl.paras[0])
                .filter(|&pi| doc.paragraphs[pi].scene == isl.scene)
                .collect();
            batches.push(Batch { id, islands: vec![isl.id], context, rewrite_words: isl.words, prev });
            last_full_in_scene.insert(isl.scene, id);
            continue;
        }
        let fits = cur.as_ref().is_some_and(|b| {
            b.rewrite_words + isl.words <= m.batch_words && islands[*b.islands.last().unwrap()].scene == isl.scene
        });
        if !fits {
            if let Some(b) = cur.take() {
                batches.push(b);
            }
            cur = Some(Batch { id: 0, islands: Vec::new(), context: Vec::new(), rewrite_words: 0, prev: None });
        }
        let b = cur.as_mut().unwrap();
        b.islands.push(isl.id);
        b.rewrite_words += isl.words;
    }
    if let Some(b) = cur.take() {
        batches.push(b);
    }
    for (i, b) in batches.iter_mut().enumerate() {
        b.id = i;
        if b.prev.is_none() && !islands[b.islands[0]].full {
            let mut ctx = BTreeSet::new();
            for &ii in &b.islands {
                let isl = &islands[ii];
                for pi in isl.paras[0].saturating_sub(m.context_before)..isl.paras[0] {
                    ctx.insert(pi);
                }
                for pi in isl.paras[1] + 1..(isl.paras[1] + 1 + m.context_after).min(np) {
                    ctx.insert(pi);
                }
            }
            b.context = ctx.into_iter().filter(|&pi| !in_island(pi) && doc.paragraphs[pi].scene == islands[b.islands[0]].scene).collect();
        }
    }

    // The brief.
    let mut brief = String::new();
    let mut adjective_care = false;
    for (ti, t) in targets.iter().enumerate() {
        let stream = if t.stream == Stream::All { String::new() } else { format!(" (in the {})", t.stream.as_str()) };
        let pushes: BTreeSet<i8> = flags.iter().flatten().filter(|f| f.0 == ti).map(|f| f.2).collect();
        adjective_care |= trims_adjectives(&t.signal, needs[ti], &pushes);
        match needs[ti] {
            Need::Nothing => continue,
            Need::Curve => {
                // Only the directions some flagged paragraph needs.
                if pushes.is_empty() {
                    continue;
                }
                brief.push_str(&format!("- {} varies along the chapter{stream}, so the direction depends on the passage (see where the gaps are):\n", label(&t.signal)));
                for up in pushes.into_iter().rev() {
                    brief.push_str(&format!("  - where it is marked {}: {}\n", if up > 0 { "low" } else { "high" }, advice(&t.signal, up > 0)));
                }
                continue;
            }
            Need::Vary => {
                brief.push_str(&format!("- {} is too even{stream}: let it vary more from passage to passage, some higher and some lower, as in the reference prose. Where it is marked too even, change it in whichever direction suits the passage.\n", label(&t.signal)));
                continue;
            }
            Need::Tame => {
                if pushes.is_empty() {
                    continue;
                }
                brief.push_str(&format!("- {} swings too far in places{stream}: bring the most extreme passages back towards the usual range.\n", label(&t.signal)));
                for up in pushes.into_iter().rev() {
                    if up == 2 {
                        brief.push_str("  - where it is marked too uneven: make it steadier within the passage, nearer its middle.\n");
                    } else {
                        brief.push_str(&format!("  - where it is marked {}: {}\n", if up > 0 { "low" } else { "high" }, advice(&t.signal, up > 0)));
                    }
                }
                continue;
            }
            Need::Move(_) => {}
        }
        let now = location(&report_post, &t.signal, t.stream).unwrap_or(t.original);
        let aim = if trims_adjectives(&t.signal, needs[ti], &pushes) {
            // A wide spread can put the target below zero, which no cut can reach.
            if t.center > 0.0 {
                format!("the target is about {}, if cutting filler alone gets there", fmt_num(t.center))
            } else {
                "cut what filler there is".to_string()
            }
        } else if t.kind == TargetKind::Profile { format!("aim for about {} (the profile's typical value)", fmt_num(t.center)) } else { format!("aim for about {}", fmt_num(t.center)) };
        brief.push_str(&format!("- {}{} Measured: {} averages about {} now; {aim}.\n", advice(&t.signal, t.dir() > 0.0), stream, label(&t.signal), fmt_num(now)));
    }
    if targets.iter().any(|t| t.envelope.is_some()) {
        brief.push_str("- Keep the natural variation: do not even everything out to the average; strong passages may stay strong.\n");
    }
    if adjective_care {
        brief.push_str(ADJECTIVE_CARE);
    }
    if targets.iter().any(|t| t.signal.starts_with("sound.") || t.signal.starts_with("word.") || t.signal.starts_with("stress.")) {
        warnings.push("sound, rhythm and word-weight targets are hard for a model to hit by instruction; expect more reverts".into());
    }
    Ok(Plan {
        preset: preset.clone(),
        original: src.to_string(),
        post,
        transforms,
        report_original,
        report_post,
        targets,
        targets_original,
        monitors,
        met,
        doc,
        islands,
        dropped,
        batches,
        brief,
        warnings,
        cfg,
    })
}

// ---------------------------------------------------------------------------------------------
// Prompts
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct Prompt {
    pub batch: usize,
    pub system: String,
    pub user: String,
    /// Paragraph ids (1-based) the reply must contain.
    pub ids: Vec<usize>,
    pub est_in_tokens: usize,
    pub est_out_tokens: usize,
}

pub const SYSTEM: &str = "You are a meticulous fiction line editor. You revise prose to change how it sounds and flows while keeping its meaning: the same events in the same order, the same facts, names and numbers, the same point of view, tense and voice. You never summarise, add events, or drop details. You reply only in the requested format.";

/// Estimated tokens for a piece of text (about four characters a token).
pub fn est_tokens(s: &str) -> usize {
    s.chars().count().div_ceil(4)
}

impl Plan {
    fn para_text(&self, pi: usize) -> &str {
        let (a, b) = self.doc.paragraphs[pi].span;
        &self.post[a..b]
    }

    /// Render a batch's prompt. `rewritten` holds already-rewritten paragraph text (1-based ids),
    /// used as context for full-scope chunks. `reasons` adds repair notes per island.
    pub fn render(&self, batch: usize, rewritten: &BTreeMap<usize, String>, reasons: &BTreeMap<usize, Vec<String>>) -> Prompt {
        self.render_batch(&self.batches[batch], rewritten, reasons)
    }

    /// Batches for a repair round: the original batches restricted to the given islands.
    pub fn repair_batches(&self, islands: &[usize]) -> Vec<Batch> {
        self.batches
            .iter()
            .filter_map(|b| {
                let isl: Vec<usize> = b.islands.iter().copied().filter(|i| islands.contains(i)).collect();
                if isl.is_empty() {
                    return None;
                }
                let words = isl.iter().map(|&i| self.islands[i].words).sum();
                Some(Batch { id: b.id, islands: isl, context: b.context.clone(), rewrite_words: words, prev: None })
            })
            .collect()
    }

    pub fn render_batch(&self, b: &Batch, rewritten: &BTreeMap<usize, String>, reasons: &BTreeMap<usize, Vec<String>>) -> Prompt {
        let batch = b.id;
        let m = &self.preset.mix;
        let mut u = String::from("Revise the paragraphs inside <rewrite> according to the brief.\n\n<brief>\n");
        u.push_str(&self.brief);
        u.push_str("Constraints:\n- Keep every name, number and fact, and who does what, in the same order.\n");
        u.push_str("- Keep the point of view, tense and the author's voice.\n");
        if !m.rewrite_dialogue {
            u.push_str("- Do not change any words inside quotation marks. Revise only the narration around them.\n");
        }
        u.push_str("- Keep Markdown emphasis (*italics*) on the same words.\n");
        u.push_str(&format!(
            "- Keep each paragraph between {:.0}% and {:.0}% of its original length.\n",
            m.length_ratio[0] * 100.0,
            m.length_ratio[1] * 100.0
        ));
        u.push_str("- You may split a paragraph in two with a blank line, but never merge paragraphs or move text between them.\n</brief>\n\n");
        let notes: Vec<&String> = b.islands.iter().flat_map(|&i| self.islands[i].notes.iter()).collect();
        if !notes.is_empty() {
            u.push_str("Where the gaps are:\n");
            for n in &notes {
                u.push_str(&format!("- {n}\n"));
            }
            u.push('\n');
        }
        let rs: Vec<&String> = b.islands.iter().filter_map(|i| reasons.get(i)).flatten().collect();
        if !rs.is_empty() {
            u.push_str("A previous attempt at these paragraphs was rejected because:\n");
            for r in rs {
                u.push_str(&format!("- {r}\n"));
            }
            if self.brief.contains(ADJECTIVE_CARE) {
                u.push_str("The limits on cutting adjectives still hold.\n");
            }
            u.push('\n');
        }
        if !b.context.is_empty() {
            u.push_str("<context note=\"read-only: do not rewrite or repeat\">\n");
            for &pi in &b.context {
                let t = rewritten.get(&(pi + 1)).map(String::as_str).unwrap_or_else(|| self.para_text(pi));
                u.push_str(&format!("<c id=\"{}\">{}</c>\n", pi + 1, t));
            }
            u.push_str("</context>\n\n");
        }
        u.push_str("<rewrite>\n");
        let mut ids = Vec::new();
        for &ii in &b.islands {
            let isl = &self.islands[ii];
            for pi in isl.paras[0]..=isl.paras[1] {
                u.push_str(&format!("<p id=\"{}\">{}</p>\n", pi + 1, self.para_text(pi)));
                ids.push(pi + 1);
            }
        }
        u.push_str("</rewrite>\n\nReply with each paragraph from <rewrite>, in order, as <p id=\"N\">revised text</p>. Include every id exactly once. Output nothing else.");
        let est_out = (b.rewrite_words as f64 * 1.45) as usize + 12 * ids.len() + 16;
        Prompt { batch, est_in_tokens: est_tokens(SYSTEM) + est_tokens(&u), system: SYSTEM.to_string(), user: u, ids, est_out_tokens: est_out }
    }
}

/// Problems that cannot be tied to one expected paragraph are filed under this id; any entry
/// here means the whole batch is reverted.
pub const BATCH_PROBLEM: usize = 0;

/// Parse `<p id="N">…</p>` blocks. Returns the texts by id and a list of problems by id
/// (missing, duplicated, malformed). Unknown ids, bad tags and stray text between paragraphs are
/// filed under [`BATCH_PROBLEM`]. Text before the first and after the last paragraph is ignored.
/// Nothing is guessed.
pub fn parse_reply(reply: &str, expected: &[usize]) -> (BTreeMap<usize, String>, BTreeMap<usize, String>) {
    let mut found: BTreeMap<usize, String> = BTreeMap::new();
    let mut problems: BTreeMap<usize, String> = BTreeMap::new();
    let batch = |problems: &mut BTreeMap<usize, String>, msg: String| {
        problems.entry(BATCH_PROBLEM).and_modify(|e| e.push_str(&format!("; {msg}"))).or_insert(msg);
    };
    let mut rest = reply;
    let mut first = true;
    while let Some(k) = rest.find("<p") {
        let between = &rest[..k];
        if !first && !between.trim().is_empty() {
            batch(&mut problems, "text between paragraphs".into());
        }
        first = false;
        let after = &rest[k + 2..];
        // `<p id=…>` exactly: a space must follow `<p` (not `<pid=…>` or `<para>`).
        if !after.starts_with([' ', '\t']) {
            batch(&mut problems, "malformed paragraph tag".into());
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else {
            batch(&mut problems, "unterminated tag".into());
            break;
        };
        // Exactly id="N" or id='N', nothing else.
        let attrs = after[..gt].trim();
        let id = attrs
            .strip_prefix("id=")
            .and_then(|v| v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).or_else(|| v.strip_prefix('\'').and_then(|v| v.strip_suffix('\''))))
            .filter(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
            .and_then(|d| d.parse::<usize>().ok());
        let body_start = &after[gt + 1..];
        let Some(end) = body_start.find("</p>") else {
            match id {
                Some(id) if expected.contains(&id) => {
                    problems.insert(id, "unterminated paragraph".into());
                }
                _ => batch(&mut problems, "unterminated paragraph".into()),
            }
            break;
        };
        let body = body_start[..end].trim().to_string();
        rest = &body_start[end + 4..];
        let Some(id) = id.filter(|i| expected.contains(i)) else {
            batch(&mut problems, format!("unexpected paragraph tag <p {attrs}>"));
            continue;
        };
        if body.contains("<p") || body.contains("<c ") || body.contains("</c>") || body.is_empty() {
            problems.insert(id, "malformed paragraph".into());
            continue;
        }
        if found.contains_key(&id) {
            problems.insert(id, "duplicated paragraph id".into());
            continue;
        }
        found.insert(id, body);
    }
    // Anything tag-like left after the last paragraph (a stray `</p>`) means the reply is not
    // the shape asked for.
    if rest.contains("</p") || rest.contains("<p") {
        batch(&mut problems, "stray paragraph tag after the last paragraph".into());
    }
    for id in expected {
        if !found.contains_key(id) && !problems.contains_key(id) {
            problems.insert(*id, "missing paragraph id".into());
        }
    }
    for id in problems.keys() {
        found.remove(id);
    }
    (found, problems)
}

// ---------------------------------------------------------------------------------------------
// Assembly and the score gate
// ---------------------------------------------------------------------------------------------

/// Replacement paragraphs for one island, by 0-based paragraph index.
pub type Rewrite = BTreeMap<usize, String>;

#[derive(Debug, Clone, Serialize, Default)]
pub struct IslandFate {
    pub island: usize,
    pub paras: [usize; 2],
    pub words: usize,
    /// kept, reverted, repaired, not_sent (stopped by a cap first), failed (sent, no usable
    /// reply), or planned (a dry run)
    pub fate: String,
    pub reasons: Vec<String>,
    pub warnings: Vec<String>,
    /// Target movement in this island: signal → [before, after] local values.
    pub moves: BTreeMap<String, [Option<f64>; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words_after: Option<usize>,
    /// Where the island sits in the output text (UTF-8 byte offsets), for front ends.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<[usize; 2]>,
}

impl Plan {
    /// Build the text with some islands replaced. Returns it and each island's span in it.
    pub fn assemble(&self, chosen: &BTreeMap<usize, Rewrite>) -> (String, BTreeMap<usize, [usize; 2]>) {
        let mut out = String::with_capacity(self.post.len() + 256);
        let mut spans = BTreeMap::new();
        let mut last = 0;
        let mut repl: BTreeMap<usize, &String> = BTreeMap::new();
        for rw in chosen.values() {
            for (pi, t) in rw {
                repl.insert(*pi, t);
            }
        }
        let starts: BTreeMap<usize, usize> = self.islands.iter().map(|i| (i.paras[0], i.id)).collect();
        let ends: BTreeMap<usize, usize> = self.islands.iter().map(|i| (i.paras[1], i.id)).collect();
        let mut open: Option<(usize, usize)> = None;
        for (pi, p) in self.doc.paragraphs.iter().enumerate() {
            out.push_str(&self.post[last..p.span.0]);
            if let Some(&id) = starts.get(&pi) {
                open = Some((id, out.len()));
            }
            match repl.get(&pi) {
                Some(t) => out.push_str(t),
                None => out.push_str(&self.post[p.span.0..p.span.1]),
            }
            last = p.span.1;
            if let (Some(&id), Some((oid, start))) = (ends.get(&pi), open) {
                if id == oid {
                    spans.insert(id, [start, out.len()]);
                    open = None;
                }
            }
        }
        out.push_str(&self.post[last..]);
        (out, spans)
    }

    /// Which targets a repair round has nothing left to do for, with these rewrites in place: met,
    /// or pushed past their band so the planned direction is now the wrong one.
    pub fn targets_met_with(&self, lex: &Lexicon, chosen: &BTreeMap<usize, Rewrite>) -> Vec<bool> {
        let (text, _) = self.assemble(chosen);
        let r = self.framed(&self.analyze_text(&text, lex), chosen);
        self.targets
            .iter()
            .map(|t| {
                if target_met(&r, t) {
                    return true;
                }
                // A target the brief asked to move that is now in its band (left unmet only by
                // its envelope) or past it: retrying with that brief cannot help, so it counts as
                // done here.
                let planned = t.dir();
                match location(&r, &t.signal, t.stream) {
                    Some(x) if !t.is_curve() && planned != 0.0 => outside(x, t) == 0.0 || (t.center - x).signum() != planned,
                    _ => false,
                }
            })
            .collect()
    }

    /// A report on an assembled text with its samples placed back where they sit in the
    /// transformed text. Each paragraph maps to itself: an unchanged one is shifted back exactly
    /// by however much the paragraphs before it grew or shrank, and only a rewritten one is
    /// scaled onto its original span. A curve's tenths and anchors then stay put when an earlier
    /// paragraph changes length, and only a real loss of measurements counts as one.
    fn framed(&self, r: &Report, chosen: &BTreeMap<usize, Rewrite>) -> Report {
        let mut repl: BTreeMap<usize, usize> = BTreeMap::new();
        for rw in chosen.values() {
            for (pi, t) in rw {
                repl.insert(*pi, t.len());
            }
        }
        // (new span, old span) per paragraph, in order; the text between paragraphs is unchanged.
        let mut segs: Vec<([usize; 2], [usize; 2])> = Vec::with_capacity(self.doc.paragraphs.len());
        let mut shift: i64 = 0;
        for (pi, p) in self.doc.paragraphs.iter().enumerate() {
            let (a, b) = p.span;
            let na = (a as i64 + shift) as usize;
            let nb = na + repl.get(&pi).copied().unwrap_or(b - a);
            shift += nb as i64 - na as i64 - (b - a) as i64;
            segs.push(([na, nb], [a, b]));
        }
        let map = |pos: usize| -> usize {
            // The last paragraph starting at or before pos.
            let i = segs.partition_point(|(n, _)| n[0] <= pos);
            if i == 0 {
                return pos;
            }
            let (n, o) = segs[i - 1];
            if pos < n[1] {
                let (len_n, len_o) = (n[1] - n[0], o[1] - o[0]);
                if len_n == len_o {
                    return o[0] + (pos - n[0]);
                }
                return o[0] + ((pos - n[0]) as u128 * len_o as u128 / len_n.max(1) as u128) as usize;
            }
            // Between paragraphs (or after the last): unchanged text, shifted back exactly.
            o[1] + (pos - n[1])
        };
        let mut out = r.clone();
        for sig in out.signals.values_mut() {
            for series in sig.streams.values_mut() {
                for smp in &mut series.samples {
                    smp.span = [map(smp.span[0]), map(smp.span[1])];
                }
            }
        }
        out.document.bytes = self.post.len();
        out
    }

    /// A measurement a rewrite took away: a target signal with no samples left, or a stretch of a
    /// curve that had samples and has none. Both reports framed.
    fn lost_measurement(&self, before: &Report, after: &Report) -> Option<String> {
        for t in &self.targets {
            if location(before, &t.signal, t.stream).is_some() && location(after, &t.signal, t.stream).is_none() {
                return Some(format!("removed every {} measurement", label(&t.signal)));
            }
            if t.is_curve() {
                // Measured from the transformed chapter's coverage, by span overlap.
                if let Some(b1) = tenths_touched(after, t) {
                    if t.covered.iter().zip(&b1).any(|(x, y)| *x && !y) {
                        return Some(format!("removed every {} measurement in a stretch of the chapter", label(&t.signal)));
                    }
                }
            }
        }
        None
    }

    fn analyze_text(&self, text: &str, lex: &Lexicon) -> Report {
        analyze(text, lex, &self.cfg).expect("configuration validated in plan")
    }

    fn edit_cost(&self, chosen: &BTreeMap<usize, Rewrite>) -> f64 {
        let total = self.post.chars().count().max(1) as f64;
        let mut cost = 0.0;
        for (ii, rw) in chosen {
            let (old, new) = self.island_texts(*ii, rw);
            cost += distance(&old, &new);
        }
        cost / total
    }

    /// An island's text before and after a rewrite, each with the island's own text between
    /// paragraphs (so the gate, review and apply measure an edit the same way).
    pub(crate) fn island_texts(&self, ii: usize, rw: &Rewrite) -> (String, String) {
        let isl = &self.islands[ii];
        let (a, b) = (self.doc.paragraphs[isl.paras[0]].span.0, self.doc.paragraphs[isl.paras[1]].span.1);
        let mut new = String::new();
        for pi in isl.paras[0]..=isl.paras[1] {
            new.push_str(rw.get(&pi).map(String::as_str).unwrap_or(self.para_text(pi)));
            if pi < isl.paras[1] {
                new.push_str(&self.post[self.doc.paragraphs[pi].span.1..self.doc.paragraphs[pi + 1].span.0]);
            }
        }
        (self.post[a..b].to_string(), new)
    }

    fn objective_of(&self, report: &Report, chosen: &BTreeMap<usize, Rewrite>) -> Objective {
        objective(report, &self.targets, self.edit_cost(chosen), &self.preset.mix)
    }

    /// The objective of the post-transform text (nothing rewritten).
    pub fn baseline_objective(&self) -> Objective {
        objective(&self.report_post, &self.targets, 0.0, &self.preset.mix)
    }

    /// The score gate. `kept` is already accepted; `candidates` are new rewrites. Returns the
    /// accepted set (kept plus surviving candidates) and a fate for each candidate. The result
    /// never scores worse on the objective than the post-transform text.
    pub fn gate(
        &self,
        lex: &Lexicon,
        kept: &BTreeMap<usize, Rewrite>,
        candidates: &BTreeMap<usize, Rewrite>,
    ) -> (BTreeMap<usize, Rewrite>, Vec<IslandFate>) {
        let m = &self.preset.mix;
        let (base_text, base_spans) = self.assemble(kept);
        let base_report = self.analyze_text(&base_text, lex);
        // Scores use measurements placed back in the transformed chapter (see `framed`); local
        // comparisons use the texts' own coordinates.
        let base_f = self.framed(&base_report, kept);
        let base_obj = self.objective_of(&base_f, kept);
        let mut fates = Vec::new();
        let mut passed: Vec<(usize, f64)> = Vec::new(); // (island, objective delta)
        // Candidates after paragraph-level restores (see below).
        let mut patched: BTreeMap<usize, Rewrite> = BTreeMap::new();
        for (&ii, rw) in candidates {
            let isl = &self.islands[ii];
            let mut fate = IslandFate {
                island: ii,
                paras: isl.paras,
                words: isl.words,
                fate: "reverted".into(),
                reasons: Vec::new(),
                warnings: Vec::new(),
                moves: BTreeMap::new(),
                words_after: None,
                span: None,
            };
            let members: Vec<usize> = (isl.paras[0]..=isl.paras[1]).collect();
            if rw.keys().copied().collect::<Vec<_>>() != members {
                fate.reasons.push("the replacement does not match the island's paragraphs".into());
                fates.push(fate);
                continue;
            }
            // Hard checks, paragraph by paragraph. A paragraph that fails one is put back as it
            // was and the rest of the island is judged without it, so one dropped "not" does not
            // throw away a whole scene. The island is reverted outright when the reply is
            // malformed, or when more than half of its changed paragraphs fail.
            let mut rw = rw.clone();
            let mut failed: Vec<(usize, Vec<String>)> = Vec::new();
            for &pi in &members {
                let before = fate.reasons.len();
                self.hard_checks(lex, pi, &rw[&pi], &mut fate);
                if fate.reasons.len() > before {
                    failed.push((pi, fate.reasons.drain(before..).collect()));
                }
            }
            // Two paragraphs rewritten into the same text: the second is a copy.
            {
                let norm = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
                let mut seen: BTreeMap<String, usize> = BTreeMap::new();
                for &pi in &members {
                    let n = norm(&rw[&pi]);
                    if n == norm(self.para_text(pi)) || n.split(' ').count() < 6 {
                        continue;
                    }
                    if let Some(&first) = seen.get(&n) {
                        if !failed.iter().any(|(f, _)| *f == pi) {
                            failed.push((pi, vec![format!("¶{}: same text as the rewritten ¶{}", pi + 1, first + 1)]));
                        }
                    } else {
                        seen.insert(n, pi);
                    }
                }
            }
            let changed = members.iter().filter(|&&pi| rw[&pi].trim() != self.para_text(pi).trim()).count();
            let malformed = failed.iter().any(|(_, rs)| rs.iter().any(|r| r.contains("malformed")));
            if malformed || failed.len() * 2 > changed.max(1) {
                fate.reasons.extend(failed.into_iter().flat_map(|(_, rs)| rs));
                fate.reasons.dedup();
                fates.push(fate);
                continue;
            }
            for (pi, rs) in failed {
                rw.insert(pi, self.para_text(pi).to_string());
                for r in rs {
                    fate.warnings.push(format!("{r}; ¶{} kept as it was", pi + 1));
                }
            }
            let mut trial = kept.clone();
            trial.insert(ii, rw.clone());
            let (text, spans) = self.assemble(&trial);
            let [na, nb] = spans[&ii];
            let [oa, ob] = base_spans[&ii];
            let old_txt = &base_text[oa..ob];
            let new_txt = &text[na..nb];
            let _ = old_txt;
            let new_words = text::parse(new_txt, self.doc.quote_style).words.len();
            fate.words_after = Some(new_words);
            let ratio = new_words as f64 / isl.words.max(1) as f64;
            if ratio < m.length_ratio[0] || ratio > m.length_ratio[1] {
                fate.reasons.push(format!("length changed to {:.0}% of the original (allowed {:.0}–{:.0}%)", ratio * 100.0, m.length_ratio[0] * 100.0, m.length_ratio[1] * 100.0));
            }
            let report = self.analyze_text(&text, lex);
            let report_f = self.framed(&report, &trial);
            if let Some(lost) = self.lost_measurement(&base_f, &report_f) {
                fate.reasons.push(lost);
            }
            // Target movement.
            let mut moved_right = false;
            for &ti in &isl.targets {
                let t = &self.targets[ti];
                let (before, _) = local(&base_report, &t.signal, t.stream, oa, ob);
                let (after, _) = local(&report, &t.signal, t.stream, na, nb);
                fate.moves.insert(format!("{}@{}", t.signal, t.stream.as_str()), [before.map(round), after.map(round)]);
                // A curve can want both directions inside one island, and a profile's envelope
                // has none: these moved the right way if the chapter is now closer to them.
                // A target the kept chapter already meets only has to stay met.
                if target_met(&base_f, t) {
                    if !target_met(&report_f, t) {
                        fate.reasons.push(format!("{} no longer meets its target", label(&t.signal)));
                    }
                    continue;
                }
                if t.loss_based() {
                    let (lb, la) = (shaped_loss(&base_f, t, m), shaped_loss(&report_f, t, m));
                    if la < lb - 1e-12 {
                        moved_right = true;
                    } else if la > lb + 1e-12 {
                        fate.reasons.push(format!("moved {} further from its {}", label(&t.signal), if t.is_curve() { "curve" } else { "profile" }));
                    }
                    continue;
                }
                if let (Some(b), Some(a)) = (before, after) {
                    // Towards the band from where the kept chapter is now.
                    let dir = location(&base_f, &t.signal, t.stream).map_or(t.dir(), |x| (t.center - x).signum());
                    if (a - b) * dir > 1e-9 {
                        moved_right = true;
                    }
                    if (a - b) * dir < -0.25 * t.sigma {
                        fate.reasons.push(format!("moved {} the wrong way", label(&t.signal)));
                    }
                }
                // Overshoot: the chapter value crosses the far edge of the band (judged on the
                // chapter, since a short island can legitimately run past the band locally).
                let (cb, ca) = (location(&base_f, &t.signal, t.stream), location(&report_f, &t.signal, t.stream));
                if let (Some(cb), Some(ca)) = (cb, ca) {
                    let dir = (t.center - cb).signum();
                    let edge = if dir > 0.0 { t.hi } else { t.lo };
                    let beyond = |x: f64| (x - t.center) * dir > edge && outside(x, t) > 0.0;
                    if beyond(ca) && !beyond(cb) {
                        fate.reasons.push(format!("overshot the {} band", label(&t.signal)));
                    }
                }
            }
            if !isl.targets.is_empty() && !moved_right {
                fate.reasons.push("did not move its target signal in the requested direction".into());
            }
            // Collateral drift.
            for mon in &self.monitors {
                let (b, nb_) = local(&base_report, &mon.signal, mon.stream, oa, ob);
                let (a, na_) = local(&report, &mon.signal, mon.stream, na, nb);
                if nb_ < 3 || na_ < 3 {
                    continue;
                }
                let (Some(b), Some(a)) = (b, a) else { continue };
                let tol = 0.5;
                let d = |x: f64| ((x - mon.center).abs() / mon.sigma - tol).max(0.0);
                if d(a) - d(b) > m.drift_veto {
                    fate.reasons.push(format!("collateral drift: {} ({}) moved {:.1} sigma further out", label(&mon.signal), mon.stream.as_str(), d(a) - d(b)));
                    break;
                }
            }
            // Objective.
            let obj = self.objective_of(&report_f, &trial);
            if obj.total > base_obj.total + 1e-12 {
                fate.reasons.push(format!("raised the objective ({:.4} → {:.4})", base_obj.total, obj.total));
            }
            if fate.reasons.is_empty() {
                fate.fate = "kept".into();
                passed.push((ii, obj.total - base_obj.total));
                patched.insert(ii, rw);
            }
            fates.push(fate);
        }
        // Combined check: never worse than the post-transform text. Revert worst first.
        let mut accepted = kept.clone();
        for (ii, _) in &passed {
            accepted.insert(*ii, patched[ii].clone());
        }
        // Never worse than the post-transform text, nor than what earlier rounds already kept.
        let floor = self.baseline_objective().total.min(base_obj.total);
        let mut order = passed.clone();
        order.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        // Islands that each stay inside a band can still carry the chapter past it together, and
        // islands that each bring a curve or profile closer can together take it further away.
        let overshoots = |r: &Report| {
            self.targets.iter().any(|t| {
                if t.loss_based() {
                    // A target already met only counts if it stops being met; small wobbles in a
                    // met envelope are not a reason to throw the mix away.
                    if target_met(&base_f, t) {
                        return !target_met(r, t);
                    }
                    return shaped_loss(r, t, m) > shaped_loss(&base_f, t, m) + 1e-12;
                }
                let (Some(b), Some(a)) = (location(&base_f, &t.signal, t.stream), location(r, &t.signal, t.stream)) else { return false };
                // In the band before: it must stay in.
                if outside(b, t) == 0.0 {
                    return outside(a, t) > 0.0;
                }
                let dir = (t.center - b).signum();
                let edge = if dir > 0.0 { t.hi } else { t.lo };
                let beyond = |x: f64| (x - t.center) * dir > edge && outside(x, t) > 0.0;
                beyond(a) && !beyond(b)
            }) || self.lost_measurement(&base_f, r).is_some()
        };
        let mut oi = 0;
        loop {
            let (t, _) = self.assemble(&accepted);
            let r = self.framed(&self.analyze_text(&t, lex), &accepted);
            let obj = self.objective_of(&r, &accepted);
            let over = overshoots(&r);
            if (obj.total <= floor + 1e-12 && !over) || oi >= order.len() {
                if obj.total > floor + 1e-12 || over {
                    // Kept islands from an earlier round push it over: drop everything.
                    for f in fates.iter_mut().filter(|f| f.fate == "kept") {
                        f.fate = "reverted".into();
                        f.reasons.push(if over { "together with the other kept islands it overshot a target band or moved a curve or profile target away".into() } else { "the combined result scored worse than the transformed text".into() });
                    }
                    accepted = kept.clone();
                }
                break;
            }
            let (worst, _) = order[oi];
            oi += 1;
            accepted.remove(&worst);
            if let Some(f) = fates.iter_mut().find(|f| f.island == worst) {
                f.fate = "reverted".into();
                f.reasons.push(if over { "reverted so the combined chapter does not overshoot a target band or move a curve or profile target away".into() } else { "reverted so the combined chapter does not score worse than the transformed text".into() });
            }
        }
        (accepted, fates)
    }

    /// Hard checks for one paragraph `pi` against its replacement `new`.
    fn hard_checks(&self, lex: &Lexicon, pi: usize, new: &str, fate: &mut IslandFate) {
        let m = &self.preset.mix;
        let old = self.para_text(pi);
        let n = pi + 1;
        if new.contains("<p") || new.contains("</p>") || new.trim().is_empty() {
            fate.reasons.push(format!("¶{n}: malformed paragraph text"));
            return;
        }
        // A paragraph must not be replaced by a copy of another one.
        let norm = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let new_n = norm(new);
        let old_n = norm(old);
        // A paragraph returned exactly as it was passes every check (the chapter may legitimately
        // repeat one). Anything else, even only re-spaced, re-cased or split, is checked in full.
        if new.trim() == old.trim() {
            return;
        }
        for (qi, _) in self.doc.paragraphs.iter().enumerate() {
            if qi == pi {
                continue;
            }
            let other = norm(self.para_text(qi));
            // A text the paragraph already contained is not a copy.
            if old_n.contains(&other) {
                continue;
            }
            if other.split(' ').count() >= 6 && new_n.contains(&other) {
                fate.reasons.push(format!("¶{n}: copies ¶{} instead of revising its own text", qi + 1));
                break;
            }
        }
        // Per-paragraph length, for paragraphs long enough to measure.
        let (ow, nw) = (old.split_whitespace().count(), new.split_whitespace().count());
        if ow >= m.min_para_words {
            let r = nw as f64 / ow as f64;
            if r < m.length_ratio[0] || r > m.length_ratio[1] {
                fate.reasons.push(format!("¶{n}: length changed to {:.0}% of the original", r * 100.0));
            }
        }
        let (q0, q1) = (quantities(old), quantities(new));
        if q0 != q1 {
            let list = |v: &[String]| if v.is_empty() { "none".to_string() } else { v.join(", ") };
            fate.reasons.push(format!("¶{n}: numbers changed ({} → {})", list(&q0), list(&q1)));
        }
        if name_sequence(old, &lex.project_names) != name_sequence(new, &lex.project_names) {
            fate.reasons.push(format!("¶{n}: project names changed or reordered"));
        }
        for lit in &self.preset.transforms.locked {
            if !lit.is_empty() && old.matches(lit.as_str()).count() != new.matches(lit.as_str()).count() {
                fate.reasons.push(format!("¶{n}: locked text '{lit}' changed"));
            }
        }
        // Parse both with the style the chapter resolved for this paragraph.
        let style = self.doc.paragraphs[pi].style;
        let (od, nd) = (text::parse(old, style), text::parse(new, style));
        if m.rewrite_dialogue {
            let opens = |d: &Doc| d.quotes.iter().filter(|q| q.role == QuoteRole::Open).count();
            if opens(&od) != opens(&nd) {
                fate.reasons.push(format!("¶{n}: the number of quotations changed"));
            }
        } else if quoted(&od, old) != quoted(&nd, new) {
            fate.reasons.push(format!("¶{n}: dialogue wording changed"));
        }
        let (n0, n1) = (negations(&od), negations(&nd));
        if n0 != n1 {
            let msg = format!("¶{n}: negation count changed ({n0} → {n1})");
            if m.hard_negation {
                fate.reasons.push(msg);
            } else {
                fate.warnings.push(msg);
            }
        }
        let (a0, a1) = (attributions(&od), attributions(&nd));
        if a0 != a1 {
            let msg = format!("¶{n}: speech attribution count changed ({a0} → {a1})");
            if m.hard_attribution {
                fate.reasons.push(msg);
            } else {
                fate.warnings.push(msg);
            }
        }
        // Other capitalised words (likely names): a warning, including sentence-initial ones.
        let caps = |d: &Doc| {
            let mut v: Vec<String> = d.words.iter().filter(|w| w.capitalised && !(w.sentence_initial && lex.is_stopword(&w.lower))).map(|w| w.lower.clone()).collect();
            v.sort();
            v.dedup();
            v
        };
        let (c0, c1) = (caps(&od), caps(&nd));
        let lost: Vec<&String> = c0.iter().filter(|c| !c1.contains(c)).collect();
        if !lost.is_empty() {
            fate.warnings.push(format!("¶{n}: capitalised words dropped: {}", lost.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
        }
    }
}

/// The text of every quotation (between primary opening and closing marks), whitespace-normalised.
fn quoted(d: &Doc, src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for q in &d.quotes {
        match q.role {
            QuoteRole::Open => {
                // A new opener while one is still open (speech running on across paragraphs):
                // keep what the first one covered rather than losing it.
                if let Some(s) = start.take() {
                    out.push(format!("{}…(open)", src[s..q.span.0].split_whitespace().collect::<Vec<_>>().join(" ").replace('’', "'")));
                }
                start = Some(q.span.1);
            }
            QuoteRole::Close => {
                if let Some(s) = start.take() {
                    out.push(src[s..q.span.0].split_whitespace().collect::<Vec<_>>().join(" ").replace('’', "'"));
                }
            }
            _ => {}
        }
    }
    // An unclosed quotation (speech continuing into the next paragraph) runs to the end.
    if let Some(s) = start {
        out.push(format!("{}…(open)", src[s..].split_whitespace().collect::<Vec<_>>().join(" ").replace('’', "'")));
    }
    out
}

/// Every number written in digits, in order and with its character position: its sign and decimal or thousands separators (Unicode digits and
/// vulgar fractions included). "−5" and "5" differ; so do "20 … 5" and "5 … 20".
fn digits_at(chars: &[char]) -> Vec<(usize, String)> {
    let mut v = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_numeric() {
            let start = i;
            let mut cur = String::new();
            // A sign directly before the number, itself after a space, bracket or the start.
            if i > 0 && matches!(chars[i - 1], '-' | '−' | '–' | '+') && (i < 2 || chars[i - 2].is_whitespace() || "([{\"'“‘".contains(chars[i - 2])) {
                cur.push(if chars[i - 1] == '+' { '+' } else { '-' });
            }
            // A leading decimal point: ".5" is not "5".
            if i > 0 && chars[i - 1] == '.' && (i < 2 || !chars[i - 2].is_numeric()) {
                cur.push('.');
            }
            while i < chars.len() && (chars[i].is_numeric() || (matches!(chars[i], '.' | ',' | ':' | '/') && i + 1 < chars.len() && chars[i + 1].is_numeric())) {
                cur.push(chars[i]);
                i += 1;
            }
            // A unit stuck to the number: "5%" is not "5".
            if i < chars.len() && matches!(chars[i], '%' | '‰' | '°') {
                cur.push(chars[i]);
            }
            v.push((start, cur));
        } else {
            i += 1;
        }
    }
    v
}

const TENS: &[&str] = &["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

/// Cardinals: always counted.
const CARDINALS: &[&str] = &[
    "zero", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen",
    "seventeen", "eighteen", "nineteen", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety", "hundred", "hundreds", "thousand",
    "thousands", "million", "millions", "billion", "billions", "dozen", "dozens", "tens", "twenties", "thirties", "forties", "fifties", "sixties",
    "seventies", "eighties", "nineties",
];

/// Ordinals and fractions: counted except in a few set compounds ("third-rate").
const ORDINALS: &[&str] = &[
    "twice", "thrice", "halves", "third", "thirds", "fourth", "fourths", "fifth", "fifths", "sixth", "sixths", "seventh", "sevenths", "eighth", "eighths",
    "ninth", "ninths", "tenth", "tenths", "eleventh", "twelfth", "thirteenth", "fourteenth", "fifteenth", "sixteenth", "seventeenth", "eighteenth",
    "nineteenth", "twentieth", "thirtieth", "fortieth", "fiftieth", "sixtieth", "seventieth", "eightieth", "ninetieth", "hundredth", "hundredths",
    "thousandth", "thousandths",
];

/// What a half or a quarter is commonly a half or a quarter of.
const MEASURES: &[&str] = &[
    "hour", "hours", "mile", "miles", "league", "leagues", "yard", "yards", "foot", "feet", "inch", "inches", "turn", "turns", "pint", "pints", "pound",
    "pounds", "ounce", "ounces", "acre", "acres", "year", "years", "dozen", "century",
];

/// Spelled-out numbers, ordinals and fractions with their character positions.
///
/// A hyphen counts as a space, so "a half-mile" and "a half mile" read the same. Words that are
/// only sometimes numbers count by their neighbours in the same clause: "first" and "second"
/// after "the", a possessive or a tens word, unless a clause follows ("the second he left");
/// "one" only after a tens word; "half" and "quarter" before what they divide. So "one", "once",
/// "a second go" and "half asleep" are not checked.
fn number_words_at(chars: &[char]) -> Vec<(usize, String)> {
    const DETERMINERS: &[&str] = &["the", "a", "an", "my", "your", "his", "her", "its", "our", "their", "this", "that", "these", "those"];
    const POSSESSIVES: &[&str] = &["my", "your", "his", "her", "its", "our", "their"];
    const PRONOUNS: &[&str] = &["i", "you", "he", "she", "it", "we", "they", "there"];
    const SET_COMPOUNDS: &[&str] = &["rate", "class", "hand", "party", "person", "degree"];
    /// How a word follows the one before it.
    #[derive(PartialEq, Clone, Copy)]
    enum Join {
        Apart,
        Space,
        Hyphen,
    }
    let apostrophe = |c: char| matches!(c, '\'' | '’');
    let hyphen = |c: char| matches!(c, '-' | '‐' | '‑');
    let letter = |i: usize| chars.get(i).is_some_and(|c| c.is_alphabetic());
    let mut words: Vec<(usize, String, Join)> = Vec::new();
    let (mut i, mut join) = (0, Join::Apart);
    while i < chars.len() {
        if chars[i].is_alphabetic() {
            let start = i;
            while letter(i) || (i < chars.len() && apostrophe(chars[i]) && letter(i + 1)) {
                i += 1;
            }
            // A plural possessive keeps its apostrophe ("the girls' first day").
            if i < chars.len() && apostrophe(chars[i]) && matches!(chars[i - 1], 's' | 'S') && chars.get(i + 1).is_some_and(|c| c.is_whitespace()) {
                i += 1;
            }
            let w = chars[start..i].iter().collect::<String>().to_lowercase().replace('’', "'");
            words.push((start, w, join));
            join = Join::Space;
        } else {
            if hyphen(chars[i]) && i > 0 && chars[i - 1].is_alphabetic() && letter(i + 1) {
                join = Join::Hyphen;
            } else if !chars[i].is_whitespace() && !matches!(chars[i], '*' | '_') {
                // Emphasis marks do not end a clause; other punctuation (and digits) does.
                join = Join::Apart;
            }
            i += 1;
        }
    }
    let before = |k: usize| if k > 0 && words[k].2 != Join::Apart { words[k - 1].1.as_str() } else { "" };
    let mut out = Vec::new();
    for (k, (start, w, _)) in words.iter().enumerate() {
        let prev = before(k);
        let (next, next_join) = words.get(k + 1).filter(|n| n.2 != Join::Apart).map_or(("", Join::Apart), |n| (n.1.as_str(), n.2));
        let set_compound = next_join == Join::Hyphen && SET_COMPOUNDS.contains(&next);
        let measured = next == "of" || MEASURES.contains(&next);
        let w = possessive(w);
        let counts = match w {
            "one" => TENS.contains(&prev),
            "first" | "second" => {
                let clause = PRONOUNS.contains(&next.split('\'').next().unwrap_or(next)) || DETERMINERS.contains(&next);
                let owned = prev == "the" || POSSESSIVES.contains(&prev) || prev.ends_with("'s") || prev.ends_with("s'");
                TENS.contains(&prev) || (owned && !clause && !set_compound && !matches!(next, "thought" | "thoughts"))
            }
            "half" => measured || next == "past" || DETERMINERS.contains(&next) || (prev == "a" && (next.is_empty() || before(k - 1) == "and")),
            "quarter" => measured || matches!(next, "to" | "past") || (matches!(prev, "a" | "one") && (next.is_empty() || before(k - 1) == "and")),
            "quarters" => CARDINALS.contains(&prev),
            w => CARDINALS.contains(&w) || (ORDINALS.contains(&w) && !set_compound),
        };
        if counts {
            // "A quarter past" and "a quarter to" are different times.
            let clock = w == "quarter" && matches!(next, "to" | "past");
            out.push((*start, if clock { format!("{w} {next}") } else { w.to_string() }));
        }
    }
    out
}

/// Every number in the text, digits and words together, in order: so quantities cannot trade
/// places between the two spellings.
fn quantities(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut v = digits_at(&chars);
    v.extend(number_words_at(&chars));
    v.sort_by_key(|x| x.0); // stable: a compound's parts keep their order
    v.into_iter().map(|x| x.1).collect()
}

/// The project names in a paragraph, in order (Unicode case-insensitive, possessives stripped).
fn name_sequence(s: &str, names: &std::collections::HashSet<String>) -> Vec<String> {
    if names.is_empty() {
        return Vec::new();
    }
    s.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’' || c == '-'))
        .map(|w| possessive(&w.trim_matches(['\'', '’', '-']).to_lowercase()).to_string())
        .filter(|w| names.contains(w))
        .collect()
}

fn possessive(w: &str) -> &str {
    w.strip_suffix("'s").or_else(|| w.strip_suffix("’s")).unwrap_or(w)
}

const NEGATIONS: &[&str] = &["not", "no", "never", "nothing", "nobody", "none", "nor", "neither", "nowhere", "without", "cannot"];

fn negations(d: &Doc) -> usize {
    d.words.iter().filter(|w| NEGATIONS.contains(&w.lower.as_str()) || w.lower.ends_with("n't")).count()
}

fn attributions(d: &Doc) -> usize {
    d.words
        .iter()
        .filter(|w| !w.dialogue && SPEECH_VERBS.contains(&w.lower.as_str()) && d.sentences[w.sentence].dialogue_words > 0)
        .count()
}

/// Character edit distance (word-level, scaled, for long texts).
fn distance(a: &str, b: &str) -> f64 {
    let (ac, bc): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if ac.len() * bc.len() <= 16_000_000 {
        return levenshtein(&ac, &bc) as f64;
    }
    let (aw, bw): (Vec<&str>, Vec<&str>) = (a.split_whitespace().collect(), b.split_whitespace().collect());
    let avg = ac.len() as f64 / aw.len().max(1) as f64;
    levenshtein(&aw, &bw) as f64 * avg
}

fn levenshtein<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let sub = prev[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

// ---------------------------------------------------------------------------------------------
// Report
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Default)]
pub struct Usage {
    pub calls: usize,
    pub in_tokens: usize,
    pub out_tokens: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    pub cached: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct CallLog {
    pub batch: usize,
    pub round: u8,
    pub ok: bool,
    pub cached: bool,
    /// The provider charged for it (or may have: a failure whose billing is unknown).
    pub billed: bool,
    pub in_tokens: usize,
    pub out_tokens: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Problems with the reply, by paragraph id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub reply_problems: BTreeMap<usize, String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TargetReport {
    pub signal: String,
    pub stream: Stream,
    pub kind: TargetKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub delta: f64,
    pub band: [f64; 2],
    pub original: Option<f64>,
    pub post_transform: Option<f64>,
    #[serde(rename = "final")]
    pub final_: Option<f64>,
    pub met: bool,
    /// Profile targets: envelope loss after the transforms and at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub envelope: Option<[f64; 2]>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleSummary {
    pub rule: String,
    pub applied: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct MixReport {
    pub schema: &'static str,
    pub engine: &'static str,
    pub preset: String,
    pub mode: &'static str,
    pub provider: String,
    pub model: String,
    pub dry_run: bool,
    pub targets: Vec<TargetReport>,
    pub objective: BTreeMap<&'static str, Objective>,
    pub transforms: Vec<RuleSummary>,
    pub islands: Vec<IslandFate>,
    pub calls: Vec<CallLog>,
    pub estimate: Usage,
    pub actual: Usage,
    pub unmet: Vec<String>,
    pub warnings: Vec<String>,
    pub judge: String,
    /// Analysis summaries (signal → stream → location) at the three stages.
    pub signals: BTreeMap<&'static str, BTreeMap<String, BTreeMap<String, Option<f64>>>>,
}

fn locations(r: &Report) -> BTreeMap<String, BTreeMap<String, Option<f64>>> {
    let mut out: BTreeMap<String, BTreeMap<String, Option<f64>>> = BTreeMap::new();
    for (id, s) in &r.signals {
        for stream in s.streams.keys() {
            let st = match *stream {
                "narration" => Stream::Narration,
                "dialogue" => Stream::Dialogue,
                _ => Stream::All,
            };
            out.entry(id.to_string()).or_default().insert(stream.to_string(), location(r, id, st).map(round));
        }
    }
    out
}

impl Plan {
    /// Estimated usage for every batch (one round, no repair).
    pub fn estimate(&self) -> Usage {
        let mut u = Usage::default();
        let (none, no_reasons) = (BTreeMap::new(), BTreeMap::new());
        let m = &self.preset.mix;
        let review = m.mode == crate::preset::Mode::Review;
        // Review mode: one call per candidate per batch.
        let per_batch = if review { m.candidates } else { 1 };
        for b in &self.batches {
            for k in 0..per_batch {
                let p = if review { self.render_candidate(b, k) } else { self.render(b.id, &none, &no_reasons) };
                u.calls += 1;
                u.in_tokens += p.est_in_tokens;
                u.out_tokens += p.est_out_tokens;
            }
        }
        // The judge reads each island's original and revision: in review mode its best
        // judge_top candidates, in one-shot each kept island.
        if m.judge_on() {
            let reads = if review { m.judge_top.min(m.candidates) } else { 1 };
            for b in &self.batches {
                for &ii in &b.islands {
                    let isl = &self.islands[ii];
                    let text: usize = (isl.paras[0]..=isl.paras[1]).map(|pi| est_tokens(self.para_text(pi))).sum();
                    u.calls += reads;
                    u.in_tokens += reads * (2 * text + 300);
                    u.out_tokens += reads * 200;
                }
            }
        }
        u.cost = self.price(u.in_tokens, u.out_tokens);
        u
    }

    /// Price for reports (rounded).
    pub fn price(&self, in_t: usize, out_t: usize) -> Option<f64> {
        self.price_exact(in_t, out_t).map(round)
    }

    /// Unrounded price, for spend caps. None without prices or if the result is not finite.
    pub fn price_exact(&self, in_t: usize, out_t: usize) -> Option<f64> {
        let p = &self.preset.provider;
        match (p.price_in_per_mtok, p.price_out_per_mtok) {
            (Some(a), Some(b)) => Some((in_t as f64 * a + out_t as f64 * b) / 1e6).filter(|c| c.is_finite() && *c >= 0.0),
            _ => None,
        }
    }

    /// What the calls used and cost. Billed calls only (failures count when they were, or may
    /// have been, billed); cached replies are counted apart and their tokens left out. Each
    /// billed call is priced by the provider's reported cost, else by the preset's prices; if
    /// any can be priced neither way, the total is unknown: a partial sum must never pass for the
    /// whole.
    pub fn actual_usage(&self, calls: &[CallLog]) -> Usage {
        let mut actual = Usage::default();
        let mut total = Some(0.0);
        for c in calls {
            if c.cached {
                actual.cached += 1;
                continue;
            }
            if !c.billed {
                continue;
            }
            actual.calls += 1;
            actual.in_tokens += c.in_tokens;
            actual.out_tokens += c.out_tokens;
            total = match (total, c.cost.or_else(|| self.price(c.in_tokens, c.out_tokens))) {
                (Some(t), Some(x)) => Some(t + x),
                _ => None,
            };
        }
        actual.cost = total.map(round);
        actual
    }

    /// Assemble the final report for a finished (or dry) run. `accepted` is what the gate kept;
    /// the final objective uses the same edit cost as the gate.
    pub fn report(&self, lex: &Lexicon, accepted: &BTreeMap<usize, Rewrite>, fates: Vec<IslandFate>, calls: Vec<CallLog>, dry_run: bool) -> MixReport {
        let (final_text, spans) = self.assemble(accepted);
        let final_report = self.framed(&self.analyze_text(&final_text, lex), accepted);
        let actual = self.actual_usage(&calls);
        let targets: Vec<TargetReport> = self
            .targets
            .iter()
            .map(|t| {
                let f = location(&final_report, &t.signal, t.stream);
                TargetReport {
                    signal: t.signal.clone(),
                    stream: t.stream,
                    kind: t.kind,
                    profile: t.profile.clone(),
                    delta: round(t.delta),
                    band: [round(t.band[0]), round(t.band[1])],
                    original: Some(round(t.original)),
                    post_transform: location(&self.report_post, &t.signal, t.stream).map(round),
                    final_: f.map(round),
                    met: target_met(&final_report, t),
                    envelope: t.envelope.as_ref().map(|_| [round(envelope_loss(&self.report_post, t)), round(envelope_loss(&final_report, t))]),
                }
            })
            .collect();
        let unmet = targets.iter().filter(|t| !t.met).map(|t| format!("{} ({})", t.signal, t.stream.as_str())).collect();
        let mut islands = fates;
        for &d in &self.dropped {
            let isl = &self.islands[d];
            islands.push(IslandFate {
                island: d,
                paras: isl.paras,
                words: isl.words,
                fate: "not_sent".into(),
                reasons: vec!["outside max_islands".into()],
                warnings: Vec::new(),
                moves: BTreeMap::new(),
                words_after: None,
                span: None,
            });
        }
        // Every island, sent or not, gets its byte range in the output text.
        for f in &mut islands {
            f.span = spans.get(&f.island).copied();
        }
        islands.sort_by_key(|f| f.island);
        let mut objectives = BTreeMap::new();
        objectives.insert("original", objective(&self.report_original, &self.targets_original, 0.0, &self.preset.mix));
        objectives.insert("post_transform", self.baseline_objective());
        objectives.insert("final", self.objective_of(&final_report, accepted));
        let mut signals = BTreeMap::new();
        signals.insert("original", locations(&self.report_original));
        signals.insert("post_transform", locations(&self.report_post));
        signals.insert("final", locations(&final_report));
        let mut warnings = self.warnings.clone();
        // (Judge calls, round 3, report their own failures.)
        for c in calls.iter().filter(|c| c.round != 3) {
            if let Some(e) = &c.error {
                warnings.push(format!("batch {}: {e}", c.batch));
            }
        }
        if dry_run && self.preset.mix.mode == Mode::Oneshot && self.preset.mix.repair == 1 && !self.batches.is_empty() {
            warnings.push(format!("the estimate is for the first round; a repair round can add up to {} more call(s)", self.batches.len()));
        }
        MixReport {
            schema: MIX_SCHEMA,
            engine: env!("CARGO_PKG_VERSION"),
            preset: self.preset.name.clone(),
            mode: "oneshot",
            provider: format!("{:?}", self.preset.provider.name).to_lowercase(),
            model: self.preset.provider.model.clone(),
            dry_run,
            targets,
            objective: objectives,
            transforms: self
                .transforms
                .rules
                .iter()
                .map(|r| RuleSummary { rule: r.rule.to_string(), applied: r.applied, skipped: r.skipped.len() })
                .collect(),
            islands,
            calls,
            estimate: self.estimate(),
            actual,
            unmet,
            warnings,
            judge: if self.preset.mix.judge_on() {
                if dry_run { "on (planned): kept islands will be read by the meaning judge".into() } else { "on".into() }
            } else {
                "off: meaning preservation rests on the hard checks and the score gate".into()
            },
            signals,
        }
    }
}

pub mod review;

#[cfg(test)]
mod tests;
