//! Pure-Rust Segmental Dynamic Time Warping (DTW) Unsupervised Acoustic Motif Discovery.
//!
//! Pipeline:
//! 1. Hamming-windowed frames transformed via pure-Rust Cooley-Tukey radix-2 FFT
//!    into an equal-area normalized 24-band Mel filterbank log-energy representation (centered & L2-normalized
//!    so motif comparisons are invariant to linear recording gain while rejecting broadband noise).
//! 2. Multi-scale candidate extraction: pause-bounded acoustic islands + energy-valley splitting +
//!    diagonal Segmental DTW scan on long continuous islands.
//! 3. Sakoe-Chiba banded DTW pairwise distance matrix + bounded-diameter clustering requiring
//!    genuine temporal spectral structure (`spectral_contrast` + adjacent-frame coherence) so
//!    unstructured noise and temporally shuffled frames collapse to zero discovered clusters.

use std::f32::consts::PI;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MotifConfig {
    pub frame_ms: u32,
    pub hop_ms: u32,
    pub num_mel_filters: usize,
    pub min_freq_hz: f32,
    pub max_freq_hz: f32,
    /// Sakoe-Chiba warping band radius as fraction of `max(len_a, len_b)`.
    pub sakoe_chiba_band_ratio: f32,
    pub min_motif_ms: u64,
    pub max_motif_ms: u64,
    /// Maximum normalized per-frame DTW feature distance for two segments to cluster together.
    pub max_dtw_distance: f32,
    /// Minimum occurrences required to form a recurring motif cluster.
    pub min_cluster_size: usize,
    /// Minimum spectral contrast `||log_mel_centered||_2` separating structured sounds from flat noise.
    pub min_spectral_contrast: f32,
    /// Maximum Wiener spectral flatness across Mel bands (`0..1`, near `1` for broadband noise).
    pub max_spectral_flatness: f32,
    /// Minimum adjacent-frame cosine similarity rejecting temporally scrambled/random noise trajectories.
    pub min_temporal_coherence: f32,
}

