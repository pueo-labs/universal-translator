"""Which observed form helps predict a Finnish plural? See docs/field-experiments.md."""

import argparse
from collections import Counter, defaultdict
from hashlib import sha256
import json
from pathlib import Path
import runpy
import tempfile

# Load our sibling in isolated Python, without adding the working directory to sys.path.
base = runpy.run_path(str(Path(__file__).resolve().with_name("heldout.py")))
require = base["require"]
BLOCKS, TEACH, QUIZ = 8, 192, 64
SIZE = BLOCKS * (TEACH + QUIZ)
OFFSETS = (0, 8192, 16384)
GENITIVE = "N;GEN;SG"


def columns(corpus, nouns):
    observed = defaultdict(lambda: defaultdict(set))
    for lemma, word, tag in base["verified_rows"]("fin", corpus):
        if lemma in nouns and tag.startswith("N;") and tag.endswith(";SG"):
            observed[tag][lemma].add(word)
    return {
        tag: {
            lemma: word
            for lemma, values in groups.items()
            if len(values) == 1
            for word in values
            if word.isalpha() and word.islower() and len(word) <= 48
        }
        for tag, groups in observed.items()
    }


def predict(exe, examples, forms):
    if not forms:
        return []
    study = dict(
        schema_version=1,
        adaptive=True,
        examples=base["pairs"](examples),
        queries="\n".join(forms),
    )
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "blind.json"
        base["save"](path, study)
        answers = base["predict"](exe, "adaptive", path)["predictions"]
    require([p["form"] for p in answers] == forms, "Missing or reordered prediction")
    require(all(p["expected"] is None for p in answers), "Reference leaked to learner")
    return [p["proposed"] for p in answers]


def infer(exe, train, forms):
    # Keep missing, repeated or already seen inputs in the denominator as abstentions.
    seen = {v for pair in train for v in pair}
    counts = Counter(forms)
    valid = [x for x in forms if x and x not in seen and counts[x] == 1]
    # predict checks that the CLI returned exactly these forms in order.
    answers = dict(zip(valid, predict(exe, train, valid)))
    return [answers.get(x) for x in forms]


def score(predictions, targets):
    require(len(predictions) == len(targets), "Unpaired prediction or target")
    counts = dict(matched=0, different=0, withheld=0)
    for answer, target in zip(predictions, targets):
        counts[
            "withheld"
            if answer is None
            else "matched"
            if answer == target
            else "different"
        ] += 1
    return counts


def blocks(sample):
    require(len(sample) == SIZE, "Incomplete experiment")
    for i in range(BLOCKS):
        start = BLOCKS * TEACH + i * QUIZ
        test = sample[start : start + QUIZ]
        yield (
            sample[i * TEACH : (i + 1) * TEACH],
            [x for x, _ in test],
            [y for _, y in test],
        )


def evaluate_column(exe, sample, column):
    predictions, refs = [], []
    for train, words, targets in blocks(sample):
        examples = [(column[x], y) for x, y in train if x in column]
        predictions.extend(infer(exe, examples, [column.get(x) for x in words]))
        refs.extend(targets)
    return score(predictions, refs)


def select(exe, development, candidates):
    # Include only columns well represented on development nouns. Ignore test coverage.
    scores = {
        tag: evaluate_column(exe, development, forms)
        for tag, forms in sorted(candidates.items())
        if sum(x in forms for x, _ in development) >= BLOCKS * TEACH
    }
    require(scores, "No eligible columns")
    best = min(
        scores,
        key=lambda t: (
            -scores[t]["matched"],
            scores[t]["different"],
            sha256(("field|" + t).encode()).digest(),
        ),
    )
    return best, scores


def diagnose(exe, sample, aux):
    predictions = defaultdict(list)
    refs = []
    for train, words, targets in blocks(sample):
        refs.extend(targets)
        direct = infer(exe, train, words)
        predictions["lemma"].extend(direct)
        endings = Counter(y[len(x) :] for x, y in train if y.startswith(x))
        require(endings, "No baseline suffix")
        suffix = endings.most_common(1)[0][0]
        predictions["append"].extend(x + suffix for x in words)

        pairs = [(aux[x], y) for x, y in train]
        observed = [aux[x] for x in words]
        require(
            all(x != y for x, y in zip(observed, targets)), "Identical input and target"
        )
        predictions["observed"].extend(infer(exe, pairs, observed))
        predictions["rotated"].extend(infer(exe, pairs, observed[1:] + observed[:1]))
        guessed = infer(exe, [(x, aux[x]) for x, _ in train], words)
        predictions["guessed"].extend(infer(exe, pairs, guessed))

        # Send exactly half of the extra observations for each policy.
        order = list(range(QUIZ))
        priority = sorted(order, key=lambda i: direct[i] is not None)
        for name, indices in [("in_order", order), ("unanswered_first", priority)]:
            selected = indices[: QUIZ // 2]
            extra = infer(exe, pairs, [observed[i] for i in selected])
            updated = direct.copy()
            for i, value in zip(selected, extra):
                if value is not None:
                    updated[i] = value
            predictions[name].extend(updated)
    return {k: score(v, refs) for k, v in predictions.items()}


def study(exe, corpus):
    rows = base["eligible"]("fin", corpus)
    samples = [rows[i : i + SIZE] for i in OFFSETS]
    words = {x for sample in samples for x, _ in sample}
    require(len(words) == len(OFFSETS) * SIZE, "Overlapping or missing nouns")
    forms = columns(corpus, words)
    best, scores = select(exe, samples[0], forms)
    require(
        words <= forms[GENITIVE].keys(), "Missing genitive for controlled comparison"
    )
    return dict(
        source=base["manifest"]["fin"][0],
        license="https://creativecommons.org/licenses/by-sa/3.0/",
        translator_sha256=sha256(exe.read_bytes()).hexdigest(),
        development=scores,
        selected=best,
        confirmation=evaluate_column(exe, samples[-1], forms[best]),
        genitive_trials={
            str(i): diagnose(exe, s, forms[GENITIVE]) for i, s in zip(OFFSETS, samples)
        },
    )


def self_test(exe):
    # One artificial paradigm, unseen words, a misleading rotation and no corpus.
    def word(n):
        return "k" + "".join(chr(97 + n // (26**i) % 26) for i in range(3))

    rows = [(word(i), word(i) + "t") for i in range(SIZE)]
    aux = {x: x + "n" for x, _ in rows}
    missing = dict(list(aux.items())[: BLOCKS * TEACH])
    best, scores = select(exe, rows, {"full": aux, "partial": missing})
    require(best == "full" and scores["partial"]["withheld"] == BLOCKS * QUIZ, scores)
    trials = diagnose(exe, rows, aux)
    for name, result in trials.items():
        metric = "different" if name == "rotated" else "matched"
        require(result[metric] == BLOCKS * QUIZ, (name, result))
    require(
        infer(exe, rows[:1], [None, "test", "test", rows[0][0]]) == [None] * 4,
        "Repeated, missing or training input counted",
    )
    print("Form selection and controls passed on generated nouns.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument(
        "--corpus", type=Path, help="Directory with pinned fin.1 and fin.2"
    )
    mode.add_argument("--self-test", action="store_true", help="Use generated forms")
    args = parser.parse_args()
    exe = args.translator.resolve(strict=True)
    if args.self_test:
        self_test(exe)
    else:
        print(json.dumps(study(exe, args.corpus), indent=2))


if __name__ == "__main__":
    main()
