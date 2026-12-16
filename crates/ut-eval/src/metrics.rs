use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

/// Deterministic SplitMix64 PRNG (zero external `rand` crate needed, 100% reproducible CI).
#[derive(Debug, Clone)]
pub struct SplitMix64(u64);

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn gen_range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        (self.next_u64() as usize) % upper
    }
}

/// Non-neural `chrF++` score in `[0.0, 100.0]` (Popović 2017):
/// combines character n-grams (1..=6) and word n-grams (1..=2) with `beta = 2.0`.
/// Works cleanly across Latin, CJK, Arabic, and Slavic scripts with zero neural dependencies.
pub fn chrf_pp(hypothesis: &str, reference: &str) -> f64 {
    let hyp_chars: Vec<char> = hypothesis.chars().filter(|c| !c.is_whitespace()).collect();
    let ref_chars: Vec<char> = reference.chars().filter(|c| !c.is_whitespace()).collect();
    if hyp_chars.is_empty() && ref_chars.is_empty() {
        return 100.0;
    }
    if hyp_chars.is_empty() || ref_chars.is_empty() {
        return 0.0;
    }

    let hyp_words: Vec<String> = hypothesis
        .unicode_words()
        .map(|w| w.to_lowercase())
        .collect();
    let ref_words: Vec<String> = reference
        .unicode_words()
        .map(|w| w.to_lowercase())
        .collect();

    let mut prec_sum = 0.0f64;
    let mut rec_sum = 0.0f64;
    let mut order_count = 0usize;

    // Character n-grams: n = 1..=6
    for n in 1..=6usize {
        if hyp_chars.len() >= n && ref_chars.len() >= n {
            let (p, r) = ngram_pr_chars(&hyp_chars, &ref_chars, n);
            prec_sum += p;
            rec_sum += r;
            order_count += 1;
        }
    }

    // Word n-grams: n = 1..=2
    for n in 1..=2usize {
        if hyp_words.len() >= n && ref_words.len() >= n {
            let (p, r) = ngram_pr_words(&hyp_words, &ref_words, n);
            prec_sum += p;
            rec_sum += r;
            order_count += 1;
        }
    }

    if order_count == 0 {
        return 0.0;
    }
    let avg_p = prec_sum / order_count as f64;
    let avg_r = rec_sum / order_count as f64;
    let beta_sq = 4.0f64; // beta = 2.0
    if avg_p + avg_r == 0.0 {
        return 0.0;
    }
    100.0 * (1.0 + beta_sq) * (avg_p * avg_r) / (beta_sq * avg_p + avg_r)
}

fn ngram_pr_chars(hyp: &[char], rref: &[char], n: usize) -> (f64, f64) {
    let mut h_map: HashMap<&[char], usize> = HashMap::new();
    let mut r_map: HashMap<&[char], usize> = HashMap::new();
    for w in hyp.windows(n) {
        *h_map.entry(w).or_insert(0) += 1;
    }
    for w in rref.windows(n) {
        *r_map.entry(w).or_insert(0) += 1;
    }
    let mut overlap = 0usize;
    for (k, &hc) in &h_map {
        if let Some(&rc) = r_map.get(k) {
            overlap += hc.min(rc);
        }
    }
    let h_tot = hyp.len() + 1 - n;
    let r_tot = rref.len() + 1 - n;
    (overlap as f64 / h_tot as f64, overlap as f64 / r_tot as f64)
}

