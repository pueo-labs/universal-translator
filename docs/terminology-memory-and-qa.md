# Terminology, Translation Memory, Incremental Revision & Deterministic QA

Reviewed 2026-12-15. Deep design for Waves 4 and 5: adapting proven CAT (Computer-Assisted Translation) concepts into a clean, minimal-dependency local Rust workflow without enterprise TMS bloat.

> **Current Implementation Status (`ut-core`, `ut-formats`, `ut-store`, `ut-review`):** All core algorithms below — concept-oriented CSV/TBX-Basic glossaries with 4-layer pure-Rust morphological matching, `glossary diff`, portable `ProjectPreset` (`*.ut-preset.json`), SQLite `CHECK`-enforced `HumanApproved` TM write-gating, TMX 1.4b import/export, XLIFF 2.2 review export/import, pure-Rust SRX 2.0 sentence segmentation (with `srx_rules_hash`), ICU MF1/MF2 + CLDR plural expansion, 4-tier Patience LCS + ICE revision alignment (`--revise-from`, `review impact`), deterministic QA, and invariant-locked Polish — are implemented in **zero-extra-dependency pure Rust** (using `unicode-segmentation` + `unicode-width`, without pulling `ICU4X`, `rust-stemmers`, or `similar`). Optional Wave 6 refinements noted below include 1:2/2:1 split-merge alignment and Tier-B LLM semantic verification.

---

## 1. Domain Model: Keep Glossary, Memory, and Style Strictly Separate

Collapsing glossaries, translation memory, and style preferences into one flat table causes silent corruption ("provenance laundering" and stale matches overriding updated terms). Universal Translator separates three distinct local assets:

| Asset | Semantics | Granularity | Authority on Conflict | Write Gate |
|---|---|---|---|---|
| **Prescriptive Glossary / Termbase** | **Normative:** what you *must* or *must not* say (`preferred`, `admitted`, `forbidden`, `DNT`) | Concept-level (sub-segment, supports synonyms, POS/domain disambiguation, inflections) | **Highest** (unless explicitly waived per segment). Changing a term invalidates matching TM reuse. | Deliberate human edit or explicit import only |
| **Descriptive Translation Memory (TM)** | **Historical:** complete segments previously approved in a specific context | Segment-level + surrounding context hashes (`prev`/`next`/container role) | **Subordinate** to active Glossary & Style (an old 100% match using a newly forbidden term is stale) | **Strictly write-gated to `HumanApproved` segments** (never raw MT, fuzzy repair, or unaccepted polish!) |
| **Style / Register Profile** | **Directive:** formality (`Sie`/`du`, `vous`/`tu`, `です/ます`), region (`pt-BR` vs `pt-PT`), number/unit policy | Project / document / container level | Overrides raw MT style; changing register drops old-register TM matches from auto-apply | Named portable project preset |

**Conflict precedence order:**
1. Explicit per-segment lock / waiver
2. Active prescriptive Glossary & DNT rules (forbidden terms always error)
3. Active Style / Register & unit/number policy
4. Approved ICE / 101%–102% context match (only if glossary & style fingerprints match!)
5. Approved 100% TM match (context differed → review/conditional reuse)
6. Fuzzy TM (70–99%) + LLM Fuzzy Match Repair (clearly badged draft + diff)
7. Mid-fuzzy (45–69%) few-shot Retrieval-Augmented Translation (RAT) or Fresh Local MT

**Avoid flat `source → target` glossaries internally:** Even when importing simple CSV/TSV, store concepts internally (`ConceptId → TermVariant[]`) so a single concept cleanly holds `preferred`, `admitted`, `forbidden`, and `DNT` variants plus homograph domain/POS notes.

---

## 2. Open, Portable Exchange Standards (2025–2026)

