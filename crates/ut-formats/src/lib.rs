pub mod html;
pub mod json_catalog;
pub mod linguistic_interop;
pub mod localization;
pub mod markdown;
pub mod pdf;
pub mod segmenter;

pub use html::{translate_html_surgical, translate_html_surgical_checked};
pub use json_catalog::{
    CatalogContextMap, CatalogKeyContext, JSON_CATALOG_FORMAT_LABEL, JSON_CATALOG_PART_PATH,
    JsonCatalogDocument, JsonCatalogEntry, build_catalog_segment_ir, catalog_char_len,
    encode_catalog_review_edit, encode_json_pointer, encode_json_string,
    extract_json_catalog_segments, find_catalog_placeholders, format_catalog_locator_display,
    format_catalog_translator_note, is_complex_icu_message, is_json_catalog_mode,
    normalize_file_format_mode, parse_json_catalog_strict, render_catalog_ir, splice_json_catalog,
    translate_catalog_icu_strict, translate_catalog_leaf_strict, translate_json_catalog_checked,
    verify_json_catalog_output, verify_placeholder_parity,
};
pub use localization::{
    CheckedTranslation, SegmentContext, XliffUnitRecord, cldr_plural_categories, export_xliff_22,
    find_printf_placeholders, import_xliff_22, translate_android_strings_xml,
    translate_android_strings_xml_checked, translate_arb_json, translate_arb_json_checked,
    translate_fluent_ftl, translate_fluent_ftl_checked, translate_icu_message,
    translate_icu_message_checked, translate_po, translate_po_checked, translate_xcstrings,
    translate_xcstrings_checked,
};
pub use markdown::{translate_markdown_surgical, translate_markdown_surgical_checked};
pub use pdf::{
    PdfBBox, PdfDocumentIr, PdfInspection, PdfOcrPageSlot, PdfOcrTrackManifest, PdfPageSummary,
    PdfSpanKind, PdfTextSpan, export_pdf_ocr_track_manifest, extract_pdf_ir, inspect_pdf_bytes,
    render_bilingual_overlay_html, render_bilingual_overlay_html_with_warnings,
};
pub use segmenter::{segment_sentences_srx, srx_rules_hash};
