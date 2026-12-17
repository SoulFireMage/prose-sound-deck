## P3c second re-check

I read Astra’s previous review, the full updated diff and the current implementation. Neon’s review file was empty. This was a static review only. No commands or tests were run.

1. **Blocker — A paid review can still escape the closing prompts.**  
   `MainWindow.xaml.cs:103–127, 1127–1134, 1374–1380`

   **#1 partially fixed.** The running-operation dialog is covered, and the first preview now respects modal dialogs. Two other timing windows remain.

   - `_review` is captured **after** `ConfirmDropReview()`. If a replacement review finishes during that initial question, answering No can discard the newly installed review without asking about it.
   - A review can finish during the later unsaved-result or unsaved-text question, after the identity check at line 113.

   Capture the identity before asking and revalidate it after every closing dialog, including immediately before permitting closure.

2. **Blocker — Saving the result during shutdown can silently discard unsaved source text.**  
   `MainWindow.xaml.cs:116–127, 299–305, 990–1000`

   **#4 partially fixed.** Both prompts now run while busy. However, keep a result without saving it, generate another result, close the window and answer Yes to saving the result. `SaveVersion(true)` adopts that result and clears `_dirty`. The subsequent text prompt is skipped, and the previous unsaved chapter is lost.

   Save the result without adopting it during shutdown, preserving both versions until their respective decisions are complete.

3. **Should-fix — A junction directly into a protected subfolder bypasses patch protection.**  
   `Support.cs:191–199`; `MainWindow.xaml.cs:1337–1347`

   **#3 partially fixed.** The native layout, folder handles, chapter identity and both home locations are corrected. However, suppose an external junction points directly to `Settings.Home\profiles`. Saving through that junction compares the identity of `profiles` and then the external path’s parents. None equals `Settings.Home`.

   Resolve the destination directory’s final physical path and check its resolved ancestors against the protected homes.

4. **Should-fix — Cancelling or failing the offered source save can still lose the only replayable chapter.**  
   `MainWindow.xaml.cs:978–985, 1354–1361, 1374–1380`

   **#6 partially fixed.** The offer appears correctly. However, `SavePatches()` ignores the return value of `SaveVersion(false)`.

   Click Keep result, agree to save patches, agree to save the source, then cancel the source file dialog. Keep proceeds anyway, replacing the only copy of the reviewed source.

   Propagate a failed or cancelled source save to the destructive caller when the user explicitly chose to save it.

5. **Should-fix — Mixed-ending chapters can produce patches that the CLI immediately refuses.**  
   `MainWindow.xaml.cs:192–204, 1354–1360`; `cmds.rs:1230–1249`

   **#9 fixed as specified**, including the new mixed LF/CRLF test. However, the GUI normalises such chapters on opening and marks them clean. Saving patches therefore offers no source save, even though the original file cannot pass the CLI hash check.

   Track whether the disk representation is replayable and offer to save a compatible copy when necessary.

6. **Should-fix — A failed first preview can leave the previous result visibly displayed.**  
   `MainWindow.xaml.cs:1025–1033, 1127–1134, 1256–1306`

   `ShowReview()` clears the previous result’s backing fields and result bar without rendering the original document. If the new preview fails, the old result can remain visible while Save As operates on `_text`.

   Render the original immediately when installing a replacement review.

7. **Minor — Failed runs still retain pending preview work.**  
   `MainWindow.xaml.cs:1052–1060, 1227–1244, 1472–1484`

   **#7 partially fixed.** `Run()` correctly suppresses its immediate retry after failure. However, `_previewAgain` remains set, so a subsequent modal dialog can release it. An already posted dispatcher callback can also execute after a sufficiently fast failure.

   Invalidate pending preview callbacks on failure and schedule fresh work on the next choice or explicit retry.

## Remaining confirmations

| Previous finding | Verdict |
|---|---|
| #2 — Zero-price spending guard | **Fixed.** GUI validation and engine reservation checks are present. Both regression tests are included. |
| #5 — Premature review teardown | **Fixed.** Transform and one-shot Mix wait for successful `ShowResult()`. |
| #8 — Stale passage statuses | **Fixed.** Cleared on selection changes and published only with the current preview. |
| #10 — Duplicate patch question | **Fixed** for an unchanged review. The identity race remains under finding 1. |
| #11 — Show navigation | **Confirmed as intended.** First occurrence, duplicate warning and README disclosure are present. |

**Fix first**