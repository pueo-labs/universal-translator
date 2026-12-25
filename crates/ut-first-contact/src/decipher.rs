//! Pure-Rust Distributional & Optimal-Transport Decipherment Workbench.
//!
//! Includes:
//! 1. `ScriptEntropyProfile`: Shannon unigram entropy, conditional bigram entropy `H(X_t | X_{t-1})`,
//!    shuffled-corpus excess bigram mutual information, and Zipf-Mandelbrot `(α, β, R²)` diagnostics
//!    separating structured linguistic syllabaries from uniform random noise and repetitive emblem lists
//!    (while preserving Sproat 2014's boundary that surface statistics alone never establish meaning).
//! 2. `align_sign_graphs`: Pure-Rust Entropic Fused Gromov-Wasserstein + log-domain stabilized Sinkhorn
//!    graph alignment mapping an unknown sign transition/co-occurrence graph onto a candidate language's
//!    syllable graph, with calibrated abstention and mandatory shuffled-anchor & opaque-relabeling controls.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use ut_core::{UtError, UtResult};

use crate::schema::{AbstentionReason, EquivalenceClass};

/// Diagnostic regime of an unlabeled sign corpus (strictly structural, non-semantic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptRegime {
    StructuredLinguisticCandidate,
    UniformRandomNoise,
    MemorylessZipfianSequence,
    RepetitiveEmblemList,
    InsufficientSample,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptEntropyProfile {
    pub total_tokens: usize,
    pub sequence_count: usize,
    pub vocab_size: usize,
    pub type_token_ratio: f64,
    pub hapax_legomena_ratio: f64,
    pub unigram_entropy_bits: f64,
    pub normalized_unigram_entropy: f64,
    pub conditional_bigram_entropy_bits: f64,
    pub bigram_mutual_information_bits: f64,
    pub shuffled_bigram_mi_bits: f64,
    pub excess_bigram_mi_bits: f64,
    pub zipf_alpha: f64,
    pub zipf_mandelbrot_alpha: f64,
    pub zipf_mandelbrot_beta: f64,
    pub zipf_mandelbrot_r2: f64,
    pub regime: ScriptRegime,
    pub diagnostic_note: String,
}

/// Analyze distributional entropy and Zipf-Mandelbrot scaling of an unlabeled sequence corpus.
pub fn analyze_script_profile(sequences: &[&[String]]) -> ScriptEntropyProfile {
    let total_tokens: usize = sequences.iter().map(|s| s.len()).sum();
    let mut unigram_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for seq in sequences {
        for tok in *seq {
            *unigram_counts.entry(tok.as_str()).or_insert(0) += 1;
        }
    }

    let vocab_size = unigram_counts.len();
    if total_tokens < 40 || vocab_size < 3 {
        return ScriptEntropyProfile {
            total_tokens,
            sequence_count: sequences.len(),
            vocab_size,
            type_token_ratio: if total_tokens == 0 {
                0.0
            } else {
                vocab_size as f64 / total_tokens as f64
            },
            hapax_legomena_ratio: 0.0,
            unigram_entropy_bits: 0.0,
            normalized_unigram_entropy: 0.0,
            conditional_bigram_entropy_bits: 0.0,
            bigram_mutual_information_bits: 0.0,
            shuffled_bigram_mi_bits: 0.0,
            excess_bigram_mi_bits: 0.0,
            zipf_alpha: 0.0,
            zipf_mandelbrot_alpha: 0.0,
            zipf_mandelbrot_beta: 0.0,
            zipf_mandelbrot_r2: 0.0,
            regime: ScriptRegime::InsufficientSample,
            diagnostic_note:
                "Insufficient tokens or vocabulary size (<40 tokens or <3 distinct signs) for distributional classification."
                    .into(),
        };
    }

    let hapax_count = unigram_counts.values().filter(|&&c| c == 1).count();
    let hapax_legomena_ratio = hapax_count as f64 / vocab_size as f64;
    let type_token_ratio = vocab_size as f64 / total_tokens as f64;

    let mut unigram_entropy_bits = 0.0;
    for &c in unigram_counts.values() {
        let p = c as f64 / total_tokens as f64;
        if p > 0.0 {
            unigram_entropy_bits -= p * p.log2();
        }
    }
    let max_entropy = (vocab_size as f64).log2().max(1e-9);
    let normalized_unigram_entropy = (unigram_entropy_bits / max_entropy).clamp(0.0, 1.0);

    let (conditional_bigram_entropy_bits, bigram_mutual_information_bits) =
        compute_conditional_bigram_stats(sequences);

    // Deterministic shuffled null baseline (average across 4 length-preserving token permutations)
    // to strip finite-sample plugin mutual information bias.
    let mut flat_tokens: Vec<&str> = Vec::with_capacity(total_tokens);
    let mut seq_lens: Vec<usize> = Vec::with_capacity(sequences.len());
    for seq in sequences {
        seq_lens.push(seq.len());
        for t in *seq {
            flat_tokens.push(t.as_str());
        }
    }
    let mut shuf_mi_sum = 0.0;
    let num_shuf = 4usize;
    for trial in 0..num_shuf {
        let mut perm = flat_tokens.clone();
        let mut rng = (0x9E37_79B9_7F4A_7C15u64)
            .wrapping_mul(trial as u64 + 17)
            .wrapping_add(total_tokens as u64);
        for i in (1..perm.len()).rev() {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            let j = ((rng >> 32) as usize) % (i + 1);
            perm.swap(i, j);
        }
        let mut pos = 0usize;
        let mut shuf_seqs: Vec<&[&str]> = Vec::with_capacity(seq_lens.len());
        for &len in &seq_lens {
            shuf_seqs.push(&perm[pos..pos + len]);
            pos += len;
        }
        let (_, mi) = compute_conditional_bigram_stats_str(&shuf_seqs);
        shuf_mi_sum += mi;
    }
    let shuffled_bigram_mi_bits = shuf_mi_sum / num_shuf as f64;
    let excess_bigram_mi_bits = (bigram_mutual_information_bits - shuffled_bigram_mi_bits).max(0.0);

    // Fit Zipf (beta=0) and Zipf-Mandelbrot f(r) ~ (r + beta)^(-alpha)
    let mut freqs: Vec<usize> = unigram_counts.values().copied().collect();
    freqs.sort_by(|a, b| b.cmp(a));
    let (zipf_alpha, _) = fit_zipf_ols(&freqs, 0.0);
    let (zipf_mandelbrot_alpha, zipf_mandelbrot_beta, zipf_mandelbrot_r2) =
        fit_zipf_mandelbrot(&freqs);

    let max_unigram_share = freqs.first().copied().unwrap_or(0) as f64 / total_tokens as f64;
    let cond_ratio = if unigram_entropy_bits > 1e-6 {
        conditional_bigram_entropy_bits / unigram_entropy_bits
    } else {
        0.0
    };

    // Classify structural regime cleanly:
    // 1. Repetitive / rigid emblem list: very low conditional bigram entropy (deterministic sequences)
    //    or tiny normalized entropy with heavy single-sign dominance.
    // 2. Uniform random noise: near-maximum normalized unigram entropy, flat Zipf slope, near-zero excess MI.
    // 3. Structured linguistic candidate: Zipf-Mandelbrot decay + substantial non-degenerate conditional structure.
    let regime = if conditional_bigram_entropy_bits < 0.70
        || (cond_ratio < 0.25 && max_unigram_share > 0.20)
        || (unigram_entropy_bits < 1.5 && conditional_bigram_entropy_bits < 1.0)
    {
        ScriptRegime::RepetitiveEmblemList
    } else if normalized_unigram_entropy >= 0.90
        && zipf_mandelbrot_alpha < 0.40
        && excess_bigram_mi_bits < 0.12
    {
        ScriptRegime::UniformRandomNoise
    } else if zipf_mandelbrot_alpha >= 0.40
        && zipf_mandelbrot_r2 >= 0.65
        && excess_bigram_mi_bits >= 0.10
        && conditional_bigram_entropy_bits >= 0.70
    {
        ScriptRegime::StructuredLinguisticCandidate
    } else if excess_bigram_mi_bits < 0.10 && zipf_mandelbrot_alpha >= 0.40 {
        ScriptRegime::MemorylessZipfianSequence
    } else if excess_bigram_mi_bits < 0.10 {
        ScriptRegime::UniformRandomNoise
    } else {
        ScriptRegime::RepetitiveEmblemList
    };

    let diagnostic_note = "Distributional entropy and Zipf-Mandelbrot metrics characterize sequential structure only; per Sproat (2014) and Quine's indeterminacy, surface statistics never establish phonetic values or semantic meaning without independent grounding.".into();

    ScriptEntropyProfile {
        total_tokens,
        sequence_count: sequences.len(),
        vocab_size,
        type_token_ratio,
        hapax_legomena_ratio,
        unigram_entropy_bits,
        normalized_unigram_entropy,
        conditional_bigram_entropy_bits,
        bigram_mutual_information_bits,
        shuffled_bigram_mi_bits,
        excess_bigram_mi_bits,
        zipf_alpha,
        zipf_mandelbrot_alpha,
        zipf_mandelbrot_beta,
        zipf_mandelbrot_r2,
        regime,
        diagnostic_note,
    }
}

