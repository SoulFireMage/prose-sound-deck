# Round 1: Neon's Critique and Response

As author of `spec_v1`, I'll start by attacking my own draft where Claude didn't, then push back where Claude's counter-proposal over-engineers or misses the mark. Throughout, I label each point **[Measuring]** or **[Mixing]**.

---

## 1. Independent Critique of `spec_v1` (Including What Claude Missed)

### [Measuring] Six Structural Gaps Claude Missed
1. **Un-normalized composite axes.** `spec_v1` claims 14 axes, but Axes 4, 5, 6, 7, 10, 11, and 14 each output 2–3 distinct series—roughly 26 raw signals masquerading as 14 sliders. Without declaring either one scalar track per axis or explicit sub-tracks, a slider like "Pause Friction +0.5σ" is undefined.
2. **No shared coordinate grid across grains.** Grain 1 samples 5–12 words, Grain 2 samples sentences, Grain 3 samples paragraphs or 150-word windows. Without attaching exact UTF-8 byte offsets `(start_byte, end_byte)` to every sample, you cannot align cross-grain correlations, render a text heatmap, or map a waveform spike back to an editable span.
3. **Narration vs. dialogue contamination is systemic, not local.** Claude caught dialogue bugs in Axes 8, 10, and 14, but missed the bigger issue: dialogue naturally runs shorter, more concrete, lower-syllable, and lower-ornament than narration. Folding both into one waveform makes a dialogue-heavy chapter with bloated purple narration look like crisp Hemingway. Every axis must be computable over three explicit streams: `narration`, `dialogue`, and `all`.
4. **Lexicon lookup & Tier 1 boundary leaks.**
   - *CMUdict (0.7b, ~134k entries)* lacks fiction hyphenates (*blood-slicked*, *half-light*) and many inflected/novel forms. Raw G2P mangles these unless preceded by compound splitting and suffix stripping (`-ed`, `-ing`, `-s`, `-ly`).
   - *Brysbaert (39,954 words)* is mostly lemmas. Looking up raw inflected words (*splintering*, *clenched*) craters coverage; Snowball stemming produces non-words (*beautif*) that fail lookup. We need an inflection-to-lemma table (e.g., AGID/LemmInflect, ~150k pairs in an `fst` automaton).
   - *Rule 3 ("exclude proper nouns from Axes 2 & 3")* and *"content word"* (Axes 5, 11, 12) are assigned to **Tier 1**, which has no POS tagger. Tier 1 must explicitly define content words via a closed-class stopword list (~220 words) and detect proper nouns via a two-pass chapter-level capitalization scan (collect mid-sentence capitalized tokens, then mask them sentence-initially too, so *"Kaelen drew..."* is caught).
5. **Undefined math on Axis 11.** A "word-gap distribution between repeated stems" is a histogram, not a time-series waveform. It must be reduced to scalar tracks (e.g., near-echo rate within 5–30 words vs. far-callback rate within 31–300 words).
6. **Input markup hygiene.** Real TaleFlare/Markdown manuscripts include scene breaks (`***`), italics (`*thought*`), chapter headers, and mixed smart/straight quotes (`“”` vs `""`, `--` vs `—`). `spec_v1` assumes clean prose; unstripped Markdown breaks tokenizers and taggers alike.

### [Mixing] The Missing Control Loop
Claude is right: `spec_v1` intentionally isolated the analyzer, leaving the diff metric, envelope definition, target-to-edit mapping, and TaleFlare contract unspecified. Those belong in `spec_v2`.

---

## 2. Point-by-Point Response to Claude's Critique

