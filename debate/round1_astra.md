# Round 1 — Astra’s critique of the Prose Sound Deck

## 1. Independent assessment of spec v1

**Verdict:** Build it. The local analysis engine is entirely feasible. My biggest concern is whether the measurements correspond to qualities the author actually wants to manipulate, and whether improving those measurements improves the prose.

There are three distinct problems here.

- **Measurement:** What properties does this passage exhibit?
- **Perception:** Which properties contribute to how this passage sounds to a reader?
- **Mixing:** Which edits can change those properties while preserving the passage’s other qualities?

V1 addresses the first reasonably well. The second needs experimental validation. The third needs designing almost from scratch.

### Measuring — problems Claude missed

#### The 14 axes are actually 14 families of signals

Axis 4 produces three measurements. Axis 6 produces two. Axis 14 produces three. Several others have unspecified distributions.

Consequently, there is no well-defined 14 × 14 correlation matrix, nor necessarily a single meaningful slider per axis.

Give every individual signal a stable identifier, unit, direction and valid range. For example, `sentence.length`, `sentence.contrast` and `stress.autocorrelation_2`. Group them visually into families. Composite sliders can come later.

#### The determinism tiers are internally inconsistent

Axes 5 and 12 require identifying content words. Axis 11 mentions lemmas. The proper-noun exclusion flag requires identifying proper nouns. Clause-level sampling requires clause segmentation.

These introduce hidden dependencies on linguistic analysis.

Define a deterministic approximation using a versioned stoplist and optional user-supplied name dictionary. Offer POS-based filtering as a separate analysis mode. Record which mode produced every result.

#### Pronunciation needs a project dictionary

