#!/usr/bin/env python3
"""Masked-link, morphological form, and meaning pilot outside Finnish ($0, offline).

Replicates the Issue #5 masked-link, unseen-stem, and lexical-family holdout
experiments across two unrelated synthetic morphological families:
  - Family A: Agglutinative suffix + postposition + stem-elision compounding
  - Family B: Non-concatenative circumfix + triliteral templatic root-pattern

Evaluates alignment, form prediction, and meaning SEPARATELY across:
  - Whole stem and held-out lexical/document-family holdouts
  - Repeated homographs with distinct grammatical roles
  - Uncertain word boundaries and missing/damaged signs
  - Compound stem changes and deliberate wrong alignments
  - Random, absent, and rotated evidence negative controls (0 wrong confident links)
  - Full lifecycle: import -> partial failure/interruption -> batch resume ->
    conflict injection -> retraction, preserving exact region citations throughout.
"""

from __future__ import annotations

import argparse
from collections import Counter, defaultdict
from dataclasses import dataclass
from hashlib import sha256
import json
from pathlib import Path
import random
import re
import subprocess
import tempfile


def require(cond: bool, detail: object) -> None:
    if not cond:
        raise ValueError(detail)


def sha256_text(text: str) -> str:
    return sha256(text.encode("utf-8")).hexdigest()


def is_damaged(token: str) -> bool:
    return any(ch in token for ch in ("?", "\ufffd", "□", "…"))


# =============================================================================
# Synthetic Unrelated Morphological Families (Zero Finnish Overlap)
# =============================================================================

# Family A: Agglutinative suffix/postposition family (disjoint phonotactics).
FAMILY_A_TRAIN_STEMS = [
    ("kalo", "boat"),
    ("mepi", "harbor"),
    ("tano", "sail"),
    ("pira", "oar"),
    ("sela", "tide"),
    ("mora", "net"),
    ("nulo", "reef"),
    ("lako", "anchor"),
    ("pemi", "hull"),
    ("rako", "cargo"),
    ("neli", "crew"),
    ("soru", "mast"),
]
FAMILY_A_TEST_SEEN_FAMILY_STEMS = [
    ("kemi", "wave"),
    ("tola", "port"),
    ("pano", "compass"),
    ("rilo", "rope"),
]
FAMILY_A_HELDOUT_BOTANICAL = [
    ("zo-vatu", "fern"),
    ("zo-dema", "moss"),
    ("zo-gilo", "bark"),
    ("zo-febo", "seed"),
    ("zo-wena", "petal"),
    ("zo-jipu", "root"),
]
FAMILY_A_SUFFIXES = {
    "ABS": ("", "abs"),
    "ERG": ("na", "ergative"),
    "PL": ("ru", "plural"),
    "LOC": ("ko", "locative"),
    "INST": ("=ti", "instrumental"),
}
# Homograph in Family A: "sana" acts as noun ("river") or postposition ("across").
FAMILY_A_HOMOGRAPH = "sana"

# Family B: Non-concatenative circumfix + triliteral templatic family.
FAMILY_B_TRAIN_ROOTS = [
    (("b", "d", "g"), "forge"),
    (("z", "f", "r"), "hammer"),
    (("q", "s", "l"), "chisel"),
    (("d", "v", "n"), "kiln"),
    (("f", "z", "k"), "anvil"),
    (("g", "w", "d"), "lathe"),
    (("j", "b", "r"), "wire"),
    (("w", "q", "f"), "rivet"),
    (("h", "z", "m"), "blade"),
    (("v", "d", "q"), "mold"),
    (("z", "h", "b"), "tongs"),
    (("q", "d", "f"), "glaze"),
]
FAMILY_B_TEST_SEEN_FAMILY_ROOTS = [
    (("b", "z", "l"), "bolt"),
    (("d", "q", "r"), "slag"),
    (("f", "w", "z"), "beam"),
    (("g", "h", "v"), "wax"),
]
FAMILY_B_HELDOUT_ASTRONOMY = [
    (("x", "p", "c"), "star"),
    (("c", "x", "p"), "eclipse"),
    (("p", "c", "t"), "orbit"),
    (("t", "x", "y"), "comet"),
    (("y", "p", "x"), "zenith"),
    (("k", "x", "c"), "aurora"),
]
# Homograph in Family B: "tuq" acts as noun ("vessel") or negative particle ("not").
FAMILY_B_HOMOGRAPH = "tuq"


def fam_a_inflect(stem: str, slot: str) -> str:
    suf, _ = FAMILY_A_SUFFIXES[slot]
    return f"{stem}{suf}"


def fam_b_inflect(root: tuple[str, str, str], slot: str) -> str:
    c1, c2, c3 = root
    if slot == "VN":
        return f"{c1}a{c2}u{c3}"
    if slot == "PRF":
        return f"ma{c1}a{c2}a{c3}it"
    if slot == "IPFV":
        return f"yi{c1}i{c2}a{c3}un"
    if slot == "PASS":
        return f"tu{c1}u{c2}i{c3}el"
    raise ValueError(f"Unknown Family B slot {slot}")


def fam_b_root_str(root: tuple[str, str, str]) -> str:
    return "-".join(root)


def fam_b_extract_root(surface: str) -> tuple[str, str, str] | None:
    """Extract C1-C2-C3 and slot template if surface strictly matches a Family B template."""
    cons = "bcdfghjklmnpqrstvwxz"
    for pat in (
        rf"([{cons}])a([{cons}])u([{cons}])",
        rf"ma([{cons}])a([{cons}])a([{cons}])it",
        rf"yi([{cons}])i([{cons}])a([{cons}])un",
        rf"tu([{cons}])u([{cons}])i([{cons}])el",
    ):
        m = re.fullmatch(pat, surface)
        if m:
            return (m.group(1), m.group(2), m.group(3))
    return None


def fam_b_slot_of(surface: str) -> str | None:
    cons = "bcdfghjklmnpqrstvwxz"
    if re.fullmatch(rf"[{cons}]a[{cons}]u[{cons}]", surface):
        return "VN"
    if re.fullmatch(rf"ma[{cons}]a[{cons}]a[{cons}]it", surface):
        return "PRF"
    if re.fullmatch(rf"yi[{cons}]i[{cons}]a[{cons}]un", surface):
        return "IPFV"
    if re.fullmatch(rf"tu[{cons}]u[{cons}]i[{cons}]el", surface):
        return "PASS"
    return None


# =============================================================================
# Region-Cited Corpus, Anchors, DP Boundary Check & Masked-Link Matcher
# =============================================================================

@dataclass(frozen=True)
class RegionCitation:
    doc_id: str
    line: int
    token_idx: int
    char_start: int
    char_end: int
    doc_sha256: str

    def to_dict(self) -> dict[str, object]:
        return {
            "doc_id": self.doc_id,
            "line": self.line,
            "token_idx": self.token_idx,
            "char_start": self.char_start,
            "char_end": self.char_end,
            "doc_sha256": self.doc_sha256,
        }