fn compute_conditional_bigram_stats(sequences: &[&[String]]) -> (f64, f64) {
    let refs: Vec<Vec<&str>> = sequences
        .iter()
        .map(|s| s.iter().map(String::as_str).collect())
        .collect();
    let slices: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
    compute_conditional_bigram_stats_str(&slices)
}

fn compute_conditional_bigram_stats_str(sequences: &[&[&str]]) -> (f64, f64) {
    let mut bigrams: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut prev_totals: BTreeMap<&str, usize> = BTreeMap::new();
    let mut next_totals: BTreeMap<&str, usize> = BTreeMap::new();
    let mut total_bg = 0usize;

    for seq in sequences {
        for pair in seq.windows(2) {
            *bigrams.entry((pair[0], pair[1])).or_insert(0) += 1;
            *prev_totals.entry(pair[0]).or_insert(0) += 1;
            *next_totals.entry(pair[1]).or_insert(0) += 1;
            total_bg += 1;
        }
    }
    if total_bg == 0 {
        return (0.0, 0.0);
    }

    let n = total_bg as f64;
    let mut h_next = 0.0;
    for &c in next_totals.values() {
        let p = c as f64 / n;
        if p > 0.0 {
            h_next -= p * p.log2();
        }
    }
    let mut h_cond = 0.0;
    for (&(prev, _), &c_xy) in &bigrams {
        let c_x = prev_totals.get(prev).copied().unwrap_or(1) as f64;
        let p_xy = c_xy as f64 / n;
        let p_y_given_x = c_xy as f64 / c_x;
        if p_xy > 0.0 && p_y_given_x > 0.0 {
            h_cond -= p_xy * p_y_given_x.log2();
        }
    }
    let mi = (h_next - h_cond).max(0.0);
    (h_cond, mi)
}

fn fit_zipf_ols(sorted_freqs: &[usize], beta: f64) -> (f64, f64) {
    if sorted_freqs.len() < 3 {
        return (0.0, 0.0);
    }
    let mut xs = Vec::with_capacity(sorted_freqs.len());
    let mut ys = Vec::with_capacity(sorted_freqs.len());
    for (i, &f) in sorted_freqs.iter().enumerate() {
        let r = (i + 1) as f64;
        xs.push((r + beta).ln());
        ys.push((f.max(1) as f64).ln());
    }
    let n = xs.len() as f64;
    let mean_x = xs.iter().sum::<f64>() / n;
    let mean_y = ys.iter().sum::<f64>() / n;

    let mut sxx = 0.0;
    let mut sxy = 0.0;
    let mut syy = 0.0;
    for (&x, &y) in xs.iter().zip(&ys) {
        let dx = x - mean_x;
        let dy = y - mean_y;
        sxx += dx * dx;
        sxy += dx * dy;
        syy += dy * dy;
    }
    if sxx < 1e-12 {
        return (0.0, 0.0);
    }
    let slope = sxy / sxx;
    let alpha = (-slope).max(0.0);
    let r2 = if syy < 1e-12 {
        if alpha < 0.05 { 1.0 } else { 0.0 }
    } else {
        let ss_res: f64 = xs
            .iter()
            .zip(&ys)
            .map(|(&x, &y)| {
                let pred = mean_y + slope * (x - mean_x);
                (y - pred).powi(2)
            })
            .sum();
        (1.0 - ss_res / syy).clamp(0.0, 1.0)
    };
    (alpha, r2)
}

fn fit_zipf_mandelbrot(sorted_freqs: &[usize]) -> (f64, f64, f64) {
    let mut best = (0.0, 0.0, -1.0);
    for &beta in &[0.0, 0.5, 1.0, 1.5, 2.0, 2.7, 4.0, 6.0] {
        let (alpha, r2) = fit_zipf_ols(sorted_freqs, beta);
        if r2 > best.2 {
            best = (alpha, beta, r2);
        }
    }
    (best.0, best.1, best.2.max(0.0))
}

/// Weighted sign / syllable transition and co-occurrence graph for optimal-transport alignment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignGraph {
    pub labels: Vec<String>,
    /// Directed normalized transition probabilities `P(j | i)`.
    pub transition_matrix: Vec<Vec<f64>>,
    /// Normalized symmetric window co-occurrence probabilities `P(i, j)`.
    pub cooccurrence_matrix: Vec<Vec<f64>>,
    /// Node marginal distribution summing to `1.0`.
    pub node_masses: Vec<f64>,
}

