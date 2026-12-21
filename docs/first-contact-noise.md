# First Contact: mistaken replies, declined probes and rules outside the list

This note covers the count-marker experiment described in [the cup experiment](count-contrast.md). It does not cover saved First Contact sessions or the word-order learner in [question selection](question-selection.md). That learner already weighs evidence with a slip probability and was not changed.

## What changed

The count-marker analysis starts with six rules. Before this change, one contradicting reply removed a rule.

- **Contradiction counts.** Each rule now keeps a count of the answered observations it contradicts. A rule stays alive while its count is at most `k`. With `k = 0` this is the old behaviour. The existing `analyze` function uses `k = 0` and returns the same report as before.
- **Answer only on agreement.** The new `analyze_tolerant(study, k)` answers a question only when every alive rule gives the same answer and both a marked and a plain reply have been seen. Otherwise it proposes another separating scene or withholds.
- **Declined probes.** A declined reply adds to no count. The declined scene is not proposed again. If the six one-change scenes cannot separate the alive rules any more, `analyze_tolerant` proposes a compound scene with counts from 1 to 4 that still separates them. After three declines it stops proposing scenes. The outcome is then an answer only if the alive rules already agree. Otherwise it is `withheld`.
- **Outside the known rules.** When every listed rule has more than `k` contradictions, the outcome is `outside_known_rules` and no answer is given.
- **Open-world Bayesian experimental design (`analyze_bayesian`, `--bayesian`).** Maintains posterior probabilities across the six listed rules plus an explicit open-world hypothesis `H_other` (`prior = 0.15`, scene-consistent symmetric slip likelihood `epsilon = 0.08`) without requiring the caller to set `k`. It chooses next probes by Expected Information Gain over 19 scenes plus active boundary and compound falsification probes, answering only when predictive probability crosses `0.85` / `0.15` and returning `outside_known_rules` once `outside_rules_prob >= 0.50`.

The code is in [contrast.rs](../crates/ut-first-contact/src/contrast.rs). The measurement is in [noise.rs](../crates/ut-first-contact/src/contrast/noise.rs). `translator first-contact contrast [study.json] --tolerate <k>` or `--bayesian` runs it.

## Measurement

Each session starts empty and follows the proposed scene until none is proposed. A scripted partner answers from a hidden rule. Each session then gets three questions with counts drawn from 1 to 4. Skipped answers count as withheld. There are 600 sessions per row, so 1,800 questions. The seed fixes the hidden rule, the questions and the faulty probes, so each `k` sees the same cases.

- (a) Every reply is correct.
- (b) One of the first three replies is flipped.
- (c) Two of the first three replies are flipped.
- (d) One of the first three probes is declined.
- (e) The hidden rule is not one of the six. It is one of three kinds in one dimension: exactly three, two or four, or more than one while the other counts stay at one.

The last count column is the number of sessions that ended with every listed rule ruled out. In (a) to (d) that is a false alarm. In (e) it is a detection.

Measurement seeds were 9001 to 9600. Development used seeds 5001 to 5200 and one fixed generator seed, 4242, for the comparison with the old analysis. The table is from the first and only run on the measurement seeds. Nothing was changed afterwards except one code comment.