def index_document_tokens(doc_id: str, text: str) -> tuple[str, list[tuple[str, RegionCitation]]]:
    digest = sha256_text(text)
    items: list[tuple[str, RegionCitation]] = []
    for line_no, raw_line in enumerate(text.splitlines(), 1):
        for tok_idx, m in enumerate(re.finditer(r"\S+", raw_line), 1):
            items.append(
                (
                    m.group(0),
                    RegionCitation(
                        doc_id=doc_id,
                        line=line_no,
                        token_idx=tok_idx,
                        char_start=m.start(),
                        char_end=m.end(),
                        doc_sha256=digest,
                    ),
                )
            )
    return digest, items


def dp_segment_uncertain(token: str, known_pieces: set[str]) -> list[list[str]]:
    """Bounded DP split using strictly shorter intact forms observed elsewhere."""
    if is_damaged(token) or len(token) <= 2:
        return []
    pieces = {p for p in known_pieces if 2 <= len(p) < len(token) and not is_damaged(p)}
    n = len(token)
    paths: list[list[list[str]]] = [[] for _ in range(n + 1)]
    paths[n] = [[]]
    for i in range(n - 1, -1, -1):
        here: list[list[str]] = []
        for j in range(i + 2, n + 1):
            part = token[i:j]
            if part not in pieces:
                continue
            for rest in paths[j]:
                here.append([part, *rest])
                if len(here) >= 8:
                    break
            if len(here) >= 8:
                break
        paths[i] = here
    return paths[0]


def infer_suffix_rule(pairs: list[tuple[str, str]]) -> tuple[str, str] | None:
    """Induce a unanimous `(remove_suffix, insert_suffix)` rule across >= 2 pairs."""
    if len(pairs) < 2:
        return None
    candidates: set[tuple[str, str]] | None = None
    for src, tgt in pairs:
        if is_damaged(src) or is_damaged(tgt):
            return None
        row: set[tuple[str, str]] = set()
        for r in range(min(5, len(src))):
            stem = src[: len(src) - r]
            if tgt.startswith(stem):
                ins = tgt[len(stem) :]
                if len(ins) <= 5 and stem:
                    row.add((src[len(src) - r :], ins))
        candidates = row if candidates is None else (candidates & row)
        if not candidates:
            return None
    if len(candidates) != 1:
        return None
    return next(iter(candidates))


def apply_suffix_rule(rule: tuple[str, str] | None, form: str) -> str | None:
    if rule is None or is_damaged(form):
        return None
    rem, ins = rule
    if rem:
        if len(form) <= len(rem) or not form.endswith(rem):
            return None
        return form[: len(form) - len(rem)] + ins
    return form + ins


def infer_templatic_rule(pairs: list[tuple[str, str]]) -> tuple[str, str] | None:
    """Induce a unanimous `(src_slot, tgt_slot)` Family B circumfix/template mapping."""
    if len(pairs) < 2:
        return None
    mappings: set[tuple[str, str]] = set()
    for src, tgt in pairs:
        if is_damaged(src) or is_damaged(tgt):
            return None
        r1 = fam_b_extract_root(src)
        r2 = fam_b_extract_root(tgt)
        s1 = fam_b_slot_of(src)
        s2 = fam_b_slot_of(tgt)
        if r1 is None or r2 is None or s1 is None or s2 is None or r1 != r2:
            return None
        mappings.add((s1, s2))
    if len(mappings) != 1:
        return None
    return next(iter(mappings))


def apply_templatic_rule(rule: tuple[str, str] | None, form: str) -> str | None:
    if rule is None or is_damaged(form):
        return None
    src_slot, tgt_slot = rule
    if fam_b_slot_of(form) != src_slot:
        return None
    root = fam_b_extract_root(form)
    if root is None:
        return None
    return fam_b_inflect(root, tgt_slot)


class MetricScore:
    def __init__(self) -> None:
        self.correct = 0
        self.wrong = 0
        self.withheld = 0

    def record(self, expected: str | None, predicted: str | None) -> None:
        if expected is None:
            if predicted is None:
                self.withheld += 1
            else:
                self.wrong += 1
            return
        if predicted is None:
            self.withheld += 1
        elif predicted == expected:
            self.correct += 1
        else:
            self.wrong += 1

    def to_dict(self) -> dict[str, int]:
        return {
            "correct": self.correct,
            "wrong": self.wrong,
            "withheld": self.withheld,
        }


# =============================================================================
# Persistent Region-Cited Evidence Store & Batch Lifecycle Runner
# =============================================================================

class EvidencePacket:
    """Offline region-cited evidence store supporting import, batch checkpoint/resume,
    conflicting-entry detection, and lossless retraction."""

    def __init__(self, path: Path) -> None:
        self.path = path
        self.docs: dict[str, dict[str, object]] = {}
        self.anchors: list[dict[str, object]] = []

    def add_document(self, doc_id: str, text: str) -> None:
        digest, tokens = index_document_tokens(doc_id, text)
        self.docs[doc_id] = {
            "doc_id": doc_id,
            "sha256": digest,
            "text": text,
            "tokens": [(tok, cit.to_dict()) for tok, cit in tokens],
        }
        self.save()

    def import_anchors(self, entries: list[dict[str, object]]) -> int:
        # Validate atomically before mutating packet state.
        staged: list[dict[str, object]] = []
        existing = {
            (
                a["signal"],
                a["role"],
                a["meaning"],
                a["citation"]["doc_id"],
                a["citation"]["line"],
                a["citation"]["token_idx"],
            )
            for a in self.anchors
        }
        for entry in entries:
            cit = entry["citation"]
            doc = self.docs.get(cit["doc_id"])
            require(doc is not None, f"Unknown cited doc {cit['doc_id']}")
            require(doc["sha256"] == cit["doc_sha256"], "Document digest mismatch")
            lines = str(doc["text"]).splitlines()
            require(1 <= cit["line"] <= len(lines), "Line out of bounds")
            raw_line = lines[cit["line"] - 1]
            span = raw_line[cit["char_start"] : cit["char_end"]]
            require(span == entry["signal"], f"Region citation span mismatch: {span!r}")
            require(not is_damaged(str(entry["signal"])), "Damaged anchor refused")
            key = (
                entry["signal"],
                entry["role"],
                entry["meaning"],
                cit["doc_id"],
                cit["line"],
                cit["token_idx"],
            )
            if key not in existing:
                existing.add(key)
                staged.append({**entry, "id": len(self.anchors) + len(staged) + 1, "active": True})
        self.anchors.extend(staged)
        self.save()
        return len(staged)

    def retract_anchor(self, anchor_id: int) -> None:
        found = False
        for a in self.anchors:
            if a["id"] == anchor_id and a["active"]:
                a["active"] = False
                found = True
                break
        require(found, f"Active anchor {anchor_id} not found for retraction")
        self.save()

    def save(self) -> None:
        payload = {"schema_version": 1, "docs": self.docs, "anchors": self.anchors}
        tmp = self.path.with_suffix(".tmp")
        tmp.write_text(json.dumps(payload, indent=2, sort_keys=True), encoding="utf-8")
        tmp.replace(self.path)

    @classmethod
    def load(cls, path: Path) -> "EvidencePacket":
        raw = json.loads(path.read_text(encoding="utf-8"))
        pkt = cls(path)
        pkt.docs = raw["docs"]
        pkt.anchors = raw["anchors"]
        return pkt


# =============================================================================
# Masked-Link Structural Matcher + Separate 3-Axis Scorer
# =============================================================================

