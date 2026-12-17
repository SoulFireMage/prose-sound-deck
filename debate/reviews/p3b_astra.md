**Serious issues remain.** I would fix the patch-placement and transform-selection bugs before using `deck apply` on a manuscript. I also found spending and reporting problems.

This was a static, read-only review. I ran no commands or tests and did not open anything under `trials/` or `assets/`. Some findings are in existing code that P3b now relies on.

## High priority

1. **`crates/deck-core/src/mix/review.rs:362–372` — A stale patch can be applied to the wrong passage.**

   When the post-transform hash differs, `apply` searches the entire document for the expected text. A unique match does not establish that it belongs to the intended island.

   **Case.** Paragraph A contains doubled spaces. Paragraph B already contains the correctly spaced version of A. Review normalises A and generates a patch for it. The user rejects the whitespace transform. The expected text now occurs exactly once, in B. `apply` silently rewrites B.

   The same fallback can match part of a longer paragraph. It also runs when the post-transform hash matches but the supplied span is invalid.

   **Fix.** Preserve the original-to-transformed coordinate map required by §8.6. Map each patch through the accepted transforms, reject dependencies on omitted edits, and verify the expected text at that mapped range. When the full hash matches, require the recorded span to match exactly.

2. **`crates/deck-core/src/mix/review.rs:353–358` — An externally supplied patch set can run unaccepted transforms.**

   `all_rules` is determined by comparing two collection lengths. When true, the embedded preset runs unchanged. The transform list is supplied independently by the caller.

   **Case.** A patch set contains `transforms: []` and an embedded preset enabling a phrase map. With `accept: []`, both lengths are zero. The phrase map runs, the output changes, and the report says no transforms were applied. A differing `post_hash` does not prevent this.

   **Fix.** Always set `preset.transforms.only` from the accepted, validated rule IDs, including an explicitly empty list. Validate the transform manifest against a reconstruction of the original review plan. Refuse an inconsistent full-transform hash.

3. **`crates/deck-core/src/mix/review.rs:210–221,354–358` and `crates/deck-core/src/transform.rs:642–649` — Automatic repairs break transform selection, including `T:*`.**

   The transform engine records automatic lexical repairs under the synthetic rule name `repair`. `transform_patches()` exposes these as `T:repair`, although `repair` is absent from the selectable rule catalogue.

   **Case.** Two lexical rules each trigger an article or spacing repair. The patch set contains two `T:repair` entries. `T:*` deduplicates the rule names into a `BTreeSet`, so `all_rules` becomes false. The resulting `only` list contains `repair`, which validation rejects as an unknown transform. Even one repair causes problems when accepting it as part of a subset.

   Conversely, accepting a lexical rule without `T:repair` still runs its automatic repairs.

   **Fix.** Group each repair with the lexical rule that caused it. Expose one selectable patch per real rule, including its associated repairs and examples. Never include `repair` in `only`.

4. **`crates/deck-core/src/mix/review.rs:352–362` — A selected transform can perform different edits from those reviewed.**

   Transform patches carry counts and examples. Applying a subset reruns the rules from scratch, without checking whether their actual edits correspond to the reviewed edits.

   **Case.** A phrase-map rule removes a contraction opportunity. The contractions rule subsequently changes one other occurrence. The user accepts only contractions. Now that the phrase-map rule is absent, contractions changes both occurrences, including one never presented for approval.

   **Fix.** Record the full edits and their coordinates or dependencies. Compare reconstructed edits against the approved ones and reject or flag changed dependencies. Report actual applied edits, including rules that became no-ops.

5. **`crates/deck-cli/src/cmds.rs:954–978` and `crates/deck-mix/src/provider.rs:503–525` — A stdio mix request can direct the configured compatible-provider credential to a caller-selected server.**

   The stdio boundary blocks replay files and profile paths, but permits caller-selected OpenAI-compatible endpoints. The provider automatically attaches the locally configured compatible API key.

   **Case.** A host program requests review mode with a custom HTTPS endpoint. If a compatible key is configured, Deck sends that credential to the requested endpoint. Review also permits paid calls through the locally configured providers.

   **Fix.** Bind compatible credentials to explicitly trusted endpoints in local configuration. Reject endpoint overrides over stdio unless authorised by the host configuration. Keep the credential decision outside the request's preset.

   This concerns the **`mix` operation**. I found no corresponding provider invocation in `apply`.

