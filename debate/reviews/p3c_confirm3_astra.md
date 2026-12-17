All six changes confirmed in the current code. Three findings remain.

1. **Should-fix — Potential source corruption** (`MainWindow.xaml.cs:197–205, 1407–1411`). Invalid UTF-8 is decoded with replacement characters before validation. The new save offer incorrectly blames mixed line endings and can lead to overwriting the original with damaged text. Reject lossy decoding or explicitly warn before saving.
2. **Minor — Wrong review marked unsaved** (`:1411–1413`). If another review arrives during the source-save dialog, cancellation resets its `_reviewSaved` flag. Guard the assignment with `ReferenceEquals(_review, review)`.
3. **Minor — Declined review retained** (`:1166, 1450`). `EndReview` clears `_reviewDropped`, but `ShowReview` replaces a review directly. Clear it there too.

Static review only. No commands or tests run.

Fix first