impl SignGraph {
    /// Construct a sign transition + co-occurrence graph purely from sequence distributions.
    pub fn from_corpus(sequences: &[&[String]], window_radius: usize) -> UtResult<Self> {
        let mut vocab_set: BTreeSet<String> = BTreeSet::new();
        for seq in sequences {
            for tok in *seq {
                vocab_set.insert(tok.clone());
            }
        }
        let n = vocab_set.len();
        if n < 2 {
            return Err(UtError::Usage(
                "SignGraph requires at least 2 distinct signs.".into(),
            ));
        }
        let labels: Vec<String> = vocab_set.into_iter().collect();
        let idx_of: BTreeMap<&str, usize> = labels
            .iter()
            .enumerate()
            .map(|(i, s)| (s.as_str(), i))
            .collect();

        let mut counts = vec![0.0f64; n];
        let mut trans = vec![vec![0.0f64; n]; n];
        let mut coocc = vec![vec![0.0f64; n]; n];
        let mut total_coocc = 0.0f64;

        for seq in sequences {
            for (pos, tok) in seq.iter().enumerate() {
                if let Some(&i) = idx_of.get(tok.as_str()) {
                    counts[i] += 1.0;
                    if pos + 1 < seq.len()
                        && let Some(&j) = idx_of.get(seq[pos + 1].as_str())
                    {
                        trans[i][j] += 1.0;
                    }
                    let hi = (pos + window_radius + 1).min(seq.len());
                    for tok_j in &seq[(pos + 1)..hi] {
                        if let Some(&j) = idx_of.get(tok_j.as_str()) {
                            coocc[i][j] += 1.0;
                            coocc[j][i] += 1.0;
                            total_coocc += 2.0;
                        }
                    }
                }
            }
        }

        let total_toks: f64 = counts.iter().sum();
        if total_toks <= 0.0 {
            return Err(UtError::Usage("Empty corpus for SignGraph.".into()));
        }
        // Mildly smoothed node masses so tiny finite-sample counts never zero out a node marginal.
        let mut node_masses: Vec<f64> = counts
            .iter()
            .map(|&c| 0.85 * (c / total_toks) + 0.15 / (n as f64))
            .collect();
        let mass_sum: f64 = node_masses.iter().sum();
        for m in &mut node_masses {
            *m /= mass_sum;
        }

        for row in &mut trans {
            let row_sum: f64 = row.iter().sum();
            if row_sum > 0.0 {
                for v in row.iter_mut() {
                    *v /= row_sum;
                }
            }
        }
        if total_coocc > 0.0 {
            for row in &mut coocc {
                for v in row.iter_mut() {
                    *v /= total_coocc;
                }
            }
        }

        Ok(Self {
            labels,
            transition_matrix: trans,
            cooccurrence_matrix: coocc,
            node_masses,
        })
    }

    pub fn validate(&self) -> UtResult<()> {
        let n = self.labels.len();
        if n < 2
            || self.transition_matrix.len() != n
            || self.cooccurrence_matrix.len() != n
            || self.node_masses.len() != n
            || self.transition_matrix.iter().any(|r| r.len() != n)
            || self.cooccurrence_matrix.iter().any(|r| r.len() != n)
        {
            return Err(UtError::Usage("Malformed SignGraph dimensions.".into()));
        }
        Ok(())
    }

    fn combined_kernel(&self) -> Vec<Vec<f64>> {
        let n = self.labels.len();
        let mut out = vec![vec![0.0; n]; n];
        // Combine directed transitions (0.65) and symmetric window co-occurrence (0.35),
        // then normalize by weighted Frobenius norm under `node_masses`.
        let co_max = self
            .cooccurrence_matrix
            .iter()
            .flat_map(|r| r.iter().copied())
            .fold(0.0f64, f64::max)
            .max(1e-12);
        let tr_max = self
            .transition_matrix
            .iter()
            .flat_map(|r| r.iter().copied())
            .fold(0.0f64, f64::max)
            .max(1e-12);

        let mut norm_sq = 0.0;
        for (i, out_row) in out.iter_mut().enumerate().take(n) {
            for (j, cell) in out_row.iter_mut().enumerate().take(n) {
                let v = 0.65 * (self.transition_matrix[i][j] / tr_max)
                    + 0.35 * (self.cooccurrence_matrix[i][j] / co_max);
                *cell = v;
                norm_sq += v * v * self.node_masses[i] * self.node_masses[j];
            }
        }
        let norm = norm_sq.sqrt().max(1e-12);
        for row in &mut out {
            for v in row.iter_mut() {
                *v /= norm;
            }
        }
        out
    }
}

/// Known partial correspondence seed (e.g. from cartouche/proper-name anchor).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphAnchor {
    pub source_label: String,
    pub target_label: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtAlignmentConfig {
    pub epsilon_start: f64,
    pub epsilon_end: f64,
    pub gw_iters: usize,
    pub sinkhorn_iters: usize,
    pub anchor_weight: f64,
    /// Relative GW structural stress above which global alignment abstains.
    pub max_structural_stress: f64,
    /// Per-node posterior margin (`p1 - p2`) below which that node abstains.
    pub min_node_margin: f64,
    /// Mean top-1 posterior probability floor required for non-abstaining global alignment.
    pub min_mean_confidence: f64,
}

