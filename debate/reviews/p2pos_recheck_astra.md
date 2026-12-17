## Findings

Static review only. I read the source and both reviews without running commands, executing tests or modifying files. The transform examples below use the existing lookup tagger unless stated otherwise.

### 1. High — Non-finite values still panic during profile construction

**`crates/deck-core/src/profile.rs:82,148–149,240–248`** and **`crates/deck-core/src/stats.rs:32`**

**Failing input** — A report containing sample values `[1.0, NaN, 3.0]`. The public `profile::build()` reaches `partial_cmp(...).unwrap()` before the new correlation filtering. This is also reachable through `deck.toml` with `pause_weights.comma = nan` and a two-sentence chapter, which panics during analysis.

Furthermore, `sentence_values()` adds non-finite samples before filtering the resulting mean, discarding valid overlapping observations.

**Fix** — Reject non-finite pause weights during configuration validation. Filter non-finite samples before aggregation throughout analysis, profile construction and comparison.

### 2. High — An incomplete treebank can still replace a working model

**`crates/deck-train/src/main.rs:52–68`**

**Failing input** — A training split containing 1,000 copies of a one-word sentence tagging `dog` as `NOUN`, with one identical sentence in each of dev and test.

The dictionary learns `dog`, no feature weights are learned, dev accuracy is 100%, and the model replaces the existing file. Every unfamiliar ordinary word subsequently becomes `ADJ`.

**Fix** — Validate all three splits against expected EWT sizes or pinned checksums. Reject models without learned feature weights before replacement, regardless of dev accuracy.

### 3. High — Article repair changes quoted text outside the permitted scope

**`crates/deck-core/src/transform.rs:705–715,771–775`**

**Failing input** — `lex.intensifiers` on `He found "A" very old.`

Actual result: `He found "An" old.`

The backward scan treats the closing quotation mark as an opening mark. It mistakes the quoted letter for an article and edits it despite dialogue editing being disabled. Markdown labels such as `*A*` suffer the same corruption.

**Fix** — Check delimiter direction and position. Only look through opening delimiters belonging to the following word, and enforce dialogue scope during repair.

### 4. High — Markdown bypasses the negation and preference guards

**`crates/deck-core/src/transform.rs:1231–1234,1469–1476`**

**Failing inputs**

- `He was not *very tired*.` → `He was not *tired*.`
- `She would *rather slowly walk*.` → `She would *slowly walk*.`

`prev_tight()` rejects the opening emphasis marker, so neither guard sees the preceding word. The first edit strengthens the negation and the second removes the preference.

**Fix** — Use a preceding-word lookup that permits opening inline formatting for these semantic guards while retaining sentence boundaries and genuine punctuation barriers.

### 5. High — Contracted relative pronouns still produce sentence fragments

**`crates/deck-core/src/transform.rs:1521–1536`**, **`crates/deck-core/src/pos.rs:216–224`**

**Failing input** — `He liked the man who left; the man who'd stayed.`

Actual result: `He liked the man who left. The man who'd stayed.`

The tagger explicitly assigns `who'd` the tag `PRON`. The relative-clause check compares only exact `who`, allowing `stayed` to count as the main verb.

**Fix** — Recognise contracted relative introducers, including `who'd`, `who's` and `who'll`, before accepting subject or verb evidence.

### 6. Medium — Six-decimal rounding still creates false ranks

**`crates/deck-core/src/profile.rs:237–248`**

**Failing input** — Twenty sentences alternating between these covering-window values:

- `[0.300000, 0.000001]`
- `[0.300001, 0.000000]`

Both means are mathematically `0.1500005`. Binary floating-point addition places the first just below the rounding boundary. The results become `0.150000` and `0.150001`. A correspondingly alternating second signal produces a perfect correlation for a mathematically constant signal.

**Fix** — Accumulate sample values as integer millionths and round the mean using integer quotient and remainder arithmetic, including signed values.

### 7. Medium — Article repair introduces a second-pass phrase-map edit

**`crates/deck-core/src/transform.rs:636–644,771–775,1263–1300`**

**Failing input** — Enable only `lex.phrase_map`, with forced entries `answer → reply` and `a → one`, using the existing test pronunciation dictionary.

- Input: `It was an *answer*.`
- First pass: `It was a *reply*.`
- Second pass: `It was one *reply*.`

The expanded article repair creates a fresh match for the same transform, violating invariant 4.

**Fix** — Detect phrase-map entries that can be activated by automatic article repair and reject or skip conflicting edits. Add a two-pass regression fixture.

### 8. Medium — Model allocation can still panic on 32-bit targets

**`crates/deck-core/src/pos.rs:317–320,331–334`**

**Failing input** — `DECKPOS1`, followed by a little-endian dictionary count of `67,108,864` and 192 MiB of padding.

The byte-count check passes. On a 32-bit target, the required hash-table allocation exceeds the representable allocation size, so `HashMap::with_capacity` can panic before decoding the first record. The weights table has the same allocation pattern.

**Fix** — Use `HashMap::try_reserve` and map reservation failures to the damaged-model error. Apply practical model-size limits as well.

VERDICT: fix first — findings 1–5 block commit.