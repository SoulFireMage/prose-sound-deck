1. **Minor — `crates/deck-core/src/text.rs:380–384`** — If `s` falls between `\r` and `\n`, the preceding line is excluded, so the synthetic joining space disappears. For `"a\r\nb"`, `gap(2, 3)` returns `""` instead of `" "`. Unreachable through the current word-span caller (`analysis/deps.rs:76`). An `e` at that boundary behaves correctly.

**Confirmed on static inspection**

- **1 and 3 — `text.rs:372–388`** — Precomputed line ranges eliminate repeated boundary scans and correctly preserve trailing backslashes before CRLF.
- **2 — `analysis/tests.rs:525–537`** — Both regression tests now exercise their intended failures.
- **`text.rs:380–390`** — Source start, EOF, empty input, BOM-only input and gaps inside the BOM are index-safe.

No blockers or should-fix findings. No commands run or excluded directories opened.

**Clear to commit**