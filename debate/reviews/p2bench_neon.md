Here are the findings from the read-only review, ordered most serious first. (`crates/deck-cli/src/main.rs` itself — [main.rs:253-276](file:///C:/ProseStylist/crates/deck-cli/src/main.rs#L253-L276) — is sound: `deck tags --json` emits valid single-line JSON with UTF-8 byte spans consistent with `raw.decode("utf-8")` across UTF-8, CRLF, and BOM inputs.)

---

1. **Manuscript leak risk: documented `--out bench` directory is not git-ignored**
   - **Location:** [pos_benchmark.py:3-5](file:///C:/ProseStylist/scripts/pos_benchmark.py#L3-L5), [.gitignore:1-10](file:///C:/ProseStylist/.gitignore#L1-L10)
   - **Problem:** The script's copy-paste usage example tells the user to run `--out bench`, which writes 200 full sampled sentences (plus source filenames) into `bench/bench.json` and `bench/sheet.txt` inside the repo root. `.gitignore` ignores `/trials/`, `/assets/`, and `/.venv/`, but does **not** ignore `/bench/`.
   - **Failing case:** Running the exact example command `.venv/Scripts/python -I scripts/pos_benchmark.py prepare ch1.md ... --out bench` followed by `git add .` stages private chapter text (`bench/bench.json` and `bench/sheet.txt`) for commit.
   - **Fix:** Add `/bench/` to `.gitignore`, change the docstring example to `--out trials/bench`, and optionally warn or refuse in `prepare` if `--out` resolves inside `ROOT` outside an ignored path.

2. **spaCy token-merge rule mis-tags unhyphenated multiword contractions (`cannot`, `gonna`, …) and hyphenated possessives (`son-in-law's`)**
   - **Location:** [pos_benchmark.py:38-40](file:///C:/ProseStylist/scripts/pos_benchmark.py#L38-L40), [pos_benchmark.py:74-80](file:///C:/ProseStylist/scripts/pos_benchmark.py#L74-L80) (cf. [pos.rs:588-595](file:///C:/ProseStylist/crates/deck-core/src/pos.rs#L588-L595))
   - **Problem:** Two alignment bugs penalise spaCy on valid English words:
     1. `all(is_clitic(t.text) for t in toks[1:])` fails whenever a hyphenated compound ends with a clitic (`'s`), because the intermediate stem tokens aren't clitics; execution falls through to `toks[-1].pos_`, assigning spaCy **`PART`** (from `'s`) instead of the compound's head tag.
     2. Non-apostrophe contractions that spaCy splits (`cannot` → `can` + `not`, `gonna` → `gon` + `na`, `wanna` → `wan` + `na`, `gotta` → `got` + `ta`, `lemme` → `lem` + `me`) are not caught by `is_clitic`, so `toks[-1].pos_` assigns spaCy **`PART`** (or **`PRON`**) instead of the stem's tag (`AUX`/`VERB`), contradicting UD EWT's multiword-token convention (`pos.rs:588-595`, which keeps the first token's tag).
   - **Failing cases:**
     - `"cannot"` → engine tags 1 word `AUX`; spaCy tokenises `["can"(AUX), "not"(PART)]` → script assigns spaCy **`PART`**.
     - `"father-in-law's"` → engine tags 1 word `NOUN`; spaCy tokenises `["father"(NOUN), "-", "in"(ADP), "-", "law"(NOUN), "'s"(PART)]` → `is_clitic("in")` is false → script assigns spaCy **`PART`**.
   - **Fix:** First pop trailing clitics (`while len(toks) > 1 and is_clitic(toks[-1].text): toks.pop()`). Then if `"-" in w["text"]` (hyphenated compound), take `toks[-1].pos_`; otherwise (spaCy split a single unhyphenated word like `cannot`/`gonna`), take `toks[0].pos_`.

3. **Preprocessing mismatch: spaCy runs on raw Markdown and unstripped UTF-8 BOM while `deck` strips both**
   - **Location:** [pos_benchmark.py:55-63](file:///C:/ProseStylist/scripts/pos_benchmark.py#L55-L63), [pos_benchmark.py:73-81](file:///C:/ProseStylist/scripts/pos_benchmark.py#L73-L81) (cf. [text.rs:193](file:///C:/ProseStylist/crates/deck-core/src/text.rs#L193), [text.rs:291-357](file:///C:/ProseStylist/crates/deck-core/src/text.rs#L291-L357))
   - **Problem:** The engine strips a leading UTF-8 BOM, block Markdown (headings, code fences, HTML comments, `> ` blockquote prefixes, scene breaks), and inline Markdown (`*`, `_`, `` ` ``, `[text](url)`, `\x` escapes), whereas `pos_benchmark.py` passes the untouched `raw.decode("utf-8")` string to `nlp(text)`. (CRLF and multi-byte UTF-8 byte→char offsets themselves are mapped correctly.)
   - **Failing cases:**
     - **UTF-8 BOM:** On `"\ufeffThe wind blew."`, `deck` skips the 3-byte BOM (`"The"` has span `[3, 6)` → char `[1, 4)`), while spaCy does not split `\ufeff` (Unicode `Cf`) and tokenises `"\ufeffThe"` as one OOV token `[0, 4)`. `alignment_mode="expand"` returns that mangled token's tag instead of `DET`.
     - **Underscore italics:** On `"_quietly_"`, `deck` strips `_` (`w.span` covers `quietly`), while spaCy's default English tokeniser leaves `_` attached as one OOV token `"_quietly_"`, and `expand` pulls that corrupted token's tag.
     - **Mid-word markup / headings:** `"un*real*"` leaves `*` inside `w["span"]` (splitting spaCy's token); a heading without terminal punctuation (`"# Chapter 1\nDark clouds..."`) is skipped by `deck` but concatenated into the first sentence's context by spaCy.
   - **Fix:** At minimum, replace a leading `\ufeff` with `' '` before `nlp(...)` (preserving `char_at` indices). Better: mask stripped Markdown regions with equal-length spaces (or align against cleaned text) before running `nlp(...)` so spaCy sees clean prose without breaking `char_at`.

4. **Sampling fails to honour `--n`, can drop files to zero sentences, and biases the cutoff file toward the start of the chapter**
   - **Location:** [pos_benchmark.py:48-69](file:///C:/ProseStylist/scripts/pos_benchmark.py#L48-L69)
   - **Problem:** Computing `per_file = -(-args.n // len(args.files))` (ceiling division) and breaking on `if sid >= args.n:` inside the per-file loop has three separate flaws:
     1. **Under-sampling:** Any file with fewer than `per_file` eligible sentences (5–40 words) forfeits the unused quota instead of redistributing it, so total output is `< args.n` even when other files have enough sentences.
     2. **Zero-contribution files & file-order bias:** Ceiling rounding lets earlier files consume all `args.n` slots before later files are reached (after still running `deck` and `spaCy` on those later files).
     3. **Start-of-chapter positional bias:** `candidates[:per_file]` is sorted by `s["span"][0]` **before** checking `if sid >= args.n: break`, so the truncated file systematically keeps its earliest sentences and discards later ones.
   - **Failing cases:**
     - `--n 200` on 4 files (`per_file = 50`) where file 1 has 15 eligible sentences and files 2–4 have 100 each → outputs **165** sentences instead of 200.
     - `--n 10` on 6 files (`per_file = 2`) → files 1–5 contribute 2 each; file 6 contributes **0**.
     - `--n 50` on 9 files (`per_file = 6`) → files 1–8 take 48; file 9 picks 6 random sentences, sorts by byte offset, and keeps only the **earliest 2** in the chapter (even for `--n 200` across 3 files, file 3 always drops its latest of 67).
   - **Fix:** Gather eligible candidates per file first, compute exact per-file quotas summing to `min(args.n, total_candidates)` via water-filling (starting with `divmod` + shuffled remainder assignment, redistributing shortfalls from short files), truncate `candidates[:quota]` **before** sorting by `span[0]`, and skip running spaCy on files with `quota == 0`.

5. **Downstream intensifier metric does not match `lex.intensifiers`, and the README overstates transform coverage**
   - **Location:** [pos_benchmark.py:81](file:///C:/ProseStylist/scripts/pos_benchmark.py#L81), [pos_benchmark.py:172-177](file:///C:/ProseStylist/scripts/pos_benchmark.py#L172-L177), [README.md:52](file:///C:/ProseStylist/README.md#L52) (cf. [transform.rs:1458-1519](file:///C:/ProseStylist/crates/deck-core/src/transform.rs#L1458-L1519))
   - **Problem:** `downstream()` tests every word immediately following `very`/`really`/`rather`/`somewhat` in the same sentence for `tag in ("ADJ", "ADV")`. Unlike `r_intensifiers` (`transform.rs:1458-1519`), it:
     - ignores `next_tight` (no punctuation between intensifier and next word);
     - ignores `editable` (narration-only by default — `deck tags --json` emits `"dialogue"`, which `prepare` discards at line 81);
     - ignores the POS check on `"very"` itself (`tags[i] == ADJ` for emphatic *very*, `transform.rs:1503`);
     - ignores all skip guards (`NEGATORS`, `FIXED_HEADS`, `NON_GRADABLE`, `would rather`, `rather … than`, repeated intensifiers).
     Meanwhile [README.md:52](file:///C:/ProseStylist/README.md#L52) reports *"all 5 intensifier decisions in the sample matched the hand tags for both taggers. The sample holds too few semicolons to test the other transform."* Even if all 5 were real candidates, n = 5 gives almost no statistical confidence, and `pos_benchmark.py` has no code to test `punct.semicolon_to_stop` at all (even on a chapter with many semicolons).
   - **Failing cases:**
     - `"Really?" she asked.` — `"she"` (`PRON`) follows `"Really"` in the same sentence, so `downstream()` counts it as a matched intensifier decision even though it is dialogue and separated by `?" ` (so `r_intensifiers` never calls POS on it).
     - `"Mara's very own coat"` — `prev` (`"mara's"`) is not in `EMPHATIC_DETS`, so `r_intensifiers` relies solely on `tags[i] == ADJ` on `"very"`; mis-tagging `"very"` as `ADV` causes a false deletion, yet `downstream()` scores it as a match because `"own"` is `ADJ`.
   - **Fix:** Store `"dialogue"` and adjacency/span info in `bench.json`, filter to narration + tight-adjacent non-skipped `r_intensifiers` sites, and check both `tags[head] in (ADJ, ADV)` and (for `"very"`) `tags[i] == ADJ`. Qualify the README wording (tiny n; `punct.semicolon_to_stop` is not implemented in the script).

6. **README claim "The density signals hold up anyway" is unsupported by a pooled 3,269-word average, and `downstream()` diverges from `analysis.rs` on numbers and manner adverbs**
   - **Location:** [pos_benchmark.py:166-171](file:///C:/ProseStylist/scripts/pos_benchmark.py#L166-L171), [README.md:50](file:///C:/ProseStylist/README.md#L50) (cf. [analysis.rs:792-815](file:///C:/ProseStylist/crates/deck-core/src/analysis.rs#L792-L815), [spec_v2.md:287](file:///C:/ProseStylist/spec_v2.md#L287))
   - **Problem:**
     1. `orn.adj_density` and `orn.adv_density` are **150-word passage waveforms** (`analysis.rs:793`, [README.md:3, 95](file:///C:/ProseStylist/README.md#L3)), computed per stream (`all`, `narration`, `dialogue`), not chapter averages. `downstream()` computes one pooled ratio across all 3,269 sampled words. Opposite-sign errors (~25% FN and ~23% FP on ADJ) cancelling in a 3,269-word grand mean do not show that 150-word passage windows (~10 adjectives each) hold up.
     2. In [pos_benchmark.py:167-170](file:///C:/ProseStylist/scripts/pos_benchmark.py#L167-L170), `content` excludes digit-initial tokens (`not w[:1].isdigit()`), but `adj`, `adv`, and `ly` do **not** exclude them; in [analysis.rs:796-806](file:///C:/ProseStylist/crates/deck-core/src/analysis.rs#L796-L806), numerators are filtered from `content` so they are always a subset of it.
     3. `ly` counts all `-ly` adverbs, omitting the engine's `w.len() > 4` and 86-word `NOT_MANNER` exclusion (`analysis.rs:809`), and `syntax.pos_parallel` (family 9, required by `spec_v2.md:287`) is not measured at all because sampled sentences are non-adjacent.
   - **Failing cases:**
     - A 150-word passage with 10 gold adjectives (including 4 comparatives/predicative adjectives mis-tagged as NOUN/ADV) and no nominalised *cold/dark* reads ~40% low even if another passage reads ~40% high and the 3,269-word average matches.
     - A word like `"1st"` or `"3-foot"` tagged `ADJ` is omitted from `content` (line 167) but counted in `adj` (line 168), inflating density and breaking the numerator ⊆ denominator invariant.
   - **Fix:** Filter `adj`/`adv`/`ly` over the same `content` subset (and apply `len(w) > 4` and `NOT_MANNER` for manner adverbs). Either narrow [README.md:50](file:///C:/ProseStylist/README.md#L50) to *"Whole-sample density averages hold up"* (noting passage-level variance and unmeasured `syntax.pos_parallel`), or evaluate passage-window error directly on contiguous passages.

7. **Per-tag metrics are recall-only (omitting precision and F1), while presented as accuracy**
   - **Location:** [pos_benchmark.py:15](file:///C:/ProseStylist/scripts/pos_benchmark.py#L15), [pos_benchmark.py:136-142](file:///C:/ProseStylist/scripts/pos_benchmark.py#L136-L142), [README.md:44-47](file:///C:/ProseStylist/README.md#L44-L47)
   - **Problem:** `per_tag[name][t] / gold_count[t]` measures **recall** only, with no precision or F1 reported. Because recall ignores false positives, whichever tagger over-predicts a class looks artificially better in that column.
   - **Failing case:** From the README's own numbers, spaCy over-predicts `ADJ` (`14.0` vs `13.0` gold per 100 content words), yielding `92.2%` recall even though its `ADJ` precision is only `~85.6%` (`0.922 × 13.0 / 14.0`); conversely, spaCy under-predicts `ADV` (`11.5` vs `14.6` gold), making its `73.2%` recall look much worse than its `~93%` precision. A degenerate tagger predicting `ADJ` on every word would score `100.0%` in the `ADJ` column.
   - **Fix:** Track `pred_count[name][t]` in `score()` and print precision, recall, and F1 per tag; label the README table explicitly as recall or report F1 (or P/R).

8. **Silent ignoring of invalid `(sid, k)` keys in `fixes.txt` (and stale `fixes.txt` when re-running `prepare`)** *(minor-to-moderate)*
   - **Location:** [pos_benchmark.py:93-95](file:///C:/ProseStylist/scripts/pos_benchmark.py#L93-L95), [pos_benchmark.py:104-112](file:///C:/ProseStylist/scripts/pos_benchmark.py#L104-L112)
   - **Problem:** `score()` never verifies that each `(sid, int(k))` in `fixes.txt` matches an actual word in `bench.json`. Any typo in a hand-override for an agreed word is silently dropped. In addition, re-running `prepare` into an existing `--out` overwrites `bench.json` and `sheet.txt` while keeping the old `fixes.txt`, silently applying old `(sid, k)` overrides to unrelated words in the new sample.
   - **Failing case:** Writing `s12 4 NOUN` (missing leading zero; bench uses `s012`) or `s012 99 NOUN` to override an agreed word in `fixes.txt` exits 0 with the fix silently ignored.
   - **Fix:** Validate every `(sid, k)` against the set of valid `(r["id"], k)` keys from `rows` (and give a clear error on malformed lines with != 3 tokens or non-integer `k`). In `prepare`, refuse to overwrite `bench.json` if `fixes.txt` already contains non-comment lines (unless `--force`).

9. **Minor: README's `where/when/how` adjusted adverb score (`83%` vs `82%`) is not reproducible from `pos_benchmark.py`**
   - **Location:** [README.md:51](file:///C:/ProseStylist/README.md#L51), [README.md:55](file:///C:/ProseStylist/README.md#L55), [pos_benchmark.py:134-143](file:///C:/ProseStylist/scripts/pos_benchmark.py#L134-L143)
   - **Problem:** [README.md:51](file:///C:/ProseStylist/README.md#L51) states *"Leaving those [where/when/how] out, the two are level (83% against 82%)"*, while line 55 states `scripts/pos_benchmark.py` reruns the benchmark, yet the script never computes or prints that breakdown.
   - **Failing case:** Running `pos_benchmark.py score --out bench` never outputs the `where/when/how`-excluded adverb numbers.
   - **Fix:** Add that breakdown to `score()` or note in the README that it was computed separately.

10. **Minor: `ZeroDivisionError` on empty samples and silent whole-file slice fallback in `char_at.get()`**
    - **Location:** [pos_benchmark.py:70](file:///C:/ProseStylist/scripts/pos_benchmark.py#L70), [pos_benchmark.py:82](file:///C:/ProseStylist/scripts/pos_benchmark.py#L82), [pos_benchmark.py:139](file:///C:/ProseStylist/scripts/pos_benchmark.py#L139), [pos_benchmark.py:171](file:///C:/ProseStylist/scripts/pos_benchmark.py#L171)
    - **Problem:** `score()` divides by `n` (line 139) and `downstream()` divides by `content` (line 171) without zero checks; on line 70, `char_at.get(...)` returns `None` on a missing offset, turning `text[a:z]` on line 82 into a full-file slice instead of failing fast like line 73 (`char_at[...]`).
    - **Failing case:** Running `prepare` on a file with no 5–40 word sentences (or `--n 0`) followed by `score` crashes with `ZeroDivisionError` at line 139.
    - **Fix:** Exit cleanly if `n == 0` (and guard `content == 0` in `downstream()`), and change line 70 to direct `char_at[...]` indexing.