fn ngram_pr_words(hyp: &[String], rref: &[String], n: usize) -> (f64, f64) {
    let mut h_map: HashMap<&[String], usize> = HashMap::new();
    let mut r_map: HashMap<&[String], usize> = HashMap::new();
    for w in hyp.windows(n) {
        *h_map.entry(w).or_insert(0) += 1;
    }
    for w in rref.windows(n) {
        *r_map.entry(w).or_insert(0) += 1;
    }
    let mut overlap = 0usize;
    for (k, &hc) in &h_map {
        if let Some(&rc) = r_map.get(k) {
            overlap += hc.min(rc);
        }
    }
    let h_tot = hyp.len() + 1 - n;
    let r_tot = rref.len() + 1 - n;
    (overlap as f64 / h_tot as f64, overlap as f64 / r_tot as f64)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocClusterScore {
    pub doc_id: String,
    pub score_a: f64,
    pub score_b: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapComparison {
    pub documents_n: usize,
    pub resamples_b: usize,
    pub mean_a: f64,
    pub mean_b: f64,
    pub mean_delta_a_minus_b: f64,
    pub ci95_low: f64,
    pub ci95_high: f64,
    pub win_rate_a: f64,
    pub p_value_two_sided: f64,
}

/// Document-cluster paired bootstrap resampling (`B = 10_000` default) + paired sign-flip permutation p-value.
/// Resamples whole documents with replacement so correlated segments inside the same document never inflate significance!
pub fn document_cluster_paired_bootstrap(
    docs: &[DocClusterScore],
    resamples_b: usize,
    seed: u64,
) -> BootstrapComparison {
    let n = docs.len();
    if n == 0 || resamples_b == 0 {
        return BootstrapComparison {
            documents_n: n,
            resamples_b,
            mean_a: 0.0,
            mean_b: 0.0,
            mean_delta_a_minus_b: 0.0,
            ci95_low: 0.0,
            ci95_high: 0.0,
            win_rate_a: 0.0,
            p_value_two_sided: 1.0,
        };
    }

    let mean_a = docs.iter().map(|d| d.score_a).sum::<f64>() / n as f64;
    let mean_b = docs.iter().map(|d| d.score_b).sum::<f64>() / n as f64;
    let obs_delta = mean_a - mean_b;

    let mut rng = SplitMix64::new(seed);
    let mut deltas = Vec::with_capacity(resamples_b);
    let mut wins_a = 0usize;

    for _ in 0..resamples_b {
        let mut sum_diff = 0.0f64;
        for _ in 0..n {
            let d = &docs[rng.gen_range(n)];
            sum_diff += d.score_a - d.score_b;
        }
        let delta = sum_diff / n as f64;
        if delta > 0.0 {
            wins_a += 1;
        }
        deltas.push(delta);
    }

    deltas.sort_by(|a, b| a.total_cmp(b));
    let lo_idx = ((resamples_b as f64) * 0.025).floor() as usize;
    let hi_idx = (((resamples_b as f64) * 0.975).ceil() as usize).min(resamples_b - 1);

    // Paired sign-flip permutation test under H0: E[score_a - score_b] = 0
    let mut perm_extreme = 0usize;
    let abs_obs = obs_delta.abs();
    for _ in 0..resamples_b {
        let mut sum_flip = 0.0f64;
        for d in docs {
            let sign = if (rng.next_u64() & 1) == 0 { 1.0 } else { -1.0 };
            sum_flip += sign * (d.score_a - d.score_b);
        }
        if (sum_flip / n as f64).abs() + 1e-12 >= abs_obs {
            perm_extreme += 1;
        }
    }
    let p_value = (perm_extreme as f64 + 1.0) / (resamples_b as f64 + 1.0);

    BootstrapComparison {
        documents_n: n,
        resamples_b,
        mean_a,
        mean_b,
        mean_delta_a_minus_b: obs_delta,
        ci95_low: deltas[lo_idx],
        ci95_high: deltas[hi_idx],
        win_rate_a: wins_a as f64 / resamples_b as f64,
        p_value_two_sided: p_value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrf_pp_scores_identical_near_100_and_unrelated_low() {
        let exact = chrf_pp(
            "Der lokale Umsatz erreichte $1,250.50 im Quartal.",
            "Der lokale Umsatz erreichte $1,250.50 im Quartal.",
        );
        assert!((exact - 100.0).abs() < 1e-6);

        let close = chrf_pp(
            "Der lokale Umsatz erreichte $1.250,50 im Quartal.",
            "Der lokale Umsatz erreichte $1,250.50 im Quartal.",
        );
        let bad = chrf_pp(
            "Völlig falscher Satz ohne Bezug.",
            "Der lokale Umsatz erreichte $1,250.50 im Quartal.",
        );
        assert!(close > 75.0 && close < 100.0, "close={close}");
        assert!(bad < 25.0, "bad={bad}");
    }

    #[test]
    fn document_cluster_bootstrap_detects_clear_system_improvement() {
        let docs: Vec<DocClusterScore> = (0..12)
            .map(|i| DocClusterScore {
                doc_id: format!("doc-{i}"),
                score_a: 82.0 + (i % 3) as f64,
                score_b: 70.0 + (i % 3) as f64,
            })
            .collect();
        let cmp = document_cluster_paired_bootstrap(&docs, 10_000, 42);
        assert!(cmp.mean_delta_a_minus_b > 11.0);
        assert!(cmp.ci95_low > 10.0);
        assert!(cmp.p_value_two_sided < 0.01);
        assert!(cmp.win_rate_a > 0.99);
    }
}