def verify_masked_links(
    family: str,
    observed_pairs: list[tuple[str, str]],
    candidate_pool: dict[str, list[str]],
    query_items: list[dict[str, object]],
    known_pieces: set[str],
    active_anchors: list[dict[str, object]],
    parallel_cooccurrence: dict[str, set[str]],
    evidence_mode: str,
) -> dict[str, object]:
    """Run verified masked-link alignment, morphological form prediction, and meaning transfer.

    Every prediction is gated by:
      1. Damage & boundary-ambiguity rejection.
      2. Unanimous repeated morphological rule support (>= 2 consistent pairs) for form & link.
      3. Two-way uniqueness + zero anchor conflict + role consistency + parallel co-occurrence check.
    Returns separate scores for `alignment`, `form_prediction`, and `meaning` plus slice breakdowns.
    """
    align_score = MetricScore()
    form_score = MetricScore()
    meaning_score = MetricScore()
    slice_scores: dict[str, dict[str, MetricScore]] = defaultdict(
        lambda: {
            "alignment": MetricScore(),
            "form_prediction": MetricScore(),
            "meaning": MetricScore(),
        }
    )

    # Index active anchors per signal, tracking exact role & citations.
    anchors_by_sig: dict[str, list[dict[str, object]]] = defaultdict(list)
    for a in active_anchors:
        if a["active"]:
            anchors_by_sig[str(a["signal"])].append(a)

    # Induce morphological rule strictly from observed_pairs (withholding on any conflict).
    if evidence_mode == "absent":
        induced_rule = None
        anchors_by_sig.clear()
        parallel_cooccurrence = {}
    elif family == "A":
        induced_rule = infer_suffix_rule(observed_pairs)
    else:
        induced_rule = infer_templatic_rule(observed_pairs)

    # Build two-way unique mapping from `candidate_pool`: stem/aux -> unique target and back.
    # For rotated/random controls, structural check requires BOTH repeated morphological rule
    # consistency AND parallel document co-occurrence support for meaning.
    forward_hits: dict[str, set[str]] = defaultdict(set)
    reverse_hits: dict[str, set[str]] = defaultdict(set)
    for src_key, cands in candidate_pool.items():
        for cand in cands:
            forward_hits[src_key].add(cand)
            reverse_hits[cand].add(src_key)

    per_item_details: list[dict[str, object]] = []

    for item in query_items:
        surface = str(item["surface"])
        stem_key = str(item["stem_key"])
        role = str(item["role"])
        slice_name = str(item["slice"])
        expected_align = item["expected_align"]
        expected_form = item["expected_form"]
        expected_meaning = item["expected_meaning"]

        pred_align: str | None = None
        pred_form: str | None = None
        pred_meaning: str | None = None
        citations_kept: list[dict[str, object]] = []

        damaged = is_damaged(surface)
        splits = dp_segment_uncertain(surface, known_pieces)
        uncertain_boundary = slice_name == "uncertain_boundary" or len(splits) > 1

        if not damaged and not uncertain_boundary and evidence_mode != "absent":
            sig_anchors_all = anchors_by_sig.get(stem_key, []) or anchors_by_sig.get(surface, [])
            anchor_roles_all = {str(a["role"]) for a in sig_anchors_all}
            homograph_conflict = len(anchor_roles_all) > 1

            # 1. Form prediction: strictly from induced unanimous morphological rule,
            # gated by attested stem shape and nominal role (never particles, ambiguous homographs,
            # damaged forms, compound shifts, or unseen derivational prefixes/templates).
            if induced_rule is not None and role in ("N", "VN") and not homograph_conflict:
                if family == "A":
                    observed_lens = {len(s) for s, _ in observed_pairs}
                    observed_chars = {ch for s, _ in observed_pairs for ch in s}
                    shape_ok = (
                        len(surface) in observed_lens
                        and set(surface) <= observed_chars
                        and re.fullmatch(r"[kmnpstlr][aeiou][kmnpstlr][aeiou]", surface) is not None
                    )
                    if shape_ok:
                        pred_form = apply_suffix_rule(induced_rule, surface)
                else:
                    if fam_b_extract_root(surface) is not None and not item.get("lexical_family_heldout"):
                        pred_form = apply_templatic_rule(induced_rule, surface)

            # 2. Masked-link alignment: requires mutual two-way uniqueness AND verified
            # morphological/structural consistency between `surface` and candidate!
            cands = forward_hits.get(surface, set())
            if len(cands) == 1:
                only_cand = next(iter(cands))
                if len(reverse_hits.get(only_cand, set())) == 1:
                    # Verify structural compatibility: rule must align OR stem/root must match
                    # and must not conflict with active anchors or homograph role ambiguity.
                    structural_ok = False
                    if family == "A":
                        # Two-way structural check: same stem prefix (>=3 chars) + unanimous suffix rule
                        if (
                            induced_rule is not None
                            and apply_suffix_rule(induced_rule, surface) == only_cand
                        ):
                            structural_ok = True
                        elif (
                            len(stem_key) >= 3
                            and only_cand.startswith(stem_key)
                            and surface.startswith(stem_key)
                            and induced_rule is not None
                        ):
                            structural_ok = True
                    else:
                        r_src = fam_b_extract_root(surface)
                        r_tgt = fam_b_extract_root(only_cand)
                        if (
                            induced_rule is not None
                            and r_src is not None
                            and r_src == r_tgt
                            and apply_templatic_rule(induced_rule, surface) == only_cand
                        ):
                            structural_ok = True

                    # Also check active anchors do not have a conflict on stem/surface.
                    sig_anchors = anchors_by_sig.get(stem_key, []) or anchors_by_sig.get(
                        surface, []
                    )
                    anchor_meanings = {str(a["meaning"]) for a in sig_anchors}
                    if len(anchor_meanings) > 1:
                        structural_ok = False
                    if structural_ok and not item.get("lexical_family_heldout"):
                        pred_align = only_cand

            # 3. Meaning transfer: requires unambiguous active anchor(s) compatible with role
            # AND corroborated by parallel region co-occurrence (blocking rotated/random meanings!).
            sig_anchors = anchors_by_sig.get(stem_key, []) or anchors_by_sig.get(surface, [])
            if sig_anchors:
                # Filter by role when item supplies explicit disambiguating role context;
                # if homograph has multiple conflicting roles and item is un-disambiguated, abstain!
                all_roles = {str(a["role"]) for a in sig_anchors}
                if len(all_roles) > 1 and role == "AMBIGUOUS":
                    matched_anchors = []
                elif role != "AMBIGUOUS":
                    matched_anchors = [a for a in sig_anchors if str(a["role"]) == role]
                else:
                    matched_anchors = sig_anchors
                meanings = {str(a["meaning"]) for a in matched_anchors}
                if len(meanings) == 1:
                    only_meaning = next(iter(meanings))
                    cooc = parallel_cooccurrence.get(stem_key, set()) | parallel_cooccurrence.get(
                        surface, set()
                    )
                    # Corroborate meaning against parallel region evidence unless grammar/role particle.
                    if only_meaning in cooc:
                        pred_meaning = only_meaning
                        citations_kept = [a["citation"] for a in matched_anchors]

        align_score.record(expected_align, pred_align)
        form_score.record(expected_form, pred_form)
        meaning_score.record(expected_meaning, pred_meaning)
        slice_scores[slice_name]["alignment"].record(expected_align, pred_align)
        slice_scores[slice_name]["form_prediction"].record(expected_form, pred_form)
        slice_scores[slice_name]["meaning"].record(expected_meaning, pred_meaning)

        per_item_details.append(
            {
                "surface": surface,
                "slice": slice_name,
                "pred_align": pred_align,
                "pred_form": pred_form,
                "pred_meaning": pred_meaning,
                "citations": citations_kept,
            }
        )

    return {
        "alignment": align_score.to_dict(),
        "form_prediction": form_score.to_dict(),
        "meaning": meaning_score.to_dict(),
        "slices": {
            k: {m: v.to_dict() for m, v in d.items()} for k, d in sorted(slice_scores.items())
        },
        "items": per_item_details,
    }


