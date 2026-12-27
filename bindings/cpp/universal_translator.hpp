#pragma once
// Universal Translator header-only C++20 RAII wrapper around the `ut-ffi` C-ABI (`ABI v1`).
// Zero external dependencies beyond the C++20 standard library and `universal_translator.h`.

#include <cstdint>
#include <memory>
#include <stdexcept>
#include <string>
#include <utility>

#include "universal_translator.h"

namespace universal_translator {

/// Expected C-ABI version (`ut_abi_version()`).
inline constexpr std::uint32_t kExpectedAbiVersion = 1U;

/// Owned UTF-8 string returned by `ut-ffi` and released automatically via `ut_free_string`.
struct OwnedCString {
    struct Deleter {
        void operator()(char* ptr) const noexcept {
            if (ptr != nullptr) {
                ut_free_string(ptr);
            }
        }
    };

    using Handle = std::unique_ptr<char, Deleter>;

    static std::string take(char* raw) {
        Handle guard(raw);
        if (!guard) {
            throw std::runtime_error("ut-ffi returned a null string pointer");
        }
        return std::string(guard.get());
    }
};

/// RAII wrapper over `UtCancelHandle*` for cooperative cross-thread job cancellation.
class CancelToken {
  public:
    CancelToken() : handle_(ut_cancel_token_new()) {
        if (handle_ == nullptr) {
            throw std::runtime_error("ut_cancel_token_new returned null");
        }
    }

    ~CancelToken() { reset(); }

    CancelToken(const CancelToken&) = delete;
    CancelToken& operator=(const CancelToken&) = delete;

    CancelToken(CancelToken&& other) noexcept : handle_(std::exchange(other.handle_, nullptr)) {}

    CancelToken& operator=(CancelToken&& other) noexcept {
        if (this != &other) {
            reset();
            handle_ = std::exchange(other.handle_, nullptr);
        }
        return *this;
    }

    void cancel() const noexcept {
        if (handle_ != nullptr) {
            ut_cancel_token_cancel(handle_);
        }
    }

    [[nodiscard]] const UtCancelHandle* raw() const noexcept { return handle_; }

  private:
    void reset() noexcept {
        if (handle_ != nullptr) {
            ut_cancel_token_free(handle_);
            handle_ = nullptr;
        }
    }

    UtCancelHandle* handle_{nullptr};
};

/// Zero-dependency C++20 facade for Universal Translator's offline C-ABI (`ut-ffi`).
class Client {
  public:
    Client() { verify_abi(); }

    /// Query integer C-ABI version (`ut_abi_version`).
    [[nodiscard]] static std::uint32_t abi_version() noexcept { return ut_abi_version(); }

    /// Throw `std::runtime_error` if the linked library ABI mismatches `kExpectedAbiVersion`.
    static void verify_abi() {
        const std::uint32_t actual = ut_abi_version();
        if (actual != kExpectedAbiVersion) {
            throw std::runtime_error(
                "ut-ffi ABI mismatch: expected v" + std::to_string(kExpectedAbiVersion) +
                ", got v" + std::to_string(actual));
        }
    }

    /// Return version and egress policy JSON (`schemas/v1/version-abi.schema.json`).
    [[nodiscard]] std::string version_json() const {
        return OwnedCString::take(ut_version_json());
    }

    /// Pin the out-of-process worker binary once at host startup (`ut_configure_worker_exe`).
    [[nodiscard]] std::string configure_worker_exe(const std::string& worker_path) const {
        return OwnedCString::take(ut_configure_worker_exe(worker_path.c_str()));
    }

    /// Run offline device diagnostics (`ut_doctor_json`).
    [[nodiscard]] std::string doctor_json(bool verify_models = false) const {
        return OwnedCString::take(ut_doctor_json(verify_models ? 1 : 0));
    }

    /// Detect dominant language of UTF-8 text offline (`ut_detect_language_json`).
    [[nodiscard]] std::string detect_language_json(const std::string& text) const {
        return OwnedCString::take(ut_detect_language_json(text.c_str()));
    }

