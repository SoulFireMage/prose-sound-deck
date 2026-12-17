# Prose Sound Deck: Specification v2.2

v2.1 added deterministic transforms, run modes and one-shot mode (§8.3–8.5) at the author's request. v2.2 folds in the Round 3 reviews (`debate/round3_*.md`): transform invariants and reclassifications, and the one-shot score gate with island reverts.

Merged by Claude (Opus 5.5) from two debate rounds with Neon (Gemini 4 Neon) and Astra (GPT 6.3 Astra), 2026-12-17. Round 3: both reviewers signed off P0 as ready to build. Both made sign-off for unattended mixing (P1) conditional on the transform and one-shot changes now in §8.4–8.5. Those changes were written to their specifications, but neither reviewer has seen v2.2 itself.
History: `debate/spec_v1.md` → Round 1 → `debate/spec_v2_draft.md` → Round 2 → this file. The decisions log is in §12.

---

## 1. Purpose

The Prose Sound Deck does three separate jobs. Each job has its own success test.

| Job | Question | Success test |
|---|---|---|
| **Measure** | What properties does this passage have? | Deterministic, repeatable, mapped to exact source spans, checked against hand-calculated fixtures. |
| **Perceive** | Which properties change how the passage sounds to a reader? | Empirical: blinded reader comparisons and hold-out chapters. No signal is trusted on theory alone. |
| **Mix** | Put a chapter in, set the sliders, get a changed chapter out. | One-shot: the output is better than the input on the targeted sliders, at an acceptable cost. Review: The author picks a proposed edit because it gives the sound he wanted and keeps what he wrote. |

---

## 2. Architecture

Rust workspace:

| Crate | Role | I/O |
|---|---|---|
| `deck-core` | Preprocessing, resources, signals, profiles, scoring. Pure functions. | None. Assets are passed in as bytes or paths. No network, no LLM. |
| `deck-mix` | Provider clients (OpenRouter, Anthropic, any OpenAI-compatible endpoint), candidate generation, the LLM judge, the cache. | Network |
| `deck-cli` | The `deck` binary: every command, every slider as a flag or config key, and a `--stdio` JSON-lines server. | Files, stdio |
| `deck-web` (P2) | `deck serve`: axum plus a static UI (uPlot waveforms, text heat-map, patch review). Binds to localhost by default; `--lan` opts in. | HTTP |

- **TaleFlare boundary:** the `deck` executable, either one-shot (JSON on stdout) or `deck --stdio` (persistent JSON-lines). No C FFI, WASM or PyO3 until a real consumer needs one.
- **API keys:** only from the env vars `OPENROUTER_API_KEY`, `ANTHROPIC_API_KEY` and `OPENAI_API_KEY`, or from `~/.prosedeck/keys.toml`. No key flags on the command line, because shell history leaks them. Keys never appear in output, logs or the cache.
- **Cache:** manuscript and LLM caching is configurable (`cache = on|off`), and `deck cache clear` empties it.

---

## 3. Preprocessing: the foundation

1. **Input:** UTF-8 plain text or Markdown. Markup (headers, `*italics*`, `***` scene breaks, HTML comments) is removed for analysis, and an **offset map** points back to the original bytes.
2. **Normalisation for analysis only:** smart and straight quotes, `--` to `—`, ellipsis forms. The original text is never changed.
3. **Quote style:** `--quote-style double|single|auto`. Single mode resolves the clash with apostrophes (`'Don't,' she said.`) using contraction and possessive patterns, word-boundary position, and paragraph-level pairing.
4. **Fiction sentence segmenter:** `"Really?" he asked.` is one sentence. It also handles interrupted speech (`"I—"`), ellipses, abbreviations, action beats, and quotes that span paragraphs.
5. **Streams:** every token is tagged `narration` or `dialogue`. Signals can be computed for `narration`, `dialogue` or `all`. In a filtered stream:
   - Tokens keep their **original positions**, so recurrence distances are not compressed.
   - **Adjacency breaks** across excluded material by default: two narration sentences separated by a conversation are not "adjacent" for contrast or parallelism, and a word or syllable window in a filtered stream does **not** straddle excluded material. Set `stream_bridge = true` to override.
6. **Structure:** windows never cross a scene break, and series from different scenes or chapters are never joined. Word and syllable windows may cross paragraph breaks by default (`window_break_at = scene|paragraph`).

