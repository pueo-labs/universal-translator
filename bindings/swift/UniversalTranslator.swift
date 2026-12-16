import Foundation
import CUniversalTranslator

/// Errors surfaced across the Universal Translator C-ABI boundary.
public enum UniversalTranslatorError: Error, LocalizedError, Sendable {
    case nullPointer
    case invalidUTF8
    case invalidArgument(String)
    case engineError(code: String, message: String)

    public var errorDescription: String? {
        switch self {
        case .nullPointer:
            return "Universal Translator FFI returned a null pointer."
        case .invalidUTF8:
            return "Universal Translator FFI returned invalid UTF-8."
        case let .invalidArgument(message):
            return "Invalid FFI argument: \(message)"
        case let .engineError(code, message):
            return "[\(code)] \(message)"
        }
    }
}

/// Thread-safe native cancellation handle wired to Rust `CancelToken` / OS worker termination.
public final class UTCancelToken: @unchecked Sendable {
    fileprivate let raw: OpaquePointer

    public init() {
        guard let ptr = ut_cancel_token_new() else {
            fatalError("ut_cancel_token_new returned null")
        }
        self.raw = ptr
    }

    public func cancel() {
        ut_cancel_token_cancel(raw)
    }

    deinit {
        ut_cancel_token_free(raw)
    }
}

/// Thin, zero-dependency Swift wrapper over `ut-ffi` for native macOS and iOS SwiftUI apps.
public struct UniversalTranslatorClient: Sendable {
    public init() {}

    /// Return version and zero-egress ABI metadata JSON.
    public func versionJSON() throws -> String {
        try consumeOwnedCString(ut_version_json())
    }

    /// Pin the isolated worker executable path once at native app startup.
    public func configureWorkerExeJSON(workerExePath: String) throws -> String {
        try withValidatedCString(workerExePath) { cPath in
            try consumeOwnedCString(ut_configure_worker_exe(cPath))
        }
    }

    /// Inspect local device capabilities (OS, CPU, RAM, local runtimes, CAS packs, formats) with zero egress.
    public func doctorJSON(verifyModels: Bool = false) throws -> String {
        try consumeOwnedCString(ut_doctor_json(verifyModels ? 1 : 0))
    }

    /// Detect dominant language of UTF-8 text locally (zero network or model calls).
    public func detectLanguageJSON(text: String) throws -> String {
        try withValidatedCString(text) { cText in
            try consumeOwnedCString(ut_detect_language_json(cText))
        }
    }

    /// Inspect a local document or audio file without starting any worker or network.
    public func inspectFileJSON(path: String) throws -> String {
        try withValidatedCString(path) { cPath in
            try consumeOwnedCString(ut_inspect_file_json(cPath))
        }
    }

    /// Translate plain text locally via isolated out-of-process worker + deterministic QA.
    public func translateTextJSON(
        text: String,
        sourceLang: String = "auto",
        targetLang: String,
        backendSpec: String
    ) throws -> String {
        try withValidatedCString(text) { cText in
            try withValidatedCString(sourceLang) { cSrc in
                try withValidatedCString(targetLang) { cTgt in
                    try withValidatedCString(backendSpec) { cBackend in
                        try consumeOwnedCString(
                            ut_translate_text_json(cText, cSrc, cTgt, cBackend)
                        )
                    }
                }
            }
        }
    }

    /// Translate a local file synchronously using a JSON request payload and optional cancel handle.
    public func translateFileJSON(
        requestJSON: String,
        cancelToken: UTCancelToken? = nil
    ) throws -> String {
        try withExtendedLifetime(cancelToken) {
            try withValidatedCString(requestJSON) { cReq in
                try consumeOwnedCString(
                    ut_translate_file_json(cReq, cancelToken?.raw)
                )
            }
        }
    }

    /// Swift structured-concurrency helper: automatically cancels the Rust worker if the Swift `Task` is cancelled.
    public func translateFileAsync(requestJSON: String) async throws -> String {
        let token = UTCancelToken()
        return try await withTaskCancellationHandler {
            try await Task.detached(priority: .userInitiated) {
                try self.translateFileJSON(requestJSON: requestJSON, cancelToken: token)
            }.value
        } onCancel: {
            token.cancel()
        }
    }

    /// List recent jobs from the shared SQLite WAL database (`dbPath == nil` uses the OS default path).
    public func listJobsJSON(dbPath: String? = nil, limit: UInt32 = 50) throws -> String {
        try withOptionalCString(dbPath) { cDb in
            try consumeOwnedCString(ut_list_jobs_json(cDb, limit))
        }
    }

    /// Load reviewable segments and provenance badges for a stored `docRevId`.
    public func loadReviewRowsJSON(dbPath: String? = nil, docRevId: String) throws -> String {
        try withOptionalCString(dbPath) { cDb in
            try withValidatedCString(docRevId) { cRev in
                try consumeOwnedCString(ut_load_review_rows_json(cDb, cRev))
            }
        }
    }

    /// Approve (and optionally edit) a segment revision; commits to Project TM iff `commitToTM == true`.
    public func approveSegmentJSON(
        dbPath: String? = nil,
        docRevId: String,
        segId: String,
        editedWire: String? = nil,
        commitToTM: Bool
    ) throws -> String {
        try withOptionalCString(dbPath) { cDb in
            try withValidatedCString(docRevId) { cRev in
                try withValidatedCString(segId) { cSeg in
                    try withOptionalCString(editedWire) { cEdited in
                        try consumeOwnedCString(
                            ut_approve_segment_json(cDb, cRev, cSeg, cEdited, commitToTM ? 1 : 0)
                        )
                    }
                }
            }
        }
    }

    /// Re-emit a clean reviewed OOXML document strictly from SQLite revisions (zero LLM calls).
    public func exportReviewedDocJSON(
        dbPath: String? = nil,
        docRevId: String,
        outPath: String
    ) throws -> String {
        try withOptionalCString(dbPath) { cDb in
            try withValidatedCString(docRevId) { cRev in
                try withValidatedCString(outPath) { cOut in
                    try consumeOwnedCString(ut_export_reviewed_doc_json(cDb, cRev, cOut))
                }
            }
        }
    }

    /// Run the offline pure-Rust First Contact BOED/EIG synthetic benchmark.
    public func firstContactBenchmarkJSON(seeds: UInt32 = 20, budget: UInt32 = 10) throws -> String {
        try consumeOwnedCString(ut_first_contact_benchmark_json(seeds, budget))
    }

    private func consumeOwnedCString(_ ptr: UnsafeMutablePointer<CChar>?) throws -> String {
        guard let ptr else {
            throw UniversalTranslatorError.nullPointer
        }
        defer { ut_free_string(ptr) }
        guard let str = String(validatingUTF8: ptr) else {
            throw UniversalTranslatorError.invalidUTF8
        }
        return str
    }

    private func withValidatedCString<R>(
        _ value: String,
        _ body: (UnsafePointer<CChar>) throws -> R
    ) throws -> R {
        if value.utf8.contains(0) {
            throw UniversalTranslatorError.invalidArgument(
                "C-ABI string arguments cannot contain interior NUL bytes."
            )
        }
        return try value.withCString(body)
    }

    private func withOptionalCString<R>(
        _ value: String?,
        _ body: (UnsafePointer<CChar>?) throws -> R
    ) throws -> R {
        if let value {
            return try withValidatedCString(value) { try body($0) }
        } else {
            return try body(nil)
        }
    }
}
