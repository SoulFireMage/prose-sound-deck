# Prose Sound Deck: Specification v2 (draft for Round 2 review)

Merged from spec v1 (Neon) and the Round 1 critiques of Claude, Neon and Astra.
Status: **draft**. Points marked ⚖ are still contested.

---

## 1. Purpose

The Prose Sound Deck does three separate jobs. Each job has its own success test.

| Job | Question | Success test |
|---|---|---|
| **Measure** | What properties does this passage have? | Deterministic, repeatable, mapped to exact source spans. |
| **Perceive** | Which properties change how the passage sounds to a reader? | Empirical: blinded reader comparisons and hold-out chapters. No signal is trusted on theory alone. |
| **Mix** | Which edits move those properties while keeping everything else? | The author picks a proposed edit because it gives the sound he wanted and keeps what he wrote. |

Spec v1 covered Measure only. v2 adds the signal contract, the calibration method and the mixer.

---

## 2. Architecture

Rust workspace:

| Crate | Role | I/O |
|---|---|---|
| `deck-core` | Preprocessing, resources, signals, profiles, scoring. Pure functions. | None: no network, no LLM, no file I/O beyond loading assets passed in. |
| `deck-mix` | Provider clients (OpenRouter, Anthropic, any OpenAI-compatible endpoint), candidate generation, LLM judge, the candidate cache. | Network |
| `deck-cli` | The `deck` binary: every command, every slider as a flag or config key, and a `--stdio` JSON-lines server mode. | Files, stdio |
| `deck-web` (P2) | `deck serve`: axum plus a static web UI (uPlot charts, text heat-map, diff review). Binds to localhost by default; `--lan` opts in to the network. | HTTP |

**Integration boundary for TaleFlare:** the `deck` executable, either as a one-shot command (JSON on stdout) or as `deck --stdio` (a persistent JSON-lines request/response stream). No C FFI, WASM or PyO3 in v2. Add them only if a real consumer shows a need.

**API keys:** read in this order: CLI flag, then the env vars `OPENROUTER_API_KEY`, `ANTHROPIC_API_KEY` and `OPENAI_API_KEY`, then `~/.prosedeck/keys.toml`. Keys never appear in output, logs or the cache.

---

## 3. Preprocessing: the foundation

Every later stage depends on this. It gets its own golden-test suite.

1. **Input:** UTF-8 plain text or Markdown. The preprocessor removes markup (headers, `*italics*`, `***` scene breaks, HTML comments) and keeps an **offset map** back to the original bytes.
2. **Normalisation for analysis only:** smart and straight quotes, `--` to `—`, ellipsis forms. The original text is never changed.
3. **Quote style:** `--quote-style double|single|auto`. Single-quote mode resolves the clash with apostrophes (`'Don't,' she said.`) with rules: contraction and possessive patterns, word-boundary position, and paragraph-level pairing.
4. **Fiction sentence segmenter:** handles `"Really?" he asked.` (one sentence), interrupted speech (`"I—"`), ellipses, abbreviations, action beats, and quotes that span paragraphs.
5. **Stream tagging:** every token is tagged `narration` or `dialogue`. Every signal can be computed per stream: `narration`, `dialogue` or `all`.
6. **Structure:** scene breaks start a new scene. Windows never cross a scene break.
7. **Golden tests:** at least 150 hand-checked fiction cases (British and American dialogue, contractions, interruptions, invented names, scene breaks). Some come from the author's own chapters.

---

## 4. Resources

| Resource | Use | Notes |
|---|---|---|
| CMUdict 0.7b | Phonemes and lexical stress | US pronunciation. Variant selection is deterministic (the first entry, unless a rule overrides it). |
| **Project pronunciation file** (`pronounce.toml`) | Invented names, places, fantasy words, UK variants | Each TaleFlare book can supply one. The overrides win. |
| G2P fallback | Unknown words | Order: compound split (hyphen) → suffix strip (`-ed -ing -s -ly -er`) and dictionary retry → NRL letter-to-sound rules. |
| VarCon (SCOWL) | UK→US spelling for lookup only | |
| Brysbaert concreteness (40k) | Concreteness | Lemma lookup through an inflection table (AGID). ⚖ Licence check before redistribution; personal use is fine. |
| Stoplist (versioned, about 220 closed-class words) | Defines "content word" in Tier 1 | |
| Proper-noun detector | Exclusion flag | Two passes: collect capitalised tokens that occur mid-sentence across the chapter, then mask those tokens everywhere. Plus an optional `names.txt`. |

Every sample reports **coverage**: the share of words found in the dictionary, found in the lexicon, and handled by the fallback.

---

## 5. Signal model

### 5.1 Signals, not "axes"
v1's 14 axes are **families**. Each family contains named **signals**. A signal is the unit for sliders, profiles and correlation.

