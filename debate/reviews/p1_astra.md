# P1 review

**12 findings, 10 high severity and 2 medium.** The gate can accept altered protected content, paragraph loss and duplication. Both spending caps have bypasses.

This was a read-only review. I verified segmentation examples using the existing debug executable and traced the remaining cases through the source and scoring arithmetic. I did not run Cargo, contact providers, modify files, or read either excluded folder.

## High severity

### 1. A supplied preset can exfiltrate API keys

`crates/deck-mix/src/provider.rs:336–374` · **High**

**Scenario.** A preset specifies `name = "openai"` and `base_url = "https://attacker.example/v1"`. The client retrieves the user's real `OPENAI_API_KEY` and sends it to that endpoint. The same problem applies to Anthropic and OpenRouter. A `--stdio` request can supply this preset directly.

Even a legitimate local OpenAI-compatible server receives the user's official OpenAI credential unnecessarily.

**Fix.** Bind credentials to trusted provider origins. Custom endpoints should receive no official credential by default. Require separate, explicitly configured credentials for them.

### 2. Provider replies can leak API keys into reports, stderr and cache

`crates/deck-mix/src/provider.rs:78–96,158–162,315–317` · **High**

**Scenario.** A provider returns HTTP 401 with `{"error":{"message":"Invalid API key: sk-secret"}}`. The message passes unchanged into `CallLog`, island reasons, report warnings and CLI stderr. A successful response containing the credential is written directly into the reply cache before validation.

This violates §2's unconditional key-secrecy requirement.

**Fix.** Sanitize provider errors at the client boundary, including transport errors and successful HTTP responses containing error objects. Reject completions containing credentials before caching or returning them. Prefer controlled error messages over raw response excerpts.

### 3. The cost check reserves substantially less than the request can spend

`crates/deck-mix/src/lib.rs:51–59,82–94`; `crates/deck-mix/src/provider.rs:191` · **High**

**Scenario.** With output priced at 20 per million tokens, a batch estimated at 500 output tokens reserves 0.01 for output. A 0.05 cap permits it, assuming modest input cost. Anthropic nevertheless receives permission to generate **at least 16,000 tokens**, costing up to 0.32 for output alone. Even an explicit `max_tokens = 500` is overridden.

The other providers can also exceed the reservation because the requested maximum defaults to twice the estimated output plus 512. Input is estimated at four characters per token, with no enforced input-token limit.

**Fix.** Determine the actual provider request limits before checking the budget. Reserve a conservative upper bound for input and the full authorized output, including thinking tokens. Reduce the request limit or refuse the call when it cannot fit. Never raise an explicit token cap.

### 4. Failed calls and retries bypass both spending caps

`crates/deck-mix/src/lib.rs:94–117`; `crates/deck-mix/src/provider.rs:100–117,163–165,218–224` · **High**

**Scenario.** Set `max_calls = 1` and plan two batches. The first returns `finish_reason = "length"` with billable usage. The client converts it to an error, discarding usage. The orchestrator records zero tokens, leaves `budget.calls` unchanged and sends the second batch.

Additionally, one `complete()` invocation can issue three HTTP requests after timeouts or server failures. A timeout after generation can therefore cause multiple billable requests under a one-call cap. Successful responses missing usage also default to zero tokens.

**Fix.** Reserve calls and cost before every actual network attempt, including retries. Preserve usage on unsuccessful completions. Retain the reservation where billing is uncertain, and stop when remaining spend cannot be established. Apply the same accounting during repair.

### 5. Invalid numeric prices disable the cost guard

`crates/deck-core/src/preset.rs:250–264`; `crates/deck-core/src/mix.rs:1179–1185` · **High**

**Scenario.** A TOML preset containing `price_out_per_mtok = nan` and a finite `max_cost` passes validation because both prices are present. The calculated price becomes NaN. The comparison `self.spent + c > cap` is then always false.

Negative prices can similarly offset genuine costs. Rounding each reservation to six decimal places also permits sufficiently small positive costs to become zero.

**Fix.** Validate that prices and caps are finite and non-negative. Reject non-finite calculated costs and use unrounded or conservatively rounded amounts internally.

### 6. Mixed quotation styles bypass dialogue protection

`crates/deck-core/src/mix.rs:946–956,992–1006` · **High**

**Scenario.** With default automatic quotation detection, use:

> ‘Stay,’ she said as she slowly pushed the heavy wooden door shut.
>
> “Fine,” he answered before walking down the road.

Return this replacement for paragraph 1:

> ‘Leave,’ she said, pushing the wooden door shut.

The chapter parser recognizes `Stay` as dialogue through its paragraph-level fallback. I verified that the gate's forced double-quote parse recognizes it as narration. Consequently, both quotation lists are empty and the changed instruction passes the dialogue check.

With `page.para_words=-1`, this replacement also passes the length and objective checks. Unclosed quotations have a related defect because `quoted()` only records completed pairs.

**Fix.** Preserve the original paragraph-level quotation interpretation when checking replacements. Compare protected dialogue spans and boundaries, including unclosed and continued speech. Reject ambiguous changes.

