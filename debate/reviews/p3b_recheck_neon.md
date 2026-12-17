### Overall Verdict

**No serious (release-blocking) problems remain.** All high-priority issues from both prior reviews—wrong-paragraph splicing, `T:repair` crashes, hidden transforms running via `transforms: []`, `--stdio` `base_url` key exfiltration, stale inferred Anthropic prices on `--model` override, miscounted review usage, budget caps blocking cache hits, failed repairs overwriting viable Round 1 candidates, inaccurate judge coverage, and review `--out` overwriting the manuscript—have been fixed.

Three **medium** gaps remain (each a small, localized fix), along with a handful of **low/minor** edge cases.

---

### Verification of Fixes (1–17)

1. **`apply` placement & `validate()`** ([review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L376-L530), [mix.rs](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L725-L741)) — **Mostly complete; 1 medium gap, 1 minor edge case.**
   - Substring search (`match_indices`) is completely gone. `apply()` rebuilds the review plan with `plan_inner(..., false)` (skipping LLM provider checks), checks `post_hash`, `config_hash`, `assets`, unique canonical `island.rank` ids, finite `objective_delta`, and non-empty `expected` matching `full.post.get(p.span[0]..p.span[1])`.
   - `unmap_through` and `map_through` are monotone non-decreasing, handle edits in reverse/forward pass order including `"repair"` logs, and use safe `.get(...)` slicing so a patch can never jump onto a lookalike passage elsewhere.
   - **Gap (Medium #2):** `validate()` checks `(t.id, t.edits)` on `set.transforms` ([review.rs:413-417](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L413-L417)), but **does not check `t.rule`**.
   - **Edge case (Low #6):** Omitting `para.split_long` or `para.split_speaker` still maps a patch for the split half back to the exact matching substring inside the unsplit paragraph and applies it mid-paragraph.

2. **Exactly the accepted rules run** ([review.rs:482-492](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L482-L492)) — **Correct** (assuming `t.rule` is also validated in #1).
   - `all_rules` reuses `&full` only after `validate()` has proven `full.transform_patches()` matches `set.transforms` (closing the `transforms: []` hole). Any subset—including empty acceptance—sets `preset.transforms.only = Some(rules...)`, which `TransformConfig::enabled()` honors as zero rules when empty.

3. **Repairs dropped from selectable patches** ([review.rs:246-262](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L246-L262)) — **Correct and complete.**
   - `transform_patches()` filters out `r.rule == "repair"` and merges duplicate rule logs. `"repair"` is never passed into `preset.transforms.only`, runs automatically after whichever lexical rules run in `transform::run`, and its `RuleLog` edits remain in `TransformOutput` for `unmap_through`/`map_through`.

4. **Edit-count mismatch warning for accepted rules** ([review.rs:495-502](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L495-L502)) — **Correct (as specified); minor limitation.**
   - Correctly warns whenever an accepted rule produces a different edit count than reviewed when another rule was omitted.
   - *Limitation (Low #7):* Does not detect same-count interactions where a rule edits a different occurrence or text with the same total count.

5. **`--stdio` `mix` refuses `base_url`** ([cmds.rs:989-991](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L989-L991)) — **Correct and complete.**
   - `preset.provider.base_url.is_some()` is rejected before any provider construction or profile loading, covering both `oneshot` and `review` over `--stdio`. No other `--stdio` op constructs a provider.

6. **`prices_inferred` on `ProviderConfig`** ([preset.rs:203-204](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L203-L204), [preset.rs:286-316](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L286-L316), [cmds.rs:743-750](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L743-L750)) — **Mostly complete; 1 low edge case.**
   - `with_defaults()` correctly re-derives Anthropic list prices when `prices_inferred` is true, clears them for unknown Anthropic models or non-Anthropic providers, and leaves explicit prices alone.
   - **Edge case (Low #4):** Passing only *one* of `--price-in` or `--price-out` on an Anthropic preset whose prices were inferred clears `prices_inferred = false` while leaving the other half set to the old model's inferred price.

7. **Input reservation & `max_cost` overrun warning** ([lib.rs:112](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L112), [lib.rs:433-437](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L433-L437), [lib.rs:540-544](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L540-L544), [README.md:194](file:///C:/ProseStylist/README.md#L194)) — **Correct and complete.**
   - Reservation floors input tokens at `(system.len() + user.len()) / 2 + 64`; both `oneshot_with` and `review_with` emit a warning if `actual.cost > cap`, and the README accurately describes `--max-cost` as a firm practical cap rather than a strict guarantee.

8. **Scoring parity via `Plan::score_spliced`** ([review.rs:152](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L152), [review.rs:191-221](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L191-L221), [review.rs:536-562](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L536-L562)) — **Incomplete; 1 medium bug remains.**
   - `objective_after` and interaction warnings in `apply()` now match `patches_for()` via `score_spliced`.
   - **Bug (Medium #1):** `score_spliced()` discards its framed `Report`, and `apply()` then computes `let report = plan.analyze_text(&text, lex);` unframed ([review.rs:540](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L540)) and passes it to `target_met(&report, t)` ([review.rs:560](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L560)), so **curve targets' `targets[i].met` is still unframed** and can disagree with `objective_after`.

9. **Usage (`CallLog.billed`, `Plan::actual_usage`)** ([mix.rs:2103-2119](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L2103-L2119), [mix.rs:2239-2260](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L2239-L2260), [lib.rs:106,136,162,548](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L106)) — **Correct and complete.**
   - Shared across one-shot and review; cached calls increment `cached` only and exclude their tokens; unbilled failures (`Billed::No`) are excluded; billed failures (`Billed::Usage` / `Billed::Unknown`) increment `calls` and force `cost: None` if unpriced.

10. **`Provider::peek` before budget check** ([provider.rs:60-62](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L60-L62), [provider.rs:470-472](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L470-L472), [lib.rs:105-119](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L105-L119)) — **Correct and complete.**
    - `call()` computes `max_tokens` once and calls `provider.peek()` before inspecting `stopped` or `budget.check()`. `Cached::peek()` hashes the exact same inputs as `Cached::complete()`.

11. **One-shot repair pool, provenance, and reasons** ([lib.rs:319-366](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L319-L366), [lib.rs:408-424](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L408-L424)) — **Mostly complete; 1 low edge case.**
    - A failed repair no longer clobbers a viable Round 1 candidate in `pool`; `repaired: BTreeSet<usize>` preserves `"repaired"` provenance across judge re-gating; `f.reasons` is cleared on repair success.
    - **Edge case (Low #5):** Because `pool` only inserts `f2.fate == "kept"`, a Round 2 repair that passes individual checks but is reverted only in Round 2's combined check is not saved in `pool` (relevant if Round 1 had failed hard checks or been malformed and an earlier island is later refused by the judge).

12. **Judge coverage & warnings** ([lib.rs:253-260](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L253-L260), [lib.rs:374-406](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L374-L406), [mix.rs:2319](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L2319), [mix.rs:2349-2353](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L2349-L2353)) — **Correct and complete.**
    - `report.judge` accurately counts kept-read, refused, and kept-unread islands; dry run reports `"on (planned)..."`; `Plan::report()` skips `round == 3` so judge errors aren't duplicated as `"batch N"`; `judge_one()` suppresses repeated stop warnings while still allowing cached verdicts to return.

13. **Trimmed embedded profiles & range validation** ([review.rs:266-285](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L266-L285), [mix.rs:753-764](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L753-L764)) — **Correct and complete** (tiny leftover noted in Low #7).
    - `scoring_snapshot()` strips `chapters`, `correlations`, and all non-target `(signal, stream)` entries. `plan_inner()` rejects non-finite, `|v| >= 1e12`, out-of-range `spike_rate` (`[0, 1]`), out-of-range `ac1` (`[-1, 1]`), and non-finite `chapter_medians`.

14. **Review `--out` path collision checks** ([cmds.rs:818-833](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L818-L833)) — **Incomplete; 1 medium gap.**
    - Checks `--out` against `input` and `--out` against `--report` before running calls.
    - **Gap (Medium #3):** Does **not** check `--report` against `input`, and `same()` falls back to raw `Path::eq` when new output files do not exist yet.

15. **Review `rejected` coverage & `round()` `"failed"` vs `"not_sent"`** ([lib.rs:222-226](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L222-L226), [lib.rs:498-539](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L498-L539)) — **Correct and complete.**
    - Failed, unsent, and malformed candidates are recorded in `PatchSet.rejected`; islands with no well-formed candidates report `"no candidate came back (see rejected)"`; `round()` distinguishes `"failed"` from `"not_sent"`.

16. **Misc polish** — **All four verified and complete.**
    - `oneshot_with()` forces `Mode::Oneshot` ([lib.rs:289](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L289)).
    - Dry-run one-shot warns that a repair round can add up to `self.batches.len()` calls ([mix.rs:2324-2326](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L2324-L2326)), matching `Plan::repair_batches()` ([mix.rs:1307-1319](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L1307-L1319)).
    - `review_summary()` uses `\n` escapes and falls back to `", judge: meaning changed"` when `v.issues.is_empty()` ([cmds.rs:635-661](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L635-L661)).
    - `apply` is listed in `--stdio` help and unknown-op errors ([main.rs:19](file:///C:/ProseStylist/crates/deck-cli/src/main.rs#L19), [cmds.rs:1063](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L1063)).

17. **Hard negation/attribution in review documented** ([README.md:213](file:///C:/ProseStylist/README.md#L213)) — **Verified.**

**New tests** ([deck-mix/src/tests.rs:308-387](file:///C:/ProseStylist/crates/deck-mix/src/tests.rs#L308-L387), [deck-core/src/mix/tests.rs:298-314](file:///C:/ProseStylist/crates/deck-core/src/mix/tests.rs#L298-L314), [deck-core/src/mix/tests.rs:659-671](file:///C:/ProseStylist/crates/deck-core/src/mix/tests.rs#L659-L671), [preset.rs:533-541](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L533-L541)):
All seven tests are present and test the intended behavior. Notably, `apply_never_moves_a_patch_onto_a_lookalike_passage` uses a relative target rather than a curve target (missing Medium #1), and `a_tampered_patch_set_is_refused` does not test a tampered `TransformPatch.rule` (missing Medium #2).

---

### Remaining Problems (Ranked by Severity)

#### Medium

1. **`apply()` still computes `AppliedTarget.met` on an unframed report**
   - **Where:** [review.rs:539-540](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L539-L540), [review.rs:552-562](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L552-L562)
   - **Detail:** `score_spliced()` frames its `Report` back to `plan.post` coordinates, computes `objective_after`, and drops the framed `Report`. Line 540 then runs a second, unframed `plan.analyze_text(&text, lex)` and passes it to `target_met(&report, t)`. For `TargetKind::Curve` targets, `target_met()` checks `curve_bins` and `tenths_touched` on byte spans, so a patch that changes paragraph length can make `targets[i].met` contradict `objective_after` (e.g., `objective_after == 0.0` while `met: false`, or vice versa).
   - **Fix:** Return `(f64, Report)` from `score_spliced()` (or factor out `frame_spliced()`) and pass the framed `Report` to `target_met()` (also removing the redundant second analysis of `&text`).

2. **`validate()` does not verify `TransformPatch.rule` against `TransformPatch.id` / the rebuilt plan**
   - **Where:** [review.rs:413-417](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L413-L417), [review.rs:456-492](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L456-L492)
   - **Detail:** `validate()` compares `(t.id, t.edits)` between `full.transform_patches()` and `set.transforms`, ignoring `t.rule`. Yet `apply()` reads `t.rule` for `T:*`, `T:<rule>`, `all_rules`, `preset.transforms.only`, and `report.transforms`. A tampered `PatchSet` with `id: "T:typo.whitespace", rule: "para.split_long", edits: 1` passes `validate()`; accepting `T:*` runs `typo.whitespace` while reporting `transforms: ["para.split_long"]`, and accepting `T:para.split_long` as part of a multi-transform subset actually runs `para.split_long` even though `set.preset` never enabled it.
   - **Fix:** Compare `(t.id, t.rule, t.edits)` in `validate()`.

3. **Review mode does not refuse `--report` pointing at the input manuscript (and `same()` misses non-existent equivalent paths)**
   - **Where:** [cmds.rs:818-833](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L818-L833)
   - **Detail:** `mix_cmd` checks `--out` against `a.input` and `--report`, but never checks `--report` against `a.input`, so `deck mix chapter.md --mode review --report chapter.md` still overwrites `chapter.md` with JSON. Additionally, when `--out` and `--report` are new files that do not exist yet, `std::fs::canonicalize` fails for both and `same()` falls back to raw `a == b`, missing `./patches.json` vs `patches.json` or case differences on Windows (`Patches.json` vs `patches.json`).
   - **Fix:** Also check `if let Some(r) = &a.report { if a.input != "-" && same(r, Path::new(&a.input)) { bail!(...); } }`, and for non-existent paths canonicalize the parent directory + filename (case-folded on Windows).

#### Low / Minor

4. **Passing only one of `--price-in` or `--price-out` on an Anthropic preset with inferred prices keeps the other stale inferred price**
   - **Where:** [cmds.rs:743-750](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L743-L750)
   - **Detail:** Loading an Anthropic Haiku preset (`prices_inferred = true`, `0.10 / 0.50`) and passing `--model claude-opus-5-5 --price-in 4.0` or `--provider openrouter --model foo --price-in 1.0` clears `prices_inferred = false` while leaving `price_out_per_mtok = Some(0.50)` from Haiku.
   - **Fix:** If `p.provider.prices_inferred` is true when either `--price-in` or `--price-out` is supplied, clear both inferred prices first before applying the CLI flags.

5. **One-shot repair + judge pool does not retain an individually valid repair that was reverted only in Round 2's combined check**
   - **Where:** [lib.rs:337-342](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L337-L342)
   - **Detail:** `pool` only replaces an island's entry when `f2.fate == "kept"`. If Round 1 failed a hard check (or was malformed, absent from `pool`) and Round 2 produced an individually valid repair that only overshot alongside an earlier island, a subsequent judge refusal of that earlier island cannot recover the Round 2 repair.

6. **Omitting `para.split_long` or `para.split_speaker` still splices into a half-paragraph**
   - **Where:** [review.rs:507-518](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L507-L518)
   - **Detail:** Because `para.split_long` replaces `" "` with `"\n\n"`, `unmap_through` + `map_through` maps a patch for the first or second split half onto that exact half inside the unsplit paragraph, where `p.expected` matches verbatim. It always targets the right sentences (never another paragraph), but does not require `span` to still sit on paragraph boundaries in `plan.doc`.

7. **Small leftovers / polish**
   - `scoring_snapshot()` ([review.rs:266-285](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L266-L285)) leaves `Stat.chapter_medians` populated on retained target signals even though scoring never reads it.
   - Transform interaction warning ([review.rs:495-502](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L495-L502)) compares edit counts only, not whether the same count of edits landed on different occurrences/text.
   - For multi-paragraph islands on curve targets, `score_spliced()` scales the whole island span linearly whereas `gate()` frames per paragraph via `Plan::framed()`, so `patches_for()` and `apply()` agree with each other while differing slightly from `gate()`.
   - Minor nits: `review_with()` calls `plan.actual_usage(&calls)` twice ([lib.rs:540,548](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L540-L548)); `IslandFate::fate` doc comment omits `"failed"` and `"planned"` ([mix.rs:1471](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L1471)); `judge_note` says `"(the judge could not be reached)"` even when `unread` was caused by a malformed judge JSON reply ([lib.rs:404](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L404)); `dry_run` `actual.cost` is `Some(0.0)` in `oneshot_with` vs `None` in `review_with`.
