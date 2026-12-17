All three prior findings are resolved. No blockers or should-fix issues remain.

1. **Minor — `scripts/deps_spacy.py:61–72`** — The quadratic scan is gone. Strictly, sorting boundaries and performing binary searches per token makes alignment O(n log n), not linear overall. No code change needed.
2. **Minor — `scripts/test_deps_spacy.py:34–43`** — The regression checks tree validity but does not explicitly assert that `1040` becomes the root. Adding that assertion would strengthen coverage.

Confirmed self-headed splits at `scripts/deps_spacy.py:81` and both benchmark wording corrections at `scripts/deps_benchmark.py:224,263`.

Static review only. No commands run or excluded directories opened. Test and benchmark results accepted as reported.

**Clear to commit**