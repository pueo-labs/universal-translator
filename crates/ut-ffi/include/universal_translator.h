/*
 * Universal Translator — C-ABI FFI Header (ut-ffi)
 *
 * Designed for thin native OS shells (SwiftUI macOS/iOS, WinUI 3 Windows,
 * GTK4 Linux, Jetpack Compose Android) sharing one minimal-dependency Rust core.
 *
 * Ownership rules:
 *  - Every non-NULL `char*` returned by `ut_*` MUST be released via `ut_free_string`.
 *  - Every non-NULL `UtCancelHandle*` from `ut_cancel_token_new` MUST be released
 *    via `ut_cancel_token_free`.
 */

#ifndef UNIVERSAL_TRANSLATOR_H
#define UNIVERSAL_TRANSLATOR_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct UtCancelHandle UtCancelHandle;

/** Integer C-ABI version (`UT_ABI_VERSION`, currently 1). */
uint32_t ut_abi_version(void);

/** Version and zero-egress ABI metadata JSON. */
char* ut_version_json(void);

/**
 * Analyze unfamiliar UTF-8 text via pure-Rust MDL morphology and information-theoretic profiling.
 */
char* ut_discover_text_json(const char* text_utf8);

/**
 * Deterministically verify a target translation against a JSON `LanguagePack`.
 */
char* ut_langpack_verify_json(
    const char* pack_json_utf8,
    const char* source_utf8,
    const char* target_utf8
);

/**
 * Pin the isolated worker executable path once at host app startup.
 * Once configured, per-request `worker_exe` overrides in `ut_translate_file_json` are refused.
 */
char* ut_configure_worker_exe(const char* path_utf8);

/** Thread-safe cancellation token lifecycle for native UI Cancel buttons. */
UtCancelHandle* ut_cancel_token_new(void);
void ut_cancel_token_cancel(const UtCancelHandle* handle);
void ut_cancel_token_free(UtCancelHandle* handle);

/** Inspect local device hardware, runtimes, codecs, and CAS packs with zero network egress. */
char* ut_doctor_json(int32_t verify_models);

/** Detect dominant language of UTF-8 text locally (zero network/model). */
char* ut_detect_language_json(const char* text_utf8);

/** Inspect a local document or audio file without starting any worker or network. */
char* ut_inspect_file_json(const char* path_utf8);

/** Translate plain text locally via isolated out-of-process worker + deterministic QA. */
char* ut_translate_text_json(
    const char* text_utf8,
    const char* source_lang_utf8,
    const char* target_lang_utf8,
    const char* backend_spec_utf8
);

/**
 * Translate a local file using a UTF-8 JSON request payload (`input_path`, `target_lang`,
 * optional `source_lang`="auto", `backend_spec`, `project_id`, `db_path`, `glossary_path`,
 * `subtitle_mode`="preserve-cues"|"resegment-turns", `revise_from_doc_rev_id`, etc.)
 * and optional `cancel_handle` (may be NULL).
 */
char* ut_translate_file_json(
    const char* request_json_utf8,
    const UtCancelHandle* cancel_handle
);

/** List recent jobs from shared SQLite WAL (`db_path_utf8` may be NULL for default path). */
char* ut_list_jobs_json(const char* db_path_utf8, uint32_t limit);

/** Load reviewable segments and provenance badges for a stored `doc_rev_id`. */
char* ut_load_review_rows_json(const char* db_path_utf8, const char* doc_rev_id_utf8);

/** Approve (and optionally edit) a segment revision; commits to Project TM iff `commit_to_tm != 0`. */
char* ut_approve_segment_json(
    const char* db_path_utf8,
    const char* doc_rev_id_utf8,
    const char* seg_id_utf8,
    const char* edited_wire_utf8,
    int32_t commit_to_tm
);

/** Re-emit a clean reviewed OOXML document from stored SQLite revisions (zero LLM calls). */
char* ut_export_reviewed_doc_json(
    const char* db_path_utf8,
    const char* doc_rev_id_utf8,
    const char* out_path_utf8
);

/** Run the offline pure-Rust First Contact BOED/EIG synthetic benchmark. */
char* ut_first_contact_benchmark_json(uint32_t seeds, uint32_t budget);

/** Free a UTF-8 JSON string returned by any `ut_*` function. */
void ut_free_string(char* ptr);

#ifdef __cplusplus
}
#endif

#endif /* UNIVERSAL_TRANSLATOR_H */
