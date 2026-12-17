### Findings (most severe first)

1. **[should-fix] Lone-`\r` files trigger the `SavePatches` replayable-copy offer, but `SaveVersion` writes a file that `deck apply` refuses**  
   - **Where:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L194-L200), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L298-L313), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1387-L1390), [p3c_diff.txt](file:///C:/ProseStylist/debate/reviews/p3c_diff.txt#L58-L78)  
   - **What breaks:** `OpenFile` only normalises `"\r\n"` → `"\n"`, leaving lone `'\r'` in `_text` (and thus `_reviewText` and `original_hash`), while setting `_diskReplayable = false` because `!text.Contains('\r')`. When `SavePatches()` then offers `"Save that text now?"` and the user clicks **Yes**, `SaveVersion(result: false)` replaces `"\r"` with `"\n"` and writes `Environment.NewLine` (`"\r\n"`), then sets `_diskReplayable = true` while `_text` in memory still holds `'\r'`. `deck apply`'s `reviewed_form` normalises `"\r\n"` back to `"\n"`, whose hash does not match the `'\r'` in `original_hash`—so `deck apply` rejects the very file saved for it (and overwriting the original lone-`\r` file destroys the copy that *would* have hashed identically).  
   - **Fix:** Normalise lone `'\r'` in `OpenFile` to match `SaveVersion`:
     ```csharp
     var withoutCrlf = raw.Replace("\r\n", "");
     text = raw.Replace("\r\n", "\n").Replace("\r", "\n");
     replayable = !withoutCrlf.Contains('\r') && (withoutCrlf.Length == raw.Length || !withoutCrlf.Contains('\n'));
     ```

2. **[minor] Invalidated preview callback keeps `_previewQueued == true` until `Background` priority runs, which can drop an immediate next choice**  
   - **Where:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1244-L1257), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1517)  
   - **What happens:** If a choice during a preview queues a `Background` callback (`_previewQueued = true`, `epoch = E`), the preview fails (at `Normal` priority, bumping `_previewEpoch` to `E + 1`), and the user clicks another choice (at `Input` priority, higher than `Background`) before the stale callback drains, `QueuePreview()` returns early on `_previewQueued == true`; the stale callback then runs, clears `_previewQueued`, and exits on `epoch != _previewEpoch`, leaving the new choice unpreviewed until another click or `Keep result`.  
   - **Fix:** Clear `_previewQueued = false;` on failure in `Run()`, and in the callback check `if (epoch != _previewEpoch) return;` *before* setting `_previewQueued = false;`.

3. **[minor] `_reviewDropped` is not cleared in `EndReview()`**  
   - **Where:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1415-L1428)  
   - **What happens:** Harmless for correctness (each new review is a fresh `DeepClone()`, so `ReferenceEquals` cannot collide), but keeps one declined patch-set `JsonNode` referenced until another review is declined. Clearing `_reviewDropped = null;` in `EndReview()` releases it.

---

### Confirmation of changes and targeted checks

- **Closing loop (`Window_Closing`, `ConfirmDropReview`, `_reviewDropped` — Astra 1, Neon 1):** **Confirmed.**  
  - **Can the closing loop spin or trap the user?** No. Every path out of `ConfirmDropReview()` inside the `while` loop ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L127-L128), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1405-L1413)) either returns `false` (immediately cancelling close and exiting the loop), sets `_reviewDropped = review` with `ReferenceEquals(_review, review)` (making the loop condition false), or saves `_review` setting `_reviewSaved = true` with `ReferenceEquals(_review, review)` (also making the loop condition false). At most one prompt runs per newly arrived review.  
  - **Can `_reviewDropped` make a later normal prompt be skipped?** No. `ConfirmDropReview()` never inspects `_reviewDropped`—only line 127 at the end of `Window_Closing` does. All normal callers (`OpenFile`, `SaveVersion`, `Transform_Click`, `Mix_Click`, `KeepResult_Click`, `DiscardResult_Click`, `CloseReview_Click`) and the initial `Window_Closing` check at line 103 still prompt unconditionally while `_review != null && !_reviewSaved`. Because `ShowReview()` creates a fresh `DeepClone()` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1147)), a previously declined `_reviewDropped` can never match a newly installed review either.
- **Saving the result while closing (`adopt: false` — Astra 2):** **Confirmed** ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L118), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L282-L310)). Writes a copy without adopting or clearing `_dirty`, so the unsaved text prompt at line 120 still runs.
- **`FileIdentity.Inside` (Astra 3, Neon 4):** **Confirmed** ([Support.cs](file:///C:/ProseStylist/gui/ProseDeck/Support.cs#L189-L233)). Resolves the nearest existing ancestor with `GetFinalPathNameByHandleW`, strips `\\?\` / `\\?\UNC\`, and checks trailing-separator prefixes against both resolved `Settings.Home` and `Settings.DefaultHome`. Correctly handles subfolder junctions, nested non-existent paths, look-alike siblings, and trailing slashes.
- **`SavePatches` return value & status wording (Astra 4, Neon 1, Neon 2):** **Confirmed** ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1375-L1393)). Propagates `SaveVersion(result: false)` failure/cancellation, re-verifies `ReferenceEquals(_review, review)` after the follow-up prompt/save, and reports `"closed"` when `_review == null`.
- **`OpenFile` `_diskReplayable` & `SavePatches` offer (Astra 5):** **Partly confirmed** — works for mixed CRLF/LF and sets `_diskReplayable = true` on save ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L194-L200), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L312), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1387-L1390)); see Finding #1 for lone `'\r'`.
- **`ShowReview` renders original immediately (Astra 6):** **Confirmed** ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1142-L1146)). Clears result/report and calls `Render()` before installing the new review.
- **Failed `Run` clears `_previewAgain` and bumps `_previewEpoch` (Astra 7):** **Mostly confirmed** ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1244-L1257), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1517)); see minor Finding #2.
- **Zero-price cost cap check requires `zcap > 0` (Neon 3):** **Confirmed** ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L777)).

Fix first