impl Default for MotifConfig {
    fn default() -> Self {
        Self {
            frame_ms: 25,
            hop_ms: 10,
            num_mel_filters: 24,
            min_freq_hz: 80.0,
            max_freq_hz: 7600.0,
            sakoe_chiba_band_ratio: 0.25,
            min_motif_ms: 90,
            max_motif_ms: 1500,
            max_dtw_distance: 0.45,
            min_cluster_size: 2,
            min_spectral_contrast: 2.8,
            max_spectral_flatness: 0.32,
            min_temporal_coherence: 0.55,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MelFrame {
    pub time_ms: u64,
    pub rms: f32,
    pub spectral_contrast: f32,
    pub spectral_flatness: f32,
    pub features: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DtwResult {
    pub normalized_distance: f32,
    pub path_length: usize,
    pub path: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotifInstance {
    pub start_ms: u64,
    pub end_ms: u64,
    pub avg_rms: f32,
    pub distance_to_medoid: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotifCluster {
    pub cluster_id: String,
    pub instances: Vec<MotifInstance>,
    pub mean_duration_ms: u64,
    pub mean_intra_distance: f32,
    pub confidence: f32,
}

/// Discover recurring acoustic motifs across raw unlabeled PCM `f32` samples.
pub fn discover_acoustic_motifs(samples: &[f32], sample_rate: u32) -> Vec<MotifCluster> {
    discover_acoustic_motifs_with_config(samples, sample_rate, &MotifConfig::default())
}

pub fn discover_acoustic_motifs_with_config(
    samples: &[f32],
    sample_rate: u32,
    config: &MotifConfig,
) -> Vec<MotifCluster> {
    let frames = extract_log_mel_frames(samples, sample_rate, config);
    if frames.len() < 12 {
        return Vec::new();
    }

    let max_rms = frames.iter().map(|f| f.rms).fold(0.0f32, f32::max);
    if max_rms < 1e-4 {
        return Vec::new();
    }

    let mut sorted_rms: Vec<f32> = frames.iter().map(|f| f.rms).collect();
    sorted_rms.sort_by(|a, b| a.total_cmp(b));
    let noise_floor = sorted_rms
        .get(sorted_rms.len() / 10)
        .copied()
        .unwrap_or(0.0)
        .min(max_rms * 0.25);
    let active_thresh = (noise_floor * 2.2).max(max_rms * 0.12).max(1e-4);

    // Bridge micro-dips <= 3 frames (~30 ms)
    let mut active = vec![false; frames.len()];
    for (i, f) in frames.iter().enumerate() {
        active[i] = f.rms >= active_thresh;
    }
    let mut gap_start: Option<usize> = None;
    for i in 0..active.len() {
        if !active[i] {
            if gap_start.is_none() {
                gap_start = Some(i);
            }
        } else if let Some(gs) = gap_start {
            if gs > 0 && i - gs <= 3 {
                for slot in &mut active[gs..i] {
                    *slot = true;
                }
            }
            gap_start = None;
        }
    }

    // Collect contiguous active islands
    let hop_ms = config.hop_ms.max(1) as u64;
    let min_frames = ((config.min_motif_ms / hop_ms) as usize).max(5);
    let max_frames = ((config.max_motif_ms / hop_ms) as usize).max(min_frames + 2);

    let mut islands: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < active.len() {
        if active[i] {
            let st = i;
            while i < active.len() && active[i] {
                i += 1;
            }
            if i - st >= min_frames {
                islands.push((st, i));
            }
        } else {
            i += 1;
        }
    }

    // Build candidate motif segments: short/medium islands directly, long islands split by valleys or Segmental DTW
    let mut candidates: Vec<(usize, usize)> = Vec::new();
    for (st, en) in islands {
        let len = en - st;
        if len <= max_frames {
            if segment_passes_structure_gate(&frames[st..en], config) {
                candidates.push((st, en));
            }
        } else {
            let sub = split_island_at_energy_valleys(&frames, st, en, min_frames);
            let mut unresolved_long = Vec::new();
            for (a, b) in sub {
                if b - a <= max_frames {
                    if segment_passes_structure_gate(&frames[a..b], config) {
                        candidates.push((a, b));
                    }
                } else {
                    unresolved_long.push((a, b));
                }
            }
            for (a, b) in unresolved_long {
                let seg_discovered =
                    segmental_dtw_extract(&frames, a, b, min_frames, max_frames, config);
                for (sa, sb) in seg_discovered {
                    if segment_passes_structure_gate(&frames[sa..sb], config) {
                        candidates.push((sa, sb));
                    }
                }
            }
        }
    }

    // Deduplicate overlapping candidate spans (keep distinct non-overlapping occurrences)
    candidates.sort_by_key(|&(a, b)| (a, std::cmp::Reverse(b - a)));
    let mut deduped: Vec<(usize, usize)> = Vec::new();
    for (a, b) in candidates {
        let overlaps = deduped.iter().any(|&(ca, cb)| {
            let inter = cb.min(b).saturating_sub(ca.max(a));
            let min_len = (cb - ca).min(b - a).max(1);
            (inter as f32 / min_len as f32) > 0.55
        });
        if !overlaps {
            deduped.push((a, b));
        }
    }

    if deduped.len() < config.min_cluster_size {
        return Vec::new();
    }

    // Precompute feature slices & pairwise Sakoe-Chiba DTW distance matrix
    let n_cand = deduped.len();
    let seqs: Vec<Vec<Vec<f32>>> = deduped
        .iter()
        .map(|&(a, b)| frames[a..b].iter().map(|f| f.features.clone()).collect())
        .collect();

    let mut dist_mat = vec![vec![f32::INFINITY; n_cand]; n_cand];
    for i in 0..n_cand {
        dist_mat[i][i] = 0.0;
        for j in (i + 1)..n_cand {
            let la = seqs[i].len();
            let lb = seqs[j].len();
            let ratio = la.max(lb) as f32 / la.min(lb).max(1) as f32;
            if ratio > 1.8 {
                continue;
            }
            if let Some(dtw) = sakoe_chiba_dtw(&seqs[i], &seqs[j], config.sakoe_chiba_band_ratio) {
                dist_mat[i][j] = dtw.normalized_distance;
                dist_mat[j][i] = dtw.normalized_distance;
            }
        }
    }

    // Complete-linkage agglomerative clustering bounded strictly by `config.max_dtw_distance`
    let mut groups: Vec<Vec<usize>> = (0..n_cand).map(|idx| vec![idx]).collect();
    loop {
        let mut best_pair: Option<(usize, usize, f32)> = None;
        for g1 in 0..groups.len() {
            for g2 in (g1 + 1)..groups.len() {
                let mut max_link = 0.0f32;
                for &u in &groups[g1] {
                    for &v in &groups[g2] {
                        max_link = max_link.max(dist_mat[u][v]);
                    }
                }
                if max_link <= config.max_dtw_distance
                    && best_pair.is_none_or(|(_, _, d)| max_link < d)
                {
                    best_pair = Some((g1, g2, max_link));
                }
            }
        }
        let Some((g1, g2, _)) = best_pair else {
            break;
        };
        let merged = groups.remove(g2);
        groups[g1].extend(merged);
    }

    let frame_dur_ms = config.frame_ms as u64;
    let mut clusters = Vec::new();
    let mut cid = 1usize;

    for mut members in groups {
        if members.len() < config.min_cluster_size {
            continue;
        }
        members.sort_by_key(|&idx| deduped[idx].0);

        // Select cluster medoid (member minimizing sum of DTW distances to others in cluster)
        let medoid_idx = *members
            .iter()
            .min_by(|&&a, &&b| {
                let sa: f32 = members.iter().map(|&k| dist_mat[a][k]).sum();
                let sb: f32 = members.iter().map(|&k| dist_mat[b][k]).sum();
                sa.total_cmp(&sb)
            })
            .unwrap_or(&members[0]);

        let mut pair_sum = 0.0f32;
        let mut pair_cnt = 0usize;
        for x in 0..members.len() {
            for y in (x + 1)..members.len() {
                pair_sum += dist_mat[members[x]][members[y]];
                pair_cnt += 1;
            }
        }
        let mean_intra_distance = if pair_cnt > 0 {
            pair_sum / pair_cnt as f32
        } else {
            0.0
        };
        if mean_intra_distance > config.max_dtw_distance {
            continue;
        }

        let instances: Vec<MotifInstance> = members
            .iter()
            .map(|&m_idx| {
                let (st, en) = deduped[m_idx];
                let start_ms = frames[st].time_ms.saturating_sub(frame_dur_ms / 2);
                let end_ms = frames[en - 1].time_ms + hop_ms;
                let avg_rms = frames[st..en].iter().map(|f| f.rms).sum::<f32>() / (en - st) as f32;
                MotifInstance {
                    start_ms,
                    end_ms,
                    avg_rms,
                    distance_to_medoid: dist_mat[m_idx][medoid_idx],
                }
            })
            .collect();

        let mean_duration_ms = instances
            .iter()
            .map(|ins| ins.end_ms - ins.start_ms)
            .sum::<u64>()
            / instances.len() as u64;
        let confidence =
            (1.0 - mean_intra_distance / config.max_dtw_distance.max(1e-4)).clamp(0.0, 1.0);

        clusters.push(MotifCluster {
            cluster_id: format!("motif-{cid:02}"),
            instances,
            mean_duration_ms,
            mean_intra_distance,
            confidence,
        });
        cid += 1;
    }

    clusters.sort_by_key(|c| c.instances.first().map(|i| i.start_ms).unwrap_or(0));
    clusters
}

fn segment_passes_structure_gate(seg: &[MelFrame], config: &MotifConfig) -> bool {
    if seg.len() < 5 {
        return false;
    }
    let mean_contrast = seg.iter().map(|f| f.spectral_contrast).sum::<f32>() / seg.len() as f32;
    if mean_contrast < config.min_spectral_contrast {
        return false;
    }
    let mean_flatness = seg.iter().map(|f| f.spectral_flatness).sum::<f32>() / seg.len() as f32;
    if mean_flatness > config.max_spectral_flatness {
        return false;
    }
    let mut adj_sum = 0.0f32;
    for w in seg.windows(2) {
        let dot: f32 = w[0]
            .features
            .iter()
            .zip(&w[1].features)
            .map(|(a, b)| a * b)
            .sum();
        adj_sum += dot;
    }
    let mean_adj = adj_sum / (seg.len() - 1) as f32;
    mean_adj >= config.min_temporal_coherence
}

fn split_island_at_energy_valleys(
    frames: &[MelFrame],
    st: usize,
    en: usize,
    min_frames: usize,
) -> Vec<(usize, usize)> {
    let mut cuts = vec![st];
    let local_peak = frames[st..en].iter().map(|f| f.rms).fold(0.0f32, f32::max);
    let valley_thresh = local_peak * 0.25;
    let mut idx = st + min_frames;
    while idx + min_frames < en {
        if frames[idx].rms < valley_thresh
            && frames[idx].rms <= frames[idx - 1].rms
            && frames[idx].rms <= frames[idx + 1].rms
        {
            let prev_cut = *cuts.last().unwrap_or(&st);
            if idx - prev_cut >= min_frames {
                cuts.push(idx);
                idx += min_frames;
                continue;
            }
        }
        idx += 1;
    }
    cuts.push(en);
    cuts.windows(2)
        .filter_map(|w| (w[1] - w[0] >= min_frames).then_some((w[0], w[1])))
        .collect()
}

/// Segmental DTW diagonal scanner for continuous audio islands lacking clear silence gaps.
fn segmental_dtw_extract(
    frames: &[MelFrame],
    st: usize,
    en: usize,
    min_frames: usize,
    max_frames: usize,
    config: &MotifConfig,
) -> Vec<(usize, usize)> {
    let len = en - st;
    if len < 2 * min_frames {
        return Vec::new();
    }
    let win_len = (min_frames.max(15)).min(len / 2);
    let stride = 3usize;
    let mut extracted: Vec<(usize, usize)> = Vec::new();

    let mut i = st;
    while i + win_len <= en {
        let mut j = i + win_len;
        while j + win_len <= en {
            let seq_a: Vec<Vec<f32>> = frames[i..i + win_len]
                .iter()
                .map(|f| f.features.clone())
                .collect();
            let seq_b: Vec<Vec<f32>> = frames[j..j + win_len]
                .iter()
                .map(|f| f.features.clone())
                .collect();
            if let Some(dtw) = sakoe_chiba_dtw(&seq_a, &seq_b, config.sakoe_chiba_band_ratio)
                && dtw.normalized_distance <= config.max_dtw_distance * 0.85
            {
                // Greedily extend matching endpoints while frame distance remains tight
                let mut a_end = i + win_len;
                let mut b_end = j + win_len;
                while a_end < j
                    && b_end < en
                    && (a_end - i) < max_frames
                    && (b_end - j) < max_frames
                    && l2_dist(&frames[a_end].features, &frames[b_end].features)
                        <= config.max_dtw_distance * 1.15
                {
                    a_end += 1;
                    b_end += 1;
                }
                extracted.push((i, a_end));
                extracted.push((j, b_end));
                j = b_end;
                continue;
            }
            j += stride;
        }
        i += stride;
    }
    extracted
}

/// Extract Hamming-windowed FFT + equal-area Mel filterbank log-energy frames.
pub fn extract_log_mel_frames(
    samples: &[f32],
    sample_rate: u32,
    config: &MotifConfig,
) -> Vec<MelFrame> {
    if samples.is_empty() || sample_rate == 0 {
        return Vec::new();
    }
    let frame_len =
        (((sample_rate as u64 * config.frame_ms.max(8) as u64) / 1000) as usize).max(32);
    let hop_len = (((sample_rate as u64 * config.hop_ms.max(2) as u64) / 1000) as usize).max(1);
    if samples.len() < frame_len {
        return Vec::new();
    }

    let n_fft = frame_len.next_power_of_two();
    let window: Vec<f32> = (0..frame_len)
        .map(|n| 0.54 - 0.46 * (2.0 * PI * n as f32 / (frame_len - 1).max(1) as f32).cos())
        .collect();
    let filters = build_equal_area_mel_filterbank(
        config.num_mel_filters.max(8),
        n_fft,
        sample_rate,
        config.min_freq_hz,
        config.max_freq_hz,
    );

    let clean: Vec<f32> = samples
        .iter()
        .map(|&raw| if raw.is_finite() { raw } else { 0.0 })
        .collect();

    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut re = vec![0.0f32; n_fft];
    let mut im = vec![0.0f32; n_fft];
    let num_bins = n_fft / 2 + 1;
    let mut power = vec![0.0f32; num_bins];

    while pos + frame_len <= clean.len() {
        let raw_win = &clean[pos..pos + frame_len];
        let rms = (raw_win.iter().map(|&x| x * x).sum::<f32>() / frame_len as f32).sqrt();

        re.fill(0.0);
        im.fill(0.0);
        for (i, (&s, &w)) in raw_win.iter().zip(&window).enumerate() {
            re[i] = s * w;
        }
        fft_radix2_inplace(&mut re, &mut im);

        for k in 0..num_bins {
            power[k] = re[k] * re[k] + im[k] * im[k];
        }

        let mut band_energies = Vec::with_capacity(filters.len());
        let mut log_mel = Vec::with_capacity(filters.len());
        for filt in &filters {
            let mut e = 0.0f32;
            for &(bin, w) in filt {
                e += w * power[bin];
            }
            let e_clamped = e.max(1e-10);
            band_energies.push(e_clamped);
            log_mel.push(e_clamped.ln());
        }

        let mean_log = log_mel.iter().sum::<f32>() / log_mel.len() as f32;
        let spectral_flatness =
            compute_min_subband_fft_sfm(&power, sample_rate, n_fft, config.min_freq_hz);

        for v in &mut log_mel {
            *v -= mean_log;
        }
        let norm = log_mel.iter().map(|v| v * v).sum::<f32>().sqrt();
        let spectral_contrast = norm;
        let denom = norm.max(1e-6);
        for v in &mut log_mel {
            *v /= denom;
        }

        let time_ms = (((pos + frame_len / 2) as u64) * 1000) / sample_rate as u64;
        out.push(MelFrame {
            time_ms,
            rms,
            spectral_contrast,
            spectral_flatness,
            features: log_mel,
        });
        pos += hop_len;
    }
    out
}

/// Minimum Wiener spectral flatness across energetic 16-bin FFT sub-bands.
/// Exponentially distributed FFT bins of broadband white/pink noise yield ~e^(-gamma) ~= 0.56,
/// whereas harmonic/formant motifs concentrate energy into narrow spectral peaks (<< 0.25).
fn compute_min_subband_fft_sfm(
    power: &[f32],
    sample_rate: u32,
    n_fft: usize,
    min_freq_hz: f32,
) -> f32 {
    let bin_hz = sample_rate as f32 / n_fft.max(1) as f32;
    let lo_bin = ((min_freq_hz / bin_hz).ceil() as usize).max(1);
    let hi_bin = (((4500.0 / bin_hz).floor() as usize).min(power.len())).max(lo_bin + 1);
    if hi_bin <= lo_bin {
        return 1.0;
    }
    let total_p: f32 = power[lo_bin..hi_bin].iter().sum();
    if total_p <= 1e-12 {
        return 1.0;
    }
    let chunk_size = 16usize.min(hi_bin - lo_bin).max(4);
    let mut min_sfm = 1.0f32;
    let mut idx = lo_bin;
    while idx + chunk_size <= hi_bin {
        let slice = &power[idx..idx + chunk_size];
        let chunk_sum: f32 = slice.iter().sum();
        if chunk_sum >= total_p * 0.03 {
            let arith = (chunk_sum / chunk_size as f32).max(1e-12);
            let mean_ln = slice.iter().map(|&p| p.max(1e-12).ln()).sum::<f32>() / chunk_size as f32;
            let sfm = (mean_ln.exp() / arith).clamp(0.0, 1.0);
            if sfm < min_sfm {
                min_sfm = sfm;
            }
        }
        idx += chunk_size / 2;
    }
    min_sfm
}

/// Sakoe-Chiba banded Dynamic Time Warping alignment between two equal-dimensional feature sequences.
pub fn sakoe_chiba_dtw(
    seq_a: &[Vec<f32>],
    seq_b: &[Vec<f32>],
    band_ratio: f32,
) -> Option<DtwResult> {
    let n = seq_a.len();
    let m = seq_b.len();
    if n == 0 || m == 0 {
        return None;
    }
    let ratio = band_ratio.clamp(0.05, 1.0);
    let band = ((n.max(m) as f32 * ratio).ceil() as usize).max(n.abs_diff(m) + 2);

    let mut cost = vec![vec![f32::INFINITY; m + 1]; n + 1];
    let mut back = vec![vec![0u8; m + 1]; n + 1];
    cost[0][0] = 0.0;

    for i in 1..=n {
        let j_center = (i as f32 * (m as f32 / n as f32)).round() as isize;
        let j_lo = (j_center - band as isize).max(1) as usize;
        let j_hi = (j_center + band as isize).min(m as isize) as usize;
        for j in j_lo..=j_hi {
            let d = l2_dist(&seq_a[i - 1], &seq_b[j - 1]);
            let c_diag = cost[i - 1][j - 1];
            let c_up = cost[i - 1][j];
            let c_left = cost[i][j - 1];
            let (prev_min, dir) = if c_diag <= c_up && c_diag <= c_left {
                (c_diag, 1u8)
            } else if c_up <= c_left {
                (c_up, 2u8)
            } else {
                (c_left, 3u8)
            };
            if prev_min.is_finite() {
                cost[i][j] = d + prev_min;
                back[i][j] = dir;
            }
        }
    }

    let total = cost[n][m];
    if !total.is_finite() {
        return None;
    }

    let mut path = Vec::with_capacity(n + m);
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        path.push((i - 1, j - 1));
        match back[i][j] {
            1 => {
                i -= 1;
                j -= 1;
            }
            2 => i -= 1,
            3 => j -= 1,
            _ => break,
        }
    }
    path.reverse();
    let path_len = path.len().max(1);
    Some(DtwResult {
        normalized_distance: total / path_len as f32,
        path_length: path_len,
        path,
    })
}

fn l2_dist(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| {
            let d = x - y;
            d * d
        })
        .sum::<f32>()
        .sqrt()
}

fn hz_to_mel(hz: f32) -> f32 {
    2595.0 * (1.0 + hz / 700.0).log10()
}

fn mel_to_hz(mel: f32) -> f32 {
    700.0 * (10.0f32.powf(mel / 2595.0) - 1.0)
}

fn build_equal_area_mel_filterbank(
    num_filters: usize,
    n_fft: usize,
    sample_rate: u32,
    min_hz: f32,
    max_hz: f32,
) -> Vec<Vec<(usize, f32)>> {
    let nyquist = sample_rate as f32 * 0.5;
    let lo_hz = min_hz.clamp(20.0, nyquist * 0.4);
    let hi_hz = max_hz.min(nyquist * 0.96).max(lo_hz + 100.0);
    let mel_lo = hz_to_mel(lo_hz);
    let mel_hi = hz_to_mel(hi_hz);
    let num_bins = n_fft / 2 + 1;

    let points: Vec<f32> = (0..=(num_filters + 1))
        .map(|i| {
            let m = mel_lo + (mel_hi - mel_lo) * (i as f32) / ((num_filters + 1) as f32);
            let hz = mel_to_hz(m);
            (hz * n_fft as f32 / sample_rate as f32).clamp(0.0, (num_bins - 1) as f32)
        })
        .collect();

    let mut bank = Vec::with_capacity(num_filters);
    for m in 0..num_filters {
        let left = points[m];
        let center = points[m + 1];
        let right = points[m + 2];
        let mut weights = Vec::new();
        let mut sum = 0.0f32;
        let start_bin = (left.floor() as usize).max(1);
        let end_bin = (right.ceil() as usize).min(num_bins - 1);
        for k in start_bin..=end_bin {
            let kf = k as f32;
            let w = if kf >= left && kf <= center && center > left {
                (kf - left) / (center - left)
            } else if kf > center && kf <= right && right > center {
                (right - kf) / (right - center)
            } else {
                0.0
            };
            if w > 1e-6 {
                weights.push((k, w));
                sum += w;
            }
        }
        // Equal-area normalize so flat white noise produces uniform power across bands!
        if sum > 1e-9 {
            for (_, w) in &mut weights {
                *w /= sum;
            }
        }
        bank.push(weights);
    }
    bank
}

/// Pure-Rust iterative Cooley-Tukey radix-2 complex FFT (`re.len()` must be a power of two).
fn fft_radix2_inplace(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    if n <= 1 || im.len() != n || !n.is_power_of_two() {
        return;
    }

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    // Butterfly stages
    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let ang = -2.0 * PI / len as f32;
        let wlen_re = ang.cos();
        let wlen_im = ang.sin();
        let mut i = 0usize;
        while i < n {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..half {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let t_re = re[i + k + half] * w_re - im[i + k + half] * w_im;
                let t_im = re[i + k + half] * w_im + im[i + k + half] * w_re;
                re[i + k] = u_re + t_re;
                im[i + k] = u_im + t_im;
                re[i + k + half] = u_re - t_re;
                im[i + k + half] = u_im - t_im;
                let next_w_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_w_re;
            }
            i += len;
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::write_wav_16k_mono;

    fn append_chirp_motif(
        buf: &mut Vec<f32>,
        sr: u32,
        dur_ms: u32,
        f_start: f32,
        f_mid: f32,
        f_end: f32,
        amp: f32,
    ) {
        let n = (sr as usize * dur_ms as usize) / 1000;
        let mut phase = 0.0f32;
        for i in 0..n {
            let u = i as f32 / n.max(1) as f32;
            let f = if u < 0.5 {
                f_start + (f_mid - f_start) * (u * 2.0)
            } else {
                f_mid + (f_end - f_mid) * ((u - 0.5) * 2.0)
            };
            phase += 2.0 * PI * f / sr as f32;
            let env = (u * 10.0).min(1.0) * ((1.0 - u) * 10.0).min(1.0);
            let s = 0.60 * phase.sin() + 0.25 * (2.0 * phase).sin() + 0.15 * (3.0 * phase).sin();
            buf.push(amp * env * s);
        }
    }

    fn append_gap(buf: &mut Vec<f32>, sr: u32, dur_ms: u32) {
        let n = (sr as usize * dur_ms as usize) / 1000;
        buf.extend(std::iter::repeat_n(0.0f32, n));
    }

    #[test]
    fn discovers_warped_and_gain_scaled_motifs_from_unlabeled_wav() {
        let sr = 16_000u32;
        let mut pcm = Vec::new();
        append_gap(&mut pcm, sr, 80);
        // Occurrence 1 of Motif A (rising glide 320 -> 780 -> 950 Hz, 240 ms)
        append_chirp_motif(&mut pcm, sr, 240, 320.0, 780.0, 950.0, 0.50);
        append_gap(&mut pcm, sr, 140);
        // Occurrence 1 of Motif B (falling glide 1450 -> 820 -> 420 Hz, 240 ms)
        append_chirp_motif(&mut pcm, sr, 240, 1450.0, 820.0, 420.0, 0.45);
        append_gap(&mut pcm, sr, 140);
        // Occurrence 2 of Motif A (time-warped 290 ms, quieter amp 0.28)
        append_chirp_motif(&mut pcm, sr, 290, 320.0, 780.0, 950.0, 0.28);
        append_gap(&mut pcm, sr, 140);
        // Singleton distractor C (occurs only once -> must NOT form a recurring cluster!)
        append_chirp_motif(&mut pcm, sr, 230, 600.0, 610.0, 600.0, 0.40);
        append_gap(&mut pcm, sr, 140);
        // Occurrence 2 of Motif B (time-warped 200 ms, louder amp 0.65)
        append_chirp_motif(&mut pcm, sr, 200, 1450.0, 820.0, 420.0, 0.65);
        append_gap(&mut pcm, sr, 80);

        // Round-trip through real 16kHz PCM WAV file via crate ingest/reader!
        let wav_path = std::env::temp_dir().join(format!(
            "ut_audio_motif_test_{}_{}.wav",
            std::process::id(),
            ut_core::csprng_hex(6)
        ));
        write_wav_16k_mono(&wav_path, &pcm).expect("write wav");
        let decoded = crate::ingest::decode_audio_file(&wav_path, false).expect("decode wav");
        let _ = std::fs::remove_file(&wav_path);

        let clusters = discover_acoustic_motifs(&decoded.samples_mono_f32, decoded.sample_rate);
        assert_eq!(
            clusters.len(),
            2,
            "expected exactly 2 recurring motif clusters (A and B), got {:?}",
            clusters
        );
        assert_eq!(clusters[0].instances.len(), 2);
        assert_eq!(clusters[1].instances.len(), 2);
        // Cluster 0 instances should match Motif A timestamps (~80..320ms and ~840..1130ms)
        assert!(clusters[0].instances[0].start_ms < 150);
        assert!(clusters[0].instances[1].start_ms > 750 && clusters[0].instances[1].start_ms < 950);
        // Cluster 1 instances should match Motif B timestamps (~460..700ms and ~1500..1700ms)
        assert!(clusters[1].instances[0].start_ms > 380 && clusters[1].instances[0].start_ms < 540);
        assert!(clusters[1].instances[1].start_ms > 1400);
        assert!(clusters[0].confidence > 0.35 && clusters[1].confidence > 0.35);
    }

    #[test]
    fn negative_controls_noise_and_shuffled_slices_yield_zero_clusters() {
        let sr = 16_000u32;

        // 1. White / Gaussian-like deterministic pseudo-random noise segments separated by gaps
        let mut rng = 987654321u64;
        let mut noise_pcm = Vec::new();
        for _ in 0..4 {
            for _ in 0..(sr as usize / 4) {
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                let u1 = ((rng >> 32) as f32 / u32::MAX as f32) * 2.0 - 1.0;
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                let u2 = ((rng >> 32) as f32 / u32::MAX as f32) * 2.0 - 1.0;
                noise_pcm.push(0.3 * (u1 + u2) * 0.5);
            }
            append_gap(&mut noise_pcm, sr, 140);
        }
        let noise_clusters = discover_acoustic_motifs(&noise_pcm, sr);
        assert!(
            noise_clusters.is_empty(),
            "white noise must yield 0 motif clusters, got {:?}",
            noise_clusters
        );

        // 2. Temporally shuffled 25 ms slices of genuine recurring motifs: destroys temporal order
        //    while preserving exact global spectrum & RMS islands!
        let mut orig = Vec::new();
        for _ in 0..3 {
            append_chirp_motif(&mut orig, sr, 280, 300.0, 950.0, 1500.0, 0.50);
            append_gap(&mut orig, sr, 150);
        }
        let slice_len = (sr as usize * 25) / 1000; // 400 samples = 25 ms
        let mut shuffled = orig.clone();
        // Shuffle non-silent active segments internally in 25ms chunks
        let mut srng = 55555u64;
        for seg_start in [0usize, 6880, 13760] {
            let n_chunks = (280 / 25).min((shuffled.len() - seg_start) / slice_len);
            let mut chunks: Vec<Vec<f32>> = (0..n_chunks)
                .map(|c| {
                    let s = seg_start + c * slice_len;
                    shuffled[s..s + slice_len].to_vec()
                })
                .collect();
            for i in (1..chunks.len()).rev() {
                srng = srng.wrapping_mul(6364136223846793005).wrapping_add(1);
                let j = ((srng >> 32) as usize) % (i + 1);
                chunks.swap(i, j);
            }
            for (c, ch) in chunks.into_iter().enumerate() {
                let s = seg_start + c * slice_len;
                shuffled[s..s + slice_len].copy_from_slice(&ch);
            }
        }
        let shuf_clusters = discover_acoustic_motifs(&shuffled, sr);
        assert!(
            shuf_clusters.is_empty(),
            "temporally shuffled motifs must yield 0 clusters, got {:?}",
            shuf_clusters
        );

        // 3. Pink (1/f-like colored) noise negative control must also yield 0 clusters
        let mut pink_pcm = Vec::new();
        let mut p_rng = 314159265u64;
        let mut b0 = 0.0f32;
        let mut b1 = 0.0f32;
        let mut b2 = 0.0f32;
        for _ in 0..4 {
            for _ in 0..(sr as usize / 4) {
                p_rng = p_rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                let white = ((p_rng >> 32) as f32 / u32::MAX as f32) * 2.0 - 1.0;
                b0 = 0.997 * b0 + white * 0.029;
                b1 = 0.985 * b1 + white * 0.032;
                b2 = 0.950 * b2 + white * 0.048;
                pink_pcm.push((b0 + b1 + b2 + white * 0.08).clamp(-1.0, 1.0));
            }
            append_gap(&mut pink_pcm, sr, 140);
        }
        let pink_clusters = discover_acoustic_motifs(&pink_pcm, sr);
        assert!(
            pink_clusters.is_empty(),
            "pink colored noise must yield 0 motif clusters, got {:?}",
            pink_clusters
        );
    }

    #[test]
    fn continuous_stream_without_pauses_discovers_motifs_via_segmental_dtw() {
        let sr = 16_000u32;
        let mut pcm = Vec::new();
        // Concatenate continuous motifs (total > 1.8s with zero silence gaps!)
        append_chirp_motif(&mut pcm, sr, 280, 320.0, 900.0, 420.0, 0.50);
        append_chirp_motif(&mut pcm, sr, 280, 1300.0, 750.0, 1400.0, 0.45);
        append_chirp_motif(&mut pcm, sr, 280, 320.0, 900.0, 420.0, 0.35);
        append_chirp_motif(&mut pcm, sr, 280, 1300.0, 750.0, 1400.0, 0.50);
        append_chirp_motif(&mut pcm, sr, 280, 500.0, 500.0, 500.0, 0.40);
        append_chirp_motif(&mut pcm, sr, 280, 320.0, 900.0, 420.0, 0.45);

        let clusters = discover_acoustic_motifs(&pcm, sr);
        assert!(
            !clusters.is_empty() && clusters.iter().any(|c| c.instances.len() >= 2),
            "Segmental DTW should discover recurring multi-instance motifs without silence gaps"
        );
    }
}
