//! Profiles and comparison (spec §7): the distribution of every signal over a set of chapters,
//! robust z-scores, spike rates and lag-1 autocorrelation on disjoint windows.

use crate::analysis::{Report, Sample};
use crate::stats::{quantile, round};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PROFILE_SCHEMA: &str = "prosedeck.profile/0.1";
pub const COMPARE_SCHEMA: &str = "prosedeck.compare/0.1";

/// The constant that makes MAD a consistent estimator of the SD for normal data.
pub const MAD_SCALE: f64 = 1.4826;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Stat {
    pub samples: usize,
    pub median: Option<f64>,
    pub mad: Option<f64>,
    pub p05: Option<f64>,
    pub p25: Option<f64>,
    pub p50: Option<f64>,
    pub p75: Option<f64>,
    pub p95: Option<f64>,
    pub mean: Option<f64>,
    pub sd: Option<f64>,
    /// Share of disjoint windows outside p05–p95.
    pub spike_rate: Option<f64>,
    /// Lag-1 autocorrelation over disjoint windows within scenes.
    pub ac1: Option<f64>,
    /// Each chapter's median, for chapter-level spread.
    pub chapter_medians: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChapterInfo {
    pub name: String,
    pub words: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    pub schema: String,
    pub name: String,
    pub engine: String,
    /// The effective analysis configuration hash. Comparisons with another configuration are rejected.
    pub config_hash: String,
    /// Hash of the POS model the chapters were tagged with (none: no model). POS-dependent
    /// signals are only compared against chapters tagged with the same model. Absent in older
    /// profiles, which predate the check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos_model: Option<String>,
    /// Hashes of the dictionaries that measured the chapters. Mixing towards the profile with
    /// different ones is refused. Absent in older profiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<crate::lexicon::AssetHashes>,
    pub chapters: Vec<ChapterInfo>,
    /// signal id → stream → statistics
    pub signals: BTreeMap<String, BTreeMap<String, Stat>>,
    /// stream → signal pairs, for the advisory correlation report. Absent in older profiles.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub correlations: BTreeMap<String, Vec<Correlation>>,
}

/// Spearman correlation of two signals over aligned sentences, with a chapter bootstrap
/// 95% interval (null with fewer than three chapters).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Correlation {
    pub a: String,
    pub b: String,
    pub r: f64,
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    /// Sentences where both signals have a value.
    pub n: usize,
}

/// Robust z: (x − median) / (1.4826 · MAD). None when MAD is zero or missing.
pub fn robust_z(x: f64, median: f64, mad: f64) -> Option<f64> {
    let s = MAD_SCALE * mad;
    if s > 0.0 && s.is_finite() {
        Some((x - median) / s)
    } else {
        None
    }
}

/// Median and MAD of a set of values.
pub fn median_mad(values: &[f64]) -> (Option<f64>, Option<f64>) {
    let mut v: Vec<f64> = values.iter().copied().filter(|x| x.is_finite()).collect();
    v.sort_by(|a, b| a.total_cmp(b));
    let med = quantile(&v, 0.5);
    let mad = med.map(|m| {
        let mut d: Vec<f64> = v.iter().map(|x| (x - m).abs()).collect();
        d.sort_by(|a, b| a.total_cmp(b));
        quantile(&d, 0.5).unwrap_or(0.0)
    });
    (med, mad)
}

/// Samples whose spans do not overlap, taken greedily in order (overlapping windows inflate
/// autocorrelation and spike statistics).
pub fn disjoint(samples: &[Sample]) -> Vec<&Sample> {
    let mut out = Vec::new();
    let mut end = 0usize;
    for s in samples {
        if s.span[0] >= end || out.is_empty() {
            end = s.span[1];
            out.push(s);
        }
    }
    out
}

