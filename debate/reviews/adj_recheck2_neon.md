1. **Low** — [README.md](file:///C:/ProseStylist/README.md#L222) (vs [mix.rs](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L557-L563), [mix.rs](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L1302-L1304))
   - **Scenario:** `README.md` still says a mix that trims adjectives tells the model to `"cut filler first"`, which implies moving on to non-filler adjectives after filler is gone. That contradicts the tightened brief (`"cut only filler"`, `"if you are unsure, leave the word in"`, and `"if cutting filler alone gets there"`).
   - **Fix:** Change `"cut filler first"` to `"cut only filler"` in [README.md](file:///C:/ProseStylist/README.md#L222).

2. **Low** — [mix.rs](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L2205-L2206)
   - **Scenario:** `"half"` checks `before(k - 1) == "and"` after `"a"`, so `"two and a half days"` and `"an hour and a half later"` are caught, whereas `"quarter"` only checks `next.is_empty()` after `"a" | "one"`. Consequently `"an hour and a quarter later"` → `"an hour later"` passes (`[] == []`), and `"an hour and a quarter."` (`["quarter"]`) ↔ `"an hour and a quarter later."` (`[]`) behaves inconsistently with `"and a half"`.
   - **Fix:** Mirror the `"half"` arm on line 2206: `(matches!(prev, "a" | "one") && (next.is_empty() || before(k - 1) == "and"))` (`prev` being `"a"` or `"one"` guarantees `k >= 1`).

No bugs, panics, or broken invariants found in the implementation or tests; every finding from the last round is addressed and covered by regression tests.

Clear to commit
