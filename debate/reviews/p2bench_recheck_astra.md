**The two original serious findings are fixed in ordinary use.** The sampling and density calculations are also substantially improved. I would still withhold full P2 benchmark sign-off because the required downstream comparisons remain incomplete.

I performed a static, read-only review. I ran no commands, opened neither restricted directory, and used synthetic examples throughout. I could check the calculations behind the README figures, but could not independently verify the figures themselves.

## Earlier findings

A refers to Astra’s review and N to Neon’s.

1. **A1, N1 — Fixed. Manuscript privacy.** `scripts/pos_benchmark.py:3–8,75–78,108–109,215–220`  
   The documented destination is ignored, ordinary in-repository destinations are rejected after path resolution, and unresolved diagnostics contain coordinates only. There is a separate linked-file edge case below.

2. **A2, N8 — Fixed. Stale corrections.** `scripts/pos_benchmark.py:81–82,110–113,156–167,175–201`  
   Preparation protects existing corrections unless explicitly forced. Scoring recomputes the ordered sample fingerprint and checks the corrections header against it. The original silent reassignment scenario is closed.

3. **A3, N4 — Fixed. Sampling and quotas.** `scripts/pos_benchmark.py:85–100,121–136`  
   `quotas()` correctly redistributes shortfalls, caps the total at available capacity and randomises remainder allocation. The earlier `[10, 200, 200]` example with `n=200` now yields `[10, 95, 95]`. Selection precedes sorting, removing the positional bias.

4. **N2 — Fixed. Contractions and hyphenated possessives.** `scripts/pos_benchmark.py:53–72`  
   The revised merge rule handles the previously reported contraction and possessive examples correctly. Trailing clitics are removed before choosing the first or last token.

5. **A7, N3 — Not fixed in full. Markdown alignment.** `scripts/pos_benchmark.py:58–63,139–151`  
   Ordinary emphasis, BOM removal and alignment accounting improve matters considerably. Shared tokens and missing predictions are distinguished. However, mid-word markup can still split an engine word into unrelated spaCy fragments, and the heading implementation introduces additional discrepancies described below.

6. **A4, N5 — Fixed for the narrower README claim. Downstream firing comparison still outstanding.** `README.md:53`, `scripts/pos_benchmark.py:289–296`  
   The results are explicitly described as a four-case head classification check. That is defensible, subject to the adjacency bug below. Neither transform’s actual firing decisions are evaluated.

7. **A5, N6 — Fixed. Density arithmetic.** `scripts/pos_benchmark.py:267–274`, `crates/deck-cli/src/main.rs:267`  
   Both numerators now come from the same content collection as their denominator. The exported Rust number flag eliminates the character-class discrepancy.

8. **N6 — Declined-acceptable. Manner adverbs.** `scripts/pos_benchmark.py:265–274`  
   Removing the inaccurate approximation is reasonable. The README no longer reports that measure.

9. **A6, N6 — Fixed for the published claim. Passage-level validity.** `README.md:50`, `scripts/pos_benchmark.py:257–265`  
   The README correctly limits its conclusion to pooled bias and explicitly disclaims passage-level validation.

10. **A8, N8 — Fixed. Invalid correction coordinates.** `scripts/pos_benchmark.py:180–199`  
    Unknown sentence IDs, zero and out-of-range word numbers, malformed ordinary entries and unknown tags are rejected. Later valid corrections still win. A malformed-input edge case remains below.

11. **A9, N6 — Not fixed. Family 9 downstream comparison.** `scripts/pos_benchmark.py:275–288`, `spec_v2.md:287`  
    The opening-class check is useful and its coarse mapping matches Rust. It does not calculate `syntax.pos_parallel`. Two adjacent sentences can receive the same incorrect class substitution at corresponding positions, preserving their mutual similarity despite both opening checks failing. Compare genuine adjacent, same-scene pairs using the engine’s normalised Levenshtein calculation in `crates/deck-core/src/analysis.rs:722–750`.

12. **A10, N10 — Fixed. Empty samples, zero denominators and span lookup.** `scripts/pos_benchmark.py:106–107,137,221–222,268–271`  
    Nonpositive sample requests are rejected, empty scored samples fail cleanly, unavailable densities are displayed appropriately, and sentence offsets use direct indexing.

13. **A11, N7, N9 — Fixed. Metric labelling and adjusted adverb recall.** `scripts/pos_benchmark.py:228–253`, `README.md:44–51`  
    Recall, precision, F1, gold counts and the adjusted ADV denominator are available. The adjusted calculation correctly excludes the three specified forms from gold adverbs. There is a minor F1 edge case below.

