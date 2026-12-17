I found several serious issues. The most important are that completely flattening a signal can produce a perfect envelope score, and that `--stdio` accepts filesystem paths where it should accept stored profile names.

This was a static, read-only review. I ran no commands or tests and did not access `trials/` or `assets/`. The failing cases below are derived from the implementation.

1. **High — A completely flat rewrite can achieve zero envelope loss.**  
   `crates/deck-core/src/mix.rs:201–222`, `crates/deck-core/src/mix/tests.rs:349–360`

   `robust_sigma()` returns `None` for a constant signal, so the spread penalty disappears. Autocorrelation also becomes undefined and disappears.

   **Failing case:** A profile alternates between sentence lengths of 12 and 20. Its median is 16, spread is 5.93, and spike rate is zero. A rewrite consisting entirely of 16-word sentences gets zero local loss and zero envelope loss. It destroys precisely the variation §8.2 intends to protect.

   **Fix:** Penalise zero candidate dispersion against positive reference dispersion explicitly. Use a bounded spread floor or a defined maximum penalty, and avoid rewarding the disappearance of measurable envelope components. The existing flat-chapter test never actually constructs a constant signal and would pass even if both losses were zero.

2. **High — Untrusted `--stdio` profile names can cause arbitrary filesystem reads.**  
   `crates/deck-cli/src/cmds.rs:73–82, 813–820`, `crates/deck-core/src/preset.rs:369–374`

   `load_profiles()` delegates to the path-capable CLI loader. Any multi-component path or `.json` filename bypasses the profile store. Loading happens before preset validation, even for invalid target kinds.

   **Failing case:** A stdio request supplies `profile = "../unrelated.json"`. The server attempts to read it and produces distinguishable read and parsing errors. Windows network paths are also possible. This establishes unintended file access, although it does not directly return arbitrary file contents.

   **Fix:** Give stdio a stored-name-only loader, validate the preset before loading, and enforce strict filename and directory containment rules. Apply the same restriction to the existing stdio `compare` operation at line 862.

3. **High — Profile targets are declared met solely on their mean.**  
   `crates/deck-core/src/mix.rs:193–196, 548–562, 743–745, 1644–1649`

   `target_met()` completely ignores `envelope_loss()`. Planning suppresses profile work whenever the mean is inside the band, regardless of the envelope discrepancy.

   **Failing case:** A profile alternates between 12 and 20 words, while the chapter alternates between 15 and 17. Both average 16, but the chapter has one-quarter of the profile's spread. The mixer reports success and schedules zero calls, even with a very large `envelope_weight`.

   **Fix:** Define an explicit envelope acceptance criterion for profile targets. Flag deficient variation as actionable, generate appropriate instructions, and allow envelope-improving candidates through the direction gate when no location move is needed.

4. **High — Profile direction becomes wrong after transforms cross the target.**  
   `crates/deck-core/src/mix.rs:84–90, 499, 561–577, 743–748, 1164–1183`

   Direction is frozen from the original location to the profile median. The remaining deviation after transforms can have the opposite sign.

   **Failing case:** Original paragraph length averages 60 words, the profile median is 50, and `para.split_long` reduces the average to 30. The stored direction remains down. The planner consequently fails to flag the now-short paragraphs for lengthening, and the gate can reject a corrective increase.

   **Fix:** Freeze the target band against the original, as required by §8.5, but derive the remaining direction from the post-transform location. Recalculate it against the current baseline for repair rounds.

5. **High — Curve scoring can miss entire control points or demand the opposite of the brief.**  
   `crates/deck-core/src/mix.rs:167–190, 570–577`

   Planning evaluates the curve at each paragraph midpoint. Scoring evaluates it exclusively at ten fixed segment centres, using sample midpoints only to assign bins.

   **Failing case:** A curve has deltas of zero at 0.48, +2 at 0.50, and zero at 0.52. Neither 0.45 nor 0.55 sees the peak. The loss is identical to a flat zero-delta curve, even with samples at the peak. A paragraph there can be instructed to increase while the gate rewards decreasing it.

   **Fix:** Calculate residuals at actual sample positions, then aggregate them into stretches, or subdivide stretches at control points. Use the same positional model for flagging and scoring.

6. **High — A curve can improve by losing inconvenient samples.**  
   `crates/deck-core/src/mix.rs:174–190, 1154–1162`

   Empty bins are excluded from both the loss and its denominator. A populated, badly performing stretch can disappear without penalty.

   **Failing case:** Two scenes each contain two sentences. The first has a large `sentence.contrast` deviation and the second matches the curve. Joining the first scene's sentences removes its only measurable contrast sample. The remaining stretch scores perfectly, and the gate records movement towards the curve.

   **Fix:** Track baseline coverage and penalise or veto loss of previously measurable stretches. A disappearing measurement should not count as successful movement.

7. **High — A curve file can silently discard spending limits and protections.**  
   `crates/deck-cli/src/cmds.rs:558–566`

   `--curve` deserialises a complete preset, checks only the target kinds, then discards every other section.

   **Failing case:** A curve file contains valid curve targets and `[mix] max_cost = 0.0`. With a provider supplied separately, the run can make paid calls because the cap disappears. Likewise, `[transforms] locked` is silently discarded.

   **Fix:** Deserialize curve files into a dedicated structure containing only `target`, with `deny_unknown_fields`. Reject other sections explicitly.