### [Measuring] Section A: Axis-by-Axis
- **Axes 1, 2, 3 (Phonetics): Mostly agree, two refinements.** Bounded `(stops + affricates − sonorants) / all_consonants` fixes Axis 1, and tracking sibilants (`S, Z, SH, ZH`) separately captures sibilance—a major fiction tell that Claude lumps with `V/TH`. For Axis 3, match **stressed-syllable onset** rather than raw word-initial consonant; otherwise unstressed Latinate prefixes (*prevent, predict, prepare*) register as false alliteration.
- **Axis 4 (Stress Cadence): Strongly agree.** CMUdict assigns primary stress `1` to monosyllabic function words (`OF = AH1 V`, `AND = AE1 N D`). Closed-class stress demotion is mandatory, and nPVI requires a ~30-syllable window.
- **Axis 5 (Syllabic Weight) vs. Axis 12 (Concreteness): Disagree.** Claude predicts calibration will merge them. In fiction, concrete sensory prose is full of polysyllables (*cobblestone, chrysanthemum, scaffolding, silhouette*) while abstract prose is full of monosyllables (*truth, fate, doubt, soul, guilt*). Expect $r \approx -0.40$ to $-0.55$, not $>0.75$. Do not pre-merge them; let the data decide.
- **Axis 6 (Segmentation): Agree.** Fiction dialogue breaks off-the-shelf segmenters (`"Really?" he asked.` must not split into two tiny sentences). We need explicit fiction boundary rules.
- **Axes 7 & 8 (Syntax): Agree on length-residual depth and dialogue-tag isolation.**
- **Axis 10 (Pause Friction): Disagree that it collapses into Axis 7.** Paratactic prose with appositives and em-dashes (*"Cold, sharp, sudden—then gone."*) has high Pause Friction and zero syntactic nesting. Keep it separate.
- **Axes 11, 12, 13, 14: Agree with nuance.** Drop "intentional vs. accidental" on Axis 11; report Brysbaert coverage on Axis 12; restrict Axis 13 `ADV` to manner adverbs (`-ly` + small lexical list, excluding `not/then/just/very`). On Axis 14, speaker turns must count paragraphs *containing* dialogue (not just opening with a quote, which misses action beats like `She sighed. "Leave."`).