| Standard | Status | Role in Universal Translator | Critical Traps & Implementation Notes |
|---|---|---|---|
| **[XLIFF 2.2](https://docs.oasis-open.org/xliff/xliff-core/v2.2/)** | Approved by OASIS March 13, 2025 (Core + 9 Extended modules incl. Plural/Gender/Select) | **Internal segment IR blueprint** + portable bilingual review package | Cleanly separates `<segment>` vs. `<ignorable>`, abstract inline codes (`<pc>`, `<ph>`, `<sc>`, `<ec>` with `canCopy`/`canDelete`/`canReorder` + `<originalData>`), and workflow states (`initial`/`translated`/`reviewed`/`final`). |
| **[TBX v3 / TBX-Basic v4](https://www.tbxinfo.net/)** | ISO 30042:2019 (v3); TBX-Basic v4 updated 2025 | Lossless glossary interchange (alongside CSV/TSV ramp) | Export TBX-Basic v3 DCA (`<conceptEntry>/<langSec>/<termSec>`); import both v2 and v3; map `preferredTerm`, `admittedTerm`, `deprecatedTerm` → forbidden. |
| **[TMX 1.4b](https://www.gala-global.org/tmx-14b)** | Universal CAT TM baseline | Interoperable TM import/export (never internal DB) | **Traps:** no workflow provenance (tag imported TMX entries `ImportedExternal`, never auto-ICE until vetted!); normalize vendor-specific inline tag soup; preserve `x-ut-context-pre`/`post` on export. |
| **[SRX 2.0](https://www.gala-global.org/srx-20) + [ICU4X 2.0 `icu_segmenter`](https://github.com/unicode-org/icu4x)** | ICU4X 2.0+ (2025–2026) pure Rust | Sentence segmentation across Latin, CJK, legal & abbreviations | Run SRX over **tag-abstracted text** (Okapi pattern: never split inside paired formatting without rebalancing). Handle DE abbreviations (`z. B.`, `Abs.`, `1. Januar`), legal citations, and CJK closing quotes (`。」`). **Pin `segmenter_rules_hash` per project** so upgrading default rules never silently breaks TM alignment. |
| **[W3C ITS 2.0](https://www.w3.org/TR/its20/)** | W3C Recommendation | Extraction metadata across OOXML/HTML/MD/XML | Adopt `translate`, `withinText` (`yes`/`no`/`nested`), `terminology`, `locNote`, `preserveSpace`, `provenance`, `lqIssue`. |
| **[ICU MessageFormat 2.0 (MF2)](https://unicode.org/reports/tr35/tr35-messageFormat.html)** | Stable in CLDR 47 (March 2025) | Wave 4+ localization strings | Parse as AST (`selectors`, `variants`, `markup`, typed vars) and expand target plural slots via ICU4X `icu_plurals` (EN=2, RU/PL=3–4, AR=6, JA/ZH=1) — never treat as regex placeholders. |

---

## 3. Revision-Stable Alignment ("Fix One Thing Without Starting Over")

Directly engineers the **Wave 5 revised-deck proof**: *"Test a revised deck where an approved passage moves, one term changes, and one box overflows; only the affected segments should reopen."*

### 4-Tier Revision Alignment Cascade (`v1 → v2`)

1. **Tier 1 — Block Move & ICE Context Alignment:** Run Patience Diff (`similar` crate) over `source_norm_hash` streams. Match moved multi-segment passages via **Double-Context ICE (102%: `prev + curr + next + role`)** and internal block context. Moved intact passages carry over as `HumanApproved (LockedICE)` with **zero segments reopened** — *except* short context-ambiguous strings (<3 tokens like `"Home"`/`"Next"`) whose container role changed (`slide_title` → `table_cell`), which open as `NeedsReview(ContextRoleChanged)`.
2. **Tier 2 — Advisory Structural Anchors & Split/Merge Alignment:** For unmatched `v2` segments, check format-native persistent anchors (`w14:paraId` in DOCX; `p:sldId + cNvPr/@id + para_idx` in PPTX). **Caveat:** LibreOffice strips or leaves `w14:paraId` stale on edits, and `rsid*` changes on every save — treat native IDs as advisory helpers, never sole identity. Also test 1:2 / 2:1 / up-to-3-segment merges/splits before fuzzy search.
3. **Tier 3 — Shingle/MinHash Fuzzy Alignment:** Match remaining edited segments via SQLite FTS5 BM25 + character 4-gram Dice + normalized Levenshtein, applying a **numeric/entity/tag/negation divergence penalty** (e.g., −10% per altered number or negation so `"Revenue rose 5%"` never auto-matches `"Revenue fell 12%"` at 85%).
4. **Tier 4 — Content-Addressed Dependency Invalidation Sweep:** Every translated segment stores a `DerivationFingerprint` (source, context, matched glossary concept revisions, style profile hash, layout box hash, model/prompt hash) plus an indexed `segment_glossary_deps` table:
   - **One glossary term edited/deprecated:** Intersect its stems/surface forms against the project's segment index (and scan targets for newly `forbidden` terms) → mark **only** intersecting segments `Stale(GlossaryTermChanged)` — even if previously `HumanApproved`.
   - **One text box overflows on `v2`:** Re-run layout checks → mark **only** segments in that shape `NeedsAttention(LayoutOverflow)`.
   - **Model/prompt changed:** Mark **only** unapproved drafts stale; **never** reopen `HumanApproved` segments on a model upgrade.

---

## 4. Hybrid TM + Glossary + Local LLM Workflows

### Calibrated Match Tiers & Provenance Badging

- **`101%–102% ICE` (glossary & style valid):** Bypass LLM completely (`[LOCKED · ICE 101%]`).
- **`100% Exact` (context differed):** Bypass LLM; flag short/role-changed segments (`[APPROVED TM · 100%]`).
- **`70%–99% High Fuzzy`:** **LLM Fuzzy Match Repair** — prompt with `(old_source, approved_old_target, new_source, word_diff, matched_glossary)` to make minimal grammatical repairs; display diff against the approved TM target (`[FUZZY 84% + REPAIR]`).
- **`45%–69% Mid Fuzzy`:** **Few-shot RAT** ([Moslem et al., 2023](https://aclanthology.org/2023.eamt-1.22/)) — inject top 2–3 approved project segments as style/domain examples for fresh translation, *not* direct edit repair.
- **`< 45%`:** Fresh local MT with matched glossary + style profile + Past-*K* context (`[FRESH LOCAL MT]`).

### Pure-Rust 4-Layer Morphological Glossary Matcher (Low False Alarms)

Naive substring checks cause false-alarm storms on inflected languages (German *Konto → Konten / Kundenkonto*, Slavic 6–7 cases, Finnish agglutination, Arabic proclitics). Use four lightweight local layers (zero Python/spaCy):
1. **Explicit author hints:** Support memoQ's `|` stem separator (`Kont|o`, `serwer|`) + optional `surface_aliases[]` / regex overrides.
2. **Script-aware tokenization & Snowball stemming:** ICU4X `icu_segmenter` + `rust-stemmers` (16+ European/Arabic Snowball stemmers) + German compound-tail matching + Arabic normalization (strip diacritics/tatweel, normalize alef/hamza/teh marbuta, strip proclitics `ال`/`و`/`ف`/`ب`/`ك`/`ل`).
3. **Prefix / character 3-gram fallback:** For Slavic/Baltic/Uralic languages without Snowball stemmers (Polish, Czech, Lithuanian), require longest-common-prefix ≥ 0.65 and 3-gram Dice ≥ 0.60, classifying outcomes honestly as `ExactMatch`, `InflectedMatch`, `PossibleMissingTerm`, or `ForbiddenTermHit`.
4. **Optional on-demand LLM check:** Only for irregular broken plurals/suppletive stems flagged by Layers 1–3, demoting false alarms without mutating the translation.

### Preventing Cross-Project Leakage

- Every project owns an isolated working SQLite store (`project.utdb` in WAL mode) by default; no global TM is queried or updated silently.
- Attaching a shared reference TM is an explicit, **read-only** action tagged with `origin_tm_name` in UI and receipts.
- **TM write-gate invariant:** Checked at SQL level (`CHECK (approval_provenance IN ('HumanApproved', 'ImportedExternal'))`); `FreshMt`, `FuzzyRepaired`, and `PolishedDraft` stay confined to ephemeral `segment_revisions`.

---

## 5. Deterministic QA & Invariant-Locked Optional Polish

Translators ignore QA tools whose false-positive rate exceeds ~15–20%. Every check below separates **Hard Blocking Invariants** from **Warnings/Advisories**, handles real locale traps, and supports persistent per-project suppressions (`suppression_key` = hash of source, target, check code, token) that survive revisions.

### High-Precision Deterministic QA Checks (Pure Rust)

| Check | Severity | Deterministic Logic | Key False-Positive Traps Handled |
|---|---|---|---|
| **Numbers & Separators** | Error / Warn | Canonicalize via ICU4X `icu_decimal` + Unicode digit normalization (Arabic-Indic `٠-٩`, full-width `０-９`, CJK `万`/`億`); compare multisets | Handle `1,234.56` ↔ `1.234,56` ↔ `1\u{202F}234,56` ↔ `1'234.56`; keep versions (`v2.4.1`), SKUs, IPs, section refs as exact literals; map small spelled numbers `0..=12` |
| **Dates & Times** | Error / Warn | Canonicalize ISO 8601, CLDR month names, and 12h↔24h times | Explicitly flag ambiguous numeric slash dates (`03/04/2026` US vs EU day/month swap risk!) |
| **Units & Currencies** | **Error** on mutation | Canonical SI / Imperial / ISO-4217 table; block silent currency swaps (`$` → `€`) and silent unit conversions (`10 miles` → `16 km`) unless policy allows | Normalize NBSP & superscripts (`30Hz` ↔ `30\u{00A0}Hz`, `24m2` ↔ `24 m²`, `50%` ↔ `50 %`) |
| **URLs, Emails, Code, DNT** | Error | Exact multiset match on URLs, emails, file paths, CLI flags, `camelCase`/`snake_case`, DNT entries | Strip trailing sentence punctuation on URLs; optional `allow_suffix_inflection` on DNT nouns (Finnish `GitHubissa`) |
| **Inline Tags & Placeholders** | **Blocking Error** | Balanced nesting, exact `canDelete="no"` IDs, unique `canCopy="no"` IDs, XML-safe escaping | Allow valid reordering when `canReorder="yes"` (EN→JA/DE) |
| **Paired Punctuation** | Warn | Balance `()`, `[]`, `{}`, locale quotes (`„“`, `«»`, `「」`), `¿?`/`¡!` | Never count apostrophes (`don't`, `l'utilisateur`) or list markers (`a)`) as unmatched quotes |
| **Script-Calibrated Length** | Warn | East-Asian visual width calibrated per script pair & source length ([W3C text size](https://www.w3.org/International/articles/article-text-size/)) | Widen bounds below 30 chars (`"Save"` → `"Speichern"` = +125%); flag extreme truncation (<0.35×) or repetition loops (>2.2×) separately from visual box overflow |
| **Untranslated Leakage** | Warn | Strip DNT/numbers/URLs/code/tags; flag only when ≥3 lexical words remain identical or >75% source-script | Suppresses noise on short headers (`"FAQ"`, `"Status"`), loanwords, and citations |
| **Terminology Compliance** | Error (forbidden) / Warn (missing) | 4-layer pure-Rust morphological matcher | Inflection tolerance + segment waivers |

### Negation, Modality & Omission Checks (Honest Two-Tier Design)

- **Tier A — Deterministic Polarity & Deontic Modality Tripwire (always on, Advisory):** Compact per-language lexicons normalizing negative concord (FR `ne...pas`, RU `не + ни-*` = 1 logical negation) and 3 deontic buckets (`Obligation`, `Prohibition`, `Permission`). Flags `WarningCode::PolarityShift` (`"POLARITY_SHIFT"`) when polarity or `Prohibition ↔ Permission/Obligation` flips. Strictly advisory because valid paraphrases (`"avoid"` ↔ `"nicht verwenden"`) shift surface markers.
- **Tier B — Optional Semantic / Alignment Verification:** Reuses the already-installed local LLM on flagged or high-stakes segments to check 4 grounded predicates (`omitted_clause`, `added_fact`, `flipped_negation_or_modality`, `altered_actor_or_scope`) quoting exact spans. Future optional packs (SimAlign/Awesome-Align word alignment or bidirectional NLI) remain supplementary — [Vrabcová et al. (EMNLP 2025 Findings)](https://aclanthology.org/2025.findings-emnlp.1391/) showed small multilingual NLI encoders suffer from negation blindness on flexible-word-order languages.

### Optional "Polish" Pass with Hard Invariant Lock

Inspired by DeepL Write (UX) and Retonr (fidelity gating):
1. Extract an **`InvariantManifest`** from the faithful base translation (canonical numbers, currencies/units, dates, inline tags/placeholders, URLs/DNT/code, active glossary compliance, plus soft locks on polarity/modality and ±25% length delta).
2. Run the opt-in polish pass as a **separate `PolishedDraft` layer** (never overwrites `base_translation`).
3. Verify `InvariantManifest(polish) == InvariantManifest(base)`. If any hard lock breaks (e.g., `$1,234.56` rounded to `~$1,200`, or `must not` softened to `should not`), run ≤1 bounded repair retry or reject with exact broken-invariant diagnostics. Show an accept/reject word diff; only an accepted and approved edit enters TM.

---

## 6. Implemented SQLite Workspace Schema (`crates/ut-store/src/db.rs`)

One portable `jobs.utdb` (SQLite WAL + FTS5 via bundled `rusqlite`):
- `projects`: project locale pair, active `StyleProfile` JSON + `style_profile_hash`, and pinned `segmenter_rules_hash`.
- `jobs`, `job_events`: resumable job queue, staged paths for Windows `OUTPUT_FILE_LOCKED` recovery, receipt JSON, and structured lifecycle events.
- `glossaries`: versioned concept-oriented glossary JSON per project.
- `doc_revisions`, `segments`, `segments_fts`: structural locators, advisory `native_anchor`, `layout_box_hash`, XLIFF 2.2 `source_ir_json`, `ice_double_hash`, and FTS5 inverted index.
- `segment_revisions`, `segment_glossary_deps`: provenance enum, `base_rev_id` (for non-destructive `PolishedDraft` revert), `style_profile_hash`, `stale_reasons_json`, and `O(affected)` glossary invalidation edges.
- `tm_stores`, `tm_entries`, `tm_fts`: project-scoped approved memory strictly constrained via SQL `CHECK` to `HumanApproved` / `ImportedExternal`.
- `qa_suppressions`: revision-stable per-project QA suppression keys.

---

## References

- OASIS XLIFF 2.2 (2025): https://docs.oasis-open.org/xliff/xliff-core/v2.2/
- TBX v3 & TBX-Basic: https://www.tbxinfo.net/ | https://www.terminorgs.net/
- TMX 1.4b & SRX 2.0: https://www.gala-global.org/tmx-14b | https://www.gala-global.org/srx-20
- W3C ITS 2.0 & Text Size in Translation: https://www.w3.org/TR/its20/ | https://www.w3.org/International/articles/article-text-size/
- Unicode ICU MessageFormat 2.0 & ICU4X: https://unicode.org/reports/tr35/tr35-messageFormat.html | https://github.com/unicode-org/icu4x
- Adaptive MT & Terminology Research: Moslem et al. (2023, https://aclanthology.org/2023.eamt-1.22/), Corral & Saralegi Morph-Masking (EACL 2024, https://aclanthology.org/2024.findings-eacl.117/), WMT25 Terminology (https://aclanthology.org/2025.wmt-1.30/)
- Negation & Span QE Research: Vrabcová et al. (EMNLP 2025, https://aclanthology.org/2025.findings-emnlp.1391/), Rezaei & Blanco (NAACL 2025, https://aclanthology.org/2025.naacl-long.413/), xCOMET (https://aclanthology.org/2024.tacl-1.54/), MetricX-24 (https://aclanthology.org/2024.wmt-1.35/)
