### Remaining and new findings (most severe first)

1. **[should-fix] `Window_Closing` can still silently lose a newly finished paid review if it arrives during the first `ConfirmDropReview()` or later closing dialogs (incomplete fix of #1 / Neon #2)**
   - **Where:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L102-L128), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1357-L1369)
   - **What breaks:**
     - With an unsaved Review #1 open (`_review == R1`, `_reviewSaved == false`), start Review #2 (answering **No** to `ConfirmDropReview()` in `Mix_Click`, so `R1` stays open while `R2` runs) and close the window.
     - Line 103 opens `ConfirmDropReview()` for `R1`. If `R2` finishes inside that dialog's message loop, `ShowReview()` installs `_review = R2` (`_reviewSaved = false`, `ClearResult()`), `Run()` clears `_busy = false`, and `DoReview()` defers `QueuePreview()` because `_modal > 0`.
     - Clicking **No** (for `R1`) returns `true`. Line 104 then executes `var asked = _review;`—capturing `R2`, not `R1`. Because `_busy` is now `false`, line 105 is skipped; line 113 sees `_review == asked` (`R2 == R2`) and skips `ConfirmDropReview()`; the window closes and **Review #2 is silently lost** without ever prompting about `R2` or showing `"A run is still in progress"`.
     - The same escape occurs if the user clicks **Yes** at line 103, saves `R1`'s patches, and `R2` arrives during `SavePatches()`'s new `"Save that text now?"` prompt or its `SaveVersion(result: false)` dialog ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1365-L1369)): `ReferenceEquals(_review, review)` was only checked at line 1357 before those dialogs, so `SavePatches()` still returns `true` and line 104 captures `R2`.
     - Similarly, if `_review` becomes a new paid review while the `"Save the RESULT"` (line 118) or `"Save the TEXT"` (line 124) dialogs (or their `SaveFileDialog`s) are open after accepting `"Close anyway?"`, `Window_Closing` does not re-check `_review != asked` before returning.
   - **Fix:** Capture `var asked = _review;` *before* line 103 (update `asked = _review;` only when `ConfirmDropReview()` has confirmed that instance, or re-check `if (_review != asked && !ConfirmDropReview()) { e.Cancel = true; return; }` after line 103, after line 111, and at the end of `Window_Closing`). In `SavePatches()`, return `ReferenceEquals(_review, review)` at line 1369 (not `true`) so a review replaced during the follow-up text-save prompt also keeps the window open.

2. **[minor] `SavePatches()` status wording when the review ended (rather than was replaced by another review) during the save dialog**
   - **Where:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1357-L1361)
   - **What happens:** If Transform or one-shot Mix finishes while `SavePatches()`'s `SaveFileDialog` is open, `EndReview()` sets `_review = null`. Writing the snapshotted `review` succeeds without throwing and returning `false` safely cancels closing, but the status text says *"that review was replaced while the dialog was open: the one on screen is not saved"* even when no review is on screen.

3. **[minor] `Preset()` refuses `Max cost = 0` when both prices are `0` on non-Anthropic providers, slightly stricter than `Budget::check` and the README**
   - **Where:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L766-L767) vs [lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L63-L69) and [README.md](file:///C:/ProseStylist/README.md)
   - **What happens:** In the engine, `cap <= 0.0` runs cache-only before checking `r <= 0.0`; in the GUI, `Preset()` refuses `MaxCostBox == "0"` with `0`/`0` prices. Fail-safe (never spends money), just a minor mismatch if someone tries cache-only mode with zeroed prices.

4. **[minor] `FileIdentity.Inside` does not catch a junction/symlink pointing directly to a subdirectory of `Settings.Home`**
   - **Where:** [Support.cs](file:///C:/ProseStylist/gui/ProseDeck/Support.cs#L191-L200)
   - **What happens:** `Inside` checks `Id(d) == Id(folder)` for every ancestor of `path`. A junction to `Settings.Home` itself is caught at any depth, but a junction pointing directly to a child folder (e.g., `C:\link` → `~/.prosedeck\profiles`) never visits `Id(Settings.Home)` as an ancestor. Niche edge case (`GetFinalPathNameByHandleW` on the nearest existing parent would catch it too).

---

### Confirmation of changes since the re-check

- **#1 (`Window_Closing` review identity + `DoReview` queuing preview):** **Partly fixed** — `DoReview` now calls `QueuePreview()` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1124)), properly respecting `_modal > 0`; `Window_Closing` still has the `var asked = _review` placement gap (Finding #1).
- **#2 (Zero prices under a cost cap):** **Confirmed** — refused in `Preset()` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L766-L767)) and `Budget::check()` ([lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L60-L74)), with unit test `a_cap_with_prices_of_nothing_sends_nothing` in [p3c_diff.txt](file:///C:/ProseStylist/debate/reviews/p3c_diff.txt#L155-L172) (see minor note #3).
- **#3 (`SavePatches` protection + `FileIdentity` layout):** **Confirmed** — `ByHandleFileInformation` now has 13 `uint` fields (52 bytes, exact Win32 layout), `Id()` uses `CreateFileW(access 0, ShareAll, OpenExisting, BackupSemantics)`, `Settings.Home` shares `PROSEDECK_HOME`, and `SavePatches` guards `_path`, `Settings.Home`, and `Settings.DefaultHome` ([Support.cs](file:///C:/ProseStylist/gui/ProseDeck/Support.cs#L101-L200), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1342-L1347)) (see minor note #4).
- **#4 (Closing while busy still asks about result and text):** **Confirmed** — `!_busy` removed from both guards ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L116-L127)).
- **#5 (Transform and one-shot Mix end review only after `ShowResult` returns `true`):** **Confirmed** — [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L826) and [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L888).
- **#6 (Offer to save unsaved reviewed text after saving patches):** **Confirmed** — [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1365-L1368) (interacts with Finding #1 during `Window_Closing`).
- **#7 (`Run` does not drain `_previewAgain` after a failed run):** **Confirmed** — `failed` flag gates line 1492 ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1480-L1492)).
- **#8 (Passage statuses cleared on choice change and set only when preview is shown):** **Confirmed** — cleared in `ChoiceChanged()` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1070)) and set via `Statuses()` only after `_shownRev = rev` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1267-L1304)).
- **#9 (`reviewed_form` requires uniform CRLF; mixed endings untouched + test):** **Confirmed** — [cmds.rs](file:///C:/ProseStylist/crates/deck-cli/src/cmds.rs#L1239-L1273).
- **#10 (`SaveVersion(result, reviewAsked)` avoids double prompt on close):** **Confirmed** — [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L120) and [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L274-L278).
- **#11 (`Show` by text with repeat notice + README):** **Confirmed** — [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1310-L1323) and [p3c_diff.txt](file:///C:/ProseStylist/debate/reviews/p3c_diff.txt#L18).
- **Neon #2 (`SavePatches` snapshot & identity check):** **Mostly fixed** — snapshot before `Modal` and `ReferenceEquals` check prevent NRE and wrong-review marking ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1330-L1362)); only the post-dialog text-save prompt window remains (Finding #1, plus minor wording note #2).
- **Neon #7 (`ShowReview` clears `_previewAgain`):** **Confirmed** — [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1135).

Fix first
