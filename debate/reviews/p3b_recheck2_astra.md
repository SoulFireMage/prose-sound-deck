# P3b — second re-check

**Verdict: I would still hold the commit for one manuscript-protection issue.** The original transform-selection, ordinary CLI pricing, curve-target reporting and repair-recovery defects are fixed. Several narrower problems remain, including some newly introduced validation edge cases.

I read both re-checks, the relevant Rust source, regression tests and README. This was a static, read-only review. I ran no commands or tests and opened nothing under the excluded directories.

## Verification of the nine fixes

| # | Verdict | Assessment |
|---|---|---|
| 1 | **Partial** | Ordinary chapter, patch-file and output collisions are correctly rejected. Existing parent resolution, Windows case folding and exclusive temporary creation are implemented. Hard links, other input files and rename failure remain unhandled. |
| 2 | **Complete** | `validate()` compares the complete `(id, rule, edits)` sequence. Selection, wildcard expansion and `all_rules` use the rebuilt manifest. The previously demonstrated rule substitution is closed. |
| 3 | **Correct for the reported case** | Defaults are resolved for the selected provider/model before individual price overrides. Fully inferred prices survive serialization. Mixed explicit/inferred prices still lose provenance on subsequent reuse. |
| 4 | **Mostly complete** | Island existence, paragraph numbers, exact spans, expected text, supplied separators and score bounds are checked. Whole-paragraph placement is enforced. Missing lengths and unchecked arithmetic leave gaps. |
| 5 | **Mostly complete** | Per-paragraph framing now agrees with `Plan::framed()` for generated patches. Review and apply share `score_spliced()`, and apply uses its framed report for target status. A separate edit-cost discrepancy remains. |
| 6 | **Complete as specified** | `rule_edits()` compares sorted original-coordinate positions and before/after strings across the two runs. Equal-count changes are now detectable. |
| 7 | **Complete** | Repairs reach `call()` after a stop, cache lookup precedes spending checks, and individually viable repairs enter the pool. Provenance survives judge re-gating. |
| 8 | **Complete** | Retained statistics have empty `chapter_medians`. Chapter lists, correlations and unrelated signals are removed. |
| 9 | **Substantially complete** | Both execution modes compare unrounded spending, unsent judge calls no longer duplicate stop warnings, unread wording is accurate, dry-run usage agrees, and fate documentation is updated. Minor wording and accounting issues remain. |

## Remaining problems, ranked by severity

### High — commit blocker

#### 1. A report can still overwrite the manuscript through a hard link

**Locations:** `deck-cli/src/cmds.rs:42–82, 681, 901, 911`

`same_file()` compares canonical pathnames. Two hard links to the same file can have different canonical pathnames while sharing the same underlying file.

Consequently, if the report destination is a hard link to the chapter, the check can succeed and the subsequent `std::fs::write` truncates the manuscript. This remains possible during a dry run. The same problem applies to apply's patch-file input.

There is a related collision involving a dangling symbolic link from the report destination to a new output destination. Once the output is created, the report write can follow that link and overwrite it.

**Recommended fix:** Compare existing files by filesystem identity and write reports through the same exclusive temporary-file-and-rename mechanism used for the main output. Handle dangling destination links explicitly.

This is the only remaining P3b issue I consider serious enough by itself to block the commit.

### Medium

#### 2. Path protection does not cover every input, or run before all work

**Locations:** `cmds.rs:665–678, 733–745, 882–896`

`mix_cmd()` supplies only the chapter to `check_paths()`. A report or output can still overwrite a preset, curve file, configuration file or replay file.

The checks also run after loading the configuration, preset, dictionaries, chapter and profiles. Apply loads its configuration and dictionaries first.

They do run before model calls and output writes, which addresses the spending concern. The stronger claim that they run before any work is inaccurate.

Separately, `transform_cmd()` at lines 211–240 still has no equivalent report/input protection. That is outside the two mix modes but worth fixing alongside the shared helper.

#### 3. Paragraph-length validation can overflow

**Location:** `deck-core/src/mix/review.rs:499–518`

The following operations use externally supplied `usize` lengths without checked arithmetic:

```rust
at += n;
p.replacement.get(at..at + sep.len())
```

An extreme length in a multi-paragraph patch can panic in an overflow-checked build. In a release build, wrapping arithmetic can invalidate the assumptions behind the separator and length checks.

Use `checked_add()` and reject each intermediate endpoint exceeding the replacement length before slicing.

There is also no rejection of an empty replacement for a single-paragraph patch with `para_lens = [0]`. Such a patch can delete the entire passage despite the generator's nonempty-paragraph requirement.

