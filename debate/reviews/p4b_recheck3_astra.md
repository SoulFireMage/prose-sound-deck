1. **Should-fix — `crates/deck-core/src/text.rs:377–379`** — Fix 2 caches cleaning correctly, but every gap still calls `rfind` and `find` to rediscover its line boundaries. On a long single line, this remains quadratic. Precompute line boundaries once and use `partition_point` to locate them.

2. **Minor — `crates/deck-core/src/analysis/tests.rs:527–530`** — Fix 3 covers the underscore and line-start marker correctly. The mid-line test still misses the regression because `" >"` begins with a space, which prevents marker removal at `text.rs:301`. Use `"a>b"` and assert `gap(1, 2) == ">"`.

3. **Minor — `crates/deck-core/src/text.rs:382–389`** — GapCleaner retains the carriage return in CRLF lines, whereas `lines_with_offsets` strips it at lines 197–199. A trailing backslash consequently escapes the carriage return and disappears from the reconstructed gap. Reusing the existing line ranges would resolve this alongside finding 1.

**Confirmed on static inspection**

- **1 — `scripts/deps_benchmark.py:41,55–68,129,150`** — Both outputs use exclusive temporary creation and replacement. Existing symbolic links are rejected by preflight, and hard links are safely replaced.
- **4 — `README.md:119`** — Bridging exception matches `analysis/stress.rs:84`.
- **5 — `scripts/deps_benchmark.py:238`** — Comment matches scoring behaviour.

No blockers found. No commands run or excluded directories opened.

**Fix first**