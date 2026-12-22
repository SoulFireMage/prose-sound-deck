**Manual prices are still lost when switching models.** `gui/ProseDeck/MainWindow.xaml.cs:1627, 1637, 1701`

**Sequence:** Start with a saved, unlisted OpenRouter model. Enter both prices and click Estimate. Select a listed model from the same company, then reselect the unlisted model. Both price boxes are empty.

Line 1627 deletes the provider’s saved prices when the newly selected model has a different ID. Line 1701 also stores only one price pair per provider.

**Fix:** Store manual prices by provider and model ID. Preserve them when selecting or saving another model, and restore the matching pair on reselection.

Not clear: selecting another model still erases saved manual prices.