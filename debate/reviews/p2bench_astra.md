I found two serious issues involving manuscript privacy and the integrity of hand corrections. I also found sampling and downstream measurement errors that weaken the benchmark’s conclusions.

This was a static, read-only review. I ran no commands, opened neither restricted directory, and used synthetic examples throughout.

1. **Serious — The documented workflow can put manuscript text into the repository.**  
   `scripts/pos_benchmark.py:3–5,83–95,122–133` · `.gitignore:1–10` · `README.md:55`

   The example uses `--out bench`, but `.gitignore` does not exclude `/bench/`. Both `bench.json` and `sheet.txt` contain manuscript text. Unresolved-word diagnostics also print manuscript words to stderr.

   **Failing case:** Someone follows the example from the repository root and subsequently stages all outstanding changes. Both manuscript-bearing files are eligible for inclusion.

   **Fix:** Ignore `/bench/`, document an output directory outside the repository, and reject output paths inside the working tree unless they are explicitly designated private directories. Report unresolved items using sentence and word numbers alone.

2. **Serious — Repeating `prepare` can silently apply old hand corrections to unrelated words.**  
   `scripts/pos_benchmark.py:69,82–95,104–120`

   Preparation overwrites the sample and sheet but preserves an existing `fixes.txt`. Sentence IDs are positional and restart at `s001` every time.

   **Failing case:** A reviewer corrects `s001 3 ADJ`, then prepares a different sample in the same directory. The new third word could be a noun correctly identified by both taggers. Scoring will nevertheless treat it as a manually confirmed adjective.

   **Fix:** Refuse to replace an existing annotated benchmark without explicit confirmation. Bind corrections to a fingerprint of the ordered benchmark contents and verify it before scoring. Preserve existing annotations separately when preparing a new sample.

3. **Sampling can undershoot `--n`, exclude entire files and favour earlier sentences.**  
   `scripts/pos_benchmark.py:48–69`

   The ceiling quota is allocated independently to every file, with a global cutoff applied after sorting each sampled subset into source order. Unused quotas are never redistributed.

   **Failing cases:**
   - `--n 200` with eligible counts of 10, 200 and 200 produces only 144 sentences.
   - `--n 5` with four sufficiently large files produces contributions of 2, 2, 1 and 0.
   - With three sufficiently large files and `--n 200`, the third file supplies the earliest 66 of 67 randomly selected sentences. Its final eligible sentence can never be included.

   **Fix:** Allocate quotas using quotient and remainder, distribute spare places in seeded random file order, redistribute shortfalls, and select each file’s final quota before sorting. Report an explicit shortfall when the entire candidate pool is insufficient.

4. **The five intensifier results do not establish transform firing accuracy.**  
   `scripts/pos_benchmark.py:173–177` · `crates/deck-core/src/transform.rs:1239–1243,1458–1506` · `README.md:52`

   The benchmark checks whether the following word belongs to `{ADJ, ADV}`. The actual transform also checks intervening punctuation, dialogue eligibility, fixed expressions, negation, repeated intensifiers and the tag of *very* itself.

   **Failing case:** For synthetic *very, slowly*, both taggers can correctly identify the adverb and earn a matching decision. The transform rejects the intervening comma before reaching its head test. Similarly, a wrong tag on *very* can change the actual edit while leaving the benchmark result unchanged.

   **Fix:** Run the actual transform decision logic with each tag sequence, preserving original spans and dialogue information. Alternatively, narrow the README claim to five matching **next-word POS classifications**.

5. **The ornament calculations can count words in the numerator that are excluded from the denominator.**  
   `scripts/pos_benchmark.py:167–171` · `crates/deck-core/src/analysis.rs:796–810` · `crates/deck-core/src/text.rs:904`

   The engine constructs a filtered content-word collection and calculates all three numerators within it. Python filters only the denominator. Python’s `isdigit()` also accepts more characters than Rust’s `is_ascii_digit()`.

   **Failing case:** Ten ordinary content words plus a digit-leading compound tagged ADJ, such as synthetic `3-year-old`. With no other adjectives, the benchmark reports 10 adjectives per 100 content words. The engine reports zero.

   **Fix:** Construct the same filtered collection once and derive every numerator from it. Ideally export `is_number` in the CLI JSON. Also mirror the engine’s length and exclusion-list rules if reporting manner-adverb density.