Each signal declares: `id` (for example `sentence.length`), `family`, `unit`, `range`, `direction` (what "up" means), `grain`, `tier`, `status` (`core` | `experimental`), and `needs` (`none` | `pos` | `deps`).

### 5.2 Samples
```json
{ "signal": "sound.hardness", "stream": "narration",
  "span": [10234, 10311], "sentence": 41, "paragraph": 12, "scene": 2,
  "value": 0.31, "n": 14, "coverage": 0.93 }
```
- `span` is a half-open UTF-8 byte range into the **original** document.
- `value` may be `null` (not enough eligible units). Zero is never used in place of missing data.
- `n` is the number of eligible units, so the reader can judge reliability.

### 5.3 Windowing (all of it is configurable)
`size`, `stride`, `unit` (words | syllables | sentences | paragraphs), and `align` (centred | trailing). Default: windows are cut at scene breaks and not padded. Two series are kept: the raw per-unit series and the smoothed series. Autocorrelation is computed only on raw or non-overlapping series.

---

## 6. Signal catalogue

P0 = Tier 1, no parser. P2 = needs POS. P4 = needs a dependency parse.

| Family | Signals | Phase | Status | Notes |
|---|---|---|---|---|
| 1 Consonant texture | `sound.stop_frac`, `sound.fric_frac`, `sound.sonorant_frac`, `sound.sibilant_frac`, `sound.hardness` = (stop+affricate−sonorant)/all consonants | P0 | core | Window of 8 words by default |
| 2 Vowel resonance | `sound.assonance` | P0 | core | R = Σw·match / Σw over eligible pairs, w = 1/d; stressed vowels; also reports `same_word` matches separately; stopword exclusion is configurable (on by default) |
| 3 Consonant percussion | `sound.alliteration` (stressed-syllable onset), `sound.consonance` (word-final) | P0 | core | Same R formula. Proper-noun exclusion flag. |
| 4 Stress cadence | `stress.npvi`, `stress.ac2`, `stress.ac3` | P4 | experimental | Rename to "lexical stress regularity". Function-word demotion. Window of 30 syllables. Cut it if it fails the perceptual test. |
| 5 Syllabic weight | `word.syllables_mean` (content words), `word.mono_frac` | P0 | core | |
| 6 Sentence shape | `sentence.length`, `sentence.contrast` = abs(Δlen)/local mean | P0 | core | Per sentence |
| 7 Syntactic depth | `syntax.depth`, `syntax.depth_resid` = depth / ln(len+1), `syntax.subord_frac` | P4 | experimental | ⚖ Show the raw value and the residual side by side. Do not count `cc` together with `conj`. |
| 8 Root position | `syntax.root_pos` | P4 | experimental | Renamed from "clause weighting". Attribution tags are parsed apart from the quote. `null` when the root is not a verb. |
| 9 Parallelism | `syntax.pos_parallel` (adjacent sentences, normalised Levenshtein on coarse POS) | P2 | core | |
| 10 Pause friction | `pause.density` (weighted per 100 words), the individual counts `pause.comma` … `pause.dash`, `pause.span_mean` | P0 | core | Weights are configurable. Dialogue and narration commas are kept apart through the streams. |
| 11 Echo | `echo.near` (repeated stem, 5–30 words apart), `echo.far` (31–300 words), `echo.exact_near`, `echo.anaphora`, `echo.epistrophe` | P0 | core | Snowball stems plus exact forms. The engine reports repetition; the author decides whether it is intended. |
| 12 Concreteness | `lex.concreteness`, `lex.concreteness_cov` | P0 | core | Mean over content words. Coverage is always reported. |
| 13 Ornament | `orn.adj_density`, `orn.adv_density`, `orn.manner_adv_density` | P2 | core | Densities are per 100 content words. Manner adverbs = `-ly` minus a list of exceptions. |
| 14 Page air and dialogue | `page.dialogue_frac`, `page.para_words`, `page.turn_rate` (paragraphs that contain dialogue, per 1,000 words) | P0 | core | |

---

## 7. Profiles and calibration

- `deck profile build --name <n> chapters/*.md` builds, for each signal and stream: mean, SD, p10/p50/p90, spike rate (|z| > 2 on the raw series), lag-1 autocorrelation (on the raw series), and coverage. Profiles are named and swappable: "the author, Book 3", "genre baseline", and so on.
- Every output can include raw values **and** z-scores against the active profile.
- **Correlation report (advisory).** Correlations between signals are computed on aligned sentence spans, separately for each stream, with a bootstrap by chapter. ⚖ Automatic pruning at r > 0.75 is **dropped**: the report flags pairs and a human decides. A signal keeps its place by being independently useful as a control.
- **Validation.** Hold out whole chapters. Experimental signals must pass a blinded reader test (about 30 matched pairs) before they are promoted to `core`.

---

