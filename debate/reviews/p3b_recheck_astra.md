# P3b re-check

**Serious issues remain. I would still hold P3b for fixes to manuscript protection, transform acceptance and provider pricing.**

The original lookalike-passage bug is fixed for normally generated patch sets. The automatic repair problem, stdio endpoint restriction and shared usage accounting also look substantially better. Several other fixes address the reported example without closing the underlying problem.

I read both original reviews, the listed source files and tests, and the relevant transform, profile and text-processing code. This was a static, read-only review. I ran no commands or tests and opened nothing under `trials/` or `assets/`.

## High severity

### 1. Review can still overwrite the source manuscript

**Fix 14 — incomplete.** `crates/deck-cli/src/cmds.rs:818–840`

The new checks reject `--out` equal to the input and `--out` equal to `--report`. There is no check for **`--report` equal to the input**.

The subsequent `std::fs::write` will overwrite the manuscript with JSON. This happens even on a dry run, because the report write is outside the `!a.dry_run` condition.

There are two further path-handling gaps:

- If either destination does not exist, `canonicalize` falls back to literal path equality. Relative and absolute names for the same new file can escape the output/report collision check.
- The predictable temporary filename in `write_out` at lines 40–47 can itself collide with an input file.

Check all three paths against each other before making calls, resolve existing parent directories for new destinations, and create temporary files exclusively. The report/input protection should also cover one-shot and apply.

### 2. An inconsistent transform manifest can still run unaccepted rules

**Fixes 1 and 2 — incomplete.** `crates/deck-core/src/mix/review.rs:413–417,453–462,482–491`

`validate()` compares each transform's `id` and `edits`. Selection and the `all_rules` shortcut subsequently use its independently supplied **`rule`** field.

A concrete counterexample follows.

1. Generate a valid patch set containing two different transforms.
2. Leave both IDs and edit counts untouched, but change the second entry's `rule` to the first entry's rule.
3. Accept only the first rule.

Validation succeeds. Both entries now satisfy `rules.contains(&t.rule)`, so `all_rules` is true. The full plan runs both transforms, while the report lists only the one accepted.

The old empty-manifest case is fixed, and an empty acceptance works for a valid manifest. This alternative route defeats the same acceptance guarantee.

Validate the complete `(id, rule, edits)` tuple, enforce canonical transform IDs, and use the rebuilt manifest as the authoritative source for selection.

### 3. A single CLI price override can preserve the previous model's other price

**Fix 6 — incomplete.** `crates/deck-cli/src/cmds.rs:725–757`, `crates/deck-core/src/preset.rs:286–315`

The new flag correctly handles a straightforward model change. It cannot represent one explicit and one inferred price.

For example, using the repository's own price table:

- Load a Haiku preset with inferred prices of `0.10 / 0.50`.
- Change the model to Opus and supply `--price-in 4`.
- The input override clears `prices_inferred` before `with_defaults()` runs.

The resulting prices are `4 / 0.50`, although the new model's listed output price is `20`. Output spending is underestimated **40-fold**.

The equivalent problem occurs when changing providers and overriding only one price.

There is also a serialization weakness. The inferred prices are serialized but their provenance is skipped. A saved and reloaded preset treats those prices as explicit.

Track inference independently for each price, or resolve the new provider and model's defaults before applying individual CLI price overrides.

## Medium severity

### 4. Patch placement still permits inconsistent island coordinates and partial paragraphs

**Fix 1 — partial.** `crates/deck-core/src/mix/review.rs:406–433,505–519`

Removing substring search is the right correction. The new mapping handles the original repeated-passage example, and the exact-text check is UTF-8 safe.

Two cases remain:

- `validate()` never checks that `p.island` exists in the reconstructed plan, that `p.paras` matches it, or that `p.span` equals its actual island span. An externally supplied patch can identify one island while pointing at another matching passage, or at an arbitrary substring.
- Omitting `para.split_long` can still leave the expected text at the mapped coordinates as a prefix or suffix of an unsplit paragraph. The split replaces intervening whitespace (`transform.rs:1827–1835`), so the neighbouring sentence endpoints can map successfully even though the reviewed paragraph boundary has disappeared.

Validate against `full.islands` and `full.island_span()` and require mapped ranges to retain the relevant paragraph boundaries.

