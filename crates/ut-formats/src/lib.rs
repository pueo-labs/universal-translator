pub mod html;
pub mod localization;
pub mod markdown;
pub mod pdf;
pub mod segmenter;

pub use html::translate_html_surgical;
pub use localization::{
    XliffUnitRecord, cldr_plural_categories, export_xliff_22, import_xliff_22,
    translate_android_strings_xml, translate_arb_json, translate_fluent_ftl, translate_icu_message,
    translate_po, translate_xcstrings,
};
pub use markdown::translate_markdown_surgical;
pub use pdf::{
    PdfBBox, PdfDocumentIr, PdfInspection, PdfPageSummary, PdfSpanKind, PdfTextSpan,
    extract_pdf_ir, inspect_pdf_bytes, render_bilingual_overlay_html,
};
pub use segmenter::{segment_sentences_srx, srx_rules_hash};