| Condition | k | Correct | Wrong | Withheld | Outside-rules sessions | Sessions | Probes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| (a) no noise | 0 | 1800 | 0 | 0 | 0 | 600 | 2296 |
| (a) no noise | 1 | 1800 | 0 | 0 | 0 | 600 | 3888 |
| (a) no noise | 2 | 1800 | 0 | 0 | 0 | 600 | 5480 |
| (b) one mistaken reply | 0 | 439 | 395 | 966 | 322 | 600 | 1734 |
| (b) one mistaken reply | 1 | 1701 | 0 | 99 | 0 | 600 | 3002 |
| (b) one mistaken reply | 2 | 1701 | 0 | 99 | 0 | 600 | 4594 |
| (c) two mistaken replies | 0 | 288 | 339 | 1173 | 391 | 600 | 1087 |
| (c) two mistaken replies | 1 | 780 | 678 | 342 | 69 | 600 | 2672 |
| (c) two mistaken replies | 2 | 1800 | 0 | 0 | 0 | 600 | 3810 |
| (d) one declined probe | 0 | 1701 | 0 | 99 | 0 | 600 | 2701 |
| (d) one declined probe | 1 | 1701 | 0 | 99 | 0 | 600 | 4278 |
| (d) one declined probe | 2 | 1701 | 0 | 99 | 0 | 600 | 5889 |
| (e) rule outside the list | 0 | 715 | 659 | 426 | 142 | 600 | 2466 |
| (e) rule outside the list | 1 | 715 | 659 | 426 | 142 | 600 | 4271 |
| (e) rule outside the list | 2 | 715 | 659 | 426 | 142 | 600 | 6076 |
| (a) no noise | bayesian | 1800 | 0 | 0 | 0 | 600 | 5087 |
| (b) one mistaken reply | bayesian | 1800 | 0 | 0 | 0 | 600 | 6481 |
| (c) two mistaken replies | bayesian | 1272 | 0 | 528 | 176 | 600 | 5440 |
| (d) one declined probe | bayesian | 1701 | 0 | 99 | 0 | 600 | 5256 |
| (e) rule outside the list | bayesian | 0 | 0 | 1800 | 600 | 600 | 4119 |

## What the numbers show

- **Without specifying `k`, the open-world Bayesian policy produced zero wrong answers across all 9,000 test questions (3,000 sessions) and detected 600 / 600 outside-the-list sessions.** Under one mistaken reply it solved all 1,800 questions (`0` false alarms); under two mistaken replies it abstained on `528 / 1,800` questions (`176` outside-rules triggers) rather than guessing wrong.

- When `k` is at least the number of mistakes, there were no wrong answers and no false alarms. This follows from the design: the true rule never exceeds `k` contradictions, so it stays alive and every answer agrees with it.
- Tolerance costs probes. With clean replies, `k = 1` used 3,888 probes where `k = 0` used 2,296, and `k = 2` used 5,480.
- **A tolerance below the number of mistakes made things worse.** With two mistakes, `k = 1` gave 678 wrong answers. `k = 0` gave 339. The strict analysis more often ended with no rule left, which withholds. Choosing `k` too small is not a safe middle setting.
- At `k = 0`, a session can end before a second mistake is delivered. Row (c) at `k = 0` therefore includes sessions that saw only one mistake.
- The 99 withheld questions in (b) and (d) are 33 sessions. In each, the hidden rule was "more than one object" and the first probe, the one-of-everything scene, was flipped or declined. The learner then saw no trustworthy plain reply, and the analysis requires both kinds of reply before answering. This cause was checked against the seed draws, which give exactly 33 such sessions.
- **A rule outside the list was detected in 142 of 600 sessions, and tolerance did not change that.** Wrong answers stayed at 659. Two of the three kinds were built to match a listed rule on one-change scenes, so no detection was expected there. The third kind, exactly three, was expected to be detected every time. It was detected for objects and actors, 142 sessions, and missed for trips, 65 sessions. In those sessions the learner asked the three-trip scene before the two-trip scene, kept "more than one trip" as the only rule left, and stopped. It does not test a lone surviving rule on scenes it has not asked.

## Reproduce

```sh
cargo test --locked -p ut-first-contact measurement_table -- --nocapture
```

The whole crate, including the comparison of `k = 0` with the old analysis on 3,000 generated studies:

```sh
cargo test --locked -p ut-first-contact
```

## Limits and what remains untested

- The inventory is six rules over three counts. Results say nothing about larger rule sets.
- Mistakes were placed only among the first three probes. Later mistakes, random error rates and a partner who errs on one scene every time were not run.
- Only one declined probe per session was measured. The three-decline bound is covered by a unit test, not by the table.
- The only outside rules tried were the three kinds above. They were chosen before the measurement run.
- With `k` above zero the learner asks the same scene again. That helps only if a repeated reply can differ. A partner who repeats the same wrong reply defeats it.
- Nothing here chooses `k` from data. The caller sets it.
- No test verifies a lone surviving rule on fresh scenes. The missed detections above come from that gap.
- No real partner, recording or human observer was involved. The command line and desktop app were not changed.