6. **`crates/deck-cli/src/cmds.rs:673,730–760` and `crates/deck-core/src/preset.rs:250–251,281–291` — Changing the model can retain the previous model's automatic prices.**

   Preset loading fills Anthropic prices before CLI overrides. A second `with_defaults()` leaves populated prices untouched.

   **Case.** Load a preset for `claude-haiku-5-5` without explicit prices, then override the model to `claude-opus-5-5`. According to the repository's own price table, both input and output are now priced **40 times too cheaply**. Reservations and estimates use the incorrect prices. Anthropic completions also rely on those prices for actual accounting.

   **Fix.** Apply automatic pricing after all provider and model overrides. Preserve explicitly supplied prices separately from inferred prices.

7. **`crates/deck-mix/src/lib.rs:104–114` — `max_cost` is not a guaranteed upper bound.**

   The output reservation covers the full output allowance, which is good. The input reservation is a heuristic based on character and byte counts. Neither guarantees a maximum token count.

   **Case.** A prompt containing unusually token-dense text, punctuation, or non-English material can exceed the reserved input tokens. A call near the remaining cost cap can therefore overspend before actual usage is received. The judge includes two versions of the passage, increasing exposure.

   **Fix.** Use a provider-specific token count or a genuinely conservative upper bound, including message framing, when enforcing a hard cap. Otherwise describe the cap as best-effort and explicitly report any actual overrun.

## Correctness and accounting

8. **`crates/deck-core/src/mix/review.rs:395–405,419–421` — Apply scores curve targets in different coordinates from review.**

   `patches_for()` scores with `self.framed()` at line 151. `apply()` uses the raw analysis report. The framing in `mix.rs:1524–1573` exists specifically to prevent changing paragraph lengths from shifting later measurements along a curve.

   **Case.** Accept one patch that lengthens an early paragraph. Later, unchanged measurements can cross a curve boundary in apply, changing the objective and target status. A single accepted patch can consequently appear to have performed worse than its reviewed score.

   There is also a smaller edit-cost discrepancy. Review joins paragraphs with normalised separators at `mix.rs:1603–1605`, while apply measures the stored text directly.

   **Fix.** Preserve per-paragraph replacement information and reuse the same framing and objective calculation for both operations. Add a regression test asserting that a single accepted patch with all transforms reproduces its advertised delta within rounding tolerance, including CRLF input and curve targets.

9. **`crates/deck-mix/src/lib.rs:490–496` — Review usage can report a billed failure as zero calls and zero cost.**

   The review aggregation counts failed calls only when they have a known cost. It also includes cached token counts in actual usage.

   **Case.** A provider truncates a reply and returns usage, with no preset prices. `call()` correctly increments `budget.calls`, but the review report can show zero calls and `Some(0.0)` cost. A fully cached review can show zero billed calls alongside substantial actual token consumption.

   **Fix.** Share the usage calculation between review and one-shot. Preserve billing status explicitly in `CallLog`, exclude cached tokens from billed usage, and return an unknown total whenever any potentially billed call cannot be priced. The existing partial-cost test in `mix/tests.rs:299–306` provides a starting point.

10. **`crates/deck-mix/src/lib.rs:108–114` and `crates/deck-mix/src/provider.rs:440–463` — Budget exhaustion prevents free cache hits.**

    Budget checks happen before the cached provider gets an opportunity to look up a reply. A failed budget check also permanently sets `stopped`.

    **Case.** With `max_calls = 1`, the first candidate is a cache miss and consumes the allowance. The other candidates and judge verdicts are already cached. None can be retrieved. Similarly, a zero spending cap prevents a completely cached run.

    **Fix.** Separate cache lookup from the billable network operation. Check the reservation immediately before a cache miss is sent. Budget exhaustion should still allow cached responses.

11. **`crates/deck-mix/src/lib.rs:305,319,371–387` — A failed repair can destroy the candidate that should get another chance after a judge refusal.**

    `pool.extend(cands2.clone())` replaces the original candidate before the repair has passed the gate.

    **Case.** A and B each pass alone, but B is reverted by a combined check. A further unmet target makes B eligible for repair. The repair returns a well-formed rewrite that fails a hard check. The judge subsequently refuses A. B's original passing rewrite is gone from the pool, so it cannot be reconsidered.

    Repair provenance can also be lost when a repaired candidate is initially reverted and later admitted during re-gating.

    **Fix.** Retain original and repair candidates separately, with their provenance. At minimum, avoid replacing a usable original with a failed repair. Derive the final fate from the candidate actually selected.

12. **`crates/deck-core/src/mix.rs:2323–2327` and `crates/deck-mix/src/lib.rs:355–366` — The report can claim judge coverage that never happened.**

    `MixReport.judge` describes all kept islands as read whenever the feature is enabled. Failed, malformed, or budget-blocked verdicts are recorded in the loop in the same way as approvals.

    **Case.** One rewrite uses the entire call allowance. The judge cannot run, the rewrite remains, and the report nevertheless states that the kept islands were read. A dry run makes the same claim.

    **Fix.** Track approved, refused, unavailable, and unjudged states separately. Report actual coverage and distinguish a planned judge from a completed one. Preserve the documented behaviour of retaining an island with a warning when judgement fails.