6. **The pooled densities cannot establish that passage-level signals hold up.**  
   `scripts/pos_benchmark.py:158–171` · `crates/deck-core/src/analysis.rs:792–815` · `README.md:50,95`

   The script pools disconnected sampled sentences across drafts. The engine measures contiguous passage windows, with minimum coverage requirements. Aggregate agreement can conceal substantial local errors.

   **Failing case:** Two equal-sized passages have gold adjective densities of 5 and 25. A tagger reports 15 for both. The pooled density is exactly correct while the passage-level variation disappears completely.

   **Fix:** Describe the existing results as pooled sample densities. To validate the actual signal, annotate contiguous windows and report paired passage-level errors, including their distribution. The published figures alone do not establish preservation of the passage signal.

7. **Raw Markdown alignment can assign spaCy predictions to the wrong linguistic unit.**  
   `scripts/pos_benchmark.py:63,70–81` · `crates/deck-core/src/text.rs:290–356,862–866`

   The engine tokenises cleaned text while retaining enclosing original-byte spans. spaCy receives the raw document. Expanding a span to overlapping tokens can therefore include markup, or reuse a single spaCy token for multiple engine words.

   **Failing case:** Synthetic `re<i>build</i>ing` becomes one engine word, `rebuilding`. Its original span includes the HTML tags. spaCy sees the markup and may assign the benchmark word the tag of a separate fragment. An abbreviation such as `U.S.` can likewise produce two engine words overlapping one spaCy token.

   **Fix:** Expose the engine’s cleaned text and offset mapping, and run spaCy against that representation. Detect and report ambiguous many-to-one alignments instead of silently accepting them. Treat missing alignments separately from genuine predictions of `X`.

8. **Invalid correction coordinates are silently ignored.**  
   `scripts/pos_benchmark.py:105–120`

   Tags are validated, but sentence IDs and word numbers are not. The unresolved-disagreement check cannot detect a mistyped correction to an originally agreed word.

   **Failing case:** A reviewer writes `s001 0 VERB` intending to correct the first word. The entry is accepted, never used, and scoring can complete successfully with the original incorrect agreement.

   **Fix:** Build the set of valid sentence/word coordinates from `bench.json` and reject every invalid coordinate with its fixes-file line number. Retain the existing last-valid-entry-wins behaviour.

9. **The benchmark omits a required downstream comparison.**  
   `scripts/pos_benchmark.py:150–177` · `spec_v2.md:287` · `crates/deck-core/src/analysis.rs:711–751`

   The P2 benchmark specification explicitly requires family 9, `syntax.pos_parallel`. The script calculates no parallelism results and discards the original sentence indices and scene boundaries needed to establish adjacency.

   **Failing case:** Two sampled sentences separated by twenty omitted sentences cannot legitimately form a parallelism pair. The saved benchmark cannot distinguish that situation from an originally adjacent pair.

   **Fix:** Preserve original sentence indices, scenes and streams, sample enough genuine adjacent pairs, and compare the engine’s parallelism calculation under all three tag sequences. Document the missing evaluation until completed.

10. **Minor — Empty samples and zero-content samples cause division by zero.**  
    `scripts/pos_benchmark.py:134–141,167–171,185`

    **Failing case:** `--n 0`, or files containing no eligible sentences, eventually produces division by zero at line 139. A sample consisting entirely of function words can fail at line 171.

    **Fix:** Require a positive sample size, reject empty benchmark data with a clear diagnostic, and report unavailable density when the content denominator is zero.

11. **Minor — Some README statistics are not reproducible from the supplied scorer.**  
    `README.md:44–51` · `scripts/pos_benchmark.py:126–143`

    The per-tag figures are recall against gold-tag counts. The scorer has no calculation for the claimed 83% versus 82% after excluding particular adverbs.

    **Failing case:** Re-scoring the same annotated benchmark prints the ordinary ADV results but provides no way to obtain the published exclusion result or inspect its denominator.

    **Fix:** Label the per-tag columns as recall, publish the gold counts, and implement the exclusion calculation with an explicit definition and retained sample size. The reported exclusion figures may be correct, but this script cannot substantiate them.

### Checks that passed

- **UTF-8, CRLF and BOM:** The byte-to-character mapping at `scripts/pos_benchmark.py:52–62` is sound. Rust retains original byte positions, and Python decodes raw bytes without newline conversion or BOM removal.
- **CLI JSON spans:** `crates/deck-cli/src/main.rs:256–267` correctly forwards the engine’s original half-open spans.
- **Clitic merging:** The Python selection rule matches `crates/deck-core/src/pos.rs:606–609,636–643` when the underlying token alignment is valid.
- **Scoring:** Overall accuracy and gold-conditioned per-tag recall use the correct denominators. Unresolved disagreements prevent reporting, and later corrections override earlier ones as intended.

I could not independently verify the published numerical results without accessing private benchmark data. The findings above concern the implementation and what its measurements support.