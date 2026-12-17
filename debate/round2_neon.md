# Round 2: Neon's Review of Spec v2

`spec_v2` is a strong merge: separating Measure/Perceive/Mix, moving to named signals with byte-exact spans, and gating P2+ behind a real P1 mixing experiment fix the biggest gaps from Round 1. Below are my positions on §11, specific bugs/gaps in v2, and verdicts on Round 1 disagreements with Astra.

---

## 1. Answers to Section 11 Open Questions

1. **Dependency parser in P4 — Accept v2's compromise (sparingly).** Using an optional, pinned spaCy subprocess (`en_core_web_sm`) strictly as an offline P4 *experiment* is pragmatic: don't write a native arc-eager parser for experimental families 7–8 before proving readers notice them. **Hard rule:** spaCy stays outside the shipped binary; if families 7–8 survive validation, replace it with pure Rust (arc-eager or `ort` ONNX) before promoting them to `core`.
2. **POS tagger in P2 — Strongly agree with v2 (native Rust).** Families 9 and 13 are `core`, and TaleFlare needs a zero-dependency Windows executable. A ~200-LOC averaged perceptron on UD English-EWT (~4 MB weights) avoids Python packaging pain. Satisfy Astra's accuracy concern by evaluating it on the 200 hand-annotated fiction sentences as P2's exit gate.
3. **Concreteness in P0 — Keep in P0, decouple asset distribution.** Brysbaert (40k) + AGID is one of the highest-signal fiction axes and trivial to load once `deck-core` accepts asset bytes/paths. Simply don't commit the raw Brysbaert file into a public repository until redistribution terms are confirmed; load it from a local asset directory/fetch script for the author's local builds.
4. **Hard-check list in §8.2 step 6 — Too strict; split into Hard Rejects vs. Judge Flags.** Keep **locked spans**, **numbers**, **named entities**, and **narration/dialogue stream boundaries** as deterministic hard rejects. Demote **negation count** and **speaker-attribution count** to flags forwarded to the §8.2 step 7 LLM judge: *"not warm" → "cold"* or dropping a redundant `she said` are textbook prose improvements that flip counts without breaking meaning, while the judge still catches semantic inversions (*drew* vs. *didn't draw*).
5. **Wrong, missing, or over-built in v2 —** Seven concrete issues are detailed in §2 below; three affect P0's schema/math directly.

---

## 2. Wrong, Missing, or Over-Built in Spec v2

### [Measuring]
- **§5.2 (Wrong — schema bug):** Sample metadata uses scalar `"sentence": 41, "paragraph": 12`. Word- and syllable-grain windows (`sound.hardness`, `sound.assonance`) routinely cross sentence and paragraph boundaries. Change these to half-open or inclusive index ranges (`"sentences": [41, 42]`, `"paragraphs": [12, 12]`), and state in §5.3 whether word windows break at paragraphs or only at scene breaks (§3.6).
- **§4 (Missing — G2P stress & suffix recovery):** Stripping `-ed/-ing/-s/-ly/-er` directly fails on silent-`e` drops and doubled consonants (*gliding → glid*, *stopped → stopp*); add orthographic stem recovery before falling back to NRL. More critically, NRL outputs phonemes *without* lexical stress—yet P0's `sound.assonance` and `sound.alliteration` (§6) match **stressed** syllables. Define a deterministic fallback stress rule (e.g., primary stress on first non-prefix syllable) and flag G2P-derived stress so fantasy/invented words aren't silently dropped.
- **§6 (Missing & Over-built in P0):**
  - `sentence.contrast = abs(Δlen)/local mean` leaves `Δlen`, first-sentence boundary behavior (`null`), and the `local mean` window undefined. Specify `Δlen = len[i] − len[i-1]` and a trailing/centred N-sentence mean (or `(len[i] + len[i-1]) / 2`).
  - `echo.anaphora` and `echo.epistrophe` are **over-built for P0** and mathematically undefined (how many opening/closing tokens? adjacent sentences only?). Ship `echo.near`, `echo.far`, and `echo.exact_near` in P0; defer anaphora/epistrophe.
- **§7 (Missing — skew & sparse streams):** `sentence.length` and `pause.density` are heavily right-skewed; computing `|z| > 2` with raw mean/SD makes `-2σ` unreachable and over-flags long sentences. Either use robust z-scores (`median / MAD`) or document one-sided quantile thresholds (`< p05` / `> p95`). Also define a minimum sample floor per stream (e.g., `n ≥ 10` sentences) so low-dialogue chapters don't emit noisy `dialogue` z-scores.

### [Mixing & CLI]
- **§3.1–3.2 & §9 (Missing — Markdown-safe patching):** Stripping `*italics*` for analysis is right, but §8.2/§9 must specify that rewrite spans send the **original** UTF-8 slice (inline Markdown intact) to the LLM, and `deck apply` applies accepted patches in reverse byte-offset order while rejecting overlapping spans. Also expose `--quote-style`, `--pronounce`, and `--names` on `deck analyze` (§9 omits them despite §3.3 and §4).
- **§8.2 steps 2 & 5 (Wrong / Missing — mixer objective):**
  - Step 2 only detects runs where a signal leaves a level band. A flat, monotonous passage sits *inside* the `sentence.length` band yet fails the profile's **variance** envelope. Clarify that envelope-shape mixing targets rolling-contrast/dispersion signals explicitly, not just mean bands.
  - Step 5 leaves `bandₖ` (e.g., `[p25, p75]` vs. `±c·SD`) and `edit_cost` (specify normalized token/char Levenshtein distance) undefined, and lacks a **collateral-drift veto** (reject candidates that push any monitored non-target signal >1.5σ outside its band).

---

## 3. Resolution of Round 1 Disagreements with Astra

- **Advisory correlation report + chapter bootstrap (§7):** **Resolved acceptably — Astra was right.** Dropping automatic `r > 0.75` pruning in favor of human editorial judgment and chapter-bootstrapped CIs is stronger science.
- **Early P1 mixer experiment before GUI/Tier 2 (§10):** **Strongly endorse.** Astra's push to test whether moving a signal actually improves the author's prose before building a UI or parser is the smartest change in v2.
- **Stopwords in Families 2–3, raw vs. residual depth in Family 7, and manner adverbs in Family 13 (§6):** **Resolved acceptably.** Making stopword exclusion configurable (on by default) and emitting raw + refined signals side-by-side (`syntax.depth`/`depth_resid`, `orn.adv_density`/`manner_adv_density`) costs almost nothing and lets calibration settle the question.
- **Parser & Concreteness (§4, §10, §11):** **Resolved acceptably** under the conditions stated in §1 Q1–Q3 above.

---

Ready to build P0: no — lock three P0 details in `spec_v2` first: (1) change `sentence`/`paragraph` in §5.2 from scalars to ranges and clarify paragraph-boundary windowing in §5.3, (2) specify orthographic suffix recovery and fallback stress assignment for G2P in §4, and (3) define exact `sentence.contrast` math while deferring undefined `echo.anaphora`/`echo.epistrophe` out of P0.