    /// Run pure-Rust MDL morphology and statistical profiling (`ut_discover_text_json`).
    [[nodiscard]] std::string discover_text_json(const std::string& text) const {
        return OwnedCString::take(ut_discover_text_json(text.c_str()));
    }

    /// Verify a candidate translation against an MTOB JSON LanguagePack (`ut_langpack_verify_json`).
    [[nodiscard]] std::string langpack_verify_json(
        const std::string& pack_json,
        const std::string& source_text,
        const std::string& target_text) const {
        return OwnedCString::take(
            ut_langpack_verify_json(pack_json.c_str(), source_text.c_str(), target_text.c_str()));
    }

    /// Inspect a document or audio file locally (`ut_inspect_file_json`).
    [[nodiscard]] std::string inspect_file_json(const std::string& path) const {
        return OwnedCString::take(ut_inspect_file_json(path.c_str()));
    }

    /// Translate UTF-8 text offline (`ut_translate_text_json`).
    [[nodiscard]] std::string translate_text_json(
        const std::string& text,
        const std::string& source_lang,
        const std::string& target_lang,
        const std::string& backend_spec = "fake") const {
        return OwnedCString::take(ut_translate_text_json(
            text.c_str(), source_lang.c_str(), target_lang.c_str(), backend_spec.c_str()));
    }

    /// Translate a file locally with optional cooperative cancellation (`ut_translate_file_json`).
    [[nodiscard]] std::string translate_file_json(
        const std::string& request_json,
        const CancelToken* cancel = nullptr) const {
        return OwnedCString::take(ut_translate_file_json(
            request_json.c_str(), cancel != nullptr ? cancel->raw() : nullptr));
    }

    /// List SQLite WAL jobs (`ut_list_jobs_json`).
    [[nodiscard]] std::string list_jobs_json(const std::string& db_path = "", std::uint32_t limit = 50U) const {
        return OwnedCString::take(
            ut_list_jobs_json(db_path.empty() ? nullptr : db_path.c_str(), limit));
    }

    /// Load bilingual review rows (`ut_load_review_rows_json`).
    [[nodiscard]] std::string load_review_rows_json(
        const std::string& db_path,
        const std::string& doc_rev_id) const {
        return OwnedCString::take(ut_load_review_rows_json(
            db_path.empty() ? nullptr : db_path.c_str(), doc_rev_id.c_str()));
    }

    /// Approve or edit a segment in the SQLite store (`ut_approve_segment_json`).
    [[nodiscard]] std::string approve_segment_json(
        const std::string& db_path,
        const std::string& doc_rev_id,
        const std::string& seg_id,
        const std::string& edited_wire,
        bool commit_to_tm = true) const {
        return OwnedCString::take(ut_approve_segment_json(
            db_path.empty() ? nullptr : db_path.c_str(),
            doc_rev_id.c_str(),
            seg_id.c_str(),
            edited_wire.c_str(),
            commit_to_tm ? 1 : 0));
    }

    /// Re-emit a reviewed OOXML file strictly from SQLite revisions (`ut_export_reviewed_doc_json`).
    [[nodiscard]] std::string export_reviewed_doc_json(
        const std::string& db_path,
        const std::string& doc_rev_id,
        const std::string& out_path) const {
        return OwnedCString::take(ut_export_reviewed_doc_json(
            db_path.empty() ? nullptr : db_path.c_str(),
            doc_rev_id.c_str(),
            out_path.c_str()));
    }

    /// Run the offline BOED/EIG First Contact benchmark (`ut_first_contact_benchmark_json`).
    [[nodiscard]] std::string first_contact_benchmark_json(
        std::uint32_t seeds = 20U,
        std::uint32_t budget = 16U) const {
        return OwnedCString::take(ut_first_contact_benchmark_json(seeds, budget));
    }
};

}  // namespace universal_translator
