# How to earn a reading of unfamiliar writing

Research notes, December 17, 2026. [Discovery experiments](field-experiments.md) · [Historical cases](decipherment.md) · [Professional practice](translation-practice.md)

A photograph contains the same shape above three doors. Is it a syllable, a title, the name of the building, a direction, an ornament or a modern catalog mark? Perfect recognition only identifies the repeated shape. The next useful observation might be the same shape on a different building, or a different shape on another door of this one. Asking for a fluent translation too early hides the uncertainty.

## The work of a field linguist

1. **Agree on the use of the record.** Record who controls the material, what may be copied or exported, whether a public gloss is permitted and how a correction or withdrawal should work. A living community has authority over its participation. A public link does not establish permission to train or redistribute. Keep restrictions with every derivative. The app's export restriction is an application control. It does not encrypt the file.
2. **Document before regularizing.** Keep the source recording, page or photograph, the exact region, time, speaker or hand if known, orientation and transcription conventions. Preserve uncertainty, overlap and missing material. A diplomatic transcription follows the visible witness. Put normalized spelling in a second layer so that a later reader can reverse the editorial choice. [Himmelmann on documentation and description](https://ifl.phil-fak.uni-koeln.de/sites/linguistik/Personen/ASW/Himmelmann/Publikationen/1996-2000/Documentary_and_Descriptive_Linguistics1998a.pdf) explains why a record of usage has value beyond a grammar derived from it.
3. **Analyze at several scales.** Maintain separate records of strokes or phones, likely signs or phonemes, candidate word boundaries, recurring parts, argument roles and discourse function. A sound contrast requires evidence that it changes interpretation. Two spellings can represent one sound. A single written sign can have several values. Preserve alternatives instead of reducing every layer to a single token sequence.
4. **Gloss in context.** Align each example with a segmented form, a morpheme gloss and an idiomatic translation. [The Leipzig Glossing Rules](https://www.eva.mpg.de/lingua/resources/glossing-rules.php) give a shared notation. A gloss like PL records an analysis and can be disputed. A free translation may supply English tense or an article absent from the form.
5. **Change one factor.** Keep the objects fixed and reverse the giver and receiver. Then change the count but keep the event. Compare an example volunteered during ordinary interaction with one elicited by a prompt. Check comprehension as well as production. A participant may accommodate the interviewer. Declining a request is different from judging a sentence ungrammatical.
6. **Test beyond the examples.** Predict a new form on a new noun family. Exchange speaker, source, date or genre. Record a counterexample against the exact rule it contradicts. Retract derived claims if an anchor disappears. Never transfer a proposed reading into a translation memory as an approved fact.

For computation, a segmentation is a hypothesis about boundaries. A lexicon maps candidate forms to possible meanings. Grammar constrains how those meanings combine. A system that is given boundaries can succeed at glossing while failing at discovery. The [2025 language documentation case study](https://aclanthology.org/2025.emnlp-main.568/) and [2026 CWoMP study](https://aclanthology.org/2026.emnlp-main.675/) motivate keeping a revisable morpheme inventory and measuring segmentation and gloss retrieval separately.

## Three historical lessons

### Egyptian hieroglyphs

The Rosetta inscription carries a decree in three scripts representing two languages. Hieroglyphic and Demotic are Egyptian. The Greek version constrained the text. Names in cartouches and their recurrence across inscriptions helped constrain sound values. Coptic supplied linguistic evidence for Egyptian. The breakthrough required moving beyond foreign names to a mixed system in native words. See the [British Museum account](https://www.britishmuseum.org/sites/default/files/2022-10/Hieroglyphs_unlocking_ancient_Egypt_large_print_guide_The_British_Museum.pdf) and [UCL's guide to the writing system](https://www.ucl.ac.uk/museums-static/digitalegypt/writing/system.html).

In one spelling a sign can represent consonants, another can reinforce a sound already supplied, and a final sign can help classify the meaning without being pronounced. Reading every sign aloud in sequence can duplicate sounds. Treat layout, reading order, sound value, phonetic complement and semantic class as different fields. Give the system the names in a training inscription. Hide the repeated name in a second inscription, then test an ordinary word using a proposed value. Success on names alone is weak evidence for general reading.

### Maya writing

[The University of Texas account](https://sites.utexas.edu/scripts/wp-content/uploads/sites/3428/2020/08/2000-TGP-UnlockingTheSecretsOfAncientWriting.pdf) describes complementary lines of evidence. Calendrical patterns constrain dates, recurring titles and names help identify dynastic sequences, and phonetic spellings constrain possible readings. A sign may write a whole word or have a syllabic value. An alternate spelling can support a reading that a frequency list alone cannot.

A useful test hides one spelling of a name, masks neighboring dates in another condition, and asks whether the system still finds the same person and the same event. Keep blocks, component order and alternate spellings. Score date conversion, identity, pronunciation and proposition independently. The bundled Maya checks use selected known readings. They do not read arbitrary inscriptions from pixels.

### Issyk-Kushan inscriptions

The [2025 reassessment](https://soas-repository.worktribe.com/preview/1169719/iij-article-p185_1.pdf) develops a partial reading following discoveries at Almosi. [Additional readings published in 2026](https://ora.ox.ac.uk/objects/uuid%3A9f5ecc8b-54ce-41ca-851a-056fbf579c02) propose Bactrian readings for more portions of the material. Keep the publication, proposed sign values, visible evidence, grammatical assumptions and affected lines together. Compare alternatives on passages that did not motivate the change. A proposed reading of one line does not settle every sign or every language represented by a script.

This suggests a historical replay. Freeze the evidence available in one year, predict what should recur and reveal later evidence only after recording those predictions. Distinguish a genuinely new inscription from a new publication of an already known object. A foundation model may have seen the later article. Pair the exercise with generated examples where the answers are genuinely hidden.

## What changed in computational work

| Research and scope | Implication for an experiment |
| --- | --- |
| [Aeneas, Nature 2025](https://www.nature.com/articles/s41586-025-09292-5) studies Latin inscriptions, parallels, gaps of uncertain length, dating and geographic attribution. | Retrieve related inscriptions first. Show sources, boundaries and counterexamples. Score retrieval, restoration and attribution separately. Latin is a known language. Restoration is a different task from decipherment. |
| [UNVEILING, arXiv](https://arxiv.org/abs/2508.11260) analyzes 629 linguistic puzzle problems across 41 languages. Morphological complexity and supplied boundaries affected performance. | Run with gold boundaries, proposed boundaries and no boundaries. Hold out an entire paradigm and an unfamiliar construction. Record what supervision each condition received. |
| [Comparing approaches to extremely low-resource translation, 2026](https://aclanthology.org/2026.loresmt-1.4/) evaluates a hybrid system and four alternatives on 150 sentences. | Compare an explicit grammar, a retrieved example, an unconstrained model and their combination on the same material. Remove one source of evidence at a time. Do not generalize the paper's ranking to every language. |
| [Translation or Recitation?, ACL 2026](https://aclanthology.org/2026.acl-short.29/) considers retrieval, tokenization, exposure and corpus diversity. | Report near-duplicate rates, tokenizer expansion and results on newly generated material alongside public benchmarks. Hold out whole sources and reverse likely shortcuts. |

### Choosing the next observation

Suppose three readings predict a marker for a group of two, for every group larger than one, or only for groups of two or three. At two they all agree. At three the first reading differs. At four the general plural differs. After a reply at three, a question at four can expose an unmodeled limit. The [cup experiment](count-contrast.md) also tests what happens when the correct rule is absent from the candidate set.

With a finite set of hypotheses H and evidence D, entropy is `−Σ p(h|D) log₂ p(h|D)`. A possible question q earns the current entropy minus the expected posterior entropy over its possible replies. Divide the expected gain by a positive cost if one question takes much longer. This is a design option. The existing bounded experiments use explicit candidate distinctions. A vote fraction becomes a probability only under stated assumptions about priors and the reply process.

Keep a separate budget for attempts to falsify the entire set of readings. If every candidate predicts the same wrong reply, expected gain under that set can be zero. Test outside the range that selected the rule. Treat contradictory evidence, missing evidence, an unreliable label and a declined response differently. For an archive, the analogous action is to seek another witness or inspect a damaged region.

Measure **coverage** as answered cases divided by eligible cases, and **selective error** as wrong answers divided by answered cases. Report the second as undefined when nothing is answered. Also report false agreements under shuffled anchors, whole-family accuracy and how many downstream readings change after a retraction. A system can appear accurate by refusing most cases. A system can look productive by committing to everything.

## Lessons from mathematical research

The [OpenAI math repository](https://github.com/openai/math) groups related results, distinguishes manuscripts from [formal artifacts](https://github.com/openai/math/blob/main/lean/README.md) and preserves [revisions and withdrawals](https://github.com/openai/math/blob/main/history.md). [Anthropic's formalization project](https://www.anthropic.com/research/formalizing-fermats-last-theorem) illustrates the role of an independent checker. Its [December 17 Claude Conjectures announcement](https://www.anthropic.com/conjectures) illustrates a different publication status, a proposed claim with evidence and a next investigation.

For this project, a family should contain a question, source identifiers and rights, an observation set, competing readings, explicit dependencies, executable tests, mistakes, revisions and a held-out prediction. A machine can verify that a proposed grammar generates a given form under a stated rule. It cannot prove that historical speakers used that rule from one successful example. Preserve the scope of each result. [Existing research families](research-families.md) are the starting point.

## What cryptography contributes

An unknown language, a codebook and encrypted bytes present different problems. [The historical account of the Navajo Code Talkers](https://www.nsa.gov/serve-from-netstorage/Portals/70/documents/about/cryptologic-heritage/historical-figures-publications/publications/wwii/navajo_codetalkers.pdf) describes an additional agreed vocabulary. Navajo itself is a living language. A model failing to translate it reveals a limitation of that model. It does not turn the language into a cipher.

Borrow disciplined practice from security engineering. Define the protected material and trust boundaries, publish precisely what a test checks, keep positive and negative test vectors, verify independent implementations and specify what happens on failure. For encrypted user material the application should accept a deliberately decrypted copy through an authorized workflow or report that it cannot read the file. Never infer confidentiality from an unfamiliar script or high character entropy.

### Post-quantum status and the application

As of December 17, 2026, NIST's published standards include [FIPS 203, ML-KEM](https://csrc.nist.gov/pubs/fips/203/final) for key establishment, plus [FIPS 204, ML-DSA](https://csrc.nist.gov/pubs/fips/204/final) and [FIPS 205, SLH-DSA](https://csrc.nist.gov/pubs/fips/205/final) for signatures. [NIST IR 8547](https://csrc.nist.gov/pubs/ir/8547/final) describes transition planning. In its [December 3 update](https://www.nist.gov/pqc/nist-statement-implications-recent-research-cryptographic-security), NIST maintained confidence in its post-quantum standards and emphasized faster migration planning. Consult current guidance before setting dates. A federal transition plan is not automatically a deadline for this application.

For long-lived manuscripts, first inventory plaintext, backups, retention periods, transport, trust roots and who can read the machine. Local output, history and experimental checkpoints may contain sensitive text. Protect the volume and account. SHA-256 checks detect accidental changes relative to a trusted digest. A digest next to the download does not authenticate the publisher against compromise of the same channel.

For future distribution and synchronization, use maintained platform or library implementations, separately authenticated release metadata, versioned algorithm identifiers and rollback tests. Exercise a wrong key, stale metadata, unavailable verifier and damaged archive. Preserve offline verification. Require deliberate action before transmitting content. These are engineering tasks. Preview 13 does not ship post-quantum signatures, an encrypted project store or a custom cryptographic protocol.
