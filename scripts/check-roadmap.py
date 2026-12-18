"""Compare delivery sections with the roadmap and optionally a GitHub issue snapshot."""

import argparse
import json
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
REPO = "https://github.com/pueo-labs/universal-translator"
LINK = re.compile(r"\[(Issue )?#(\d+)\]\(" + re.escape(REPO) + r"/issues/(\d+)\)")


def check(roadmap, delivery, issues=None):
    def ids(text):
        for _, label, target in LINK.findall(text):
            if label != target:
                raise ValueError(f"Label #{label} points to #{target}")
            yield int(target)

    planned = set(ids(roadmap))
    sections = {}
    for title, body in re.findall(
        r"^### ([^\n]+)\n(.*?)(?=^#{1,3} |\Z)", delivery, re.M | re.S
    ):
        if not body.lstrip().startswith("[Issue #"):
            continue
        linked = list(ids(body.lstrip().splitlines()[0]))
        if len(linked) != 1 or linked[0] in sections:
            raise ValueError(f"Missing or duplicate primary issue for {title}")
        sections[linked[0]] = re.sub(r"[^\w -]", "", title.lower()).replace(" ", "-")
    if not planned or planned != sections.keys():
        raise ValueError(
            f"Missing delivery sections {sorted(planned - sections.keys())}, "
            f"missing roadmap entries {sorted(sections.keys() - planned)}"
        )

    if issues is not None:
        opened = {row["number"]: row["body"] or "" for row in issues}
        if opened.keys() != planned:
            raise ValueError(
                f"Unmapped open issues {sorted(opened.keys() - planned)}, "
                f"no longer open {sorted(planned - opened.keys())}"
            )
        for number, anchor in sections.items():
            url = f"{REPO}/blob/main/docs/delivery-waves.md#{anchor}"
            if f"]({url})" not in opened[number]:
                raise ValueError(f"Issue #{number} needs a link to {url}")
    return len(planned)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--issues", action="store_true", help="Read open issue JSON from stdin"
    )
    args = parser.parse_args()
    try:
        count = check(
            (ROOT / "ROADMAP.md").read_text(encoding="utf8"),
            (ROOT / "docs/delivery-waves.md").read_text(encoding="utf8"),
            json.loads(sys.stdin.buffer.read().decode("utf-8-sig"))
            if args.issues
            else None,
        )
    except (KeyError, ValueError, TypeError) as error:
        sys.exit(f"Roadmap check failed. {error}")
    scope = " and open GitHub issues" if args.issues else ""
    print(f"Matched {count} issues across the roadmap and delivery sections{scope}.")
