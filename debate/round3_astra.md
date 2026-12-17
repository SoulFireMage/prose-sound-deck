# Round 3 — Astra’s final review of v2.1

## 1. Round 2 resolution

Almost all my substantive objections have been resolved. The measurement architecture is ready for P0.

I particularly welcome the corrected depth residual, disjoint-window statistics, stream adjacency rules, structured pronunciation coverage, separate envelope loss, optional concreteness assets, three-level preservation checks and patch integrity requirements.

Four points remain incomplete:

- **§3.5 — Filtered windows.** Adjacency is defined, but whether an eight-word narration window can straddle an excluded conversation remains unclear. Default to breaking it.
- **§6 — Pronunciation and recurrence.** Specify the legal onset inventory for maximal-onset syllabification and the stemmer used for echo. Anaphora and epistrophe are explicitly deferred, which is acceptable.
- **§10 — Benchmarking.** The POS benchmark omits downstream signal differences against spaCy. The proposed 200-sentence dependency-parser benchmark has disappeared.
- **§8.6 — Patch coordinates.** Deterministic transforms can change byte positions before candidate generation. Specify whether review patches address the original or transformed manuscript, and how deterministic edits participate in approval.

Moving one-shot ahead of review is a sensible change.

## 2. Deterministic transforms (§8.4)

I support the author’s principle. Deterministic execution and editorial safety are separate properties.

| Transform | Verdict | Concrete failure |
|---|---|---|
| `typo.quotes` | Split into two operations | Typographic normalisation can be safe with exclusions. Double-to-single conversion is opinionated. `6'2"` contains neither dialogue nor an apostrophe. |
| `typo.dashes_ellipses` | Conditionally safe | `---` may be a Markdown thematic break. Four dots can represent a full stop plus an ellipsis. Spacing is house style. |
| `para.split_speaker` | **Reclassify as opinionated** | `"No," she said. "Absolutely not."` contains two quotations and one speaker. Speaker identity requires inference. |
| `para.split_long` | Keep opinionated | A deliberately breathless paragraph may be doing exactly what the author intended. |
| `punct.semicolon_to_stop` | Keep opinionated | *She thanked Jo, who drove; Max, who paid; and Pat, who cooked.* Finite verbs occur inside subordinate clauses. POS alone cannot establish independent clauses. |
| `punct.parens_to_dashes` | Keep opinionated | Nested parentheses and existing dashes can produce ambiguous punctuation. |
| `tag.said_bookism` | Restrict to explicit mappings | *Whispered* and *shouted* convey plot-relevant information about audibility. |
| `tag.drop_adverb` | Narrow substantially | *She said loudly enough to wake him* becomes *She said enough to wake him*. |
| `lex.intensifiers` | Require explicit opt-in | *Not quite dead* becomes *not dead*. Degree can carry factual meaning. |
| `lex.phrase_map` | Define `user` as a third class | Replacing *fall* with *autumn* corrupts *watch him fall*. Whole-word matching is insufficient. |

**Missing safeguards and operations**

- Apply locked-span, protected-literal and Markdown exclusions **before every transform**. Skip ambiguous matches and report them.
- Require idempotence tests. Prevent cascading phrase-map replacements within a pass.
- Add deterministic whitespace cleanup with Markdown hard-break protection, configurable repeated-punctuation normalisation, and explicit contraction expansion/contraction tables with ambiguity exclusions.
- Record measured signal deltas. Declared directions are expectations, not guarantees.

## 3. One-shot mode (§8.5)

Flagged batching, read-only neighbours, optional repair and a disabled judge are sensible cost choices.

**The biggest quality risk is accepting a rewrite that passes structural checks while making the prose worse.** The engine already has the measurements needed to reject many such failures cheaply.

Add a deterministic acceptance stage:

1. Freeze relative targets against the original chapter before transforming anything.
2. Preserve the original and post-transform versions as separate baselines.
3. Rescore the assembled rewrite against §8.2, including collateral drift.
4. Revert harmful edits and rescore the combined result. Retain the best valid version, including unchanged text.
5. Report unresolved targets, semantic warnings and estimated versus actual cost.

This requires no additional model calls. Semantic preservation remains unproven without a judge. For unattended operation, I would default to reverting changes that alter negation or attribution counts, with configurable relaxation.

**The biggest cost risk is an unbounded flagged batch.** A demanding preset could flag practically every paragraph. Deduplicate overlapping context, enforce input and output token budgets, split oversized batches at scene or paragraph boundaries, and make zero calls when transforms have already satisfied the targets. Define how malformed, missing or duplicated paragraph IDs are handled.

Finally, §8.1 restricts P1 to one relative signal. The author’s multi-slider preset workflow therefore remains incomplete until a later phase. State that explicitly and reject unsupported presets rather than silently ignoring sliders.

P0 can proceed immediately. My remaining blocker concerns unattended mixing.

Sign-off: no — enforce protected-content checks across deterministic transforms and require objective-based acceptance with rollback in one-shot mode.