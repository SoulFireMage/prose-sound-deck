Nothing serious remains: both serious issues from the earlier reviews (manuscript leakage into the repository and stale hand corrections silently corrupting scores) are fixed, `crates/deck-cli/src/main.rs` (`deck tags --json`) is clean, and `quotas()` is mathematically sound. Only minor-to-moderate edge cases and wording slips remain.

---

### Earlier findings (from [p2bench_astra.md](file:///C:/ProseStylist/debate/reviews/p2bench_astra.md) and [p2bench_neon.md](file:///C:/ProseStylist/debate/reviews/p2bench_neon.md))

1. **Manuscript leak risk (`--out bench` not git-ignored; unresolved-word stderr prints text) — Astra #1, Neon #1:** **fixed**
   - [pos_benchmark.py:3-5](file:///C:/ProseStylist/scripts/pos_benchmark.py#L3-L5) documents `--out trials/pos-bench`, [pos_benchmark.py:75-78](file:///C:/ProseStylist/scripts/pos_benchmark.py#L75-L78) (`check_out_dir`) rejects any output inside `ROOT` outside `trials/` (which [.gitignore:5](file:///C:/ProseStylist/.gitignore#L5) ignores), and [pos_benchmark.py:215](file:///C:/ProseStylist/scripts/pos_benchmark.py#L215) reports unresolved items by sentence ID and word number only.

2. **Re-running `prepare` can silently apply stale `fixes.txt` to unrelated words — Astra #2, Neon #8 (part 2):** **fixed**
   - [pos_benchmark.py:110-113](file:///C:/ProseStylist/scripts/pos_benchmark.py#L110-L113) refuses to overwrite a directory whose `fixes.txt` holds corrections unless `--force` is passed; [pos_benchmark.py:81-82](file:///C:/ProseStylist/scripts/pos_benchmark.py#L81-L82), [156-157](file:///C:/ProseStylist/scripts/pos_benchmark.py#L156-L157), [167](file:///C:/ProseStylist/scripts/pos_benchmark.py#L167), and [178-201](file:///C:/ProseStylist/scripts/pos_benchmark.py#L178-L201) bind `bench.json` and `fixes.txt` with a SHA-256 fingerprint and verify both on `score`. (Minor parser edge cases in `load()` are listed under new findings below.)

3. **spaCy token-merge mis-tags unhyphenated contractions (`cannot`, `gonna`) and hyphenated possessives (`son-in-law's`) — Neon #2:** **fixed**
   - [pos_benchmark.py:66-72](file:///C:/ProseStylist/scripts/pos_benchmark.py#L66-L72) (`spacy_tag`) strips trailing clitics first, then uses `toks[-1].pos_` for hyphenated words and `toks[0].pos_` for other split words.

4. **Sampling undershoots `--n`, drops files to zero, and biases the cutoff file to early sentences — Astra #3, Neon #4:** **fixed**
   - [pos_benchmark.py:85-100](file:///C:/ProseStylist/scripts/pos_benchmark.py#L85-L100) (`quotas`) does exact water-filling in seeded shuffled order; [pos_benchmark.py:136](file:///C:/ProseStylist/scripts/pos_benchmark.py#L136) slices `candidates[:k]` before sorting by `s["index"]`; [pos_benchmark.py:170-171](file:///C:/ProseStylist/scripts/pos_benchmark.py#L170-L171) explicitly reports shortfalls. (Minor efficiency nit: [pos_benchmark.py:127-135](file:///C:/ProseStylist/scripts/pos_benchmark.py#L127-L135) still runs `nlp()` on a file when `k == 0`.)

5. **Intensifier check doesn't match `lex.intensifiers` / README overstates transform coverage — Astra #4, Neon #5:** **fixed (for intensifiers); not fixed (for the `punct.semicolon_to_stop` README wording)**
   - [pos_benchmark.py:147-150](file:///C:/ProseStylist/scripts/pos_benchmark.py#L147-L150) and [290-296](file:///C:/ProseStylist/scripts/pos_benchmark.py#L290-L296) restrict to narration words directly adjacent to the intensifier and explicitly disclaim unmodelled guards; [README.md:53](file:///C:/ProseStylist/README.md#L53) narrows the intensifier claim accordingly. However, [README.md:53](file:///C:/ProseStylist/README.md#L53) still blames sample size for `punct.semicolon_to_stop` even though the script has no code to test it (see new finding #5).

6. **Ornament density numerator/denominator mismatch, `isdigit()` vs `is_ascii_digit()`, and manner-adverb divergence — Astra #5, Neon #6 (parts 2–3):** **fixed**
   - [main.rs:267](file:///C:/ProseStylist/crates/deck-cli/src/main.rs#L267) exports `"number": w.is_number`; [pos_benchmark.py:268-274](file:///C:/ProseStylist/scripts/pos_benchmark.py#L268-L274) computes `content` once and counts `adj`/`adv` strictly inside it; manner adverbs were removed.

7. **Pooled densities cannot establish 150-word passage waveforms hold up — Astra #6, Neon #6 (part 1):** **fixed** (by narrowing the claim)
   - [pos_benchmark.py:260-265](file:///C:/ProseStylist/scripts/pos_benchmark.py#L260-L265) and [README.md:50](file:///C:/ProseStylist/README.md#L50) now describe these explicitly as pooled sample rates showing low overall bias, not passage-by-passage waveform accuracy.

8. **Raw Markdown / BOM alignment mismatch and missing/shared spaCy tokens — Astra #7, Neon #3:** **declined-acceptable** (for full cleaned-text export from `deck`) / **fixed** (for missing/shared alignment reporting and basic `* _ `` ` `` blanking)
   - [pos_benchmark.py:58-63](file:///C:/ProseStylist/scripts/pos_benchmark.py#L58-L63) blanks BOM, `#` headings, and `* _ `` ` ``; [pos_benchmark.py:143-157](file:///C:/ProseStylist/scripts/pos_benchmark.py#L143-L157) and [226-227](file:///C:/ProseStylist/scripts/pos_benchmark.py#L226-L227) separate missing alignments (`None` / `-`) from `"X"` and report both missing and shared spaCy tokens. Exporting cleaned text + offset maps for rarer Markdown (HTML, links, blockquotes, fences) was declined, which is acceptable for prose drafts, though `for_spacy()` has two bugs noted below.

9. **Invalid correction coordinates in `fixes.txt` silently ignored — Astra #8, Neon #8 (part 1):** **fixed**
   - [pos_benchmark.py:180](file:///C:/ProseStylist/scripts/pos_benchmark.py#L180) and [191-199](file:///C:/ProseStylist/scripts/pos_benchmark.py#L191-L199) validate 3-field shape, tag membership, and `(sid, k)` existence with line numbers, keeping last-line-wins.

10. **Omitted `syntax.pos_parallel` (family 9) and discarded sentence index/scene — Astra #9, Neon #6 (part 3):** **declined-acceptable**
    - [main.rs:270](file:///C:/ProseStylist/crates/deck-cli/src/main.rs#L270) and [pos_benchmark.py:152](file:///C:/ProseStylist/scripts/pos_benchmark.py#L152) now preserve `index` and `scene`; [pos_benchmark.py:41-43](file:///C:/ProseStylist/scripts/pos_benchmark.py#L41-L43) and [276-288](file:///C:/ProseStylist/scripts/pos_benchmark.py#L276-L288) evaluate the coarse-class opening sequences that feed `syntax.pos_parallel`; [README.md:52](file:///C:/ProseStylist/README.md#L52) explicitly states parallelism itself was not scored because sampled sentences are not adjacent.

11. **Per-tag recall-only metrics and irreproducible `where/when/how` adverb figure — Astra #11, Neon #7, Neon #9:** **fixed**
    - [pos_benchmark.py:228-253](file:///C:/ProseStylist/scripts/pos_benchmark.py#L228-L253) labels the table as recall with `(n)` gold counts, adds the `ADV-wh` column, and prints precision and F1; [README.md:44-47](file:///C:/ProseStylist/README.md#L44-L47) and [51](file:///C:/ProseStylist/README.md#L51) match.

12. **`ZeroDivisionError` on empty / zero-content samples and `char_at.get()` whole-file slice — Astra #10, Neon #10:** **fixed**
    - [pos_benchmark.py:106-107](file:///C:/ProseStylist/scripts/pos_benchmark.py#L106-L107), [137](file:///C:/ProseStylist/scripts/pos_benchmark.py#L137), [221-222](file:///C:/ProseStylist/scripts/pos_benchmark.py#L221-L222), [238-239](file:///C:/ProseStylist/scripts/pos_benchmark.py#L238-L239), [251-252](file:///C:/ProseStylist/scripts/pos_benchmark.py#L251-L252), and [269-271](file:///C:/ProseStylist/scripts/pos_benchmark.py#L269-L271) guard every denominator and use direct `char_at[...]` indexing.

---

### New / remaining findings

1. **`for_spacy()` misses BOM-prefixed headings and blanks non-heading prose lines starting with `#`**
   - **Location:** [scripts/pos_benchmark.py:58-63](file:///C:/ProseStylist/scripts/pos_benchmark.py#L58-L63) (cf. [crates/deck-core/src/text.rs:184-193](file:///C:/ProseStylist/crates/deck-core/src/text.rs#L184-L193))
   - **Failing cases:**
     - `"\ufeff# Chapter 1\nDark clouds gathered."` — `for_spacy` checks `line.lstrip().startswith("#")` *before* `.replace("\ufeff", " ")`. Because Python's `str.lstrip()` does not strip `"\ufeff"`, the heading is left unblanked (`" # Chapter 1\nDark clouds gathered."`) in spaCy's input.
     - `"#1 on his list was leaving."` — `deck` only treats 1–6 `#` followed by `' '` as an ATX heading (`text.rs:186-187`), so it parses this line as prose; `for_spacy` matches `line.lstrip().startswith("#")` and blanks the entire line to spaces, causing every word on it to get `spacy = None` (scored wrong for spaCy).
   - **Fix:** Replace `"\ufeff"` with `" "` *before* splitting lines, and blank a line only when it matches `text.rs`'s ATX heading rule (1–6 `#` followed by `' '`, e.g., `re.match(r"^\s*#{1,6} ", line)`).

2. **Missing spaCy tokens (`None`) can be scored as correct in `downstream()`**
   - **Location:** [scripts/pos_benchmark.py:226](file:///C:/ProseStylist/scripts/pos_benchmark.py#L226), [scripts/pos_benchmark.py:283](file:///C:/ProseStylist/scripts/pos_benchmark.py#L283), [scripts/pos_benchmark.py:295](file:///C:/ProseStylist/scripts/pos_benchmark.py#L295)
   - **Failing cases:**
     - Sentence opening starting with an interjection (`"Oh, wait..."`) where word 1 has `spacy = None` and gold `INTJ`: line 283 evaluates `COARSE.get(None or "X", "O") == COARSE.get("INTJ", "O")` → `"O" == "O"` → **`True`**, crediting spaCy with a hit despite line 226 stating missing tokens are `"scored as wrong for spaCy"`.
     - Intensifier head whose gold tag is not `ADJ`/`ADV` (e.g., `NOUN`) and `spacy = None`: line 295 evaluates `(None in ("ADJ", "ADV")) == False` → **`True`**, counting a missing token as agreement.
   - **Fix:** Guard both with `is not None`: `x[col] is not None and COARSE.get(x[col], "O") == COARSE.get(x[4], "O")` at line 283, and `words[i][col] is not None and ...` at line 295.

3. **`load()` crashes with unhandled `IndexError`/`ValueError` on malformed `fixes.txt` lines, and UTF-8 BOM breaks `fixes.txt` handling**
   - **Location:** [scripts/pos_benchmark.py:112](file:///C:/ProseStylist/scripts/pos_benchmark.py#L112), [scripts/pos_benchmark.py:183-194](file:///C:/ProseStylist/scripts/pos_benchmark.py#L183-L194)
   - **Failing cases:**
     - A line `"# sample "` (trailing space, deleted hash) in `fixes.txt` matches `line.startswith("# sample ")`, and `line.split()[2]` at line 185 raises an unhandled `IndexError`.
     - A line `"s001 ² NOUN"` passes `parts[1].isdigit()` at line 192 (Unicode superscript digit) and raises an unhandled `ValueError` in `int(parts[1])` at line 194.
     - Saving `fixes.txt` in Windows Notepad prepends a UTF-8 BOM (`\ufeff`): with `encoding="utf-8"`, `load()` fails to match `line.startswith("# sample ")` on line 1, and `prepare()` at line 112 sees `"\ufeff"` before `#` and falsely refuses to overwrite an empty `fixes.txt`.
   - **Fix:** Read `fixes.txt` with `encoding="utf-8-sig"`; check `sp = line.split(); if len(sp) != 3 or sp[2] != bench["fingerprint"]: sys.exit(...)` for `# sample ` lines; use `parts[1].isascii() and parts[1].isdigit()` before `int(...)`.

4. **`tight` marks sentence-final words `True` and diverges from `Pass::gap_is_space` on non-ASCII whitespace**
   - **Location:** [scripts/pos_benchmark.py:147-148](file:///C:/ProseStylist/scripts/pos_benchmark.py#L147-L148) (cf. [crates/deck-core/src/transform.rs:372-374](file:///C:/ProseStylist/crates/deck-core/src/transform.rs#L372-L374))
   - **Failing cases:**
     - Every sentence-final word (`j + 1 == len(s["words"])`) sets `nxt = w["span"][1]`, slicing `""`, so `not "".strip()` writes `"tight": true` into `bench.json` (currently masked in `downstream()` only by the same-sentence check on line 291).
     - `"It was very\u00a0cold."` (non-breaking space between `very` and `cold`): Python's `.strip()` strips `\u00a0`, yielding `tight = True`, whereas `transform.rs:373` only accepts `' ' | '\t' | '\n' | '\r'` with `a < b`, so `r_intensifiers` skips it.
   - **Fix:** Set `tight = False` when `j + 1 >= len(s["words"])`; otherwise slice `gap = text[char_at[w["span"][1]]:char_at[nxt]]` and compute `tight = bool(gap) and all(c in " \t\n\r" for c in gap)`.

5. **Minor README and docstring claims not backed by `scripts/pos_benchmark.py`**
   - **Location:** [README.md:53](file:///C:/ProseStylist/README.md#L53), [scripts/pos_benchmark.py:15-16](file:///C:/ProseStylist/scripts/pos_benchmark.py#L15-L16)
   - **Failing cases:**
     - Running `scripts/pos_benchmark.py` on a chapter with 50 semicolons still produces no `punct.semicolon_to_stop` metric or semicolon count, yet [README.md:53](file:///C:/ProseStylist/README.md#L53) says *"The sample holds too few semicolons to test the other transform"* (and *"both taggers classed that word as the hand tags do"* slightly overstates line 295's binary `ADJ-or-ADV` check).
     - On a chapter containing inline HTML (`re<i>build</i>ing`) or Markdown links (`[text](url)`), `prepare`/`score` report `0 words without a spaCy token, 0 spaCy tokens shared`, contradicting [pos_benchmark.py:15-16](file:///C:/ProseStylist/scripts/pos_benchmark.py#L15-L16) (*"other Markdown is rare in prose and is reported, not cleaned"*).
   - **Fix:** In [README.md:53](file:///C:/ProseStylist/README.md#L53), note that `punct.semicolon_to_stop` is not implemented in the benchmark script and narrow the intensifier phrasing to *"classed that word as ADJ/ADV or not, matching the hand tags"*; in [pos_benchmark.py:15-16](file:///C:/ProseStylist/scripts/pos_benchmark.py#L15-L16), state that alignment anomalies (missing/shared tokens) are reported rather than other Markdown.