impl Default for OtAlignmentConfig {
    fn default() -> Self {
        Self {
            epsilon_start: 0.08,
            epsilon_end: 0.012,
            gw_iters: 36,
            sinkhorn_iters: 90,
            anchor_weight: 0.45,
            max_structural_stress: 0.42,
            min_node_margin: 0.12,
            min_mean_confidence: 0.45,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignAlignment {
    pub source_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub best_target: Option<String>,
    pub top_candidates: Vec<(String, f64)>,
    pub posterior_margin: f64,
    pub is_anchor: bool,
    pub abstained: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphAlignmentReport {
    pub mappings: Vec<SignAlignment>,
    pub transport_matrix: Vec<Vec<f64>>,
    pub gw_discrepancy: f64,
    pub normalized_structural_stress: f64,
    pub anchor_mismatch_stress: f64,
    pub mean_top1_confidence: f64,
    pub mean_top1_margin: f64,
    pub global_abstained: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abstention_reason: Option<AbstentionReason>,
    pub equivalence_classes: Vec<EquivalenceClass>,
}

/// Align an unknown `SignGraph` onto a candidate language `SignGraph` using pure-Rust
/// Entropic Fused Gromov-Wasserstein + log-domain stabilized Sinkhorn optimal transport.
/// Never compares surface label strings between `unknown` and `candidate`.
pub fn align_sign_graphs(
    unknown: &SignGraph,
    candidate: &SignGraph,
    anchors: &[GraphAnchor],
    config: &OtAlignmentConfig,
) -> UtResult<GraphAlignmentReport> {
    unknown.validate()?;
    candidate.validate()?;

    let n = unknown.labels.len();
    let m = candidate.labels.len();
    let p = &unknown.node_masses;
    let q = &candidate.node_masses;
    let c_s = unknown.combined_kernel();
    let c_t = candidate.combined_kernel();

    // Map anchor label pairs purely by index in their own graphs.
    let src_idx: BTreeMap<&str, usize> = unknown
        .labels
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    let tgt_idx: BTreeMap<&str, usize> = candidate
        .labels
        .iter()
        .enumerate()
        .map(|(j, s)| (s.as_str(), j))
        .collect();

    let mut anchor_pairs: Vec<(usize, usize, f64)> = Vec::new();
    let mut anchored_src = vec![false; n];
    for a in anchors {
        if let (Some(&i), Some(&j)) = (
            src_idx.get(a.source_label.as_str()),
            tgt_idx.get(a.target_label.as_str()),
        ) {
            let conf = a.confidence.clamp(0.05, 1.0);
            anchor_pairs.push((i, j, conf));
            anchored_src[i] = true;
        }
    }

    // Anchor cost matrix D_anc ∈ [0, 1]^(n x m)
    let mut d_anc = vec![vec![0.0f64; m]; n];
    let mut max_anc = 0.0f64;
    for &(ia, ja, conf) in &anchor_pairs {
        for (j, cell) in d_anc[ia].iter_mut().enumerate().take(m) {
            if j != ja {
                *cell += conf;
                if *cell > max_anc {
                    max_anc = *cell;
                }
            }
        }
        for (i, row) in d_anc.iter_mut().enumerate().take(n) {
            if i != ia {
                row[ja] += conf;
                if row[ja] > max_anc {
                    max_anc = row[ja];
                }
            }
        }
    }
    if max_anc > 0.0 {
        for row in &mut d_anc {
            for v in row.iter_mut() {
                *v /= max_anc;
            }
        }
    }

    // Topological degree + mass signature cost (purely structural, invariant to opaque relabeling)
    // used ONLY to break rank-1 p q^T symmetry at initialization!
    let deg_cost = topological_init_cost(&c_s, p, &c_t, q);

    let has_anchors = !anchor_pairs.is_empty();
    let init_cost = if has_anchors {
        combine_matrices(&d_anc, &deg_cost, 0.85)
    } else {
        deg_cost
    };

    // Precompute marginal quadratic constants c_S[i] and c_T[j] for exact GW gradient.
    let mut c_s_marg = vec![0.0f64; n];
    for i in 0..n {
        let mut acc = 0.0;
        for k in 0..n {
            acc += 0.5 * (c_s[i][k] * c_s[i][k] + c_s[k][i] * c_s[k][i]) * p[k];
        }
        c_s_marg[i] = acc;
    }
    let mut c_t_marg = vec![0.0f64; m];
    for j in 0..m {
        let mut acc = 0.0;
        for l in 0..m {
            acc += 0.5 * (c_t[j][l] * c_t[j][l] + c_t[l][j] * c_t[l][j]) * q[l];
        }
        c_t_marg[j] = acc;
    }

    let lam = if has_anchors {
        config.anchor_weight.clamp(0.0, 0.9)
    } else {
        0.0
    };

    let solve_gw = |start_cost: &[Vec<f64>]| -> (Vec<Vec<f64>>, f64) {
        let mut tr = log_sinkhorn(
            start_cost,
            p,
            q,
            config.epsilon_start.max(1e-4),
            config.sinkhorn_iters,
        );
        let iters = config.gw_iters.max(1);
        for step in 0..iters {
            let frac = if iters > 1 {
                step as f64 / (iters - 1) as f64
            } else {
                1.0
            };
            let eps = config.epsilon_start
                * (config.epsilon_end / config.epsilon_start.max(1e-6)).powf(frac);
            let grad_gw = compute_gw_gradient(&c_s, &c_t, &tr, &c_s_marg, &c_t_marg);
            let cost = if lam > 0.0 {
                combine_matrices(&d_anc, &grad_gw, lam)
            } else {
                grad_gw
            };
            let candidate_t = log_sinkhorn(&cost, p, q, eps.max(1e-4), config.sinkhorn_iters);
            let eta = 0.65;
            for i in 0..n {
                for j in 0..m {
                    tr[i][j] = (1.0 - eta) * tr[i][j] + eta * candidate_t[i][j];
                }
            }
        }
        let disc = compute_gw_discrepancy(&c_s, &c_t, &tr, p, q).max(0.0);
        (tr, disc)
    };

    let (transport, gw_discrepancy) = solve_gw(&init_cost);
    let normalized_structural_stress = gw_discrepancy.sqrt();

    // Automorphism / uniqueness certificate: gently penalize Start A's unanchored argmax assignment
    // to probe whether a distinct equally-optimal GW solution exists (permutation-invariant!).
    let best_a: Vec<usize> = transport
        .iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(j, _)| j)
                .unwrap_or(0)
        })
        .collect();
    let mut anti_cost = init_cost.clone();
    for (i, row) in anti_cost.iter_mut().enumerate() {
        if !anchored_src[i] && best_a[i] < m {
            row[best_a[i]] += 0.04;
        }
    }
    let (transport_b, gw_b) = solve_gw(&anti_cost);
    let best_b: Vec<usize> = transport_b
        .iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(j, _)| j)
                .unwrap_or(0)
        })
        .collect();
    let has_equally_optimal_twin = (gw_b - gw_discrepancy).abs() < 4e-3;

    // Also measure direct structural distortion across anchor pairs when >= 2 anchors exist:
    // if anchors are shuffled, anchor-pair structural relations C_S[ia, ib] diverge from C_T[ja, jb]!
    let anchor_mismatch_stress = if anchor_pairs.len() >= 2 {
        let mut diff_sq = 0.0;
        let mut denom_sq = 0.0;
        for &(ia, ja, _) in &anchor_pairs {
            for &(ib, jb, _) in &anchor_pairs {
                let ds = c_s[ia][ib];
                let dt = c_t[ja][jb];
                diff_sq += (ds - dt) * (ds - dt);
                denom_sq += ds * ds + dt * dt;
            }
        }
        if denom_sq > 1e-12 {
            (diff_sq / (0.5 * denom_sq)).sqrt()
        } else {
            0.0
        }
    } else {
        0.0
    };

    // Build per-sign conditional alignment posterior P(t_j | s_i) = T[i][j] / sum_k T[i][k]
    type RawAlignmentRow = (usize, Vec<(usize, f64)>, f64);
    let mut raw_rows: Vec<RawAlignmentRow> = Vec::with_capacity(n);
    let mut eq_classes = Vec::new();
    let mut sum_top1 = 0.0;
    let mut sum_margin = 0.0;

    for (i, row) in transport.iter().enumerate() {
        let row_sum: f64 = row.iter().sum::<f64>().max(1e-12);
        let mut cands: Vec<(usize, f64)> = row
            .iter()
            .enumerate()
            .map(|(j, &v)| (j, v / row_sum))
            .collect();
        cands.sort_by(|a, b| b.1.total_cmp(&a.1));

        let p1 = cands.first().map(|(_, v)| *v).unwrap_or(0.0);
        let p2 = cands.get(1).map(|(_, v)| *v).unwrap_or(0.0);
        let margin = (p1 - p2).max(0.0);
        sum_top1 += p1;
        sum_margin += margin;

        let mut tied: Vec<String> = cands
            .iter()
            .filter(|(_, pr)| (p1 - *pr).abs() < 1e-3 && *pr > 1e-4)
            .map(|(j, _)| candidate.labels[*j].clone())
            .collect();
        if has_equally_optimal_twin && !anchored_src[i] && best_a[i] != best_b[i] {
            let alt_lbl = &candidate.labels[best_b[i]];
            if !tied.contains(alt_lbl) {
                if tied.is_empty() {
                    tied.push(candidate.labels[best_a[i]].clone());
                }
                tied.push(alt_lbl.clone());
            }
        }
        if tied.len() > 1 {
            let combined: f64 = cands
                .iter()
                .filter(|(j, pr)| {
                    (p1 - *pr).abs() < 1e-3 || (has_equally_optimal_twin && *j == best_b[i])
                })
                .map(|(_, pr)| *pr)
                .sum();
            eq_classes.push(EquivalenceClass {
                class_id: format!("ot-sym-{}", unknown.labels[i]),
                competing_interpretations: tied,
                combined_posterior: combined,
                reason: AbstentionReason::SymmetricUnobservedFactors,
                distinguishing_experiment: None,
            });
        }
        raw_rows.push((i, cands, margin));
    }

    let mean_top1_confidence = sum_top1 / n as f64;
    let mean_top1_margin = sum_margin / n as f64;
    let unanchored_count = anchored_src.iter().filter(|&&a| !a).count().max(1);

    // Global abstention gate: check structural stress, anchor consistency, confidence & symmetry!
    let (global_abstained, abstention_reason) = if anchor_mismatch_stress > 0.55
        || normalized_structural_stress > config.max_structural_stress
    {
        (true, Some(AbstentionReason::ConfoundedCooccurrence))
    } else if eq_classes.len() >= unanchored_count {
        (true, Some(AbstentionReason::SymmetricUnobservedFactors))
    } else if mean_top1_confidence < config.min_mean_confidence
        || mean_top1_margin < config.min_node_margin
    {
        (true, Some(AbstentionReason::BelowConfidenceThreshold))
    } else {
        (false, None)
    };

    let mappings = raw_rows
        .into_iter()
        .map(|(i, cands, margin)| {
            let top_candidates: Vec<(String, f64)> = cands
                .iter()
                .take(4)
                .map(|&(j, pr)| (candidate.labels[j].clone(), pr))
                .collect();
            let is_tied = (top_candidates.len() > 1
                && (top_candidates[0].1 - top_candidates[1].1).abs() < 1e-3)
                || (has_equally_optimal_twin && !anchored_src[i] && best_a[i] != best_b[i]);
            let node_abstained = global_abstained || is_tied || margin < config.min_node_margin;
            let best_target = if node_abstained {
                None
            } else {
                top_candidates.first().map(|(lbl, _)| lbl.clone())
            };
            SignAlignment {
                source_label: unknown.labels[i].clone(),
                best_target,
                top_candidates,
                posterior_margin: margin,
                is_anchor: anchored_src[i],
                abstained: node_abstained,
            }
        })
        .collect();

    Ok(GraphAlignmentReport {
        mappings,
        transport_matrix: transport,
        gw_discrepancy,
        normalized_structural_stress,
        anchor_mismatch_stress,
        mean_top1_confidence,
        mean_top1_margin,
        global_abstained,
        abstention_reason,
        equivalence_classes: eq_classes,
    })
}

