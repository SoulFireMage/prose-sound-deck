1. **Should-fix — `scripts/deps_spacy.py:73–74`** — The placeholder heads are unsafe. spaCy 3.8.21’s `arc_eager.pyx:750–757` writes predicted dependency arcs but identifies roots by an existing zero head offset. If a non-first split piece becomes the root, it can retain its attachment to the first piece, leaving a missing root annotation and potentially a cycle internally. Use `heads=[(doc[i], j) for j in range(len(orths))]` so every piece initially heads itself. Add a regression test covering a later piece becoming root.

2. **Minor — `scripts/deps_spacy.py:66`** — Scanning every word for every token makes alignment quadratic even when nothing needs splitting. Use binary search on the ordered word boundaries to identify overlaps.

3. **Minor — `scripts/deps_benchmark.py:224,263`** — The fingerprint diagnostic still omits the dialogue flag, and the printed root-accuracy label retains the old wording. Match the fingerprint fields and corrected README label.

**Confirmed by static inspection** — All five Neon changes are otherwise present, including the 89.1% README figure, representative selection, cycle rejection, single-word guard and test, parser consistency checks, and model pinning. The split cut points are strictly internal and deduplicated, produce no empty pieces, preserve trailing punctuation, and satisfy spaCy’s concatenation and queued-split rules. Astra’s CRLF fix is present too.

No commands run or excluded directories opened. Benchmark results and test passes were not independently rerun.

**Fix first**