//! Summary statistics and smoothing.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Summary {
    pub samples: usize,
    pub nulls: usize,
    pub mean: Option<f64>,
    pub sd: Option<f64>,
    pub median: Option<f64>,
    pub p10: Option<f64>,
    pub p90: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// Linear-interpolated quantile of sorted data.
pub fn quantile(sorted: &[f64], q: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let pos = q * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    Some(sorted[lo] + (sorted[hi] - sorted[lo]) * frac)
}

pub fn summarise(values: &[Option<f64>]) -> Summary {
    let mut v: Vec<f64> = values.iter().flatten().copied().filter(|x| x.is_finite()).collect();
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    let mean = if n > 0 { Some(v.iter().sum::<f64>() / n as f64) } else { None };
    let sd = if n > 1 {
        let m = mean.unwrap();
        Some((v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt())
    } else {
        None
    };
    Summary {
        samples: values.len(),
        nulls: values.len() - n,
        mean: mean.map(round),
        sd: sd.map(round),
        median: quantile(&v, 0.5).map(round),
        p10: quantile(&v, 0.1).map(round),
        p90: quantile(&v, 0.9).map(round),
        min: v.first().copied().map(round),
        max: v.last().copied().map(round),
    }
}

/// Centred moving average of width k over consecutive values that share a group (scene);
/// nulls are skipped; the result is null where the whole neighbourhood is null.
pub fn smooth(values: &[Option<f64>], groups: &[usize], k: usize) -> Vec<Option<f64>> {
    let n = values.len();
    let half = k / 2;
    (0..n)
        .map(|i| {
            if k <= 1 {
                return values[i];
            }
            let lo = i.saturating_sub(half);
            let hi = (i + half).min(n - 1);
            let mut sum = 0.0;
            let mut cnt = 0;
            for j in lo..=hi {
                if groups[j] != groups[i] {
                    continue;
                }
                if let Some(x) = values[j] {
                    sum += x;
                    cnt += 1;
                }
            }
            if cnt == 0 {
                None
            } else {
                Some(round(sum / cnt as f64))
            }
        })
        .collect()
}

/// Round to 6 decimal places, so output is stable and compact.
pub fn round(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_basics() {
        let s = summarise(&[Some(1.0), None, Some(3.0), Some(2.0)]);
        assert_eq!(s.samples, 4);
        assert_eq!(s.nulls, 1);
        assert_eq!(s.mean, Some(2.0));
        assert_eq!(s.median, Some(2.0));
        assert_eq!(s.sd, Some(1.0));
        assert_eq!(s.min, Some(1.0));
        assert_eq!(s.max, Some(3.0));
    }

    #[test]
    fn smoothing_respects_groups_and_nulls() {
        let v = [Some(1.0), Some(3.0), None, Some(10.0)];
        let g = [0, 0, 0, 1];
        let s = smooth(&v, &g, 3);
        assert_eq!(s, vec![Some(2.0), Some(2.0), Some(3.0), Some(10.0)]);
    }
}
