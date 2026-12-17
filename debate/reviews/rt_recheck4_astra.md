1. **Should-fix — Cross-tab race remains (Astra #3, partial).** `scripts/reader_test.py:802–828,846–855,865–875`. The claim prevents subsequent actions in an old tab, but a new tab can claim ownership after the old tab passes `sync()` and before it calls `save()`. The old tab can still overwrite newer progress. Storage failures also make `owner()` return true. Serialize ownership transfer and answer mutations. The README’s one-tab guarantee remains stronger than the implementation.

2. **Should-fix — Shared allocation can still discard a viable signal (Astra #2, partial).** `scripts/reader_test.py:391–437,534–556`. The blossom implementation fixes the 42-passage counterexample and gives a true maximum matching for an isolated signal. Shared allocation remains greedy. For example, with `--max-uses 1`, let signal A have 20 possible disjoint high/low pairs and B have those same 20 plus 20 weaker, private pairs. Both prefer the shared material. Alternating allocation can leave A with 10 and B with 30, dropping A despite a feasible allocation of 20 each. Retrying only the short signal cannot release material claimed by B.

3. **Minor — Feasible repeats can still be lost on unusually small runs (Astra #4, partial).** `scripts/reader_test.py:465–486,568–572`. The reported six-original case is fixed. However, the reservation proof assumes originals retain their positions during insertion. With seven originals and seven repeats, inserting the first two repeats at indices 6 and 7 moves the final original to index 8. Its earliest repeat position becomes 14, beyond the 13 available insertion positions before that repeat. All seven would fit if appended in original order. Default-sized runs are unaffected.

4. **Minor — Display cleaning still has escape discrepancies (Astra #5 and Neon minor #2, partial).** `scripts/reader_test.py:121–128,146`; `crates/deck-core/src/text.rs:309–313,907–910,1002–1003`. Escaped commas and emphasis markers within sentence spans are fixed. However, Deck records the escaped character’s offset, so a sentence beginning with an escaped `>` can reach `plain()` without its backslash and lose the literal marker. HTML and link removal also precede escape protection. Word and sentence-count checks cannot detect every punctuation loss.

5. **Minor — Balance documentation remains slightly overstated (Astra #6, partial).** `scripts/reader_test.py:451–457,529–533,638–644`; `README.md:177`. The console thresholds are documented correctly. The claim that the key holds every other jointly measured signal still overlooks signals with fewer than four measured passages or zero variance.

6. **Minor — Sampling bias acknowledged (Astra #7).** `scripts/reader_test.py:132–135,166–172`. The closing-sentence tendency is now documented. Applying the same cutter to both sides does not guarantee that closing-sentence length is balanced after selection by signal. Acceptable as a documented pilot limitation.

7. **Resolved — Concurrent publication (Astra #1).** `scripts/reader_test.py:594–617`. The second existence check occurs under the exclusive lock, before publication. Key-first replacement and fingerprint rejection remain intact.

8. **Resolved — Statistical safeguards (Astra #8 and Neon #2/#4).** `scripts/reader_test.py:672–748,891`; `README.md:179`. Completion gating, Holm eligibility, two-sided probabilities, verdict precedence, repeat denominators, warnings and the revised can't-tell explanation remain correct.

9. **Resolved — Remaining coverage, deduplication, validation and presentation findings (Astra #9 and Neon).** `scripts/reader_test.py:177–204,222–276,495–507,563–569,678,769–772`. Echo coverage, apostrophe normalization, argument checks, side parity, BOM handling, disabled-button styling and removal of the unused helper remain correct.

Static review only. I ran no commands and did not independently reproduce the reported tests.

Fix first