## High severity

### 1. OpenRouter can charge more than the price used for the spending cap

`crates/deck-mix/src/models.rs:286–305`  
`crates/deck-mix/src/provider.rs:296–302`  
`crates/deck-mix/src/lib.rs:120–128`

**Failing sequence.** Select Llama 3.3 70B Instruct at the catalogue price of $0.10/$0.32 per million. With $0.004 remaining, a reservation for 12,000 input and 8,192 output tokens costs $0.003821 and passes. OpenRouter routes the call to Groq at $0.59/$0.79. Even 6,000 actual input and 1,000 output tokens cost $0.00433.

The catalogue supplies one provider's price. The request allows more expensive providers. The actual cost arrives after the money is spent. [Endpoint prices](https://openrouter.ai/meta-llama/llama-3.3-70b-instruct) · [OpenRouter routing rules](https://openrouter.ai/docs/guides/routing/provider-selection)

**Fix.** Send `provider.max_price` with the confirmed input and output rates for capped OpenRouter requests. Set its `request` ceiling to zero unless fixed request charges are included in the reservation.

### 2. The newly enabled Anthropic fallbacks can incur uncounted charges

`crates/deck-mix/src/provider.rs:364–378, 386–414, 423–425`  
`crates/deck-mix/src/lib.rs:120–128, 156–163`

**Failing sequence.** Select Sonnet 5.6 and start a capped mix. The model declines after generating some output. The newly enabled default fallback answers successfully on another model. Both attempts are billable, but the engine reads only the top-level usage, which describes the final attempt. It misses the first charge and can authorize another call against money already spent.

[Anthropic's fallback billing rules](https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback/server-side-fallback/pricing) explicitly distinguish the final usage from `usage.iterations`.

**Fix.** Disable automatic fallback for capped runs until the engine can reserve for the permitted attempts and account for each billable iteration at its own model's rates.

### 3. A key can still reach the catalogue cache and display

`crates/deck-mix/src/provider.rs:243, 255–259`  
`crates/deck-mix/src/models.rs:118–123, 128–133, 355–359`

**Failing sequence.** An authenticated Anthropic response echoes the submitted key in a supported model's display name, with a character represented by a JSON Unicode escape. The raw-text check passes. JSON decoding restores the complete key, which is then saved and displayed. A format-2 cache containing that decoded key also passes `accept()` under the matching key fingerprint.

**Fix.** Check decoded string values before returning or saving a catalogue, and perform the same check when accepting a cached catalogue. Construct the redactor from credential headers alone.

### 4. Refresh can restore stale manual prices over newly available live prices

`gui/ProseDeck/MainWindow.xaml.cs:1553–1565, 1575–1584, 1610–1618, 1635–1642`

**Failing sequence.**

1. Start with a saved, unlisted OpenRouter model under company A, with inexpensive saved prices.
2. Choose company B without selecting a model.
3. Refresh. The new catalogue now lists A's saved model at higher prices.
4. The `waiting` branch returns without reconciling `_unlisted`.
5. Return to A. The old placeholder is inserted before the live entry and selected automatically. Its old prices populate the preset.

The same model ID now appears twice, and the cheaper stale entry can determine the reservation.

**Fix.** Reconcile `_unlisted` against every refreshed catalogue before handling the waiting-company branch. Remove the placeholder whenever its ID is listed, and deduplicate by ID with live entries taking precedence.

## Medium severity

### 5. The desktop catalogue survives a change of API key

`gui/ProseDeck/MainWindow.xaml.cs:1508, 1525, 1542–1545, 1519`  
`crates/deck-mix/src/provider.rs:120–130, 551–555, 577–582`

**Failing sequence.** Load OpenAI direct using key A from `keys.toml`. Replace it with key B while the app remains open. Switch providers and return to OpenAI. The app reuses A's in-memory catalogue without consulting the engine. Even an explicit refresh that fails leaves A's catalogue installed and its models classified as listed. A subsequent mix reads B from disk.

The Rust cache fingerprint protects the disk cache, but the desktop application bypasses that protection.

**Fix.** Revalidate authenticated catalogues through the engine on account activation. Invalidate the in-memory list when its credential changes or disappears, including after a failed refresh.

### 6. Cached entries bypass provider-specific eligibility checks

`crates/deck-mix/src/models.rs:88–96, 118–123, 271, 347–350`

**Failing sequence.** A format-2 Anthropic cache has the correct fingerprint, timestamp and positive prices, but a damaged entry contains `efforts: ["max"]`. `accept()` admits it. WPF finds no selectable effort and omits the field. `provider.rs:363` consequently sends `medium`, which the entry says is unsupported.

Likewise, a positively priced OpenRouter cache entry ending in `:free` or `-latest` passes validation despite the fresh-list exclusions.

**Fix.** Share provider-specific eligibility predicates between fresh parsing and cache acceptance. Reject cached entries violating the ID restrictions or Anthropic effort requirement.

### 7. Refresh can still silently restore the previous model when a company disappears

`gui/ProseDeck/MainWindow.xaml.cs:1554–1571, 1586–1596`

**Failing sequence.** Select company A's model, switch to a previously unused company B and leave its model blank. Refresh while B's last eligible model has been withdrawn or lost its price. The `models.Any(...)` condition fails, so the code restores A's saved model. Mix becomes available again without an explicit model choice.

There is a related failure when A exists only through an unlisted saved model. Refreshing while waiting on B rebuilds the company list exclusively from catalogue entries, making A unreachable.

**Fix.** Preserve the intentional empty selection independently of whether the company still has eligible models. Rebuild the complete company list, including any valid unlisted placeholder, before restoring the waiting state.

## Low severity

### 8. The desktop confirmation can still quote an incorrect price

`gui/ProseDeck/ModelCatalogue.cs:29, 38, 49`  
`gui/ProseDeck/MainWindow.xaml.cs:917–918, 1638–1639`

**Failing sequence.** A valid catalogue rate of $0.123456 per million appears as $0.12 in the picker and $0.1235 in the confirmation, while the preset sends $0.123456. A rate of $0.00004 appears as zero in both displays.

**Fix.** Use one invariant-culture formatter throughout the picker and confirmation, retaining up to the catalogue's six decimal places, as the CLI now does.

### 9. Dated Anthropic IDs still lose their built-in price outside the catalogue

`crates/deck-mix/src/models.rs:352–354`  
`crates/deck-core/src/preset.rs:243–254, 297–309, 426–428`

**Failing sequence.** The catalogue's own test case lists `claude-opus-5-20270101` using the undated model's built-in price. Supply that exact ID to a capped CLI mix without explicit prices. `with_defaults()` looks up the dated ID directly, finds nothing and fails validation. The same happens with an unlisted saved dated model in WPF when both price boxes are empty.

**Fix.** Move the eight-digit date normalization into `anthropic_list_price()` so catalogue construction and preset defaults share the same lookup.

Not clear: ordinary calls can exceed the spending cap, credential checks remain incomplete, and refresh can restore stale prices or the wrong model.