---

## 4. Resources

| Resource | Use | Notes |
|---|---|---|
| CMUdict 0.7b | Phonemes and lexical stress | US pronunciation. Variants: deterministic first entry, unless an override says otherwise. Ambiguous words (*read, wind, lead*) are flagged. |
| `pronounce.toml` (per project) | Invented names, places, fantasy words, UK variants | Overrides win. TaleFlare books supply one. |
| G2P chain | Words not in the dictionary | See below |
| VarCon (SCOWL) | UK→US spelling, for lookup only | |
| Brysbaert concreteness | Concreteness | **Supplied by the user** from a local asset folder. If it is missing, the signal reports `resource_unavailable` and the rest of the analysis carries on. |
| AGID inflection table | Lemma lookup for concreteness | Same asset handling as Brysbaert. |
| Stoplist v1 (about 220 closed-class words) | "Content word" in Tier 1 | Versioned. |
| Names | Proper-noun masking | Two passes: tokens capitalised mid-sentence anywhere in the chapter are masked everywhere. Plus `names.txt` and the names in `pronounce.toml`. |

No asset is committed to a public repository until its redistribution terms have been checked.

**G2P chain (deterministic):**
1. Dictionary or override lookup.
2. Split hyphenated compounds and look up each part.
3. **Orthographic stem recovery:** strip `-ed -ing -s -es -ly -er -est`, then try the candidate stems: as stripped, with a silent `e` restored (*glid→glide*), with a doubled consonant undone (*stopp→stop*), and with `i→y` (*happi→happy*). Look up each one.
4. **Reattach the suffix phonemes with allomorph rules:** `-ed` → /t/ after voiceless, /d/ after voiced, /ɪd/ after t or d; `-s` → /s/, /z/ or /ɪz/; `-ing` → /ɪŋ/; and so on. The stem's stress is kept.
5. Otherwise, use the NRL letter-to-sound rules, then a **fallback stress rule**: primary stress on the first syllable that is not a known prefix (*re-, un-, de-, be-, a-*…). The result is marked `guessed`.

Coverage is reported per sample as a structured object (§5.2) with the classes `dict`, `override`, `reconstructed`, `guessed`, `missing`.

---

## 5. Signal model

### 5.1 Signals
v1's 14 axes are **families**, and each family contains named **signals**. Signals are the unit for sliders, profiles and correlation. Each signal declares: `id`, `family`, `unit`, `range`, `direction`, `grain`, `tier`, `status` (`core`|`experimental`), `needs` (`none`|`pos`|`deps`), and the meaning of `n`.

### 5.2 Sample
```json
{ "signal": "sound.hardness", "stream": "narration",
  "span": [10234, 10311], "sentences": [41, 42], "paragraphs": [12, 12], "scene": 2,
  "value": 0.31, "n": 14,
  "coverage": { "dict": 12, "override": 1, "reconstructed": 1, "guessed": 0, "missing": 0 } }
```
- `span` is a half-open UTF-8 byte range into the **original** document. `sentences` and `paragraphs` are inclusive index ranges.
- `value` is `null` when the number of eligible units is below the signal's minimum. Zero is never used in place of missing data.
- `n` is defined per signal, for example eligible consonants, eligible word pairs, or words.

### 5.3 Windowing
The settings are `size`, `stride`, `unit` (words|syllables|sentences|paragraphs), `align` (centred|trailing) and `window_break_at`. Edge windows are not padded. Two series are kept: **raw** (per unit or per window) and **smoothed**. Autocorrelation and spike statistics are computed on **disjoint** windows only, never on overlapping ones.

---

## 6. Signal catalogue

