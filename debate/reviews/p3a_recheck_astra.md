**Serious issues remain.** The fixes address most of the original mechanisms, but there are still cases where losing measurements improves the score, an unmet target produces no islands, or the planner requests changes the gate cannot accept.

I checked both original reviews against the current files. This was a static, read-only review. I ran no commands or tests, accessed neither `trials/` nor `assets/`, and made no changes. The cases below are derived from the code.

## Remaining and new findings

File references below use `crates/deck-core/src/` unless otherwise indicated.

1. **High — A profile can still achieve a perfect envelope score by collapsing to one sample.**  
   `mix.rs:263–269, 275–303, 251–252, 1386–1393`

   The spread floor applies only when `v.len() >= 2`. With one remaining sample, spread and autocorrelation disappear, leaving potentially just a zero spike penalty.

   **Case.** A profile alternates between sentence lengths 12 and 20. A paragraph containing two eight-word sentences is rewritten as one 16-word sentence. The resulting chapter has the correct mean, zero spike rate and zero envelope loss. It counts as met despite having no measurable variation.

   **Fix.** Apply the spread floor to singleton samples too, or explicitly classify insufficient coverage as unmet. Prevent candidates from improving their score by eliminating measurable envelope components. Add a two-to-one-sample gate regression test.

2. **High — The fixed `MISSING` penalty still rewards deleting sufficiently bad measurements.**  
   `mix.rs:215–241, 257–259, 1386–1393, 1457–1461`  
   `README.md:160`

   The penalty is 100 squared sigmas, but actual losses are unbounded.

   **Case.** A previously covered tenth sits 12 sigmas outside its curve band. Its contribution to chapter loss is `144 / 10 = 14.4`. Removing its only measurement reduces that contribution to `100 / 10 = 10`. Both the individual and combined gates see improvement. Complete disappearance of a signal can similarly improve a loss above 100.

   **Fix.** Veto lost baseline coverage independently of the numerical objective, or use a missing penalty guaranteed to exceed that stretch's baseline loss. The README's claim that cutting a sentence cannot win is currently false.

3. **High — Curve flagging can miss every paragraph in an unmet chapter.**  
   `mix.rs:165–175, 202–212, 244–247, 761–776`

   Scoring uses sample positions, but flagging still assigns an entire paragraph to its midpoint tenth and compares its overall mean with the curve there.

   **Case.** One paragraph contains sentences of 10 and 30 words. Their midpoints fall in different tenths. A flat curve targets the original mean of 20, with default tolerance. Both samples are outside their bands, but the paragraph mean is exactly 20. Its midpoint tenth may also contain no sample. The planner produces no island.

   **Fix.** Associate paragraphs with their contributing samples and tenths. Compute paragraph residuals within each offending tenth at the samples' actual positions. Handle paragraphs needing opposite adjustments in different stretches explicitly.

4. **High — Envelope failures caused by autocorrelation can produce no actionable work.**  
   `mix.rs:287–298, 736–743, 779–790, 966–975`

   The planner decides between `Vary` and `Tame` solely from the spread ratio. An envelope can fail because of autocorrelation alone.

   **Case.** A profile alternates 12- and 20-word sentences. The chapter contains ten 12-word sentences followed by ten 20-word sentences. Mean, spread, quantiles and spike rate agree perfectly. Autocorrelation differs by approximately 1.8, producing envelope loss around 12. The planner selects `Tame`, but nothing exceeds p05 or p95, so there are no flags.

   **Fix.** Calculate separate envelope component losses and select instructions from the components that actually fail. For autocorrelation, identify excessively uniform runs or excessive alternation. Provide a fallback when an unmet envelope produces no eligible flags.

5. **High — `envelope_weight = 0` creates an impossible rewrite request.**  
   `preset.rs:348–352`  
   `mix.rs:251–258, 736–743, 1386–1393, 1416–1418`

   Zero is explicitly valid. The met test still requires envelope loss below 0.5, while the gate assigns envelope improvement zero value.

   **Case.** A flat chapter has the correct mean and a varied reference profile. The planner requests variation. Every candidate preserving the mean band has shaped loss zero before and after, so the gate rejects it for failing to move the target. A candidate leaving the band is rejected for increasing loss.

   **Fix.** Define zero-weight semantics consistently. Either reject zero for profile targets, or disable envelope-based planning and acceptance requirements when its weight is zero.

