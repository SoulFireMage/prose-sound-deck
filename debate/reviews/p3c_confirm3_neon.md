### Confirmations

- **`ConfirmDropReview` (Astra 1) — confirmed.** Checks `!ReferenceEquals(_review, review)` immediately after `Ask(...)` before acting on Yes or No, sets a status, and returns `false` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1430-L1441)).
- **`SavePatches` (Astra 2) — confirmed.** Sets `_reviewSaved = false` and returns `false` if `SaveVersion(result: false)` fails or is cancelled, so the next replacing action prompts again ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1407-L1418)).
- **`OpenFile` & `IsUtf8` (Astra 3, 4; Neon 1) — confirmed.** Normalises lone `'\r'` to `'\n'`; `IsUtf8` rejects UTF-16/UTF-32 BOMs and invalid UTF-8 while allowing UTF-8 BOM, and `cr == crlf && (crlf == 0 || crlf == lf)` matches `deck apply`'s `reviewed_form` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L197-L206), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L231-L242)).
- **`QueuePreview` (Astra 5, Neon 2) — confirmed.** `_previewQueued` only suppresses queueing while `_queuedEpoch == _previewEpoch`, and stale callbacks exit before touching `_previewQueued` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1263-L1277), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1546)).
- **`Window_Closing` result identity check (Astra 6) — confirmed.** Captures `shown = _resultText` before `Ask(...)` and cancels close with a status if `!ReferenceEquals(_resultText, shown)` afterwards ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L114-L122)).
- **`EndReview` (Neon 3) — confirmed.** Clears `_reviewDropped = null` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1450)).

### Findings

1. **[minor] `SavePatches` clears `_reviewSaved` without checking review identity** ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1411-L1414)). If a new 0-candidate review (which starts with `_reviewSaved = true`) arrives while `SaveVersion(result: false)` is open and that dialog is cancelled/fails, line 1413 flips the new review's `_reviewSaved` to `false`. Guarding with `if (ReferenceEquals(_review, review)) _reviewSaved = false;` avoids clobbering it.
2. **[minor] Slightly inaccurate wording in two status/prompt messages** ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1408), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1438)).
   - `SavePatches` still reports `"(its line endings are mixed)"` whenever `!_dirty && !_diskReplayable`, even if the cause is non-UTF-8 encoding or lone `'\r'` (same phrasing in [README.md](file:///C:/ProseStylist/README.md#L18)).
   - `ConfirmDropReview` always says `"A new review arrived..."`, even if `_review` became `null` because an in-flight transform or one-shot mix finished and closed it (compare [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1397-L1399)).
3. **[minor] `OpenFile` reads the chapter file twice** ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L197-L205), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L236)). Calling `File.ReadAllText(path)` and then `File.ReadAllBytes(path)` in `IsUtf8` leaves a tiny TOCTOU window if the file changes between reads.

Clear to commit
