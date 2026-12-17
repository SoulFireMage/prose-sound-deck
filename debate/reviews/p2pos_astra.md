## Findings

Read-only review of the changes against `spec_v2.md`. I did not run builds or tests. The examples below are derived from tracing the code, with explicit POS tags where the result depends on the model.

### High

**1. `crates/deck-core/src/pos.rs:313,324` — Malformed model can exhaust memory before validation**

A 12-byte file containing `DECKPOS1` followed by `FF FF FF FF` requests a dictionary with capacity for 4,294,967,295 entries. `HashMap::with_capacity` can abort the process before the reader discovers the missing records. The feature count has the same problem.

**Fix:** Bound both counts against remaining bytes and reasonable model-size limits before allocation. Use fallible reservation and return the existing damaged-model error.

**2. `crates/deck-core/src/pos.rs:554–559` — CoNLL-U multiword tokens lose their surface forms**

Consider these valid CoNLL-U rows, with tabs between columns:

```text
1-2	don't	_	_	_	_	_	_	_	SpaceAfter=No
1	do	do	AUX	_	_	0	root	_	_
2	n't	not	PART	_	_	1	advmod	_	_
3	.	.	PUNCT	_	_	1	punct	_	_
```

The reader discards the range row and reconstructs `do n't .`. Training and evaluation therefore receive two words where runtime tagging receives one. The existing fixture avoids this by putting `SpaceAfter=No` on `do`.

**Fix:** Preserve multiword range forms and their spacing, associate constituent gold tags with each reconstructed surface token, and add a fixture using actual range rows.

**3. `crates/deck-core/src/transform.rs:1481–1519` — Semicolon conversion corrupts HTML entities**

With `ran` and `stayed` tagged VERB, `He ran &amp; she stayed.` becomes `He ran &amp. She stayed.` The semicolon terminating the entity passes every clause guard.

**Fix:** Protect named and numeric HTML character references before punctuation matching. Add preservation tests for `&amp;`, `&#38;` and `&#x26;`.

**4. `crates/deck-core/src/transform.rs:1411–1435` — Intensifier deletion changes statements of preference into assertions**

Given `I would rather never see him again.` with `never` tagged ADV, the rule produces `I would never see him again.` The construction expresses a preference, and deleting `rather` changes its meaning.

**Fix:** Exclude preference constructions such as `would rather`, `I'd rather` and `she'd rather`, including contracted forms.

**5. `crates/deck-core/src/profile.rs:310–320,349–351` — Bootstrap intervals estimate a different statistic from the reported Spearman correlation**

Take three identical chapters, each containing three copies of each complete pair `(1,1)`, `(3,3)`, `(5,5)`, plus nine observations `(2,null)`.

The 27 complete pairs give **r = 1**. Every genuine chapter bootstrap resample also gives 1. The implementation ranks the first signal including the unmatched observations, then computes Pearson correlation on those ranks. It reports an interval of approximately **[0.944911, 0.944911]**.

Even without missing values, duplicating or omitting chapters changes the correct ranks.

**Fix:** Select complete pairs within each bootstrap draw and recompute their Spearman correlation, including tie ranks. An optimized implementation must account for resampled multiplicities.

### Medium

**6. `crates/deck-train/src/main.rs:43–54` — Invalid training input can overwrite a working model**

An empty training file, a training file containing only comments, or an explicit iteration count of zero succeeds. The trainer writes a model without learned feature weights. With an empty dictionary, ordinary words all resolve to ADJ through the lowest-ID tie break. The CLI subsequently reports the POS resource as available.

**Fix:** Reject zero iterations and empty training data. Validate the resulting model before replacing an existing file, preferably using a temporary file and atomic replacement.

**7. `crates/deck-core/src/profile.rs:239–246,257` — Floating-point averaging creates false ranks and perfect correlations**

Consider 20 sentences alternating between coverage by one window and three windows, with every window's signal value equal to `0.1`. The computed sentence means alternate between `0.1` and `0.10000000000000002`.

If sentence lengths alternate correspondingly, the code reports **r = 1** for a mathematically constant signal. Exact equality in `ranks` treats the rounding noise as a real difference.

**Fix:** Canonicalize sentence means before ranking, consistently with the engine's six-decimal sample precision, or calculate means from scaled integer values with exact tie comparisons.

**8. `crates/deck-core/src/profile.rs:252,282–288` — Public Spearman function panics on NaN**

```rust
spearman(&[(1.0, 1.0), (f64::NAN, 2.0), (3.0, 3.0)])
```

The rank sort calls `partial_cmp(...).unwrap()` on an unordered comparison. Profile construction also feeds all available sentence values into this sorter.

**Fix:** Reject non-finite observations or exclude entire non-finite pairs before ranking. Apply the same policy to profile statistics and bootstrap inputs.

**9. `crates/deck-core/src/analysis.rs:794–800` — Ornament densities use inconsistent content-word eligibility**

With `passage_words = 12`, consider `Very old dogs chase black cats through dark woods near stone walls.` Tag `Very` ADV and `through` and `near` ADP.

There are nine content words under the engine's definition at line 221. Adding every ADV back into the denominator makes `n = 10`, so the ornament signals produce values despite falling below their ten-content-word minimum. Conversely, stoplisted adjectives such as `same` can enter the numerator without entering the denominator.

**Fix:** Define one consistent eligible-word set for family 13 and use it for the minimum, denominator and relevant numerators. Document any intentional departure from the engine's content-word definition.

**10. `crates/deck-core/src/transform.rs:1452–1468,1507–1515` — A relative-clause verb satisfies the main-verb guard**

`I remembered two men: the man who left; the man who stayed.` becomes `I remembered two men: the man who left. The man who stayed.`

With `man` NOUN and `stayed` VERB, the right side passes `finite_clause`, although its only finite verb belongs to a relative clause. The opener check examines only `the`.

**Fix:** Exclude verbs inside identifiable relative or subordinate clauses from main-verb evidence. Skip ambiguous cases where an independent clause cannot be established.

**11. `crates/deck-core/src/transform.rs:1415–1435` — Intensifier deletion is not idempotent**

Using the existing test tagger, which assigns `very` ADV and `tired` ADJ:

- Input: `He was very very tired.`
- First pass: `He was very tired.`
- Second pass: `He was tired.`

The first `very` is protected by `FIXED_HEADS`, while the second is deleted. This violates §8.4's idempotence invariant.

**Fix:** Detect consecutive intensifiers as a group and either preserve the whole group or resolve it in one edit.

**12. `crates/deck-core/src/analysis.rs:792` — Ornament windows ignore paragraph boundaries**

Set `window_break_at = "paragraph"` and `passage_words = 20`. Supply two paragraphs of ten content words each, with all adjectives in the first paragraph and none in the second.

`orn.adj_density` returns one combined window across both paragraphs because `word_runs` receives `false`. Each paragraph independently qualifies for a half-size window, so the requested boundary should produce two separate measurements.

**Fix:** Pass `cfg.window_break_at == BreakAt::Paragraph` into `word_runs`, as the word-window signals already do at line 380.

VERDICT: fix first — findings 1–5 block on model safety, training fidelity, destructive edits and incorrect confidence intervals. Findings 6–12 also warrant correction before declaring P2 complete.