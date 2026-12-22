### Findings (ordered by severity)

#### 1. [High] Stale saved prices from a previous version are attached to the default model, under-reserving and bypassing `Max cost`
- **File:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1538-L1554)
- **Failing sequence:**
  1. A user upgrading from the previous version has `gui.json` with a blank or non-`company/model` OpenRouter entry (e.g. `"Models": { "openrouter": "gpt-4o" }` or `""`) and old prices (`"Prices": { "openrouter": ["0.05", "0.10"] }`).
  2. On startup or switching to OpenRouter—before `LoadModels` finishes, or persistently when OpenRouter cannot be reached—`models` is empty. Line 1542 discards the saved `id` and replaces it with `"z-ai/glm-5.4"`, but line 1551 still reads `_settings.Prices["openrouter"]` and attaches `$0.05 / $0.10` to `"z-ai/glm-5.4"` (real price `$1.40 / $4.40`).
  3. Clicking **Estimate** or **Mix** sends `$0.05 / $0.10` to the engine, reserving ~30–40× too little against `Max cost`, and `SaveSettings()` persists those wrong prices onto `"z-ai/glm-5.4"`. The same occurs on Anthropic if `Models["anthropic"]` is blank while `Prices["anthropic"]` has an entry: because [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L835-L836) now sends prices for Anthropic too, stale saved prices override `anthropic_list_price` in the engine.
  4. Additionally, `id` is never trimmed (leading/trailing spaces in `gui.json` fail `m.Id == id` and send an untrimmed id), and edge slashes like `"/foo"` or `"foo/"` pass `id.Contains('/')`—`"/foo"` adds an empty `""` entry to `CompanyBox`.
- **Fix:** Trim `id`, require non-empty segments on both sides of `'/'` for OpenRouter (`id.IndexOf('/') is > 0 and var s && s < id.Length - 1`), track `var defaulted = ...` when falling back to a default id, and only load `Saved(i)` when `!defaulted`.

---

#### 2. [High] Modal confirmation dialog can send different prices or effort than the user confirmed (WPF message-loop re-entrancy)
- **File:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L898-L935) and [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1520-L1532)
- **Failing sequence:**
  1. User starts a mix while `LoadModels` (initial load or **Refresh**) is in flight—for example with saved prices from an earlier run, or after typing prices into `PriceInBox`/`PriceOutBox` for an unpriced/unlisted model.
  2. `Mix_Click` calls `Preset(out var problem)` only for validation (discarding the `JsonObject`), then opens the confirmation `MessageBox` via `Ask(...)` showing the current rate.
  3. `MessageBox.Show` runs a nested WPF dispatcher loop. While the dialog is open, `LoadModels` completes on the UI thread and calls `ShowModels()` → `ShowModel()`, overwriting `PriceInBox.Text`, `PriceOutBox.Text`, and `EffortBox.SelectedItem` (or wiping user-typed prices for an unpriced model back to empty).
  4. The user clicks **OK** on the old quote; `DoMix(dryRun: false)` calls `Preset()` a second time and sends the newly overwritten prices/effort (or fails/runs unpriced) rather than what was confirmed.
- **Fix:** Build `var preset = Preset(out var problem);` once in `Mix_Click` before any `Ask(...)` prompt and pass that exact `preset` into `DoMix`; also defer `ShowModels()` in `LoadModels` while `_modal > 0` (matching the existing `_previewAgain` handling in `Modal()`).

---

