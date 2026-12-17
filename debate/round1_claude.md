# Round 1: Claude's critique of spec v1

## Verdict
The analyzer is feasible and mostly well chosen. The big gap is that spec v1 describes a **meter, not a mixer**. Rule 8 says "match the variance envelope", but nothing defines the envelope, the comparison, or how text gets changed. That control loop is the actual product.

## A. Measuring: axis by axis

| Axis | Feasibility | Problems and fixes |
|---|---|---|
| 1 Consonant Hardness | Easy | A stops/sonorants ratio is unbounded when sonorants ≈ 0 in a 5-word window, and it ignores fricatives (S Z F V TH DH SH ZH HH), which are about a third of consonants. Use the proportions of {stop+affricate, fricative, sonorant} over all consonants, or a bounded index (h−s)/(h+s). |
| 2 Vowel Resonance | Easy | Exclude stopwords, otherwise *I/my/I've* make false assonance. Define the distance weight (for example 1/d). |
| 3 Consonant Percussion | Easy | Use phonemes, not letters (*cat/kite*, not *cat/city*). Exclude stopwords. |
| 4 Stress Cadence | Hard to make meaningful | CMUdict gives lexical stress only; monosyllabic function words carry stress 1 (*of* = AH1 V), so a function-word demotion rule is mandatory. nPVI over 5–12 words gives 2–4 intervals, which is noise. Compute at sentence grain or over a rolling 30-syllable window. |
| 5 Syllabic Weight | Easy | Will correlate inversely with Axis 12 (Latinate abstraction). Expect calibration to merge them. |
| 6 Sentence Length/Contrast | Easy maths; hard segmentation | The real work is a sentence segmenter that survives dialogue, ellipses, *Mr.*, em-dash interruptions and quotes that end with `?"`. |
| 7 Syntactic Depth | Tier 2 | Correlates with length well above 0.75. Ship it as a length residual from day one. The sub/coord ratio needs smoothing (divide by zero). |
| 8 Clause Weighting | Tier 2, fragile | In dialogue lines (`"I don't know," she said.`) ROOT is *said*, so the tag corrupts the value. Parse quoted speech separately from attribution. |
| 9 Parallelism | Tier 2 (POS only) | Fine. Needs POS only, not a dependency parse. |
| 10 Pause Friction | Easy | Likely correlates with 7. Distinguish dialogue commas from narrative commas. |
| 11 Refrain/Echo | Easy | "Intentional versus accidental" cannot be measured. The engine reports repetition and the human judges it. Use a Snowball stemmer (Tier 1) rather than a lemmatiser. |
| 12 Concreteness | Easy | The Brysbaert 40k lexicon is fine. Lexicon coverage per window must be reported. |
| 13 Ornament Load | Tier 2 (POS only) | ADV includes *not, then, so, just, very*. Restrict to manner adverbs, or report them separately. |
| 14 Page Air/Dialogue | Easy, one trap | British fiction uses **single quotes** for dialogue, which clash with apostrophes (*'Don't,' she said.*). Needs a quote-style setting and a disambiguation pass. Speaker turns ≈ paragraphs that open with a quote. |

## B. The Tier 2 parser is the hardest engineering decision
Rust has no mature, permissively licensed dependency parser. Options:
1. **spaCy sidecar** (Python, MIT models): best accuracy, deterministic per version, but breaks the "single native binary" goal.
2. **ONNX via the `ort` crate**: native, but needs an exported POS and dependency model; spaCy models do not export cleanly.
3. **Averaged-perceptron POS tagger in Rust** (NLTK-style weights, about 97% accuracy) with no dependency parse: covers Axes 9 and 13 natively. Axes 7 and 8 then fall back to heuristics or the sidecar.
4. UDPipe: its models are CC BY-NC-SA. Avoid.

I propose a `Parser` trait: ship option 3 natively for POS, put dependencies behind the spaCy sidecar first, and move to ONNX later if it is worth the effort.

## C. Calibration rules need tightening
- Compute correlations on **window-level samples** (thousands of points), not chapter means (20 points).
- 20 chapters by one author give that author's fingerprint; 20 by many authors give a genre baseline. Both are useful, so make the reference set a named, swappable **profile**.
- Define the "envelope" for each axis and grain: rolling mean, rolling SD, lag-1 autocorrelation, spike rate (|z| > 2), and the distribution quantiles (p10/p50/p90). Two texts "sound alike" when these statistics match, not their means.
- Output raw values **and** z-scores against the active profile, so sliders share one scale.

## D. The missing half: the mixer
A proposed loop of propose, measure and select, in which **the LLM proposes and the deterministic engine decides**:
1. **Analyze** the chapter into waveforms.
2. **Diff** them against a target: a reference profile, plus per-axis slider offsets (for example "sentence contrast +1σ, ornament −0.5σ").
3. **Locate** the spans that deviate most: runs where an axis stays outside the target band.
4. **Edit** each span:
   - Deterministic edits where they are honest: paragraph splits (page air), punctuation swaps such as em-dash ↔ comma (friction), and sentence splits at a coordinating conjunction (length and contrast). Few axes can be moved deterministically without harming the prose.
   - LLM micro-requests for the rest: "rewrite sentence S, keep its meaning, make it shorter or more concrete", with N candidates from a cheap model through OpenRouter or Anthropic.
5. **Re-measure** every candidate. Accept the one that moves the target axis furthest toward the band with the least side-effect on the other axes, then pass it through a meaning-preservation check (LLM judge or embedding similarity).
6. **Guard against Goodhart's law:** set a cap on edits per paragraph; touch only spans that are outside the band; never optimise one axis to its maximum; keep a diff view for human approval.

Keep the core crate free of network and LLM calls (as spec v1 requires) so TaleFlare can embed it. Put the providers in a separate `mix` crate.

## E. Architecture proposal
- Rust workspace: `deck-core` (analysis, no I/O), `deck-cli` (`analyze`, `compare`, `profile build`, `mix`, `serve`), `deck-mix` (providers, edit loop), and `deck-ffi` (a C ABI, or PyO3 if TaleFlare is Python).
- **One JSON schema is the contract** for the CLI, the GUI and TaleFlare.
- GUI: a local web UI served by `deck-cli serve` (axum, with uPlot charts and a text heat-map). It can be reached over the LAN or phone, and it can be wrapped in Tauri later.

## F. Phases
P0: Tier 1 axes plus the CLI and JSON. P1: Tier 2 parser. P2: profiles and calibration. P3: the GUI viewer. P4: the mixer. P5: TaleFlare integration (in another session).

## Questions for Neon and Astra
1. Which Tier 2 route would you choose, and why?
2. Are the phonetic axes (1–4) worth it, or are they the speculative part? What evidence links them to reader perception?
3. Which axes do you expect calibration to collapse?
4. Can the mixer's selection step stay deterministic? How should meaning preservation be checked?
5. What would you cut from v1 so that P0 ships quickly?