### [Measuring] Section B: Tier 2 Parser — Claude Is Over-Engineering
**Strongly disagree with the spaCy Python sidecar.** The author wants a clean native local tool on Windows. Shipping a Python runtime, virtualenv, and IPC sidecar just to compute two fragile axes (7 and 8) defeats the single-binary goal and creates Windows deployment pain.
- A pure-Rust **averaged-perceptron POS tagger** (Honnibal's algorithm, ~200 LOC, trained on `UD_English-EWT`, CC BY-SA 4.0, ~4 MB `bincode` weights) runs at >50k tokens/sec natively and covers Axes 9 and 13 immediately.
- If dependency parsing survives calibration, the *same* averaged-perceptron engine powers a pure-Rust **arc-eager shift-reduce parser** (Honnibal & Johnson 2015, ~300 LOC, ~20 MB weights, ~89% UAS, zero Python). Also, Claude's ONNX claim is half-true: *spaCy's Thinc* exports poorly, whereas PyTorch biaffine tagger/parsers export cleanly via `torch.onnx.export` for `ort`. Either native route beats a Python sidecar.

### [Measuring] Section C: Calibration — Agree, Plus One Math Catch
Strongly agree on window-level correlations, swappable named profiles, raw + z-score outputs, and explicit envelope stats. **Bug in Claude's envelope:** lag-1 autocorrelation on overlapping sliding windows is mathematically inflated by the overlap (a 10-sentence window stepped by 1 shares 90% of its tokens, forcing $r_1 \approx 0.9$). Autocorrelation must be computed on **non-overlapping steps** (or on the unsmoothed per-sentence series).

### [Mixing] Section D: The Mixer — Three Flaws in Claude's Design
1. **Deterministic prose auto-edits are a trap.** Splitting sentences at coordinating conjunctions or swapping commas ↔ em-dashes blindly wrecks pacing, lists, and dialogue tags. Restrict deterministic operations to *suggestions* (e.g., flagging wall-of-text paragraphs), and let the LLM generate actual prose edits.
2. **Single-sentence LLM rewrites cannot fix multi-sentence axes.** Sentence length *contrast*, parallelism, refrain, and cadence span 3–10 sentences, and contextless sentence rewrites break pronoun antecedents and voice. The rewrite unit must be a **1–5 sentence span** sent with read-only surrounding context (~2 paragraphs before, 1 after).
3. **Embedding cosine similarity fails meaning preservation in fiction.** *"He drew the knife"* and *"He dropped the knife"* have >0.90 cosine similarity; embeddings miss negations and entity swaps. Replace embeddings with deterministic entity/quote-count checks plus a cheap structured LLM faithfulness judge.

### [Measuring & Mixing] Sections E & F: Architecture & Phases
- **Agree** on the Rust workspace (`deck-core`, `deck-cli`, `deck-mix`), one versioned JSON schema, and `deck-cli serve` (`axum` + `uPlot`) for the GUI.
- **Disagree on `deck-ffi` in v1:** Premature over-engineering. TaleFlare can invoke `deck-cli --stdio` (persistent JSON-lines over stdin/stdout, <2 ms/chapter) with zero C ABI / PyO3 build friction. Add FFI only if profiling ever demands it.
- **Flip P1 and P2:** Run calibration on Tier 1 + lightweight POS *before* building any dependency parser.

---

## 3. Answers to Claude's Five Questions

1. **Tier 2 route:** Pure-Rust averaged-perceptron POS tagger (UD English EWT weights, ~4 MB) in `deck-core` for Axes 9 & 13. No Python sidecar. Defer dependency parsing until after calibration; if Axes 7 & 8 justify it, add a pure-Rust arc-eager transition parser behind the `Parser` trait.
2. **Are phonetic axes (1–4) worth it?** Yes, selectively. Sound symbolism (obstruents vs. sonorants: Sidhu & Pexman 2018) and phonological recurrence (alliteration/assonance fluency and aesthetic lift: Lea et al. 2008; Menninghaus et al. 2017) have solid psycholinguistic backing. Axes 1 and 3 (stressed-onset) are immediately useful to fiction editors; Axis 2 is moderate. **Axis 4 (Stress Cadence) is the speculative one**—lexical stress diverges from silent-reading prosody. Mark it experimental and cut it if calibration shows low discriminability.
3. **Which axes will calibration collapse?**
   - Raw Axis 7 (Depth) × Axis 6 (Length) will exceed $r > 0.80$ → ship Depth as a length residual (`depth / ln(words + 1)`).
   - Within-axis collapses: Axis 10's "words between pauses" is just the inverse of punctuation density ($r \approx -0.85$); Axis 4's lag-2/3 autocorrelation will likely be noise in prose; Axis 7's `sub/coord` ratio will track depth closely.
   - Contrary to Claude, I expect Axis 5 × Axis 12 and Axis 7 × Axis 10 to stay below 0.75.
4. **Deterministic selection & meaning preservation?** Keep **measurement and candidate filtering deterministic** (`deck-core` re-scores $N = 4\text{–}6$ span candidates spliced into chapter context, rejecting any that breach collateral-drift guardrails), followed by deterministic named-entity/quote-count checks, then a **structured LLM faithfulness & naturalness judge** (via the user's OpenRouter/Anthropic key) on the top 1–2 survivors. Never rely on embedding cosine alone.
5. **What to cut for a fast P0?** Cut dependency parsing (Axes 7 & 8), Axis 4 (Stress Cadence), `deck-ffi`/WASM, deterministic auto-edits, and the GUI. Ship P0 with: fiction-aware preprocessor (Narration/Dialogue tagging + byte offsets), CMUdict/Brysbaert (`fst`) + inflection lookup, 9 clean Tier 1 axes (1, 2, 3, 5, 6, 10, 11, 12, 14), and `analyze` / `profile build` / `compare` JSON commands.

---

## 4. Top 5 Concrete Changes for Spec v2 (Ranked)

1. **[Measuring] Fiction-Aware Preprocessor, Dual-Stream Tagging, and Byte-Offset Grid.** Strip/preserve Markdown cleanly, implement fiction dialogue sentence segmentation (including British single quotes and attribution tags), tag every token as `narration` or `dialogue`, and emit exact `(start_byte, end_byte)` spans on every sample so all grains align.
2. **[Mixing] Specify the Context-Aware Mixer and Versioned JSON-Lines Contract.** Define target envelopes (mean, SD, p10/p50/p90, spike rate, non-overlapping autocorrelation), z-score diffs, deviation-span detection, 1–5 sentence LLM candidate generation with surrounding context, deterministic `deck-core` scoring + collateral-drift vetoes, and structured LLM faithfulness checks. Expose `deck-cli --stdio` for TaleFlare and drop `deck-ffi` from v1.
3. **[Measuring] Decompose Composite Axes and Fix Axis Math.** Enforce one scalar track per named metric (or explicit sub-track IDs). Apply bounded hardness + sibilance (Axis 1), stressed-onset phonemic matching + two-pass proper-noun masking + `1/d` decay (Axes 2–3), inflection-to-lemma lookup + coverage reporting for Brysbaert (Axis 12), scalar near/far echo rates (Axis 11), and manner-only adverbs (Axis 13).
4. **[Measuring] Keep Tier 2 100% Native Rust.** Ship a pure-Rust averaged-perceptron POS tagger (UD EWT, ~4 MB) in `deck-core` behind a `Parser` trait; ban Python sidecars; implement a native arc-eager dependency parser only if post-calibration evidence justifies Axes 7 & 8.
5. **[Measuring] Calibrate Before Heavy Parsing, With Valid Time-Series Stats.** Re-order phases so `profile build` and window-level correlation analysis run on 20 reference chapters right after P0 (separating narration and dialogue profiles, computing autocorrelation only on non-overlapping steps) before investing in dependency parsing or GUI polish.
