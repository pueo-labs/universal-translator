"""Compare what a sentence states with what its translation states.

A local model lists the facts in the source and, separately, in the candidate.
It never sees both. Plain code then compares the two lists. Extraction needs a
local Ollama server. Scoring and the self-test need no model and no network.
"""

from pathlib import Path
import argparse
import hashlib
import http.client
import json
import re
import sys
import unicodedata

ACTIONS = (
    "pay owe give receive send bring take buy sell lend borrow leave arrive go come "
    "meet call sign open close start end have need want see find lose keep wait other"
).split()
FORCES = ("statement", "allowed", "forbidden", "possible", "required")
PROMPT = (
    "List what the sentence states. Do not translate it and do not add anything.\n"
    "- One entry for each action or state.\n"
    '- "who" does the action. "to_whom" is a person who receives it, never a thing. Write the '
    "names of people and places in Latin letters, without titles or honorifics.\n"
    '- "action" is the closest word in the allowed list.\n'
    '- "amount" is a quantity or sum of money in digits. A clock time is never an amount.\n'
    '- "time" is a clock time as HH:MM.\n'
    '- "place" is a named town or city only.\n'
    '- "negated" is true when the sentence says the action does not or did not happen.\n'
    '- "only" is true when a word meaning only or just limits the amount.\n'
    '- "force" is "statement" for anything that simply happens or does not happen. It is '
    '"forbidden" only for rules such as may not or must not, "allowed" for may or is allowed '
    'to, "possible" for might or perhaps, "required" for must.\n'
    '- Use "" for anything the sentence does not say.\n'
    "Examples:\n"
    'Tom did not close the gate. -> {"facts":[{"who":"Tom","action":"close","to_whom":"",'
    '"amount":"","time":"","place":"","negated":true,"only":false,"force":"statement"}]}\n'
    'トムさんはアンさんに5ドルだけ送った。 -> {"facts":[{"who":"Tom","action":"send","to_whom":"Ann",'
    '"amount":"5 dollars","time":"","place":"","negated":false,"only":true,"force":"statement"}]}\n'
    'Der Flug nach Oslo darf nicht um 07:15 starten. -> {"facts":[{"who":"flight","action":"start",'
    '"to_whom":"","amount":"","time":"07:15","place":"Oslo","negated":false,"only":false,'
    '"force":"forbidden"}]}\n'
    "Language: {lang}\nSentence: {text}"
)
TEXT = {"type": "string"}
SCHEMA = {
    "type": "object",
    "required": ["facts"],
    "properties": {
        "facts": {
            "type": "array",
            "items": {
                "type": "object",
                "required": [
                    "who", "action", "to_whom", "amount", "time", "place", "negated", "only",
                    "force",
                ],
                "properties": {
                    "who": TEXT,
                    "action": {"type": "string", "enum": ACTIONS},
                    "to_whom": TEXT,
                    "amount": TEXT,
                    "time": TEXT,
                    "place": TEXT,
                    "negated": {"type": "boolean"},
                    "only": {"type": "boolean"},
                    "force": {"type": "string", "enum": list(FORCES)},
                },
            },
        }
    },
}
PROMPT_ID = hashlib.sha256((PROMPT + json.dumps(SCHEMA)).encode()).hexdigest()[:12]
LANGUAGES = {
    "en": "English",
    "de": "German",
    "fr": "French",
    "es": "Spanish",
    "it": "Italian",
    "pt": "Portuguese",
    "nl": "Dutch",
    "ja": "Japanese",
}
ARTICLES = {"the", "a", "an", "der", "die", "das", "le", "la", "el", "il", "o", "de", "het"}


def key(lang, text):
    return hashlib.sha256(f"{PROMPT_ID}\0{lang}\0{text}".encode()).hexdigest()[:24]