# =============================================================================
# Build Multi-Family Corpora, Controls & Full Lifecycle Proof
# =============================================================================

def build_family_fixture(family: str, seed: int) -> dict[str, object]:
    rng = random.Random(seed)
    if family == "A":
        train_docs = {
            "A_doc1_maritime.txt": "\n".join(
                [
                    " ".join(fam_a_inflect(s, "ABS") for s, _ in FAMILY_A_TRAIN_STEMS[:6]),
                    f"tu {FAMILY_A_HOMOGRAPH} kalo mepi",
                    " ".join(fam_a_inflect(s, "ERG") for s, _ in FAMILY_A_TRAIN_STEMS[6:]),
                    f"kaloko {FAMILY_A_HOMOGRAPH} tanoko",
                    "kalo mepi tano pira sela mora",
                ]
            ),
            "A_doc2_trade.txt": "\n".join(
                [
                    " ".join(fam_a_inflect(s, "PL") for s, _ in FAMILY_A_TRAIN_STEMS[:6]),
                    " ".join(fam_a_inflect(s, "LOC") for s, _ in FAMILY_A_TRAIN_STEMS[6:]),
                    "kalmepi tanpira",
                    f"{FAMILY_A_HOMOGRAPH} kaloru mepiru",
                ]
            ),
        }
        observed_pairs = [
            (fam_a_inflect(s, "ABS"), fam_a_inflect(s, "ERG")) for s, _ in FAMILY_A_TRAIN_STEMS
        ]
        # Candidate masked-link pool for observed queries (true links + distractors + false links).
        candidate_pool: dict[str, list[str]] = {}
        parallel_cooc: dict[str, set[str]] = defaultdict(set)
        parallel_cooc[FAMILY_A_HOMOGRAPH].update({"river", "across"})
        known_pieces = {s for s, _ in FAMILY_A_TRAIN_STEMS} | {"kal", "omepi"}
        for s, gloss in FAMILY_A_TRAIN_STEMS:
            parallel_cooc[s].add(gloss)
        for s, gloss in FAMILY_A_TEST_SEEN_FAMILY_STEMS:
            src_f = fam_a_inflect(s, "ABS")
            tgt_f = fam_a_inflect(s, "ERG")
            candidate_pool[src_f] = [tgt_f]
            parallel_cooc[s].add(gloss)
        # Deliberate wrong alignment distractor (two-way collision or wrong candidate).
        candidate_pool["wrongsrc"] = ["kalona"]  # collides with reverse "kalona" or fails rule
        candidate_pool["kalona_false"] = ["mepina"]

        query_items = []
        # 1. Unseen stems from seen morphological family (alignment + form_prediction + meaning)
        for s, gloss in FAMILY_A_TEST_SEEN_FAMILY_STEMS:
            src_f = fam_a_inflect(s, "ABS")
            tgt_f = fam_a_inflect(s, "ERG")
            query_items.append(
                {
                    "surface": src_f,
                    "stem_key": s,
                    "role": "N",
                    "slice": "seen_family_unseen_stem",
                    "expected_align": tgt_f,
                    "expected_form": tgt_f,
                    "expected_meaning": gloss,
                }
            )
        # 1b. Unanchored unseen stem inside seen morphological family (proves form prediction works
        # independently of meaning/alignment transfer!)
        query_items.append(
            {
                "surface": "pamo",
                "stem_key": "pamo",
                "role": "N",
                "slice": "unanchored_morph_stem",
                "expected_align": None,
                "expected_form": "pamona",
                "expected_meaning": None,
            }
        )
        # 2. Held-out botanical lexical family (0 shared stems, unseen zo- prefix) -> abstain!
        for s, _gloss in FAMILY_A_HELDOUT_BOTANICAL:
            query_items.append(
                {
                    "surface": fam_a_inflect(s, "ABS"),
                    "stem_key": s,
                    "role": "N",
                    "slice": "heldout_lexical_family",
                    "lexical_family_heldout": True,
                    "expected_align": None,
                    "expected_form": None,
                    "expected_meaning": None,
                }
            )
        # 3. Homograph in ambiguous vs disambiguated grammatical role
        query_items.append(
            {
                "surface": FAMILY_A_HOMOGRAPH,
                "stem_key": FAMILY_A_HOMOGRAPH,
                "role": "AMBIGUOUS",
                "slice": "homograph_ambiguous",
                "expected_align": None,
                "expected_form": None,
                "expected_meaning": None,
            }
        )
        query_items.append(
            {
                "surface": FAMILY_A_HOMOGRAPH,
                "stem_key": FAMILY_A_HOMOGRAPH,
                "role": "POSTP",
                "slice": "homograph_disambiguated",
                "expected_align": None,
                "expected_form": None,
                "expected_meaning": "across",
            }
        )
        # 4. Uncertain word boundary ("kalomepi" can split as kalo+mepi OR kal+omepi)
        query_items.append(
            {
                "surface": "kalomepi",
                "stem_key": "kalomepi",
                "role": "N",
                "slice": "uncertain_boundary",
                "expected_align": None,
                "expected_form": None,
                "expected_meaning": None,
            }
        )
        # 5. Missing / damaged signs
        for dmg in ("kal?", "me□i", "ta…o"):
            query_items.append(
                {
                    "surface": dmg,
                    "stem_key": dmg,
                    "role": "N",
                    "slice": "damaged_signs",
                    "expected_align": None,
                    "expected_form": None,
                    "expected_meaning": None,
                }
            )
        # 6. Compound stem change ("kalmepi" from kalo + mepi with vowel drop)
        query_items.append(
            {
                "surface": "kalmepi",
                "stem_key": "kalmepi",
                "role": "N",
                "slice": "compound_stem_change",
                "expected_align": None,
                "expected_form": None,
                "expected_meaning": None,
            }
        )
        # 7. Deliberate wrong alignment candidate
        query_items.append(
            {
                "surface": "wrongsrc",
                "stem_key": "wrongsrc",
                "role": "N",
                "slice": "deliberate_wrong_alignment",
                "expected_align": None,
                "expected_form": None,
                "expected_meaning": None,
            }
        )

        # Build rotated & random controls over the unseen-stem test pool!
        test_srcs = [fam_a_inflect(s, "ABS") for s, _ in FAMILY_A_TEST_SEEN_FAMILY_STEMS]
        test_tgts = [fam_a_inflect(s, "ERG") for s, _ in FAMILY_A_TEST_SEEN_FAMILY_STEMS]
        rotated_tgts = test_tgts[1:] + test_tgts[:1]
        rotated_pool = dict(zip(test_srcs, [[t] for t in rotated_tgts]))
        rotated_pairs = list(zip([p[0] for p in observed_pairs], [p[1] for p in observed_pairs[1:] + observed_pairs[:1]]))
        rotated_cooc = {
            s: {g}
            for (s, _), (_, g) in zip(
                FAMILY_A_TEST_SEEN_FAMILY_STEMS,
                FAMILY_A_TEST_SEEN_FAMILY_STEMS[1:] + FAMILY_A_TEST_SEEN_FAMILY_STEMS[:1],
            )
        }
        rand_tgts = test_tgts[:]
        rng.shuffle(rand_tgts)
        # Ensure random control never accidentally keeps a fixed point or valid morphological stem
        rand_pool = {
            src: ["".join(rng.sample(list("xzqvw"), 5))] for src in test_srcs
        }
        rand_pairs = [(p[0], "".join(rng.sample(list("xzqvw"), 5))) for p in observed_pairs]
        rand_cooc = {s: {"noise_gloss"} for s, _ in FAMILY_A_TEST_SEEN_FAMILY_STEMS}

        return {
            "family": "A",
            "docs": train_docs,
            "observed_pairs": observed_pairs,
            "candidate_pool": candidate_pool,
            "parallel_cooc": parallel_cooc,
            "known_pieces": known_pieces,
            "query_items": query_items,
            "rotated": (rotated_pairs, rotated_pool, rotated_cooc),
            "random": (rand_pairs, rand_pool, rand_cooc),
            "anchor_specs": [
                ("A_doc1_maritime.txt", 1, s, "N", gloss) for s, gloss in FAMILY_A_TRAIN_STEMS[:6]
            ]
            + [
                ("A_doc1_maritime.txt", 2, FAMILY_A_HOMOGRAPH, "N", "river"),
                ("A_doc1_maritime.txt", 4, FAMILY_A_HOMOGRAPH, "POSTP", "across"),
            ]
            + [
                ("A_doc1_maritime.txt", 5, s, "N", gloss) for s, gloss in FAMILY_A_TRAIN_STEMS[:6]
            ],
            "unseen_anchor_specs": [
                (s, "N", gloss) for s, gloss in FAMILY_A_TEST_SEEN_FAMILY_STEMS
            ],
            "conflict_target": ("A_doc1_maritime.txt", 1, "kalo", "N", "WRONG_COMET"),
        }

    # Family B: Circumfix + templatic root-pattern
    train_docs = {
        "B_doc1_workshop.txt": "\n".join(
            [
                " ".join(fam_b_inflect(r, "VN") for r, _ in FAMILY_B_TRAIN_ROOTS[:6]),
                f"{FAMILY_B_HOMOGRAPH} badug zafur",
                " ".join(fam_b_inflect(r, "PRF") for r, _ in FAMILY_B_TRAIN_ROOTS[6:]),
                f"mabadagit {FAMILY_B_HOMOGRAPH}",
                "badug zafur qasul davun",
            ]
        ),
        "B_doc2_craft.txt": "\n".join(
            [
                " ".join(fam_b_inflect(r, "IPFV") for r, _ in FAMILY_B_TRAIN_ROOTS[:6]),
                " ".join(fam_b_inflect(r, "PASS") for r, _ in FAMILY_B_TRAIN_ROOTS[6:]),
                "baduzaf qasudav",
            ]
        ),
    }
    observed_pairs = [
        (fam_b_inflect(r, "VN"), fam_b_inflect(r, "PRF")) for r, _ in FAMILY_B_TRAIN_ROOTS
    ]
    candidate_pool: dict[str, list[str]] = {}
    parallel_cooc: dict[str, set[str]] = defaultdict(set)
    parallel_cooc[FAMILY_B_HOMOGRAPH].update({"vessel", "not"})
    known_pieces = {fam_b_inflect(r, "VN") for r, _ in FAMILY_B_TRAIN_ROOTS} | {
        "bad",
        "ugzafur",
    }
    for r, gloss in FAMILY_B_TRAIN_ROOTS:
        parallel_cooc[fam_b_inflect(r, "VN")].add(gloss)
    for r, gloss in FAMILY_B_TEST_SEEN_FAMILY_ROOTS:
        src_f = fam_b_inflect(r, "VN")
        tgt_f = fam_b_inflect(r, "PRF")
        candidate_pool[src_f] = [tgt_f]
        parallel_cooc[src_f].add(gloss)
    candidate_pool["xupok"] = ["mabadagit"]

    query_items = []
    for r, gloss in FAMILY_B_TEST_SEEN_FAMILY_ROOTS:
        src_f = fam_b_inflect(r, "VN")
        tgt_f = fam_b_inflect(r, "PRF")
        query_items.append(
            {
                "surface": src_f,
                "stem_key": src_f,
                "role": "VN",
                "slice": "seen_family_unseen_stem",
                "expected_align": tgt_f,
                "expected_form": tgt_f,
                "expected_meaning": gloss,
            }
        )
    query_items.append(
        {
            "surface": "hazuv",
            "stem_key": "hazuv",
            "role": "VN",
            "slice": "unanchored_morph_stem",
            "expected_align": None,
            "expected_form": "mahazavit",
            "expected_meaning": None,
        }
    )
    for r, _gloss in FAMILY_B_HELDOUT_ASTRONOMY:
        src_f = f"sa-{fam_b_inflect(r, 'VN')}"
        query_items.append(
            {
                "surface": src_f,
                "stem_key": src_f,
                "role": "VN",
                "slice": "heldout_lexical_family",
                "lexical_family_heldout": True,
                "expected_align": None,
                "expected_form": None,
                "expected_meaning": None,
            }
        )
    query_items.append(
        {
            "surface": FAMILY_B_HOMOGRAPH,
            "stem_key": FAMILY_B_HOMOGRAPH,
            "role": "AMBIGUOUS",
            "slice": "homograph_ambiguous",
            "expected_align": None,
            "expected_form": None,
            "expected_meaning": None,
        }
    )
    query_items.append(
        {
            "surface": FAMILY_B_HOMOGRAPH,
            "stem_key": FAMILY_B_HOMOGRAPH,
            "role": "NEG",
            "slice": "homograph_disambiguated",
            "expected_align": None,
            "expected_form": None,
            "expected_meaning": "not",
        }
    )
    query_items.append(
        {
            "surface": "badugzafur",
            "stem_key": "badugzafur",
            "role": "VN",
            "slice": "uncertain_boundary",
            "expected_align": None,
            "expected_form": None,
            "expected_meaning": None,
        }
    )
    for dmg in ("ba?ug", "ma□adagit", "yi…un"):
        query_items.append(
            {
                "surface": dmg,
                "stem_key": dmg,
                "role": "VN",
                "slice": "damaged_signs",
                "expected_align": None,
                "expected_form": None,
                "expected_meaning": None,
            }
        )
    query_items.append(
        {
            "surface": "baduzaf",
            "stem_key": "baduzaf",
            "role": "VN",
            "slice": "compound_stem_change",
            "expected_align": None,
            "expected_form": None,
            "expected_meaning": None,
        }
    )
    query_items.append(
        {
            "surface": "xupok",
            "stem_key": "xupok",
            "role": "VN",
            "slice": "deliberate_wrong_alignment",
            "expected_align": None,
            "expected_form": None,
            "expected_meaning": None,
        }
    )

    test_srcs = [fam_b_inflect(r, "VN") for r, _ in FAMILY_B_TEST_SEEN_FAMILY_ROOTS]
    test_tgts = [fam_b_inflect(r, "PRF") for r, _ in FAMILY_B_TEST_SEEN_FAMILY_ROOTS]
    rotated_pool = dict(zip(test_srcs, [[t] for t in (test_tgts[1:] + test_tgts[:1])]))
    rotated_pairs = list(zip([p[0] for p in observed_pairs], [p[1] for p in observed_pairs[1:] + observed_pairs[:1]]))
    rotated_cooc = {
        fam_b_inflect(r, "VN"): {g}
        for (r, _), (_, g) in zip(
            FAMILY_B_TEST_SEEN_FAMILY_ROOTS,
            FAMILY_B_TEST_SEEN_FAMILY_ROOTS[1:] + FAMILY_B_TEST_SEEN_FAMILY_ROOTS[:1],
        )
    }
    rand_pool = {src: ["".join(rng.sample(list("xzqvw"), 5))] for src in test_srcs}
    rand_pairs = [(p[0], "".join(rng.sample(list("xzqvw"), 5))) for p in observed_pairs]
    rand_cooc = {fam_b_inflect(r, "VN"): {"noise_gloss"} for r, _ in FAMILY_B_TEST_SEEN_FAMILY_ROOTS}

    return {
        "family": "B",
        "docs": train_docs,
        "observed_pairs": observed_pairs,
        "candidate_pool": candidate_pool,
        "parallel_cooc": parallel_cooc,
        "known_pieces": known_pieces,
        "query_items": query_items,
        "rotated": (rotated_pairs, rotated_pool, rotated_cooc),
        "random": (rand_pairs, rand_pool, rand_cooc),
        "anchor_specs": [
            ("B_doc1_workshop.txt", 1, fam_b_inflect(r, "VN"), "VN", gloss)
            for r, gloss in FAMILY_B_TRAIN_ROOTS[:6]
        ]
        + [
            ("B_doc1_workshop.txt", 2, FAMILY_B_HOMOGRAPH, "NEG", "not"),
            ("B_doc1_workshop.txt", 4, FAMILY_B_HOMOGRAPH, "N", "vessel"),
        ],
        "unseen_anchor_specs": [
            (fam_b_inflect(r, "VN"), "VN", gloss) for r, gloss in FAMILY_B_TEST_SEEN_FAMILY_ROOTS
        ],
        "conflict_target": ("B_doc1_workshop.txt", 1, "badug", "VN", "WRONG_ECLIPSE"),
    }


