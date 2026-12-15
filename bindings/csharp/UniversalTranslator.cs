using System;
using System.Runtime.InteropServices;
using System.Text;

namespace UniversalTranslator.Ffi;

/// <summary>
/// Thread-safe native cancellation token handle wired to Rust `CancelToken` and OS worker tree termination.
/// Safe to cancel from the WinUI 3 / Avalonia / console UI thread while a background thread runs `TranslateFileJson`.
/// </summary>
public sealed class UtCancelToken : IDisposable
{
    private IntPtr _handle;
    private bool _disposed;

    public UtCancelToken()
    {
        _handle = UtNativeMethods.ut_cancel_token_new();
        if (_handle == IntPtr.Zero)
        {
            throw new InvalidOperationException("ut_cancel_token_new returned a null handle.");
        }
    }

    internal IntPtr DangerousGetHandle()
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        return _handle;
    }

    public void Cancel()
    {
        if (!_disposed && _handle != IntPtr.Zero)
        {
            UtNativeMethods.ut_cancel_token_cancel(_handle);
        }
    }

    public void Dispose()
    {
        if (!_disposed)
        {
            _disposed = true;
            if (_handle != IntPtr.Zero)
            {
                UtNativeMethods.ut_cancel_token_free(_handle);
                _handle = IntPtr.Zero;
            }
            GC.SuppressFinalize(this);
        }
    }

    ~UtCancelToken()
    {
        Dispose();
    }
}

/// <summary>
/// Thin, zero-dependency, NativeAOT-compatible C# binding over `ut_ffi.dll` (`crates/ut-ffi`).
/// All strings cross the C-ABI strictly as null-terminated UTF-8 (preserving CJK, RTL, and Unicode paths on Windows)
/// and every returned heap string is deterministically released via `ut_free_string`.
/// </summary>
public static class UniversalTranslatorClient
{
    public static string VersionJson()
    {
        return ConsumeOwnedUtf8(UtNativeMethods.ut_version_json());
    }

    public static string DetectLanguageJson(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        return ConsumeOwnedUtf8(UtNativeMethods.ut_detect_language_json(ToUtf8NullTerminated(text)));
    }

    public static string InspectFileJson(string path)
    {
        ArgumentNullException.ThrowIfNull(path);
        return ConsumeOwnedUtf8(UtNativeMethods.ut_inspect_file_json(ToUtf8NullTerminated(path)));
    }

    public static string TranslateTextJson(
        string text,
        string sourceLang,
        string targetLang,
        string backendSpec)
    {
        ArgumentNullException.ThrowIfNull(text);
        ArgumentNullException.ThrowIfNull(sourceLang);
        ArgumentNullException.ThrowIfNull(targetLang);
        ArgumentNullException.ThrowIfNull(backendSpec);
        return ConsumeOwnedUtf8(UtNativeMethods.ut_translate_text_json(
            ToUtf8NullTerminated(text),
            ToUtf8NullTerminated(sourceLang),
            ToUtf8NullTerminated(targetLang),
            ToUtf8NullTerminated(backendSpec)));
    }

    public static string TranslateFileJson(string requestJson, UtCancelToken? cancelToken = null)
    {
        ArgumentNullException.ThrowIfNull(requestJson);
        IntPtr cancelPtr = cancelToken is not null ? cancelToken.DangerousGetHandle() : IntPtr.Zero;
        return ConsumeOwnedUtf8(UtNativeMethods.ut_translate_file_json(
            ToUtf8NullTerminated(requestJson),
            cancelPtr));
    }

    public static string ListJobsJson(string? dbPath = null, uint limit = 50)
    {
        return ConsumeOwnedUtf8(UtNativeMethods.ut_list_jobs_json(
            ToNullableUtf8NullTerminated(dbPath),
            limit));
    }

    public static string LoadReviewRowsJson(string? dbPath, string docRevId)
    {
        ArgumentNullException.ThrowIfNull(docRevId);
        return ConsumeOwnedUtf8(UtNativeMethods.ut_load_review_rows_json(
            ToNullableUtf8NullTerminated(dbPath),
            ToUtf8NullTerminated(docRevId)));
    }