/// Lag-1 autocorrelation over the given (non-overlapping) window sequences, using their own mean.
pub(crate) fn ac1(seqs: &[Vec<&Sample>]) -> Option<f64> {
    let vals: Vec<f64> = seqs.iter().flatten().filter_map(|s| s.value).collect();
    if vals.is_empty() {
        return None;
    }
    let mean = vals.iter().sum::<f64>() / vals.len() as f64;
    let mut num = 0.0;
    let mut den = 0.0;
    let mut pairs = 0;
    for seq in seqs {
        for s in seq {
            if let Some(x) = s.value {
                den += (x - mean).powi(2);
            }
        }
        for w in seq.windows(2) {
            if w[0].scene != w[1].scene {
                continue;
            }
            if let (Some(a), Some(b)) = (w[0].value, w[1].value) {
                num += (a - mean) * (b - mean);
                pairs += 1;
            }
        }
    }
    // Floating-point noise from identical values is not variation.
    let noise = (1e-9 * mean.abs().max(1.0)).powi(2) * vals.len() as f64;
    if pairs < 3 || den <= noise {
        None
    } else {
        Some(round(num / den))
    }
}

pub(crate) fn spike_rate(seqs: &[Vec<&Sample>], lo: f64, hi: f64) -> Option<f64> {
    let vals: Vec<f64> = seqs.iter().flatten().filter_map(|s| s.value).collect();
    if vals.is_empty() {
        return None;
    }
    Some(round(vals.iter().filter(|&&x| x < lo || x > hi).count() as f64 / vals.len() as f64))
}

