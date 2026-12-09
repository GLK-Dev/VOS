//! Deterministic statistics: a seeded PRNG and percentile bootstrap.
//!
//! The PRNG is SplitMix64, so the same seed always produces the same interval
//! on every platform. No external RNG crate is needed.

use serde::{Deserialize, Serialize};

use crate::{BenchError, Result};

/// SplitMix64 pseudo-random generator (deterministic, not cryptographic).
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform index in `0..n` (n must be > 0). Uses rejection sampling to
    /// avoid modulo bias.
    pub fn next_index(&mut self, n: usize) -> usize {
        let n64 = n as u64;
        let zone = u64::MAX - (u64::MAX % n64);
        loop {
            let x = self.next_u64();
            if x < zone {
                return (x % n64) as usize;
            }
        }
    }
}

/// Settings for a percentile bootstrap.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BootstrapConfig {
    pub resamples: usize,
    pub confidence: f64,
    pub seed: u64,
}

impl Default for BootstrapConfig {
    fn default() -> Self {
        Self {
            resamples: 10_000,
            confidence: 0.95,
            seed: 0x5EED_0B05,
        }
    }
}

/// A point estimate with a percentile confidence interval.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ConfidenceInterval {
    pub estimate: f64,
    pub lower: f64,
    pub upper: f64,
    pub confidence: f64,
    pub resamples: usize,
}

impl ConfidenceInterval {
    /// True if the interval lies strictly above zero.
    pub fn excludes_zero_positive(&self) -> bool {
        self.lower > 0.0
    }

    /// True if the interval lies strictly below zero.
    pub fn excludes_zero_negative(&self) -> bool {
        self.upper < 0.0
    }
}

fn validate(samples: &[f64], cfg: &BootstrapConfig) -> Result<()> {
    if samples.is_empty() {
        return Err(BenchError::Invalid(
            "bootstrap needs at least one sample".to_string(),
        ));
    }
    if cfg.resamples == 0 {
        return Err(BenchError::Invalid(
            "bootstrap needs at least one resample".to_string(),
        ));
    }
    if !(cfg.confidence > 0.0 && cfg.confidence < 1.0) {
        return Err(BenchError::Invalid(format!(
            "confidence must be in (0, 1), got {}",
            cfg.confidence
        )));
    }
    if samples.iter().any(|x| !x.is_finite()) {
        return Err(BenchError::Invalid(
            "bootstrap samples must be finite".to_string(),
        ));
    }
    Ok(())
}

fn percentile(sorted: &[f64], q: f64) -> f64 {
    let last = sorted.len() - 1;
    let pos = q * last as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    sorted[lo] + (sorted[hi.min(last)] - sorted[lo]) * frac
}

/// Percentile bootstrap confidence interval for the mean of `samples`.
pub fn bootstrap_mean_ci(samples: &[f64], cfg: &BootstrapConfig) -> Result<ConfidenceInterval> {
    validate(samples, cfg)?;
    let n = samples.len();
    let estimate = samples.iter().sum::<f64>() / n as f64;
    let mut rng = SplitMix64::new(cfg.seed);
    let mut means = Vec::with_capacity(cfg.resamples);
    for _ in 0..cfg.resamples {
        let mut sum = 0.0;
        for _ in 0..n {
            sum += samples[rng.next_index(n)];
        }
        means.push(sum / n as f64);
    }
    means.sort_by(f64::total_cmp);
    let alpha = 1.0 - cfg.confidence;
    Ok(ConfidenceInterval {
        estimate,
        lower: percentile(&means, alpha / 2.0),
        upper: percentile(&means, 1.0 - alpha / 2.0),
        confidence: cfg.confidence,
        resamples: cfg.resamples,
    })
}

/// Paired bootstrap: confidence interval for the mean of `on[i] - off[i]`.
pub fn paired_bootstrap_ci(
    on: &[f64],
    off: &[f64],
    cfg: &BootstrapConfig,
) -> Result<ConfidenceInterval> {
    if on.len() != off.len() {
        return Err(BenchError::Invalid(format!(
            "paired samples differ in length: {} vs {}",
            on.len(),
            off.len()
        )));
    }
    let diffs: Vec<f64> = on.iter().zip(off).map(|(a, b)| a - b).collect();
    bootstrap_mean_ci(&diffs, cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitmix_is_deterministic() {
        let mut a = SplitMix64::new(42);
        let mut b = SplitMix64::new(42);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        let mut c = SplitMix64::new(43);
        assert_ne!(SplitMix64::new(42).next_u64(), c.next_u64());
    }

    #[test]
    fn next_index_stays_in_range() {
        let mut rng = SplitMix64::new(7);
        for _ in 0..1000 {
            assert!(rng.next_index(3) < 3);
        }
    }

    #[test]
    fn constant_samples_give_degenerate_interval() {
        let ci = bootstrap_mean_ci(&[0.5; 20], &BootstrapConfig::default()).unwrap();
        assert_eq!(ci.estimate, 0.5);
        assert_eq!(ci.lower, 0.5);
        assert_eq!(ci.upper, 0.5);
    }

    #[test]
    fn interval_contains_estimate_and_is_reproducible() {
        let samples: Vec<f64> = (0..40).map(|i| f64::from(i % 7) / 6.0).collect();
        let cfg = BootstrapConfig {
            resamples: 2000,
            ..BootstrapConfig::default()
        };
        let a = bootstrap_mean_ci(&samples, &cfg).unwrap();
        let b = bootstrap_mean_ci(&samples, &cfg).unwrap();
        assert_eq!(a, b);
        assert!(a.lower <= a.estimate && a.estimate <= a.upper);
        assert!(a.lower < a.upper);
    }

    #[test]
    fn clear_paired_improvement_excludes_zero() {
        let off: Vec<f64> = (0..30)
            .map(|i| if i % 3 == 0 { 1.0 } else { 0.0 })
            .collect();
        let on: Vec<f64> = (0..30)
            .map(|i| if i % 10 == 9 { 0.0 } else { 1.0 })
            .collect();
        let ci = paired_bootstrap_ci(&on, &off, &BootstrapConfig::default()).unwrap();
        assert!(ci.excludes_zero_positive(), "{ci:?}");
    }

    #[test]
    fn rejects_bad_input() {
        let cfg = BootstrapConfig::default();
        assert!(bootstrap_mean_ci(&[], &cfg).is_err());
        assert!(paired_bootstrap_ci(&[1.0], &[1.0, 0.0], &cfg).is_err());
        let bad = BootstrapConfig {
            confidence: 1.0,
            ..cfg
        };
        assert!(bootstrap_mean_ci(&[1.0], &bad).is_err());
        assert!(bootstrap_mean_ci(&[f64::NAN], &cfg).is_err());
    }
}
