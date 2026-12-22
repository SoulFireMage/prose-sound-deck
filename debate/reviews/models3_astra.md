## High severity

### 1. OpenRouter can still charge for a run priced at zero

`crates/deck-mix/src/provider.rs:309–311, 580`  
`gui/ProseDeck/MainWindow.xaml.cs:829–830, 917–918`

**Failing sequence.** Run an uncapped OpenRouter mix with a paid model and explicit `--price-in 0 --price-out 0`. The estimate is zero. The `.filter(|(i, o)| i + o > 0.0)` removes the entire price ceiling, so OpenRouter can route to a paid host. The desktop permits the same combination for an unlisted model and quotes $0.00 in the confirmation.

**Fix.** Preserve an explicitly supplied zero pair in `max_price`, or reject that combination before sending. [OpenRouter’s price-routing rules](https://openrouter.ai/docs/guides/routing/provider-selection#max-price) support specifying maximum acceptable token prices.

## Medium severity

### 2. Anthropic charges are overstated for unbilled refusals

`crates/deck-mix/src/provider.rs:399–408, 430–445`

**Failing sequence.** Run an uncapped mix with Opus 5.5. It declines before producing output in an unbilled category, and Opus 4.8 answers. With 20,000 input tokens on each attempt and 1,000 output tokens on the second, the engine reports $0.205. The actual charge is $0.125.

The code deliberately counts the first attempt even when Anthropic did not bill it. This also consumes the spending allowance on capped runs following an unbilled refusal.

**Fix.** Inspect the refusal category and whether output was generated. For intermediate attempts, use the following fallback block’s `trigger.category`. Exclude unbilled attempts from spending. [Anthropic’s billing example](https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback/pricing) and [iteration accounting rules](https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback/server-side-fallback/pricing) establish this distinction.

### 3. A single fallback iteration is priced as the requested model

`crates/deck-mix/src/provider.rs:435–446`  
`crates/deck-mix/src/lib.rs:161`

**Failing sequence.** Run an uncapped Opus 5.5 mix that falls back to Opus 4.8. Repeat the identical request within an hour with the reply cache disabled. Anthropic’s sticky routing can send it straight to Opus 4.8, returning one `fallback_message` iteration. The `all.len() > 1` condition fails, so the engine applies Opus 5.5’s $4/$20 rates instead of Opus 4.8’s $5/$25.

**Fix.** Price a single `fallback_message` using its actual model ID too. [Anthropic documents this exact response shape](https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback/server-side-fallback/responses).

### 4. The previous key’s catalogue remains usable during account revalidation

`gui/ProseDeck/MainWindow.xaml.cs:824, 1527–1539, 1544–1553, 1560`

**Failing sequence.**

1. Load OpenAI direct with key A.
2. Switch to OpenRouter, replace A with key B in `keys.toml`, then return to OpenAI direct.
3. While B’s catalogue is loading, select a model available only to A and click Mix.
4. The previous catalogue still makes `Listed(model)` true, so the loading guard permits the run. The engine uses B.

There is also a persistent version of this race. Switch away during an outstanding refresh for A, change keys and return before it completes. `_catalogueLoading.Add(provider)` rejects the new lookup, and A’s eventual response becomes the displayed catalogue.

**Fix.** Invalidate direct-account catalogues immediately on activation, block runs pending validation, and use a request generation number to discard superseded responses.

### 5. The picker offers models that cannot accept even the smallest automatic output allowance

`crates/deck-mix/src/models.rs:300–305, 336–349`  
`crates/deck-mix/src/lib.rs:83–91`

**Failing sequence.** Select **Amazon → Nova Micro 1.0** through OpenRouter and mix a short passage. The model passes the `max_tokens` capability check. The engine requests at least 6,144 output tokens, before adding anything for the rewrite. Its sole endpoint supports only 5,120.

[OpenRouter’s Nova Micro listing](https://openrouter.ai/amazon/nova-micro-v1) confirms the limit, and its [routing rules](https://openrouter.ai/docs/guides/routing/provider-selection#default-routing) require an endpoint capable of the requested response length.

**Fix.** Carry the catalogue’s `max_completion_tokens` through to the run and clamp the automatic allowance before both reservation and submission. Reject a batch that cannot fit.

### 6. OpenAI direct loses valid models through OpenRouter’s parameter filter

`crates/deck-mix/src/models.rs:231–234, 300–303, 393–404`  
`crates/deck-mix/src/provider.rs:299–301`

**Failing sequence.** Use an OpenAI key with access to `gpt-5-mini` and refresh OpenAI direct. The [current OpenRouter catalogue](https://openrouter.ai/api/v1/models) lists its prices and `max_completion_tokens`, but omits `max_tokens`. The shared filter removes it before the direct-account intersection. Consequently GPT-5 mini is unavailable in the picker, although [OpenAI supports it on Chat Completions](https://developers.openai.com/api/docs/models/gpt-5-mini) and the direct client already sends the correct parameter.

**Fix.** Separate catalogue price extraction from route-specific parameter eligibility. Accept `max_completion_tokens` for direct OpenAI models.

## Low severity

### 7. Returning to an unlisted model can discard prices just saved by Estimate

`gui/ProseDeck/MainWindow.xaml.cs:1580–1581, 1605–1624, 1633–1634, 1693–1696`

**Failing sequence.** Start with an unlisted saved OpenRouter model whose price boxes are empty. Enter both prices and click Estimate. Choose a previously unused company, leave its model blank, then return to the original company. The old `_unlisted` object still holds empty prices. Selection removes the newly saved prices from `_settings.Prices`, and `ShowModel()` restores the empty boxes.

**Fix.** Update the unlisted entry when saving its prices, or retrieve the matching saved prices by model ID when restoring the selection.

---

Static review only. I read the complete diff, all eleven changed files and both previous reviews. I ran no commands and changed nothing.

Not clear: OpenRouter can bypass explicit zero prices, Anthropic fallback accounting is inaccurate, and account switching and catalogue eligibility still have user-visible defects.