# Round 3: Neon's Final Review of Spec v2.1

## 1. Round 2 Resolution Check

All three P0 blockers and all architectural points from Round 2 are resolved cleanly in [spec_v2.md](file:///C:/ProseStylist/spec_v2.md): sample ranges and `window_break_at` (§3.6, §5.2–5.3), G2P stem recovery and fallback stress (§4), `sentence.contrast` math and `echo.anaphora`/`epistrophe` deferral (§6), robust z-scores with stream floors (§7), split Hard/Warning checks (§8.6), Markdown-safe reverse-order patching (§8.6), and CLI flags (§9).

Two minor leftover gaps:
- **`sentence.contrast` (§6):** Says `null` for sentence 1 and "trailing 5 sentences, including `i`", leaving sentences 2–4 undefined. Specify the mean over available `1..i` sentences.
- **`lex.intensifiers` (§8.4 vs §11):** §8.4 still cites a "P0: list plus position heuristic", contradicting §11 (no transforms in P0; POS-checked transforms in P2). Drop the P0 heuristic.

---

## 2. Critique of §8.4 (Deterministic Transforms)

**Wrongly classed as `safe` (on by default):**
- **`para.split_speaker` is unsafe as `safe`.** A second quote in a paragraph is routinely the *same* speaker after an action beat (`"Wait," Mara said, grabbing his arm. "Did you hear that?"`) or an inline quoted term (`He muttered about "the guild" before yelling, "Run!"`). Without speaker coreference, splitting on a second quote corrupts standard fiction formatting. Demote to `opinionated` (or review-only) and restrict to cases where a distinct named subject introduces the second quote.
- **`typo.quotes` mixes hygiene with risky style conversion.** Straight→curly breaks inch/foot marks (`5'11"`) and leading contractions (`'cause`, `'90s`) unless guarded; double↔single swaps nested quotes and collides with apostrophes (`"Don't say 'never,'"`). Split straight→curly (`safe`, with contraction/measurement guards) from double↔single (`opinionated`).
- **`typo.dashes_ellipses` (`safe`)** must explicitly skip Markdown syntax (`---` scene breaks, `<!--` comments, code spans/URLs).

**Unsafe even as `opinionated` without tighter guards:**
- **`punct.semicolon_to_stop`:** Breaks semicolon-separated lists containing relative clauses (`Mara, who flew the skiff; Jon, who kept the books; and Eli, who stayed silent.`), since every clause has a finite verb—producing fragments even with P2 POS tags.
- **`punct.parens_to_dashes`:** Breaks sentence-final punctuation (`He left (he hated crowds).` → `He left —he hated crowds—.`), standalone parenthetical sentences (`(She warned him.)`), and labels/citations `(Chapter 3)`.
- **`tag.said_bookism`:** Breaks prepositional grammar (`he barked at her` → `he said at her`) and erases plot-critical acoustics (`whispered`, `shouted`, `stammered`). Limit defaults to pure reporting verbs and skip before non-`to` prepositions.
- **`tag.drop_adverb`:** Deletes load-bearing plot/temporal modifiers (`said quietly` in stealth, `said finally`, `said only`). Restrict to a curated manner-adverb list instead of all `-ly` words.
- **`lex.intensifiers`:** Inverts negated/hedged meaning (`not very good` → `not good`; `not quite dead` → `not dead`) and breaks indefinite articles (`a very old man` → `a old man`; `an extremely tall tree` → `an tall tree`).

**Missing from §8.4:**
- **Universal invariants:** Require every transform to respect **locked spans**, **Markdown markup**, and an explicit **stream scope** (defaulting `opinionated`/lexical transforms to `narration` so character dialogue voice isn't vandalised).
- **Article/case repair** (`a`↔`an`, sentence-initial capitalisation) after `lex.intensifiers` and `lex.phrase_map`.
- **`typo.whitespace` (`safe`):** Collapse double spaces, trim trailing whitespace, and normalise blank lines around scene breaks.

---

## 3. Critique of §8.5 (One-Shot Mode)

**Will it give good results cheaply?** Cost-wise, yes: `--scope flagged` in a batched call scales output tokens with flagged prose. Quality-wise, **not reliably as written**, because it discards its best free check.

**Biggest quality risks & fixes:**
1. **Free re-analysis with no score gate:** Step 4 already re-analyses deterministically (<1s, $0) yet only reverts hard-check failures—never verifying whether the LLM moved the target slider, overshot, caused collateral drift (§8.2), or summarised away half a paragraph. LLMs routinely miss quantitative targets ("cut adjectives by a third", phonetic hardness) in one shot. **Fix:** Add a deterministic score gate in step 4 that reverts rewrites that worsen objective loss, fail to move the target in the requested direction, trip the >1.5σ collateral-drift veto, or breach a length-ratio sanity bound.
2. **Broken continuity seams & fragile JSON batching:** When the LLM rewrites a contiguous run (¶4–¶6) as a unit and step 4 reverts only ¶5, ¶4→¶5→¶6 tear on pronouns and beats. Packing dialogue quotes and Markdown into one raw JSON map also invites escaping errors and attention decay. **Fix:** Revert/repair at the **contiguous-island** level, cap batch size (~1,500 words/call), and use XML-style `<p id="4">...</p>` delimiters instead of JSON-escaped strings.

**Biggest cost risk & fix:**
- When a chapter sits globally outside a preset (>60% of paragraphs flagged), `--scope flagged` duplicates neighbour context and costs *more* than `--scope full` with worse flow. **Fix:** Auto-switch scenes above ~60% flagged words to `full` chunking, and expose `--max-runs` to cap spend to the worst deviations.

---

Sign-off: no — demote `para.split_speaker` and double↔single quote conversion out of `safe`, add locked-span/Markdown/narration-stream invariants (plus `a`/`an` repair) to §8.4, and add a deterministic score-gate with contiguous-island reverts to §8.5 before building P1 (P0 is ready to build as written).