| Family | Signals | Phase | Status | Definition notes |
|---|---|---|---|---|
| 1 Consonant texture | `sound.stop_frac` `sound.fric_frac` `sound.sonorant_frac` `sound.sibilant_frac` `sound.hardness` | P0 | core | hardness = (stop+affricate−sonorant)/all consonants, so it lies in [−1, 1]. Window: 8 words. |
| 2 Vowel resonance | `sound.assonance`, `sound.assonance_same_word` | P0 | core | R = Σ w·match / Σ w over eligible pairs i<j in the window, w = 1/(j−i); stressed vowels; `null` if there are no pairs; `n` = eligible pairs. Stopword exclusion is configurable (on by default). |
| 3 Consonant percussion | `sound.alliteration` (stressed onset), `sound.alliteration_initial` (baseline), `sound.consonance` (word-final) | P0 | core | Same R. Stressed onset = the onset of the primary-stressed syllable, found by maximal-onset syllabification. Legal onsets = the set of word-initial consonant clusters attested in CMUdict (shipped as a versioned table). Clusters match on the full cluster, with partial credit of 0.5 for the first phoneme. Vowel-initial stressed syllables are not eligible. Proper-noun exclusion flag. |
| 4 Lexical stress regularity | `stress.npvi` `stress.ac2` `stress.ac3` | P4 | experimental | Function-word demotion; window of 30 syllables. |
| 5 Syllabic weight | `word.syllables_mean` `word.mono_frac` | P0 | core | Content words. |
| 6 Sentence shape | `sentence.length`, `sentence.contrast` | P0 | core | contrast_i = abs(len_i − len_{i−1}) / mean(len over the trailing min(5, available) sentences of the same run, including i); `null` for the first sentence of a scene or stream run. |
| 7 Syntactic depth | `syntax.depth`, `syntax.depth_resid`, `syntax.subord_frac` | P4 | experimental | resid = depth − predicted depth, from a log-linear fit on the active profile; raw is always shown. Coordination counts `conj` only. |
| 8 Root position | `syntax.root_pos` | P4 | experimental | The attribution tag is parsed apart from the quote; `null` when the root is not a verb. |
| 9 Parallelism | `syntax.pos_parallel` | P2 | core | Normalised Levenshtein on coarse POS between adjacent sentences, under the stream adjacency rules. |
| 10 Pause friction | `pause.density`, `pause.comma` … `pause.dash`, `pause.span_mean` | P0 | core | Weights are configurable; per 100 words. |
| 11 Echo | `echo.near`, `echo.far`, `echo.exact_near` | P0 | core | Stems come from Snowball English (Porter2). near = the fraction of eligible content tokens with at least one stem match 5–30 tokens back. Each token is counted once. far = the same, 31–300 tokens back. exact uses surface forms. |
| 11b Rhetorical echo | `echo.anaphora`, `echo.epistrophe` | P2 | experimental | Defined later: the opening and closing n-grams of adjacent sentences. |
| 12 Concreteness | `lex.concreteness` | P0 | core (optional asset) | Mean over lemmatised content words; coverage reported. |
| 13 Ornament | `orn.adj_density`, `orn.adv_density`, `orn.manner_adv_density` | P2 | core / manner: experimental | Per 100 content words. |
| 14 Page air | `page.dialogue_frac`, `page.para_words`, `page.dialogue_paras_per_1k` | P0 | core | |

---

## 7. Profiles and calibration

- `deck profile build --name <n> <chapters…>` records, for each signal and stream: median, MAD, p05/p25/p50/p75/p95, mean, SD, the spike rate (share of disjoint windows outside p05–p95), lag-1 autocorrelation on disjoint windows, coverage, and the **effective configuration hash**. A comparison against a profile built with a different configuration is rejected.
- **z-scores are robust:** (x − median)/(1.4826·MAD). The result is `null` when MAD = 0, or when the stream has fewer samples than its minimum (default 10 sentences).
- **Correlation report, advisory only:** correlations are computed on aligned sentence spans, separately for each stream, with bootstrap confidence intervals by chapter. Signals are never pruned automatically.
- **Validation:** whole chapters are held out. An experimental signal is promoted only after a blinded reader test (about 30 matched pairs).

---

## 8. Mixer

### 8.1 Targets
1. **Relative:** move signal S by Δ (in robust z) from the original passage. **P1 implements this mode for any number of P0 signals at once**, so a multi-slider preset works from P1.
2. **Profile:** match a profile's envelope (P3).
3. **Automation curve:** control points per scene or paragraph (P3).

### 8.2 Objective
Two terms are kept apart, because moving outliers into a band can destroy the variance a profile is supposed to keep:
- **Local loss** = Σₖ wₖ · d(xₖ, bandₖ)². The band is [p25, p75] of the profile by default, or current + Δ ± tolerance in relative mode.
- **Envelope loss** (P3) = the distance between the chapter's dispersion, spike rate and autocorrelation and those of the target.
- Total = α·local + β·envelope + λ·edit_cost, where edit_cost is the normalised character Levenshtein distance.
- **Collateral-drift veto:** a candidate is rejected if it pushes any monitored non-target signal more than 1.5 robust z further outside its band.

