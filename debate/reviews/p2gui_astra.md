## Findings

1. **High — An unintended engine can inherit API keys.** `gui/ProseDeck/DeckClient.cs:47–58,38`  
   If the configured engine is missing and the app is installed under `C:\Shared\ProseDeck`, discovery can launch `C:\Shared\target\release\deck.exe` belonging to another project. That process inherits the provider environment variables and receives manuscript text.  
   **Fix:** Fail explicitly for an invalid configured path. Restrict automatic discovery to the application directory and a verified ProseStylist checkout.

2. **High — A mix result can be applied to the wrong chapter.** `gui/ProseDeck/MainWindow.xaml.cs:142–159,716–724,787–794,888`  
   Start mixing chapter A, then open chapter B while waiting. Open and drag-and-drop remain enabled. A's response becomes the result associated with B, and the diff compares A's rewrite against B. Keeping and saving can overwrite B with A's text.  
   **Fix:** Associate requests with a document generation and reject stale completions. Disable document replacement during operations that produce results.

3. **High — Save As can write an invisible result.** `gui/ProseDeck/MainWindow.xaml.cs:187,789–790`  
   `_resultText` is assigned before the result's analysis succeeds. If the engine crashes during that analysis, the original remains displayed, but Save As writes the unseen rewrite. Save As also writes the rewrite while *Show original* is selected.  
   **Fix:** Complete analysis and diff calculation before publishing the result. Save the displayed version or explicitly identify which version will be saved.

4. **High — An uncapped paid mix can appear to cost zero.** `gui/ProseDeck/MainWindow.xaml.cs:653–662,701,755–758`  
   Select OpenAI, enter a model, and leave both prices and Max cost blank. The engine accepts an uncapped run. Missing cost estimates are displayed as `$0.000`, and confirmation says `capped at $`. A billed response without a reported cost also displays zero.  
   **Fix:** Display missing costs as unknown. Require explicit confirmation of an uncapped run, or require a valid cap and prices.

5. **High — A malformed response can leave a request waiting forever.** `gui/ProseDeck/DeckClient.cs:75–90,111`  
   A response such as `{"id":1,"ok":"true","result":{}}` removes request 1 from `_pending` before `GetValue<bool>()` throws. The final cleanup cannot complete that request. Invalid JSON and the engine's own `id:null` error responses are silently ignored. There is no request timeout.  
   **Fix:** Validate the complete response before removing its request. Treat unmatchable protocol errors as connection failures, fail all outstanding requests, and support cancellation and timeouts.

6. **High — Closing the window silently loses kept changes.** `gui/ProseDeck/MainWindow.xaml.cs:90–94,805–813`  
   Apply a transform, choose *Keep result*, then close the window. `_dirty` is set, but shutdown only saves preferences and disposes the engine.  
   **Fix:** Handle `Closing` with Save, Discard and Cancel options whenever unsaved changes exist.

7. **Medium — Opening an empty file can leave the previous manuscript visible.** `gui/ProseDeck/MainWindow.xaml.cs:147–175`  
   Open a populated chapter, then a zero-byte file. The title and `_text` change, but `Analyse()` returns before clearing the previous signals, waveform and manuscript. An engine failure during opening similarly leaves stale content.  
   **Fix:** Reset document-dependent UI state when switching files and render the new text independently of successful analysis.

8. **Medium — Islands excluded by `max_islands` have no output span.** `crates/deck-core/src/mix.rs:1365–1368,1406–1419`  
   With three planned islands and `max_islands = 1`, the two excluded islands are appended after span assignment with `span: None`. Serialization omits their spans, and the GUI cannot navigate to them. This violates the documented per-island contract.  
   **Fix:** Assign spans after appending dropped islands, or initialize their spans from `spans.get(&d).copied()`.

9. **Medium — Estimate navigation uses offsets into a different text.** `gui/ProseDeck/MainWindow.xaml.cs:591–597,719–724,762–781`  
   An estimate returns post-transform text. If whitespace cleanup removes ten characters before an island, its mapped start is ten characters earlier than its location in the original manuscript still on screen. Clicking the estimate selects the wrong passage. The island list also survives opening another chapter or discarding a result.  
   **Fix:** Bind island coordinates to their exact text version. Translate estimate spans back to the original or display the transformed preview, and invalidate obsolete reports.

10. **Medium — Scene boundaries are discarded during report parsing.** `gui/ProseDeck/Models.cs:37,137–141` and `gui/ProseDeck/MainWindow.xaml.cs:396–404,559–576`  
    For two scenes separated by `***`, the engine supplies different `scene` values. The GUI discards them, draws a continuous smoothed line between scenes and merges consecutive outliers across the break. Navigation can select both scenes as one passage. This contradicts spec §4.  
    **Fix:** Preserve `scene` on `Sample`, split plotted series at scene changes and terminate outlier runs at those boundaries.

11. **Medium — Requests accumulate after engine failure, and crash diagnostics can be lost.** `gui/ProseDeck/DeckClient.cs:39–41,84–90,102–110`  
    After an engine crash, each subsequent request registers a pending completion before `HasExited` throws. The reader has already finished, so these entries remain indefinitely. Startup errors can also be reported without their explanation because stdout EOF can arrive before asynchronous stderr delivery finishes.  
    **Fix:** Maintain a terminal connection state, reject new requests after failure, remove pending entries on every write failure, and await stderr completion on process exit. Decode stderr explicitly as UTF-8 and bound retained diagnostics.

12. **Low — Unreadable profiles disappear silently.** `crates/deck-cli/src/cmds.rs:741–753`  
    If `profiles/mine.json` is truncated, `profiles` succeeds without listing it. An inaccessible profiles directory likewise returns a successful empty array. The frontend cannot distinguish missing profiles from damaged or inaccessible storage.  
    **Fix:** Treat a nonexistent directory as empty, propagate other directory errors, and report unreadable profiles with their names and diagnostic status.

VERDICT: fix first — findings 1–6, 8 and 9 block commit.