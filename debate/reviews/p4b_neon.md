### P4a confirmation (commit `6b153da`)

All six findings from [p4a_neon.md](file:///C:/ProseStylist/debate/reviews/p4a_neon.md) are confirmed resolved:
- **#1 (blocker, overlapping windows):** [stress.rs:94-125](file:///C:/ProseStylist/crates/deck-core/src/analysis/stress.rs#L94-L125) now closes windows on whole-word boundaries (single oversized words form their own window; final tails require `syl * 2 >= size`), covered by [tests.rs:380-397](file:///C:/ProseStylist/crates/deck-core/src/analysis/tests.rs#L380-L397).
- **#2 (blocker, experimental targets):** Experimental signals stay measured-only; [MainWindow.xaml.cs:443-449](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L443-L449) disables `TargetSlider` and shows `"—"` for any `"experimental"` signal.
- **#3 (should-fix, collateral drift):** [mix.rs:627](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L627) and [mix.rs:933](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L933) exclude `stress.*` (and the P4 `syntax.*` signals) via `NOT_MONITORED`, leaving P2 monitoring unchanged.
- **#4 (should-fix, docs vs code):** [catalogue.rs:69-80](file:///C:/ProseStylist/crates/deck-core/src/catalogue.rs#L69-L80) and [README.md:113-123](file:///C:/ProseStylist/README.md#L113-L123) now match `stress.rs` (including the P4b wording fix for scene-level smoothing on non-stress windowed signals).
- **#5 (minor, smoothing across breaks):** [stress.rs:82-131](file:///C:/ProseStylist/crates/deck-core/src/analysis/stress.rs#L82-L131) smooths per unbroken segment, tested in [tests.rs:400-408](file:///C:/ProseStylist/crates/deck-core/src/analysis/tests.rs#L400-L408).
- **#6 (minor, CLI flag & tests):** `--stress-window-syllables` is wired in [main.rs:245](file:///C:/ProseStylist/crates/deck-cli/src/main.rs#L245) / [main.rs:484](file:///C:/ProseStylist/crates/deck-cli/src/main.rs#L484), and [tests.rs:380-429](file:///C:/ProseStylist/crates/deck-core/src/analysis/tests.rs#L380-L429) covers the missing boundary and prominence cases.

---

### P4b/P4c review

1. **[should-fix] `root_ok` in the benchmark counts a verb-rooted unit as right even when spaCy tags the root non-verb (`root_pos = null`)** — [deps_benchmark.py:243](file:///C:/ProseStylist/scripts/deps_benchmark.py#L243), [README.md:154](file:///C:/ProseStylist/README.md#L154)
   - `root_ok += (s_root == g_root) if g_verb else (not s_verb)` checks `s_verb` on the `else` branch (gold fragment: right iff `root_pos` is `null`), but omits `s_verb` on the `if g_verb` branch.
   - If gold says word `k` is the main verb and spaCy makes word `k` the root but tags it `NOUN`/`ADJ` (so `syntax.root_pos` returns `null`), `root_ok` still scores it as right—contradicting both the `else` branch and the README table header ("What the signals read" / "Main word right (or rightly not a verb)").
   - Fix: change to `(s_verb and s_root == g_root) if g_verb else (not s_verb)`, then re-run `score` to check whether the `89.6%` figure at [README.md:154](file:///C:/ProseStylist/README.md#L154) changes.

2. **[should-fix] Heading-token selection on multi-token words can pick leading punctuation or introduce avoidable word-level cycles** — [deps_spacy.py:94-107](file:///C:/ProseStylist/scripts/deps_spacy.py#L94-L107)
   - `rep = next((t for t in toks if t.head.i == t.i), None) or next((t for t in toks if w not in owners[t.head.i]), toks[0])` takes the *first* token in `toks` whose direct head is outside `w`.
   - Two failure modes:
     - **Leading-apostrophe elisions** (`'Cause`, `'em`, `'tis`, `'twas`—kept as one word by [text.rs:466-483](file:///C:/ProseStylist/crates/deck-core/src/text.rs#L466-L483)): if spaCy splits `'` as `PUNCT` and attaches both `'` and the lexical token outside `w`, `rep` selects `toks[0]` (`'`, `pos_="PUNCT"`, `dep_="punct"`), losing the word's true POS and dependency label.
     - **Crossed / punctuation-bridged multi-token attachments:** if `t0` (in `w`) attaches to a token in another word `w'` (or external punctuation) that itself descends from `t1` (also in `w`), picking `t0` instead of the shallower ancestor `t1` creates a word-level cycle `w <-> w'` (or steals `t0`'s `dep_`/`pos_`). Note also that `head.count(-1) != 1` at [deps_spacy.py:106-107](file:///C:/ProseStylist/scripts/deps_spacy.py#L106-L107) does **not** catch a cycle under a separate root despite its comment (`"or a cycle"`), leaving cycle rejection solely to `deck-core` ([deps.rs:117-119](file:///C:/ProseStylist/crates/deck-core/src/analysis/deps.rs#L117-L119)).
   - Fix: choose the token in `toks` with the smallest depth in spaCy's token tree (preferring `t.pos_ != "PUNCT"` on ties), and reject word-level cycles before returning so `deps_spacy.py` matches its docstring/comment.

3. **[minor] `measure()` divides by zero (`Some(NaN)`) if ever called with `n == 1`** — [deps.rs:103,136](file:///C:/ProseStylist/crates/deck-core/src/analysis/deps.rs#L103-L136)
   - Line 103 guards `n == 0`, while line 136 computes `root as f64 / (n - 1) as f64`, which yields `Some(f64::NAN)` when `n == 1` and the single word is a verb. Unreachable from `analyze_with` and `parse_units` (both enforce `MIN_WORDS = 3`), so defensive only: guard `n > 1` or reject `n < 2` in `measure`.

4. **[minor] Benchmark script minor rough edges (non-Windows binary name, multi-chapter parser check, fingerprint message, dead check)** — [deps_benchmark.py:45](file:///C:/ProseStylist/scripts/deps_benchmark.py#L45), [deps_benchmark.py:113](file:///C:/ProseStylist/scripts/deps_benchmark.py#L113), [deps_benchmark.py:195-196](file:///C:/ProseStylist/scripts/deps_benchmark.py#L195-L196), [deps_benchmark.py:222](file:///C:/ProseStylist/scripts/deps_benchmark.py#L222)
   - `deck_exe()` only looks for `deck.exe` (unlike [pos_benchmark.py:65](file:///C:/ProseStylist/scripts/pos_benchmark.py#L65), which also checks `target/release/deck`).
   - Line 113 overwrites `parser` per chapter without checking that every chapter reported the same parser string.
   - Lines 195–196 (`if len(f) != 4:`) are unreachable because unpacking `uid, root, sub, coord = map(int, f)` on line 191 already raises `ValueError` when `len(f) != 4`.
   - Line 222 reports `"units.json has been edited since it was prepared"`, though `units_fingerprint` intentionally hashes only unit identity (`id, file, sentence, dialogue, words`), not spaCy's parse arrays (`head`/`dep`/`pos`/`depth`).

5. **[minor] Unpinned `spacy download` command in setup docs and small catalogue wording gaps** — [README.md:142](file:///C:/ProseStylist/README.md#L142), [deps_spacy.py:44](file:///C:/ProseStylist/scripts/deps_spacy.py#L44), [catalogue.rs:130,136](file:///C:/ProseStylist/crates/deck-core/src/catalogue.rs#L130-L136)
   - `python -m spacy download en_core_web_sm` installs the latest `3.8.x` model rather than pinning `3.8.0` (`en_core_web_sm-3.8.0 --direct`), so a future `3.8.1` release would cause the README's own commands to fail the version pin.
   - [catalogue.rs:130](file:///C:/ProseStylist/crates/deck-core/src/catalogue.rs#L130) mentions `--deps-python` without `--deps-script` (which clap requires alongside it), and [catalogue.rs:136](file:///C:/ProseStylist/crates/deck-core/src/catalogue.rs#L136) says `"under 10 units"` rather than `"under 10 parsed units"`.

*(Checked and clean: core crate purity and zero report/mixer changes without a parser; `GapCleaner` line-context Markdown stripping, CRLF/BOM, and UTF-8-to-character offset alignment with non-ASCII text; `measure()` cycle detection and clause counts; OLS `fit()` and per-stream `null` handling; `SpacyParser` `-I` isolation, writer/reader thread deadlock avoidance, `stderr`-before-`BrokenPipe` ordering, and bounded non-blocking `stop()`; `deps_benchmark.py` `trials/` containment with `.resolve()`, symlink checks, atomic `write_fresh`, SHA-256 and POS-sample unit-parity provenance checks; and WPF `Models.cs` labels + disabled experimental slider.)*

Fix first