def name(value):
    """A comparable personal or place name, or '' for a common noun."""
    if not isinstance(value, str):
        return ""
    words = [w for w in re.split(r"[^\w]+", unicodedata.normalize("NFKC", value)) if w]
    if not words or words[0].lower() in ARTICLES or not words[0][0].isupper():
        return ""
    folded = "".join(c for c in unicodedata.normalize("NFD", words[0].lower()) if c.isalpha())
    # Katakana cannot tell l from r, so a romanized name may use either.
    return folded.replace("l", "r")


def digits(value):
    return tuple(re.findall(r"\d+(?:[.,:]\d+)?", value if isinstance(value, str) else ""))


def claims(reading):
    """Order-free typed claims. A common-noun subject becomes a wildcard."""
    out = set()
    facts = reading.get("facts") if isinstance(reading, dict) else None
    for fact in facts if isinstance(facts, list) else []:
        if not isinstance(fact, dict):
            continue
        who, whom = name(fact.get("who")), name(fact.get("to_whom"))
        action = fact.get("action") if fact.get("action") in ACTIONS else "other"
        if who and whom:
            out.add(("role", who, whom))
        for amount in digits(fact.get("amount")):
            if ":" not in amount and amount not in digits(fact.get("time")):
                out.add(("amount", who, amount))
        for time in digits(fact.get("time")):
            out.add(("time", action, time))
        if name(fact.get("place")):
            out.add(("place", name(fact.get("place")), bool(fact.get("negated"))))
        elif fact.get("negated") is True:
            out.add(("negated", who))
        if fact.get("only") is True:
            out.add(("only", who))
        force = fact.get("force")
        if force in FORCES and force != "statement":
            out.add(("force", who, force))
    return out


def compare(source, candidate):
    """Kinds of claim that one side makes and the other does not."""
    a, b = claims(source), claims(candidate)
    return sorted({c[0] for c in a ^ b})


def ask(model, lang, text):
    body = json.dumps(
        {
            "model": model,
            "stream": False,
            "format": SCHEMA,
            "think": False,
            # CPU only, so a run cannot take memory from another job on the GPU.
            "options": {"temperature": 0, "seed": 7, "num_gpu": 0, "num_ctx": 2048},
            "messages": [
                {
                    "role": "user",
                    "content": PROMPT.replace("{lang}", LANGUAGES[lang]).replace("{text}", text),
                }
            ],
        }
    )
    conn = http.client.HTTPConnection("127.0.0.1", 11434, timeout=600)
    try:
        conn.request("POST", "/api/chat", body, {"Content-Type": "application/json"})
        reply = json.loads(conn.getresponse().read(1 << 20))
    finally:
        conn.close()
    try:
        return json.loads(reply["message"]["content"])
    except (KeyError, TypeError, ValueError):
        return {"facts": None}


def load_cases(path, targets):
    cases = json.loads(path.read_text(encoding="utf-8"))["cases"]
    return [c for c in cases if not targets or c["to"] in targets]


def extract(args):
    cases = load_cases(args.cases, args.targets)
    record = {"schema": 1, "model": args.model, "prompt": PROMPT_ID, "readings": {}}
    if args.record.exists():
        previous = json.loads(args.record.read_text(encoding="utf-8"))
        if (previous.get("model"), previous.get("prompt")) == (args.model, PROMPT_ID):
            record = previous
    wanted = {}
    for case in cases:
        wanted[key(case["from"], case["source"])] = (case["from"], case["source"])
        for kind in ("good", "harmful", "harmless"):
            wanted[key(case["to"], case[kind])] = (case["to"], case[kind])
    todo = [k for k in wanted if k not in record["readings"]]
    for done, k in enumerate(todo, 1):
        record["readings"][k] = ask(args.model, *wanted[k])
        if done % 20 == 0 or done == len(todo):
            args.record.write_text(
                json.dumps(record, ensure_ascii=False, indent=1, sort_keys=True) + "\n",
                encoding="utf-8",
                newline="\n",
            )
            print(f"{done}/{len(todo)}", file=sys.stderr, flush=True)
    return 0