### 5. Curve scoring now agrees between review and apply, but target status still uses different coordinates

**Fix 8 — partial, with a new discrepancy.** `crates/deck-core/src/mix/review.rs:151–152,191–220,535–560`

The shared `score_spliced()` calculation correctly addresses the advertised objective-delta discrepancy for the same replacement and transforms.

However, apply then performs a separate, unframed analysis at line 540 and passes it to `target_met()` at line 560. Curve satisfaction depends on sample positions, so the reported `met` status can still disagree with the objective.

There is also a new difference between the gate and patch ranking:

- `Plan::framed()` maps each paragraph separately (`mix.rs:1548–1591`).
- `score_spliced()` scales the entire island as one range.

If only the first paragraph of a multi-paragraph island grows, unchanged later paragraphs inside that island move in the new scoring calculation. This defeats the property already tested by `an_unchanged_paragraph_inside_a_growing_island_stays_put`.

The gate can consequently accept a candidate whose newly calculated patch delta is positive.

Use a common framed report for gating, ranking, final objective and target satisfaction. Preserve paragraph-level correspondence where available.

### 6. Transform interaction warnings miss changed edits with unchanged counts

**Fix 4 — correct as narrowly described, incomplete against the original finding.** `review.rs:493–502`

The warning works when the count changes. Equal counts do not establish that the same edits occurred.

For example, a phrase map can remove a contraction opportunity in one location and create one elsewhere. Omitting it can leave the contractions rule making one edit in both runs, but in different places.

No warning is issued. The README at line 188 promises a warning whenever the edits differ.

Compare actual edits in original coordinates, including their before/after values. At minimum, narrow the documentation to the count-only guarantee.

### 7. Cached repairs are still lost after a spending stop

**Fix 10 — partial.** `crates/deck-mix/src/lib.rs:103–119,325–335`

The new `peek()` path correctly serves cached candidate and judge replies before budget checks.

But one-shot repair is guarded by `stopped.is_none()`. If an earlier batch causes a budget stop, the entire repair round is bypassed, including any repairs already cached for previously reverted islands.

Allow the repair round to reach `call()`, which already prevents further billable requests.

### 8. A viable repair reverted in the combined check is discarded

**Fix 11 — partial.** `crates/deck-mix/src/lib.rs:335–342,408–423`

Failed repairs no longer destroy usable originals. The provenance set and clearing of obsolete reasons are correct.

The remaining problem is that only repairs with a **final** fate of `"kept"` enter the pool. `Plan::gate()` changes individually passing repairs to `"reverted"` when the combined check removes them (`mix.rs:1867–1873`).

Such a repair is unavailable if a subsequent judge refusal makes it viable. This was one of the original reviewer's cases.

Preserve individually viable repairs separately from the final combined selection, with their provenance.

### 9. Profile snapshots still disclose per-chapter statistics

**Fix 13 — partial.** `review.rs:264–285`, `profile.rs:15–33`

The snapshot removes chapter names, word counts, correlations and unrelated signal/stream combinations. That is a substantial improvement.

It clones the retained `Stat` structures wholesale, including `chapter_medians`. Those contain individual chapter measurements and are unnecessary for mix scoring.

Clear `chapter_medians` as well, or introduce a dedicated scoring snapshot type.

The new finite-value, spike-rate and autocorrelation checks correctly address the reported extreme profile inputs.

## Low severity

### 10. Spending protection remains approximate, and overrun reporting has edge cases

**Fix 7 — substantially addressed.** `deck-mix/src/lib.rs:109–113,433–437,540–544`

The stronger reservation is implemented. The README at line 194 acknowledges that it is not a guarantee, although line 175 and the CLI help still describe stronger protection.

Overrun detection compares the rounded report cost with the cap. A small genuine overrun can disappear through rounding. The warning also attributes every overrun to excessive input tokens, even when the provider reports a higher cost for another reason.

Compare the unrounded accumulated spending and use a cause-neutral warning.

### 11. The first blocked judge call can still duplicate the stop warning

**Fix 12 — mostly correct.** `deck-mix/src/lib.rs:252–260,398–405,438–440,545–547`

Coverage counts, dry-run wording and suppression of misleading round-three batch warnings are correct.