fn build_stat(per_chapter: &[&[Sample]]) -> Stat {
    let mut all: Vec<f64> = per_chapter.iter().flat_map(|s| s.iter().filter_map(|x| x.value)).filter(|x| x.is_finite()).collect();
    all.sort_by(|a, b| a.total_cmp(b));
    let n = all.len();
    let (median, mad) = median_mad(&all);
    let mean = if n > 0 { Some(all.iter().sum::<f64>() / n as f64) } else { None };
    let sd = if n > 1 {
        let m = mean.unwrap();
        Some((all.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt())
    } else {
        None
    };
    let q = |p: f64| quantile(&all, p).map(round);
    let seqs: Vec<Vec<&Sample>> = per_chapter.iter().map(|s| disjoint(s)).collect();
    let (p05, p95) = (quantile(&all, 0.05), quantile(&all, 0.95));
    let chapter_medians = per_chapter
        .iter()
        .filter_map(|s| {
            let v: Vec<f64> = s.iter().filter_map(|x| x.value).collect();
            median_mad(&v).0.map(round)
        })
        .collect();
    Stat {
        samples: n,
        median: median.map(round),
        mad: mad.map(round),
        p05: p05.map(round),
        p25: q(0.25),
        p50: q(0.5),
        p75: q(0.75),
        p95: p95.map(round),
        mean: mean.map(round),
        sd: sd.map(round),
        spike_rate: match (p05, p95) {
            (Some(lo), Some(hi)) => spike_rate(&seqs, lo, hi),
            _ => None,
        },
        ac1: ac1(&seqs),
        chapter_medians,
    }
}

/// Build a profile from analysed chapters (each report must include samples).
pub fn build(name: &str, chapters: &[(String, &Report)]) -> Result<Profile, String> {
    let first = chapters.first().ok_or("a profile needs at least one chapter")?;
    let hash = &first.1.version.config_hash;
    for (n, r) in chapters {
        if &r.version.config_hash != hash {
            return Err(format!("chapter '{n}' was analysed with a different configuration ({} vs {hash})", r.version.config_hash));
        }
        if !r.config.include_samples {
            return Err(format!("chapter '{n}' was analysed without samples"));
        }
        if r.version.assets.pos != first.1.version.assets.pos {
            return Err(format!("chapter '{n}' was tagged with a different POS model from '{}'", first.0));
        }
        if r.version.assets != first.1.version.assets {
            return Err(format!("chapter '{n}' was measured with different dictionaries from '{}'", first.0));
        }
    }
    let mut signals: BTreeMap<String, BTreeMap<String, Stat>> = BTreeMap::new();
    for (id, sig) in &first.1.signals {
        if sig.unavailable.is_some() {
            continue;
        }
        for stream in sig.streams.keys() {
            let per: Vec<&[Sample]> = chapters
                .iter()
                .filter_map(|(_, r)| r.signals.get(id).and_then(|s| s.streams.get(stream)).map(|x| x.samples.as_slice()))
                .collect();
            signals.entry(id.to_string()).or_default().insert(stream.to_string(), build_stat(&per));
        }
    }
    Ok(Profile {
        schema: PROFILE_SCHEMA.into(),
        name: name.into(),
        engine: env!("CARGO_PKG_VERSION").into(),
        config_hash: hash.clone(),
        pos_model: first.1.version.assets.pos.clone(),
        assets: Some(first.1.version.assets.clone()),
        chapters: chapters.iter().map(|(n, r)| ChapterInfo { name: n.clone(), words: r.document.words }).collect(),
        signals,
        correlations: correlations(chapters),
    })
}

// ---------------------------------------------------------------------------------------------
// Correlation (advisory): aligned sentence values, Spearman r, bootstrap by chapter
// ---------------------------------------------------------------------------------------------

/// The fewest shared sentences for a correlation to be reported.
pub const MIN_CORRELATION_N: usize = 20;
const BOOTSTRAP: usize = 200;

/// Each signal's value on each sentence of one chapter: the mean of the samples that cover it.
fn sentence_values(r: &Report, id: &str, stream: &str) -> Option<Vec<Option<f64>>> {
    let samples = &r.signals.get(id)?.streams.get(stream)?.samples;
    let n = r.document.sentences;
    // Sample values carry six decimals, so they are summed exactly as integer millionths: two
    // sentences whose means are equal get exactly equal values, and so the same rank.
    let mut sum = vec![0i128; n];
    let mut cnt = vec![0i128; n];
    for s in samples {
        let Some(v) = s.value.filter(|v| v.is_finite()) else { continue };
        let micro = (v * 1e6).round() as i128;
        for si in s.sentences[0]..=s.sentences[1].min(n.saturating_sub(1)) {
            sum[si] += micro;
            cnt[si] += 1;
        }
    }
    Some(sum.iter().zip(&cnt).map(|(&s, &c)| (c > 0).then(|| s as f64 / c as f64 / 1e6)).collect())
}

/// Average ranks (ties share the mean rank).
fn ranks(x: &[f64]) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..x.len()).collect();
    idx.sort_by(|&a, &b| x[a].total_cmp(&x[b]));
    let mut out = vec![0.0; x.len()];
    let mut i = 0;
    while i < idx.len() {
        let mut j = i;
        while j + 1 < idx.len() && x[idx[j + 1]] == x[idx[i]] {
            j += 1;
        }
        let r = (i + j) as f64 / 2.0 + 1.0;
        for k in i..=j {
            out[idx[k]] = r;
        }
        i = j + 1;
    }
    out
}

fn pearson(x: &[f64], y: &[f64]) -> Option<f64> {
    let n = x.len() as f64;
    let (mx, my) = (x.iter().sum::<f64>() / n, y.iter().sum::<f64>() / n);
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (a, b) in x.iter().zip(y) {
        sxy += (a - mx) * (b - my);
        sxx += (a - mx) * (a - mx);
        syy += (b - my) * (b - my);
    }
    (sxx > 0.0 && syy > 0.0).then(|| sxy / (sxx * syy).sqrt())
}

/// Spearman r over the pairs where both values are finite.
pub fn spearman(pairs: &[(f64, f64)]) -> Option<f64> {
    let pairs: Vec<(f64, f64)> = pairs.iter().copied().filter(|(a, b)| a.is_finite() && b.is_finite()).collect();
    if pairs.len() < 3 {
        return None;
    }
    let x: Vec<f64> = pairs.iter().map(|p| p.0).collect();
    let y: Vec<f64> = pairs.iter().map(|p| p.1).collect();
    pearson(&ranks(&x), &ranks(&y))
}

