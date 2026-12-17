"""Pinned local comparison of synthetic prompts. Requires a local CUDA llama-server and nvidia-smi."""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import time

INDEX = "Index-Translate-9B."
WEIGHTS = {
    "q4": (INDEX + "Q4_K_M.gguf", "9cc6758b0007f4cbf42ea3400768cbff91ae74ef8d640e467158348426d33713"),
    "q6": (INDEX + "Q6_K.gguf", "5e47c636c75de6c5065f8550869a744e049451ac591a001968872d5c8b4b7898"),
    "hy": ("Hy-MT3-7B-Q4_K_M.gguf", "e08a5098918c6615e1a84fbe714637237bfdc832e17761bdde4bb65878eb17c9"),
}
LANGUAGES = {"de": "German", "en": "English", "ja": "Japanese", "th": "Thai"}


def peer_prompt(case):
    instructions = list(case.get("require", []))
    for source, target in case.get("terms", []):
        instructions.append(f"Translate {source} as {target}.")
    instructions.extend(case.get("prefer", []))
    instructions.append(f"Translate the following text into {LANGUAGES[case['to']]}. Output only the translated text.")
    return "\n".join(instructions) + "\n\n" + case["text"]


def memory():
    value = subprocess.check_output(["nvidia-smi", "--query-gpu=memory.used", "--format=csv,nounits,noheader"], text=True)
    return int(value.strip())


def call(port, key, path, payload=None):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=120 if payload else 3)
    try:
        headers = {"Content-Type": "application/json"}
        if key:
            headers["Authorization"] = "Bearer " + key
        conn.request("POST" if payload is not None else "GET", path,
                     None if payload is None else json.dumps(payload).encode(), headers)
        response = conn.getresponse()
        if response.status != 200:
            raise RuntimeError(f"{path} returned HTTP {response.status}")
        return json.loads(response.read(4 * 1024 * 1024))
    finally:
        conn.close()


def run(route, cases, rendered):
    ollama = route == "gemma"
    peer = route == "hy" or ollama
    meta = {"route": route, "gpu_before_mib": memory(), "trials": []}
    key = None
    child = None
    port = int(os.environ.get("UT_OLLAMA_PORT", "11434"))
    start = time.perf_counter()
    if ollama:
        installed = call(port, None, "/api/tags")["models"]
        meta["sha256"] = next(m["digest"] for m in installed if m["name"] == "gemma4:e2b")
        meta["runtime"] = call(port, None, "/api/version")["version"]
    else:
        filename, expected = WEIGHTS[route]
        model = Path(os.environ["UT_HY_DIR" if peer else "UT_INDEX_DIR"]) / filename
        with model.open("rb") as source:
            digest = hashlib.file_digest(source, "sha256").hexdigest()
        if digest != expected:
            raise ValueError("Model checksum mismatch")
        meta.update(sha256=digest, file=filename, verify_ms=round(1000 * (time.perf_counter() - start)))
        exe = os.environ["UT_LLAMA_SERVER"]
        meta["runtime"] = subprocess.check_output([exe, "--version"], stderr=subprocess.STDOUT, text=True).strip()
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        key = secrets.token_hex(32)
        start = time.perf_counter()
        child = subprocess.Popen([
            exe, "-m", str(model), "--offline", "--no-mmproj", "--no-webui",
            "--host", "127.0.0.1", "--port", str(port), "--api-key", key,
            "--ctx-size", "4096", "--parallel", "1", "--no-cache-prompt",
            "--jinja", "--chat-template-kwargs", '{"enable_thinking":false}'
        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL)
    try:
        if child:
            while child.poll() is None and time.perf_counter() - start < 90:
                try:
                    call(port, key, "/health")
                    break
                except (RuntimeError, OSError):
                    time.sleep(0.1)
            else:
                raise RuntimeError("Model did not become ready")
            meta["startup_ms"] = round(1000 * (time.perf_counter() - start))
            meta["context"] = call(port, key, "/props")["default_generation_settings"]["n_ctx"]
        for raw, case in zip(cases, rendered["cases"], strict=True):
            prompt = peer_prompt(raw) if peer else case["messages"][0]["content"]
            messages = [{"role": "user", "content": prompt}]
            before = time.perf_counter()
            if ollama:
                result = call(port, None, "/api/chat", {
                    "model": "gemma4:e2b", "messages": messages, "stream": False, "think": False,
                    "options": {"temperature": 0, "num_predict": 1024, "num_ctx": 4096}})
                text = result["message"]["content"]
                counts = [result["prompt_eval_count"], result["eval_count"]]
                stop = result.get("done_reason")
            else:
                result = call(port, key, "/v1/chat/completions", {
                    "model": "local", "messages": messages, "max_tokens": 1024, "temperature": 0,
                    "cache_prompt": False, "stream": False, "chat_template_kwargs": {"enable_thinking": False}})
                text = result["choices"][0]["message"]["content"]
                counts = [result["usage"]["prompt_tokens"], result["usage"]["completion_tokens"]]
                stop = result["choices"][0]["finish_reason"]
            ms = round(1000 * (time.perf_counter() - before))
            if not text.strip() or stop != "stop":
                raise RuntimeError(f"Incomplete result for {case['id']}")
            meta["trials"].append(dict(id=case["id"], text=text, tokens=counts, ms=ms,
                                       prompt_sha256=hashlib.sha256(prompt.encode()).hexdigest(), gpu_mib=memory()))
        if ollama:
            meta["context"] = next(m["context_length"] for m in call(port, None, "/api/ps")["models"] if m["name"] == "gemma4:e2b")
    finally:
        if child:
            child.terminate()
            try:
                child.wait(8)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
    return meta


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", required=True)
    parser.add_argument("--route", choices=[*WEIGHTS, "gemma"], required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.out.exists():
        parser.error("Use a new output file.")
    sample = Path(__file__).resolve().parents[1] / "docs" / "index-examples.json"
    rendered = json.loads(subprocess.check_output([args.translator, "eval", "index-prompt", "--file", str(sample), "--json"]))
    report = run(args.route, json.loads(sample.read_text(encoding="utf8")), rendered)
    with args.out.open("x", encoding="utf8") as stream:
        json.dump(report, stream, ensure_ascii=False, indent=2)
    print(args.route, len(report["trials"]), "complete")