8. **Medium — The default profile band disagrees with §8.2.**  
   `crates/deck-core/src/mix.rs:493–499, 511–529, 152–154`, `README.md:159`

   The implementation uses median ± 0.5 robust sigma. The specification defaults to `[p25, p75]`. These can differ dramatically for skewed distributions.

   **Failing case:** Profile samples `[10,10,10,12,12,12,30,30,30]` give an interquartile band of `[10,30]`, but the implemented band is approximately `[10.52,13.48]`. A chapter averaging 20 is unnecessarily targeted.

   **Fix:** Use the stored quartiles by default and support explicit tolerance overrides separately. Make loss, flagging and overshoot checks consume the actual band endpoints. If the symmetric band is an intentional design change, update the specification.

9. **Medium — Paragraph and scene control points drift away from their intended locations.**  
   `crates/deck-core/src/mix.rs:441–452, 505, 172–177, 556–572`

   Structural anchors are converted into original byte fractions and subsequently interpreted against texts of different lengths.

   **Failing case:** Scene 2 starts at byte 5,000 of 10,000. Transforms shorten scene 1 by 2,000 bytes. Scene 2 now starts at fraction 0.375, but its control point remains at 0.5, placing it 1,000 bytes into the scene. Rewrites can move it again.

   **Fix:** Preserve structural anchor identity and map original positions through transform edits and island replacements. Keep literal fractional anchors fractional. The transform edit logs already contain useful coordinate information.

10. **Medium — Combined and multi-target gating does not guarantee the README's curve claim.**  
    `crates/deck-core/src/mix.rs:1145–1162, 1185–1187, 1224–1242`, `README.md:160`

    `moved_right` is shared across targets. An unchanged curve can pass when another target improves. Combined rescoring checks the total objective and ordinary overshoot, but does not independently recheck curve improvement.

    **Failing case:** An island targets sentence length by curve and comma density by relative move. Removing commas without changing sentence lengths can satisfy the movement check entirely through comma density, with identical curve loss.

    **Fix:** Require the promised improvement for each applicable curve and check combined curve losses before final acceptance. Otherwise, qualify the README's guarantee.

11. **Medium — CLI merging silently replaces competing targets in a fixed type order.**  
    `crates/deck-cli/src/cmds.rs:554–572`, `crates/deck-core/src/preset.rs:308–313`

    The `add` closure removes existing targets before validation can detect duplicates. Processing order is always curves, relative targets, then profiles.

    **Failing case:** `-t sentence.length=profile:mine -r sentence.length=-1` selects the profile despite the relative argument appearing last. Duplicate targets inside a single curve file are also silently reduced to the last one.

    **Fix:** Preserve CLI-over-preset precedence, but reject duplicate signal/stream pairs among explicit CLI targets and within curve files. Alternatively, implement and document actual argument-order precedence.

12. **Medium — Profile compatibility checks omit measurement-changing resources.**  
    `crates/deck-core/src/mix.rs:486–492`, `crates/deck-core/src/profile.rs:42–59, 222–230`, `crates/deck-core/src/config.rs:122–127`

    The configuration and POS checks are sound for what they cover. However, the profile does not retain the other resource hashes already available in analysis reports.

    **Failing case:** Build a `lex.concreteness` profile with one ratings dictionary, then mix with a different dictionary using identical configuration. Compatibility passes even though the numerical scale may have changed. Pronunciation overrides and project-name masking present similar problems.

    **Fix:** Store relevant resource hashes in profiles and compare them according to each signal's dependencies. Also validate the profile schema before consuming its statistics.

13. **Medium — Rounding can turn a positive computed sigma into zero.**  
    `crates/deck-core/src/mix.rs:122–135, 152–153, 505, 526`, `crates/deck-core/src/stats.rs:86–89`

    The SD fallback accepts any positive result, including floating-point noise. The resolved sigma is then rounded to six decimals before arithmetic.

    **Failing case:** Three identical `page.dialogue_frac` samples of `0.1` can produce a tiny positive SD because their floating-point mean differs slightly from `0.1`. This passes `own_sigma()` but rounds to zero. Subsequent division can yield infinity or NaN, and `NaN.max(0.0)` can conceal the error as zero loss.

    **Fix:** Detect constant samples explicitly, retain full precision internally, and verify that resolved scales and calculated losses are finite and positive where required. Round only for presentation.

14. **Minor — Coincident curve controls are ambiguous.**  
    `crates/deck-core/src/preset.rs:284–298`, `crates/deck-core/src/mix.rs:72–81, 503–508`

    Sorting permits conflicting controls at the same resolved fraction.

    **Failing case:** `start` with delta −1 and `0.0` with delta +1 return −1 exactly at the start and +1 immediately afterwards. `¶1` and `scene 1` can collide similarly.

    **Fix:** After resolving and sorting positions, reject conflicting duplicates and coalesce identical ones.

15. **Minor — Long batches can omit the only instructions specifying curve direction.**  
    `crates/deck-core/src/mix.rs:731–740, 842–848`

    The curve brief delegates direction to the paragraph notes, but rendering truncates those notes at 40.

    **Failing case:** A batch contains 41 separately flagged islands. The last island can be sent for rewriting without its high/low instruction, while the brief explains both directions.

    **Fix:** Preserve all direction-bearing notes, splitting batches when necessary to remain within token limits.

**Recommendation:** Address findings 1–7 before merging. The existing tests establish that basic interpolation and profile resolution work, but they do not protect against the most consequential failure modes above.