6. **High — Relative targets retain the original direction after transforms cross their band.**  
   `mix.rs:99–105, 695–707, 732–737, 778, 978–980, 1395–1413`

   Profile direction is corrected. Relative direction still comes from the original delta, and already-met relative targets can be flagged when another target is unmet.

   **Case.** Original paragraph length averages 60 words. A relative target requests 50, with band 45–55. A splitting transform brings the mean to 35. The planner still requests shorter paragraphs, and the gate can reject a corrective increase.

   **Fix.** Preserve the requested relative delta for reporting, but calculate active direction from the current location and frozen band. Skip met relative targets. Apply the corresponding direction consistently in movement and overshoot checks.

7. **High — The separate replay provider still permits request-specified file reads over `--stdio`.**  
   `crates/deck-cli/src/cmds.rs:838–845`  
   `preset.rs:368–370`  
   `crates/deck-mix/src/lib.rs:230–235`  
   `crates/deck-mix/src/provider.rs:477–483`

   The profile-name vulnerability itself is fixed. An adjacent, pre-existing file-access route remains through the replay provider.

   **Case.** A non-dry stdio mix with planned batches can select replay and supply a filename outside the profile store. Provider construction reads that file before determining whether it contains valid replay data.

   **Fix.** Disallow request-selected replay files over stdio, or resolve replay identifiers within a trusted store configured by the host. Keep explicit filesystem paths available to the trusted CLI.

8. **Medium — `Vary` can promote nearly the entire chapter to full-scope rewriting.**  
   `mix.rs:779–780, 841–859, 962–965, 1098–1107`  
   `preset.rs:132–135`

   Every eligible paragraph whose local mean is in band gets the same variation flag. This can trigger automatic full scope, which includes unflagged paragraphs too.

   **Case.** A chapter alternates 15- and 17-word sentences against a profile alternating 12 and 20. Every eligible paragraph falls inside the reference band. The spread discrepancy exceeds the envelope threshold and 100% of eligible prose is flagged. The default full-scene threshold is only 60%.

   **Fix.** Rank passages by local variation deficiency and select a distributed subset first. Avoid automatic full-scene promotion based solely on `Vary`, or make that behaviour configurable. A genuinely flat chapter can reasonably require broad intervention, but the current rule cannot distinguish it from localised deficiencies.

9. **Medium — Curve re-binning still changes the score of untouched passages.**  
   `mix.rs:202–212, 234–239, 697–700, 1362–1388`

   The fixed denominator solves dilution. Byte-fraction bins still move when the chapter changes length, and `covered` remains tied to the transformed chapter's original bin indices.

   **Case.** A sparse sample moves from fraction 0.199 to 0.201 because an unrelated earlier island expands. Its former tenth becomes empty and incurs the missing penalty, even though the measurement survives unchanged.

   **Fix.** Preserve baseline stretch identity through assembly, mapping boundaries into candidate coordinates. Distinguish genuine measurement loss from migration across a tenth boundary.

10. **Medium — Rounded profile means can cause a chapter to miss its own asymmetric band.**  
    `profile.rs:156–168, 178–193`  
    `mix.rs:138–144, 179–187, 629–641, 701–705`

    The profile stores a six-decimal mean, while chapter location retains full precision. Stretching a skewed band to the mean can put that rounded mean exactly on an endpoint.

    **Case.** Sentence lengths `[12,12,12,13,13,13,14,14,99]` have mean `202/9 = 22.444444444…` and p75 of 14. The profile stores `22.444444` as its upper endpoint. The identical chapter exceeds that endpoint, registers nonzero loss and can be flagged for shortening.

    **Fix.** Preserve full-precision profile statistics for arithmetic, or use a consistent numerical tolerance when testing band membership. Add a skewed self-profile regression test.

