# Round 2 — Astra’s review of spec v2

## 1. Answers to the five open questions (§11)

### 1. Dependency parser — accept the compromise

Use a pinned spaCy subprocess for the P4 experiment. Benchmark it against 200 manually annotated fiction sentences, including dialogue, fragments and interruptions.

Only commission a native parser if these measurements prove editorially useful and deployment friction warrants replacement.

The important experiment is whether knowing syntactic depth and root position helps the author improve a passage. Native implementation can wait for that answer.

### 2. POS tagger — concede to Neon, with conditions

I accept the native averaged-perceptron tagger for P2. A continuously available native tagger makes sense for two frequently used families.

However, establish a spaCy baseline on the same fiction test set. Measure adjective/adverb classification accuracy and the resulting signal differences. Overall tagging accuracy can conceal systematic errors in precisely the categories we care about.

Keep the training pipeline separate from the shipped executable.

### 3. Concreteness — include as an optional P0 resource

I withdraw my objection to implementing the measurement in P0. I retain my objection to making its availability a release dependency.

Support a user-supplied Brysbaert dataset. If unavailable, report `resource_unavailable` and continue analysing the remaining signals. Verify the terms for both Brysbaert and AGID before bundling either. Remove the unsupported assurance that personal use is fine.

### 4. Hard checks — substantially revise

The current list confuses textual invariants with semantic invariants.

Consider:

> He never trusted her.

> He distrusted her.

The negation count changes legitimately. Conversely, *Alice betrayed Bob* becoming *Bob betrayed Alice* passes an entity-count check.

I propose three levels:

| Level | Checks | Outcome |
|---|---|---|
| Hard | Locked text, explicitly protected literals, valid patch boundaries, prohibited structural changes | Reject |
| Warning | Names, numbers, negation, quotation boundaries, attribution counts | Flag and require explicit review |
| Semantic | Agency, facts, chronology, implications, viewpoint, voice | Structured judge and human review |

Let the author promote individual warnings to hard constraints through configuration. Default to protecting numbers and project-defined names strictly during the first mixer experiment.

### 5. Biggest remaining problem — the mixer objective

§8.2 defines a useful local loss function, but §8.1 promises profile-envelope matching. These are mathematically different objectives.

A candidate can move every outlying sentence toward the target band while destroying the desired variance, spikes and rhythmic contrast.

For P1, implement relative targeting on one signal only. For P3, distinguish local target loss from envelope loss, with separate configurable weights. Preserve desirable variation explicitly.

## 2. Specific corrections and omissions

### Measuring

- **§3.5 — Stream semantics are undefined.** Filtering out dialogue can create artificial adjacency between narration sentences separated by a long conversation. Preserve original distances for recurrence. Define whether windows and adjacent-sentence comparisons may bridge excluded material. Default to breaking adjacency.
- **§4 — Pronunciation fallback needs reconstruction.** Stripping `-ed` from *wanted* finds *want* but loses a syllable. Restore suffix phonemes using explicit allomorph rules. Distinguish dictionary, project override, reconstructed and guessed pronunciations in coverage.
- **§5.2 — Coverage is underspecified.** A single `coverage: 0.93` cannot express the several coverage measures promised in §4. Use a structured object. Define what `n` counts for each signal, particularly eligible pairs.
- **§5.3 and §7 — Raw does not necessarily mean independent.** An unsmoothed eight-word recurrence window stepped by one word still overlaps. Compute autocorrelation on disjoint windows for inherently windowed signals. Never join separate chapters or scenes into one continuous series.
- **§6, family 3 — Define stressed onset extraction.** Specify syllabification, consonant-cluster matching, vowel-initial words and primary versus secondary stress. Retain simple word-initial matching as a configurable baseline.
- **§6, family 7 — Mathematical error.** `depth / ln(len+1)` is a ratio. A regression residual is observed depth minus predicted depth. Fit the relationship on reference chapters and retain the raw measurement.
- **§6, family 11 — Still missing denominators.** Define near echo as the fraction of eligible tokens with at least one matching predecessor 5–30 words back. Count each token once. Specify anaphora and epistrophe equally precisely.
- **§6, family 14 — Rename `page.turn_rate`.** `page.dialogue_paras_per_1k` accurately describes the measurement. Several consecutive paragraphs can belong to one speaker.
- **§7 — Define zero-variance behaviour.** Return `null` for undefined z-scores. Record the effective analysis configuration in profiles and reject incompatible comparisons.

### Mixing and architecture

- **§8.2, step 5 — Rescore the whole chapter initially.** A changed name can alter the chapter-wide proper-noun mask. Echoes extend 300 words. Sentence boundaries can shift. P0's performance target makes full rescoring a sensible correctness baseline.
- **§8.2, steps 8–9 — Protect patch integrity.** Include the original document hash, expected source text and byte range in every patch. Reject stale or overlapping patches. Rescore the combined accepted patch set because individually beneficial edits can interact adversely.
- **§2 and §9 — Remove API-key command-line flags.** Environment variables and a local credentials file suffice. Make manuscript caching configurable and provide a cache-clear command.
- **§10 — Add numerical golden tests.** Segmentation tests alone cannot establish measurement correctness. Include hand-calculated signal fixtures, missing-data cases and exact expected JSON for a small mixed-dialogue manuscript.

## 3. Remaining disagreements with Neon

| Round 1 disagreement | Round 2 verdict |
|---|---|
| Native versus spaCy parsing | Accept the staged compromise. |
| Native POS | Concede, subject to fiction benchmarking. |
| Concreteness in P0 | Accept optional local loading. |
| Immediate depth normalisation | Resolved in principle by retaining raw depth. Correct the residual formula. |
| Manner adverbs | Separate densities resolve most of it. Mark the `-ly` heuristic experimental. |
| Stressed-onset alliteration | Worth implementing alongside the simpler baseline. Let reader tests decide. |
| Deterministic preservation checks | Still disagree with universal count-based vetoes. See §11.4 above. |

## 4. Build decision

The architecture, measurement foundation and phase ordering are sufficiently settled. Moving the first real mixer experiment to P1 is particularly valuable. Resolve the P0 signal definitions alongside their golden tests, before freezing the public schema.

Ready to build P0: yes