#### 3. [High] Zero-price cap refusal and missing-price checks are still skipped for Anthropic
- **File:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L824-L836) and [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L905)
- **Failing sequence:** `Preset()` now sends `price_in_per_mtok` and `price_out_per_mtok` for Anthropic too, and `ShowModel()` shows the price boxes whenever an Anthropic model is unpriced or unlisted, but lines 824, 826, and 905 still bypass checks when `ProviderName == "anthropic"`:
  1. **Zero-price cap:** Select an unpriced or offline Anthropic model, enter `0` and `0` in `PriceInBox`/`PriceOutBox` with `Max cost = 0.50`. Line 826 skips the check: **Estimate** succeeds reporting `roughly $0.000` (overriding any built-in list price), and **Mix** confirms `"The model costs $0.00 in and $0.00 out ... capped at $0.50"`, saves `["0", "0"]`, and starts the run before failing in `Budget::check`.
  2. **Unpriced Anthropic model, blank boxes:** Select an Anthropic model listed without prices (`listed && !m.Priced`, e.g. a new model not yet in `anthropic_list_price` or OpenRouter) and leave prices empty. With `Max cost` empty, line 905 sets `priced = true`, omitting the `"No prices are set"` warning; with `Max cost = 0.50`, line 824 lets it through to confirmation before failing in `Preset::validate`.
  3. **Half-entered prices:** Enter only `PriceInBox` (leaving `PriceOutBox` empty) on Anthropic. `Preset()` sends only `price_in_per_mtok`, which causes [preset.rs](file:///C:/ProseStylist/crates/deck-core/src/preset.rs#L287) (`with_defaults`) to skip inferring built-in prices (it only infers when both are `None`), failing in the engine after confirmation.
- **Fix:** Remove `ProviderName != "anthropic"` from the `zin == 0 && zout == 0` refusal on line 826; reject partially entered prices (one filled, one blank) for all providers; and treat an Anthropic model as unpriced in lines 824 and 905 whenever the loaded catalogue shows `!m.Priced` and the boxes are empty.

---

#### 4. [Medium] Price input boxes flash/stay open for the entire duration of initial model-list loading (WPF call-order bug)
- **File:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1511-L1532) and [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1606)
- **Failing sequence:**
  1. On startup (`ApplySettings` → `ProviderBox_SelectionChanged`) or the first switch to an uncached account, line 1514 calls `ShowModels()` *before* line 1515 calls `LoadModels(...)`.
  2. Inside `ShowModel()`, `_catalogueLoading.Contains(ProviderName)` is still `false` and `listed` is `false`, so `ask` (line 1606) is `true` and sets `PriceLabel.Visibility = PriceRow.Visibility = Visibility.Visible`.
  3. Line 1515 then starts `LoadModels`, which adds `ProviderName` to `_catalogueLoading` and calls only `ShowListInfo()`, never `ShowModel()`. The price boxes therefore remain visible and editable for the entire network fetch, defeating `&& !_catalogueLoading.Contains(ProviderName)`.
- **Fix:** In `LoadModels`, call `ShowModel()` alongside `ShowListInfo()` right after `_catalogueLoading.Add(provider)` (when `ProviderName == provider`), or register the loading state before calling `ShowModels()`.

---

#### 5. [Medium] Anthropic/OpenAI cache stamps `now()` on older OpenRouter prices (up to 48h stale cache, false date in UI) and hides OpenRouter errors for OpenAI
- **File:** [models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L143-L174)
- **Failing sequence:**
  1. **48-hour staleness:** OpenRouter is fetched at `T` (yesterday 10:00) and cached in `openrouter.json`. At `T + 23h` (today 09:00), `deck models --provider openai` (or `anthropic`) runs `fetch()`, hits the 23h-old `openrouter.json` (`note: None`), and saves `openai.json` with `fetched_at: T + 23h`. The app shows `"Prices from today at 09:00"` and keeps those prices cached until `T + 47h`.
  2. **Stale fallback stamped as today:** If `openrouter.json` is days old and OpenRouter fails during `--refresh` on Anthropic/OpenAI, `list(Openrouter, true)` returns the old list with `note`, yet `fetch()` stamps `fetched_at: t` (today). The UI displays `"Prices from today at HH:MM: could not refresh..."`, hiding how old the prices actually are.
  3. **Swallowed error on OpenAI:** If no `openrouter.json` exists and OpenRouter is unreachable while OpenAI succeeds, `priced` is empty, `openai_models` returns `[]`, and `done()` discards `note` and returns `Err("the provider's list held no usable models")` instead of the OpenRouter network error.
