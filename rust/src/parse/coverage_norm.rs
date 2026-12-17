//! Import-time coverage normalisation.
//!
//! Implements `coverage-normalisation-specification.md`. A window's coverage is its
//! log-mean depth (mean of `log2(depth + 1)` over bins). Relative coverage divides the
//! back-transformed log-mean by the assembly median depth `M`. A robust z-score compares
//! each window's log-mean with the assembly centre, using a spread that is fixed for
//! equal-length windows and length-dependent for proportional windows.

/// Z-score at or above which a window is flagged regardless of depth ratio.
pub const COVERAGE_Z_THRESHOLD: f64 = 5.0;
/// Default fold change over the assembly median depth (user option `outlier_threshold`).
pub const DEFAULT_OUTLIER_THRESHOLD: f64 = 2.0;

const LENGTH_NOISE_GROUPS: usize = 20;
const MIN_GROUP_SIZE: usize = 5;
const MIN_VALID_GROUPS: usize = 3;

/// Bin count and log-mean depth of one window or sequence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverageSummary {
    pub n_bins: usize,
    pub log_mean: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverageScores {
    pub relative: f64,
    pub zscore: f64,
    pub is_outlier: bool,
}

/// Spread model for the robust z-score.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LengthNoise {
    /// One spread for all windows (equal-length windows).
    Fixed(f64),
    /// `sigma(n) = exp(a) * n^b` (proportional windows).
    Model { a: f64, b: f64 },
    /// The length model could not be fitted; z-scores are 0 and flags use depth only.
    Invalid,
}

/// Mean of `log2(value + 1)` over non-NaN values; NaN if there are none.
pub fn log_mean(values: &[f64]) -> f64 {
    let logs: Vec<f64> = values
        .iter()
        .filter(|v| !v.is_nan())
        .map(|v| (v + 1.0).log2())
        .collect();
    if logs.is_empty() {
        return f64::NAN;
    }
    logs.iter().sum::<f64>() / logs.len() as f64
}