### 8.3 Three run modes, one preset

Every mode reads the same **mix preset** (`preset.toml` or JSON): targets, slider weights, the transforms switched on, protected content, provider and model. A host interface saves its sliders to a preset; any mode can then run it.

| Mode | Command | LLM calls | Human approval | Output | For |
|---|---|---|---|---|---|
| **Transform** | `deck transform` | 0 | No | The rewritten text plus a report | Free, instant, deterministic |
| **One-shot** | `deck mix --mode oneshot` | 1 per chunk (default), plus an optional repair pass | No | The rewritten text plus a report | Host software that wants "best guess, whole thing, cheap" |
| **Review** | `deck mix --mode review` | N candidates per span, plus the judge | Yes, per patch | A patch set | Host software that wants step-by-step choices |

Every mode follows the same pipeline: **analyse → deterministic transforms → re-analyse → LLM work (if the mode uses it) → re-analyse → report.**

### 8.4 Deterministic transforms

Where a change can be made programmatically, the engine makes it. No LLM is needed. Being deterministic is not the same as being editorially safe, so each transform is a registered operation that declares:
- `id`,
- its expected signal effect (an expectation only: the **measured** deltas are what gets reported),
- a `strength` or its own parameters,
- a **stream scope** (`narration` | `dialogue` | `all`),
- a **safety class**:
  - `safe`: on by default,
  - `opinionated`: off by default,
  - `user`: runs only with a user-supplied table.

**Invariants for every transform:**
1. Locked spans, protected literals (numbers, project names) and Markdown syntax (thematic breaks, `<!-- -->`, code spans, URLs, link targets) are masked **before** matching. They are never edited.
2. **Ambiguity means skip.** When a rule cannot decide, it does not fire. It logs the case as `skipped_ambiguous` in the report.
3. Lexical and `tag.*` transforms default to **narration only**, so a character's spoken voice is left alone. Dialogue scope is opt-in.
4. Transforms are **idempotent**: running one twice gives the same text as running it once. Replacements within a pass never cascade (a replaced span is not matched again).
5. A **repair pass** runs after any deletion or replacement: `a`↔`an` agreement, sentence-initial capitals, doubled spaces and spaces before punctuation.
6. Transforms run in a fixed, documented order. Each edit is logged with its byte span, rule and before/after text.

| Transform | Class | What it does | Guards |
|---|---|---|---|
| `typo.whitespace` | safe | Collapses double spaces, trims trailing space, normalises blank lines around scene breaks | Preserves Markdown hard breaks (two trailing spaces) |
| `typo.curly_quotes` | safe | Straight → curly quotes and apostrophes | Skips measurements (`5'11"`), leading elisions (`'cause`, `'90s`) and code |
| `typo.dashes_ellipses` | safe | `--` → `—`, `...` → `…`, with house-style spacing | Skips `---` and `***` thematic breaks; four dots = full stop plus ellipsis |
| `typo.quote_style` | opinionated | Converts double ↔ single quote style, swapping nested quotes too | Skips the paragraph if apostrophe pairing is ambiguous |
| `para.split_speaker` | opinionated | Starts a new paragraph when a second quote is introduced by a **different named subject** | Never splits after an action beat by the same subject (`"Wait," Mara said, grabbing his arm. "Did you hear?"`); ignores inline quoted terms |
| `para.split_long` | opinionated | Splits narration paragraphs over N words at the sentence boundary nearest the middle | Narration only |
| `punct.semicolon_to_stop` | opinionated, P2 | `; ` → `. ` plus a capital | Both sides need a finite **main** verb (POS), with no relative pronoun at the clause start. Skips any sentence with 2+ semicolons, which is likely a list. |
| `punct.parens_to_dashes` | opinionated | `(aside)` → `—aside—` | Mid-sentence only. Skips sentence-final asides, parenthetical whole sentences, nested brackets, sentences that already contain a dash, and labels such as `(Chapter 3)` |
| `tag.said_bookism` | opinionated | Explicit mapping table only (*retorted, opined, exclaimed* → *said*) | Leaves acoustic verbs (*whispered, shouted, stammered*) alone by default. Skips when followed by a preposition other than *to* (*barked at her*). |
| `tag.drop_adverb` | opinionated | Removes an adverb right after a dialogue tag | Only adverbs on a curated manner list (*softly, angrily*…). Skips *finally, only, quietly*-in-stealth via the list, and any adverb followed by a complement (*loudly enough to…*). |
| `lex.intensifiers` | opinionated, P2 | Deletes *very, really, rather, somewhat* before an ADJ or ADV (POS) | Skips after a negation (*not very*, *not quite*); *quite* is excluded by default; *very* as an adjective (*the very man*) is skipped. Article repair follows. |
| `lex.phrase_map` | user | A user find → replace table (whole word, case-preserving): AI-isms, house style, ASD-STE100 vocabulary, UK/US | Each entry may carry a POS or context constraint (*fall* → *autumn* only as a NOUN); entries without one apply only as multi-word phrases unless marked `force`. No cascading. |
| `lex.contractions` | opinionated | Expands or contracts from explicit tables | Ambiguous forms (*'s*, *'d*) are skipped |

