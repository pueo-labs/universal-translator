"""Static, offline summary. Display no input text or model responses."""

from html import escape

STYLE = """
:root{color-scheme:light dark;--page:#fafafa;--ink:#232325;--muted:#60626a;--line:#dbdce2;--accent:#395cbe;--panel:white;--bad:#ad421c}
@media(prefers-color-scheme:dark){:root{--page:#19191a;--ink:#f4f4f5;--muted:#bebec7;--line:#3d3d45;--accent:#9db3ff;--panel:#222225;--bad:#ffb584}}
*{box-sizing:border-box}
body{margin:0 auto;padding:4vh 5%;max-width:980px;color:var(--ink);background:var(--page);font:16px/1.55 system-ui,sans-serif;font-variant-numeric:tabular-nums}
h1,h2,p{margin:0 0 .6em}h1{font-size:clamp(26px,4vw,36px);line-height:1.2;letter-spacing:-.035em}h2{font-size:20px}
header,footer{padding:18px 0}header div{display:flex;justify-content:space-between;gap:12px;margin-bottom:20px;flex-wrap:wrap}
section{border:1px solid var(--line);border-radius:16px;margin:14px 0;padding:clamp(16px,3vw,28px);background:var(--panel)}
section>*:last-child{margin-bottom:0}
p,footer,small{color:var(--muted)}strong,a{color:var(--accent)}a{text-underline-offset:3px}a:focus-visible{outline:2px solid var(--accent)}
.fail{color:var(--bad)}.scroll{overflow:auto}
table{border-collapse:collapse;width:100%;margin:12px 0}
th,td{text-align:right;padding:9px 5px;border-bottom:1px solid var(--line);white-space:nowrap}
th:first-child,td:first-child{text-align:left;padding-left:0}th{color:var(--muted);font-weight:500}
tr:last-child td{border-bottom:none}
progress{display:block;width:100%;height:10px;accent-color:var(--accent);margin:0 0 15px}
code{overflow-wrap:anywhere;white-space:pre-wrap}
@media print{section{break-inside:avoid}}
"""


def table(head, rows):
    cols = "".join(f"<th scope=col>{escape(h)}</th>" for h in head)
    lines = "".join(
        "<tr>" + "".join(f"<td>{escape(str(v))}</td>" for v in row) + "</tr>"
        for row in rows
    )
    return f"<div class=scroll><table><thead><tr>{cols}</tr></thead><tbody>{lines}</tbody></table></div>"


def report(run):
    success = run["state"] == "pass"
    status = "All checks passed" if success else "Check failed"
    title = "Language experiments"
    seed, count = int(run["seed"]), int(run["count"])
    html = [
        f"""<!doctype html><html lang=en><meta charset=utf-8>
<meta name=viewport content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>{title} · {seed}</title><style>{STYLE}</style>
<header><div><b>Universal Translator</b><strong class="{"ok" if success else "fail"}">{status}</strong></div>
<h1>{title}</h1><p>Seed {seed} · {count:,} trials · {float(run["seconds"]):.1f} s · Local CPU</p></header>"""
    ]
    if not success:
        html.append(f"""<section><h2>Stopped during {escape(str(run["phase"]))}</h2>
<p>Check the log in this folder. Replay from the extracted preview with these options.</p>
<code>--seed {seed} --count {count}</code></section>""")
    if "fresh" in run:
        score = run["fresh"]
        total = count * 46
        a, b, n = int(score["four"]), int(score["fixed_four"]), int(score["eight"])
        change = run.get("change_at_four")
        baseline = (
            ("First successful comparison" if success else "No comparison")
            if change is None
            else "Unchanged from the previous successful run"
            if change == 0
            else f"{int(change):+,} from the previous successful run"
        )
        html.append("""<section><h2>Do better examples help?</h2>
<p>Text and printed symbols encode the same scenes. Each score counts a scene once.</p>""")
        for label, value in [
            ("Four fixed labels", b),
            ("Four selected labels", a),
            ("Eight selected labels", n),
        ]:
            html.append(
                f'<label>{label} · {value:,} of {total:,}<progress max="{total}" value="{value}"></progress></label>'
            )
        html.append(f"""<p>{a - b:+,} correct scenes with selected examples at the same four-label budget.
The learner withheld {int(score["controls"]):,} damaged or unknown inputs at eight labels.</p>
<small>Fixed 48-language regression set · {int(run["fixed"]["four"]):,} at four labels · {baseline}</small>
<p><a href="fresh/page.png">View the first symbol sheet</a> · <a href="fresh/scores.json">Scores</a></p></section>""")
    if "patterns" in run:
        study = run["patterns"]
        html.append(f"""<section><h2>When does a rule break?</h2>
<p>The native learner matched {int(study["predictions"]):,} generated word forms and withheld
{int(study["controls_withheld"]):,} damaged inputs. The separate Swahili example shows why a rule can still fail.</p>""")
        names = ["Two pairs", "Counterexample added", "Second group supported"]
        html.append(
            table(
                ["Swahili plurals", "Correct", "Wrong", "Withheld"],
                [[name, *row] for name, row in zip(names, study["swahili"])],
            )
        )
        html.append(
            "<p>Training words leave the score. Open <code>patterns/sample-study.json</code> in Discover → Word patterns to inspect a generated case.</p></section>"
        )
    if "documents" in run:
        names = {
            "unlabeled": "Text alone",
            "notes": "Glossary and grammar",
            "parallels": "Aligned examples",
            "misleading": "Conflicting example",
            "restored": "After undo",
        }
        rows = [(label, run["documents"][k]) for k, label in names.items()]
        html.append(
            "<section><h2>Which readings survive a conflict?</h2><p>Three unseen documents. The test also checks the exact line behind each proposed reading.</p>"
        )
        html.append(
            table(
                ["Evidence", "Correct", "Wrong", "Withheld"],
                [[name, r["correct"], r["wrong"], r["withheld"]] for name, r in rows],
            )
        )
        html.append(
            '<p><a href="documents/packet.json">Source packet and retraction history</a></p></section>'
        )
    html.append(f"""<footer>These checks measure restricted patterns and cited transfers. They do not establish the meaning of an unknown script.<br>
<a href="run.json">Run record</a> · {escape(str(run.get("cli", "Version unavailable")))}</footer></html>""")
    return "\n".join(html)
