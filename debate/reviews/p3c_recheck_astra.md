**P3c re-check — several fixes are complete, but there are still data-loss paths and a spending-guard gap.**

I read both original reviews, the full updated diff and the current implementation. This was a static, read-only review. No commands or tests were run.

## Remaining and new findings

1. **Blocker — A paid review can finish inside the window-closing dialog and escape the unsaved-review guard.**  
   `MainWindow.xaml.cs:93–123, 1047–1055, 1115–1118, 1234–1239`

   Start a paid Review, close the window while it is running, and leave the running-operation warning open. The review can finish inside the dialog's message loop. `ShowReview()` installs it and `DoReview()` calls `Preview()` directly, bypassing the `_modal` check in `QueuePreview()`. Accepting the warning can now close the window with newly installed, unsaved candidates. `ConfirmDropReview()` already ran against the previous state.

   Capture the review identity before the closing dialogs and revalidate it afterwards. Make every preview entry point respect `_modal`.

2. **Blocker — Positive spending caps still permit zero-priced paid calls.**  
   `MainWindow.xaml.cs:760–771, 792–794, 839–844`; `deck-mix/src/lib.rs:56–74`; `deck-core/src/mix.rs:2240–2245`

   **Astra #1 is partly fixed.** The zero-dollar cap now works correctly. However, select OpenAI, enter zero for both prices, set Max cost to `0.01`, and disable cost confirmation. The reservation is zero, the budget admits the call, and the GUI considers the provider priced. When the provider supplies no monetary cost, subsequent calls can also appear free.

   Reject zero prices for paid providers when relying on a positive spending cap.

3. **Blocker — Patch saving can still overwrite application files.**  
   `MainWindow.xaml.cs:1326–1347`; `Support.cs:99–106, 134–140, 149–176`

   **Astra #11 is partly fixed.** Three problems remain.

   - `SavePatches()` ignores `PROSEDECK_HOME`, which both settings and engine key storage honour. Saving over the configured `gui.json` succeeds and the next settings save destroys the patches.
   - `Directory.EnumerateFiles(home)` covers only existing top-level files. Nested profiles and cache files remain exposed.
   - `ByHandleFileInformation` has incorrect native layout. The three `long` fields introduce alignment padding after `FileAttributes`. Windows `FILETIME` consists of two 32-bit fields. The resulting identity comparison reads the wrong volume and index fields, potentially rejecting unrelated files.

   Share the application-home resolver, protect the intended directory tree, and correct the native structure layout.

4. **Blocker — Closing during another operation can still discard unsaved chapter text.**  
   `MainWindow.xaml.cs:103–123, 295–299, 973–995`

   Keep a result without saving it, start Estimate, and close while Estimate is running. Accept the running-operation warning. `_dirty && !_busy` skips the unsaved chapter prompt entirely. The warning concerns the running operation, even though the existing chapter is also lost.

   The original free-preview closing case is fixed. This related shutdown path remains unsafe.

5. **Should-fix — Transform and one-shot Mix still dismantle the review before replacement analysis succeeds.**  
   `MainWindow.xaml.cs:818–821, 881–884, 952–956`

   **Astra #9 and Neon #11(b) are partly fixed.** Failed requests and zero-edit transforms preserve the review correctly. However, if the replacement request succeeds and its subsequent analysis times out, `EndReview()` has already removed the candidates. The previous review result can remain visible and keepable because `_review == null` now satisfies `ReviewResultCurrent()`.

   Stage the replacement analysis before committing `EndReview()`.

6. **Should-fix — A saved patch set can outlive its only usable source text.**  
   `MainWindow.xaml.cs:270–301, 985–995, 1095–1097, 1337–1347`

   **Astra #5 is partly fixed.** Keep an earlier result without saving it, review that changed chapter, save patches, then save or keep the new result. Adoption replaces the only in-memory copy of the reviewed source. The original disk chapter has a different hash, so the saved patches cannot be replayed against it.

   Offer to save the reviewed source when `_dirty` is true before exporting patches or replacing that source.

7. **Should-fix — A pending preview can still obscure a failed replacement Review.**  
   `MainWindow.xaml.cs:1115–1118, 1221–1238, 1459–1469`

   **Astra #7 and Neon #7 are partly fixed.** The `installed` flag fixes the ordinary failure case. However, change a choice and immediately start another Review before its background preview executes. The pending callback sets `_previewAgain`. If the replacement fails, `Run()` drains that flag and previews the old review, overwriting the error status. A successful replacement can similarly inherit redundant preview work.

   Associate queued work with its originating review and preserve replacement errors independently of preview status.

8. **Minor — Passage status can remain stale after a selection change.**  
   `MainWindow.xaml.cs:1061–1066, 1258–1264, 1285–1292`

   **Neon #9 is mostly fixed.** The revision checks prevent stale result publication. However, passage statuses are published before analysis finishes and are not cleared when the choice changes. A subsequent failed preview can leave a rejection explanation attached to the wrong selection.

9. **Minor — Mixed line endings are silently converted to CRLF.**  
   `deck-cli/src/cmds.rs:705–712, 1230–1246`

   Uniform CRLF, BOM and combined CRLF/BOM replay are fixed. A chapter containing both LF and CRLF is accepted, but output converts every newline to CRLF. The new tests cover recognition of the source form, without checking output restoration.

10. **Minor — Closing can ask twice about the same unsaved patches.**  
    `MainWindow.xaml.cs:103–116, 270–275`

    Close the window, answer No to saving patches, then Yes to saving the result. `SaveVersion(true)` calls `ConfirmDropReview()` again. The prompt is escapable, but the second question unnecessarily repeats a decision made moments earlier.

11. **Minor — Show still navigates by text rather than passage identity.**  
    `MainWindow.xaml.cs:1298–1310`

    **Astra #12 is partly fixed.** Rejected-only passages correctly hide Show, missing text reports failure, and repeated text produces a warning. However, Show still selects the first occurrence, which can be the wrong passage. A skipped replacement appearing elsewhere can also produce misleading navigation.

## Original findings checklist

| Astra | Neon | Re-check |
|---|---|---|
| #1 | — | Partial — zero cap fixed, positive cap gap remains |
| #2 | #4 | Fixed for an active free preview. See findings 1 and 4 |
| #3 | #2 | Fixed — Keep and Save as guard unsaved candidates |
| #4 | #9 | Stale adoption fixed. Passage status remains partial |
| #5 | #1 | CRLF/BOM replay fixed. Unsaved source preservation remains partial |
| #6 | — | Fixed — Estimate releases pending preview work |
| #7 | #7 | Partial — pending preview can still erase the error |
| #8 | #5 | Fixed — Discard closes the review |
| #9 | #8, #11(b) | Failed Open and no-op Transform fixed. Replacement analysis remains vulnerable |
| #10 | #6 | Fixed — Preview calls `Ready()` |
| #11 | — | Partial — application-home and file identity issues remain |
| #12 | #11(a) | Rejected-only UI fixed. Passage navigation remains partial |
| — | #3 | Queued-preview modal handling fixed. Direct preview entry remains vulnerable |
| — | #10 | Fixed — empty reviews avoid the paid warning and show zero cost |
| — | #12 | Fixed — exception handling, tooltips, detail spacing and confirmation wording |

I found **no permanent preview-queue deadlock or inescapable confirmation prompt** in the ordinary review workflow. The revision checks and deferred-preview handling are substantial improvements. The remaining closing-dialog race, spending guard and file protection issues prevent approval.

**Fix first**