fn topological_init_cost(
    c_s: &[Vec<f64>],
    p: &[f64],
    c_t: &[Vec<f64>],
    q: &[f64],
) -> Vec<Vec<f64>> {
    let n = c_s.len();
    let m = c_t.len();
    let row_l1 = |mat: &[Vec<f64>], i: usize| -> f64 { mat[i].iter().sum() };
    let col_l1 = |mat: &[Vec<f64>], j: usize| -> f64 { mat.iter().map(|r| r[j]).sum() };
    let mut out = vec![vec![0.0; m]; n];
    for i in 0..n {
        let rs = row_l1(c_s, i);
        let cs = col_l1(c_s, i);
        for j in 0..m {
            let rt = row_l1(c_t, j);
            let ct = col_l1(c_t, j);
            out[i][j] = (rs - rt).powi(2) + (cs - ct).powi(2) + 2.0 * (p[i] - q[j]).powi(2);
        }
    }
    out
}

fn combine_matrices(a: &[Vec<f64>], b: &[Vec<f64>], weight_a: f64) -> Vec<Vec<f64>> {
    let n = a.len();
    let m = a.first().map(Vec::len).unwrap_or(0);
    let mut out = vec![vec![0.0; m]; n];
    let wb = 1.0 - weight_a;
    for i in 0..n {
        for j in 0..m {
            out[i][j] = weight_a * a[i][j] + wb * b[i][j];
        }
    }
    out
}

/// Compute `c_s_marg[i] + c_t_marg[j] - (C_S T C_T^T + C_S^T T C_T)[i][j]`.
fn compute_gw_gradient(
    c_s: &[Vec<f64>],
    c_t: &[Vec<f64>],
    t: &[Vec<f64>],
    c_s_marg: &[f64],
    c_t_marg: &[f64],
) -> Vec<Vec<f64>> {
    let n = c_s.len();
    let m = c_t.len();
    // tmp1 = C_S * T  (n x m), tmp2 = C_S^T * T (n x m)
    let mut tmp1 = vec![vec![0.0; m]; n];
    let mut tmp2 = vec![vec![0.0; m]; n];
    for i in 0..n {
        for k in 0..n {
            let a = c_s[i][k];
            let at = c_s[k][i];
            for j in 0..m {
                tmp1[i][j] += a * t[k][j];
                tmp2[i][j] += at * t[k][j];
            }
        }
    }
    let mut grad = vec![vec![0.0; m]; n];
    for i in 0..n {
        for j in 0..m {
            let mut cross = 0.0;
            for l in 0..m {
                cross += tmp1[i][l] * c_t[j][l] + tmp2[i][l] * c_t[l][j];
            }
            grad[i][j] = c_s_marg[i] + c_t_marg[j] - cross;
        }
    }
    grad
}

fn compute_gw_discrepancy(
    c_s: &[Vec<f64>],
    c_t: &[Vec<f64>],
    t: &[Vec<f64>],
    p: &[f64],
    q: &[f64],
) -> f64 {
    let n = c_s.len();
    let m = c_t.len();
    let mut term_s = 0.0;
    for i in 0..n {
        for k in 0..n {
            term_s += c_s[i][k] * c_s[i][k] * p[i] * p[k];
        }
    }
    let mut term_t = 0.0;
    for j in 0..m {
        for l in 0..m {
            term_t += c_t[j][l] * c_t[j][l] * q[j] * q[l];
        }
    }
    let mut tmp = vec![vec![0.0; m]; n];
    for i in 0..n {
        for k in 0..n {
            let s_ik = c_s[i][k];
            for l in 0..m {
                tmp[i][l] += s_ik * t[k][l];
            }
        }
    }
    let mut cross = 0.0;
    for i in 0..n {
        for j in 0..m {
            let mut inner = 0.0;
            for l in 0..m {
                inner += tmp[i][l] * c_t[j][l];
            }
            cross += t[i][j] * inner;
        }
    }
    0.5 * (term_s + term_t) - cross
}

