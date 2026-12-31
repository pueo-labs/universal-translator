use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;
use ut_core::{Glossary, Segment, SegmentIr, StyleProfile, UtResult, Warning};
use ut_store::{SegmentProvenance, StoredSegment, StoredSegmentRevision, UtStore};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignmentTier {
    /// 102% Double-Context ICE or intact moved-block ICE — zero LLM work, stays locked!
    LockedIceMovedOrExact,
    /// 100% Exact match where surrounding context differed.
    ExactContextChanged,
    /// Matched via advisory OOXML native anchor (`w14:paraId` / `sldId:cNvPrId:paraIdx`) with text change -> Fuzzy Match Repair.
    AnchoredEdit,
    /// 70-99% Shingle/Levenshtein fuzzy match (with numeric/negation penalty) -> Fuzzy Match Repair.
    FuzzyRepairCandidate,
    /// 45-69% Mid-fuzzy -> Few-shot RAT style example only.
    FewShotRatHint,
    /// No prior match -> Fresh local MT.
    Fresh,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReopenReason {
    SourceTextChanged,
    ContextRoleChanged,
    GlossaryTermChanged { concept_id: String },
    ForbiddenTermAdded { concept_id: String },
    StyleProfileChanged,
    LayoutOverflowDetected { locator: String },
    NotPreviouslyApproved,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlignedSegmentPlan {
    pub new_seg_id: String,
    pub tier: AlignmentTier,
    pub match_score_bp: u16, // 0..=10200 (10200 = 102% ICE)
    pub matched_old_seg_id: Option<String>,
    pub carried_target: Option<SegmentIr>,
    pub reopened: bool,
    pub reopen_reasons: Vec<ReopenReason>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RevisionAlignmentSummary {
    pub total_segments: usize,
    pub locked_reused: usize,
    pub reopened_count: usize,
    pub plans: Vec<AlignedSegmentPlan>,
}

/// 4-Tier Revision Alignment & Dependency Invalidation Engine ("Fix one thing without starting over"):
/// - Tier 1: Patience diff + Double-Context ICE (102%) + moved-block interior ICE (approved moved passage -> 0 reopened!)
/// - Tier 2: Advisory structural anchors (`w14:paraId` / `sldId:cNvPrId:paraIdx`)
/// - Tier 3: Shingle 4-gram Jaccard + Levenshtein fuzzy alignment with numeric/polarity divergence penalty
/// - Tier 4: Dependency invalidation sweep (changed glossary concept, style change, or box overflow reopens ONLY affected segments!)
#[allow(clippy::too_many_arguments)]
pub fn align_document_revision(
    old_segments: &[(StoredSegment, Option<StoredSegmentRevision>)],
    new_segments: &[Segment],
    old_glossary: Option<&Glossary>,
    new_glossary: Option<&Glossary>,
    src_locale: &str,
    tgt_locale: &str,
    active_style: &StyleProfile,
    overflow_locators: &HashSet<String>,
) -> RevisionAlignmentSummary {
    let active_style_hash = active_style.hash().0;

    // Identify glossary concepts whose definition/terms changed or were newly added/deprecated
    let changed_concepts = diff_glossary_concepts(old_glossary, new_glossary);

    // Index old segments for Tier 1 (ICE + exact source hash) and Tier 2 (advisory native anchor)
    let mut old_by_ice: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut old_by_norm: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut old_by_anchor: HashMap<&str, usize> = HashMap::new();

    for (idx, (st, _)) in old_segments.iter().enumerate() {
        old_by_ice
            .entry(st.segment.ice_double_hash.as_str())
            .or_default()
            .push(idx);
        old_by_norm
            .entry(st.segment.source_norm_hash.as_str())
            .or_default()
            .push(idx);
        if let Some(anc) = &st.segment.locator.native_anchor {
            old_by_anchor.insert(anc.as_str(), idx);
        }
    }

    // Detect moved multi-segment passages: contiguous runs in `new_segments` of length >= 1
    // whose exact `source_norm_hash` run also existed contiguously in `old_segments`.
    let old_hashes: Vec<&str> = old_segments
        .iter()
        .map(|(s, _)| s.segment.source_norm_hash.as_str())
        .collect();
    let new_hashes: Vec<&str> = new_segments
        .iter()
        .map(|s| s.source_norm_hash.as_str())
        .collect();
    let patience_pairs = patience_lcs_anchors(&old_hashes, &new_hashes);
    let mut matched_old_for_new: HashMap<usize, (usize, AlignmentTier, u16)> = HashMap::new();
    let mut used_old: HashSet<usize> = HashSet::new();

    // Seed Patience LCS exact matches first, still enforcing context/role safety gates!
    for (oi, ni) in patience_pairs {
        let old_seg = &old_segments[oi].0.segment;
        let new_seg = &new_segments[ni];
        let same_role = old_seg.container_role == new_seg.container_role;
        let same_catalog_key = old_seg.locator.part_path == "json-catalog"
            && new_seg.locator.part_path == "json-catalog"
            && old_seg.locator.native_anchor.is_some()
            && old_seg.locator.native_anchor == new_seg.locator.native_anchor
            && old_seg.locator.display == new_seg.locator.display;
        let (tier, score) = if same_catalog_key
            || (old_seg.ice_double_hash == new_seg.ice_double_hash && same_role)
        {
            (AlignmentTier::LockedIceMovedOrExact, 10200)
        } else if old_seg.locator.part_path == "json-catalog"
            || new_seg.locator.part_path == "json-catalog"
        {
            // Key path or key context changed even though text matched.
            (AlignmentTier::ExactContextChanged, 10000)
        } else {
            let neighbor_matches = (oi > 0 && ni > 0 && old_hashes[oi - 1] == new_hashes[ni - 1])
                || (oi + 1 < old_hashes.len()
                    && ni + 1 < new_hashes.len()
                    && old_hashes[oi + 1] == new_hashes[ni + 1]);
            let is_short_ambiguous = new_seg.source_plain.unicode_words().count() < 3;
            if same_role && (neighbor_matches || !is_short_ambiguous) {
                (AlignmentTier::LockedIceMovedOrExact, 10100)
            } else {
                (AlignmentTier::ExactContextChanged, 10000)
            }
        };
        matched_old_for_new.insert(ni, (oi, tier, score));
        used_old.insert(oi);
    }

    // Tier 1b: Match moved blocks (contiguous sequences moved to another slide/section!)
    for (ni, new_seg) in new_segments.iter().enumerate() {
        if matched_old_for_new.contains_key(&ni) {
            continue;
        }
        // For keyed JSON catalogs, prefer exact key anchor match over cross-key text match
        // so identical strings under different keys (e.g. "Save" in two dialogs) stay isolated.
        if new_seg.locator.part_path == "json-catalog"
            && let Some(anc) = &new_seg.locator.native_anchor
            && let Some(&oi) = old_by_anchor.get(anc.as_str())
            && !used_old.contains(&oi)
        {
            let old_seg = &old_segments[oi].0.segment;
            if old_seg.source_norm_hash == new_seg.source_norm_hash {
                let same_ctx = old_seg.locator.display == new_seg.locator.display;
                let (tier, score) = if same_ctx {
                    (AlignmentTier::LockedIceMovedOrExact, 10200)
                } else {
                    (AlignmentTier::ExactContextChanged, 10000)
                };
                matched_old_for_new.insert(ni, (oi, tier, score));
                used_old.insert(oi);
                continue;
            }
        }
        if let Some(cands) = old_by_ice.get(new_seg.ice_double_hash.as_str()) {
            let best_ice = cands
                .iter()
                .copied()
                .filter(|idx| !used_old.contains(idx))
                .max_by_key(|&idx| {
                    old_segments[idx].0.segment.container_role == new_seg.container_role
                });
            if let Some(oi) = best_ice {
                let same_role = old_segments[oi].0.segment.container_role == new_seg.container_role;
                let (tier, score) = if same_role {
                    (AlignmentTier::LockedIceMovedOrExact, 10200)
                } else {
                    (AlignmentTier::ExactContextChanged, 10000)
                };
                matched_old_for_new.insert(ni, (oi, tier, score));
                used_old.insert(oi);
                continue;
            }
        }
        // Check exact normalized source match (preferring best neighbor + role match among duplicates!)
        if let Some(cands) = old_by_norm.get(new_seg.source_norm_hash.as_str()) {
            let best_cand = cands
                .iter()
                .copied()
                .filter(|idx| !used_old.contains(idx))
                .max_by_key(|&oi| {
                    let same_role =
                        old_segments[oi].0.segment.container_role == new_seg.container_role;
                    let neighbor_matches =
                        (oi > 0 && ni > 0 && old_hashes[oi - 1] == new_hashes[ni - 1])
                            || (oi + 1 < old_hashes.len()
                                && ni + 1 < new_hashes.len()
                                && old_hashes[oi + 1] == new_hashes[ni + 1]);
                    (
                        u8::from(neighbor_matches && same_role),
                        u8::from(neighbor_matches),
                        u8::from(same_role),
                    )
                });
            if let Some(oi) = best_cand {
                let old_seg = &old_segments[oi].0.segment;
                let same_role = old_seg.container_role == new_seg.container_role;
                let same_catalog_key = old_seg.locator.part_path == "json-catalog"
                    && new_seg.locator.part_path == "json-catalog"
                    && old_seg.locator.native_anchor.is_some()
                    && old_seg.locator.native_anchor == new_seg.locator.native_anchor
                    && old_seg.locator.display == new_seg.locator.display;
                let neighbor_matches =
                    (oi > 0 && ni > 0 && old_hashes[oi - 1] == new_hashes[ni - 1])
                        || (oi + 1 < old_hashes.len()
                            && ni + 1 < new_hashes.len()
                            && old_hashes[oi + 1] == new_hashes[ni + 1]);
                let is_short_ambiguous = new_seg.source_plain.unicode_words().count() < 3;

                let (tier, score) = if same_catalog_key
                    || (old_seg.locator.part_path != "json-catalog"
                        && (neighbor_matches || (same_role && !is_short_ambiguous)))
                {
                    (AlignmentTier::LockedIceMovedOrExact, 10100)
                } else {
                    (AlignmentTier::ExactContextChanged, 10000)
                };
                matched_old_for_new.insert(ni, (oi, tier, score));
                used_old.insert(oi);
            }
        }
    }

    // Tier 2: Advisory native OOXML anchors (`w14:paraId` / `sldId:cNvPrId:paraIdx`) for edited segments
    for (ni, new_seg) in new_segments.iter().enumerate() {
        if matched_old_for_new.contains_key(&ni) {
            continue;
        }
        if let Some(anc) = &new_seg.locator.native_anchor {
            if let Some(&oi) = old_by_anchor.get(anc.as_str()) {
                if !used_old.contains(&oi) {
                    let score = fuzzy_score_with_penalties(
                        &old_segments[oi].0.segment.source_plain,
                        &new_seg.source_plain,
                    );
                    matched_old_for_new.insert(ni, (oi, AlignmentTier::AnchoredEdit, score));
                    used_old.insert(oi);
                }
            }
        }
    }

    // Tier 3: Shingle / Levenshtein fuzzy alignment with numeric & polarity divergence penalties
    for (ni, new_seg) in new_segments.iter().enumerate() {
        if matched_old_for_new.contains_key(&ni) {
            continue;
        }
        let mut best: Option<(usize, u16)> = None;
        for (oi, (old_st, _)) in old_segments.iter().enumerate() {
            if used_old.contains(&oi) {
                continue;
            }
            let score =
                fuzzy_score_with_penalties(&old_st.segment.source_plain, &new_seg.source_plain);
            if score >= 4500 && best.is_none_or(|(_, b)| score > b) {
                best = Some((oi, score));
            }
        }
        if let Some((oi, score)) = best {
            let tier = if score >= 7000 {
                AlignmentTier::FuzzyRepairCandidate
            } else {
                AlignmentTier::FewShotRatHint
            };
            matched_old_for_new.insert(ni, (oi, tier, score));
            used_old.insert(oi);
        }
    }

    // Tier 4: Dependency invalidation sweep
    let mut plans = Vec::with_capacity(new_segments.len());
    let mut locked_reused = 0usize;
    let mut reopened_count = 0usize;

    for (ni, new_seg) in new_segments.iter().enumerate() {
        let mut reasons = Vec::new();

        // Check layout box overflow on v2 (reopens ONLY segments belonging to the overflowing shape!)
        let shape_key = format!(
            "{}:{}",
            new_seg.locator.part_path,
            new_seg.locator.shape_id.as_deref().unwrap_or("")
        );
        if overflow_locators.contains(&new_seg.locator.display)
            || overflow_locators.contains(&shape_key)
        {
            reasons.push(ReopenReason::LayoutOverflowDetected {
                locator: new_seg.locator.display.clone(),
            });
        }

        // Check glossary delta invalidation on this segment's source/target
        if let Some(gloss) = new_glossary {
            let matched = gloss.match_source(&new_seg.source_plain, src_locale, tgt_locale);
            for m in matched {
                if changed_concepts.contains(&m.concept_id) {
                    reasons.push(ReopenReason::GlossaryTermChanged {
                        concept_id: m.concept_id,
                    });
                }
            }
        }

        match matched_old_for_new.get(&ni) {
            Some(&(oi, tier, score_bp)) => {
                let (old_st, old_rev_opt) = &old_segments[oi];
                let old_rev = old_rev_opt.as_ref();
                let was_approved = old_rev.is_some_and(|r| {
                    matches!(
                        r.provenance,
                        SegmentProvenance::HumanApproved | SegmentProvenance::LockedIce
                    )
                });

                if !was_approved {
                    reasons.push(ReopenReason::NotPreviouslyApproved);
                }
                if let Some(rev) = old_rev {
                    if rev.style_profile_hash != active_style_hash {
                        reasons.push(ReopenReason::StyleProfileChanged);
                    }
                    // Also check if target now uses a newly added forbidden term!
                    if let Some(gloss) = new_glossary {
                        for cid in &changed_concepts {
                            if matches!(
                                gloss.verify_target_concept(cid, &rev.target_plain, tgt_locale),
                                ut_core::TermMatchOutcome::ForbiddenTermHit(_)
                            ) {
                                reasons.push(ReopenReason::ForbiddenTermAdded {
                                    concept_id: cid.clone(),
                                });
                            }
                        }
                    }
                }

                match tier {
                    AlignmentTier::LockedIceMovedOrExact => {}
                    AlignmentTier::ExactContextChanged => {
                        reasons.push(ReopenReason::ContextRoleChanged);
                    }
                    AlignmentTier::AnchoredEdit
                    | AlignmentTier::FuzzyRepairCandidate
                    | AlignmentTier::FewShotRatHint
                    | AlignmentTier::Fresh => {
                        reasons.push(ReopenReason::SourceTextChanged);
                    }
                }

                let reopened = !reasons.is_empty();
                if reopened {
                    reopened_count += 1;
                } else {
                    locked_reused += 1;
                }
                plans.push(AlignedSegmentPlan {
                    new_seg_id: new_seg.id.clone(),
                    tier,
                    match_score_bp: score_bp,
                    matched_old_seg_id: Some(old_st.seg_id.clone()),
                    carried_target: old_rev.map(|r| r.target_ir.clone()),
                    reopened,
                    reopen_reasons: reasons,
                });
            }
            None => {
                reasons.push(ReopenReason::SourceTextChanged);
                reopened_count += 1;
                plans.push(AlignedSegmentPlan {
                    new_seg_id: new_seg.id.clone(),
                    tier: AlignmentTier::Fresh,
                    match_score_bp: 0,
                    matched_old_seg_id: None,
                    carried_target: None,
                    reopened: true,
                    reopen_reasons: reasons,
                });
            }
        }
    }

    RevisionAlignmentSummary {
        total_segments: new_segments.len(),
        locked_reused,
        reopened_count,
        plans,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConceptChangeKind {
    Added,
    Removed,
    Modified,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConceptDiff {
    pub concept_id: String,
    pub change: ConceptChangeKind,
    pub old_summary: Option<String>,
    pub new_summary: Option<String>,
}

/// Structured glossary delta report powering `translator glossary diff` and `translator review impact`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlossaryDiff {
    pub added: usize,
    pub removed: usize,
    pub modified: usize,
    pub unchanged: usize,
    pub changes: Vec<ConceptDiff>,
}

/// Compute a deterministic, human-readable diff between two concept-oriented glossaries.
pub fn diff_glossaries(old: Option<&Glossary>, new: Option<&Glossary>) -> GlossaryDiff {
    let summarize = |c: &ut_core::GlossaryConcept| -> String {
        let mut parts: Vec<String> = c
            .variants
            .iter()
            .map(|v| format!("[{}:{:?}] {}", v.locale, v.status, v.text))
            .collect();
        parts.sort();
        parts.join(" | ")
    };

    let mut old_map: HashMap<&str, (&ut_core::GlossaryConcept, String)> = HashMap::new();
    if let Some(g) = old {
        for c in &g.concepts {
            old_map.insert(c.concept_id.as_str(), (c, c.revision_hash().0));
        }
    }
    let mut new_map: HashMap<&str, (&ut_core::GlossaryConcept, String)> = HashMap::new();
    if let Some(g) = new {
        for c in &g.concepts {
            new_map.insert(c.concept_id.as_str(), (c, c.revision_hash().0));
        }
    }

    let mut all_ids: Vec<&str> = old_map
        .keys()
        .chain(new_map.keys())
        .copied()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    all_ids.sort_unstable();

    let mut added = 0usize;
    let mut removed = 0usize;
    let mut modified = 0usize;
    let mut unchanged = 0usize;
    let mut changes = Vec::new();

    for cid in all_ids {
        match (old_map.get(cid), new_map.get(cid)) {
            (None, Some((nc, _))) => {
                added += 1;
                changes.push(ConceptDiff {
                    concept_id: cid.to_string(),
                    change: ConceptChangeKind::Added,
                    old_summary: None,
                    new_summary: Some(summarize(nc)),
                });
            }
            (Some((oc, _)), None) => {
                removed += 1;
                changes.push(ConceptDiff {
                    concept_id: cid.to_string(),
                    change: ConceptChangeKind::Removed,
                    old_summary: Some(summarize(oc)),
                    new_summary: None,
                });
            }
            (Some((oc, oh)), Some((nc, nh))) => {
                if oh == nh {
                    unchanged += 1;
                } else {
                    modified += 1;
                    changes.push(ConceptDiff {
                        concept_id: cid.to_string(),
                        change: ConceptChangeKind::Modified,
                        old_summary: Some(summarize(oc)),
                        new_summary: Some(summarize(nc)),
                    });
                }
            }
            (None, None) => {}
        }
    }

    GlossaryDiff {
        added,
        removed,
        modified,
        unchanged,
        changes,
    }
}

/// Optional separate-layer Polish workflow with hard `InvariantManifest` lock.
/// Never overwrites `base_rev_id` — stores `PolishedDraft` as a distinct reviewable revision.
pub fn apply_invariant_locked_polish<F>(
    store: &mut UtStore,
    seg_id: &str,
    base_rev: &StoredSegmentRevision,
    target_locale: &str,
    glossary: Option<&Glossary>,
    source_for_glossary: Option<(&str, &str)>,
    mut polish_fn: F,
) -> UtResult<(Option<String>, Vec<Warning>)>
where
    F: FnMut(&str) -> UtResult<String>,
{
    let raw_polished = polish_fn(&base_rev.target_ir.to_wire_string())?;
    let Ok(polished_ir) = base_rev.target_ir.parse_wire_output(&raw_polished) else {
        return Ok((
            None,
            vec![Warning {
                code: ut_core::WarningCode::PolishInvariantBroken,
                severity: ut_core::Severity::Blocking,
                locator: None,
                message: "Polish output corrupted inline placeholders; rejected".into(),
                detail: Some(raw_polished),
            }],
        ));
    };

    let qa = ut_core::verify_polish_invariants(
        &base_rev.target_ir,
        &polished_ir,
        target_locale,
        glossary,
        source_for_glossary,
        None,
    );
    if qa.has_blocking() {
        return Ok((None, qa.warnings));
    }

    let polish_rev_id = format!("pol:{}", ut_core::JobId::new());
    store.save_segment_revision(
        &polish_rev_id,
        seg_id,
        &polished_ir,
        SegmentProvenance::PolishedDraft,
        Some(&base_rev.seg_rev_id),
        &base_rev.style_profile_hash,
        &[],
        &[],
    )?;
    Ok((Some(polish_rev_id), qa.warnings))
}

/// Pure-Rust Patience LCS anchor finder on unique segment hashes.
fn patience_lcs_anchors(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    let mut old_counts: HashMap<&str, usize> = HashMap::new();
    let mut new_counts: HashMap<&str, usize> = HashMap::new();
    for &h in old {
        *old_counts.entry(h).or_insert(0) += 1;
    }
    for &h in new {
        *new_counts.entry(h).or_insert(0) += 1;
    }

    let mut old_unique_pos: HashMap<&str, usize> = HashMap::new();
    for (i, &h) in old.iter().enumerate() {
        if old_counts.get(h) == Some(&1) && new_counts.get(h) == Some(&1) {
            old_unique_pos.insert(h, i);
        }
    }

    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (ni, &h) in new.iter().enumerate() {
        if let Some(&oi) = old_unique_pos.get(h) {
            pairs.push((oi, ni));
        }
    }
    if pairs.is_empty() {
        return Vec::new();
    }

    // Longest Increasing Subsequence over `oi` (patience piles)
    let mut tails: Vec<usize> = Vec::new();
    let mut prev_idx: Vec<Option<usize>> = vec![None; pairs.len()];

    for i in 0..pairs.len() {
        let oi = pairs[i].0;
        let pos = tails.partition_point(|&ti| pairs[ti].0 < oi);
        if pos > 0 {
            prev_idx[i] = Some(tails[pos - 1]);
        }
        if pos == tails.len() {
            tails.push(i);
        } else {
            tails[pos] = i;
        }
    }

    let mut lis = Vec::new();
    let mut cur = tails.last().copied();
    while let Some(idx) = cur {
        lis.push(pairs[idx]);
        cur = prev_idx[idx];
    }
    lis.reverse();
    lis
}

fn diff_glossary_concepts(old: Option<&Glossary>, new: Option<&Glossary>) -> HashSet<String> {
    let mut changed = HashSet::new();
    let Some(new_g) = new else {
        return changed;
    };
    let old_map: HashMap<&str, String> = old
        .map(|g| {
            g.concepts
                .iter()
                .map(|c| (c.concept_id.as_str(), c.revision_hash().0))
                .collect()
        })
        .unwrap_or_default();

    for c in &new_g.concepts {
        let new_h = c.revision_hash().0;
        match old_map.get(c.concept_id.as_str()) {
            Some(old_h) if old_h == &new_h => {}
            _ => {
                changed.insert(c.concept_id.clone());
            }
        }
    }
    changed
}

/// Fuzzy score in basis points (0..=10000) combining 4-gram Jaccard + normalized char Levenshtein
/// MINUS heavy penalties for numeric or polarity divergence (prevents `"rose 5%"` matching `"fell 12%"`!).
pub fn fuzzy_score_with_penalties(a: &str, b: &str) -> u16 {
    if a == b {
        return 10000;
    }
    let a_low = a.to_lowercase();
    let b_low = b.to_lowercase();
    let jacc = char_ngram_jaccard(&a_low, &b_low, 4);
    let lev_sim = char_levenshtein_sim(&a_low, &b_low);
    let mut score = (jacc * 0.4 + lev_sim * 0.6) * 10_000.0;

    // Penalize numeric mismatch (-1000 bp = -10% per differing number token)
    let nums_a = extract_digit_tokens(&a_low);
    let nums_b = extract_digit_tokens(&b_low);
    let num_diff = nums_a.symmetric_difference(&nums_b).count();
    score -= (num_diff as f64) * 1000.0;

    // Penalize negation polarity flip (-1500 bp = -15%)
    let neg_a = has_simple_negation(&a_low);
    let neg_b = has_simple_negation(&b_low);
    if neg_a != neg_b {
        score -= 1500.0;
    }

    score.clamp(0.0, 9999.0) as u16
}

fn extract_digit_tokens(s: &str) -> BTreeSet<String> {
    s.split(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
        .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
        .map(ToString::to_string)
        .collect()
}

fn has_simple_negation(s: &str) -> bool {
    s.unicode_words().any(|w| {
        matches!(
            w,
            "not" | "no" | "never" | "nicht" | "kein" | "keine" | "pas"
        )
    })
}

fn char_ngram_jaccard(a: &str, b: &str, n: usize) -> f64 {
    let sa: HashSet<String> = a
        .chars()
        .collect::<Vec<_>>()
        .windows(n)
        .map(|w| w.iter().collect())
        .collect();
    let sb: HashSet<String> = b
        .chars()
        .collect::<Vec<_>>()
        .windows(n)
        .map(|w| w.iter().collect())
        .collect();
    if sa.is_empty() || sb.is_empty() {
        return 0.0;
    }
    let inter = sa.intersection(&sb).count() as f64;
    let union = sa.union(&sb).count() as f64;
    inter / union
}

fn char_levenshtein_sim(a: &str, b: &str) -> f64 {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let max_len = ac.len().max(bc.len());
    if max_len == 0 {
        return 1.0;
    }
    let mut prev: Vec<usize> = (0..=bc.len()).collect();
    let mut curr = vec![0usize; bc.len() + 1];
    for (i, &ca) in ac.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in bc.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    1.0 - (prev[bc.len()] as f64 / max_len as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ut_core::{ContainerRole, Locator};

    fn mk_seg(id: &str, slide: u32, shape: &str, text: &str) -> Segment {
        let ir = SegmentIr::plain(text);
        let h = ir.normalized_hash();
        Segment {
            id: id.into(),
            locator: Locator {
                part_path: format!("ppt/slides/slide{slide}.xml"),
                slide_index: Some(slide),
                shape_id: Some(shape.into()),
                native_anchor: Some(format!("{slide}:{shape}:0")),
                display: format!("slide:{slide}/shape:{shape}/p:0"),
                ..Default::default()
            },
            container_role: ContainerRole::SlideBody,
            source_plain: text.into(),
            source_norm_hash: h.clone(),
            prev_seg_hash: None,
            next_seg_hash: None,
            ice_double_hash: h,
            ir,
            layout_box: None,
        }
    }

    #[test]
    fn wave5_revised_deck_proof_moves_passage_changes_one_term_and_overflows_one_box() {
        let style = StyleProfile::default_for("de");
        let style_hash = style.hash().0;

        let g_v1 = Glossary::from_delimited(
            "deck",
            "source,target,forbidden,dnt\nworkspace,Arbeitsbereich,,false\n",
            "en",
            "de",
        );
        // One glossary term changes: workspace -> Projektbereich (and Arbeitsbereich deprecated!)
        let g_v2 = Glossary::from_delimited(
            "deck",
            "source,target,forbidden,dnt\nworkspace,Projektbereich,Arbeitsbereich,false\n",
            "en",
            "de",
        );

        // Deck v1: 4 approved segments
        let mut v1_segs = vec![
            mk_seg(
                "s1",
                1,
                "2",
                "Approved intro passage that moves to slide 4.",
            ),
            mk_seg(
                "s2",
                1,
                "3",
                "Second sentence of the moved approved passage.",
            ),
            mk_seg("s3", 2, "4", "Open your private workspace locally."),
            mk_seg("s4", 3, "5", "Tight executive box that later overflows."),
        ];
        Segment::compute_context_hashes(&mut v1_segs);

        let v1_targets = [
            "Freigegebene Einleitung, die auf Folie 4 wandert.",
            "Zweiter Satz der verschobenen Passage.",
            "Öffnen Sie Ihren privaten Arbeitsbereich lokal.",
            "Knappe Zusammenfassungsbox.",
        ];

        let old_pairs: Vec<(StoredSegment, Option<StoredSegmentRevision>)> = v1_segs
            .into_iter()
            .zip(v1_targets.iter())
            .enumerate()
            .map(|(i, (seg, tgt))| {
                (
                    StoredSegment {
                        seg_id: format!("v1::{}", seg.id),
                        doc_rev_id: "v1".into(),
                        seq_index: i as i64,
                        segment: seg,
                    },
                    Some(StoredSegmentRevision {
                        seg_rev_id: format!("r{i}"),
                        seg_id: format!("v1::s{}", i + 1),
                        target_ir: SegmentIr::plain(*tgt),
                        target_plain: (*tgt).to_string(),
                        provenance: SegmentProvenance::HumanApproved,
                        base_rev_id: None,
                        style_profile_hash: style_hash.clone(),
                        stale_reasons: vec![],
                        is_active: true,
                        created_at: 0,
                    }),
                )
            })
            .collect();

        // Deck v2: s1+s2 moved intact from Slide 1 -> Slide 4; s3 untouched source but glossary changed; s4 box overflows!
        let mut v2_segs = vec![
            mk_seg("s3_v2", 1, "4", "Open your private workspace locally."),
            mk_seg("s4_v2", 2, "5", "Tight executive box that later overflows."),
            mk_seg(
                "s1_v2",
                4,
                "2",
                "Approved intro passage that moves to slide 4.",
            ),
            mk_seg(
                "s2_v2",
                4,
                "3",
                "Second sentence of the moved approved passage.",
            ),
        ];
        Segment::compute_context_hashes(&mut v2_segs);

        let mut overflow = HashSet::new();
        overflow.insert("slide:2/shape:5/p:0".to_string());

        let summary = align_document_revision(
            &old_pairs,
            &v2_segs,
            Some(&g_v1),
            Some(&g_v2),
            "en",
            "de",
            &style,
            &overflow,
        );

        // Exact Wave 5 proof assertions:
        // - Moved approved passage (s1_v2, s2_v2): 0 segments reopened!
        // - Glossary term changed (s3_v2): reopened with GlossaryTermChanged!
        // - Overflowing box (s4_v2): reopened with LayoutOverflowDetected!
        assert_eq!(
            summary.locked_reused, 2,
            "moved passage must stay locked: {summary:?}"
        );
        assert_eq!(
            summary.reopened_count, 2,
            "only term-affected and overflow box may reopen: {summary:?}"
        );

        let p_term = summary
            .plans
            .iter()
            .find(|p| p.new_seg_id == "s3_v2")
            .expect("s3");
        assert!(p_term.reopened);
        assert!(
            p_term
                .reopen_reasons
                .iter()
                .any(|r| matches!(r, ReopenReason::GlossaryTermChanged { .. }))
        );

        let p_box = summary
            .plans
            .iter()
            .find(|p| p.new_seg_id == "s4_v2")
            .expect("s4");
        assert!(p_box.reopened);
        assert!(
            p_box
                .reopen_reasons
                .iter()
                .any(|r| matches!(r, ReopenReason::LayoutOverflowDetected { .. }))
        );

        let p_moved1 = summary
            .plans
            .iter()
            .find(|p| p.new_seg_id == "s1_v2")
            .expect("s1");
        let p_moved2 = summary
            .plans
            .iter()
            .find(|p| p.new_seg_id == "s2_v2")
            .expect("s2");
        assert!(!p_moved1.reopened);
        assert!(!p_moved2.reopened);
    }
}
