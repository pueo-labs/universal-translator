# Document Round-Trip, OOXML Fidelity, Security & Format Tiers

Reviewed 2026-12-15. Deep engineering design for Waves 0, 1, and 4: reversible editable-document translation in minimal-dependency Rust, inline tag protection, untrusted-file hardening, visual overflow verification, and wider format tiers.

---

## 1. Core Principle: Surgical Byte-Span Patching, Never DOM Rebuilding

Typed OOXML crates (`docx-rs`, `umya-spreadsheet`) deserialize XML into partial Rust structs and re-serialize entire archives from scratch. Any unmodeled ECMA-376 element (`mc:AlternateContent`, `w14:`/`w16:` extensions, `extLst`, complex numbering/styles, custom XML, tracked changes) is silently dropped or subtly altered.

Universal Translator instead treats OOXML as an **Open Packaging Conventions (OPC) ZIP container** patched surgically at two layers:

1. **Archive layer (`zip` v9.8+):** Untouched parts (images, themes, styles, numbering, fonts, drawings, untouched slides, binary blobs) are copied verbatim via `ZipWriter::raw_copy_file()` — preserving exact compressed bytes without re-encoding drift.
2. **XML part layer (`roxmltree` v0.21+ + `quick-xml` v0.41+):**
   - Parse each translatable XML part read-only with `roxmltree` (`ParsingOptions { allow_dtd: false }`).
   - Use exact UTF-8 byte spans (`node.range()`) to splice **only** mutated elements (`w:p`, `a:p`, `si`, `wp:docPr/@descr`, `p:cNvPr/@descr`, `w:lang`, `a:rPr/@lang`) using `quick-xml` escaping.
   - Untouched XML inside a mutated part — namespace declarations, `mc:Ignorable`, attribute ordering, comments, unknown `extLst` blocks — stays **byte-for-byte identical**.
   - Re-parse every mutated XML part with `roxmltree` before writing back to the ZIP to guarantee XML well-formedness. (Handle rare UTF-16 XML parts by decoding to UTF-8, splicing, and updating or preserving encoding cleanly.)

| Crate | Role | Why |
|---|---|---|
| `zip` (`zip-rs/zip2`) | OPC ZIP read/write | `raw_copy_file()`, `.enclosed_name()` zip-slip guard, minimal deps |
| `roxmltree` | Read-only XML AST + exact `node.range()` | Preserves whitespace, rejects DTDs (`allow_dtd: false`), zero mutation drift |
| `quick-xml` | Escaping, streaming scan, small XML fragment emission | XXE-immune; explicit `trim_text(false)`; watch DoS limits (see §4) |
| `docx-rs` / `umya-spreadsheet` / `xmltree` | **Not used for round-trip translation** | Destructive full-tree reserialization loses unmodeled OOXML features |

---

## 2. Exact OOXML Traps That Break Naive Translators

Every item below must be represented in Wave 0/1 synthetic fixtures or explicit `inspect` refusal/warning policies:

