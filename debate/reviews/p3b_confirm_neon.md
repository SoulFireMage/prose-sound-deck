# P3b — Final Confirmation

**Verdict: Clear to commit.** All seven items are implemented in production code, and the prior commit blockers (hard/symlink overwrite and `para_lens` overflow) are resolved. I found two minor test-assertion gaps and a couple of small wording/scope nits, none of which should block the commit.

*(Static, read-only review via file reads only; no commands run, nothing under `trials/` or `assets/` opened.)*

---

## Confirmation of Items 1–7

1. **Hard/symbolic links & `write_out` — Confirmed.**
   - [`write_out()`](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L84-L122) writes exclusively (`create_new(true)`) to a fresh `.deck-tmp` file, syncs, and atomically replaces the destination path via `std::fs::rename`, removing `&tmp` on write, sync, **and** rename errors. A hard link or symlink (including a dangling symlink to `--out`) is replaced as a directory entry without writing through to its target.
   - All outputs and reports in [`transform_cmd`](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L249-L252), [`profile_cmd`](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L314), [`apply_cmd`](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L694-L697), and [`mix_cmd`](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L919-L933) now go through `write_out`.

2. **`check_paths` coverage & tests — Confirmed.**
   - [`mix_cmd`](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L897-L915) checks `preset`, `config`, `curve`, and `replay` before loading anything, then checks `input` once the mode is known.
   - [`apply_cmd`](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L678-L687) checks `patches` and `config` (`may_replace_input = false`), then `input` (`true`), before loading.
   - [`transform_cmd`](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L229-L235) checks `preset` and `config` (`false`), then `input` (`true`), before loading.
   - [`outputs_never_land_on_inputs_or_each_other`](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L1194-L1227) covers genuine relative vs. absolute new paths, Windows case folding, and hard-link preservation via `write_out`.

3. **`validate()` & `para_ranges()` — Confirmed.**
   - [`validate()`](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L505-L533) rejects empty/whitespace-only `replacement` and `0` in `para_lens`, uses `checked_add` bounded by `p.replacement.len()` for both paragraph lengths and separators, checks `is_char_boundary(at)`, verifies exact separators, and requires `at == p.replacement.len()`.
   - [`para_ranges()`](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L247-L259) checks `paras.len() != count` (supplied from validated `p.paras` via `para_count(p)`) *before* the `lens.is_empty()` branch, so empty `para_lens` still enforces whole-paragraph endpoints and exact paragraph count.

4. **Unified edit cost — Confirmed.**
   - [`Plan::edit_cost()`](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L1618-L1641) now uses `Plan::island_texts()`, preserving the island's actual inter-paragraph separators—byte-for-byte identical to `(expected, replacement)` in [`patches_for()`](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L160) and [`apply()`](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L652).

5. **Per-price provenance — Confirmed.**
   - [`ProviderConfig`](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L203-L206) tracks `price_in_inferred` and `price_out_inferred` independently (serialized when `true`).
   - [`with_defaults()`](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L289-L322) refills or clears each inferred price independently on model/provider changes while leaving explicit prices intact; [`build_preset()`](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L827-L835) clears only the overridden price's flag.
   - [`rejections_name_the_problem`](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L546-L558) asserts exact Opus prices (`Some(20.0)`) after JSON round-trip and includes a mixed given/inferred case. *(See minor test nit below.)*

6. **`Billed::Usage` reported cost — Confirmed.**
   - [`Billed::Usage`](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L32) carries `cost: Option<f64>`, populated from `usage.cost` in [`OpenAiCompatible::complete`](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L294-L297) and preferred over `plan.price_exact()` in [`call()`](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L125).

7. **Wording — Mostly confirmed (tiny README nit).**
   - Interaction warning ([`review.rs:607-612`](file:///C:/ProseStylist/crates/deck-core/src/mix/review.rs#L607-L612)) cleanly distinguishes equal-count (`"made its N edit(s) in other places than those reviewed"`) from different-count changes.
   - `--max-cost` CLI help ([`cmds.rs:620-622`](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L620-L622)) removes the overpromise and states the input side is a generous estimate.
   - [`README.md:175,194`](file:///C:/ProseStylist/README.md#L175) explicitly notes the input estimate/heuristic and `"not a guarantee"`, though both sentences still open with `"the most that call could cost"` / `"the most it could cost"`.

---

## New Findings (Non-Blocking)

- **Dead overflow test branch ([`deck-mix/src/tests.rs:377-380`](file:///C:/ProseStylist/crates/deck-mix/src/tests.rs#L377-L380)):** `if t.patches[0].para_lens.len() >= 2` never runs because `twin_review()` uses flagged scope on `TWIN`, producing 1-paragraph islands (`para_lens.len() == 1`). The production `checked_add` code is sound, but this test branch is currently a no-op.
- **Coincidental price in mixed provenance test ([`preset.rs:553,558`](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L553-L558)):** The given input price is `Some(4.0)`, which also happens to be `claude-opus-5-5`'s list input price (`4.0`), so the assertion proves `price_out_per_mtok` followed Opus (`20.0`) but wouldn't distinguish a preserved `price_in` from a re-inferred one. Changing `4.0` to e.g. `7.0` closes the coincidence.
- **Minor nits:**
  - `check_paths()` does not include an implicit `./deck.toml`, a `replay_file` set inside a preset file, or a file-path profile target; `mix_cmd` could also check `a.input` right after `build_preset(&a)` (before loading `lex`/`src`/`profiles`); and `check_paths` says `"this output is not the chapter"` even when rejecting `--out == --preset` in `transform`/`apply`/one-shot.
  - `README.md:175,194` still has the lead phrase `"the most ... could cost"` noted above.

---

## Should Anything Block the Commit?

**No.** Nothing found affects runtime safety, data protection, scoring, or cost accounting. Fixing the two test assertions (~5 lines total) is optional and worthwhile, but **P3b is ready to commit**.