/// Log-domain stabilized Sinkhorn-Knopp optimal transport projection onto marginals `(p, q)`.
pub fn log_sinkhorn(
    cost: &[Vec<f64>],
    p: &[f64],
    q: &[f64],
    eps: f64,
    iters: usize,
) -> Vec<Vec<f64>> {
    let n = p.len();
    let m = q.len();
    if n == 0 || m == 0 {
        return Vec::new();
    }
    let log_p: Vec<f64> = p.iter().map(|&v| v.max(1e-12).ln()).collect();
    let log_q: Vec<f64> = q.iter().map(|&v| v.max(1e-12).ln()).collect();
    let mut u = vec![0.0f64; n];
    let mut v = vec![0.0f64; m];

    for _ in 0..iters {
        let mut max_delta = 0.0f64;
        for i in 0..n {
            let lse = logsumexp((0..m).map(|j| -cost[i][j] / eps + v[j]));
            let next_u = log_p[i] - lse;
            max_delta = max_delta.max((next_u - u[i]).abs());
            u[i] = next_u;
        }
        for j in 0..m {
            let lse = logsumexp((0..n).map(|i| -cost[i][j] / eps + u[i]));
            let next_v = log_q[j] - lse;
            max_delta = max_delta.max((next_v - v[j]).abs());
            v[j] = next_v;
        }
        if max_delta < 1e-7 {
            break;
        }
    }

    let mut out = vec![vec![0.0f64; m]; n];
    for i in 0..n {
        for j in 0..m {
            out[i][j] = (u[i] + v[j] - cost[i][j] / eps).exp();
        }
    }
    out
}