    public static string ApproveSegmentJson(
        string? dbPath,
        string docRevId,
        string segId,
        string? editedWire,
        bool commitToTm)
    {
        ArgumentNullException.ThrowIfNull(docRevId);
        ArgumentNullException.ThrowIfNull(segId);
        return ConsumeOwnedUtf8(UtNativeMethods.ut_approve_segment_json(
            ToNullableUtf8NullTerminated(dbPath),
            ToUtf8NullTerminated(docRevId),
            ToUtf8NullTerminated(segId),
            ToNullableUtf8NullTerminated(editedWire),
            commitToTm ? 1 : 0));
    }

    public static string ExportReviewedDocJson(string? dbPath, string docRevId, string outPath)
    {
        ArgumentNullException.ThrowIfNull(docRevId);
        ArgumentNullException.ThrowIfNull(outPath);
        return ConsumeOwnedUtf8(UtNativeMethods.ut_export_reviewed_doc_json(
            ToNullableUtf8NullTerminated(dbPath),
            ToUtf8NullTerminated(docRevId),
            ToUtf8NullTerminated(outPath)));
    }

    public static string FirstContactBenchmarkJson(uint seeds = 20, uint budget = 10)
    {
        return ConsumeOwnedUtf8(UtNativeMethods.ut_first_contact_benchmark_json(seeds, budget));
    }

    private static string ConsumeOwnedUtf8(IntPtr ptr)
    {
        if (ptr == IntPtr.Zero)
        {
            throw new InvalidOperationException("ut_ffi returned a null pointer.");
        }
        try
        {
            return Marshal.PtrToStringUTF8(ptr)
                ?? throw new InvalidOperationException("ut_ffi returned invalid UTF-8.");
        }
        finally
        {
            UtNativeMethods.ut_free_string(ptr);
        }
    }

    private static byte[] ToUtf8NullTerminated(string value)
    {
        int byteCount = Encoding.UTF8.GetByteCount(value);
        byte[] buffer = new byte[byteCount + 1];
        Encoding.UTF8.GetBytes(value, 0, value.Length, buffer, 0);
        buffer[byteCount] = 0;
        return buffer;
    }

    private static byte[]? ToNullableUtf8NullTerminated(string? value)
    {
        return value is null ? null : ToUtf8NullTerminated(value);
    }
}

internal static class UtNativeMethods
{
    private const string LibraryName = "ut_ffi";

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr ut_version_json();

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr ut_cancel_token_new();

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern void ut_cancel_token_cancel(IntPtr handle);

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern void ut_cancel_token_free(IntPtr handle);

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr ut_detect_language_json(byte[] textUtf8);

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr ut_inspect_file_json(byte[] pathUtf8);

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr ut_translate_text_json(
        byte[] textUtf8,
        byte[] sourceLangUtf8,
        byte[] targetLangUtf8,
        byte[] backendSpecUtf8);

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr ut_translate_file_json(byte[] requestJsonUtf8, IntPtr cancelHandle);

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr ut_list_jobs_json(byte[]? dbPathUtf8, uint limit);

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr ut_load_review_rows_json(byte[]? dbPathUtf8, byte[] docRevIdUtf8);

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr ut_approve_segment_json(
        byte[]? dbPathUtf8,
        byte[] docRevIdUtf8,
        byte[] segIdUtf8,
        byte[]? editedWireUtf8,
        int commitToTm);

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr ut_export_reviewed_doc_json(
        byte[]? dbPathUtf8,
        byte[] docRevIdUtf8,
        byte[] outPathUtf8);

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern IntPtr ut_first_contact_benchmark_json(uint seeds, uint budget);

    [DllImport(LibraryName, CallingConvention = CallingConvention.Cdecl)]
    internal static extern void ut_free_string(IntPtr ptr);
}