/// One pair's complete observations, sorted once by each variable, so that the Spearman r of
/// any chapter resample (each chapter counted as often as it was drawn) needs no new sort.
struct PairRows {
    x: Vec<f64>,
    y: Vec<f64>,
    ch: Vec<usize>,
    by_x: Vec<usize>,
    by_y: Vec<usize>,
}

impl PairRows {
    fn new(rows: Vec<(f64, f64, usize)>) -> Self {
        let x: Vec<f64> = rows.iter().map(|r| r.0).collect();
        let y: Vec<f64> = rows.iter().map(|r| r.1).collect();
        let ch = rows.iter().map(|r| r.2).collect();
        let mut by_x: Vec<usize> = (0..rows.len()).collect();
        by_x.sort_by(|&a, &b| x[a].total_cmp(&x[b]));
        let mut by_y: Vec<usize> = (0..rows.len()).collect();
        by_y.sort_by(|&a, &b| y[a].total_cmp(&y[b]));
        PairRows { x, y, ch, by_x, by_y }
    }

    /// Mid-ranks of the multiset in which row i appears w[ch[i]] times.
    fn weighted_ranks(&self, v: &[f64], order: &[usize], w: &[f64]) -> Vec<f64> {
        let mut out = vec![0.0; v.len()];
        let mut done = 0.0;
        let mut i = 0;
        while i < order.len() {
            let mut j = i;
            let mut weight = 0.0;
            while j < order.len() && v[order[j]] == v[order[i]] {
                weight += w[self.ch[order[j]]];
                j += 1;
            }
            let mid = done + (weight + 1.0) / 2.0;
            for &k in &order[i..j] {
                out[k] = mid;
            }
            done += weight;
            i = j;
        }
        out
    }

    /// Spearman r of a resample: chapter c weighted w[c].
    fn resampled(&self, w: &[f64]) -> Option<f64> {
        let rx = self.weighted_ranks(&self.x, &self.by_x, w);
        let ry = self.weighted_ranks(&self.y, &self.by_y, w);
        let (mut n, mut sx, mut sy) = (0.0, 0.0, 0.0);
        for i in 0..rx.len() {
            let wi = w[self.ch[i]];
            n += wi;
            sx += wi * rx[i];
            sy += wi * ry[i];
        }
        if n < 3.0 {
            return None;
        }
        let (mx, my) = (sx / n, sy / n);
        let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
        for i in 0..rx.len() {
            let wi = w[self.ch[i]];
            sxy += wi * (rx[i] - mx) * (ry[i] - my);
            sxx += wi * (rx[i] - mx) * (rx[i] - mx);
            syy += wi * (ry[i] - my) * (ry[i] - my);
        }
        (sxx > 0.0 && syy > 0.0).then(|| sxy / (sxx * syy).sqrt())
    }
}