13. **`crates/deck-core/src/mix/review.rs:342–347,365–372` — Duplicate patch IDs are silently resolved to the first entry.**

    An external patch set is deserialised without checking ID uniqueness, consistency between ID, island and rank, or the validity of its expected range.

    **Case.** Two records share `1.1` but contain different replacements. A front end displaying the last record can approve one replacement while Deck applies the first. An empty expected string and a zero-length matching span can also act as an insertion.

    **Fix.** Validate the patch set before selection. Require unique canonical IDs, positive island and rank values, distinct ranks per island, nonempty expected passages, and valid source ranges consistent with a reconstructed review plan.

14. **`crates/deck-core/src/mix/review.rs:225–234` and `crates/deck-cli/src/cmds.rs:975–978` — Review returns entire stored profiles over stdio.**

    `patch_set()` copies the complete profiles for named targets. These include chapter filenames, word counts, per-chapter medians, unrelated signals and correlations.

    **Case.** A program requests a dry-run review against one stored profile for one signal. The response includes the profile's full chapter inventory and other statistics, although apply only needs the relevant scoring data.

    **Fix.** Embed a minimal scoring snapshot containing the selected target statistics, required envelope figures and compatibility hashes. Exclude chapter identities, correlations and unrelated signals.

15. **`crates/deck-cli/src/cmds.rs:40–47,821–827` — Review output can overwrite the source manuscript.**

    The shared output helper deliberately supports replacing the input file. Review changes the output format to patch-set JSON.

    **Case.** An existing in-place one-shot workflow uses the input filename as `--out`. Switching the preset to review replaces the manuscript with JSON. The patch set does not contain the complete original manuscript needed to recover it.

    **Fix.** Before making calls, reject review output and report paths that resolve to the source file. Also reject collisions between the output and report files.

## Minor findings

16. **Minor — `crates/deck-core/src/mix.rs:2165–2196`.** The one-shot estimate excludes repair calls. With one repair round and widespread rejection, generation calls can double. Show the first-round estimate and optional repair upper bound separately. Review's candidate and maximum judge call counts otherwise look correct.

17. **Minor — `crates/deck-core/src/preset.rs:158–159` and `crates/deck-core/src/mix.rs:1924–1937`.** Review inherits the hard negation and attribution defaults. Under §8.6 these are normally warnings for review. A candidate can therefore be discarded before the human or judge sees it. Make the defaults mode-dependent while retaining explicit overrides, or document this deliberate departure from the spec.

18. **Minor — `crates/deck-mix/src/lib.rs:456–465,482–485`.** Malformed candidates appear only as warnings, and unsent candidates can result in the misleading message that none passed the checks. For example, a batch blocked entirely by the spending cap was never checked. Record per-approach outcomes including `not_sent`, provider failure, malformed, duplicate and gate rejection.

19. **Minor — `crates/deck-mix/src/lib.rs:214–217`.** The new `call()` helper returns whether a call was attempted, but `round()` ignores that distinction. A billed, truncated response is recorded as `not_sent`. Use the returned flag to distinguish failed attempts from calls prevented by the budget.

20. **Minor — `crates/deck-cli/src/cmds.rs:1046` and `crates/deck-cli/src/main.rs:19`.** The stdio operation lists omit `apply`. Update both lists so front-end developers can discover the new operation.

## Checks that look sound

- All candidate, repair and judge requests pass through the shared budget helper. I found no direct bypass.
- The normal cache keys distinguish candidate approaches through their different prompts, repairs through their rejection instructions, and judging through its separate system prompt. Replay keys are also distinct.
- The judge loop terminates. Every continuing iteration adds at least one newly refused island, and the cumulative refusal map excludes it from subsequent gates. I found no path for a refused island to return.
- `patches_for()` ranks by objective delta with deterministic approach-index tie-breaking and deduplicates the **actual post-restoration replacement**, which is appropriate.
- The ordinary span construction, overlap ordering, reverse-order splicing and UTF-8 boundary handling look sound. The location fallback in finding 1 is the principal exception.
- The stdio `apply` operation uses embedded profiles as in-memory data. I found no path by which its embedded replay filename, profile name, provider configuration or output path causes a file read, file write or model call.

**My release recommendation is to block P3b on findings 1–7.** In particular, add regression tests for repeated passages with omitted transforms, automatic repair groups, an empty acceptance list with an inconsistent transform manifest, and model overrides under a spending cap. The current happy-path tests would miss all four.