## New and remaining findings

14. **Moderate — Heading masking can erase genuine prose or retain headings.**  
    `scripts/pos_benchmark.py:58–63` · `crates/deck-core/src/text.rs:184–188,192–193,256–269`

    A synthetic line beginning `#1 was the obvious choice today.` is ordinary prose to Rust, but Python blanks the entire line. Conversely, a BOM immediately followed by `# Title` defeats Python’s heading detection because BOM replacement occurs afterwards. Setext headings also survive.

    **Fix:** Mask the leading BOM first, mirror Rust’s heading predicate and Setext handling, and ideally obtain the cleaned representation and offset map from the engine. The docstring’s statement that other Markdown is reported is also unsupported by the two alignment counters.

15. **Moderate — `tight` accepts gaps the transform rejects.**  
    `scripts/pos_benchmark.py:147–150,290–291` · `crates/deck-core/src/transform.rs:372–374,1465–1470`

    Synthetic `very\u00a0slowly`, with a nonbreaking space, passes Python’s `strip()` test. Rust accepts only a nonempty sequence of ordinary spaces, tabs, CR or LF. Python also checks only the intensifier’s dialogue flag.

    **Fix:** Use `bool(gap) and all(c in " \t\r\n" for c in gap)` and require both words to be narration. Mark sentence-final words as having no tight successor.

16. **Moderate — Missing spaCy predictions can earn downstream credit.**  
    `scripts/pos_benchmark.py:226,283,295`

    A missing prediction on a gold `INTJ` becomes coarse class `O` and scores correctly. A missing prediction on a gold noun following an intensifier also earns a matching negative head decision. This conflicts with the stated treatment of missing predictions as wrong.

    **Fix:** Explicitly reject `None` before comparing classes or head decisions, or report unavailable cases separately with their denominators.

17. **Moderate — README makes sample-composition claims the scorer cannot establish.**  
    `README.md:52–53` · `scripts/pos_benchmark.py:136,152,275–296`

    Random sampling can select original sentence indices 12 and 13 from the same scene. The script neither prevents nor counts such pairs. It also contains no semicolon eligibility or firing calculation.

    **Fix:** Report the number of genuinely adjacent pairs and eligible semicolon sites, or simply state that parallelism and semicolon firing were not evaluated. The claim that the sample contains no adjacent sentences needs independent evidence.

18. **Minor — Malformed correction headers and Unicode digits can raise tracebacks.**  
    `scripts/pos_benchmark.py:183–194`

    A header containing `# sample ` followed only by whitespace raises `IndexError`. A correction such as `s001 ² NOUN` passes `isdigit()` but raises `ValueError` during conversion.

    **Fix:** Validate the header field count before indexing and require ASCII decimal digits or catch integer conversion errors. Preserve line-numbered diagnostics.

19. **Minor — F1 is displayed as unavailable when it is zero.**  
    `scripts/pos_benchmark.py:247–252`

    With three gold adjectives, two predicted adjectives and no overlap, precision and recall are both zero. The scorer prints `-` for F1, although F1 is defined and equals zero.

    **Fix:** Calculate `2 * hit / (said + gold_n[t])`, reserving `-` for a zero denominator.

20. **Minor — Zero-quota files still go through spaCy.**  
    `scripts/pos_benchmark.py:127–136`

    With `n=1` and several documents, an unselected document exceeding spaCy’s input limit can abort preparation despite contributing no sentences.

    **Fix:** Add `if not k: continue` before constructing the offset map and calling spaCy.

21. **Conditional privacy risk — Existing linked output files bypass directory validation.**  
    `scripts/pos_benchmark.py:75–78,155–167`

    If an otherwise permitted output directory already contains a `sheet.txt` symlink pointing to a tracked repository file, opening it for writing follows the link and writes manuscript material there.

    **Fix:** Reject linked output files or write fresh temporary files in the validated directory and replace the destination entries atomically. Also reject output files that are themselves input manuscripts.

## Verdict

The Rust CLI additions look sound, including the locked JSON writer and error propagation.

**No serious defect remains in the ordinary documented preparation and scoring workflow.** The principal outstanding issue is benchmark completeness against `spec_v2.md:287`. Family 9, passage-level family 13 accuracy and actual POS-dependent transform firing remain unvalidated. The revised README is considerably more honest about that limitation, with the qualifications above.