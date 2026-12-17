1. **Blocker — `crates/deck-core/src/preset.rs:331`**  
   All three stress targets are rejected by preset validation. They inherit `tier: 1` and declare `status: "experimental"`, which triggers the “not available yet” error. The mixer advice is unreachable, and the desktop sliders produce invalid presets. Allow implemented experimental signals explicitly, without promoting them to core.

2. **Should-fix — `crates/deck-core/src/analysis/stress.rs:99–106`, `crates/deck-core/src/profile.rs:103–110`**  
   A window boundary inside a multisyllabic word gives neighbouring windows overlapping byte spans. The regenerated snapshot demonstrates this at `debate/reviews/p4a_diff.txt:336–365`, with `[157,292)` and `[283,406)`. `disjoint()` consequently discards a genuinely disjoint syllable window, distorting profile spike rates, lag-1 autocorrelation and mixer envelope scoring. Preserve whole-word display spans but recognise these series as already disjoint.

3. **Should-fix — `crates/deck-core/src/analysis/stress.rs:114`, `crates/deck-core/src/analysis.rs:312–315`**  
   Smoothing loses every boundary except scenes. It averages across excluded dialogue, missing pronunciations and configured paragraph breaks. The snapshot demonstrates this at `debate/reviews/p4a_diff.txt:449–504`, where separate narration runs with AC2 values −0.092424 and +0.045045 both become −0.023690. Retain segment identities for smoothing and downstream adjacency calculations.

4. **Should-fix — `crates/deck-core/src/mix.rs:924–933,1815–1827`**  
   Existing presets silently acquire the experimental stress signals as collateral-drift monitors. They can now veto otherwise acceptable rewrites even when no rhythm target was requested. This changes existing mixer behaviour despite the unchanged default configuration hash. Make experimental stress monitoring opt-in.

5. **Should-fix — `crates/deck-core/src/analysis/stress.rs:22–42`, `crates/deck-core/src/config.rs:54–55`**  
   `prominence()` ignores `w.name`. Detected names contribute their full pronunciation and stress even with `exclude_names = true`. This conflicts with the documented masking behaviour at `README.md:131`. Either honour masking with an explicit boundary policy or document stress as an exception.

6. **Minor — `crates/deck-core/src/analysis/tests.rs:356–366`**  
   The missing-pronunciation test passes even if the number is simply skipped. Twelve uninterrupted syllables also produce two windows of eight and four. Assert that both samples have `n == 6` and exclude the number from their spans. Add a boundary inside a word, a single-word window and a below-half segment.

7. **Minor — `README.md:116,126`, `crates/deck-core/src/catalogue.rs:74–78`**  
   The documentation omits retained half-windows, guessed pronunciations and the precise short-window ACF rule. In particular, AC3 is null for a retained four-syllable window even when non-flat. The sanity check also supports discrimination on those examples, rather than a general claim that the measures distinguish metres.

The ACF and nPVI arithmetic, stress-digit mapping, function-word demotion, half-window threshold and default hash compatibility otherwise look sound by inspection. No commands or tests were run.

**Fix first**