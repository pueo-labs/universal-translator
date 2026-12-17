# Can we reconstruct a reading from evidence?

The long-term goal is a common workbench for unknown scripts, poorly understood languages and real-time exchanges. The scientific output can be a better sign inventory, a prediction of a missing sign, a proposed meaning with counterexamples or a defensible account of what remains unknown. A fluent sentence alone earns no credit.

## What we can measure today

Run [the synthetic challenge](eval/v1.json) through [the evaluation runner](../scripts/evaluate.py). The first track mixes invented words, arbitrary Linear A code points, damage and numerals with known languages. The second records four line citations, recombines two words on an unanchored line, disputes one interpretation and retracts the dispute. The third creates 100 artificial languages, shuffles symbols and varies word order. The agent has ten interactions in each world and six withheld combinations to interpret and produce.

On December 16 all eight identification controls returned the expected tag. The archive kept the damaged token unreadable. The provisional glosses for line four were “take” and “ring”. Adding “bring” for the first token exposed both possibilities and undo restored the prior evidence. This is a lookup using cited evidence. It does not infer a grammar.

| Policy | Interpret 600 combinations | Produce 600 combinations |
| --- | ---: | ---: |
| Lookup | 0 | 0 |
| Passive Bayesian | 322 | 452 |
| Active information gain | 600 | 600 |

This small world has four actions, six objects and two orders. The learner knows the ontology. All three policies abstained on the symmetry control. The tone check exercises synthetic waveforms. These figures say nothing about decipherment accuracy on ancient records.

## Research targets and falsifiable milestones

Each row is a separate research program. The links document the evidence and its limits. No historical readings below are training labels.

| Target | First experiment | What would count as progress |
| --- | --- | --- |
| [Linear B](https://www.classics.cam.ac.uk/research/projects/mycep/decipherment), the deciphered control | Mask conventional signs and names. Split by tablet and site before generating examples. | Reconstruct known readings on unseen tablets. Repeat after opaque relabeling to test memorization. |
| [Linear A](https://site.unibo.it/inscribe/en/linear-a-sigla) | Preserve each drawing, hand, findspot and competing sign grouping. Compare positional patterns with and without proposed Linear B correspondences. | Predict masked sign groups on held-out artifacts beyond a frequency baseline. Record which assumed correspondences hurt. |
| [Proto-Elamite](https://www.cambridge.org/core/elements/abs/protoelamite/3684B7262E21A8B6AF8657D948A5B1A6) | Separate layout, counting systems and [administrative context](https://www.iranicaonline.org/articles/elam-iii/). | Recover hidden totals or unit classes on other tablets. Leave phonetic values open. |
| [Indus inscriptions](https://www.harappa.com/sites/default/files/pdf/script-indus-parpola.pdf) | Group impressions by physical seal. Compare position, sign order and icon associations against matched short-sequence controls. | Predict an unseen initial or final sign above length-preserving shuffled controls. Test linguistic and nonlinguistic explanations. |
| [Rongorongo](https://www.nature.com/articles/s41598-024-53063-7) | Respect [Rapa Nui cultural stewardship](https://australian.museum/learn/cultures/pasifika-collections/rapa-nui-collections/kohau-rongorongo-talking-tablet/). Retain surface orientation, repeated passages and alternative glyph boundaries. | Align parallel passages across permitted objects with a withheld tablet. Flag where alternate segmentation reverses a match. |
| [Phaistos Disc](https://www.heraklionmuseum.gr/en/exhibit/the-phaistos-disc/) | Preserve spiral order, sides, dividers, uncertain signs and alternative directions on this single object. | Compare repeated groups under rival orders. A second face is not an independent corpus. Do not score translation accuracy from one disc. |
| [Voynich manuscript](https://beinecke.library.yale.edu/beinecke/collections/beinecke-cipher-voynich-manuscript) | Align multiple transcriptions to the same page regions. Split by gathering, controlling for hand and illustration group. | Predict missing forms across gatherings and test sensitivity to segmentation. Keep the underlying system open. |
| [Meroitic](https://www.ucl.ac.uk/museums-static/digitalegypt/nubia/meroitic.html) | Track [script forms](https://www.ucl.ac.uk/museums-static/digitalegypt/nubia/mwriting.html), known names and disputed vocabulary separately. | Rank candidate readings on independent formulae. Identify exactly where a recognizable name stops supporting an interpretation. |
| [Iberian](https://latinnow.eu/wp-content/uploads/2019/12/booklet-2.-iberian-inglc3a9s-manuscrito-definitivo.pdf) | Align existing readings with alternate sign values and repeated name elements. | Recover masked name elements across sites and report uncertainty about morphology and meaning separately. |

## Sequence of work

1. Extend the existing archive packet with immutable artifact, surface, region and transcription-version IDs. Store usage rights, source URL, image hash, scale, orientation, sign coordinates, variants and damage. Allow overlapping alternatives. Keep restricted data local.
2. Build aligned views and independent training splits. Deduplicate fragments and seal impressions before splitting. Publish the split hash, negative controls, preprocessing and held-out metric definitions before scoring. Begin with original synthetic fixtures and rights-cleared known readings.
3. Compare frequency, position, sequence and relational baselines on the control. Measure top-k sign recovery, calibration, coverage at a fixed error rate and false confidence on controls. Re-run after removing each anchor and shuffling labels. Report results per artifact.
4. Start the historical experiments independently once their evidence is available. Preserve every conflicting reading, source citation, failed prediction and model version. Rank the next most informative observation, photograph or parallel example to seek. Archive evidence cannot impersonate a living partner's agreement.
5. Test proposed grammars on newly withheld witnesses. Require independent predictive success, transparent competing accounts and reproducible evidence before describing a historical reading as established. No universal solution or date is guaranteed.

[Project roadmap](../ROADMAP.md) · [First Contact](first-contact.md) · [Evaluation results](model-trials.md)