- **Fix:** Record `fetched_at: t.min(or_list.fetched_at)` when prices come from OpenRouter; for `ProviderKind::Openai`, return `Err(e)` directly when `list(ProviderKind::Openrouter, refresh)` fails.

---

#### 6. [Medium] Dated Anthropic model IDs miss built-in `anthropic_list_price`
- **File:** [models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L294-L296)
- **Failing sequence:**
  1. `anthropic_models` strips an 8-digit `-YYYYMMDD` date suffix into `undated` on line 294 to match OpenRouter, but line 296 calls `anthropic_list_price(id)` instead of `undated`.
  2. For a dated Anthropic id whose base model is in `anthropic_list_price` (e.g. `claude-opus-5-5-20261201`), `anthropic_list_price(id)` returns `None`: if OpenRouter is unreachable the model loses its built-in price (`None`), and if OpenRouter is reachable OpenRouter's price takes precedence over Anthropic's own list price (contrary to the test at line 506).
- **Fix:** Use `anthropic_list_price(id).or_else(|| anthropic_list_price(undated)).or_else(|| twin.and_then(...))`.

---

#### 7. [Medium] Odd provider data and corrupt cache files can silently underprice, emit `null` prices, or crash catalogue loading
- **Files:** [models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L84-L87), [models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L179-L183), [models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L246-L249); [ModelCatalogue.cs](file:///C:/ProseStylist/gui/ProseDeck/ModelCatalogue.cs#L105-L116)
- **Failing sequences:**
  1. **Unknown override price ignored ([models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L247)):** If a time-of-day override has a non-null negative or unparseable price (e.g. `"prompt": "-1"`), `per_million(&o["prompt"])` returns `None` and `.unwrap_or(price_in)` silently keeps the lower base price instead of rejecting the model.
  2. **Overflow serialized as `null` ([models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L182)):** A huge finite price string such as `"1e300"` passes `p.is_finite() && p >= 0.0`, overflows `(p * 1e12).round() / 1e6` to `f64::INFINITY`, passes `price_in <= 0.0 && price_out <= 0.0`, and is serialized by `serde_json` as `null` (a half-priced entry).
  3. **Unvalidated cache entries ([models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L84-L87)):** `load()` does not validate `note`, `fetched_at`, `id`, or prices. A corrupt cache with `price_in: 0, price_out: 0` is treated as `m.Priced == true`, so `MainWindow` hides the price boxes while populating them with `0`—locking the user out of fixing `Preset()`'s zero-price refusal; negative prices break `TryNum`; and `fetched_at > 253402300799` makes [ModelCatalogue.cs](file:///C:/ProseStylist/gui/ProseDeck/ModelCatalogue.cs#L105) throw `ArgumentOutOfRangeException`.
  4. **`u64` → `long` crash ([ModelCatalogue.cs](file:///C:/ProseStylist/gui/ProseDeck/ModelCatalogue.cs#L113-L115)):** `context` and `dearer_over` are `u64` in Rust (`models.rs:42,46`). Any provider value `> i64::MAX` passes Rust and throws `InvalidOperationException` on `GetValue<long>()`, failing the entire catalogue load.
- **Fix:** In `per_million`, compute `let m = (p * 1e12).round() / 1e6;` and check `m.is_finite() && m >= 0.0`; in `overrides`, return `None` if a non-null `prompt` or `completion` fails `per_million`; in `load()`, reject caches with `note.is_some()`, `fetched_at > 253402300799`, empty `id`, negative/non-finite prices, or both prices `0.0`; and read `context`/`dearer_over` as `i64` (or `ulong` in `ModelCatalogue.cs`).

---

#### 8. [Medium] Refresh snaps `CompanyBox`/`ModelBox` back to the previous model, and unlisted OpenRouter models vanish on company switch
- **File:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1535-L1585)
- **Failing sequences:**
  1. On OpenRouter with `Z.ai` / `GLM 5.4` selected, user changes `CompanyBox` to a new company (`OpenAI`, leaving `ModelBox` unselected at `"Choose a model."`) and clicks **Refresh** (or an in-flight load finishes). `ShowModels()` reads `_settings.Models["openrouter"]` (still `"z-ai/glm-5.4"`) and snaps `CompanyBox` back to `Z.ai` and `ModelBox` to `GLM 5.4`.
  2. With a saved unlisted OpenRouter model from a previous version (e.g. `"custom/my-model"`), `ShowModels()` adds `"custom"` to `CompanyBox`, but switching to another company and back to `"custom"` runs `CompanyBox_SelectionChanged`, which only filters `_catalogues["openrouter"].Models`—leaving `ModelBox` completely empty and dropping the saved model.
- **Fix:** When refreshing the same provider with a company already chosen and `SelectedModel == null`, keep that company selected in `ShowModels()`; in `CompanyBox_SelectionChanged`, prepend the saved unlisted `ModelChoice` when its company matches.

---

#### 9. [Low] Anthropic model supporting only `xhigh`/`max` (or no named levels) sends unsupported `"medium"`
- **Files:** [models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L310), [MainWindow.xaml](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml#L258-L262), [provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L373)
- **Failing sequence:** If Anthropic lists a model with `capabilities.effort.supported == true` whose supported levels exclude `"low"`, `"medium"`, and `"high"` (e.g. only `"xhigh"`/`"max"`, or none of the five keys), `anthropic_models` still emits it. `EffortBox` only contains `low`/`medium`/`high`, so `ShowModel()` sets `SelectedItem = null`, `Preset()` omits `"effort"`, and `provider.rs:373` sends `"output_config": {"effort": "medium"}`—an effort level the model explicitly reported as unsupported.
- **Fix:** Either add `xhigh`/`max` items (or populate `EffortBox` from `m.Efforts`) and filter out Anthropic models with empty `efforts` in `anthropic_models`, or only list Anthropic models that support at least one effort level the app/engine can send.

---

#### 10. [Low] `README.md` claims do not match the code
- **File:** [README.md](file:///C:/ProseStylist/README.md#L251) and [README.md](file:///C:/ProseStylist/README.md#L324)
- **Mismatches:**
  1. [README.md](file:///C:/ProseStylist/README.md#L251) states *"Listed: text models on the chat endpoint, with a known price and a reply-length limit (the cost cap relies on it)."* In the code, `anthropic_models` ([models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L296-L306)) lists Anthropic models with **no known price** (`price_in: None, price_out: None`, printed as `?` / `price not listed`).
  2. On the same line, `openrouter_model` ([models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L230-L231)) admits models whose `supported_parameters` contains only `max_completion_tokens` (without `max_tokens`), whereas `OpenAiCompatible::complete` ([provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L288)) always sends `max_tokens` to OpenRouter (only sending `max_completion_tokens` when `self.official` is true for `api.openai.com`).
  3. [README.md](file:///C:/ProseStylist/README.md#L324) states *"A cap with both prices at 0 is refused, since it could not limit anything"*, which is not enforced in the app for Anthropic (Finding 3).
- **Fix:** Clarify in `README.md` that direct Anthropic models without a known price are still listed so the user can enter prices; align `models.rs:230` and `provider.rs:288` on `max_tokens` for OpenRouter; and apply Finding 3 so zero-price caps are refused on Anthropic as well.

Not clear: stale previous-version prices can attach to a defaulted model and bypass `Max cost`, `LoadModels` can mutate prices/effort during the cost confirmation dialog, and Anthropic still bypasses the app's zero-price and missing-price cap checks.
