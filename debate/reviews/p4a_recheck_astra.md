1. **Blocker — `crates/deck-core/src/catalogue.rs:74`, `crates/deck-core/tests/fixtures/mixed.expected.json:15299`**  
   The snapshot is stale. Its `stress.ac2` description predates the longer-function-word clarification. `tests/e2e.rs:55` compares the complete serialised report, so the snapshot test will fail when the dictionary is available. Regenerate it after the catalogue edits.

2. **Should-fix — `crates/deck-core/src/analysis/stress.rs:98–101,114–122`**  
   The half-window threshold applies to every window, including non-final ones. With size 8, a three-syllable stretch followed by a six-syllable word silently loses the first three syllables and their coverage. Apply the threshold only when flushing the final window of a segment. Add a regression test covering this case and an oversized single word.

3. **Should-fix — `crates/deck-core/src/analysis/stress.rs:111,129`, `crates/deck-core/src/profile.rs:132,549–551`**  
   Segment-aware smoothing is fixed, but the previous downstream adjacency finding remains. Segment identities are discarded after smoothing, so profile AC1 and outlier runs still join samples across numbers, excluded material and configured paragraph breaks within a scene. Preserve segment identity for those calculations. The desktop plot and outlier navigation have the same limitation at `MainWindow.xaml.cs:559,728`.

4. **Minor — `gui/ProseDeck/MainWindow.xaml:168`, `MainWindow.xaml.cs:443–447`**  
   The experimental slider is correctly disabled, but its explanatory message goes into a fixed-width, 64-unit text block without wrapping. The message will be clipped. Give it a separate wrapping label or sufficient space.

5. **Minor — `README.md:118–120`, `crates/deck-core/src/catalogue.rs:70–78`**  
   The catalogue still omits the half-window rule and guessed pronunciations. Both sources omit the oversized-word exception. The README also risks implying that P2 experimental signals are excluded from collateral monitoring, although `mix.rs:627,933` deliberately excludes only the P4 prefixes.

6. **Minor — `crates/deck-core/src/analysis/tests.rs:376–414`**  
   The new boundary, short-tail, number and smoothing tests address most previous gaps. The prominence test checks beat membership through nPVI, so it would still pass if secondary content stress or primary function-word stress were incorrectly assigned `1.0` instead of `0.5`. Add an exact autocorrelation assertion and a secondary-stressed function-word case.

**Confirmed resolved:** Whole-word spans and duplicate coverage, measured-only target policy, stress monitor exclusion with P2 behaviour preserved, name retention, CLI configuration, ACF null documentation and qualified sanity claims. I checked every stress series in the supplied snapshot and found no overlapping spans. The default configuration hash remains compatible by inspection.

Read-only review. No commands or tests run.

**Fix first**