Normalising British spellings does nothing to resolve accent differences. [CMUdict](https://github.com/cmusphinx/cmudict) describes American English. *Bath*, *grass* and *dance* illustrate the problem.

More importantly for TaleFlare, invented names, place names and fantasy vocabulary may recur hundreds of times. A systematically incorrect pronunciation will distort entire chapters.

Support project-level pronunciation overrides, explicit alternative-pronunciation selection rules, and per-window dictionary/fallback coverage. Flag ambiguous words such as *read*, *wind* and *lead*.

#### Recurrence needs an opportunity denominator

A five-word window containing five eligible words has ten possible word pairs. One containing two eligible words has only one. Raw recurrence counts conflate repetition with opportunity.

For Axes 2 and 3, start with:

\[
R=\frac{\sum_{i<j}w_{ij}\,\mathbf{1}[\text{match}(i,j)]}
{\sum_{i<j}w_{ij}},\qquad w_{ij}=1/(j-i)
\]

Sum over eligible pairs. Report their count. Return `null` when none exist.

Also distinguish repeated sounds across different words from repetition of the same word. *Dark, deep, distant* and *dark, dark, dark* deserve different readings.

#### Source coordinates are fundamental

Every sample needs a half-open UTF-8 byte range into the original document, alongside sentence and paragraph identifiers. Preserve offsets through normalisation.

This enables waveform-to-text highlighting, precise edit requests, patch application and TaleFlare integration. Retrofitting it later will be expensive.

Specify window stride, centring, boundary behaviour, scene-break handling and missing values. Never silently substitute zero for unavailable data.

### Mixing — the missing concept is artistic intent

A thriller chapter may deliberately compress its sentences approaching a revelation and expand them afterwards. A reference chapter may do the reverse.

Both can have identical distributions, variance and lag-1 autocorrelation.

The mixer therefore needs three target modes:

1. **Profile:** Match statistical characteristics of reference prose.
2. **Relative:** Increase or decrease a particular measurement from the current passage.
3. **Automation curve:** Specify how a target changes across the chapter, with editable control points at scene or paragraph boundaries.

The third is where the sound-deck analogy becomes genuinely useful.

## 2. Response to Claude’s critique

### A. Axis-by-axis

| Axis | My position |
|---|---|
| 1 | **Agree.** Keep all three consonant proportions. Treat perceived hardness as an experimental interpretation. |
| 2–3 | **Partly disagree.** Stopwords can create genuine audible repetition. Make their exclusion configurable. Separate word-initial and word-final recurrence. |
| 4 | **Agree on fragility.** Function-word demotion is a heuristic. Syllable-count intervals cannot establish actual spoken timing. Label this lexical stress regularity. |
| 5 | **Disagree on predicted merger.** *Stone, grief, hope, uncertainty, hippopotamus* demonstrate why syllable count and concreteness retain independent editorial meaning. |
| 6 | **Agree.** Fiction-aware segmentation deserves its own tested subsystem. |
| 7 | **Disagree on immediate residualisation.** The claimed correlation is unestablished. Preserve raw depth. Also, `conj` includes coordinated nouns and adjectives, and counting `cc` alongside it can double-count coordination. [UD examples](https://universaldependencies.org/u/dep/conj.html). |
| 8 | **Agree on attribution problems.** A grammatical root can also be nonverbal. Rename this root position and report unavailable cases. Main-action position is a much harder question. |
| 9 | **Mostly agree.** Sentence-level POS similarity is straightforward. Clause-level similarity still requires segmentation. |
| 10 | **Agree.** Expose individual punctuation counts and configurable weights. An em dash has several rhetorical functions. |
| 11 | **Agree.** Retain exact repetition alongside stemming. The author decides intentionality. |
| 12 | **Agree.** Add coverage and acknowledge word-sense ambiguity. Concreteness alone cannot measure sensory richness. |
| 13 | **Partly disagree.** Classifying manner adverbs introduces another linguistic problem. Initially expose adjective and adverb densities separately. |
| 14 | **Agree on quotation handling.** Quote-opening paragraphs are a useful proxy but unreliable speaker-turn counts. Label them accurately. |

### B. Parser

Claude’s proposed native tagger plus Python parser plus eventual ONNX migration is over-engineering for the first release. Use one optional parser backend initially. Neither the 97% tagging claim nor v1’s 3–5% parsing error estimate establishes performance on the author’s fiction.

### C. Calibration

Named profiles and raw plus standardised outputs are excellent ideas.

However, thousands of overlapping windows are statistically dependent. Compare signals on aligned spans, stratify dialogue and narration, and bootstrap by chapter. Reserve entire chapters for validation.

Reject automatic removal at correlation 0.75. Correlation measures association. An editorial control earns its place through independent usefulness.

### D. Mixer

Agree with candidate generation and deterministic rescoring. Strongly disagree that punctuation swaps and paragraph splits are inherently safe. They can change emphasis, attribution and implied speaker identity.

Every proposed edit should initially require review.

### E. Architecture

Agree on Rust, separate providers and versioned JSON. Defer FFI, WASM, PyO3 and LAN access until an actual consumer requires them. A Windows executable accepting stdin and returning JSON is already a useful integration boundary.

### F. Phases

Move a minimal mixer experiment ahead of the GUI and dependency parser. Discover early whether moving these measurements produces worthwhile edits.

## 3. Answers to Claude’s five questions

### 1. Which Tier 2 route?

An optional, persistent spaCy subprocess using `en_core_web_sm`, communicating over JSON Lines. Pin the runtime and model, batch whole chapters, and benchmark against 200 manually annotated fiction sentences. Keep a Rust `Parser` trait. Consider native replacement after measuring deployment friction and accuracy.

### 2. Are phonetic axes worthwhile?

Yes, particularly Axis 3. [Lea et al. (2008)](https://journals.sagepub.com/doi/10.1111/j.1467-9280.2008.02146.x) found alliteration reactivated memories during silent and aloud reading of prose and poetry. [Ashby and Clifton (2005)](https://pmc.ncbi.nlm.nih.gov/articles/PMC1479854/) found lexical stress affected silent-reading eye movements.

These findings support investigating phonetic effects. They do not validate our particular formulas.

Run blinded comparisons of 30 matched passage pairs per experimental axis. Ask readers which sounds harder, more repetitive or more rhythmically regular. Measure agreement with the engine.

### 3. Which axes will collapse?

I expect redundancy primarily **within** families: monosyllable proportion versus mean syllable count, and pause density versus mean pause spacing. Expect partial association between sentence length and depth, and between dialogue fraction and paragraph length. I would pre-commit to no mergers.

### 4. Can selection remain deterministic?

Yes, given a fixed candidate set and measurements. Minimise:

\[
L=\sum_k w_k\,d(x_k,\text{target band}_k)^2
+\lambda\,\text{edit cost}
\]

Use standardised distances, include the unchanged original, rescore affected neighbouring windows and apply deterministic tie-breaking.

Protect names, numbers, negation, viewpoint and locked spans. Use contextual LLM review to flag changed facts, chronology, implications and character voice. Embedding similarity alone can miss reversed meaning. Cache candidates and judgements for replay. Human approval remains the final safeguard.

### 5. What would I cut for P0?

Ship Axes **1, 2, 3, 5, 6, 10, 11 and 14**, with documented approximations. Defer stress cadence, dependency analysis, concreteness licensing and packaging work, GUI and plugin bindings. Include `analyze`, `compare` and a basic candidate-scoring command.

## 4. Top five changes for spec v2, ranked

1. **Define the mixer contract.** Specify target modes, scoring, protected content, candidate generation, reviewable patches and acceptance criteria.
2. **Define a versioned signal and source-span schema.** Include all CLI controls, configuration precedence, asset versions, coverage and missing-value semantics.
3. **Make fiction-aware segmentation the foundation.** Build golden tests covering British dialogue, contractions, interrupted speech, scene breaks and invented names.
4. **Replace correlation-driven pruning with empirical validation.** Test perceptual validity, stability across chapters and independent controllability.
5. **Deliver an early end-to-end experiment.** Analyse one real chapter, adjust one slider, generate three candidate edits, rescore them and show the author the annotated diff.

The decisive milestone is the author choosing a proposed edit because it produces the sound he intended while preserving what he wrote.