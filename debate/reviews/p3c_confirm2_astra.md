1. **Blocker — Closing can still save the wrong review.** `MainWindow.xaml.cs:1405–1412` (Astra 1, Neon 1). The identity check covers **No** only. If R2 arrives during R1’s question and the user answers **Yes**, `SavePatches()` captures R2, saves it and permits closure. R1 is lost despite the request to save it. Check `ReferenceEquals(_review, review)` immediately after `Ask()`, before processing either answer.

2. **Should-fix — Cancelling the source save leaves the next destructive action unprotected.** `MainWindow.xaml.cs:1382–1392, 1407` (Astra 4). The immediate cancellation now propagates correctly. However, `_reviewSaved` is already true. Click Keep again and the only replayable source can be replaced without another prompt. Track the outstanding source-save decision separately.

3. **Should-fix — Lone CR breaks the offered replayable copy.** `MainWindow.xaml.cs:194–199, 300–312` (Astra 5). Opening preserves lone CR in the reviewed text, whereas saving converts it to CRLF. The CLI cannot reconstruct the original hash from that copy. Normalise lone CR before reviewing. Mixed LF/CRLF without lone CR is handled correctly.

4. **Should-fix — Non-UTF-8 chapters can incorrectly be marked replayable.** `MainWindow.xaml.cs:194–199`; `crates/deck-cli/src/main.rs:389–390`. .NET can open BOM-marked UTF-16 files, while the CLI requires UTF-8. Uniform line endings alone cannot establish replayability. Include encoding in the check.

5. **Minor — A stale preview callback can swallow a fresh choice.** `MainWindow.xaml.cs:1244–1256, 1517` (Astra 7). The epoch correctly invalidates old callbacks, but `_previewQueued` remains true until they execute. A new choice in that interval cannot queue its own preview. Make the queued flag epoch-aware.

6. **Minor — The result question has a similar identity race.** `MainWindow.xaml.cs:114–119, 287–297`. A running Transform or one-shot Mix can replace the result during the initial save question. Answering Yes then saves the replacement. Capture the result before asking and revalidate afterwards.

### Remaining confirmations

- **Closing loop — confirmed safe.** No spinning path found. A successful save sets `_reviewSaved`, No records the declined instance, and cancellation or failure exits through `e.Cancel`.
- **`_reviewDropped` — confirmed safe for later prompts.** Only the final closing loop consults it. Normal prompts and the initial closing prompt remain unconditional for unsaved reviews.
- **Astra 2 — fixed.** `adopt: false` preserves the dirty source during shutdown.
- **Astra 3 / Neon 4 — fixed** for the reported junction and identity cases.
- **Astra 6 — fixed.** The original renders immediately.
- **Neon 1 follow-up and Neon 2 — fixed.** Post-dialog identity checks and the closed-review wording are correct.
- **Neon 3 — fixed.** Zero cap with two zero prices is accepted.

Static review only. No commands or tests run.

**Fix first**