### Findings (by severity)

#### High

**1. JSON-escaped API keys bypass the catalogue leak check, and cached lists are not checked for the active key**
- **File:** [provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L256-L259), [models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L116-L122)
- **Failing sequence:**
  1. An authenticated `GET /v1/models` response from Anthropic or OpenAI returns HTTP 200 with the submitted API key echoed inside a JSON string using any standard JSON escape (e.g. `\u0073k-ant-...` in `display_name` or `id`).
  2. `get_json` runs `redactor.leaks(&text)` on the raw JSON body ([provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L256)) *before* `serde_json::from_str(&text)` ([provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L259)), so the escaped key is missed.
  3. `serde_json::from_str` decodes the escape into the literal plaintext API key, which `anthropic_models` / `openai_models` copies into `ModelEntry.name` (or `id`), `save()` writes unescaped into `~/.prosedeck/cache/models/<provider>.json`, `deck models` prints to stdout, and the WPF app displays (and writes to `gui.json` if selected as an `id`).
  4. Independently, `accept()` ([models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L116-L122)) does not check cached text against the active `key`, so any contaminated cache file matching `format` and `key_mark` is loaded and served.
- **Fix:** In `get_json`, parse `let v: Value = serde_json::from_str(&text)...?;` and check `redactor.leaks` against all decoded `Value::String` values (or against `serde_json::to_string(&v)`, which emits canonical unescaped ASCII) as well as raw `&text`. In `models::accept`, when `key` is `Some(k)` with `k.len() >= 8`, reject the cached list if `k` appears in the serialized/decoded `ModelList`.

---

#### Medium

**2. `get_json` puts the `anthropic-version` header (`"2023-06-01"`) into `Redactor`, treating a date string as an API key**
- **File:** [provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L176-L178), [provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L244), [models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L206)
- **Failing sequence:**
  1. `models::fetch` calls `get_json(ANTHROPIC_MODELS, &[("x-api-key", key), ("anthropic-version", "2023-06-01")])`.
  2. [provider.rs](file:///C:/ProseStylist/crates/deck-mix/src/provider.rs#L244) puts every header value into `Redactor`, including `"2023-06-01"` (length 10, which passes `k.len() >= 8` in `Redactor::leaks`).
  3. If Anthropic's `/v1/models` body contains `"2023-06-01"` anywhere (for example in a model's `created_at` or metadata date — or if `anthropic-version` is ever bumped to a date that matches a model release date), `redactor.leaks(&text)` fires a false positive and discards the valid catalogue with `"the model list contained an API key; discarded"`. Likewise, HTTP errors mentioning the version date have `"2023-06-01"` redacted to `[redacted]`.
- **Fix:** Pass secret values separately to `get_json`, or populate `Redactor` only from credential headers (`x-api-key` and `Authorization`, matched case-insensitively).

**3. Refreshing while a company has no model chosen drops an unlisted saved model's company or leaves a stale duplicate unlisted entry**
- **File:** [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1554-L1563), [MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1611-L1617)
- **Failing sequences:**
  1. *Unlisted company disappears:* On OpenRouter, start with a saved unlisted model from a company absent from the catalogue (e.g. `custom/my-model`, so `_unlisted.Company == "custom"`). Switch `CompanyBox` to a company with no entry in `CompanyModels` (e.g. `Mistral`), leaving `SelectedModel == null`, then click **Refresh**. `ShowModels()` enters the `waiting` early return and replaces `CompanyBox.ItemsSource` with `models.Select(m => m.Company).Distinct().ToList()` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1558)), removing `"custom"` so the saved unlisted model can no longer be reached.
  2. *Duplicate stale unlisted model:* Start on OpenRouter with a saved model (e.g. `openai/new-model`) that was missing from the cached list (`_unlisted` holds `"openai/new-model (not in the list)"` with old/blank prices). Switch `CompanyBox` to `Mistral` (`SelectedModel == null`) and click **Refresh**; the new catalogue now includes `openai/new-model` with live prices. Because the `waiting` branch returns early without reconciling `_unlisted`, switching `CompanyBox` back to `OpenAI` runs `CompanyBox_SelectionChanged` ([MainWindow.xaml.cs](file:///C:/ProseStylist/gui/ProseDeck/MainWindow.xaml.cs#L1611)), which prepends the stale `_unlisted` ahead of the live model — creating a duplicate in `ModelBox` and auto-selecting the stale unlisted entry (via index 0 / `ReferenceEquals(m, _unlisted)`) instead of the freshly listed one.
- **Fix:** In the `waiting` branch of `ShowModels()`, clear `_unlisted` if the refreshed `models` now contains `_unlisted.Id`, otherwise include `_unlisted.Company` in `CompanyBox.ItemsSource` (and if `_unlisted.Company == waiting`, prepend `_unlisted` to `ModelBox.ItemsSource`).

---

#### Low

**4. Long-prompt price tiers above 100,000 tokens are never shown in the desktop app**
- **File:** [ModelCatalogue.cs](file:///C:/ProseStylist/gui/ProseDeck/ModelCatalogue.cs#L42-L43), [models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L31-L32), [models.rs](file:///C:/ProseStylist/crates/deck-mix/src/models.rs#L286-L290)
- **Failing sequence:**
  1. In `models.rs`, overrides with `min_prompt_tokens < 100_000` are folded into `price_in`/`price_out` without setting `dearer_over`; only tiers with `min_prompt_tokens >= 100_000` (such as 128k, 200k, 272k) set `dearer_over` so they are noted.
  2. `ModelChoice.Details` still carries Round 1's `if (DearerOver is { } d && d <= 100_000)` guard ([ModelCatalogue.cs](file:///C:/ProseStylist/gui/ProseDeck/ModelCatalogue.cs#L43)), so every threshold above 100,000 is silently hidden and the note can only ever appear for the single exact value `100_000`.
- **Fix:** Remove `&& d <= 100_000` on [ModelCatalogue.cs](file:///C:/ProseStylist/gui/ProseDeck/ModelCatalogue.cs#L43) (and update the comment above it) so every `DearerOver` emitted by the engine is shown in `Details`.

Not clear: JSON-escaped API keys bypass the catalogue leak check and cached lists are not checked for keys, `anthropic-version` is misclassified as a secret in `get_json`, and the `waiting` refresh path breaks `_unlisted` model handling.
