**Serious issues remain.** Most of the first re-check findings are fixed, but I would hold the merge for findings 1–4 below. In particular, framing can change the score of an entirely unchanged chapter.

This was a static, read-only review. I ran no shell commands, Git commands or tests, made no changes, and accessed neither `trials/` nor `assets/`. The concrete cases below are derived from the code.

File references use `crates/deck-core/src/` unless otherwise indicated.

1. **High — `framed()` is not an identity mapping for unchanged islands.**  
   `mix.rs:1366–1387, 1409–1435, 1495, 2048`

   `assemble()` supplies spans for every island, including unreplaced ones. `framed()` applies floating-point division, multiplication and truncation even when the old and new spans have identical lengths.

   **Case.** In a 100-byte island, offset 29 maps to `(29.0 / 100.0 * 100.0) as usize`, which is 28. A sample `[29,51)` in a 200-byte chapter moves from midpoint 40 to 39.5, crossing a tenth boundary. If it was the only sample there, even a dry run can report a missing stretch and a worse final objective than `post_transform`.

   **Fix.** Use exact integer arithmetic with a widened intermediate, such as `u128`, and an explicit equal-length translation path. Add an identity regression asserting that framing an assembly with no rewrites preserves every sample span and the entire baseline objective.

2. **High — Island-wide scaling still moves untouched paragraphs and causes false measurement-loss vetoes.**  
   `mix.rs:1356–1387, 1418–1420, 1440–1453, 1559–1583`

   A multi-paragraph island is mapped as one uniformly stretched interval, even when only one paragraph changes or the hard checks restore another paragraph.

   **Case.** In a 1,000-byte chapter, an island spans `[0,400)` and its second paragraph spans `[180,400)`. Its `page.para_words` sample has midpoint 290. The first paragraph grows by 40 bytes and the second is unchanged. Framing maps the second paragraph's new `[220,440)` span to `[200,400)`, midpoint 300. Its original tenth can now appear empty.

   **Fix.** Have assembly retain old and new spans per original paragraph. Translate unchanged paragraphs exactly and scale only individually rewritten paragraphs. For curve positioning, preserve fractional coordinates until bin assignment to avoid additional rounding across boundaries.

3. **High — Autocorrelation still disappears from envelope scoring for some short or flat disjoint sequences.**  
   `mix.rs:324–334, 353–372`  
   `profile.rs:103–113, 131–146`

   The floating-point noise floor is fixed. However, `envelope_loss` still decides whether to substitute zero using the full sample vector `v`, while `ac1` operates on disjoint samples and requires three valid within-scene pairs. `envelope_need` already uses a different, unconditional zero fallback.

   **Case.** A reference alternates 12- and 20-word sentences with `ac1 ≈ -0.95`. A chapter has four sentences with the same distribution, each in a separate scene. Its spread and spike rate match, but it has no valid adjacent pairs. Because `v.len() == 4` and its spread is positive, the autocorrelation term disappears. The chapter can register a perfect envelope match.

   **Fix.** Whenever the profile supplies `ac1` and the chapter has measurements, use `profile::ac1(&seq).unwrap_or(0.0)` consistently in both planning and scoring. Share the component calculation between the two functions.

4. **High — Repair rounds retain obsolete instructions and can reject valid multi-target repairs.**  
   `crates/deck-mix/src/lib.rs:246–256`  
   `mix.rs:1176–1208, 1586–1614, 1664–1673`

   The new retry filter correctly skips fully satisfied islands. It retains every original target and note on an island with even one outstanding target. The individual gate also lacks the combined gate's exception for already-met profiles.

   **Case.** An island originally targets sentence length and repetition. Another accepted island satisfies sentence length with envelope loss 0.15. Repetition remains unmet. The repair still asks for the old sentence-length adjustment, and a useful repetition correction nudging envelope loss to 0.1501 is rejected at line 1597, despite sentence length remaining met.

   **Fix.** Compute active targets, directions, envelope needs and notes from the accepted chapter for each repair. Exclude satisfied targets from movement requirements and apply the stay-met exception in the individual gate too.

5. **Medium — A met relative target loses its overshoot protection.**  
   `mix.rs:795–805, 844–845, 1674–1680`

   Setting `post_dir` to zero correctly prevents unnecessary planning. It also makes the combined `beyond()` expression permanently false.

   **Case.** A relative target has band `[19,21]` and transforms bring it to 20. An island for another target raises it to 23. If the other target improves enough to offset that loss, the combined gate can accept the result.

   **Fix.** When a relative target is already met in the current base, explicitly check whether the candidate leaves its band. Otherwise derive movement and overshoot direction from the current base location. Use the same numerical tolerance as `outside_at`.

6. **Medium — `Vary` exceeds the advertised 40% cap and concentrates tied candidates at the beginning.**  
   `mix.rs:887–891, 912–920, 994–1009`  
   `README.md:159`

   The quota uses `ceil()`, and equal spread scores are resolved entirely by paragraph index.

   **Case.** Three eligible paragraphs produce two selections (67%). Six produce three (50%). Thirty equally flat paragraphs produce the first twelve consecutively, potentially forming one large island while leaving every later passage untouched.

   **Fix.** Use a floor-based quota and explicitly document any minimum-one exception for small pools. Distribute equal or near-equal candidates across the chapter or scenes. The separate exclusion from automatic full scope is correct.

