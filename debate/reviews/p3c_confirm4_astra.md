1. **Should-fix** (`MainWindow.xaml.cs:201–210`). Malformed BOM-marked UTF-16 still bypasses validation and can decode with replacement characters. UTF-32LE also passes the two-byte BOM check. Use strict UTF-16 decoding and reject UTF-32 BOMs before checking UTF-16.
2. **Confirmed.** Single-read UTF-8 validation, replay eligibility, and encoding-specific save reasons.
3. **Confirmed.** `SavePatches` identity guard, `ShowReview` cleanup, and `ConfirmDropReview` closed/replaced wording.

Static review only. No commands or tests run.

Fix first