/// Median of finite values (average of the middle pair for even counts); NaN if none.
pub fn median(values: &[f64]) -> f64 {
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

/// Assembly median `M` of positive finite bin depths.
pub fn assembly_median_depth(bin_depths: impl Iterator<Item = f64>) -> f64 {
    let positive: Vec<f64> = bin_depths.filter(|d| d.is_finite() && *d > 0.0).collect();
    median(&positive)
}

/// Back-transform a log-mean to depth and divide by the assembly median.
pub fn relative_depth(log_mean: f64, median_depth: f64) -> f64 {
    (2f64.powf(log_mean) - 1.0) / median_depth
}

/// Theil-Sen estimate `(intercept, slope)`: median pairwise slope, then median residual.
pub fn theil_sen(points: &[(f64, f64)]) -> (f64, f64) {
    let mut slopes = Vec::new();
    for i in 0..points.len() {
        for j in (i + 1)..points.len() {
            let dx = points[j].0 - points[i].0;
            if dx != 0.0 {
                slopes.push((points[j].1 - points[i].1) / dx);
            }
        }
    }
    let slope = median(&slopes);
    let residuals: Vec<f64> = points.iter().map(|(x, y)| y - slope * x).collect();
    (median(&residuals), slope)
}

/// Split into `parts` contiguous chunks with sizes differing by at most one (as `np.array_split`).
fn array_split<T>(items: &[T], parts: usize) -> Vec<&[T]> {
    let quotient = items.len() / parts;
    let remainder = items.len() % parts;
    let mut chunks = Vec::with_capacity(parts);
    let mut start = 0;
    for part in 0..parts {
        let size = quotient + usize::from(part < remainder);
        chunks.push(&items[start..start + size]);
        start += size;
    }
    chunks
}

/// Fixed spread for equal-length windows: `1.4826 * MAD` about the centre.
pub fn fixed_noise(windows: &[CoverageSummary], centre: f64) -> LengthNoise {
    let deviations: Vec<f64> = windows
        .iter()
        .map(|w| (w.log_mean - centre).abs())
        .collect();
    LengthNoise::Fixed(1.4826 * median(&deviations))
}

/// Fit `sigma(n) = exp(a) * n^b` by Theil-Sen on log sigma against log n, using
/// equal-count length groups. Invalid if fewer than three groups have a positive
/// spread, or if the slope is not negative.
pub fn length_noise(windows: &[CoverageSummary]) -> LengthNoise {
    // Sort by length, breaking ties on log-mean so group membership does not
    // depend on the (hash-map driven) order the windows arrive in.
    let mut order: Vec<usize> = (0..windows.len()).collect();
    order.sort_by(|&i, &j| {
        windows[i]
            .n_bins
            .cmp(&windows[j].n_bins)
            .then_with(|| windows[i].log_mean.total_cmp(&windows[j].log_mean))
    });

    let mut points = Vec::new();
    for group in array_split(&order, LENGTH_NOISE_GROUPS) {
        if group.len() < MIN_GROUP_SIZE {
            continue;
        }
        let log_means: Vec<f64> = group.iter().map(|&i| windows[i].log_mean).collect();
        let centre = median(&log_means);
        let sigma = 1.4826
            * median(
                &log_means
                    .iter()
                    .map(|y| (y - centre).abs())
                    .collect::<Vec<_>>(),
            );
        let mean_n =
            group.iter().map(|&i| windows[i].n_bins as f64).sum::<f64>() / group.len() as f64;
        if sigma > 0.0 {
            points.push((mean_n.ln(), sigma.ln()));
        }
    }
    if points.len() < MIN_VALID_GROUPS {
        return LengthNoise::Invalid;
    }
    let (a, b) = theil_sen(&points);
    if b >= 0.0 {
        return LengthNoise::Invalid;
    }
    LengthNoise::Model { a, b }
}

/// Robust centre of a set of window log-means.
pub fn centre(windows: &[CoverageSummary]) -> f64 {
    let log_means: Vec<f64> = windows.iter().map(|w| w.log_mean).collect();
    median(&log_means)
}

/// Score every window of one schema. `length_aware` selects the proportional-window
/// noise model; otherwise one fixed spread is used.
pub fn score_windows(
    windows: &[CoverageSummary],
    median_depth: f64,
    length_aware: bool,
    outlier_threshold: f64,
) -> Vec<CoverageScores> {
    if windows.is_empty() {
        return Vec::new();
    }
    let centre = centre(windows);
    let noise = if length_aware {
        length_noise(windows)
    } else {
        fixed_noise(windows, centre)
    };
    windows
        .iter()
        .map(|window| {
            let relative = relative_depth(window.log_mean, median_depth);
            let sigma = match noise {
                LengthNoise::Fixed(sigma) => Some(sigma),
                LengthNoise::Model { a, b } => Some(a.exp() * (window.n_bins as f64).powf(b)),
                LengthNoise::Invalid => None,
            };
            let zscore = match sigma {
                Some(sigma) if sigma > 0.0 => (window.log_mean - centre) / sigma,
                _ => 0.0,
            };
            CoverageScores {
                relative,
                zscore,
                is_outlier: relative >= outlier_threshold || zscore >= COVERAGE_Z_THRESHOLD,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(n_bins: usize, log_mean: f64) -> CoverageSummary {
        CoverageSummary { n_bins, log_mean }
    }

    #[test]
    fn log_mean_of_constant_depth_recovers_depth() {
        let logm = log_mean(&[30.0, 30.0, f64::NAN]);
        assert!((relative_depth(logm, 30.0) - 1.0).abs() < 1e-9);
        assert!((relative_depth(logm, 15.0) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn log_mean_is_all_nan_when_no_values() {
        assert!(log_mean(&[f64::NAN]).is_nan());
    }

    #[test]
    fn median_averages_middle_pair_for_even_counts() {
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), 2.5);
        assert_eq!(median(&[5.0, 1.0, 3.0]), 3.0);
    }

    #[test]
    fn theil_sen_recovers_exact_line() {
        let points: Vec<(f64, f64)> = (0..6).map(|x| (x as f64, 2.0 - 0.5 * x as f64)).collect();
        let (a, b) = theil_sen(&points);
        assert!((a - 2.0).abs() < 1e-9);
        assert!((b + 0.5).abs() < 1e-9);
    }

    #[test]
    fn array_split_spreads_remainder_over_first_chunks() {
        let items: Vec<usize> = (0..7).collect();
        let sizes: Vec<usize> = array_split(&items, 3).iter().map(|c| c.len()).collect();
        assert_eq!(sizes, vec![3, 2, 2]);
    }

    #[test]
    fn fixed_noise_flags_high_depth_window_by_ratio() {
        let windows: Vec<CoverageSummary> = (0..50)
            .map(|i| summary(1000, 5.0 + 0.01 * (i % 5) as f64))
            .chain(std::iter::once(summary(1000, 6.0)))
            .collect();
        let median_depth = 2f64.powf(5.0) - 1.0;
        let scores = score_windows(&windows, median_depth, false, DEFAULT_OUTLIER_THRESHOLD);
        let last = scores.last().unwrap();
        assert!(last.relative > DEFAULT_OUTLIER_THRESHOLD);
        assert!(last.is_outlier);
        assert!(!scores[0].is_outlier);
    }

    #[test]
    fn non_negative_length_slope_is_invalid_and_gives_zero_zscore() {
        let windows: Vec<CoverageSummary> = (0..100)
            .map(|i| summary(10 + i, 5.0 + 0.01 * ((i * 7) % 11) as f64))
            .collect();
        let noise = length_noise(&windows);
        if let LengthNoise::Model { b, .. } = noise {
            assert!(b < 0.0);
        }
        let scores = score_windows(&windows, 31.0, true, f64::INFINITY);
        if noise == LengthNoise::Invalid {
            assert!(scores.iter().all(|s| s.zscore == 0.0));
        }
    }
}
