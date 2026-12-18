# How expert translators decide what to change

Research notes, December 17, 2026. [Try the local comparison](local-comparison.md) · [Read the field methods](field-and-translation-methods.md) · [Explore unfamiliar writing](reading-unknown-scripts.md)

Imagine a ferry operator giving two translators the same message.

> The west gate opens at 09:30. Do not enter before 09:15. Use platform 4, not 7.

A bilingual speaker can understand every word and still produce dangerous directions. The first translator is preparing a sign. The second is interpreting a correction over a noisy loudspeaker. A sign can be scanned again, an anxious listener may only catch the final few words. For the sign, put the correct platform where it can be found quickly. For the audio, make the cancellation audible and repeat the current instruction. Both versions must preserve who should do what, where and when. Neither has license to explain why the times differ. That information is absent.

## How expertise develops

The [2026 European Master's in Translation competence framework](https://knowledge-centre-translation-interpretation.ec.europa.eu/sites/default/files/ckeditor5-files/emt_competence_fwk_2026_en.pdf) treats the work before and after drafting as part of transferring meaning. Its treatment of interference from a supplied draft matters for an AI editor. An elegant suggestion can anchor the next reader to the wrong interpretation.

The [PACTE acquisition studies](https://eric.ed.gov/?id=EJ1269725) investigate how translators recognize problems, decide, consult resources and judge acceptable results. [Eye tracking and keystroke research](https://durham-repository.worktribe.com/output/5280270/automaticity-in-translation-effects-of-time-pressure-and-work-experience) found differences in comprehension between groups of novice and experienced translators. A short pause might reflect familiarity, premature acceptance or a trivial passage. A long pause may represent careful research. Avoid ranking people by speed, cursor movement or total edits.

A useful training loop has six stages. The following exercise adapts these findings to software testing. It is a proposed protocol, not a claim that every professional follows a fixed sequence.

1. **Write a commission.** Identify the reader, intended action, domain, variety, channel, available space, forbidden disclosures, irreversible mistakes and delivery format. A railway platform, a political platform and a software platform call for different research.
2. **Read past the sentence.** Make a first account of the facts before looking at a machine draft. Mark whose claim each fact is, unresolved references, negation, promises, counts, deadlines and units. Draw a timeline if the speaker changes a detail. Record where uncertainty is intentional.
3. **Research an actual decision.** Write down two plausible renderings and what evidence would distinguish them. Prefer the client's established terminology for that project, then check comparable documents written for the target audience. A dictionary can show that a word exists. A timetable shows whether people use it in a timetable. Record locale, field, date, example and source.
4. **Draft for effect.** Reorder a sentence if the target language calls for it. Preserve distinctions like permission versus obligation and report versus allegation. Allow a different idiom where a literal one changes the implication. Keep a compact list of departures from the brief.
5. **Revise twice.** First read the target independently and try to act on it. Then return to the source and check accuracy, omissions, additions, references and internal consistency. Test the actual file, spoken output or screen. A proofread paragraph cannot reveal a clipped slide, an incorrect button or an obsolete caption. The [ISO 5060 overview](https://www.iso.org/standard/80701.html) describes the scope of translation output evaluation across human, machine and post-edited products. This application does not claim ISO certification.
6. **Learn from the miss.** Log the smallest distinction the process missed, keep a valid paraphrase and an incorrect near-match, test both, then revisit the distinction in an unrelated document. Keep the original failure when a later revision succeeds. Split by family, translator, document or domain before tuning. A memorized correction has little value as a held-out example.

A senior reviewer can reduce disagreement by asking which part of the brief a change serves. A mistranslated instruction has a verifiable consequence. A house preference may be equally valid in two forms. An ambiguous passage may have no single warranted resolution. These decisions belong in different records. A useful automatic run can resolve explicit assertions, disagree, or retain an unresolved question without waiting for a person.

## What other translation tools get right

These are design observations from published workflows. No external runtime is required for the local experiments.

| Existing practice | What to carry into this project | Test that could disprove its usefulness |
| --- | --- | --- |
| [memoQ context matches](https://docs.memoq.com/current/en/Workspace/new-translation-memory.html) distinguish neighboring text and stable identifiers. | Record the exact location of an approved string as well as its text. | Move a repeated caption to a different speaker. Does the old approval follow it incorrectly? |
| [DeepL Expert Editor](https://support.deepl.com/hc/en-us/articles/30045553773980-Edit-a-file-translation-via-the-Expert-Editor) shows applied terminology, memory and style information. | Make the influence behind an edit inspectable. | Remove a glossary entry. Can we identify the changed segments and detect collateral changes to times? |
| [Lokalise screenshots](https://docs.lokalise.com/en/articles/2045882-screenshots) give strings visual context. | Retain a source hash, a region and a time range. | Correct one of two identical moving signs. Can a later scene inherit the correction accidentally? |
| [Godot context and plural handling](https://docs.godotengine.org/en/4.6/tutorials/i18n/internationalizing_games.html) allow one source label to have several functions. | Preserve the key, context, count and runtime variables through export. | Translate “Close” as a verb and an adjective in adjacent controls. Test every plural branch with substituted values. |
| [Google Translate transcription](https://support.google.com/translate/answer/9724492/) separates live use and saved transcripts. [Simulstream](https://arxiv.org/abs/2512.17648) studies changing output on continuous speech. | Keep tentative words, committed captions and already spoken words distinct. | Interrupt a date. Record whether the listener heard the cancellation, how many words changed and the delay after the speaker finished. |

Use the same input with a general chat assistant as a conceptual baseline. Its draft may be excellent. The product advantage worth measuring here is whether the next run preserves the approved context, finds a changed fact, survives interruption and returns a usable file at zero marginal API cost. There is no measured quality claim against a commercial service.

## Fiction, lore and who knows what

In the [Tide Archive experiment](eval/tide-archive.json), Mira gives Ivo a blue key. Ivo promises never to open the west gate. Mira calls the gate Mercy. Ivo calls it Debt. The gate opens. The story never says who opened it.

A global glossary that makes the two names identical destroys a clue. A factual summary saying Ivo broke his promise invents an event. A beautifully fluent substitution of Ivo for Ash in the opening scene reveals an identity before Mira learns it. To translate the passage, keep the following records separate.

| Record | Example | Scope |
| --- | --- | --- |
| World fact | The gate opened at 09:30. | Canonical event, agent unknown |
| Character belief | Mira knows the keeper as Ash. | True of her knowledge before the third bell |
| Promise | Ivo says he will never open it. | Obligation, distinct from subsequent action |
| Name | Mercy and Debt identify the same gate. | One preferred form per speaker |
| Audience knowledge | The third bell reveals who Ash is. | Earliest point where the alias can safely be resolved |
| Performance | Mira speaks tenderly, Ivo speaks as a debtor. | Voice brief, open to more than one rendering |

For branching narratives, attach the branch, scene, speaker, point of view, effective interval and evidence line to each record. A retcon creates a new version. A quoted lie can be a correct translation of a false statement. A codex visible to the player may disclose more than a character can say aloud. Resolve names only from records the current viewpoint is allowed to use. This is a design for future context handling. Today's small test checks explicit French cues and deliberately abstains on unfamiliar wording.

Run `python -I -B scripts/research/story.py`. Each case pits an acceptable rewrite against a one-line contradiction. Both retain seven of eight lines. With the supplied draft as reference, a character-overlap score preferred the contradiction in **five of six** cases. The role reversal scored 97.76 against 96.38 for a valid paraphrase. The separate checks distinguish these authored controls. That is a regression test, not a general semantic judge.

[Kim and colleagues](https://aclanthology.org/2026.emnlp-main.540/) found a striking difference between ordinary document scoring and direct comparisons of coherent and mixed English to Korean passages. [Gerrits and colleagues](https://aclanthology.org/2026.eamt-1.43/) studied the difficulty of judging literary creativity. [SEGALE](https://aclanthology.org/2025.emnlp-main.1645/) addresses alignment when sentence boundaries move across long works. A paragraph can legitimately split into two. Compare the evidence across the passage before assigning an omission to a particular sentence.

### Translating a joke for Québec

Give the adapter a situation, intended audience, relationship, boundary and reason the line is funny. For a delay announced after the ferry has already departed, the target of the joke is the absurd timing. A possible informal line is *« Le traversier est tellement à l’heure qu’il est parti avant l’annonce de son retard. »* The plain account and the comic rewrite should remain available side by side.

Compare a deadpan version with one that uses a local reference. Reject a version that silently changes who was late, inserts a stereotype or makes fun of passengers for missing an inaccessible announcement. Ask what the listener must know for the payoff to land. [Research on cross-cultural transcreation](https://arxiv.org/abs/2602.02510) found direction-dependent results on Chinese and US memes. It supplies a reason to test cultural directions separately, no evidence that this French example will land. Keep “preserved the situation”, “sounds plausible” and “made listeners laugh” as separate questions.

## How to evaluate the reviewers

[TransAgents](https://arxiv.org/abs/2405.11804) separates literary production roles. [Anthropic's evaluation guide](https://www.anthropic.com/engineering/demystifying-evals-for-ai-agents) distinguishes the final state from the path that produced it. Their [public evaluation materials](https://github.com/anthropics/skills/blob/main/skills/claude-api/shared/evals/build-eval.md) and [Bloom](https://www.anthropic.com/research/bloom) motivate varying scenarios and checking the grader as well as the system. The [original Bloom repository](https://github.com/safety-research/bloom) now points to its successor. These are methodological references only.

A useful local comparison isolates the first two drafts. Withhold the reference, swap candidate order for any later judge, include a source copy and a polished but wrong draft, and record when the judge prefers either. Give a reviewer the source and the brief. Ask it to quote the conflicting spans, state the consequence and propose the smallest change. Reject an unsupported allegation even when it sounds persuasive. Recheck every protected detail after a change. A third run of the same weights is a repeatability check, not a third independent witness.

For a release, count harmful edits introduced as well as errors fixed. Record withdrawals, unresolved items, time to first usable output, time to a corrected file, peak memory, interruption recovery and cases where the safest decision was to leave the source alone. Test on actual documents before claiming an advantage. [The roadmap](../ROADMAP.md) assigns the remaining work.
