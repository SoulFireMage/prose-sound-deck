//! Family 4, lexical stress regularity (spec §6, experimental): how regular the beat of stressed
//! syllables is, from dictionary stress with function words demoted.
//!
//! Each syllable gets a prominence: in a content word, primary stress 1, secondary 0.5,
//! unstressed 0; a one-syllable function word (the, of, and…) 0; a longer function word (about,
//! into…) 0.5 on its stressed syllable, else 0. A syllable counts as a beat at 0.5 or more.
//!
//! Windows are disjoint (spec §5.3: autocorrelation only on disjoint windows) and made of whole
//! words: a window closes before the word that would take it past `stress_window_syllables`, so
//! no word is split and sample spans never overlap (a single word longer than the window is a
//! window of its own). A segment's final window is kept if it holds at least half the size. A word with no pronunciation (a number, a symbol) breaks the run, as do
//! scenes, paragraphs when `window_break_at = paragraph`, and, for a filtered stream, excluded
//! material; smoothing never averages across those breaks.
//!
//! Names keep their stress (unlike the sound-recurrence signals, which mask them): a name is part
//! of the rhythm, and dropping it would join the syllables either side. Its pronunciation may be
//! guessed; the coverage says so.

use super::*;

/// Prominence of each syllable of a word, or None when it has no pronunciation.
fn prominence(w: &WordInfo) -> Option<Vec<f64>> {
    if w.pron.source == Source::Missing {
        return None;
    }
    let vowels: Vec<u8> = w.pron.phones.iter().filter(|p| p.is_vowel()).map(|p| p.stress).collect();
    if vowels.is_empty() {
        return None;
    }
    Some(if w.content {
        vowels
            .iter()
            .map(|&s| match s {
                1 => 1.0,
                2 => 0.5,
                _ => 0.0,
            })
            .collect()
    } else if vowels.len() == 1 {
        vec![0.0]
    } else {
        vowels.iter().map(|&s| if s == 1 { 0.5 } else { 0.0 }).collect()
    })
}

/// Autocorrelation at `lag`: Σ (x_t − m)(x_{t+lag} − m) / Σ (x_t − m)². None when the window is
/// flat or too short for the lag.
pub(super) fn autocorr(x: &[f64], lag: usize) -> Option<f64> {
    if x.len() < lag + 2 {
        return None;
    }
    let m = x.iter().sum::<f64>() / x.len() as f64;
    let den: f64 = x.iter().map(|v| (v - m) * (v - m)).sum();
    if den < 1e-12 {
        return None;
    }
    let num: f64 = (0..x.len() - lag).map(|t| (x[t] - m) * (x[t + lag] - m)).sum();
    Some(num / den)
}

/// Normalised pairwise variability index of the gaps between beats (in syllables):
/// 100 × mean of |d_k − d_{k+1}| / ((d_k + d_{k+1}) / 2). 0 for a perfectly even beat; up to 200.
/// None with fewer than three gaps.
pub(super) fn npvi(x: &[f64]) -> Option<f64> {
    let beats: Vec<usize> = x.iter().enumerate().filter(|(_, p)| **p >= 0.5).map(|(i, _)| i).collect();
    let gaps: Vec<f64> = beats.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    if gaps.len() < 3 {
        return None;
    }
    let sum: f64 = gaps.windows(2).map(|g| (g[0] - g[1]).abs() / ((g[0] + g[1]) / 2.0)).sum();
    Some(100.0 * sum / (gaps.len() - 1) as f64)
}

pub(super) const IDS: [&str; 3] = ["stress.npvi", "stress.ac2", "stress.ac3"];

pub(super) fn stress(ctx: &Ctx, stream: Stream) -> Vec<(&'static str, Series)> {
    let doc = ctx.doc;
    let cfg = ctx.cfg;
    let size = cfg.stress_window_syllables;
    let mut out: Vec<Vec<Sample>> = vec![Vec::new(); IDS.len()];
    // Which unbroken segment each sample comes from, so smoothing stays inside it.
    let mut groups: Vec<usize> = Vec::new();
    let mut segment = 0usize;
    let runs = word_runs(doc, stream, cfg.window_break_at == BreakAt::Paragraph, cfg.stream_bridge);
    for run in &runs {
        // Split the run into segments of (word, its syllables) at words with no pronunciation.
        let mut segments: Vec<Vec<(usize, Vec<f64>)>> = vec![Vec::new()];
        for &i in run {
            match prominence(&ctx.info[i]) {
                Some(ps) => segments.last_mut().unwrap().push((i, ps)),
                None => segments.push(Vec::new()),
            }
        }
        for seg in segments {
            segment += 1;
            let mut win: Vec<&(usize, Vec<f64>)> = Vec::new();
            let mut syl = 0usize;
            // `last`: the segment's final window, kept only if it holds at least half the size (an
            // earlier one closed early, before a long word, is always kept).
            let mut emit = |win: &[&(usize, Vec<f64>)], syl: usize, last: bool| {
                if win.is_empty() || (last && syl * 2 < size) {
                    return;
                }
                let x: Vec<f64> = win.iter().flat_map(|w| w.1.iter().copied()).collect();
                let ws: Vec<usize> = win.iter().map(|w| w.0).collect();
                let cov = coverage(ctx, &ws);
                let values = [npvi(&x), autocorr(&x, 2), autocorr(&x, 3)];
                for (k, v) in values.into_iter().enumerate() {
                    let mut s = window_sample(doc, &ws, v, x.len());
                    s.coverage = Some(cov.clone());
                    out[k].push(s);
                }
                groups.push(segment);
            };
            for w in &seg {
                if !win.is_empty() && syl + w.1.len() > size {
                    emit(&win, syl, false);
                    win.clear();
                    syl = 0;
                }
                syl += w.1.len();
                win.push(w);
            }
            emit(&win, syl, true);
        }
    }
    IDS.iter()
        .zip(out)
        .map(|(id, samples)| {
            let values: Vec<Option<f64>> = samples.iter().map(|s| s.value).collect();
            (*id, Series { summary: stats::summarise(&values), smoothed: stats::smooth(&values, &groups, cfg.smooth), samples })
        })
        .collect()
}
