package io.universaltranslator.ffi

import com.sun.jna.Library
import com.sun.jna.Native
import com.sun.jna.Pointer
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.locks.ReentrantReadWriteLock
import kotlin.concurrent.read
import kotlin.concurrent.write

/**
 * Low-level JNA mapping of `crates/ut-ffi/include/universal_translator.h` (`libut_ffi.so`).
 * Every returned `Pointer` MUST be converted as UTF-8 and released via `ut_free_string`.
 */
interface UtFfiNative : Library {
    fun ut_version_json(): Pointer?
    fun ut_configure_worker_exe(pathUtf8: ByteArray): Pointer?
    fun ut_doctor_json(verifyModels: Int): Pointer?
    fun ut_cancel_token_new(): Pointer?
    fun ut_cancel_token_cancel(handle: Pointer?)
    fun ut_cancel_token_free(handle: Pointer?)
    fun ut_detect_language_json(textUtf8: ByteArray): Pointer?
    fun ut_inspect_file_json(pathUtf8: ByteArray): Pointer?
    fun ut_translate_text_json(
        textUtf8: ByteArray,
        sourceLangUtf8: ByteArray,
        targetLangUtf8: ByteArray,
        backendSpecUtf8: ByteArray
    ): Pointer?
    fun ut_translate_file_json(requestJsonUtf8: ByteArray, cancelHandle: Pointer?): Pointer?
    fun ut_list_jobs_json(dbPathUtf8: ByteArray?, limit: Int): Pointer?
    fun ut_load_review_rows_json(dbPathUtf8: ByteArray?, docRevIdUtf8: ByteArray): Pointer?
    fun ut_approve_segment_json(
        dbPathUtf8: ByteArray?,
        docRevIdUtf8: ByteArray,
        segIdUtf8: ByteArray,
        editedWireUtf8: ByteArray?,
        commitToTm: Int
    ): Pointer?
    fun ut_export_reviewed_doc_json(
        dbPathUtf8: ByteArray?,
        docRevIdUtf8: ByteArray,
        outPathUtf8: ByteArray
    ): Pointer?
    fun ut_first_contact_benchmark_json(seeds: Int, budget: Int): Pointer?
    fun ut_free_string(ptr: Pointer?)

    companion object {
        val INSTANCE: UtFfiNative by lazy {
            Native.load("ut_ffi", UtFfiNative::class.java)
        }
    }
}

/**
 * Thread-safe native cancellation handle for Android Jetpack Compose / ViewModel scopes.
 * Uses a read-write lock so `close()` waits for any in-flight FFI call to finish before freeing the pointer.
 */
class UtCancelToken(
    private val native: UtFfiNative = UtFfiNative.INSTANCE
) : AutoCloseable {
    private val lock = ReentrantReadWriteLock()
    private val closed = AtomicBoolean(false)
    private var raw: Pointer? = native.ut_cancel_token_new()
        ?: throw IllegalStateException("ut_cancel_token_new returned null")

    internal inline fun <R> withHandle(block: (Pointer) -> R): R = lock.read {
        val ptr = raw ?: throw IllegalStateException("UtCancelToken has already been closed")
        block(ptr)
    }

    fun cancel() {
        lock.read {
            if (!closed.get()) {
                raw?.let { native.ut_cancel_token_cancel(it) }
            }
        }
    }

    override fun close() {
        if (closed.compareAndSet(false, true)) {
            lock.write {
                raw?.let {
                    native.ut_cancel_token_free(it)
                    raw = null
                }
            }
        }
    }
}

/**
 * Thin Kotlin wrapper over `libut_ffi.so` using strict UTF-8 C strings and symmetric freeing.
 */
class UniversalTranslatorClient(
    private val native: UtFfiNative = UtFfiNative.INSTANCE
) {
    fun versionJson(): String = consumeOwned(native.ut_version_json())

    fun configureWorkerExeJson(workerExePath: String): String =
        consumeOwned(native.ut_configure_worker_exe(workerExePath.toUtf8CString()))

    fun doctorJson(verifyModels: Boolean = false): String =
        consumeOwned(native.ut_doctor_json(if (verifyModels) 1 else 0))

    fun detectLanguageJson(text: String): String =
        consumeOwned(native.ut_detect_language_json(text.toUtf8CString()))

    fun inspectFileJson(path: String): String =
        consumeOwned(native.ut_inspect_file_json(path.toUtf8CString()))

    fun translateTextJson(
        text: String,
        sourceLang: String = "auto",
        targetLang: String,
        backendSpec: String
    ): String = consumeOwned(
        native.ut_translate_text_json(
            text.toUtf8CString(),
            sourceLang.toUtf8CString(),
            targetLang.toUtf8CString(),
            backendSpec.toUtf8CString()
        )
    )

    fun translateFileJson(requestJson: String, cancelToken: UtCancelToken? = null): String {
        val reqBytes = requestJson.toUtf8CString()
        return if (cancelToken != null) {
            cancelToken.withHandle { ptr ->
                consumeOwned(native.ut_translate_file_json(reqBytes, ptr))
            }
        } else {
            consumeOwned(native.ut_translate_file_json(reqBytes, null))
        }
    }

    fun listJobsJson(dbPath: String? = null, limit: Int = 50): String {
        require(limit > 0) { "limit must be positive" }
        return consumeOwned(native.ut_list_jobs_json(dbPath?.toUtf8CString(), limit))
    }

    fun loadReviewRowsJson(dbPath: String? = null, docRevId: String): String =
        consumeOwned(native.ut_load_review_rows_json(dbPath?.toUtf8CString(), docRevId.toUtf8CString()))

    fun approveSegmentJson(
        dbPath: String? = null,
        docRevId: String,
        segId: String,
        editedWire: String? = null,
        commitToTm: Boolean
    ): String = consumeOwned(
        native.ut_approve_segment_json(
            dbPath?.toUtf8CString(),
            docRevId.toUtf8CString(),
            segId.toUtf8CString(),
            editedWire?.toUtf8CString(),
            if (commitToTm) 1 else 0
        )
    )

    fun exportReviewedDocJson(dbPath: String? = null, docRevId: String, outPath: String): String =
        consumeOwned(
            native.ut_export_reviewed_doc_json(
                dbPath?.toUtf8CString(),
                docRevId.toUtf8CString(),
                outPath.toUtf8CString()
            )
        )

    fun firstContactBenchmarkJson(seeds: Int = 20, budget: Int = 10): String {
        require(seeds > 0 && budget > 0) { "seeds and budget must be positive" }
        return consumeOwned(native.ut_first_contact_benchmark_json(seeds, budget))
    }

    private fun consumeOwned(ptr: Pointer?): String {
        requireNotNull(ptr) { "ut_ffi returned null pointer" }
        return try {
            ptr.getString(0L, "UTF-8")
        } finally {
            native.ut_free_string(ptr)
        }
    }

    private fun String.toUtf8CString(): ByteArray {
        require(!contains('\u0000')) { "C-ABI string arguments cannot contain interior NUL characters" }
        val utf8 = toByteArray(Charsets.UTF_8)
        val out = ByteArray(utf8.size + 1)
        utf8.copyInto(out)
        out[utf8.size] = 0
        return out
    }
}