When the judge itself first triggers the cap, `was_stopped` is false, so `judge_one()` appends the stop reason. The caller appends the same stop reason again at the end.

Subsequent blocked judge calls are correctly suppressed. Cached verdicts remain available.

Also, the report describes every missing verdict as an unreachable judge, including malformed replies from a reachable judge.

### 12. Finite patch deltas can still overflow the reported total

**Fix 1 — minor residual issue.** `review.rs:426–428,541,571`, `stats.rs:87–88`

A finite `objective_delta` such as `1e308` passes validation. Even a single such value overflows when `round()` multiplies it by `1e6`. Multiple finite values can also overflow their sum.

This can produce a JSON `null` for `promised`. Validate the aggregate and its rounded representation, or impose a reasonable bound on supplied scores.

## Verification of all 17 fixes

| # | Verdict | Assessment |
|---|---|---|
| 1 | **Partial** | Search removed, hashes checked, provider validation bypassed, duplicate and malformed IDs rejected. Island binding, paragraph boundaries and numeric overflow remain. |
| 2 | **Partial** | Correct for authentic manifests, including empty acceptance. Unchecked `rule` permits unintended transforms. |
| 3 | **Correct** | Synthetic repairs are excluded and run automatically with lexical rules. Real rule logs are consolidated. |
| 4 | **Partial** | Count changes warn correctly. Equal-count changes escape detection. |
| 5 | **Correct** | Stdio rejects `base_url` before provider creation (`cmds.rs:982–992`). |
| 6 | **Partial** | Ordinary model changes work. Single-price overrides and serialized inference remain problematic. |
| 7 | **Mostly correct** | Reservation increased and overrun warnings added. Approximation and rounding limitations remain. |
| 8 | **Partial** | Shared scoring fixes single-patch objective parity. Target status and multi-paragraph framing still differ. |
| 9 | **Correct for the reported cases** | Shared `actual_usage()` counts billed failures, excludes cached tokens and preserves unknown totals (`mix.rs:2239–2260`). |
| 10 | **Partial** | Cache lookup precedes spending checks. The outer repair guard bypasses cached repairs. |
| 11 | **Partial** | Failed repairs preserve originals and successful repairs clear reasons. Combined-check reverts remain unavailable. |
| 12 | **Mostly correct** | Coverage accounting and dry-run wording fixed. First-stop duplication remains. |
| 13 | **Partial** | Target filtering and numeric checks implemented. Per-chapter medians remain embedded. |
| 14 | **Incomplete** | Main `--out` checks implemented. `--report` can still destroy the input. |
| 15 | **Correct** | Failed, unsent and malformed review candidates enter `rejected`. Attempted failures receive the correct one-shot fate (`lib.rs:221–225,497–539`). |
| 16 | **Correct** | One-shot mode forced, repair estimate note added, summary formatting corrected and `apply` included in both operation lists. |
| 17 | **Correctly documented** | README line 213 explicitly explains the deliberate departure from §8.6. Both hard checks remain individually switchable. |

## Regression tests

The new tests are useful and directly cover several original failures. I found no obvious defect in their assertions by inspection. I would add these cases before signing off:

- **Manifest tampering:** change only `TransformPatch.rule`, preserving IDs and counts.
- **File safety:** reject input/report equality even on a dry run, and aliased new output/report paths.
- **Pricing:** change model with only one price override, change provider with one override, and round-trip inferred prices through JSON.
- **Placement:** omit a paragraph-splitting transform and supply a valid-looking patch with an inconsistent island/span.
- **Scoring:** use a multi-paragraph curve target with CRLF separators and check gate acceptance, advertised delta, final objective and `met` together.
- **Cache and repair:** exercise a genuine budget stop followed by a cached repair and cached judge verdict.
- **Profile privacy:** assert that serialized snapshots contain no chapter medians.
- **Judge recovery:** retain an individually viable repair through a combined revert and subsequent judge refusal.

The existing cache regression uses an entirely cached run with a zero cost cap. It proves lookup-before-budget, but does not exercise the transition into the stopped state.

**Release recommendation:** Keep P3b blocked on findings 1–3. I would also resolve findings 4–6 before relying on selective apply for manuscript editing. The remaining issues are narrower and can be prioritised separately.