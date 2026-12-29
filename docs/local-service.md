# Run the local service

Use the `translator` binary from the same release as the [bindings](../bindings/README.md). The daemon starts only when requested. The default backend is `fake`, which produces test output. For real translation, choose an installed backend at startup, for example `translator serve --stdio --backend pack:my-model`. Clients can omit the backend or repeat the pinned value.

## Check the installation

```sh
translator serve --self-test --json
translator doctor --json
```

The self-test checks a synthetic translation, detection, health, readiness, replay, timeout and destructive-method refusal. Readiness checks the executable and schema version. Verify weights separately with `translator doctor --verify-models --json`.

## Pick one transport

| Mode | How to connect |
| --- | --- |
| `--stdio` | Send one UTF-8 JSON object per line on stdin. Read one reply per line on stdout. |
| `--ipc /path/to/ut.sock` on Linux or macOS | Use an existing directory owned by the caller with mode 0700. The socket has mode 0600 and is removed on orderly shutdown. Existing paths are never replaced. |
| `--ipc ut-demo` on Windows | Open `\\.\pipe\ut-demo` for reading and writing. Only the current user's SID is granted access. Remote clients are rejected. |
| `--loopback 127.0.0.1:0 --token-env UT_TOKEN` | Set a private token in the server environment first. Read the assigned address from the startup JSON and send `Authorization: Bearer <value>` on each HTTP request. |

The native transports take **one request per connection**. Wait for the JSON listening banner, send a line, read a line, then close. The following example uses only Python's standard library. Start the server separately. On Unix, create a private directory with `mkdir -m 700 private` and start `translator serve --ipc private/ut.sock`. On Windows start `translator serve --ipc ut-demo`.

```python
import json
import os
import socket

request = {"jsonrpc": "2.0", "id": 1, "method": "detect",
           "params": {"text": "Der Zug fährt von Gleis vier ab."}}
data = (json.dumps(request) + "\n").encode("utf-8")
if os.name == "nt":
    with open(r"\\.\pipe\ut-demo", "r+b", buffering=0) as pipe:
        pipe.write(data)
        reply = pipe.readline()
else:
    with socket.socket(socket.AF_UNIX) as client:
        client.connect("private/ut.sock")
        client.sendall(data)
        with client.makefile("rb") as stream:
            reply = stream.readline()
print(json.loads(reply))
```

Stdio and native IPC process requests serially. A stalled client can delay other calls, especially on Windows pipes. Loopback HTTP has a bounded queue and defaults to one execution slot. Use trusted local clients. The HTTP token is optional, so omit it only on a trusted host. No TLS is provided. Do not forward the port. Use `--max-requests N` for finite runs.

## Requests and retries

```json
{"jsonrpc":"2.0","id":"turn-2","method":"translate.text","project_id":"demo","idempotency_key":"draft-1","deadline_ms":30000,"params":{"from":"en","to":"de","text":"The train leaves at 09:30."}}
```

- Methods are `version`, `healthz`, `readyz`, `detect`, `discover.text`, `translate.text`, `langpack.verify`, `conllu.inspect` and `request.cancel`. HTTP exposes GET `/healthz`, `/readyz`, `/v1/openapi.json` and POST `/v1/rpc`.
- Send an object with a string, integer or null ID. The input limit is 64 KiB excluding line endings. Inspect either `result` or `error.status` in the [reply](../schemas/v1/service-envelope.schema.json).
- Successful calls with a key are cached in memory for up to 256 entries. The same project, method, key and parameters return the cached result with the new request ID. Changing parameters produces `IDEMPOTENCY_CONFLICT`. A restart clears this cache. Separate processes are needed for mutually untrusted users.
- Deadlines are relative to dispatch. Translation workers observe cancellation cooperatively. A non-interruptible computation can finish after its deadline, in which case the response reports `DEADLINE_EXCEEDED`. Time spent waiting for a connection is outside this budget.
- Optional `--otel-jsonl <file>` logs method, project ID, duration and status locally. Keep sensitive data out of identifiers. `--ephemeral` rejects tracing. External model runtimes can have their own storage policies.

