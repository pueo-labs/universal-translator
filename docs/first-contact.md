# First Contact: learn a language that isn't in the catalog

## Time annotations and corrections

With `first-contact observe`, use `--audio-range 1000:1800` to mark milliseconds. Add `--file recording.wav` to record the SHA-256 of a real file. A time-only observation retains the range in ELAN and CLDF and leaves the asset digest blank. The command records your annotation without validating that the recording covers those times.

Earlier builds sometimes hashed the signal text when no file was supplied. Check old digests against the actual media before citing them. They are preserved on import. Use 1.2 or later to reopen a time-only observation without a digest. Older readers may expect one.

A correction must refer to an active observation. The original keeps its link to the correction and only agreements supported by that original are retired. A rejection or a skip cannot double as a correction.

[Try the cup experiment](count-contrast.md) to see which observation would distinguish a plural from an ending used only for two things. This read-only CLI experiment is independent of saved sessions.

Inspired by Grace and Rocky in *Project Hail Mary*. The feature is not “guess what alien speech means.” It is a local workbench for **building enough shared understanding to communicate**, even if neither party has a dictionary or a shared written language. This is a durable product goal, not a claim that today's model can translate any signal.

## What the person can do

1. **Capture or import an example.** Pin a sound or rhythm to a time range, symbols to an image region, or a gesture to a clip. Label what was shown or done separately: an object, action, number, choice, or response. Nothing records or sends by default. Work with consenting participants and retain/export only what they approve.
2. **Compare interpretations.** See a literal replay and competing hypotheses, each with evidence, counterexamples and scope. An apparent word might name a cup, the act of offering it, or the person receiving it. Sometimes multiple explanations fit and the right answer is “not known yet.” Preserve timing/sequence and let users correct boundaries.
3. **Choose the next useful exchange.** Suggest a question or demonstration that separates interpretations. Change the object while keeping the action; then keep the object and change the action. Offer pointing, typing, tapping, or playback, without assuming speech. Make proposed outgoing signals visibly experimental. Never transmit an unverified reply automatically.
4. **Confirm, reuse, revise.** Record a partner correction or a successful agreed task separately from a model guess. Keep an editable, versioned local session: examples, source anchors, hypotheses, confirmed mappings, tentative grammar, and contradictions. Carry it between sessions and engine upgrades without retraining the base model. Reopen only the entries affected by a correction. Export or delete it without needing a service.

## What makes this different from ordinary translation

Known languages use the ordinary fast path. First Contact starts from an unknown or unsupported signal and **learns from new paired or grounded evidence**, rather than just passing it to an existing translator. Signals may be spoken, written, signed, gestural, rhythmic or tonal, or mixed. Those are research lanes, not claims of support. A signed language is a language, not a gesture shortcut; any real-world work with one should be grounded in its community and expertise.

No universal promise that a message is decodable. An isolated unknown recording may be impossible to ground, and some examples admit several equally valid explanations. Consistent performance on new combinations is stronger than memorizing the examples. Model guesses, partner evidence and measured reuse are different facts. No inferred intention, identity, emotion, or consent from a signal alone.

## First offline experiment

[Compare four question strategies on the same budget](question-selection.md). The generated benchmark covers a tiny known inventory, two orders and clean demonstrations. At five examples the current active policy read 640 of 768 unseen messages. At six it read all 768. It also tests whether a corrected observation replaces stale evidence. Manually aligned real speech, community sign tiers and new rights-cleared historical corpora remain research goals.