fn correlations(chapters: &[(String, &Report)]) -> BTreeMap<String, Vec<Correlation>> {
    let mut out = BTreeMap::new();
    let Some((_, first)) = chapters.first() else { return out };
    let streams: Vec<&str> = first.signals.values().flat_map(|s| s.streams.keys().copied()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    for stream in streams {
        // signal → per chapter → per sentence value
        let ids: Vec<&str> = first.signals.iter().filter(|(_, s)| s.unavailable.is_none() && s.streams.contains_key(stream)).map(|(id, _)| *id).collect();
        let table: Vec<Vec<Vec<Option<f64>>>> = ids
            .iter()
            .map(|id| chapters.iter().map(|(_, r)| sentence_values(r, id, stream).unwrap_or_default()).collect())
            .collect();
        let all: Vec<usize> = (0..chapters.len()).collect();
        // The bootstrap draws whole chapters with replacement, the same draws for every pair:
        // each draw becomes a weight per chapter (how many times it was drawn).
        let mut seed: u64 = 0xc0_77e1_u64.wrapping_add(chapters.len() as u64);
        let draws: Vec<Vec<f64>> = if chapters.len() >= 3 {
            (0..BOOTSTRAP)
                .map(|_| {
                    let mut w = vec![0.0; chapters.len()];
                    for _ in 0..chapters.len() {
                        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                        w[(seed >> 33) as usize % chapters.len()] += 1.0;
                    }
                    w
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut list = Vec::new();
        for a in 0..ids.len() {
            for b in a + 1..ids.len() {
                let rows: Vec<(f64, f64, usize)> = all
                    .iter()
                    .flat_map(|&c| {
                        let (xa, xb) = (&table[a][c], &table[b][c]);
                        xa.iter().zip(xb).filter_map(move |(p, q)| Some(((*p)?, (*q)?, c)))
                    })
                    .collect();
                if rows.len() < MIN_CORRELATION_N {
                    continue;
                }
                let pr = PairRows::new(rows);
                let Some(r) = pr.resampled(&vec![1.0; chapters.len()]) else { continue };
                let mut boot: Vec<f64> = draws.iter().filter_map(|w| pr.resampled(w)).collect();
                boot.sort_by(|x, y| x.total_cmp(y));
                let (lo, hi) = if boot.len() >= BOOTSTRAP / 2 { (quantile(&boot, 0.025).map(round), quantile(&boot, 0.975).map(round)) } else { (None, None) };
                list.push(Correlation { a: ids[a].into(), b: ids[b].into(), r: round(r), lo, hi, n: pr.x.len() });
            }
        }
        list.sort_by(|x, y| y.r.abs().total_cmp(&x.r.abs()).then_with(|| (&x.a, &x.b).cmp(&(&y.a, &y.b))));
        out.insert(stream.to_string(), list);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Comparison
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct Run {
    pub span: [usize; 2],
    pub paragraphs: [usize; 2],
    pub samples: usize,
    /// "high" or "low"
    pub side: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct SignalCompare {
    pub samples: usize,
    pub median: Option<f64>,
    pub profile_median: Option<f64>,
    /// Robust z of the chapter median against the profile's sample distribution.
    pub z: Option<f64>,
    /// Robust z of the chapter median against the profile's chapter medians (3+ chapters).
    pub z_chapter: Option<f64>,
    /// below, within or above the profile's p25–p75 band.
    pub position: &'static str,
    pub spike_rate: Option<f64>,
    pub profile_spike_rate: Option<f64>,
    pub ac1: Option<f64>,
    pub profile_ac1: Option<f64>,
    /// Runs of 2+ consecutive smoothed samples outside the profile's p05–p95.
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Comparison {
    pub schema: &'static str,
    pub profile: String,
    pub config_hash: String,
    /// signal → stream → comparison
    pub signals: BTreeMap<String, BTreeMap<String, SignalCompare>>,
    /// POS-dependent signals left out because the chapter and the profile were tagged with
    /// different POS models (or the profile predates the check), and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_reason: Option<String>,
}

/// Compare an analysed chapter against a profile. `min_samples`: below this, z is null.
pub fn compare(report: &Report, profile: &Profile, min_samples: usize) -> Result<Comparison, String> {
    if !report.config.include_samples {
        return Err("the report was made without window samples (include_samples = false), so it cannot be compared".into());
    }
    if report.version.config_hash != profile.config_hash {
        return Err(format!(
            "the chapter was analysed with configuration {} but profile '{}' was built with {}; use the same deck.toml",
            report.version.config_hash, profile.name, profile.config_hash
        ));
    }
    let mut signals: BTreeMap<String, BTreeMap<String, SignalCompare>> = BTreeMap::new();
    let pos_differs = profile.pos_model != report.version.assets.pos;
    let mut skipped = Vec::new();
    for (id, sig) in &report.signals {
        let Some(pstreams) = profile.signals.get(*id) else { continue };
        if pos_differs && crate::catalogue::meta(id).is_some_and(|m| m.needs == "pos") {
            skipped.push(id.to_string());
            continue;
        }
        for (stream, series) in &sig.streams {
            let Some(ps) = pstreams.get(*stream) else { continue };
            let vals: Vec<f64> = series.samples.iter().filter_map(|s| s.value).collect();
            let (median, _) = median_mad(&vals);
            let enough = vals.len() >= min_samples;
            let z = match (median, ps.median, ps.mad, enough) {
                (Some(x), Some(m), Some(d), true) => robust_z(x, m, d).map(round),
                _ => None,
            };
            let z_chapter = if ps.chapter_medians.len() >= 3 && enough {
                let (cm, cmad) = median_mad(&ps.chapter_medians);
                match (median, cm, cmad) {
                    (Some(x), Some(m), Some(d)) => robust_z(x, m, d).map(round),
                    _ => None,
                }
            } else {
                None
            };
            let position = match (median, ps.p25, ps.p75) {
                (Some(x), Some(lo), _) if x < lo => "below",
                (Some(x), _, Some(hi)) if x > hi => "above",
                (Some(_), Some(_), Some(_)) => "within",
                _ => "unknown",
            };
            let seq = disjoint(&series.samples);
            let mut runs = Vec::new();
            if let (Some(lo), Some(hi)) = (ps.p05, ps.p95) {
                let mut cur: Option<(usize, usize, &'static str)> = None; // (first, last, side)
                let close = |cur: &mut Option<(usize, usize, &'static str)>, runs: &mut Vec<Run>| {
                    if let Some((a, b, side)) = cur.take() {
                        if b > a {
                            let (sa, sb) = (&series.samples[a], &series.samples[b]);
                            runs.push(Run { span: [sa.span[0], sb.span[1]], paragraphs: [sa.paragraphs[0], sb.paragraphs[1]], samples: b - a + 1, side });
                        }
                    }
                };
                for (i, v) in series.smoothed.iter().enumerate() {
                    let side = match v {
                        Some(x) if *x > hi => Some("high"),
                        Some(x) if *x < lo => Some("low"),
                        _ => None,
                    };
                    let same_scene = |a: usize| series.samples[a].scene == series.samples[i].scene;
                    match (side, &mut cur) {
                        (Some(s), Some((a, b, cs))) if *cs == s && *b + 1 == i && same_scene(*a) => *b = i,
                        (Some(s), _) => {
                            close(&mut cur, &mut runs);
                            cur = Some((i, i, s));
                        }
                        (None, _) => close(&mut cur, &mut runs),
                    }
                }
                close(&mut cur, &mut runs);
            }
            signals.entry(id.to_string()).or_default().insert(
                stream.to_string(),
                SignalCompare {
                    samples: vals.len(),
                    median: median.map(round),
                    profile_median: ps.median,
                    z,
                    z_chapter,
                    position,
                    spike_rate: match (ps.p05, ps.p95) {
                        (Some(lo), Some(hi)) => spike_rate(std::slice::from_ref(&seq), lo, hi),
                        _ => None,
                    },
                    profile_spike_rate: ps.spike_rate,
                    ac1: ac1(&[seq]),
                    profile_ac1: ps.ac1,
                    runs,
                },
            );
        }
    }
    let skipped_reason = (!skipped.is_empty()).then(|| match (&profile.pos_model, &report.version.assets.pos) {
        (None, _) => format!("profile '{}' does not record its POS model; rebuild it to compare POS signals", profile.name),
        (Some(_), None) => format!("no POS model is loaded for this chapter, while profile '{}' was built with one", profile.name),
        (Some(_), Some(_)) => format!("profile '{}' was tagged with a different POS model; rebuild it with this one, or use --pos-model", profile.name),
    });
    Ok(Comparison { schema: COMPARE_SCHEMA, profile: profile.name.clone(), config_hash: profile.config_hash.clone(), signals, skipped, skipped_reason })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::tests::mini;
    use crate::Config;

    #[test]
    fn ranks_share_ties_and_spearman_is_monotone() {
        assert_eq!(ranks(&[10.0, 20.0, 20.0, 5.0]), vec![2.0, 3.5, 3.5, 1.0]);
        let pairs: Vec<(f64, f64)> = (1..=10).map(|i| (i as f64, (i * i) as f64)).collect();
        assert!((spearman(&pairs).unwrap() - 1.0).abs() < 1e-12);
        let inv: Vec<(f64, f64)> = (1..=10).map(|i| (i as f64, -(i as f64).exp())).collect();
        assert!((spearman(&inv).unwrap() + 1.0).abs() < 1e-12);
        assert_eq!(spearman(&[(1.0, 1.0), (2.0, 1.0), (3.0, 1.0)]), None, "a constant has no correlation");
    }

    #[test]
    fn weighted_resample_equals_explicit_duplication() {
        // Chapter 0 drawn twice, chapter 1 once, chapter 2 not at all; with ties.
        let rows = vec![(1.0, 2.0, 0), (2.0, 2.0, 0), (3.0, 1.0, 1), (3.0, 5.0, 1), (9.0, 4.0, 2), (4.0, 3.0, 0)];
        let pr = PairRows::new(rows.clone());
        let w = [2.0, 1.0, 0.0];
        let mut expanded = Vec::new();
        for &(x, y, c) in &rows {
            for _ in 0..w[c] as usize {
                expanded.push((x, y));
            }
        }
        let want = spearman(&expanded).unwrap();
        let got = pr.resampled(&w).unwrap();
        assert!((want - got).abs() < 1e-12, "{want} vs {got}");
        // Unit weights are the plain Spearman r.
        let plain: Vec<(f64, f64)> = rows.iter().map(|r| (r.0, r.1)).collect();
        assert!((pr.resampled(&[1.0, 1.0, 1.0]).unwrap() - spearman(&plain).unwrap()).abs() < 1e-12);
        // Non-finite values are dropped, not a panic.
        assert_eq!(spearman(&[(1.0, 1.0), (f64::NAN, 2.0), (3.0, 3.0)]), None);
    }

    #[test]
    fn correlations_need_three_chapters_for_intervals() {
        let lex = mini();
        let cfg = Config::default();
        let text = "The cat sat on the mat. ".repeat(30) + &"A dog ran far away, quickly. ".repeat(30);
        let r1 = crate::analyze(&text, &lex, &cfg).unwrap();
        let two = build("two", &[("a".into(), &r1), ("b".into(), &r1)]).unwrap();
        let list = &two.correlations["all"];
        let c = list.iter().find(|c| c.a == "pause.comma" && c.b == "pause.density").expect("pair present");
        assert!(c.r > 0.9 && c.lo.is_none() && c.hi.is_none(), "{c:?}");
        let three = build("three", &[("a".into(), &r1), ("b".into(), &r1), ("c".into(), &r1)]).unwrap();
        let c = three.correlations["all"].iter().find(|c| c.a == "pause.comma" && c.b == "pause.density").unwrap();
        assert!(c.lo.is_some() && c.lo <= Some(c.r) && c.hi >= Some(c.r), "{c:?}");
        // Sorted by strength.
        let rs: Vec<f64> = three.correlations["all"].iter().map(|c| c.r.abs()).collect();
        assert!(rs.windows(2).all(|w| w[0] >= w[1]));
        // Older profiles without the table still load.
        let mut v = serde_json::to_value(&three).unwrap();
        v.as_object_mut().unwrap().remove("correlations");
        let back: Profile = serde_json::from_value(v).unwrap();
        assert!(back.correlations.is_empty());
    }

    #[test]
    fn robust_z_and_mad() {
        let (m, d) = median_mad(&[1.0, 2.0, 3.0, 4.0, 100.0]);
        assert_eq!((m, d), (Some(3.0), Some(1.0)));
        assert!((robust_z(3.0 + MAD_SCALE, 3.0, 1.0).unwrap() - 1.0).abs() < 1e-12);
        assert_eq!(robust_z(5.0, 3.0, 0.0), None);
    }

    #[test]
    fn disjoint_skips_overlaps() {
        let s = |a, b| Sample { span: [a, b], sentences: [0, 0], paragraphs: [0, 0], scene: 0, value: Some(1.0), n: 1, coverage: None };
        let v = vec![s(0, 10), s(5, 15), s(10, 20), s(12, 30), s(20, 30)];
        let d: Vec<[usize; 2]> = disjoint(&v).iter().map(|x| x.span).collect();
        assert_eq!(d, vec![[0, 10], [10, 20], [20, 30]]);
    }

    #[test]
    fn ac1_of_alternating_series_is_negative() {
        let s = |i: usize, v: f64| Sample { span: [i * 10, i * 10 + 10], sentences: [0, 0], paragraphs: [0, 0], scene: 0, value: Some(v), n: 1, coverage: None };
        let v: Vec<Sample> = (0..10).map(|i| s(i, if i % 2 == 0 { 1.0 } else { -1.0 })).collect();
        let seq = disjoint(&v);
        assert!(ac1(&[seq]).unwrap() < -0.8);
    }

    #[test]
    fn build_and_compare() {
        let lx = mini();
        let cfg = Config::default();
        let a = crate::analyze("The cat sat. The dog ran far away from the cat. A cat.", &lx, &cfg).unwrap();
        let b = crate::analyze("Stop. The dark tree stood by the deep stone street for a long time.", &lx, &cfg).unwrap();
        let p = build("t", &[("a".into(), &a), ("b".into(), &b)]).unwrap();
        assert_eq!(p.chapters.len(), 2);
        let st = &p.signals["sentence.length"]["all"];
        assert_eq!(st.samples, 5);
        assert_eq!(st.chapter_medians.len(), 2);
        let c = compare(&a, &p, 1).unwrap();
        assert!(c.signals["sentence.length"]["all"].median.is_some());
        // A different configuration is rejected.
        let other = crate::analyze("The cat sat.", &lx, &Config { window_words: 6, ..Config::default() }).unwrap();
        assert!(compare(&other, &p, 1).is_err());
        assert!(build("x", &[("a".into(), &a), ("o".into(), &other)]).is_err());
    }

    #[test]
    fn pos_signals_are_only_compared_under_the_same_model() {
        let cfg = Config::default();
        let text = "The old dog ran very fast down the long road. ".repeat(40);
        let with = |dict: &[(&str, &str)]| {
            let mut lx = mini();
            lx.load_tagger(&crate::pos::Tagger::from_dict(dict).to_bytes()).unwrap();
            crate::analyze(&text, &lx, &cfg).unwrap()
        };
        let a = with(&[("old", "ADJ"), ("long", "ADJ"), ("ran", "VERB")]);
        let b = with(&[("old", "ADJ"), ("long", "ADJ"), ("ran", "VERB"), ("fast", "ADV")]);
        let p = build("t", &[("a".into(), &a)]).unwrap();
        assert!(p.pos_model.is_some());
        // Same model: everything is compared.
        let same = compare(&a, &p, 1).unwrap();
        assert!(same.skipped.is_empty() && same.signals.contains_key("orn.adj_density"));
        // Another model: the POS signals are left out, the rest still compared.
        let other = compare(&b, &p, 1).unwrap();
        assert!(other.skipped.contains(&"orn.adj_density".to_string()) && other.skipped_reason.is_some());
        assert!(!other.signals.contains_key("orn.adj_density") && other.signals.contains_key("sentence.length"));
        // Chapters tagged by different models cannot share a profile.
        assert!(build("x", &[("a".into(), &a), ("b".into(), &b)]).is_err());
        // An older profile without the record compares everything except the POS signals.
        let mut old = p.clone();
        old.pos_model = None;
        assert!(compare(&a, &old, 1).unwrap().skipped_reason.unwrap().contains("rebuild"));
    }
}