## Parallel work and cancellation

Set a token in your environment, then start the local server. The listening banner reports the port, execution slots and input limit.

```sh
translator serve --loopback 127.0.0.1:0 --token-env UT_TOKEN --workers 2 --max-input-bytes 8192
```

`--workers` accepts 1 to 16 for loopback only. Choose a count your model and machine can sustain. Each translation may start a separate worker. The server keeps one additional connection handler for control traffic and a bounded queue. A request has five seconds to finish sending its HTTP headers and body once a handler starts reading.

Use the same bearer token on every call. Send this request on a second connection to cancel the example above while it is running. The top-level project, original method and original key must match. Only keyed work can be cancelled this way.

```json
{"jsonrpc":"2.0","id":"stop-2","method":"request.cancel","project_id":"demo","params":{"method":"translate.text","idempotency_key":"draft-1"}}
```

`cancel_requested` is true if an active request matched. The original response reports `CANCELLED` when the worker returns, or `DEADLINE_EXCEEDED` if its deadline has expired. Finished results are unaffected. A project name provides no access control. Use separate processes for separate trust boundaries.

| Response | Client action |
| --- | --- |
| `IN_PROGRESS` | An identical keyed request is running. Retry later with the same key. |
| `IDEMPOTENCY_CONFLICT` | The key names a different request in this project and method. Check the parameters. |
| `OVERLOAD` or HTTP 503 | Execution slots or the connection queue are full. Back off before retrying. |
| `BUDGET_EXHAUSTED` | Reduce the UTF-8 size of the compact JSON params object. The operator limit applies across transports and defaults to 65,536 bytes. The 64 KiB frame limit also includes the envelope. |
| `CANCELLED` | The result was discarded. Cancelled calls do not occupy the replay cache. |

The control request bypasses the execution and params limits, while authentication, framing and deadline checks still apply. These limits do not cap memory consumption or model tokens.

## Check contract changes

The [OpenAPI file](../schemas/v1/openapi-local-v1.json) embeds its response schemas so clients can load it offline. CI compares those components with the standalone schemas and checks live responses. Run `python -I -B scripts/check_contracts.py` to compare the full v1 contract set with the [reviewed baseline](../schemas/v1/contracts.lock.json).

The comparison ignores JSON whitespace, object key order and the OpenAPI release version. It flags additions, removals and edits, including compatible changes. Review the JSON diff for effects on existing clients. Keep breaking changes in a new version. For a reviewed compatible edit, inspect `python -I -B scripts/check_contracts.py --print-lock` and commit the corresponding baseline changes with the schemas and compatibility tests.

## Record a run

```sh
translator manifest create source.txt --out translated.txt --manifest run.json --seed 42 --model-file weights.gguf --langpack pack.json --receipt-file receipt.json
```

Only the source and destination manifest paths are required. The [manifest](../schemas/v1/run-manifest.schema.json) hashes the running binary and the supplied files. The model is streamed so large weights fit. Other files are capped at 128 MiB each. The seed and artifact choices are supplied by the caller. This command records evidence after a run and cannot prove which files the worker used. It refuses existing manifest paths.

Verify a recorded manifest offline against local artifacts and the current executable:

```sh
translator manifest verify run.json --source source.txt --out translated.txt --model-file weights.gguf --langpack pack.json --receipt-file receipt.json --check-binary --json
```

Verification validates the `ut-run-manifest.v1` contract fields, recomputes streaming SHA-256 digests for each supplied file, refuses symlinks and non-regular files, and fails closed on any digest, size, count or schema mismatch. Declared digests whose files are not supplied on the command line are reported separately as unverified declared artifacts rather than claimed verified.

Run `python -I -B scripts/verify_schemas.py --translator bin/translator --lib lib/libut_ffi.so` from an extracted Linux archive, substituting the platform filenames on macOS and Windows. The script exercises the contract fields used by this release on live responses, including offline fixtures. It implements the schema keywords used by its checks. For the HTTP interface see the [OpenAPI document](../schemas/v1/openapi-local-v1.json).
