"""Zero-dependency Python 3 ctypes SDK for Universal Translator (`ut-ffi`)."""

from __future__ import annotations

import argparse
import ctypes
import json
import os
import sys
from pathlib import Path
from typing import Any


class UtFfiError(RuntimeError):
    """Structured error returned across the `ut-ffi` C-ABI boundary."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message


def _default_lib_candidates() -> list[Path]:
    here = Path(__file__).resolve().parents[2]
    names = {
        "win32": ["ut_ffi.dll"],
        "darwin": ["libut_ffi.dylib"],
    }.get(sys.platform, ["libut_ffi.so"])
    roots = []
    if env_lib := os.environ.get("UT_FFI_LIB"):
        roots.append(Path(env_lib))
    roots.extend(here / "lib" / n for n in names)
    if cargo_target := os.environ.get("CARGO_TARGET_DIR"):
        t = Path(cargo_target)
        for n in names:
            roots.extend([t / "release" / n, t / "debug" / n])
    for n in names:
        roots.extend([here / "target" / "release" / n, here / "target" / "debug" / n])
    return roots


class CancelToken:
    """Thread-safe RAII cancellation handle wrapping `UtCancelHandle*`."""

    def __init__(self, client: UniversalTranslator) -> None:
        self._lib = client._lib
        self._handle = self._lib.ut_cancel_token_new()
        if not self._handle:
            raise MemoryError("ut_cancel_token_new returned NULL")

    def cancel(self) -> None:
        if self._handle:
            self._lib.ut_cancel_token_cancel(self._handle)

    def close(self) -> None:
        if self._handle:
            self._lib.ut_cancel_token_free(self._handle)
            self._handle = None

    def __enter__(self):
        return self

    def __exit__(self, *_exc: object) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


class UniversalTranslator:
    """Minimal-dependency Python binding to `ut_ffi` (`abi_version == 1`)."""

    def __init__(self, lib_path: str | Path | None = None) -> None:
        resolved = self._resolve_lib(lib_path)
        self._lib = ctypes.CDLL(str(resolved.resolve(strict=True)))
        self._configure_signatures()
        abi = self.abi_version()
        if abi != 1:
            raise UtFfiError("ABI_MISMATCH", f"Unsupported ut-ffi ABI version: {abi}")

    @staticmethod
    def _resolve_lib(lib_path: str | Path | None) -> Path:
        if lib_path is not None:
            p = Path(lib_path)
            if not p.is_file():
                raise FileNotFoundError(f"ut-ffi library not found: {p}")
            return p
        for cand in _default_lib_candidates():
            if cand.is_file():
                return cand
        raise FileNotFoundError(
            "Unable to locate ut_ffi shared library; pass lib_path or set UT_FFI_LIB."
        )

    def _configure_signatures(self) -> None:
        c_void_p, c_char_p = ctypes.c_void_p, ctypes.c_char_p
        c_i32, c_u32 = ctypes.c_int32, ctypes.c_uint32
        lib = self._lib
        lib.ut_abi_version.argtypes = []
        lib.ut_abi_version.restype = c_u32
        lib.ut_free_string.argtypes = [c_void_p]
        lib.ut_free_string.restype = None
        lib.ut_cancel_token_new.argtypes = []
        lib.ut_cancel_token_new.restype = c_void_p
        lib.ut_cancel_token_cancel.argtypes = [c_void_p]
        lib.ut_cancel_token_cancel.restype = None
        lib.ut_cancel_token_free.argtypes = [c_void_p]
        lib.ut_cancel_token_free.restype = None
        for fn in (
            "ut_version_json",
        ):
            getattr(lib, fn).argtypes = []
            getattr(lib, fn).restype = c_void_p
        lib.ut_configure_worker_exe.argtypes = [c_char_p]
        lib.ut_configure_worker_exe.restype = c_void_p
        lib.ut_doctor_json.argtypes = [c_i32]
        lib.ut_doctor_json.restype = c_void_p
        lib.ut_detect_language_json.argtypes = [c_char_p]
        lib.ut_detect_language_json.restype = c_void_p
        lib.ut_discover_text_json.argtypes = [c_char_p]
        lib.ut_discover_text_json.restype = c_void_p
        lib.ut_langpack_verify_json.argtypes = [c_char_p, c_char_p, c_char_p]
        lib.ut_langpack_verify_json.restype = c_void_p
        lib.ut_inspect_file_json.argtypes = [c_char_p]
        lib.ut_inspect_file_json.restype = c_void_p
        lib.ut_translate_text_json.argtypes = [c_char_p, c_char_p, c_char_p, c_char_p]
        lib.ut_translate_text_json.restype = c_void_p
        lib.ut_translate_file_json.argtypes = [c_char_p, c_void_p]
        lib.ut_translate_file_json.restype = c_void_p
        lib.ut_first_contact_benchmark_json.argtypes = [c_u32, c_u32]
        lib.ut_first_contact_benchmark_json.restype = c_void_p

    def _call_json(self, fn: Any, *args: Any) -> dict[str, Any]:
        ptr = fn(*args)
        if not ptr:
            raise UtFfiError("NULL_PTR", "ut-ffi returned NULL string pointer")
        try:
            raw = ctypes.cast(ptr, ctypes.c_char_p).value
            data = json.loads((raw or b"{}").decode("utf-8"))
        finally:
            self._lib.ut_free_string(ptr)
        if isinstance(data, dict) and isinstance(err := data.get("error"), dict):
            raise UtFfiError(str(err.get("code", "UNKNOWN")), str(err.get("message", "")))
        return data

    def abi_version(self) -> int:
        return int(self._lib.ut_abi_version())

    def version(self) -> dict[str, Any]:
        return self._call_json(self._lib.ut_version_json)

    def configure_worker_exe(self, path: str | Path) -> dict[str, Any]:
        return self._call_json(self._lib.ut_configure_worker_exe, str(path).encode("utf-8"))

    def doctor(self, verify_models: bool = False) -> dict[str, Any]:
        return self._call_json(self._lib.ut_doctor_json, 1 if verify_models else 0)

    def detect_language(self, text: str) -> dict[str, Any]:
        return self._call_json(self._lib.ut_detect_language_json, text.encode("utf-8"))

    def discover_text(self, text: str) -> dict[str, Any]:
        return self._call_json(self._lib.ut_discover_text_json, text.encode("utf-8"))

    def langpack_verify(self, pack: dict[str, Any] | str, source_text: str, target_text: str) -> dict[str, Any]:
        raw = pack if isinstance(pack, str) else json.dumps(pack)
        return self._call_json(
            self._lib.ut_langpack_verify_json,
            raw.encode("utf-8"),
            source_text.encode("utf-8"),
            target_text.encode("utf-8"),
        )

    def inspect_file(self, path: str | Path) -> dict[str, Any]:
        return self._call_json(self._lib.ut_inspect_file_json, str(path).encode("utf-8"))

    def translate_text(
        self,
        text: str,
        target_lang: str,
        source_lang: str = "auto",
        backend_spec: str = "fake",
    ) -> dict[str, Any]:
        return self._call_json(
            self._lib.ut_translate_text_json,
            text.encode("utf-8"),
            source_lang.encode("utf-8"),
            target_lang.encode("utf-8"),
            backend_spec.encode("utf-8"),
        )

    def translate_file(self, request: dict[str, Any], cancel: CancelToken | None = None) -> dict[str, Any]:
        handle = cancel._handle if cancel is not None else None
        return self._call_json(
            self._lib.ut_translate_file_json,
            json.dumps(request).encode("utf-8"),
            handle,
        )

    def first_contact_benchmark(self, seeds: int = 8, budget: int = 12) -> dict[str, Any]:
        return self._call_json(self._lib.ut_first_contact_benchmark_json, seeds, budget)

    def cancel_token(self) -> CancelToken:
        return CancelToken(self)


def _self_test(lib_path: str | None) -> None:
    client = UniversalTranslator(lib_path)
    ver = client.version()
    assert client.abi_version() >= 1 and ver["abi_version"] >= 1, ver
    assert ver["network_egress"] == "denied", ver
    det = client.detect_language("Der Zug fährt um 09:30 Uhr von Gleis 4 ab.")
    assert det["lang"] == "de", det
    disc = client.discover_text(
        "kalora mepi tano. kalora pira tano. mepi pira tano. kalora mepi pirara."
    )
    assert disc["schema_version"] == 1 and disc["token_count"] >= 8, disc
    pack = {
        "schema_version": 1,
        "iso_tag": "qaa",
        "target_iso_tag": "en",
        "name": "Koro-PyTest",
        "typology": {
            "word_order": "sov",
            "alignment": "nominative_accusative",
            "evidentiality": "none",
            "clusivity": "none",
            "notes": [],
        },
        "morphology_rules": [],
        "lexicon": [
            {
                "headword": "kalo",
                "pos": "N",
                "leipzig_gloss": "boat",
                "target_equivalents": ["boat"],
                "source_anchor": {"source_id": "py-sdk-test"},
            }
        ],
        "parallel_examples": [],
    }
    audit = client.langpack_verify(pack, "kalo", "The boat.")
    assert audit["passed"] is True, audit
    with client.cancel_token() as tok:
        tok.cancel()
    print(
        json.dumps(
            {
                "python_sdk_self_test": "ok",
                "abi_version": ver["abi_version"],
                "crate_version": ver["crate_version"],
                "network_egress": ver["network_egress"],
                "detect_lang": det["lang"],
                "discover_tokens": disc["token_count"],
                "langpack_verify_passed": audit["passed"],
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Universal Translator Python ctypes SDK")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--lib", default=None, help="Path to ut_ffi shared library")
    args = parser.parse_args()
    if args.self_test:
        _self_test(args.lib)
    else:
        parser.print_help()