11. **Medium — Equal quartiles discard the requested profile band, and explicit profile tolerance is usually ignored.**  
    `mix.rs:635–641`  
    `preset.rs:59–60, 324–326`

    The quartile branch requires `b > a`. Zero-inflated or heavily repeated signals commonly have equal quartiles despite genuine variation. Conversely, when quartiles differ, the configured tolerance has no effect.

    **Case.** Eight samples of 12 and two of 32 give p25 = p75 = 12 and mean 16. The stated stretched band would be `[12,16]`. The implementation instead uses approximately `[11.78,20.22]` with default tolerance.

    **Fix.** Handle equal quartiles with the same stretch-to-centre rule. Define explicit profile tolerance overrides, or reject an unsupported setting rather than silently ignoring it.

12. **Medium — Flat floating-point runs can still acquire artificial autocorrelation.**  
    `profile.rs:116–145`  
    `mix.rs:147–162, 292–296`

    `robust_sigma` now recognises numerical noise. `ac1` still tests only `den == 0.0`, and the flat-run fallback is used only if `ac1` returns `None`.

    **Case.** Six identical samples of `0.1` can have a computed mean slightly different from `0.1`. The resulting tiny positive denominator produces an autocorrelation of approximately `5/6` despite there being no variation.

    **Fix.** Detect constant or numerically flat disjoint sequences before dividing. Use the same variation threshold in profile construction and envelope scoring.

13. **Medium — Finite curve deltas can still produce NaN and a false zero loss.**  
    `preset.rs:312–326`  
    `mix.rs:88–92, 179–187, 644–665`

    Validation checks the inputs and sigma, but does not check the resulting curve centres or interpolated values.

    **Case.** A finite delta of `1e308` with sigma greater than 2 overflows during centre construction. Two such endpoints can yield `∞ − ∞` during interpolation. Both comparisons in `outside_at` are false for NaN, so the function returns zero.

    **Fix.** Reject non-finite derived centres, offsets, endpoints and losses. Treat non-finite scoring inputs as errors, never as in-band values. `total_cmp` prevents the previous sorting panic but cannot correct invalid arithmetic.

14. **Medium — Repair prompts retain obsolete directions and notes.**  
    `mix.rs:1042–1062, 1074–1080, 1291–1293`  
    `crates/deck-mix/src/lib.rs:243–252`

    Repair gating uses the accepted chapter as its baseline. The repair prompt reuses the original brief, targets and flags.

    **Case.** Two islands initially need to raise a profile's mean. One succeeds and brings the chapter inside the band. The other is retried with its original instruction to raise the mean, even if the remaining problem is now excessive spread.

    **Fix.** Recalculate outstanding needs and directions against the assembled accepted chapter before scheduling repairs. Skip repairs for goals already satisfied.

15. **Medium — The original objective is scored against post-transform curve coverage and anchors.**  
    `mix.rs:538–545, 697–700, 1906–1909`

    The report uses one set of resolved targets for all three stages.

    **Case.** A transform shifts a sample into a previously empty tenth. The original report can receive a `MISSING` penalty for that tenth even though the original never contained a sample there. Structural controls are also evaluated at their transformed positions.

    **Fix.** Retain original-stage anchor positions and coverage for the original objective. Use transformed coverage for the gate and subsequent comparisons.

16. **Low — Stored profile naming rules disagree across entry points.**  
    `crates/deck-cli/src/cmds.rs:82–93, 217–220, 856–876`  
    `preset.rs:297–300, 399–405`

    Profile building permits names with spaces and Unicode characters that the stdio loader rejects. The CLI shorthand trims surrounding spaces, while preset validation rejects them. The stdio listing also uses the path-capable loader.

    **Case.** A profile built as `My Style` appears in the stored profile list but cannot be used by stdio mix or compare.

    **Fix.** Share one stored-name validator across build, list, mix and compare. Use the stored-only loader throughout stdio, and distinguish stored names from explicit CLI paths.

## Recheck of the original findings

Numbers refer to the two review files. **A** = Astra, **N** = Neon.