**Never done deterministically:** synonym substitution for sound (phonetic signals), sentence merging, clause reordering, or anything that needs meaning. Those go to the LLM.

**Tests:** every transform has before/after fixture pairs, must-not-fire fixtures (each failure case quoted in this table) and an idempotence test.

### 8.5 One-shot mode

Purpose: one complete rewrite, at the lowest cost, with no waiting. A best guess, taken on trust.

1. Analyse the **original** and freeze the targets against it. Relative targets mean "relative to the original". Keep two baselines: `original` and `post_transform`. Apply the preset's transforms, then re-analyse. **If every target is already met, make zero LLM calls.**
2. **Compile a mix brief** from the residual deviations. This is deterministic: slider targets and measured gaps are turned into plain-language instructions, for example *"Sentence lengths are too uniform in ¶4–9: vary them, median about 14 words with occasional long sentences. Cut adjectives by about a third. Prefer concrete sensory nouns. Keep every name, number and line of dialogue meaning."* Flagged spans are listed by paragraph number with a short note each.
3. **Group flagged paragraphs into islands:** contiguous runs of flagged paragraphs. Each island is the unit for rewriting, reverting and repair, so a revert never tears pronouns or beats in the middle of a run.
4. **Scope** (`--scope`):
   - `flagged` (the default): send the islands with deduplicated read-only context, using XML-style delimiters (`<p id="4">…</p>`), not JSON-escaped strings. Batches are capped at about 1,500 words of rewrite text each and split at island or scene boundaries.
   - `full`: one call per chunk (a scene, or about 2,000 words). Each chunk gets the previous chunk's rewritten tail as context.
   - **Auto-switch:** a scene where more than 60% of words are flagged is sent as `full`, because that is cheaper and flows better than flagged-plus-context.
   - **Malformed replies:** a missing, duplicated or unknown paragraph ID, or a broken delimiter, reverts that island. Nothing is guessed.
5. **Score gate** (deterministic, free, under a second): splice the rewritten islands in and rescore the **whole chapter**. Revert an island to `post_transform` if it:
   - fails a hard check (§8.6 step 6),
   - does not move its target signal in the requested direction, or overshoots the band,
   - raises the §8.2 objective,
   - trips the collateral-drift veto (more than 1.5 robust z),
   - falls outside length-ratio bounds (default 0.6–1.5× the original words, which catches summarising),
   - or, unattended, changes the negation count or attribution count. This is a warning promoted to hard by default in one-shot; the preset can relax it.

   Then rescore the combined result. If the assembled chapter scores worse than `post_transform`, revert islands greedily, worst first, until it no longer does. **The output is never worse on the objective than the transformed input.**
6. **Optional repair** (`--repair 0|1`, default 0): one more batched call for the reverted islands only, with the gate's reasons included in the brief.
7. **Output:** the final text, plus a report: the signals at `original`, `post_transform` and `final`; the transforms applied and skipped; each island's fate (kept, reverted and why, repaired); targets left unmet; warnings; and the estimated versus actual tokens and cost.

**Cost control:**
- `--dry-run` prints the planned calls and estimated tokens and cost without calling anything.
- `--max-calls`, `--max-cost`, and input/output token budgets per batch stop the run before it goes over.
- `--max-islands n` spends only on the n worst deviations.
- The LLM judge is **off** by default in one-shot (`--judge` turns it on). Without it, meaning preservation rests on the hard checks and the score gate, and the report says so.

