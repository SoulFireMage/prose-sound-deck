1. **Medium — `crates/deck-core/src/mix.rs:2206–2211`**. Changing “a quarter past six” to “a quarter to six” passes the number check. Both yield `["quarter", "six"]`, despite a thirty-minute difference. Preserve `past` or `to` in the recognised clock-time quantity and add a regression test.

2. **Medium — `crates/deck-core/src/mix.rs:844,1302–1305`**. The conditional adjective target can still be impossible. Passage densities of `[0, 20, 0, 20]` give a mean of 10 and a robust deviation of 14.826, so `-1` requests roughly −4.8 adjectives per 100 content words. Suppress the numerical aim when it falls outside the attainable range, retaining the filler-only instruction.

3. **Low — `README.md:222`**. “Cut filler first” implies that other adjectives may subsequently be cut. The revised brief explicitly permits cutting only filler. Change “first” to “only” for consistency.

4. **Low — `crates/deck-core/src/mix/tests.rs:727–729`**. The previous Neon review’s standalone “one-quarter” versus “a quarter” scenario still lacks a regression test. The quarter-hour test exercises a different branch. Add `same("one-quarter", "a quarter")` and assert that both retain `quarter`.

No panic found by inspection. No commands or tests run.

Fix first