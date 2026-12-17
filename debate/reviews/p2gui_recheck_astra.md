Eight defects remain. I reviewed the files only, without building, running tests or modifying anything.

1. **High — Closing can still discard a paid result after choosing Save.** `gui/ProseDeck/MainWindow.xaml.cs:93–99,227–231`  
   **Scenario:** Run Mix, select Show original, close the window and answer Yes to saving. `SaveDisplayed()` saves the original, returns true, and the window closes with the result unsaved.  
   **Fix:** Explicitly identify which version will be saved when closing. Require confirmation before discarding any remaining unsaved version.

2. **High — Save As bypasses the busy guard.** `gui/ProseDeck/MainWindow.xaml.cs:213,250–260,815,1021–1022`  
   **Scenario:** With a result displayed, approve a replacement Mix, then save the previous result while the model is working. Saving increments `_docGen`, so the paid response is silently discarded. The attempted reanalysis also fails the busy guard.  
   **Fix:** Guard Save As through both command execution and `CanExecute` while busy, and prevent closing from bypassing that protection.

3. **High — Keeping a result can leave the wrong manuscript visible.** `gui/ProseDeck/MainWindow.xaml.cs:915–924,943–951`  
   **Scenario:** Select Show original, then Keep result. `_text` becomes the rewrite, but the displayed document remains the original until reanalysis succeeds. If analysis fails, Save As writes the unseen rewrite, and the success status conceals the analysis failure.  
   **Fix:** Adopt the already computed `_resultSignals` alongside `_resultText`, rebuild the rows and render synchronously when keeping or saving a result.

4. **High — Request timeouts do not cover blocked writes or stop paid work.** `gui/ProseDeck/DeckClient.cs:150–170`  
   **Scenario:** An engine that stops consuming stdin can block a large manuscript write indefinitely, before `WaitAsync(timeout)` starts. A timed-out Mix also continues running in the engine, potentially spending money while the GUI permits another run.  
   **Fix:** Apply one deadline across lock acquisition, writing, flushing and awaiting the response. On timeout, terminate or cancel the outstanding engine operation and establish a fresh connection before permitting further runs.

5. **High — Partially unknown costs can still appear as complete totals.** `crates/deck-core/src/mix.rs:1379–1383`  
   **Scenario:** An uncapped, unpriced run has two billed calls. One returns a provider cost and the other returns usage without a cost. `filter_map` silently excludes the second charge, and the GUI displays the first charge as the entire cost.  
   **Fix:** Return an unknown aggregate whenever any potentially billed, uncached call remains unpriced. Optionally expose the known subtotal separately.

6. **Medium — The spending confirmation can misrepresent the validated run.** `gui/ProseDeck/MainWindow.xaml.cs:719–740,785–798`  
   **Scenario:** OpenAI with an empty model, or a cap without both prices, reaches the spending prompt before engine validation rejects it. The dialog also promises flagged passages even when Whole scenes is selected or the engine automatically expands the scope (`crates/deck-core/src/mix.rs:422–435`).  
   **Fix:** Validate the effective preset before confirmation, preferably through engine preflight, and describe the actual transmission scope, including contextual paragraphs.

7. **Medium — Atomic saving can overwrite an unrelated temporary file.** `gui/ProseDeck/MainWindow.xaml.cs:217–222`  
   **Scenario:** Saving `chapter.md` overwrites an existing `chapter.md.prosedeck-tmp` without confirmation. Concurrent saves can interfere, and a failed initial write can leave manuscript data behind.  
   **Fix:** Create a unique sibling temporary file with exclusive creation and clean it up in `finally`, including on write failure.

8. **Medium — Protocol validation still accepts incomplete success replies.** `gui/ProseDeck/DeckClient.cs:93,106–116`  
   **Scenario:** `{"id":1,"ok":true}` completes request 1 successfully with null despite having no result. Whitespace-only output is also silently skipped despite the stated non-JSON fault policy.  
   **Fix:** Validate the required success or error payload before removing the pending entry. Treat malformed response lines consistently as terminal protocol faults.

VERDICT: fix first — blockers #1–5 (unsaved results, concurrent saving, stale display, request timeouts and incomplete cost totals).