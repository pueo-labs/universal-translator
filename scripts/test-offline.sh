#!/usr/bin/env bash
set -euo pipefail
BIN=$(realpath "$1")
WORKDIR=$(mktemp -d)
trap 'rm -rf "$WORKDIR"' EXIT
export UT_DB_PATH="$WORKDIR/jobs.utdb" UT_MODEL_DIR="$WORKDIR/models"
CASES=$(realpath "$(dirname "$0")/../docs/index-examples.json")
SUITE=$(realpath "$(dirname "$0")/evaluate.py")
TWINS=$(realpath "$(dirname "$0")/../docs/eval")
export BIN WORKDIR CASES SUITE TWINS
if unshare -rn true 2>/dev/null; then
  UNSHARE=(unshare -rn)
else
  UNSHARE=(sudo -n unshare -n -- sudo -u "$USER")
fi
"${UNSHARE[@]}" env "BIN=$BIN" "WORKDIR=$WORKDIR" "CASES=$CASES" "SUITE=$SUITE" "TWINS=$TWINS" "UT_DB_PATH=$UT_DB_PATH" "UT_MODEL_DIR=$UT_MODEL_DIR" bash -euo pipefail <<'OFFLINE'
"$BIN" --version
python3 -B "$SUITE" --translator "$BIN" --out "$WORKDIR/challenge"
"$BIN" doctor --json > "$WORKDIR/doctor.json"
"$BIN" fixtures generate "$WORKDIR"
"$BIN" preset init "$WORKDIR/demo.ut-preset.json" --from en --to de --formality formal --glossary "$WORKDIR/glossary.csv" --json > /dev/null
"$BIN" preset validate "$WORKDIR/demo.ut-preset.json" --json > /dev/null
"$BIN" completions bash > /dev/null
"$BIN" inspect "$WORKDIR/quarterly-plan.docx" --json > "$WORKDIR/inspect.json"
"$BIN" translate "$WORKDIR/quarterly-plan.docx" --from auto --to de --backend fake --db "$WORKDIR/jobs.utdb" --receipt --json > "$WORKDIR/receipt.json"
"$BIN" eval index-prompt --file "$CASES" --json > "$WORKDIR/index.json"
"$BIN" eval run --backend fake:glossary --compare fake --json > "$WORKDIR/eval.json"
"$BIN" eval checks --file "$TWINS/twins-dev.json" --baseline "$TWINS/twins-dev-baseline.json" --json > "$WORKDIR/twins-dev.json"
"$BIN" eval checks --file "$TWINS/twins-sealed.json" --baseline "$TWINS/twins-sealed-baseline.json" --json > "$WORKDIR/twins-sealed.json"
"$BIN" first-contact benchmark --seeds 20 --budget 10 --json > "$WORKDIR/fc.json"
grep -q '"network_egress": "denied"' "$WORKDIR/doctor.json"
grep -q '"network_egress": "denied"' "$WORKDIR/receipt.json"
"$BIN" eval quick --text "Review the files." --backend fake --to de --json > "$WORKDIR/quick.json"
"$BIN" replay "$WORKDIR/turns.json" --file "$WORKDIR/interview-sample.wav" --from en --to de --backend fake --json > "$WORKDIR/replay.json"
python3 - "$WORKDIR" <<'PY'
import json, pathlib, sys
root=pathlib.Path(sys.argv[1])
def read(file):
    return json.loads((root/file).read_text())
assert read("receipt.json")["status"] == "partial"
# Only loopback exists in this namespace, so isolation is observed, not just declared.
assert read("eval.json")["scorecard_a"]["offline_zero_egress_verified"] is True
assert read("eval.json")["scorecard_a"]["network_egress_policy"] == "denied"
for split in ("dev", "sealed"):
    assert read(f"twins-{split}.json")["baseline_differences"] == []
assert [s["timing"]["reused"] for s in read("quick.json")["samples"]] == [False, True, False]
assert read("replay.json")["blocks"][2]["status"] == "inaudible"
PY
echo "Network namespace denied external routes during the synthetic CLI checks."
OFFLINE