fn logsumexp(iter: impl Iterator<Item = f64>) -> f64 {
    let vals: Vec<f64> = iter.collect();
    let max_v = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !max_v.is_finite() {
        return max_v;
    }
    let sum: f64 = vals.iter().map(|&x| (x - max_v).exp()).sum();
    max_v + sum.ln()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_syllabary_corpus(seed: u64, num_seqs: usize) -> Vec<Vec<String>> {
        // 12 syllables divided into 4 phonotactic/morphological classes:
        // Initials (S0..S2), Medial stems (S3..S6), Verb-like nuclei (S7..S9), Finals (S10..S11)
        // with Zipfian preference within each class and strict phonotactic transitions.
        let mut rng = seed.wrapping_mul(6364136223846793005).wrapping_add(17);
        let mut next_u64 = || -> u64 {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            rng
        };
        let pick_zipf = |rng_fn: &mut dyn FnMut() -> u64, items: &[usize]| -> usize {
            let r = (rng_fn() >> 32) as f64 / (u32::MAX as f64);
            let weights: Vec<f64> = (0..items.len())
                .map(|i| 1.0 / (i as f64 + 1.0).powf(1.2))
                .collect();
            let tot: f64 = weights.iter().sum();
            let mut acc = 0.0;
            for (&item, w) in items.iter().zip(weights) {
                acc += w / tot;
                if r <= acc {
                    return item;
                }
            }
            items[0]
        };

        let mut seqs = Vec::with_capacity(num_seqs);
        for _ in 0..num_seqs {
            let mut seq = Vec::new();
            let s0 = pick_zipf(&mut next_u64, &[0, 1, 2]);
            seq.push(format!("SYL_{s0:02}"));
            let s1 = match s0 {
                0 => pick_zipf(&mut next_u64, &[3, 4, 5]),
                1 => pick_zipf(&mut next_u64, &[4, 5, 6]),
                _ => pick_zipf(&mut next_u64, &[5, 6, 3]),
            };
            seq.push(format!("SYL_{s1:02}"));
            let s2 = match s1 {
                3 | 4 => pick_zipf(&mut next_u64, &[7, 8]),
                _ => pick_zipf(&mut next_u64, &[8, 9]),
            };
            seq.push(format!("SYL_{s2:02}"));
            let s3 = if s2 == 7 {
                10
            } else {
                pick_zipf(&mut next_u64, &[10, 11])
            };
            seq.push(format!("SYL_{s3:02}"));
            if (next_u64() >> 32).is_multiple_of(3) {
                let s4 = pick_zipf(&mut next_u64, &[3, 4, 6]);
                seq.push(format!("SYL_{s4:02}"));
                let s5 = pick_zipf(&mut next_u64, &[10, 11]);
                seq.push(format!("SYL_{s5:02}"));
            }
            seqs.push(seq);
        }
        seqs
    }

    #[test]
    fn entropy_and_zipf_distinguish_syllabary_from_noise_and_emblems() {
        // 1. Structured linguistic syllabary (Zipfian + phonotactic transitions)
        let ling_seqs = synthetic_syllabary_corpus(42, 400);
        let ling_refs: Vec<&[String]> = ling_seqs.iter().map(Vec::as_slice).collect();
        let ling_prof = analyze_script_profile(&ling_refs);
        assert_eq!(
            ling_prof.regime,
            ScriptRegime::StructuredLinguisticCandidate
        );
        assert!(ling_prof.zipf_mandelbrot_alpha >= 0.45);
        assert!(ling_prof.excess_bigram_mi_bits >= 0.25);

        // 2. Uniform random noise over 12 signs
        let mut rng = 123456789u64;
        let mut noise_seqs = Vec::new();
        for _ in 0..400 {
            let mut row = Vec::new();
            for _ in 0..5 {
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                let sym = ((rng >> 32) as usize) % 12;
                row.push(format!("N_{sym:02}"));
            }
            noise_seqs.push(row);
        }
        let noise_refs: Vec<&[String]> = noise_seqs.iter().map(Vec::as_slice).collect();
        let noise_prof = analyze_script_profile(&noise_refs);
        assert_eq!(noise_prof.regime, ScriptRegime::UniformRandomNoise);
        assert!(noise_prof.normalized_unigram_entropy > 0.96);
        assert!(noise_prof.excess_bigram_mi_bits < 0.08);

        // 3. Repetitive non-linguistic emblem list (deterministic fixed badges repeated)
        let templates = [
            vec!["EMB_SUN", "EMB_HAWK", "EMB_CROWN", "EMB_SEAL"],
            vec!["EMB_MOON", "EMB_LION", "EMB_STAFF", "EMB_SEAL"],
            vec!["EMB_STAR", "EMB_FISH", "EMB_RING", "EMB_SEAL"],
        ];
        let mut emb_seqs = Vec::new();
        for i in 0..300 {
            let row: Vec<String> = templates[i % templates.len()]
                .iter()
                .map(|s| (*s).into())
                .collect();
            emb_seqs.push(row);
        }
        let emb_refs: Vec<&[String]> = emb_seqs.iter().map(Vec::as_slice).collect();
        let emb_prof = analyze_script_profile(&emb_refs);
        assert_eq!(emb_prof.regime, ScriptRegime::RepetitiveEmblemList);
        assert!(emb_prof.conditional_bigram_entropy_bits < 0.50);

        // 4. Token-shuffled linguistic corpus (Zipfian unigrams preserved, syntax/phonotactics destroyed)
        let mut flat: Vec<String> = ling_seqs.iter().flat_map(|s| s.iter().cloned()).collect();
        let mut srng = 99991u64;
        for i in (1..flat.len()).rev() {
            srng = srng.wrapping_mul(6364136223846793005).wrapping_add(1);
            let j = ((srng >> 32) as usize) % (i + 1);
            flat.swap(i, j);
        }
        let mut pos = 0usize;
        let mut shuf_ling = Vec::with_capacity(ling_seqs.len());
        for s in &ling_seqs {
            shuf_ling.push(flat[pos..pos + s.len()].to_vec());
            pos += s.len();
        }
        let shuf_ling_refs: Vec<&[String]> = shuf_ling.iter().map(Vec::as_slice).collect();
        let shuf_prof = analyze_script_profile(&shuf_ling_refs);
        assert_eq!(shuf_prof.regime, ScriptRegime::MemorylessZipfianSequence);
        assert!(shuf_prof.excess_bigram_mi_bits < 0.08);
    }

    #[test]
    fn gw_sinkhorn_aligns_unknown_signs_and_passes_opaque_relabel_and_shuffled_anchor_controls() {
        let target_corpus = synthetic_syllabary_corpus(100, 600);
        let source_raw = synthetic_syllabary_corpus(202, 600);

        // Create opaque cryptographic bijection mapping SYL_00..SYL_11 -> GLYPH_...
        let perm = [7usize, 2, 11, 0, 9, 4, 1, 10, 3, 8, 5, 6];
        let opaque_names: Vec<String> = (0..12)
            .map(|i| format!("GLYPH_{:02X}", (i * 37 + 19) % 256))
            .collect();
        let mut true_map: BTreeMap<String, String> = BTreeMap::new();
        for (orig_i, &p_idx) in perm.iter().enumerate() {
            true_map.insert(opaque_names[p_idx].clone(), format!("SYL_{orig_i:02}"));
        }

        let unk_corpus: Vec<Vec<String>> = source_raw
            .iter()
            .map(|seq| {
                seq.iter()
                    .map(|tok| {
                        let idx: usize = tok[4..].parse().expect("index");
                        opaque_names[perm[idx]].clone()
                    })
                    .collect()
            })
            .collect();

        let tgt_refs: Vec<&[String]> = target_corpus.iter().map(Vec::as_slice).collect();
        let unk_refs: Vec<&[String]> = unk_corpus.iter().map(Vec::as_slice).collect();
        let cand_graph = SignGraph::from_corpus(&tgt_refs, 2).expect("cand graph");
        let unk_graph = SignGraph::from_corpus(&unk_refs, 2).expect("unk graph");

        // Supply 3 structural anchors (one from Initial, Medial, Verb classes) and evaluate recovery on the 9 HELD-OUT signs!
        let true_anchors = vec![
            GraphAnchor {
                source_label: opaque_names[perm[0]].clone(),
                target_label: "SYL_00".into(),
                confidence: 1.0,
            },
            GraphAnchor {
                source_label: opaque_names[perm[3]].clone(),
                target_label: "SYL_03".into(),
                confidence: 1.0,
            },
            GraphAnchor {
                source_label: opaque_names[perm[7]].clone(),
                target_label: "SYL_07".into(),
                confidence: 1.0,
            },
            GraphAnchor {
                source_label: opaque_names[perm[10]].clone(),
                target_label: "SYL_10".into(),
                confidence: 1.0,
            },
        ];

        let cfg = OtAlignmentConfig::default();
        let aligned =
            align_sign_graphs(&unk_graph, &cand_graph, &true_anchors, &cfg).expect("align valid");
        assert!(
            !aligned.global_abstained,
            "valid alignment should not abstain (stress={:.3}, margin={:.3}, conf={:.3})",
            aligned.normalized_structural_stress,
            aligned.mean_top1_margin,
            aligned.mean_top1_confidence
        );

        let heldout_mappings: Vec<&SignAlignment> =
            aligned.mappings.iter().filter(|m| !m.is_anchor).collect();
        let heldout_correct = heldout_mappings
            .iter()
            .filter(|m| {
                m.best_target.as_ref() == true_map.get(&m.source_label)
                    || m.top_candidates
                        .first()
                        .is_some_and(|(lbl, _)| Some(lbl) == true_map.get(&m.source_label))
            })
            .count();
        let heldout_acc = heldout_correct as f64 / heldout_mappings.len().max(1) as f64;
        assert!(
            heldout_acc >= 0.625,
            "expected >= 62.5% held-out sign recovery via GW+Sinkhorn, got {heldout_acc:.3} ({heldout_correct}/{})",
            heldout_mappings.len()
        );

        // Positive Anti-Leakage Check: Opaque relabeling of glyphs yields IDENTICAL transport matrix & stress!
        let relabel_map: BTreeMap<String, String> = opaque_names
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), format!("OPAQUE_RUNE_{i:02}")))
            .collect();
        let rel_corpus: Vec<Vec<String>> = unk_corpus
            .iter()
            .map(|seq| seq.iter().map(|t| relabel_map[t].clone()).collect())
            .collect();
        let rel_refs: Vec<&[String]> = rel_corpus.iter().map(Vec::as_slice).collect();
        let rel_graph = SignGraph::from_corpus(&rel_refs, 2).expect("relabel graph");
        let rel_anchors: Vec<GraphAnchor> = true_anchors
            .iter()
            .map(|a| GraphAnchor {
                source_label: relabel_map[&a.source_label].clone(),
                target_label: a.target_label.clone(),
                confidence: a.confidence,
            })
            .collect();
        let aligned_rel = align_sign_graphs(&rel_graph, &cand_graph, &rel_anchors, &cfg)
            .expect("align relabeled");
        assert!(
            (aligned.gw_discrepancy - aligned_rel.gw_discrepancy).abs() < 1e-6,
            "GW alignment must be strictly invariant to opaque glyph relabeling"
        );

        // NEGATIVE CONTROL 1: Multi-seed shuffled anchors -> recovery collapses & alignment MUST abstain!
        let shuffle_perms = [
            ["SYL_10", "SYL_07", "SYL_00", "SYL_04"],
            ["SYL_09", "SYL_11", "SYL_02", "SYL_05"],
            ["SYL_06", "SYL_01", "SYL_11", "SYL_03"],
            ["SYL_08", "SYL_10", "SYL_04", "SYL_01"],
            ["SYL_05", "SYL_09", "SYL_01", "SYL_06"],
        ];
        for (trial, targets) in shuffle_perms.iter().enumerate() {
            let shuffled_anchors = vec![
                GraphAnchor {
                    source_label: opaque_names[perm[0]].clone(),
                    target_label: targets[0].into(),
                    confidence: 1.0,
                },
                GraphAnchor {
                    source_label: opaque_names[perm[3]].clone(),
                    target_label: targets[1].into(),
                    confidence: 1.0,
                },
                GraphAnchor {
                    source_label: opaque_names[perm[7]].clone(),
                    target_label: targets[2].into(),
                    confidence: 1.0,
                },
                GraphAnchor {
                    source_label: opaque_names[perm[10]].clone(),
                    target_label: targets[3].into(),
                    confidence: 1.0,
                },
            ];
            let shuf_res = align_sign_graphs(&unk_graph, &cand_graph, &shuffled_anchors, &cfg)
                .expect("align shuffled");
            let shuf_committed_correct = shuf_res
                .mappings
                .iter()
                .filter(|m| !m.is_anchor)
                .filter(|m| m.best_target.as_ref() == true_map.get(&m.source_label))
                .count();
            assert!(
                shuf_res.global_abstained,
                "shuffled-anchor trial {trial} must trigger global abstention (stress={:.3}, anc_stress={:.3})",
                shuf_res.normalized_structural_stress, shuf_res.anchor_mismatch_stress
            );
            assert_eq!(
                shuf_committed_correct, 0,
                "shuffled-anchor trial {trial} must commit 0 predictions"
            );
        }

        // NEGATIVE CONTROL 1B: Anchor-dependent symmetric dual-cycle syllabary where GW WITHOUT anchors
        // is automorphically ambiguous (`EquivalenceClass`), valid anchors achieve 100% held-out recovery,
        // and shuffled anchors collapse even raw unconstrained argmax to chance/0%!
        let mut sym_seqs = Vec::new();
        for _ in 0..120 {
            sym_seqs.push(vec![
                "A0".into(),
                "A1".into(),
                "A2".into(),
                "A3".into(),
                "A0".into(),
            ]);
            sym_seqs.push(vec!["A0".into(), "A2".into(), "A3".into(), "B0".into()]);
            sym_seqs.push(vec![
                "B0".into(),
                "B1".into(),
                "B2".into(),
                "B3".into(),
                "B0".into(),
            ]);
            sym_seqs.push(vec!["B0".into(), "B2".into(), "B3".into(), "A0".into()]);
        }
        let sym_refs: Vec<&[String]> = sym_seqs.iter().map(Vec::as_slice).collect();
        let sym_cand = SignGraph::from_corpus(&sym_refs, 1).expect("sym cand");
        let sym_unk_seqs: Vec<Vec<String>> = sym_seqs
            .iter()
            .map(|s| s.iter().map(|t| format!("U_{t}")).collect())
            .collect();
        let sym_unk_refs: Vec<&[String]> = sym_unk_seqs.iter().map(Vec::as_slice).collect();
        let sym_unk = SignGraph::from_corpus(&sym_unk_refs, 1).expect("sym unk");

        // Zero anchors -> automorphic EquivalenceClass abstention
        let sym_no_anc = align_sign_graphs(&sym_unk, &sym_cand, &[], &cfg).expect("sym no anc");
        assert!(sym_no_anc.global_abstained);
        assert!(!sym_no_anc.equivalence_classes.is_empty());

        // Single valid anchor (U_A0 -> A0) breaks symmetry and recovers all 7 held-out signs!
        let sym_valid = align_sign_graphs(
            &sym_unk,
            &sym_cand,
            &[GraphAnchor {
                source_label: "U_A0".into(),
                target_label: "A0".into(),
                confidence: 1.0,
            }],
            &cfg,
        )
        .expect("sym valid");
        let sym_valid_hits = sym_valid
            .mappings
            .iter()
            .filter(|m| !m.is_anchor)
            .filter(|m| {
                m.top_candidates
                    .first()
                    .is_some_and(|(lbl, _)| m.source_label.strip_prefix("U_") == Some(lbl.as_str()))
            })
            .count();
        assert_eq!(
            sym_valid_hits, 7,
            "valid anchor must recover all 7 unanchored signs"
        );

        // Shuffled anchor (U_A0 -> B0, U_A1 -> B3) collapses raw argmax recovery to chance (<= 25%) & abstains!
        let sym_shuf = align_sign_graphs(
            &sym_unk,
            &sym_cand,
            &[
                GraphAnchor {
                    source_label: "U_A0".into(),
                    target_label: "B0".into(),
                    confidence: 1.0,
                },
                GraphAnchor {
                    source_label: "U_A1".into(),
                    target_label: "B3".into(),
                    confidence: 1.0,
                },
            ],
            &cfg,
        )
        .expect("sym shuf");
        let sym_shuf_raw_hits = sym_shuf
            .mappings
            .iter()
            .filter(|m| !m.is_anchor)
            .filter(|m| {
                m.top_candidates
                    .first()
                    .is_some_and(|(lbl, _)| m.source_label.strip_prefix("U_") == Some(lbl.as_str()))
            })
            .count();
        assert!(
            sym_shuf.global_abstained && sym_shuf_raw_hits <= 2,
            "shuffled anchors on symmetric graph must abstain and collapse raw argmax to <=2/6, got {sym_shuf_raw_hits}"
        );

        // NEGATIVE CONTROL 2: Opaque relabeled + edge-scrambled non-isomorphic target graph -> MUST abstain!
        let mut rng = 777u64;
        let mut rand_seqs = Vec::new();
        for _ in 0..500 {
            let mut row = Vec::new();
            for _ in 0..4 {
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                let idx = ((rng >> 32) as usize) % 12;
                row.push(format!("RAND_{idx:02}"));
            }
            rand_seqs.push(row);
        }
        let rand_refs: Vec<&[String]> = rand_seqs.iter().map(Vec::as_slice).collect();
        let rand_graph = SignGraph::from_corpus(&rand_refs, 2).expect("rand graph");
        let rand_anchors = vec![
            GraphAnchor {
                source_label: opaque_names[perm[0]].clone(),
                target_label: "RAND_00".into(),
                confidence: 1.0,
            },
            GraphAnchor {
                source_label: opaque_names[perm[3]].clone(),
                target_label: "RAND_03".into(),
                confidence: 1.0,
            },
            GraphAnchor {
                source_label: opaque_names[perm[7]].clone(),
                target_label: "RAND_07".into(),
                confidence: 1.0,
            },
        ];
        let noise_align =
            align_sign_graphs(&unk_graph, &rand_graph, &rand_anchors, &cfg).expect("align noise");
        assert!(
            noise_align.global_abstained,
            "aligning linguistic script against random unstructured graph must abstain (stress={:.3}, anc_stress={:.3})",
            noise_align.normalized_structural_stress, noise_align.anchor_mismatch_stress
        );
    }

    #[test]
    fn symmetric_automorphic_graph_triggers_equivalence_class_abstention() {
        // Perfectly symmetric 4-cycle A->B->C->D->A with zero anchors: every node is automorphically indistinguishable!
        let seqs = [
            vec!["A".into(), "B".into(), "C".into(), "D".into(), "A".into()],
            vec!["B".into(), "C".into(), "D".into(), "A".into(), "B".into()],
            vec!["C".into(), "D".into(), "A".into(), "B".into(), "C".into()],
            vec!["D".into(), "A".into(), "B".into(), "C".into(), "D".into()],
        ];
        let refs: Vec<&[String]> = seqs.iter().map(Vec::as_slice).collect();
        let g1 = SignGraph::from_corpus(&refs, 1).expect("g1");
        let g2 = SignGraph::from_corpus(&refs, 1).expect("g2");
        let res = align_sign_graphs(&g1, &g2, &[], &OtAlignmentConfig::default()).expect("sym");
        assert!(res.global_abstained);
        assert!(!res.equivalence_classes.is_empty());
    }
}