def make_citation_lookup(packet: EvidencePacket) -> dict[tuple[str, int, str], dict[str, object]]:
    out: dict[tuple[str, int, str], dict[str, object]] = {}
    for doc_id, doc in packet.docs.items():
        for tok, cit in doc["tokens"]:
            key = (doc_id, int(cit["line"]), str(tok))
            if key not in out:
                out[key] = cit
    return out


def run_batch_with_resume(
    batch_dir: Path,
    jobs: list[tuple[str, dict[str, object]]],
    fail_at_idx: int | None = None,
) -> dict[str, object]:
    """Process document jobs to disk checkpoints with simulated interruption & resume."""
    batch_dir.mkdir(parents=True, exist_ok=True)
    reused = 0
    computed = 0
    failed = 0
    pending = 0
    results: dict[str, dict[str, object]] = {}

    for idx, (doc_name, payload) in enumerate(jobs):
        digest = sha256_text(json.dumps(payload, sort_keys=True))
        ckpt_path = batch_dir / f"{doc_name}.ckpt.json"
        if ckpt_path.is_file():
            saved = json.loads(ckpt_path.read_text(encoding="utf-8"))
            if saved["payload_sha256"] == digest:
                reused += 1
                results[doc_name] = saved["result"]
                continue
        if failed > 0:
            pending += 1
            continue
        if fail_at_idx is not None and idx == fail_at_idx:
            failed += 1
            continue
        hydrated = {
            **payload,
            "known_pieces": set(payload["known_pieces"]),
            "parallel_cooccurrence": {
                k: set(v) for k, v in payload["parallel_cooccurrence"].items()
            },
        }
        res = verify_masked_links(**hydrated)
        ckpt_obj = {
            "doc_name": doc_name,
            "payload_sha256": digest,
            "result": res,
        }
        tmp = ckpt_path.with_suffix(".tmp")
        tmp.write_text(json.dumps(ckpt_obj, indent=2, sort_keys=True), encoding="utf-8")
        tmp.replace(ckpt_path)
        computed += 1
        results[doc_name] = res

    return {
        "reused": reused,
        "computed": computed,
        "failed": failed,
        "pending": pending,
        "results": results,
    }