**Preset support:** a preset that uses sliders or modes the current phase does not implement is **rejected with an error** naming them. Sliders are never silently ignored.

### 8.6 Review mode loop
**Coordinates:** deterministic transforms are presented as their own patch group (one patch per rule, which can be accepted or rejected as a group or one at a time). LLM patches address the **post-transform** text. An offset map from the original to the post-transform text is kept, so every patch can be shown against the original as well. Rejecting a transform patch invalidates any LLM patch that overlaps it, and those are regenerated.

1. Analyse the chapter, apply the preset's transforms, then re-analyse.
2. Find runs that need work: runs outside the band, plus (in profile mode) flat runs whose dispersion is below the envelope.
3. Pick spans of 1–5 sentences. The LLM receives the **original** text slice (inline Markdown intact) plus read-only context: about 2 paragraphs before and 1 after.
4. Generate N = 4–6 candidates. The default model is cheap and configurable.
5. Splice in each candidate, plus the unchanged original, and **rescore the whole chapter**: this is the correctness baseline, and optimisation comes later. Ties are broken deterministically.
6. Checks, at three levels:

   | Level | Default contents | Outcome |
   |---|---|---|
   | Hard | Locked spans, numbers, project names (`names.txt`/`pronounce.toml`), the narration/dialogue boundary, a valid patch boundary | Reject |
   | Warning | Other capitalised names, negation count, quote boundaries, attribution count | Flag for review, and pass to the judge |
   | Semantic | Agency, facts, chronology, implications, viewpoint, voice | Structured LLM judge, returning JSON |

   Any warning can be promoted to hard in `deck.toml`.
7. Judge the top 1–2 survivors.
8. **Patch set:** each patch carries the original document hash, its byte range, the expected source text, the replacement, the signal deltas and the judge verdict. **Every patch needs human approval.**
9. **Apply:** reject patches that are stale (the hash or the expected text no longer matches) or that overlap. Apply in reverse byte order, then **rescore the combined accepted set** and warn if the patches interact badly.
10. Cache the prompts, candidates and judgements by hash, so a run can be replayed.

`deck suggest` lists flagged spans and *possible* transforms without changing anything. It is useful for previewing what the opinionated transforms would do.

---

## 9. CLI

```
deck analyze  <file> [--signals …] [--stream narration|dialogue|all] [--window …]
              [--quote-style double|single|auto] [--pronounce p.toml] [--names names.txt]
              [--profile p] [--format json|csv|table]
deck compare  <file> --profile p
deck profile  build|list|show
deck correlate --profile p
deck suggest  <file>
deck transform <file> [--preset p.toml] [--only typo.quotes,para.split_speaker,…] [--out f]
deck mix      <file> --preset p.toml | --relative sentence.contrast=+1 | --target profile:p | --curve c.toml
              --mode oneshot|review
              oneshot: [--scope flagged|full] [--repair 0|1] [--judge] [--dry-run] [--max-calls n] [--max-cost £] [--out f]
              review:  [--candidates 5] [--max-edits-per-para 2]
              both:    [--provider openrouter|anthropic|openai] [--model …]
deck apply    <file> --patches patches.json --accept 3,7,9
deck cache    clear
deck serve    [--lan]
deck --stdio
```
`--stdio` one-shot request: `{"op":"mix","mode":"oneshot","text":"…","preset":{…}}` → `{"text":"…","report":{…}}`.
Precedence: built-in defaults < `deck.toml` < profile < preset < CLI flags. All output carries a version block: the schema version, the engine version, the asset hashes, the parser version, and the configuration hash.

---

## 10. Testing

- **Segmentation golden tests:** at least 150 hand-checked fiction cases, some from the author's chapters.
- **Numeric fixtures:** hand-calculated expected values for every P0 signal on small passages, including `null` and missing-data cases.
- **End-to-end fixture:** a short manuscript that mixes dialogue and narration, with the exact expected JSON.
- **Transform fixtures:** for each transform, before/after pairs, must-not-fire cases and idempotence.
- **One-shot fixtures:** a recorded LLM reply (from the cache) replayed through the score gate, including malformed IDs and a harmful island that must be reverted.
- **POS benchmark (P2 exit):** 200 hand-annotated fiction sentences. The native tagger is compared with a spaCy baseline, with **ADJ/ADV accuracy reported separately**, plus the **downstream difference** in families 9 and 13 and in the POS-checked transforms' firing decisions.
- **Dependency benchmark (P4):** the same 200 sentences with hand-checked heads, covering dialogue, fragments and interruptions, before families 7 and 8 are trusted.