| Original | Status | Current evidence |
|---|---|---|
| A1 / N2 — Flat envelope | **Partly fixed** | `mix.rs:281–298`. The spread floor works for two or more samples. Singleton collapse and floating-point autocorrelation remain. |
| A2 / N1 — Stdio profile paths | **Fixed** | `cmds.rs:82–104, 844, 887`, `preset.rs:391–395`. Stored-name loading, prevalidation and target-kind filtering are present. See separate replay issue above. |
| A3 — Mean-only profile success | **Fixed** | `mix.rs:115–117, 251–252, 736–743, 1880–1881`. Envelope acceptance now participates in planning and reporting. |
| A4 / N5 — Frozen direction | **Partly fixed** | `mix.rs:99–105, 701–705`. Profile direction is corrected after transforms. Relative direction and repair remain stale. |
| A5 / N3.1 — Curve scoring versus brief | **Partly fixed** | `mix.rs:234–246, 761–776`. Sample-position scoring is correct. Paragraph-midpoint flagging remains inconsistent. |
| A6 / N3.3 — Disappearing curve samples | **Partly fixed** | `mix.rs:215–241`. Fixed denominator works. Missing penalties and re-binning remain problematic. |
| A7 / N6.1 — Discarded curve-file settings | **Fixed** | `preset.rs:236–252`, `cmds.rs:579–583`. Dedicated strict deserialisation rejects other sections. |
| A8 — Profile band | **Partly fixed** | `mix.rs:635–641`. Asymmetric quartiles work for distinct endpoints. Equal quartiles and explicit tolerance remain unresolved. |
| A9 / N7 — Structural anchor drift | **Partly fixed** | `mix.rs:538–566, 1222–1254`. Transform mapping is sound. Rewrite mapping remains approximate, now documented at `README.md:164`. |
| A10 / N9.4 — Multi-target and combined gate | **Fixed for the revised contract** | `mix.rs:1384–1393, 1457–1468`, `README.md:162`. One target must improve, and combined curve/profile losses cannot rise beyond the numerical tolerance. |
| A11 / N6.2 — CLI target conflicts | **Fixed** | `cmds.rs:576–597`, `preset.rs:246–251`. Explicit duplicates are rejected and CLI targets replace preset targets. |
| A12 — Dictionary compatibility | **Fixed for dictionary matching** | `profile.rs:209–235`, `mix.rs:599–624`, `lexicon.rs:75–84`. Hashes are stored and checked, and older profiles warn. Profile schema validation is still absent. |
| A13 / N8 — Rounded sigma and sorting panic | **Fixed for the original case** | `mix.rs:147–162, 630–633, 665–682, 887, 1454`. Resolved sigma retains precision and sorts use `total_cmp`. Derived-value overflow remains separate. |
| A14 / N9.2 — Coincident controls | **Fixed** | `mix.rs:649–661`. Conflicts are rejected and agreeing points coalesce. |
| A15 — Truncated direction notes | **Fixed** | `mix.rs:1074–1080`. All notes are rendered. |
| N3.2 — Already-met curves flagged | **Fixed** | `mix.rs:732–733`. Met curves explicitly select `Need::Nothing`. |
| N4 — Mean against median | **Fixed** | `mix.rs:626–629`, `README.md:159`. Both locations use means for populated current profiles. |
| N9.1 — Surrounding spaces | **Fixed for presets** | `preset.rs:297–300`. Surrounding whitespace is rejected. Entry-point inconsistencies remain. |
| N9.3 — Missing p05/p95 disables envelope | **Fixed** | `mix.rs:634, 283–297`. Quantiles are optional independently of spread and autocorrelation. |

## Test coverage and merge recommendation

The new genuinely flat chapter test at `mix/tests.rs:430–447` is a meaningful improvement. The anchor mapping, coincident-control, strict curve-file and stored-name tests are also useful.

One existing assertion should be corrected at `mix/tests.rs:332`. It still checks the profile **median** against the resolved centre. Its symmetric fixture conceals the change to mean-based comparison.

I found **no defect in the ordinary `map_through` arithmetic** given the sorted, non-overlapping edits produced by `transform.rs:637–650, 667–699`. I also found no asymmetric-band overshoot defect in the revised profile gate. Its early `continue` correctly leaves directional overshoot checks to relative targets.

**I would hold the merge pending findings 1–7**, particularly the disappearing-measurement cases, curve flagging mismatch and envelope planning dead ends. Those affect core correctness even with ordinary inputs.