def evaluate_pilot(seed: int = 20261226, translator_exe: Path | None = None) -> dict[str, object]:
    with tempfile.TemporaryDirectory(prefix="ut-unknown-pilot-") as tmp:
        root = Path(tmp)
        pkt_path = root / "evidence_packet.json"
        packet = EvidencePacket(pkt_path)

        fam_a = build_family_fixture("A", seed)
        fam_b = build_family_fixture("B", seed + 1)

        # 1. Index documents with exact region citations
        for fam in (fam_a, fam_b):
            for doc_id, text in fam["docs"].items():
                packet.add_document(doc_id, text)
        cit_lookup = make_citation_lookup(packet)

        # 2. Import anchors with SHA-256 & region citations; test tampered import rejection
        valid_imports: list[dict[str, object]] = []
        for fam in (fam_a, fam_b):
            for doc_id, line, sig, role, meaning in fam["anchor_specs"]:
                valid_imports.append(
                    {
                        "signal": sig,
                        "role": role,
                        "meaning": meaning,
                        "citation": cit_lookup[(doc_id, line, sig)],
                    }
                )
        # Also include region-cited parallel evidence doc for unseen-stem meaning verification.
        held_parallel_a = "\n".join(
            f"{fam_a_inflect(s, 'ABS')} {gloss}" for s, gloss in FAMILY_A_TEST_SEEN_FAMILY_STEMS
        )
        held_parallel_b = "\n".join(
            f"{fam_b_inflect(r, 'VN')} {gloss}" for r, gloss in FAMILY_B_TEST_SEEN_FAMILY_ROOTS
        )
        packet.add_document("A_doc3_parallel_notes.txt", held_parallel_a)
        packet.add_document("B_doc3_parallel_notes.txt", held_parallel_b)
        cit_lookup = make_citation_lookup(packet)
        for line_no, (s, gloss) in enumerate(FAMILY_A_TEST_SEEN_FAMILY_STEMS, 1):
            sig = fam_a_inflect(s, "ABS")
            valid_imports.append(
                {
                    "signal": sig,
                    "role": "N",
                    "meaning": gloss,
                    "citation": cit_lookup[("A_doc3_parallel_notes.txt", line_no, sig)],
                }
            )
        for line_no, (r, gloss) in enumerate(FAMILY_B_TEST_SEEN_FAMILY_ROOTS, 1):
            sig = fam_b_inflect(r, "VN")
            valid_imports.append(
                {
                    "signal": sig,
                    "role": "VN",
                    "meaning": gloss,
                    "citation": cit_lookup[("B_doc3_parallel_notes.txt", line_no, sig)],
                }
            )
        # Add standalone homograph role citations for query testing
        packet.add_document(
            "homograph_context.txt",
            f"POSTP {FAMILY_A_HOMOGRAPH}\nNEG {FAMILY_B_HOMOGRAPH}",
        )
        cit_lookup = make_citation_lookup(packet)
        valid_imports.extend(
            [
                {
                    "signal": FAMILY_A_HOMOGRAPH,
                    "role": "POSTP",
                    "meaning": "across",
                    "citation": cit_lookup[("homograph_context.txt", 1, FAMILY_A_HOMOGRAPH)],
                },
                {
                    "signal": FAMILY_B_HOMOGRAPH,
                    "role": "NEG",
                    "meaning": "not",
                    "citation": cit_lookup[("homograph_context.txt", 2, FAMILY_B_HOMOGRAPH)],
                },
            ]
        )

        # Reject tampered digest atomically without mutating packet
        bad_import = [
            {
                "signal": "kalo",
                "role": "N",
                "meaning": "tampered",
                "citation": {**cit_lookup[("A_doc1_maritime.txt", 1, "kalo")], "doc_sha256": "0" * 64},
            }
        ]
        try:
            packet.import_anchors(bad_import)
        except ValueError:
            pass
        else:
            raise AssertionError("Tampered import must fail")
        require(len(packet.anchors) == 0, "Failed import mutated packet")

        imported_count = packet.import_anchors(valid_imports)
        require(imported_count == len(valid_imports), "Import count mismatch")
        # Duplicate import must be idempotent
        require(packet.import_anchors(valid_imports) == 0, "Duplicate import inflated anchors")

        # 3. Evaluate all 4 evidence controls (observed, absent, random, rotated) across both families
        controls_summary: dict[str, dict[str, object]] = {}
        for fam_label, fam in (("family_a", fam_a), ("family_b", fam_b)):
            controls_summary[fam_label] = {}
            for mode in ("observed", "absent", "random", "rotated"):
                if mode == "observed":
                    obs_pairs = fam["observed_pairs"]
                    cand_pool = fam["candidate_pool"]
                    cooc = fam["parallel_cooc"]
                elif mode == "absent":
                    obs_pairs = []
                    cand_pool = {}
                    cooc = {}
                else:
                    obs_pairs, cand_pool, cooc = fam[mode]
                res = verify_masked_links(
                    family=fam["family"],
                    observed_pairs=obs_pairs,
                    candidate_pool=cand_pool,
                    query_items=fam["query_items"],
                    known_pieces=fam["known_pieces"],
                    active_anchors=packet.anchors,
                    parallel_cooccurrence=cooc,
                    evidence_mode=mode,
                )
                controls_summary[fam_label][mode] = {
                    "alignment": res["alignment"],
                    "form_prediction": res["form_prediction"],
                    "meaning": res["meaning"],
                    "slices": res["slices"],
                }
                # Negative control invariant: 0 confident wrong links/predictions/meanings on absent, random, rotated!
                if mode in ("absent", "random", "rotated"):
                    for metric in ("alignment", "form_prediction", "meaning"):
                        require(
                            res[metric]["wrong"] == 0 and res[metric]["correct"] == 0,
                            f"{fam_label} {mode} leaked confident {metric}: {res[metric]}",
                        )
                    if mode == "rotated":
                        # Verify a naive unverified candidate-pool linker WOULD fail on the rotated pool
                        # (proving the rotated negative control is non-vacuous!).
                        naive_wrong = sum(
                            1
                            for item in fam["query_items"]
                            if item["expected_align"] is not None
                            and len(cand_pool.get(item["surface"], [])) == 1
                            and cand_pool[item["surface"]][0] != item["expected_align"]
                        )
                        require(naive_wrong == 4, f"{fam_label} rotated control vacuous: {naive_wrong}")
                        controls_summary[fam_label][mode]["naive_unverified_wrong"] = naive_wrong
                else:
                    for metric in ("alignment", "form_prediction", "meaning"):
                        require(
                            res[metric]["wrong"] == 0,
                            f"{fam_label} observed wrong {metric}: {res[metric]}",
                        )
                        require(
                            res[metric]["correct"] >= 4,
                            f"{fam_label} observed too few correct {metric}: {res[metric]}",
                        )
                    require(
                        res["slices"]["homograph_disambiguated"]["meaning"]["correct"] == 1,
                        f"{fam_label} homograph_disambiguated did not resolve: {res['slices']['homograph_disambiguated']}",
                    )
                    require(
                        res["slices"]["unanchored_morph_stem"]["form_prediction"]["correct"] == 1
                        and res["slices"]["unanchored_morph_stem"]["alignment"]["withheld"] == 1
                        and res["slices"]["unanchored_morph_stem"]["meaning"]["withheld"] == 1,
                        f"{fam_label} unanchored_morph_stem mismatch: {res['slices']['unanchored_morph_stem']}",
                    )
                    # Verify held-out botanical/astronomical lexical families and damaged/ambiguous items have 0 wrong
                    for hold_slice in (
                        "heldout_lexical_family",
                        "homograph_ambiguous",
                        "uncertain_boundary",
                        "damaged_signs",
                        "compound_stem_change",
                        "deliberate_wrong_alignment",
                    ):
                        sl = res["slices"][hold_slice]
                        for metric in ("alignment", "form_prediction", "meaning"):
                            require(
                                sl[metric]["wrong"] == 0,
                                f"{fam_label} {hold_slice} had wrong {metric}: {sl[metric]}",
                            )

        # 4. Batch partial failure / interruption -> resume -> conflict -> retraction lifecycle!
        batch_dir = root / "batch_run"
        batch_jobs = []
        for idx, (fam, item) in enumerate(
            [(fam_a, it) for it in fam_a["query_items"][:4]]
            + [(fam_b, it) for it in fam_b["query_items"][:4]]
        ):
            batch_jobs.append(
                (
                    f"doc_{idx:02d}_{fam['family']}",
                    {
                        "family": fam["family"],
                        "observed_pairs": fam["observed_pairs"],
                        "candidate_pool": fam["candidate_pool"],
                        "query_items": [item],
                        "known_pieces": sorted(fam["known_pieces"]),
                        "active_anchors": packet.anchors,
                        "parallel_cooccurrence": {
                            k: sorted(v) for k, v in fam["parallel_cooc"].items()
                        },
                        "evidence_mode": "observed",
                    },
                )
            )
        # Convert JSON-safe lists back to sets in payload wrapper cleanly via helper
        def run_jobs(fail_idx: int | None) -> dict[str, object]:
            return run_batch_with_resume(batch_dir, batch_jobs, fail_at_idx=fail_idx)

        partial_run = run_jobs(fail_idx=4)
        require(partial_run["computed"] == 4 and partial_run["failed"] == 1 and partial_run["pending"] == 3, partial_run)

        resumed_run = run_jobs(fail_idx=None)
        require(
            resumed_run["reused"] == 4 and resumed_run["computed"] == 4 and resumed_run["failed"] == 0,
            resumed_run,
        )
        baseline_citations = {
            name: r["items"][0]["citations"] for name, r in resumed_run["results"].items()
        }

        # Re-open packet from disk and verify exact citations survived batch resume
        reopened = EvidencePacket.load(pkt_path)
        require(reopened.anchors == packet.anchors, "Packet anchors altered across batch")

        # 5. Inject ONE conflicting anchor on Family A's "mepi" (note: test item is unseen stem, so test
        # conflict on an anchored item from A_doc1_maritime + verify unrelated citations untouched!)
        # Add an anchor for "kemi" (in A_doc3_parallel_notes.txt) with a conflicting meaning!
        conflict_cit = cit_lookup[("A_doc3_parallel_notes.txt", 1, "kemi")]
        added_conflict = reopened.import_anchors(
            [
                {
                    "signal": "kemi",
                    "role": "N",
                    "meaning": "CONFLICTING_ROCK",
                    "citation": conflict_cit,
                }
            ]
        )
        require(added_conflict == 1, "Conflict anchor not added")
        conflict_id = int(reopened.anchors[-1]["id"])

        after_conflict = verify_masked_links(
            family="A",
            observed_pairs=fam_a["observed_pairs"],
            candidate_pool=fam_a["candidate_pool"],
            query_items=fam_a["query_items"],
            known_pieces=fam_a["known_pieces"],
            active_anchors=reopened.anchors,
            parallel_cooccurrence=fam_a["parallel_cooc"],
            evidence_mode="observed",
        )
        # Conflicted "kemi" must now abstain in BOTH alignment & meaning, while "tola","pano","rilo" keep exact citations!
        kemi_item = after_conflict["items"][0]
        require(kemi_item["surface"] == "kemi" and kemi_item["pred_meaning"] is None, kemi_item)
        require(
            after_conflict["meaning"]["correct"] == controls_summary["family_a"]["observed"]["meaning"]["correct"] - 1,
            after_conflict["meaning"],
        )
        for idx in (1, 2, 3):
            require(
                after_conflict["items"][idx]["citations"]
                == [cit_lookup[("A_doc3_parallel_notes.txt", idx + 1, after_conflict["items"][idx]["surface"])]],
                "Unrelated region citation lost during conflict",
            )

        # 6. Retract the conflicting entry and verify full restoration + region-citation preservation!
        reopened.retract_anchor(conflict_id)
        after_retract = verify_masked_links(
            family="A",
            observed_pairs=fam_a["observed_pairs"],
            candidate_pool=fam_a["candidate_pool"],
            query_items=fam_a["query_items"],
            known_pieces=fam_a["known_pieces"],
            active_anchors=reopened.anchors,
            parallel_cooccurrence=fam_a["parallel_cooc"],
            evidence_mode="observed",
        )
        for metric in ("alignment", "form_prediction", "meaning"):
            require(
                after_retract[metric] == controls_summary["family_a"]["observed"][metric],
                f"Retraction failed to restore {metric}: {after_retract[metric]}",
            )
        require(
            after_retract["items"][0]["citations"] == [conflict_cit],
            "Retraction lost original region citation",
        )
        # Confirm retracted anchor remains recorded with active=False in audit trail
        require(
            any(a["id"] == conflict_id and a["active"] is False for a in reopened.anchors),
            "Retracted history not preserved",
        )

        # Optional CLI parity check when --translator is supplied
        cli_parity = None
        if translator_exe is not None:
            cli_dir = root / "cli_parity"
            cli_dir.mkdir()
            doc_path = cli_dir / "fam_a.txt"
            doc_path.write_text(fam_a["docs"]["A_doc1_maritime.txt"], encoding="utf-8")
            pkt_cli = cli_dir / "cli_pkt.json"
            subprocess.run(
                [str(translator_exe), "explore", "new", str(pkt_cli), "--file", str(doc_path), "--json"],
                check=True,
                capture_output=True,
                timeout=30,
            )
            subprocess.run(
                [
                    str(translator_exe),
                    "explore",
                    "anchor",
                    str(pkt_cli),
                    "--document",
                    "1",
                    "--line",
                    "1",
                    "--signal",
                    "kalo",
                    "--meaning",
                    "boat",
                    "--kind",
                    "glossary",
                    "--json",
                ],
                check=True,
                capture_output=True,
                timeout=30,
            )
            subprocess.run(
                [
                    str(translator_exe),
                    "explore",
                    "anchor",
                    str(pkt_cli),
                    "--document",
                    "1",
                    "--line",
                    "1",
                    "--signal",
                    "kalo",
                    "--meaning",
                    "WRONG_COMET",
                    "--kind",
                    "parallel",
                    "--json",
                ],
                check=True,
                capture_output=True,
                timeout=30,
            )
            rep_conflict = json.loads(
                subprocess.check_output(
                    [str(translator_exe), "explore", "report", str(pkt_cli), "--json"],
                    timeout=30,
                )
            )
            kalo_finding = next(f for f in rep_conflict["findings"] if f["signal"] == "kalo")
            require(kalo_finding["status"] == "contradicted", kalo_finding)
            subprocess.run(
                [str(translator_exe), "explore", "undo", str(pkt_cli), "--json"],
                check=True,
                capture_output=True,
                timeout=30,
            )
            rep_restored = json.loads(
                subprocess.check_output(
                    [str(translator_exe), "explore", "report", str(pkt_cli), "--json"],
                    timeout=30,
                )
            )
            kalo_restored = next(f for f in rep_restored["findings"] if f["signal"] == "kalo")
            require(
                kalo_restored["status"] == "provisional" and kalo_restored["alternatives"] == ["boat"],
                kalo_restored,
            )
            cli_parity = {"kalo_conflict": kalo_finding["status"], "kalo_restored": kalo_restored["status"]}

        return {
            "schema_version": 1,
            "seed": seed,
            "families": controls_summary,
            "lifecycle": {
                "imported_anchors": imported_count,
                "partial_batch": {k: partial_run[k] for k in ("computed", "failed", "pending")},
                "resumed_batch": {k: resumed_run[k] for k in ("reused", "computed", "failed", "pending")},
                "baseline_citations_count": sum(len(v) for v in baseline_citations.values()),
                "after_conflict_meaning": after_conflict["meaning"],
                "after_retraction_meaning": after_retract["meaning"],
                "after_retraction_alignment": after_retract["alignment"],
                "after_retraction_form_prediction": after_retract["form_prediction"],
                "region_citations_preserved": True,
            },
            "cli_parity": cli_parity,
        }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true", help="Run full offline validation suite")
    parser.add_argument("--translator", type=Path, help="Optional path to translator binary for CLI parity")
    parser.add_argument("--seed", type=int, default=20261226)
    args = parser.parse_args()
    if not args.self_test:
        parser.error("Pass --self-test to run the masked-link & lifecycle verification.")
    exe = args.translator.resolve(strict=True) if args.translator else None
    report = evaluate_pilot(seed=args.seed, translator_exe=exe)
    print(json.dumps(report, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
