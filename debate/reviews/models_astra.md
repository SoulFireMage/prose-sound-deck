## High severity

**1. An old model’s prices can be applied to a different model.**  
`gui/ProseDeck/MainWindow.xaml.cs:1539–1552, 1603–1607, 835–836`

- **Sequence.** The previous app saves an incomplete OpenRouter model name without `/`, together with its prices. On upgrade, `ShowModels()` substitutes `z-ai/glm-5.4` but retrieves the saved prices by provider alone. Start a mix before the catalogue arrives, or after it fails. The new model is sent with the old rates, potentially understating the reservation.
- **Fix.** Discard saved prices whenever the saved ID is replaced. Associate saved prices with the exact provider and model ID. Require a valid price for the replacement before allowing a capped run.

**2. Long-prompt pricing is discarded before the spending guard sees it.**  
`crates/deck-mix/src/models.rs:248–257, 461–465`  
`crates/deck-core/src/mix.rs:1165–1176, 1247–1257, 2425–2429`  
`crates/deck-mix/src/lib.rs:120–128`

- **Sequence.** Choose a model with a higher rate above `min_prompt_tokens`. Supply a sufficiently long paragraph or neighbouring context to cross that threshold. Chunking preserves whole paragraphs, so the nominal word limit does not prevent this. The catalogue retains the threshold but discards the higher rates. The engine reserves at the base price and can authorize a call whose higher-tier charge exceeds the remaining cap. OpenRouter’s subsequent billed-cost report arrives too late to prevent that call.
- **Fix.** Retain the tier rates and apply them when reserving calls, or conservatively use the highest input and output rates across all overrides. Update the test that currently asserts the lower price.

**3. Manual prices entered during loading can override known Anthropic prices.**  
`gui/ProseDeck/MainWindow.xaml.cs:1511–1525, 1603–1607, 835–836`  
`crates/deck-core/src/preset.rs:295–309`

- **Sequence.** Switch to Anthropic before its catalogue has loaded. `ShowModels()` runs before `_catalogueLoading.Add()`, so the manual price boxes appear for the default Opus model. Enter artificially low positive rates and start a capped mix while the request is pending. The app sends those prices explicitly, preventing the engine from applying its built-in rates. The same problem persists following a catalogue failure.
- **Fix.** Set loading state before rendering the controls. Prevent provisional prices from overriding known built-in rates, and block paid runs until the selected model’s pricing state is resolved.

**4. A successful catalogue response can leak an API key into the cache and UI.**  
`crates/deck-mix/src/provider.rs:241–253`  
`crates/deck-mix/src/models.rs:126–131, 297–320`

- **Sequence.** An authenticated Anthropic catalogue request returns HTTP 200 with the submitted key echoed in a supported model’s `display_name` or `id`. `get_json()` uses its redactor only for HTTP errors. The successful value reaches the model cache, CLI output and desktop app. A selected ID can also reach `gui.json`.
- **Fix.** Check decoded catalogue values for the submitted credential before returning them, rejecting contaminated responses without reproducing their contents. Apply the same protection when loading cached entries.

## Medium severity

**5. Refresh can undo a company switch and restore the previous model.**  
`gui/ProseDeck/MainWindow.xaml.cs:1531–1544, 1574–1594`

- **Sequence.** Select company A and a model, start Refresh, then select company B for the first time. B correctly has no selected model. The null-selection handler leaves `_settings.Models["openrouter"]` pointing to A. When Refresh completes, `ShowModels()` uses that saved ID and switches both lists back to A. Mixing is enabled again with A’s model.
- **Fix.** Track the current company and nullable model selection independently of the last saved model. Preserve that state across refreshes, including an intentional empty selection.

**6. The paid request can differ from the one confirmed.**  
`gui/ProseDeck/MainWindow.xaml.cs:897–931, 1117–1131, 1526–1531`

- **Sequence.** Start Refresh while a priced model is selected, then click Mix. Leave the confirmation dialog open until the refreshed catalogue arrives with changed prices or effort support. The modal message loop permits the continuation to rebuild the controls. Click OK. `DoMix()` constructs another preset using the updated controls, although the confirmation displayed the previous rates.
- **Fix.** Construct one immutable preset for validation, confirmation and submission. Alternatively, invalidate the confirmation when the relevant catalogue or selection changes and ask again.

**7. Direct-provider catalogues belong to the previous key after a key change.**  
`crates/deck-mix/src/models.rs:74–86, 118–139, 161–166`

