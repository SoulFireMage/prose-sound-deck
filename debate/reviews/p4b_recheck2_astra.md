1. **Blocker — `scripts/deps_benchmark.py:55–57,144`** — Fix 1 closes the temporary-file symlink hole. However, `sheet.txt` is still written directly. A pre-existing hard link passes `is_symlink()` and allows `write_text` to truncate the linked file, potentially overwriting tracked content with chapter text. Use exclusive temporary creation and replacement here too.

2. **Should-fix — `crates/deck-core/src/text.rs:361–376`, `crates/deck-core/src/analysis/deps.rs:74–78`** — Fix 7 restores the correct cleaning context but introduces quadratic work on long lines. Every inter-word gap now rescans and cleans the entire surrounding line. Reuse the cleaned paragraph and its offset map, or cache cleaned lines.

3. **Minor — `crates/deck-core/src/analysis/tests.rs:525–529`** — The new gap test misses the underscore case. Its mid-line `>` also has a preceding space inside the gap, so it does not exercise the case where isolated cleaning mistakes the character for a blockquote marker. Add both boundary cases.

4. **Minor — `README.md:113,119,148`** — Fix 9 corrects the general bridging statement and residual exception. The stress section still unconditionally says excluded material breaks the run, although `crates/deck-core/src/analysis/stress.rs:84` honours `stream_bridge`.

5. **Minor — `scripts/deps_benchmark.py:232`** — Fix 6 correctly reports denominators and qualifies the summary and docstring. The inline comment still says failures count wrong on every measure.

**Remaining fixes confirmed on static inspection:**

- **2** — `crates/deck-cli/src/deps.rs:64–69,83–100,114–126` — Bounded writer wait and explicit cleanup diagnostics.
- **3** — `scripts/deps_benchmark.py:71–80,89–114` — Exact ordered comparison against expected dialogue runs.
- **4** — `scripts/deps_benchmark.py:66–68,216–218` — IDs and dialogue fingerprinted, sequential IDs enforced.
- **5 and 8** — `scripts/deps_spacy.py:71–91` — Shared tokens rejected and reverse lookup built in the ownership pass.

No commands run, no excluded directories opened. Benchmark reruns remain independently unverified.

**Fix first**