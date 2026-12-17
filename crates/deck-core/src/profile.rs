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
    pub chapters: Vec<ChapterInfo>,
    /// signal id → stream → statistics
    pub signals: BTreeMap<String, BTreeMap<String, Stat>>,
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
    let mut v: Vec<f64> = values.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = quantile(&v, 0.5);
    let mad = med.map(|m| {
        let mut d: Vec<f64> = v.iter().map(|x| (x - m).abs()).collect();
        d.sort_by(|a, b| a.partial_cmp(b).unwrap());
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
fn ac1(seqs: &[Vec<&Sample>]) -> Option<f64> {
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
    if pairs < 3 || den == 0.0 {
        None
    } else {
        Some(round(num / den))
    }
}

fn spike_rate(seqs: &[Vec<&Sample>], lo: f64, hi: f64) -> Option<f64> {
    let vals: Vec<f64> = seqs.iter().flatten().filter_map(|s| s.value).collect();
    if vals.is_empty() {
        return None;
    }
    Some(round(vals.iter().filter(|&&x| x < lo || x > hi).count() as f64 / vals.len() as f64))
}

fn build_stat(per_chapter: &[&[Sample]]) -> Stat {
    let mut all: Vec<f64> = per_chapter.iter().flat_map(|s| s.iter().filter_map(|x| x.value)).collect();
    all.sort_by(|a, b| a.partial_cmp(b).unwrap());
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
        chapters: chapters.iter().map(|(n, r)| ChapterInfo { name: n.clone(), words: r.document.words }).collect(),
        signals,
    })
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
    for (id, sig) in &report.signals {
        let Some(pstreams) = profile.signals.get(*id) else { continue };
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
    Ok(Comparison { schema: COMPARE_SCHEMA, profile: profile.name.clone(), config_hash: profile.config_hash.clone(), signals })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::tests::mini;
    use crate::Config;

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
}