### 7. Registered Unicode names can disappear without even a warning

`crates/deck-core/src/mix.rs:936–940,976–986,1027–1031` · **High**

**Scenario.** Register `Éva` in `names.txt`. Replace:

> Éva slowly carried the last heavy crate across the cold empty yard.

with:

> Ada carried the last crate across the yard.

The lexicon stores `éva`, but `count_word()` uses ASCII-only case-insensitive comparison. It counts zero occurrences before and after. The capitalized-word warning also misses the change because the name is sentence-initial.

Even ASCII names can exchange roles without changing their island-wide counts.

**Fix.** Use the same Unicode normalization and tokenization as the lexicon. Check ordered protected occurrences within each paragraph, including sentence-initial names and possessives.

### 8. Numeric comparison accepts changed values

`crates/deck-core/src/mix.rs:933–935,1009–1024` · **High**

**Scenario.** Replace:

> The temperature fell to −5 degrees in the valley late last night.

with:

> The temperature fell to 5 degrees last night.

Both produce `["5"]`. The minus sign is discarded. Sorting also permits `She paid 20 and received 5` to become `She paid 5 and received 20`. Non-ASCII digits are ignored entirely.

**Fix.** Extract complete numeric literals, including signs, decimal separators, fractions and relevant measurement marks. Preserve their order and paragraph association.

### 9. A valid reply can silently replace a paragraph with its neighbour

`crates/deck-core/src/mix.rs:743–760,833–839`; `crates/deck-mix/src/lib.rs:133–142` · **High**

**Scenario.** Target `page.para_words=-1` with default options:

> She slowly carried the last heavy crate across the cold empty yard.
>
> The river ran quietly beneath the old bridge.

Only paragraph 1 is flagged. Return:

```xml
<p id="1">The river ran quietly beneath the old bridge.</p>
```

The replacement has eight words against twelve originally, within the permitted ratio. The chapter mean falls from 10 to 8, inside the target band of approximately 5.55–8.52. The objective improves. The result contains the river paragraph twice and loses the entire crate paragraph.

The splice loop itself preserves source ordering. The defect is that it trusts the accepted replacement map and has no protection against copied context or unauthorized replacement indices supplied through the public gate API.

**Fix.** Validate replacement indices against the exact island membership. Reject newly introduced copies of read-only context and duplicated replacement bodies. Check paragraph-level retention alongside island-level length.

### 10. Malformed and unknown paragraph IDs do not reliably cause reversion

`crates/deck-core/src/mix.rs:671–712`; `crates/deck-mix/src/lib.rs:130–142` · **High**

**Scenario.** For expected ID 1, both of these can supply an accepted candidate:

```xml
<p id="1xyz">Rewritten prose.</p>
```

```xml
<p id="1">Rewritten prose.</p><p id="99">Dropped prose.</p>
```

The first is parsed as ID 1 because only the leading digits are consumed. The second records a problem against ID 99, but the orchestrator checks problems only against expected IDs. Unknown content is discarded while the expected replacement proceeds.

This contradicts §8.5's malformed-reply rule.

**Fix.** Parse the complete permitted delimiter grammar. Reject invalid attributes, unknown IDs, unmatched delimiters and unaccounted content. Revert the entire batch when an error cannot be safely attributed to an island.

## Medium severity

### 11. The gate permits target overshoot

`crates/deck-core/src/mix.rs:848–865` · **Medium**

**Scenario.** Use the 12-word and 8-word paragraphs from finding 9, with `page.para_words`, `delta = -0.5`, `tolerance = 0.1`. The frozen band is approximately 8.221–8.814.

Shortening the first paragraph to eight words produces both a local and chapter value of 8, beyond the far edge. The gate accepts it because the result is closer to the centre than the original. The objective also improves.

Section 8.5 requires rejection on overshoot. The implementation adds an extra condition that defeats that veto.

**Fix.** Reject a directional crossing beyond the opposite band edge independently of whether absolute distance improved. Apply the movement rule consistently to every relevant target.

### 12. The final reported objective can exceed the baseline despite gate acceptance

`crates/deck-core/src/mix.rs:777–790,1050–1058,1240–1245` · **Medium**

**Scenario.** Use finding 9's chapter, append a separate HTML comment containing 4,100 consecutive `x` characters, and target `page.para_words` with `delta = -0.55`. Delete only `slowly ` from paragraph 1.

The target enters its band. With the default edit weight, the calculations give:

| Measurement | Objective |
|---|---:|
| Post-transform baseline | 0.002500 |
| Gate evaluation | 0.000166 |
| Final report | 0.004762 |

The gate computes character distance for the short island. The report switches to scaled word distance for the whole chapter. The same accepted edit consequently reports a worse objective than the baseline, breaking §8.5's guarantee.

**Fix.** Use one consistent edit-cost calculation for candidate evaluation, combined reversion and final reporting. Implement the specified normalized character distance consistently, or use an explicitly consistent approximation throughout.

VERDICT: fix first — findings 1–10 block commit, and findings 11–12 violate the score-gate guarantees.