1. **Fragmented formatting runs (`w:r` / `a:r`):** Office splits single words across runs for revision save IDs (`w:rsidR`, `w:rsidRPr`, `w:rsidP`), spell/grammar markers (`<w:proofErr>`), `<w:noProof/>`, bookmarks, and PPTX `<a:rPr dirty="0" smtClean="0" err="1"/>`. Following [Okapi's OpenXML Filter](http://okapiframework.org/wiki/index.php?title=OpenXML_Filter), merge adjacent runs whose *visually significant* `rPr` match before emitting inline placeholders.
2. **`xml:space="preserve"` on `<w:t>` / `<t>`:** XML collapses leading/trailing whitespace unless `xml:space="preserve"` is emitted. Whenever a translated run begins or ends with whitespace (or has repeated spaces), emit `xml:space="preserve"` — otherwise adjacent formatted runs glue words together (`"Hello worldand welcome"`).
3. **Proofing & spellcheck language (`w:lang`, `a:rPr/@lang`, `word/styles.xml`):** Failing to update `<w:lang w:val="..." w:eastAsia="..." w:bidi="..."/>` (DOCX) and `<a:rPr lang="..."/>` / `<a:endParaRPr lang="..."/>` (PPTX) causes Word/PowerPoint to underline 100% of translated text as misspelled and breaks target hyphenation.
4. **Complex fields (`w:fldChar` / `w:instrText`) & PPTX fields (`a:fld`):** Never translate `<w:instrText>` (`PAGE`, `REF`, `TOC`, `DATE`). Cached display runs between `separate` and `end` are volatile for computed fields (unlike `HYPERLINK` display text). Represent inline PPTX fields (`<a:fld type="slidenum">`) as reorderable `<ph>` placeholders (`"Slide <x1/> of 10"`).
5. **Hyperlinks (`w:hyperlink`, `a:hlinkClick`):** Wrap link text as a paired `<pc>` referencing `r:id`/`w:anchor` in `<originalData>` so link text can legally reorder without modifying `.rels` targets.
6. **`mc:AlternateContent` (`mc:Choice` vs. `mc:Fallback` VML duplication):** Modern DOCX text boxes store DrawingML in `mc:Choice` and a legacy VML duplicate (`<v:textbox><w:txbxContent>`) in `mc:Fallback`. Naive extractors double-translate every text box; updating only `mc:Choice` leaves stale source text in `mc:Fallback` that some LibreOffice paths still render. Extract once from `mc:Choice`, mirror structurally into `mc:Fallback` when 1:1 mappable, or emit a `fallback_stale` warning.
7. **OPC topology, slide order & Slide Master/Layout prompt trap:**
   - Discover parts via `.rels` relationships, and order PPTX slides via `ppt/presentation.xml` `p:sldIdLst` (never filename sort).
   - Skip footnote/endnote separator entries (`w:type="separator"` / `"continuationSeparator"`).
   - Extract accessibility alt text (`wp:docPr/@descr`/`@title`, `p:cNvPr/@descr`/`@title`) alongside prose.
   - **Slide Masters & Layouts (`slideMasters/`, `slideLayouts/`):** Never translate placeholder prompt text inside shapes having `<p:nvPr><p:ph .../></p:nvPr>` (`"Click to add title"`). Gate non-placeholder static footers/disclaimers on masters behind an explicit `master_layout_policy`.
8. **Tables (`w:tbl`, `a:tbl`):** Segment per paragraph inside each cell; skip empty vertical-merge continuation cells (`<w:vMerge/>` without `val="restart"`); never merge text across cell boundaries.
9. **Dual-source-of-truth parts (SmartArt & Embedded Charts):**
   - **SmartArt (`diagrams/data*.xml` + `diagrams/drawing*.xml`):** Updating only `data*.xml` leaves stale rendered text in viewers/LibreOffice; updating only `drawing*.xml` reverts when edited in PowerPoint/Word. Detect and explicitly report as skipped until synchronized dual-part rewriting is supported.
   - **Charts (`charts/chart*.xml` + `embeddings/*.xlsx`):** Translating only `<c:strCache>` in `chart*.xml` **silently reverts to the source language** the moment a user clicks *"Edit Data in Excel"*. Detect charts + embedded `.xlsx` parts in Wave 0 `inspect` and report them as skipped until recursive XLSX + cache synchronization is implemented (Wave 4+).
10. **Equations (`m:oMath`, `m:oMathPara`):** Represent inline math as an opaque `<ph>` placeholder inside its parent paragraph; never send math variables/operators to MT; report math regions in coverage.
11. **Tracked changes (`w:ins`, `w:del`, `w:delText`, `w:moveFrom`, `w:moveTo`):** Warn/refuse active tracked changes until an explicit review policy exists; never translate deleted runs.
12. **Data-bound & locked Content Controls (`w:sdt`):** If `<w:sdtPr>` carries `<w:dataBinding>` pointing to `customXml/item*.xml`, **Word overwrites any edits made to `<w:sdtContent>` on reopen!** Inspect `<w:dataBinding>` and `<w:lock w:val="sdtContentLocked"/>` in Wave 0 and skip/warn explicitly.
13. **Embedded raster image text (`word/media/*`, `ppt/media/*`):** Before Wave 4 OCR exists, `inspect` should report referenced images by slide/paragraph locator (`uninspected_image_media`) so users know labels baked into images were not translated.
14. **Early Wave 0 hook for Wave 5 incremental review:** Emit stable segment locators from day one (OPC part path + advisory native IDs like `w14:paraId` / `p:sldId` / `p:cNvPr/@id` + normalized source hash + previous/next neighbor hashes) so Wave 5 revised-deck alignment works without rewriting extraction.

---

## 3. Inline Tag & Placeholder Protection

Model segments internally using [OASIS XLIFF 2.1/2.2](https://docs.oasis-open.org/xliff/xliff-core/v2.2/) and [W3C ITS 2.0](https://www.w3.org/TR/its20/) semantics, then project to a minimal syntax at the model boundary:

- **`<pc>` (Paired Code):** Formatted spans (`<w:r>` differing from paragraph base style, `<w:hyperlink>`).
- **`<ph>` (Placeholder):** Atomic elements (line breaks `<w:br/>`, tabs `<w:tab/>`, inline drawings, footnote references, `<m:oMath>`, `<a:fld>`, software variables `%1$s`/`{0}`).
- **`<sc>` / `<ec>`:** Split paired codes when formatting crosses segment boundaries.
- **`<originalData>`:** Keeps all raw OOXML XML (`w:rPr`, `r:id`, URLs) outside the prompt; the model never sees raw markup or URL targets.
- **Outer-tag hoisting:** Hoist the dominant `rPr` of a paragraph/heading to the paragraph's base run style so plain-styled headings translate with **zero** inline tags.
- **Minimal LLM wire syntax:** Project `<pc id="1">` → `<g1>...</g1>` and `<ph id="2"/>` → `<x2/>` (small local models corrupt verbose XML attributes far more often than short tags).

### Reordering, Splitting & Safe Fallback Ladder

| Code Type | `canReorder` | `canCopy` (split across words) | `canDelete` | Example |
|---|---|---|---|---|
| Pure style `<pc>` (bold, italic, color) | `yes` | `yes` | `no` | EN `"<g1>turn off</g1> the engine"` → DE `"<g1>schalten</g1> Sie den Motor <g1>aus</g1>"` (clones `<w:rPr>` onto both runs) |
| Hyperlink `<pc>` | `yes` | Careful (verify) | `no` | EN→JA SOV clause inversion moving linked noun phrase |
| Identity `<ph>` (footnote ref, field, drawing, equation, bookmark) | `yes` (except structural anchors) | **`no`** (duplicate IDs break ECMA-376) | **`no`** | `"Slide <x1/> of 10"` |

**Deterministic validation & fallback (never silently drop tags; never dump rewritten text into the first run):**
1. **Strict parse & invariant check:** Verify balanced nesting, zero invented tag IDs, every `canDelete="no"` ID present, every `canCopy="no"` ID unique, and zero unescaped XML/control bytes.
2. **Bounded targeted retry (≤ 1–2 attempts):** Return exact diagnostic (`"Missing <x2/>; unclosed <g1>"`) and optionally engage structural grammar constraints (`llguidance`/GBNF; see [models-and-inference.md](models-and-inference.md)).
3. **Honest fallback:** On remaining hard failure, **keep the original source segment intact** and record `failed_tag_validation` with exact locator in the receipt and review queue. Plain-text fallback for pure-style `<pc>` failures is permitted only behind an explicit opt-in flag and always logged as `degraded_formatting`.

---

## 4. Security & Untrusted Document Hardening

| Threat Vector | Mechanism | Concrete Rust Mitigation |
|---|---|---|
| **ZIP bombs & decompression DoS** | High-ratio XML deflate bombs, nested ZIPs, huge entry counts | Never trust header `file.size()`; cap entry count (e.g., 10,000), per-part uncompressed bytes (e.g., 50 MB), and cumulative decompressed bytes using `std::io::Read::take()`, plus flag extreme compression ratios (>100:1 on parts >1 MB). |
| **Zip-slip & duplicate archive entries** | `../../` paths; duplicate case-insensitive OPC names creating inspector/Office differentials | Require `ZipFile::enclosed_name().is_some()`, reject symlinks, and **reject archives with duplicate case-insensitive normalized part names** (OPC names are case-insensitive per ECMA-376 Part 2). |
| **XXE, DTD & XML parser DoS** | `<!DOCTYPE>` / `<!ENTITY>`, quadratic duplicate attributes ([RUSTSEC-2026-0194](https://rustsec.org/advisories/RUSTSEC-2026-0194.html)), unbounded namespaces ([RUSTSEC-2026-0195](https://rustsec.org/advisories/RUSTSEC-2026-0195.html)) | `roxmltree` `allow_dtd: false`, updated `quick-xml` + `cargo audit` CI gate, explicit XML byte/depth/attribute/namespace caps. |
| **External relationships (SSRF / NTLM leak)** | `TargetMode="External"` on `attachedTemplate`, `oleObject`, `image`, `frame`, or `file://` / UNC `\\...` | Never fetch external targets. Classify every `TargetMode="External"` in `inspect`: benign hyperlinks (`http`/`https`/`mailto`) vs. high-risk external templates/OLE/images/UNC (warn/refuse). |
| **Macros & ActiveX** | `vbaProject.bin`, `activeX/*`, macro-enabled `[Content_Types].xml` (even if renamed `.docx`) | Inspect `[Content_Types].xml` and part names, never just the file extension; warn/refuse by default. |
| **Digital signatures** | `_xmlsignatures/` and `digital-signature/origin` rel | Any XML edit invalidates XMLDSig; **refuse by default** (future explicit `--strip-signatures` must remove `_xmlsignatures/*`, rels, and content types cleanly). |
| **Encrypted OOXML vs. legacy OLE2** | Both begin with OLE2 magic bytes `D0 CF 11 E0 A1 B1 1A E1` (NOT a ZIP!) | Sniff magic bytes before `ZipArchive::new`: inspect OLE2 directory to distinguish `encrypted_ooxml` (`EncryptedPackage`) from unsupported legacy `.doc`/`.ppt`/`.xls` instead of returning `"corrupt zip"`. Also detect XML write-protection (`w:documentProtection`, `p:modifyVerifier`). |
| **XML & control-char injection** | Translated output containing `</w:t>` or illegal XML 1.0 chars (`U+0000`–`U+001F` except tab/LF/CR) | Escape all text/attributes via `quick-xml::escape`, strip/warn on illegal XML 1.0 control chars, re-parse every mutated XML part with `roxmltree`. |
| **Spreadsheet / CSV formula injection** | Translated string newly starting with `=`, `+`, `-`, `@`, `\t`, or full-width `＝`/`＋`/`－`/`＠` | Write XLSX strings strictly as `t="s"`/`t="inlineStr"`, flag newly formula-prefixed translations whose source lacked that prefix, and follow [OWASP CSV injection](https://owasp.org/www-community/attacks/CSV_Injection) quoting/neutralization on CSV exports. |

---

## 5. Typography, Layout Overflow & Visual Fidelity

### Multi-Script Rules

- **RTL / BiDi (`ar`, `he`, `fa`, `ur`):** Set DOCX `<w:pPr><w:bidi/></w:pPr>`, `<w:rPr><w:rtl/></w:rPr>`, `<w:tblPr><w:bidiVisual/></w:tblPr>`, `<w:sectPr><w:bidi/></w:sectPr>`, and PPTX `<a:pPr rtl="1">` / `<a:tblPr rtl="1">`. Preserve LTR islands (numbers, URLs, product codes) with `<w:rtl w:val="0"/>` / Unicode BiDi isolates. Warn rather than blindly mirroring directional diagrams.
- **CJK font slots & vertical text:** Preserve/inspect `<w:rFonts w:eastAsia>` (DOCX) and `<a:ea>` (PPTX); warn when Latin-only templates leave East Asian slots empty (tofu/fallback risk). Detect vertical text (`a:bodyPr vert="eaVert"`, `w:textDirection`) so overflow heuristics rotate 90°.
- **PPTX autofit (`a:bodyPr`):** Never silently inject `<a:normAutofit/>` or reduce `sz`. Distinguish `<a:noAutofit/>` (overflows/clips), `<a:normAutofit/>` (shrinks on open), and `<a:spAutoFit/>` (shape grows vertically and collides with neighbors).

### Two-Tier Overflow Verification (Separate from XML Validity)

1. **Tier 1 — Instant Pure-Rust Offline Estimator (shipped default in CLI & Desktop):** Reads PPTX shape geometry (`a:xfrm/a:ext` in EMUs; `1 pt = 12,700 EMU`), insets, inherited font size (`a:rPr` → `p:txStyles` → `slideLayout` → `slideMaster`), and estimates translated paragraph line wrapping in pure Rust using `unicode-width` + EMU geometry heuristics (confirmed against real PowerPoint 16 layout measurements in [benchmarks-rtx4090.md](benchmarks-rtx4090.md)). Flags `OVERFLOW_RISK` with zero LibreOffice dependency. *(Host font-metric shaping via `parley` remains an optional future refinement.)*
2. **Tier 2 — Rendered Visual Qualification Harness (Wave 7 CI & optional local check):** Render original and translated files via headless LibreOffice (`soffice --headless --convert-to pdf`) or native Word/PowerPoint on Windows/macOS runners, then extract PDF text bounding boxes in Rust via pure-Rust [`hayro`](https://github.com/LaurenzV/hayro) (or [`pdfium-render`](https://crates.io/crates/pdfium-render)) to detect overflow past shape bounds (2–4 pt glyph buffer), inter-shape collisions, and DOCX page-count drift.
3. **Avoiding font-substitution noise:** Missing proprietary fonts (*Aptos*, *Calibri*, *Segoe UI*) on Linux/macOS cause 5–10% glyph-advance drift under Fontconfig fallback. Pin open metric-known fonts (*Noto Sans*, *Liberation Sans*, *Carlito*) inside Wave 0 synthetic fixtures, and always record the exact editor version, OS, and font set in test receipts — never equate LibreOffice rendering to PowerPoint rendering.

---

## 6. Wave 4 Formats & Why PDF/OCR Is a Separate Fidelity Tier

| Format Group | Recommended Rust Approach | Non-Negotiable Invariants |
|---|---|---|
| **XLSX (Wave 4)** | Surgical OPC ZIP + `roxmltree`/`quick-xml` | **Never** translate `<f>` formulas (OOXML formulas stay invariant English `SUM(...)` with comma args) or overwrite cached formula results (`t="str"`). Allocate cell-scoped `<si>` entries in `xl/sharedStrings.xml` (recomputing exact `count`/`uniqueCount`) rather than mutating shared entries in-place across unrelated cells. Keep **sheet tab names untranslated by default** (renaming breaks cross-sheet formulas `#REF!`, defined names, charts, and risks 31-char / forbidden-char limits). |
| **Markdown** | `pulldown-cmark` (`into_offset_iter()`) byte-span splicing (`translate_markdown_surgical_checked`) | Preserves author formatting trivia, fenced/indented code, inline `` `code` ``, link URLs, reference IDs, and YAML/TOML frontmatter; passes section headings, runs `check_segment_qa`, and enforces non-text `pulldown-cmark` structural skeleton parity (rejecting spans that inject links or raw HTML). |
| **HTML** | Zero-dependency pure-Rust HTML5 surgical rewriter (`crates/ut-formats/src/html.rs`) | Preserves formatting; skips `<script>`, `<style>`, `<code>`, `<pre>`, `translate="no"`, `.notranslate`; translates allowlisted attributes (`alt`, `title`, `placeholder`, `aria-label`, `content`) with quote-aware scanning, `check_segment_qa` checks, and heading context; updates `<html lang="..." dir="...">`. |
| **Plain Text (`.txt`)** | Pure-Rust SRX 2.0 sentence segmenter (`crates/ut-formats/src/segmenter.rs`) | Splits paragraphs cleanly respecting multi-language abbreviations (`de`, `fr`, `es`, `it`, `pl`, `ru`, `uk`, `en`) and CJK closing quotes while preserving exact whitespace/newlines, pinning `srx_rules_hash`, and checking every line/sentence with `check_segment_qa` and lookahead context. |
| **Localization files** | Pure-Rust checked parsers (`crates/ut-formats/src/localization.rs`) for XLIFF 2.2, GNU Gettext `.po`, Android `strings.xml`, Apple `.xcstrings` (`serde_json`), Mozilla Fluent `.ftl`, ICU MessageFormat 1.0/2.0 (`.mf2`), and Flutter `.arb` | Protects keys, variables (`%1$s`, `%@`, `%(key)s`, `%%`, `$name`, `{$n}`, `{count}`), and syntax keywords (`plural`/`select`), extracts translator comments/`msgctxt`/`@key.description`, runs `check_segment_qa` + strict `<xN/>` parity (`msgstr ""` in `.po`, `"needs_review"` in `.xcstrings` on rejection), and expands target plural slots strictly via CLDR plural categories with zero external localization parser crates. |
| **Keyed JSON catalogs (opt-in)** | Pure-Rust RFC 8259 spanned parser and surgical patcher (`crates/ut-formats/src/json_catalog.rs`), enabled explicitly via `--format json-catalog` (alias `localization-json`) with optional `--context <context.json>` | Arbitrary `.json` stays refused with `UNSUPPORTED_FORMAT` by default. Root must be a JSON object with zero duplicate keys at any depth. Preserves exact key order, nesting, escapes, empty/whitespace strings, `"translatable": false` entries, and unrelated values (numbers, booleans, nulls, arrays) byte-for-byte. Uses RFC 6901 JSON Pointer key paths (`/goal.start`, `/nav/save`) in review, passes per-key role (`button`, `status`, `warning`), translator notes, and optional `max_chars` budgets, protects `{name}`/`{{var}}`/`%{var}`/`${var}`/printf/`$1`/`$NAME$`/HTML tags/ICU plurals, refuses duplicate keys, placeholder drift, or invalid output, writes a new file, and supports `--revise-from` + `review list --changed-only`. |
| **PDF & OCR (Separate Tier — Shipped Reading/Overlay)** | **Shipped today:** pure-Rust bounded PDF IR extractor & zero-script overlay (`crates/ut-formats/src/pdf.rs`) supporting `FlateDecode` (`miniz_oxide`), Type0 `/ToUnicode` CMaps, recursive `/Subtype /Form` XObjects (depth/cycle bounded), same-column wrapped-line merging with soft ASCII de-hyphenation, math/code protection, scanned `requires_ocr` detection (`translator pdf ocr-track`), and context- + warning-annotated HTML overlays (`render_bilingual_overlay_html_with_warnings` with page `<nav>` anchors and `@media print`). **Future full layout/OCR:** [`hayro`](https://github.com/LaurenzV/hayro) / `pdfium-render` + local Rust OCR (`oar-ocr`/`ocrs`). | **Why PDF ≠ editable OOXML:** PDF is a final-form glyph-drawing stream, not reflowable text. Even SOTA layout-preserving engines ([PDFMathTranslate](https://arxiv.org/abs/2507.03009) / [BabelDOC](https://github.com/funstory-ai/BabelDOC)) compound layout + reading-order + re-typesetting (+ OCR) errors and cannot avoid box squeezing on expansion. Classify PDF honestly as a **reading/overlay tier** or **conversion tier**, never claiming OOXML-class editability. |

---

## Decided Wave 0–1 Design Policies (Implemented)

1. **`mc:Fallback` VML default:** Left untouched by default with explicit `FALLBACK_STALE` warning; opt-in `--mirror-vml-fallback` mirrors structurally matched runs into `mc:Fallback` (`OoxmlPolicy::mirror_vml_fallback`).
2. **Degraded style tags:** Strict source preservation (`UNMATCHED_PLACEHOLDER`) is the default on failed `<pc>` validation (`OoxmlPolicy::allow_degraded_tags = false`); degraded mode still preserves non-copyable hyperlinks and enforces blocking QA.
3. **Automatic RTL layout flips:** Applied automatically (`OoxmlPolicy::auto_rtl_layout = true`, setting `<w:bidi/>`/`<w:rtl/>` and `<a:pPr rtl="1">`) for RTL targets (`ar`, `he`, `fa`, `ur`) and recorded in receipts.
4. **Embedded image reporting:** Referenced `word/media/*` and `ppt/media/*` images are surfaced as `IMAGE_TEXT_UNHANDLED` warnings during `inspect` and translation receipts until Wave 6 OCR lands.

---

## References

- Microsoft WordprocessingML & OPC: https://learn.microsoft.com/en-us/office/open-xml/word/structure-of-a-wordprocessingml-document
- Okapi Framework OpenXML Filter: http://okapiframework.org/wiki/index.php?title=OpenXML_Filter
- OASIS XLIFF 2.1 / 2.2 & W3C ITS 2.0: https://docs.oasis-open.org/xliff/xliff-core/v2.2/ | https://www.w3.org/TR/its20/
- Rust XML/ZIP/HTML/Markdown crates: `zip` (https://github.com/zip-rs/zip2), `roxmltree` (https://crates.io/crates/roxmltree), `quick-xml` (https://github.com/tafia/quick-xml), `pulldown-cmark` (https://crates.io/crates/pulldown-cmark), `lol_html` (https://github.com/cloudflare/lol-html), `fluent-syntax` (https://crates.io/crates/fluent-syntax)
- PDF/OCR prior art & Rust crates: PDFMathTranslate (https://arxiv.org/abs/2507.03009), BabelDOC (https://github.com/funstory-ai/BabelDOC), PaddleOCR (https://github.com/PaddlePaddle/PaddleOCR), `hayro` (https://github.com/LaurenzV/hayro), `oar-ocr` (https://github.com/GreatV/oar-ocr), `ocrs` (https://github.com/robertknight/ocrs)
- OWASP CSV Injection: https://owasp.org/www-community/attacks/CSV_Injection
