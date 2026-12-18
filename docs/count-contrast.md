# Which example would change the answer?

A child carries one cup and you hear *lem*. The same child carries two cups and you hear *lem-ta*. Have you learned a plural? The same two observations also fit an ending that means *exactly two*. The distinction matters when someone asks for three cups.

[The fieldwork example](field-and-translation-methods.md#how-a-field-linguist-learns-what-a-form-means) adds a second actor and a second trip. Only the example with two cups has the marker. Run that example without a model.

```sh
translator first-contact contrast
translator first-contact contrast docs/eval/cups.json --json
```

Both commands use the same observations. The proposed next demonstration is **one actor carrying three cups once**. Under the six rules tested, a marked answer supports more than one object. A plain answer supports exactly two objects. A refusal leaves both possibilities open.

## Try a change

Copy [cups.json](eval/cups.json) to a working file. Add a comma after the last observation and append this row inside the observations array.

```json
{"partner":"A","scene":{"objects":3,"actors":1,"trips":1},"reply":"marked"}
```

Change the prediction to four objects, one actor and two trips. Run `translator first-contact contrast working.json --json` each time. The command only reads the study. Keep earlier versions if you change an observation.

| Reply for the three-cup demonstration | Remaining rules | Predicted marker on four objects |
| --- | --- | --- |
| `marked` | More than one object | Yes |
| `plain` | Exactly two objects | No |
| `declined` | Both | Withheld |
| Add incompatible marked and plain observations for the same scene | None | Withheld. Inspect the evidence. |

Switch the top-level partner to B without changing the rows. The answer returns to insufficient evidence. Rows are numbered from one within the original array. `evidence_rows` lists the answers used for this partner. `declined_rows` lists skipped scenes, which the program avoids proposing again. A null proposal means there is no further useful, unasked scene in this small inventory. A null prediction means no target was supplied or the evidence does not support an answer.

Use a separate study per marker. The label records the observer’s choice of what to track. The observer explicitly marks each reply as containing the marker, lacking it or declined. The command does not infer boundaries, listen to a recording or promote a rule to translation memory. Each count must be 1 to 255. Keep the file within 1 MiB and 4,096 rows. [First Contact sessions](first-contact.md) remain separate from these small read-only studies.

## What the test establishes

The six rules ask whether the number of objects, actors or trips is two or greater than one. Start with all six. Reject a rule if it contradicts any observed reply from that partner. Predictions require both kinds of reply and agreement among all surviving rules about the requested scene. A candidate is provisional. A speaker could be marking something else entirely.

For the comparison, start with one of everything unmarked and two of everything marked. There are six follow-ups. Change just one count from one to two or three. The adaptive policy prefers the most even split among remaining rules. That maximizes information gain for equally likely rules and error-free answers. A fixed policy chooses three scenes before observing any answers.

The Rust test plays each rule as the hidden answer. It allows up to three follow-ups and checks three unseen combinations of objects, actors and trips after serializing and reopening the study. The combinations are (4, 2, 1), (1, 4, 2) and (2, 1, 4).

| Strategy | Correct | Wrong | Withheld |
| --- | ---: | ---: | ---: |
| Fixed, change each count to two | 12 | 0 | 6 |
| Best of all 20 fixed three-scene sets | 14 | 0 | 4 |
| Choose after each reply | 18 | 0 | 0 |

Four fixed sets gave nine correct, seven gave twelve, and nine gave fourteen. These counts describe a small synthetic problem where the true rule is always in the inventory. A held-out partner, noisy tones, hidden marker boundaries and a rule outside the six choices are harder tests. Track those under [issue #3](https://github.com/pueo-labs/universal-translator/issues/3).

```sh
cargo test --locked -p ut-first-contact contrast
cargo test --locked -p ut-cli --test first_contact_cli_e2e
```

A real informant sometimes answers wrongly. `translator first-contact contrast working.json --tolerate 1` keeps a rule until more than one reply contradicts it. [What that costs and where it fails](first-contact-noise.md).