- **Sequence.** Fetch OpenAI’s list with key A. Replace it with key B, which has different access, and request the list again within a day. The cache returns A’s models before reading B. Removing the key entirely also returns the fresh cached list. A failed explicit refresh can return A’s list under B.
- **Fix.** Scope authenticated caches to a non-secret credential fingerprint and check the current credential before accepting either fresh or stale data. Never reuse another credential’s catalogue.

**8. Direct-provider price timestamps can be almost a day newer than the prices.**  
`crates/deck-mix/src/models.rs:145–149, 167–173`  
`gui/ProseDeck/MainWindow.xaml.cs:1624–1631`

- **Sequence.** Fetch OpenRouter at noon. Nearly 24 hours later, fetch OpenAI directly for the first time. Its list reuses yesterday’s OpenRouter prices but receives today’s timestamp and another 24-hour cache lifetime. The app presents those prices as freshly obtained. They can remain in use for almost 48 hours. A stale OpenRouter fallback similarly acquires a misleading new timestamp.
- **Fix.** Preserve the price source’s timestamp and expire the joined catalogue using the oldest dependency. Display the actual price timestamp.

**9. An empty Anthropic model ID silently selects the default paid model.**  
`crates/deck-mix/src/models.rs:297–309`  
`gui/ProseDeck/MainWindow.xaml.cs:823–836`  
`crates/deck-core/src/preset.rs:291–294`

- **Sequence.** Anthropic returns an effort-capable entry with a display name and `id: ""`. Select it, clear the cap or supply manual prices, and mix. The app accepts the selected object and sends an empty model ID. `with_defaults()` replaces it with `claude-opus-5-5`, so a different model receives the request.
- **Fix.** Reject empty, whitespace-only and malformed IDs during catalogue parsing and cache loading. Validate the selected ID again before constructing the desktop preset.

**10. Anthropic can receive an effort the catalogue says it does not support.**  
`crates/deck-mix/src/models.rs:299–300, 318`  
`gui/ProseDeck/MainWindow.xaml:261–265`  
`gui/ProseDeck/MainWindow.xaml.cs:1611–1619`  
`crates/deck-mix/src/provider.rs:356–357`

- **Sequence.** Select an Anthropic model advertising only `xhigh` or `max`. Neither exists in the WPF list. The app disables effort and omits it from the preset. The provider then explicitly sends `medium`, which the model does not accept.
- **Fix.** Offer all supported Anthropic levels dynamically, or exclude models with no effort level the app can send. Derive the selection from the supported values before changing control enablement.

**11. Structurally valid but corrupt cached prices are trusted.**  
`crates/deck-mix/src/models.rs:84–86`  
`gui/ProseDeck/ModelCatalogue.cs:27`  
`gui/ProseDeck/MainWindow.xaml.cs:1601–1607`

- **Sequence.** A fresh cache file has the correct format and provider but contains a negative price. Deserialization succeeds. `Priced` treats both non-null values as known, so the app hides the price boxes. `TryNum()` rejects the negative price and the capped run cannot proceed. The user cannot correct the hidden field. Invalid entries can also survive as stale fallback data.
- **Fix.** Validate cached entries against the same semantic rules as fresh entries before accepting them. Reject invalid prices, unusable IDs and impossible timestamps, then refetch.

## Lower severity

**12. The README promises exclusions the catalogue does not enforce.**  
`README.md:251`  
`crates/deck-mix/src/models.rs:229, 306–314, 501–510`

- **Sequence.** An otherwise valid priced OpenRouter entry named `company/model-latest` passes because the filter checks the `~` prefix but never the `-latest` suffix. Separately, an effort-capable Anthropic model without either price source is included with null prices. The new test explicitly expects this.
- **Fix.** Enforce the documented alias exclusion. Either exclude unpriced Anthropic entries or document the manual-price exception.

**13. The CLI can display a positive price as zero.**  
`crates/deck-cli/src/cmds.rs:1088–1092`

- **Sequence.** A catalogue rate of `$0.004` per million is accepted and stored correctly, but the plain-text listing prints `0.00`. A user copying that rate into `--price-in` understates the reservation.
- **Fix.** Display sufficient decimal places to preserve the catalogue’s precision, trimming unnecessary trailing zeros.

This was a static review of the diff and source files. I ran no commands or tests and made no changes.

Not clear: incorrect price reservations, model-selection races, credential leakage and cache isolation defects remain.