1. **High — `crates/deck-core/src/mix.rs:1252–1295`** — A relative or profile target can request fewer adjectives without `ADJECTIVE_CARE`. If no eligible paragraph is flagged for that target, but another target produces a batch, `Need::Move` still emits the trimming instruction. The care condition finds no corresponding flag. `Need::Vary` has the same mismatch. Skip targets with empty `pushes` before generating their advice, or derive care from the instructions actually emitted.

2. **High — `crates/deck-core/src/mix.rs:2103–2125`** — Plural fractions escape the gate. Changing `two fifths` to `two sixths` leaves both sequences as `["two"]`. Likewise, `halves` is unrecognised. Add plural fraction forms and regression tests that change only the denominator. Qualify the coverage claim in `README.md:222` to acknowledge the heuristic and deliberate exclusions.

3. **Medium — `crates/deck-core/src/mix.rs:2123`** — Compound ordinals ending in `second` lose their final component. Changing `twenty-second` to `twenty` passes the check. Recognise `second` following a tens word, ideally retaining hyphen information. This preserves the deliberate exemption for `a second`.

4. **Medium — `crates/deck-core/src/mix.rs:2117–2124`** — The context rule can reject the very filler edits this change encourages. Removing `very` from `the very second` introduces a counted `second` because its preceding word changes. Similarly, `quarters` can mean accommodation and `half` can modify an adjective. Narrow these ambiguous matches and test legitimate rewrites alongside genuine numerical changes.

5. **Medium — `crates/deck-core/src/mix.rs:561, 1294–1295, 1374`** — The instruction to return a paragraph unchanged when it contains no filler conflicts with other targets. A mixed-direction curve can require more adjectives elsewhere, and an unrelated sentence-length target can still require editing. The same brief reaches every batch, including repairs and batches whose only downward flags were dropped by `max_islands`. Limit the instruction to adjective removal and explicitly permit other requested edits.

6. **Medium — `crates/deck-core/src/mix.rs:1981–1988`** — Digits and number words are compared independently. Changing `2 horses and three riders` to `three horses and 2 riders` passes both comparisons while exchanging the quantities. Compare a single ordered sequence of digit and recognised word tokens, preserving the existing digit checks.

7. **Low — `crates/deck-core/src/mix/tests.rs:698–746`** — The restoration test checks only a diagnostic, and the care test covers only relative targets. Exercise the full gate with one failing and one valid changed paragraph, asserting the resulting text. Add profile move, vary and tame cases, upward-only and mixed curves, and an unflagged adjective target alongside another active target. The catalogue test also silently skips every validation error, which can conceal lost coverage.

Static review only, as requested. No commands run or files changed.

Fix first