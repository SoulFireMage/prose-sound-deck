# P3b Second Re-check

**Verdict: Almost ready to commit — all high-severity issues from both prior re-checks are resolved, but one medium bug introduced in the new `para_lens` validation (`usize` overflow in `validate()`) should be fixed first** (a ~4-line `checked_add` fix; ideally fix the vacuous preset round-trip assertion and `write_out` rename cleanup in the same pass, ~10 lines total). Nothing affects normal, non-adversarial runs.

This was a static, read-only check using file reads only: no commands were run, nothing under `trials/` or `assets/` was opened, and no chapter text is quoted.

---

## Verification of Fixes (1–9)

### 1. Paths — **Mostly complete (1 low bug, 2 minor nits)**
Checked [cmds.rs](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L42-L117), [cmds.rs](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L665-L683), [cmds.rs](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L882-L915).
- `same_file()` canonicalizes existing paths, falls back to canonicalizing the existing parent directory (`"."` when empty) plus `file_name()`, and case-folds on Windows (`cfg!(windows)`). Relative/absolute aliases and Windows case variants for new files now match.
- `check_paths()` rejects `--out == --report`, `--report == input` for all modes (including dry runs) and `apply`, and `--out == input` whenever `may_replace_input` is `false` (review mode, and `apply`'s `--patches` file while allowing `apply --out` to replace the chapter).
- `write_out()` creates a fresh PID+counter `.deck-tmp` file exclusively via `OpenOptions::new().write(true).create_new(true)`.
- **Low gap:** In `write_out()` ([cmds.rs:102-106](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L102-L106)), `&tmp` is removed if `write_all`/`sync_all` fails, but **not** if `std::fs::rename(&tmp, p)` fails (e.g., read-only or locked target on Windows, or directory), leaving an orphaned `.deck-tmp` file.
- **Minor nits:** `check_paths()` runs before any model calls or file writes, though after `load_config`/`lexargs.load()` (and in `mix_cmd` after `read_input`/`load_profiles`; `build_preset` is needed first to know whether review mode is active). Only the chapter (and `--patches` in `apply`) are passed in `inputs`, not auxiliary inputs like `--preset`, `--curve`, `--replay`, or `--config` (and `transform_cmd` does not call `check_paths()`).

### 2. Transform manifest validation & selection — **Correct and complete**
Checked [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L473-L477), [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L543-L600).
- `validate()` compares full `(id, rule, edits)` tuples in order between `full.transform_patches()` and `set.transforms`, guaranteeing canonical `T:<rule>` IDs, authentic rules, and exact counts.
- `apply()` uses `let manifest = full.transform_patches();` exclusively for `T:*`, `T:<rule>`, `all_rules`, and interaction checks; `set.transforms` is never read during selection.

### 3. Prices — **Implementation correct and complete; new round-trip test has a vacuous assertion**
Checked [cmds.rs](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L792-L828), [preset.rs](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L201-L205), [preset.rs](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L286-L316).
- `build_preset()` applies `--provider`, `--model`, `--base-url`, and `--replay`, then calls `p.with_defaults()` to resolve or clear inferred Anthropic list prices for the newly chosen provider/model *before* applying `--price-in` and `--price-out` (each clearing `prices_inferred = false`).
  - Haiku preset + `--model claude-opus-5-5 --price-in 4` → `4.0 / 20.0`.
  - Haiku preset + `--provider openrouter --model foo --price-in 1` → `Some(1.0) / None` (no stale `0.50`).
  - Haiku preset + unknown Anthropic model + `--price-in 1` → `Some(1.0) / None`.
- `prices_inferred` is now serialized (`#[serde(skip_serializing_if = "std::ops::Not::not")]`) and deserialized (`#[serde(default)]`), so saved-and-reloaded inferred presets continue to track model changes.
- **Test defect (Low #2 below):** In [preset.rs:535-543](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L535-L543), `haiku` is `price_in_per_mtok` (`Some(0.10)`), and the round-trip check asserts `back.with_defaults().provider.price_out_per_mtok > haiku`. Because Haiku's own `price_out_per_mtok` (`Some(0.50)`) is already greater than `Some(0.10)`, this assertion passes even if `prices_inferred` were lost on round-trip.

### 4. `para_lens`, island binding, score bounds, and whole-paragraph placement — **Mostly complete; 1 medium integer-overflow bug in `validate()`**
Checked [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L58-L62), [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L232-L258), [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L486-L524), [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L603-L618).
- `Patch.para_lens` has `#[serde(default, skip_serializing_if = "Vec::is_empty")]`; `Plan::para_lens()` records each paragraph's replacement byte length (including paragraphs the model split with `\n\n`, which still correspond 1-to-1 with original paragraphs and original inter-paragraph separators).
- `validate()` binds every patch to its rebuilt island (`full.islands.get(p.island - 1)`, `p.paras`, `p.span == full.island_span(...)`), checks `p.expected`, bounds `p.objective_delta.abs() <= 1e6`, and bounds `sum(|objective_delta|) <= 1e7` (keeping `round(promised)` well inside exact finite `f64` range).
- In `apply()`, `plan.para_ranges(span, &p.para_lens, p.replacement.len())` requires `span[0]` and `span[1]` to fall on paragraph start/end boundaries and match `para_lens.len()` (when non-empty), cleanly skipping patches as stale when omitting `para.split_long`/`para.split_speaker` leaves a half-paragraph span.
- **Medium bug (new — #1 below):** In [review.rs:504-514](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L504-L514), `at += n;` and `at + sep.len()` use unchecked `usize` addition on untrusted `p.para_lens`.
  - In debug builds, crafted `para_lens` (e.g., `[usize::MAX, 1]`) panics with arithmetic overflow.
  - In release builds (wrapping arithmetic), on a 3+ paragraph island a crafted `para_lens` can wrap `at` back to an earlier separator position and **pass `validate()`** (e.g., for `replacement = "a\n\nb\n\nc"` of length 7, `para_lens = [1, usize::MAX - 1, 4]` produces `at = 1` → sep ok → `3`, `3.wrapping_add(usize::MAX - 1) = 1` → sep ok → `3`, `3 + 4 = 7 == len`), then feed `usize::MAX - 1` into `score_spliced()` where `na + n` wraps and `n as i64` becomes `-2`, corrupting `segs` and breaking `partition_point` / `map()`.

### 5. Per-paragraph `score_spliced()` & framed `apply()` target status — **Correct and complete**
Checked [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L155-L160), [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L199-L229), [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L634-L664).
- `score_spliced()` now receives per-paragraph `ranges` from `Plan::para_ranges()` and returns `(f64, Report)`. Unchanged paragraphs inside a multi-paragraph island have `len_n == len_o` and map back identically to `Plan::framed()`, preserving parity across `gate()`, `patches_for()`, and `apply()`.
- `apply()` uses that single framed `Report` for `objective_after`, `targets[i].after`, and `target_met(&report, t)` (eliminating both the coordinate discrepancy on curve targets and the redundant second `analyze_text()` call).

### 6. Transform interaction (`rule_edits()`) — **Correct and complete (1 tiny wording nit)**
Checked [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L424-L461), [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L588-L600).
- `unmap_rules()` unwinds prior rule logs `t.rules[..i]` in reverse order, and `rule_edits()` builds sorted `(original_pos, before, after)` tuples for each accepted rule in both `full.transforms` and `plan.transforms`. Equal-count edits at different positions or with different `before`/`after` strings now trigger the interaction warning.
- **Minor nit:** When `now.len() == was.len()`, the message reads `"T:... made 1 edit(s) here, not the 1 reviewed, or made them in other places"`.

### 7. One-shot repair after stop + viable repair pool & provenance — **Correct and complete**
Checked [lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L325-L369), [lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L411-L428).
- The `stopped.is_none()` guard around the repair round is removed; `call()` serves cached repairs via `provider.peek()` before checking `stopped`/`budget`, and sends nothing new when uncached after a stop.
- For each candidate in `cands2`, `alone` checks whether the island was kept in `fates2` or passes `plan.gate(lex, &BTreeMap::new(), &[(*ii, rw.clone())].into())` on its own; only then does it enter `pool` and `repaired`. If a later judge refusal drops another island and frees that repair, re-gating recovers it and restores its `"repaired"` fate.

### 8. Embedded profile snapshots drop `chapter_medians` — **Correct and complete**
Checked [review.rs](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L304-L328), [mix.rs](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L753-L852).
- `scoring_snapshot()` strips `chapters`, `correlations`, non-target `(signal, stream)` entries, and clears `chapter_medians` to `Vec::new()` on retained `Stat` values. Scoring never reads `chapter_medians`.

### 9. Reporting, warnings, dry-run parity, docs — **Correct and complete**
Checked [lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L241-L270), [lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L401-L444), [lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L478-L484), [lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L543-L553), [mix.rs](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L1471-L1473), [cmds.rs](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L608-L611), [README.md](file:///C:/ProseStylist/README.md#L175-L195).
- Both `oneshot_with` and `review_with` compare unrounded `budget.spent > cap` with cause-neutral wording (`"a call cost more than was reserved for it"`), and `review_with` no longer calls `plan.actual_usage()` twice.
- `judge_one()` only warns on `Err((attempted, why))` when `attempted` is `true`, so the first stop triggered by the judge is reported once via `stopped` at the end.
- Unread-verdict note covers failed, unsent, and unreadable replies.
- `review_with` dry run returns `actual: plan.actual_usage(&[])` (`cost: Some(0.0)`), matching one-shot.
- `IslandFate.fate` doc comment lists `kept`, `reverted`, `repaired`, `not_sent`, `failed`, and `planned`.
- `README.md` (lines 175, 188, 194) and `--max-cost` CLI help accurately describe cap behavior, edit-interaction warnings, and whole-paragraph skip rules.

---

## Verification of New Tests

- `deck-mix` `a_tampered_patch_set_is_refused` ([tests.rs:345-384](file:///C:/ProseStylist/crates/deck-mix/src/tests.rs#L345-L384)): Solid coverage of cleared transforms, duplicate IDs, swapped `TransformPatch.rule` (asserting `len >= 2`), wrong `paras`, wrong `para_lens` count and sum, huge `objective_delta` (`1e300`), and empty `expected`.
- `deck-core` `a_patch_set_embeds_only_scoring_figures` ([tests.rs:674-683](file:///C:/ProseStylist/crates/deck-core/src/mix/tests.rs#L674-L683)): Verified — checks empty `chapters`, empty `correlations`, only target signal kept, and empty `chapter_medians`.
- `deck-cli` `outputs_never_land_on_inputs_or_each_other` ([cmds.rs:1174-1196](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L1174-L1196)): Verified — checks aliased new paths, Windows case-insensitivity, `--report` on input, `--out == --report`, one-shot vs review `--out == input`, and no `.deck-tmp` leftover after `write_out`.
- `deck-core` preset price round trip ([preset.rs:539-543](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L539-L543)): **Defective assertion** — compares `price_out_per_mtok` against Haiku's `price_in_per_mtok` (`0.10`), which is vacuously true (`0.50 > 0.10`) even if inferred status were not preserved.

---

## Remaining Problems (Ranked by Severity)

### Medium (fix before commit)
1. **Unchecked `usize` overflow in `validate()`'s `para_lens` check** — [review.rs:504-514](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L504-L514)
   - `at += n` and `at + sep.len()` panic in debug builds on large `para_lens` (e.g., `[usize::MAX, 1]`) and can wrap around in release builds on a 3+ paragraph island to pass `validate()` and corrupt `score_spliced()`.
   - **Fix:** Use `checked_add` for both `at.checked_add(*n)` and `at.checked_add(sep.len())`, returning `Err(...)` on overflow.

### Low
2. **Vacuous assertion in preset price round-trip test** — [preset.rs:535,543](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L535-L543)
   - Compare `back.with_defaults().provider.price_in_per_mtok > haiku` (or check exact Opus prices `Some(4.0)` / `Some(20.0)` and `back.provider.prices_inferred`).
3. **`write_out()` leaves its temporary file behind if `rename()` fails** — [cmds.rs:106](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L106)
   - Remove `&tmp` in an `Err` branch around `std::fs::rename(&tmp, p)`, just as lines 102–105 already do for `write_all`/`sync_all`.

### Minor / Polish (non-blocking)
4. **Slightly awkward wording on equal-count transform interaction** — [review.rs:593](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L593): when `now.len() == was.len()`, prints `"made N edit(s) here, not the N reviewed, or made them in other places"`.
5. **Minor path-check / doc scope nits:** `mix_cmd` checks `a.input` (not `--preset`/`--curve`/`--replay`/`--config`), `transform_cmd` doesn't call `check_paths()`, and [README.md:190](file:///C:/ProseStylist/README.md#L190) mentions `--out` safety without mentioning `--report` vs inputs.
6. **Untested newly fixed paths (coverage gaps, not code bugs):** `build_preset` single-price override on model/provider change, omitting `para.split_long` leaving a half-paragraph patch skipped as stale, multi-paragraph curve target parity (`gate`/`patches_for`/`apply`/`met`), equal-count transform interaction warning, and one-shot budget stop followed by cached repair + combined-revert recovery.

---

## Commit Readiness

**Should anything block a commit?**
- **Yes, one small thing:** fix **#1 (`checked_add` in `validate()`'s `para_lens` loop)** before committing, since `validate()` explicitly guards untrusted `PatchSet` JSON (including over `--stdio`) and the fix is 4 lines.
- Fix **#2** (1 line) and **#3** (3 lines) in the same quick edit.
- Once #1 (and ideally #2–#3) are in, **P3b is clear to commit** — no remaining architectural, data-loss, pricing, or scoring blockers were found.
