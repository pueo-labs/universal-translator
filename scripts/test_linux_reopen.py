"""Save a synthetic revision in one release container and verify it in another."""

import hashlib
import json
import os
import subprocess
import sys
import zipfile
from pathlib import Path


def main():
    translator = Path("bin/translator").resolve(strict=True)
    profile = Path(sys.argv[1]).resolve(strict=True)
    os.chdir(profile)
    env = dict(os.environ, UT_DB_PATH=str(profile / "cold.utdb"), UT_MODEL_DIR=str(profile / "models"))

    def command(*args):
        result = subprocess.run(
            [translator, *args, "--json"], check=True, stdout=subprocess.PIPE,
            env=env, timeout=60,
        )
        return json.loads(result.stdout)

    data = profile / "revision.json"
    original = profile / "fixtures" / "quarterly-plan.docx"
    if sys.argv[2] == "save":
        subprocess.run([translator, "fixtures", "generate", "fixtures"], check=True, env=env, timeout=60)
        digest = hashlib.sha256(original.read_bytes()).hexdigest()
        receipt = command("translate", original, "--from", "en", "--to", "de",
                          "--out", "translated.docx", "--backend", "fake:expand", "--receipt")
        revision = "rev:" + receipt["job_id"]
        row = command("review", "list", revision)[0]
        command("review", "approve", revision, row["seg_id"], "--text", "Quartalsplan 2026", "--no-tm")
        with data.open("x", encoding="utf-8") as stream:
            json.dump([revision, digest], stream)
    elif sys.argv[2] == "restore":
        revision, digest = json.loads(data.read_text(encoding="utf-8"))
        assert "Quartalsplan 2026" in json.dumps(command("review", "list", revision)[0])
        command("review", "export-doc", revision, "--out", "recovered.docx")
        with zipfile.ZipFile("recovered.docx") as doc:
            assert b"Quartalsplan 2026" in doc.read("word/document.xml")
        assert hashlib.sha256(original.read_bytes()).hexdigest() == digest
        print("Cold reopen preserved the approved title and left the input unchanged.")
    else:
        raise SystemExit("Expected save or restore")


if __name__ == "__main__":
    main()
