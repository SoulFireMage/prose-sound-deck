### Round 2 fix check

- **OpenRouter `provider.max_price`:** Works (`provider.rs:309–311, 580`).
- **Anthropic fallback / `usage.iterations`:** Capped runs disable fallback (`provider.rs:377`, `lib.rs:317, 497`) and known multi-attempt models sum tokens and costs (`provider.rs:433–448`), but the unknown-cost fallback path does not produce an unknown cost (**Defect 1**).
- **Key checks:** Works — `get_json` redacts credential headers only and checks re-serialized decoded JSON (`provider.rs:243–244, 256–261`), and `accept` checks saved lists against the active key (`models.rs:130`).
- **Direct account revalidation:** Re-fetches on switch and drops the in-memory list on error (`MainWindow.xaml.cs:1528, 1546`), but leaves the previous key's list usable while revalidation is in flight (**Defect 2**).
- **Saved list ID and effort rules:** Works (`models.rs:97–106, 128, 196`).
- **Waiting state & `_unlisted` reconciliation:** Works across refresh and disappearing companies (`MainWindow.xaml.cs:1558–1592`), though returning to an unlisted model via the company picker wipes its saved prices (**Defect 3**).
- **Price formatting, dated Anthropic IDs, long-prompt note:** Works (`ModelCatalogue.cs:28, 37, 47`, `MainWindow.xaml.cs:918, 1630–1631`, `cmds.rs:1089–1093`, `preset.rs:242–261`).

---

### Findings (by severity)

#### Medium

**1. Unpriceable Anthropic fallback attempts report a single-attempt reservation as the actual cost instead of unknown**
- **Files:** [provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L399-L448), [lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L119-L169), [mix.rs](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L2430-L2446)
- **Failing sequence:**
  1. Run an uncapped Anthropic mix or review (`max_cost` unset) on a fallback-capable model (e.g. `claude-sonnet-5-6`); `Preset::with_defaults()` populates `price_in_per_mtok` and `price_out_per_mtok` from the built-in list.
  2. Anthropic triggers server-side fallback and returns `usage.iterations` with two attempts where one attempt's `model` is not in the hardcoded `anthropic_list_price` table (e.g. a newly added fallback model).
  3. `anthropic_usage()` ([provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L439)) returns `(None, None)`, so `Anthropic::complete()` ([provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L419-L426)) returns `Completion { in_tokens: 0, out_tokens: 0, usage_known: false, cost: None, .. }` (or `Billed::Unknown` on refusal/truncation at [provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L400-L403)).
  4. In `call()` ([lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L155) and [lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L129)), `!c.usage_known` / `Billed::Unknown` substitutes `reservation` (`plan.price_exact(reserve_in, max_tokens)` at [lib.rs](file:///C:/ProseStylist/crates/deck-mix/src/lib.rs#L119)), which is `Some(...)` because the primary model has built-in prices, and stores that single-attempt primary-model upper bound in `CallLog.cost`.
  5. `Plan::actual_usage()` ([mix.rs](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L2441)) sums `c.cost` and reports that fabricated single-attempt reservation as `actual.cost` (with `0 in / 0 out` tokens and no warning) instead of `None` (unknown).
- **Fix:** Distinguish budget accounting from reported actual cost when a billed multi-attempt call cannot be priced: add a `usage_known` (or `cost_unknown`) flag to `CallLog` (or a distinct cost state), keep adding `reservation` to `budget.spent` when enforcing a cap, and leave `CallLog.cost = None` with `Plan::actual_usage()` ([mix.rs](file:///C:/ProseStylist/crates/deck-core/src/mix.rs#L2441)) yielding `None` instead of falling back to `self.price(0, 0)` when a billed call's cost/usage is unknown.

**2. Mix and Estimate bypass the loading guard while a direct account's key revalidation or a Refresh is in flight**
- **File:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L824), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1528-L1551)
- **Failing sequence:**
  1. Load OpenAI direct (or Anthropic direct) with key A so `_catalogues[provider]` is populated in memory.
  2. Replace key A with key B (or remove the key) in `keys.toml`, switch **Account** to OpenRouter, and switch back to OpenAI direct.
  3. `ProviderBox_SelectionChanged` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1528-L1529)) starts `LoadModels(provider, refresh: false)` (which misses the disk cache and fetches over the network) and immediately calls `ShowModels()`, which still reads key A's stale `_catalogues[provider]` so `Listed(model)` is `true`.
  4. Click **Mix** (or **Estimate**) while `"Getting the model list…"` is still running (the same happens right after clicking **Refresh** on any account).
  5. `Preset()` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L824)) only blocks when `_catalogueLoading.Contains(ProviderName) && !Listed(model)`, so it lets the run proceed with key A's stale catalogue. `Mix_Click` then opens the confirmation dialog (`_modal++`), pausing `LoadModels` in `while (_modal > 0)` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1541)) even if the engine already rejected the key or returned updated prices.
- **Fix:** In `Preset()` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L824)), check `if (_catalogueLoading.Contains(ProviderName))` without `&& !Listed(model)` so Mix and Estimate always wait for an in-flight refresh or direct-account key check to complete.

---

#### Low

**3. Browsing another company and returning to an unlisted saved model erases its saved manual prices**
- **File:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1576-L1577), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1609-L1622)
- **Failing sequence:**
  1. On OpenRouter, have an unlisted saved model (e.g. `custom/my-model`) with saved manual prices in `_settings.Prices["openrouter"]`.
  2. Select another company in **Company** without picking a model, then select `custom` again.
  3. `CompanyBox_SelectionChanged` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1609-L1610)) sets `ModelBox.SelectedItem = _unlisted` while `_fillingModels` is `false`, firing `ModelBox_SelectionChanged` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1614-L1622)).
  4. Line 1620 unconditionally runs `_settings.Prices.Remove(ProviderName)` even though the selected model ID did not change.
  5. Switch **Account** away and back to OpenRouter (or browse another company and click **Refresh**). `ShowModels()` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1576)) finds no entry in `_settings.Prices["openrouter"]` and clears the model's saved prices.
- **Fix:** In `ModelBox_SelectionChanged` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1617-L1620)), only remove `_settings.Prices[ProviderName]` when the model ID actually changed:
  ```csharp
  if (_settings.Models.GetValueOrDefault(ProviderName) != m.Id) _settings.Prices.Remove(ProviderName);
  _settings.Models[ProviderName] = m.Id;
  ```

Not clear: unpriceable Anthropic fallback iterations report the primary model's single-attempt reservation instead of unknown cost, and Mix/Estimate can run against a stale in-memory catalogue while direct-account key revalidation or Refresh is in flight.