---

## 11. Phases

| Phase | Delivers | Done when |
|---|---|---|
| **P0** | Workspace, preprocessor and segmenter, resources and the G2P chain, the P0 signals (families 1, 2, 3, 5, 6, 10, 11, 12, 14), `analyze` | The golden and numeric fixtures pass. One of the author's chapters runs in under 1 second with byte-exact spans. |
| **P1** | `profile`, `compare`, `suggest`, presets, **`deck transform`** (all transforms except the two marked P2), and **one-shot mode** (multi-signal relative targets, islands, the score gate, `--scope flagged|full` with auto-switch, `--dry-run`, cost caps, `--stdio` for one-shot) | The author runs one-shot on 3 real chapters and judges the output better than the input on the targeted sliders, at a known cost per chapter. If it isn't better, rethink the approach before building more. |
| **P2** | Native averaged-perceptron POS tagger (trained offline on UD English-EWT; the training pipeline is separate from the binary), the POS-checked transforms, families 9, 11b and 13, `correlate`, and the `deck serve` viewer | The POS benchmark passes. |
| **P3** | Review mode (candidates, judge, patches, `apply`), profile and curve targets, envelope loss, the review UI, full `--stdio` | |
| **P4** | Experiment: a pinned spaCy subprocess (offline, not shipped) for families 7 and 8, plus stress cadence. A native replacement is built only if they pass validation, and before they are promoted to core. | |
| **P5** | TaleFlare integration, in a separate session, against `--stdio` | |

---

## 12. Decisions log

| Question | Decision | Proposed by |
|---|---|---|
| Analyzer only, or a mixer as well? | Mixer, with "propose, measure, select" and human approval | Claude; refined by all three |
| Rewrite unit | 1–5 sentences with context, not single sentences | Neon |
| Meaning check | Three check levels plus an LLM judge; no embedding similarity | Neon, Astra |
| Prune signals at r > 0.75? | No. The correlation report is advisory. | Astra |
| Overlapping-window autocorrelation | Disjoint windows only | Neon, refined by Astra |
| Narration and dialogue | Separate streams; adjacency breaks across excluded material | Neon, refined by Astra |
| Target modes | Relative, profile, automation curve | Astra |
| Local loss vs envelope | Kept as separate terms | Astra, Neon |
| POS tagger | Native Rust perceptron, benchmarked against spaCy | Neon, with Astra's conditions |
| Dependency parser | Offline spaCy experiment first; native only if it earns it | Astra, with Neon's conditions |
| Concreteness | P0, from a user-supplied asset | Neon, with Astra's conditions |
| FFI, WASM, PyO3 | Deferred; the `--stdio` executable is the contract | Neon, Astra |
| Python sidecar for core signals | Never | Neon |
| z-scores | Robust (median/MAD) | Neon |
| Depth "residual" | A real regression residual, not a ratio | Astra |
| Build order | A mix experiment in P1, before the GUI and the parsers | Astra |
| Deterministic edits | Allowed as registered transforms with safety classes; `opinionated` ones are off by default (this reverses draft v2's "suggestions only") | The author |
| Run modes | Transform (0 calls), one-shot (no approval, about 1 call per chunk), review (per-patch approval), all from one preset | The author |
| What P1 tests | One-shot on real chapters (cheaper and closer to how it will be used) instead of the review loop | The author, Claude |
| Transform safety | Masks applied before matching; ambiguity means skip; narration-only default; idempotent; article and capital repair | Neon, Astra |
| `para.split_speaker`, quote-style conversion | Demoted from `safe` to `opinionated` | Neon, Astra |
| One-shot quality | A free deterministic score gate; island-level reverts; output never worse than the transformed input on the objective | Neon, Astra |
| One-shot cost | Island batching with token caps; auto-switch to `full` above 60% flagged; zero calls if transforms already meet the targets | Neon, Astra |
| Unsupported preset sliders | Rejected with an error, never silently ignored | Astra |