- Two participants (or a sealed scripted partner) play a small cooperative task with items and actions. Use a toy vocabulary in novel glyphs and repeat with original tones or taps; clip and mark ranges manually before adding recognition. Hold back object/action combinations, vary one factor at a time, and include a contradictory correction and two signals that the observations cannot distinguish.
- Compare lookup/memorization, passive observation on the same interaction budget, and one small active-learning policy that proposes a discriminating next exchange. Test an outbound and an inbound task, including a novel combination. Measure completed tasks, examples to resolution, wrong confident interpretations, appropriate abstention, and how quickly a correction changes subsequent behavior. Exact synthetic fixtures first, then optional uncoached human use. No demand that the owner do routine QA.
- Save, reopen with a new process and swap the optional inference adapter. The approved evidence and provenance stay intact; uncertain mappings do not become facts. Delete/export is verified locally. Keep recording, playback and recipient effects explicit. No download, network, paid call, invented biological/alien language dataset, or required new model.
- Earn breadth in stages: unknown symbols and short tones, then locally captured spoken clips with manual alignment, then visually grounded examples and time-aligned signs/gestures. Automated segmentation and linguistic inference must beat manual cues or a simple baseline before adding a dependency. This lane does not block the everyday translator.

## Historical decipherment track

Historical evidence has no live partner; this is a distinct test, not a substitute for the interactive first-contact loop. Start with one rights-cleared historical fixture and a separately sealed answer key. Distinguish decoding a script, recognizing a related language and translating meaning. Treat real corpora as cultural records: observe rights and any community conditions; no uploading or unrestricted redistribution by default.

| Case | Evidence supplied | What to score |
|---|---|---|
| **Rosetta Stone-style, strong anchors** | Selected aligned Egyptian and Greek portions from an authorized edition of the [parallel-script decree](https://www.britishmuseum.org/sites/default/files/2023-11/Room-4-Touch-Tour-Guide.pdf), or an original fixture modeled on it. Hide whole target passages and translations. | Recover selected name/sign correspondences, cite their anchors, and apply them on held-back lines. Remove the parallel evidence as a negative control; score what support disappears. Success is anchored recovery, not “rediscovered Egyptian.” |
| **Linear B, related-language hypothesis** | Give a fixed subset of glyph sequences, tablet context and constrained candidate Greek evidence. Hide whole tablets, related duplicates and published answers. [Cambridge's account](https://www.classics.cam.ac.uk/research/projects/mycep/decipherment) documents the Mycenaean Greek decipherment. [Published computational work](https://aclanthology.org/P19-1303/) provides a cognate-recovery baseline, not whole-language translation. | Score individual sign readings/cognates and meaning of held-out entries against vetted readings. Record wrong guesses and abstention. Keep disputed or unknown signs out of hard accuracy or score their uncertainty separately. |
| **Linear A, unknown ground truth** | Optional research-only [SigLA](https://sigla.phis.me/about.html) inscriptions and metadata under appropriate terms. [Cambridge's overview](https://www.repository.cam.ac.uk/items/f50c0df4-f355-4bc0-be2a-8e960b2bb5da) distinguishes observations from full decipherment. | Report repeat patterns, predicted structure on held-out inscriptions, incompatible interpretations and the evidence that could distinguish them. No fluent translation credit or “solved” label without independent evidence. A synthetic ambiguity control with two equally valid keys must stay unresolved. |

Famous inscriptions can be in a model's training data. Freeze splits by tablet/site or passage, keep answers out of retrieval and prompts, and run no-evidence plus newly generated symbol-relabeling controls. Report what evidence helped and what may have been recalled; anonymization alone cannot prove no memorization. Use the sealed synthetic language for a clean learning result, not a disguised historical claim. Measure held-out recovery, unsupported confident assertions and change after new evidence separately. Begin with one deciphered case after the toy exchange, not a full archaeology corpus.

Prior art: [ELAN's time-aligned multimodal annotations](https://www.mpi.nl/tools/elan/docs/manual/Pref_Introduction.html) and [Yu and Smith's grounded word learning study](https://pubmed.ncbi.nlm.nih.gov/17576281/). They motivate alignment and disambiguating examples, not arbitrary decipherment.

For the underlying cognitive/BOED algorithms, event-sourced Rust session schema, fieldwork standards (CLDF/ELAN), contamination-control protocol, and bioacoustic limits, see [First Contact research foundations](first-contact-research.md).