7. **Medium — An unmet envelope can still produce no work and no warning.**  
   `mix.rs:335–344, 894–905, 922–925`

   A dominant autocorrelation deficit returns `Need::Nothing`, which also suppresses the new warning. Excessive spread can likewise remain unactionable when all observations fall inside p05–p95, although that case now receives a warning.

   **Case.** The profile has positively correlated runs, while the chapter alternates the same values sharply. Its mean, spread and spike rate match. Autocorrelation alone fails, `Need::Nothing` is selected, and no warning explains the absence of islands.

   **Fix.** Base the warning on `!target_met(&report_post, t)` and absence of flags, independently of `Need`. For excessive spread without percentile outliers, consider targeting the highest-spread eligible paragraphs.

8. **Medium — Opposing curve requirements within one paragraph are reduced to one direction.**  
   `mix.rs:260–281, 879–882, 942–951`

   Sample-based voting fixes the previous midpoint mismatch. Returning only the winning direction still discards significant opposing votes.

   **Case.** One paragraph contains 10- and 30-word sentences in separate tenths around a flat target of 20. Both deviations are equally important. `up >= down` selects only the upward instruction, concealing the need to shorten the longer sentence.

   **Fix.** Preserve both nonzero directions with their relevant stretches or sample positions. Render a mixed-direction note when both are needed.

9. **Minor — Coincident controls are checked only on the transformed curve.**  
   `mix.rs:737–756, 821–827`

   The original objective now uses the correct original coverage and anchor positions, but `orig_pts` is sorted without the duplicate-control validation applied to `pts`.

   **Case.** Paragraph two starts exactly halfway through the original chapter. Controls at `¶2` and `0.5` specify different deltas. A transform shortens paragraph one, separating the transformed points. Planning succeeds despite conflicting original controls, making the original objective ambiguous.

   **Fix.** Extract a shared sorting, validation and coalescing helper and apply it to both point sets.

10. **Minor — Stored profile naming still differs between build and stdio.**  
    `crates/deck-cli/src/cmds.rs:82–88, 220–223, 254–260`

    `stored_name_ok` permits internal dots, but profile building additionally rejects every dot. The ordinary CLI list also still uses the path-capable loader.

    **Case.** `style.v2` is a valid stored name over stdio but cannot be built under that name. A manually stored double-extension filename can still cause CLI listing to resolve a working-directory path.

    **Fix.** Choose one rule for internal dots and enforce it through the shared validator. Use the stored loader for both listing paths.

11. **Minor — Public documentation still describes the old profile statistics.**  
    `mix.rs:27–29, 38–40, 853`  
    `preset.rs:32–33, 63–64`

    Several comments still describe a median-based profile centre, plain quartile widths, or the previous Vary ranking.

    **Case.** Someone implementing a preset editor from these API comments would calculate a different centre and potentially a different band for skewed profiles.

    **Fix.** Update the comments to describe the mean, minimum half-width and actual local-spread ranking. The corrected assertion at `mix/tests.rs:332–333` is good.

### Status of the first re-checks

| Earlier finding | Current status |
|---|---|
| Singleton spread collapse and flat floating-point autocorrelation | Fixed for those cases. Disjoint-sequence fallback remains in #3. |
| Fixed missing-measurement penalty rewarding deletion | Fixed by independent vetoes, subject to framing defects #1–2. |
| Curve flagging by paragraph midpoint | Fixed. Opposing votes remain in #8. |
| Envelope component selection | Improved. Remaining planning gaps in #7. |
| Zero envelope weight | Fixed. |
| Relative direction after transforms and met-target flagging | Fixed for initial planning. See #4–5. |
| Replay file access and stdio profile listing | Fixed. |
| Vary automatic full-scope escalation | Fixed. Quota and distribution remain in #6. |
| Rounded means, equal quartiles, tolerance floor, schema and sigma checks | Fixed. |
| Extreme curve deltas and derived centres | Fixed for the reported cases. |
| Combined rejection of small met-profile fluctuations | Fixed in the combined check. Individual repair gate remains in #4. |
| Original objective coverage and anchors | Fixed apart from #9. |
| Duplicate legacy-profile warnings and report rounding | Fixed. |

**Framing edge checks:** I found no separate defect in the normal half-open island boundaries, cumulative shifts, or segment sort order. An empty island set produces an identity mapping. Empty replacement paragraphs are rejected before normal gating. The material problems are the floating-point identity failure and the granularity of scaling.

The new tests are useful, but `mix/tests.rs:488–500` checks only the final sentence's ending after an earlier expansion. It would miss both serious framing defects. I would add regressions for unchanged assembly, an unchanged paragraph inside a growing island, disjoint autocorrelation with insufficient pairs, and a mixed-target repair before merging.