def score(args):
    cases = load_cases(args.cases, args.targets)
    readings = json.loads(args.record.read_text(encoding="utf-8"))["readings"]
    report, missing = {}, 0
    for case in cases:
        row = report.setdefault(
            case["phenomenon"],
            {"cases": 0, "caught": 0, "alarm_on_correct": 0, "alarm_on_reworded": 0},
        )
        source = readings.get(key(case["from"], case["source"]))
        sides = {
            kind: readings.get(key(case["to"], case[kind]))
            for kind in ("good", "harmful", "harmless")
        }
        if source is None or None in sides.values():
            missing += 1
            continue
        row["cases"] += 1
        row["caught"] += bool(compare(source, sides["harmful"]))
        row["alarm_on_correct"] += bool(compare(source, sides["good"]))
        row["alarm_on_reworded"] += bool(compare(source, sides["harmless"]))
        if args.show and (
            not compare(source, sides["harmful"])
            or compare(source, sides["good"])
            or compare(source, sides["harmless"])
        ):
            print(
                case["id"],
                {kind: compare(source, reading) for kind, reading in sides.items()},
                file=sys.stderr,
            )
    total = {
        field: sum(row[field] for row in report.values())
        for field in ("cases", "caught", "alarm_on_correct", "alarm_on_reworded")
    }
    print(json.dumps({"missing": missing, "total": total, "by_phenomenon": report}, indent=1))
    return 0


def self_test():
    def fact(**slots):
        return {"facts": [slots]}

    paid = fact(who="Mara", action="pay", to_whom="Nora", amount="40 euros")
    assert compare(paid, fact(who="Mara", action="give", to_whom="Nora", amount="40 Euro")) == []
    assert compare(paid, fact(who="Nora", action="pay", to_whom="Mara", amount="40 Euro")) == [
        "amount",
        "role",
    ]
    # Katakana romanization, an accent and a title do not create a difference.
    assert name("Nola") == name("Nora") == name("Nóra")
    assert name("the train") == name("der Zug") == "" and name(None) == ""
    times = {
        "facts": [{"action": "leave", "time": "09:30"}, {"action": "arrive", "time": "14:05"}]
    }
    swapped = {
        "facts": [{"action": "arrive", "time": "09:30"}, {"action": "leave", "time": "14:05"}]
    }
    reordered = {"facts": list(reversed(times["facts"]))}
    assert compare(times, swapped) == ["time"] and compare(times, reordered) == []
    may_not = fact(who="Mara", action="open", force="forbidden")
    assert compare(may_not, fact(who="Mara", action="open", negated=True, force="possible")) == [
        "force",
        "negated",
    ]
    assert compare(fact(who="Mara", only=True, amount="4"), fact(who="Mara", amount="4")) == ["only"]
    assert compare(fact(place="Lyon"), fact(place="Bonn")) == ["place"]
    # A malformed reading has no claims. It differs from any reading that has one.
    assert claims({"facts": None}) == set() and claims("x") == set()
    assert compare(paid, {"facts": [7]}) == ["amount", "role"]
    assert key("de", "a") != key("fr", "a") and len(key("de", "a")) == 24
    print("Typed comparison, name folding and malformed readings passed.")
    return 0


def main():
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--extract", action="store_true", help="read with a local model")
    parser.add_argument("--cases", type=Path)
    parser.add_argument("--record", type=Path)
    parser.add_argument("--model", default="gemma4:e2b")
    parser.add_argument("--targets", type=lambda s: set(s.split(",")), default=set())
    parser.add_argument("--show", action="store_true", help="list the cases that went wrong")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if not args.cases or not args.record:
        parser.error("--cases and --record are required")
    return extract(args) if args.extract else score(args)


if __name__ == "__main__":
    sys.exit(main())
