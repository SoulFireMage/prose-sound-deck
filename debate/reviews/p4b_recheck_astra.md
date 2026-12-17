1. **Blocker — `scripts/deps_benchmark.py:41,51–58,110–112`** — Fix 1 introduces another unguarded output path. `units.json.tmp` is absent from `OUTPUTS`. A pre-existing symlink there redirects `write_text` to its target before `replace` runs, potentially overwriting a tracked file with chapter text. Create the temporary file exclusively in the output directory.

2. **Should-fix — `crates/deck-cli/src/deps.rs:64–68,98–105,118–126`** — Fix 9 bounds the readers but leaves `writer.join()` unbounded. A descendant retaining stdin without reading it can block a sufficiently large request indefinitely after the direct child exits. Give the writer the same channel deadline. Also report unsuccessful cleanup instead of silently ignoring `kill` errors and claiming the process stopped.

3. **Should-fix — `scripts/deps_benchmark.py:83–106,137–138`** — Fix 2 verifies individual surviving units, but cannot detect missing, duplicated or truncated units. A sampled sentence that disappears entirely is reported as having no eligible unit. The POS rows already record each word’s dialogue flag. Derive the expected ordered runs of at least three words and compare them exactly against the returned units, including their dialogue flags.

4. **Should-fix — `scripts/deps_benchmark.py:66–68,159–165,201–215`** — The new fingerprint excludes unit IDs, although scoring joins gold by ID. Swapping two equal-length units’ IDs leaves both fingerprint checks intact and silently applies their annotations to the wrong parses. Require IDs to equal their one-based positions before accepting gold.

5. **Should-fix — `scripts/deps_spacy.py:83–103`** — Fix 5 correctly prefers actual roots and rejects uncovered words, but ambiguous projections remain. A shared non-root token can supply the same dependency label and external head to multiple words, potentially multiplying clause counts. Dependents of a shared token still attach arbitrarily to its first owner. Reject ambiguous projections or define and test a projection that preserves each dependency once.

6. **Should-fix — `scripts/deps_benchmark.py:217–240,250–253`** — Fix 3 correctly penalises unusable parses in categorical accuracy, UAS and exact depth. The continuous errors exclude them, however, and depth MAE and signed error are presented as covering the entire fully checked subset. Report their actual denominator and qualify the claim that failures count as wrong on every measure.

7. **Minor — `crates/deck-core/src/text.rs:300–303,319–326,361–381`** — Fix 6 cleans each gap without its surrounding context. An underscore between alphanumeric characters survives paragraph cleaning but disappears when cleaned alone, potentially joining two deck words in the parser input. A mid-line `>` can likewise become a blockquote marker. Reuse the original cleaned character sequence or preserve boundary context.

8. **Minor — `scripts/deps_spacy.py:70–84`** — Fix 13 makes Rust offsets linear and improves token ownership lookup, but the reverse lookup still scans the entire spaCy document for every word. Build the word-to-token lists alongside `owners` to eliminate this quadratic pass.

9. **Minor — `README.md:113,148`** — Fix 11 correctly discloses scene-level smoothing, but the unconditional statement that samples never span excluded material conflicts with `stream_bridge = true`. Fix 12 updates the catalogue correctly. The README still omits the identical-length residual exception.

Fixes **4, 7, 8 and 10** look complete on static inspection. The corrected CLI version diagnostic in **13** is also right. I found no additional mixer or parser-free analysis regression.

I read the original review, full updated diff and relevant source files without running commands or opening either excluded directory. The rescored benchmark figures remain independently unverified.

**Fix first**