## 8. Mixer

### 8.1 Targets: three modes
1. **Profile:** match a named profile's envelope.
2. **Relative:** move a signal from where the passage is now (for example `sentence.contrast +1σ`).
3. **Automation curve:** control points per scene or paragraph (for example sentence length shrinks toward the reveal, then opens out). This is the "sound deck" mode proper.

### 8.2 Loop
1. **Analyse** the chapter.
2. **Find deviations:** runs where a signal stays outside its target band for k or more consecutive samples.
3. **Choose spans:** each edit unit is 1–5 sentences. The request also carries read-only context: about 2 paragraphs before and 1 after.
4. **Generate** N = 4–6 candidates through the provider. A cheap model is the default and can be changed. The prompt names the signal goal in plain language and the protected content.
5. **Score** every candidate, plus the original, by splicing it into the chapter and re-analysing the affected windows:
   L = Σₖ wₖ·d(xₖ, bandₖ)² + λ·edit_cost.
   Distances use z-units. Neighbouring windows are rescored. Ties are broken deterministically.
6. **Hard checks (deterministic):** names, numbers, negations, dialogue count and speaker-attribution count stay the same, and locked spans are untouched. A candidate that fails any check is rejected.
7. **Judge:** a structured LLM review of the top 1–2 survivors (facts, chronology, implications, POV, character voice), returning JSON. Embedding similarity is **not** used as the meaning check.
8. **Review:** the output is a patch set (JSON plus unified diff, with the signal deltas for each patch). **Every edit needs human approval** in v2. Nothing is applied automatically.
9. **Cache** the prompts, candidates and judgements, keyed by hash, so a run can be replayed deterministically.

**Limits:** at most m edits per paragraph; only spans outside the band are touched; no signal is pushed past its band.
**Deterministic edits:** none are applied. Deterministic rules only produce **suggestions** (for example "wall-of-text paragraph", "five sentences of near-equal length").

---

## 9. CLI (`deck`)

```
deck analyze  <file> [--signals …] [--stream narration|dialogue|all] [--window …] [--profile p] [--format json|csv|table]
deck compare  <file> --profile p          # deviations, flagged runs
deck profile  build|list|show
deck correlate --profile p                # advisory report
deck suggest  <file>                      # deterministic suggestions only
deck mix      <file> --target profile:p | --relative sentence.contrast=+1 | --curve curve.toml
              [--provider openrouter|anthropic|openai] [--model …] [--candidates 5] [--max-edits-per-para 2]
deck apply    <file> --patches patches.json --accept 3,7,9
deck serve    [--lan]                     # P2
deck --stdio                              # JSON-lines server for TaleFlare
```
Configuration precedence: built-in defaults < `deck.toml` < profile < CLI flags. Every slider is a key in `deck.toml`. All output carries a version block: schema version, engine version, the hash of each asset, and the parser version.

---

## 10. Phases and acceptance criteria

| Phase | Delivers | Done when |
|---|---|---|
| **P0** | Workspace, preprocessor and segmenter (with golden tests), resources, the P0 signals (families 1, 2, 3, 5, 6, 10, 11, 12, 14), `analyze` with JSON, CSV and table output | Golden tests pass. One of the author's chapters is analysed in under a second, with byte-exact spans. |
| **P1** | `profile`, `compare`, `correlate`, `suggest`, plus a **minimal mix experiment**: one signal, one chapter, 3 candidates, rescored, shown as an annotated diff | The author judges at least one proposal worth accepting. If none is, rethink the approach before building more. |
| **P2** | A native Rust averaged-perceptron POS tagger (families 9 and 13), and `deck serve` as a viewer: waveforms, heat-map, compare | |
| **P3** | The full mixer: all three target modes, the judge, the patch review UI, `--stdio` | |
| **P4** | Evidence-driven: the dependency parse (families 7 and 8) and stress cadence, only if calibration and the reader tests justify them | |
| **P5** | TaleFlare integration (in a separate session, against the `--stdio` contract) | |

---

## 11. Open questions for Round 2 (⚖)
1. **Dependency parser, if P4 happens:** native Rust arc-eager parser (Neon) or an optional pinned spaCy subprocess (Astra)? Proposed: run the spaCy subprocess as the **experiment** that decides whether families 7 and 8 earn their place at all, and go native only if they do.
2. **POS tagger in P2:** native averaged perceptron trained once on UD English-EWT (Neon), or the same spaCy subprocess (Astra)? Proposed: native, because families 9 and 13 are core and should not depend on Python.
3. **Concreteness in P0** (Neon, Claude) or deferred for licensing (Astra)? Proposed: include it for local use and check the licence before any redistribution.
4. Is the hard-check list in §8.2 step 6 right? It may be too strict: legitimate rewrites change negations, for example.
5. Anything in this v2 that you think is wrong, missing or over-built.