#### 4. Gate and patch scoring still calculate edit distance differently

**Locations:** `deck-core/src/mix.rs:1618–1627, 2065–2072`; `mix/review.rs:155–159, 635–641`

The new coordinate mapping is correct. The remaining discrepancy is in the edit penalty.

- `Plan::edit_cost()` joins paragraphs with two LF characters.
- Review and apply calculate distance using the actual intervening text.

These can differ for CRLF input, Markdown between paragraphs and other preserved separators. In particular, long passages use a word-distance approximation scaled by the original character count, which changes with the separators. The two calculations can even fall on opposite sides of the 16-million-character-product threshold.

A marginal candidate can therefore pass the gate and receive a different advertised penalty.

Use the same assembled island slices for all three calculations.

#### 5. Mixed price provenance is still lost when a preset is reused

**Locations:** `cmds.rs:810–827`; `deck-core/src/preset.rs:286–315`

The original Haiku-to-Opus single-override example is fixed.

However, consider an inferred Haiku preset with only `--price-in` overridden. The output price remains inferred, but `prices_inferred` becomes false for the entire pair. If that resulting preset is serialized, reloaded and switched to Opus, the previous output price remains.

This requires an additional reuse step, so I would downgrade it from the previous high-severity finding.

Independent inference flags for input and output would close it completely.

#### 6. Failed provider calls can discard a reported monetary cost

**Locations:** `deck-mix/src/provider.rs:23–41, 291–312`; `deck-mix/src/lib.rs:121–130`

The OpenAI-compatible provider reads `usage.cost` only on the successful completion path. A response containing usage and cost that is rejected because it was truncated or otherwise unusable returns `Billed::Usage`, which retains token counts alone.

The budget then reconstructs the price from the preset. If the provider's reported cost differs, spending and overrun reporting can be inaccurate. Without configured prices, the known monetary amount is lost altogether.

Carry the reported cost through billed errors and prefer it consistently.

### Low

#### 7. Temporary files remain after rename failure

**Location:** `cmds.rs:100–106`

Write and synchronization failures remove the temporary file. Rename failures return directly without cleanup.

This can leave a complete manuscript or patch set in a `.deck-tmp` file. Extend cleanup to the rename error path.

#### 8. Empty `para_lens` bypasses paragraph-count checking

**Location:** `mix/review.rs:246–257, 499–500, 612`

The serde default is useful for compatibility, but an omitted or empty vector causes `para_ranges()` to return the entire island as one range before checking the paragraph count.

Whole-paragraph endpoints are still enforced, so the original split-half placement bug is fixed. However, the stated same-count guarantee and per-paragraph scoring do not hold for legacy or stripped patch sets.

The expected original count is available from `p.paras` independently of `para_lens`.

#### 9. Spending wording still slightly overpromises

**Locations:** `cmds.rs:608–609`; `README.md:175, 194`

The README now explicitly acknowledges that the cap is approximate. The CLI help and both README passages still describe the reservation as the most a call could cost, although the input component is an estimate.

The overrun comparison itself is correctly implemented in both modes (`deck-mix/src/lib.rs:436–443, 543–551`).

## Regression tests

All four named additions are present. Two contain weaknesses that could allow a regression to escape detection.

| Test | Assessment |
|---|---|
| `a_tampered_patch_set_is_refused` | Good coverage of rule substitution, paragraph metadata, invalid lengths and an enormous delta. Add overflowing lengths, an empty replacement and aggregate-score rejection. |
| `a_patch_set_embeds_only_scoring_figures` | Correctly checks that retained chapter medians are empty. |
| `outputs_never_land_on_inputs_or_each_other` | Useful coverage, but both supposed relative/absolute paths are constructed from the same directory. The temporary-file assertion exercises success only. Add genuine relative/absolute aliases, hard links and rename failure. |
| Preset price round trip | **The assertion is insufficient.** At `preset.rs:535–543`, the test compares the reloaded Opus output price against the original Haiku **input** price. A stale output price of `0.50` still exceeds `0.10`, so the regression would pass. Assert `Some(20.0)` directly. |

I would also add the previously requested multi-paragraph CRLF curve test, an actual spending stop followed by a cached repair, and recovery of an individually viable repair after a judge refusal. The existing all-cached test never enters the stopped state.

## Commit recommendation

**Hold for the remaining manuscript-overwrite route.** I would also fix the unchecked paragraph-length arithmetic and the ineffective price regression assertion before committing, since both are small, localized changes.

The central P3b functionality is now substantially sound. I found no remaining blocker in transform acceptance, ordinary CLI model-price overrides, framed curve-target reporting, cached repair recovery or profile snapshot privacy.