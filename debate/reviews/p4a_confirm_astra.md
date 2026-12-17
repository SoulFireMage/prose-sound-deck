1. Snapshot matches all three updated catalogue entries. No overlapping stress spans.
2. Half-window fix is correct. The `[3, 9]` regression covers early closure and oversized words.
3. Accept the documented downstream adjacency limitation for P4a. Minor wording issue at `README.md:122` — only stress smoothing respects segment breaks. Other windowed signals smooth by scene (`analysis.rs:314`).
4. Experimental target label wraps correctly, with the slider disabled and value showing `—`.
5. Catalogue, README and collateral-drift exclusions otherwise agree.
6. The new AC2 assertions cover the exact prominence cases. No new blocking defects found.

Read-only review. No commands or tests run.

Clear to commit