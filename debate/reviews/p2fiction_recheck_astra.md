**Serious issues remain.** The ordinary fiction-training workflow is substantially safer, but legacy model provenance, automatic model selection and the new audit writer still need attention before merging.

This was a static, read-only review. I ran no commands, opened neither restricted directory and made no changes. I inspected the tests but could not execute them or independently verify the downloaded checksums and benchmark results.

## Earlier findings

1. **Partly fixed — Non-commercial model selection and provenance.**  
   `crates/deck-train/src/main.rs:141,168–169` · `scripts/fetch-assets.ps1:105–109` · `crates/deck-core/src/pos.rs:244–247,330–335` · `analysis.rs:181–184`  
   New models have separate defaults and embedded provenance. The CLI and desktop app expose it. **The legacy assumption is unsafe.** The previous fiction trainer could produce a `DECKPOS1` fiction model in `pos.bin`. After upgrading, that same file is automatically loaded and positively identified as EWT alone. The new test at `pos/tests.rs:68–74` enshrines this assumption. Label legacy provenance unknown unless independently identifiable, and require retraining or explicit confirmation before automatically using an unidentified model.

2. **Fixed — Windows output-path escape.**  
   `crates/deck-train/src/main.rs:49–58,116–120,223–231`  
   The allowlist excludes drive prefixes, separators, alternate streams, leading dots and reserved device names. The original failing cases are covered by tests.

3. **Fixed — Duplicate chapter basenames.**  
   `scripts/pos_benchmark.py:158–162`  
   Duplicate keys are rejected before tagging or sampling. The original silent dictionary overwrite is eliminated.

4. **Partly fixed — Changed chapter inputs.**  
   `scripts/pos_benchmark.py:167–172,209–212,234–235,262–286`  
   Ordinary punctuation-only changes now fail checksum verification, and relocation is supported. However, the checksum is calculated by rereading the file after preparation, and the fingerprint still covers only rows. An edit during preparation can associate old predictions with the new checksum. Hash the original bytes, include source digests in the fingerprint and pass those exact bytes to the tagger through standard input.

5. **Partly fixed — Interrupted downloads and cache integrity.**  
   `scripts/fetch-assets.ps1:36–53,57–68,76–101`  
   Treebank splits and licences are pinned and checked, including cached copies. All downloads now use temporary files. CMUdict, its licence and the concreteness data still accept any existing file, including truncated copies left by the previous downloader. Pin and verify those assets too, or provide a validated cache migration.

6. **Fixed — Comparing profiles across POS models.**  
   `crates/deck-core/src/profile.rs:48–52,205–207,227,489–496,572–576,684–709` · `crates/deck-cli/src/cmds.rs:314–319`  
   Mixed-model builds fail. Comparisons omit the four catalogue-defined POS signals when provenance differs or is missing, retain unrelated signals and explain the omission. The regression test covers the important cases.

7. **Partly fixed — Benchmark baseline provenance.**  
   `scripts/pos_benchmark.py:72–83,165–169,211–212,310–323,444`  
   Explicit baseline selection, model hash, training note and duplicate-model warnings are implemented. The engine version remains unrecorded, missing provenance silently becomes `?`, and inconsistent model identities across chapters are accepted. Record the engine version and require one verified model identity per system. See finding 18.

8. **Partly fixed — Bias from provisional gold.**  
   `scripts/pos_benchmark.py:306–309,330–352,353–359` · `README.md:66–68`  
   The audit count, explicit confirmations and shared rescoring address the practical problem. Adjudication remains unblinded because the audit displays both predictions and the candidate's identity. A reviewer can still be influenced by the expected answer. Offer a blinded audit containing only context and word identifiers, and distinguish provisional scores from fully reviewed ones.

9. **Partly fixed — Restricted data in tracked directories.**  
   `scripts/fetch-assets.ps1:22–32` · `.gitignore:1–5`  
   Ordinary in-repository destinations are refused before creation. The check compares path strings without resolving filesystem aliases. An existing junction beneath the permitted directory pointing to a tracked repository folder passes the check. Resolve existing ancestors to their filesystem destinations, or reject reparse-point traversal before creating or writing files.

10. **Partly fixed — Unsafe temporary model replacement.**  
    `crates/deck-train/src/main.rs:203–216`  
    Process-specific names, exclusive creation, flushing and rename fix the original concurrent-writer collision. Cleanup nevertheless runs even when exclusive creation fails. A pre-existing file at the chosen temporary name is deleted despite belonging to someone else. Only enable cleanup after successful creation, preferably using an ownership guard.

11. **Fixed — Malformed trainer options.**  
    `crates/deck-train/src/main.rs:98–141`  
    Empty treebank entries, repeated output options and unknown dash-prefixed options are rejected. Deduplication, canonical ordering and help handling are sound. The new tests cover filenames and notes, although parser regression tests would still be useful.

12. **Fixed — Model discovery and diagnostic paths.**  
    `crates/deck-cli/src/main.rs:71–92`  
    Only `NotFound` permits fallback. Explicit selection, read failures and decoder failures retain the offending path.

13. **Fixed — Independent dev/test reporting.**  
    `crates/deck-train/src/main.rs:156–176`  
    Required training inputs and the EWT dev gate are separate from optional evaluation. Each available split is evaluated independently. Missing optional splits are silently skipped, so an incomplete-installation warning would still improve diagnostics.

14. **Fixed — Comparison-name validation.**  
    `scripts/pos_benchmark.py:72–78,294–299`  
    Length, character set, case-insensitive uniqueness, reserved names and nonblank model arguments are checked. The equals-form model argument also handles paths beginning with a dash.

15. **Partly fixed — README evidence and reproducibility.**  
    `README.md:34,50–68`  
    The sample limitations, single annotator, provisional agreements and qualitative error analysis are now explicit. The published results still lack the actual model hashes and recorded engine revision. The proper-noun heading also states a causal explanation more confidently than inspection of the misses establishes. Publish a small provenance table and describe that explanation as an interpretation.

## New findings, most serious first

16. **Serious — `score --audit` bypasses the manuscript-output safeguards.**  
    `scripts/pos_benchmark.py:116–122,289–291,353–359` · `README.md:68`

    **Failing case.** An existing benchmark directory contains an `audit.txt` symlink to a tracked repository file. Scoring opens it for writing, truncates its target and writes manuscript text there. Scoring also accepts a benchmark directory moved into a tracked location. Even an ordinary source chapter named `audit.txt` in the output directory could be overwritten.

    **Fix.** Apply output-directory validation before audit writes, include `audit.txt` in the protected filenames, reject collisions with source files and publish through an exclusively created temporary file followed by replacement.

17. **High — A restricted model can still become an automatic fallback.**  
    `crates/deck-train/src/main.rs:112–120,188–196` · `crates/deck-cli/src/main.rs:74–85`

    **Failing case.** Train with `--with gum --out pos-ewt.bin` in a directory without `pos.bin`. The trainer says the resulting model is used only when requested. The CLI automatically loads it. On Windows, `--out POS.bin` also replaces the ordinary default while producing the same misleading message.

    **Fix.** Recognise both automatic-discovery filenames case-insensitively. Reserve them for EWT training unless an explicit restricted-default override is supplied. Make the trainer's completion message reflect actual discovery behaviour.

18. **High — One benchmark column can contain predictions from multiple models.**  
    `scripts/pos_benchmark.py:165–169,211,278–286,315–322`

    **Failing case.** A trainer replaces the selected model between two chapter subprocesses. Preparation collects both identities and arbitrarily chooses one with `notes.pop()`. Comparison retains only the last identity. The resulting accuracy and duplicate-model warning describe a mixture as one model.

    **Fix.** Require a valid hash and note from every invocation. Abort immediately if any identity differs from the first. Retain the verified identity and engine version in the benchmark fingerprint.

19. **Moderate — The download temporary file is still opened without exclusive creation.**  
    `scripts/fetch-assets.ps1:44–53`

    **Failing case.** A pre-existing `.part` file at the process-specific name is overwritten. If it is a link, the download can modify an unrelated target before checksum verification. The cleanup also uses wildcard-aware path operations.

    **Fix.** Create a fresh temporary file exclusively, write through the owned handle, and use literal-path operations for verification, replacement and cleanup. Remove only files successfully created by this invocation.

20. **Moderate — An obsolete audit survives a successful rescore.**  
    `scripts/pos_benchmark.py:353–359`

    **Failing case.** A checker resolves every listed disagreement and reruns scoring with `--audit`. With zero remaining disagreements, the writer is skipped and the old file remains. A subsequent reviewer sees obsolete instructions, potentially from another sample.

    **Fix.** Replace the audit whenever requested, including with a zero-outstanding report. Include the sample fingerprint and compared model identities.

21. **Moderate — `deck suggest` conceals skipped profile signals.**  
    `crates/deck-cli/src/cmds.rs:401–410,434–447`

    **Failing case.** A profile built with EWT is used for suggestions under the fiction model. The comparison correctly excludes POS signals, but the default table can report no outlying passages without mentioning those exclusions.

    **Fix.** Display `skipped` and `skipped_reason` in the suggestion table using the same formatting as `deck compare`. JSON already retains the information.

22. **Minor — Training-note serialization can produce an unreadable model.**  
    `crates/deck-core/src/pos.rs:292–303,332–335`

    **Failing case.** A caller supplies a training note consisting of 65,534 ASCII bytes followed by a multibyte character. Serialization cuts the character in half at the `u16` length limit. Deserialization rejects the resulting UTF-8.

    **Fix.** Reject oversized notes explicitly or truncate at a valid character boundary. Add a Unicode boundary round-trip test.

23. **Minor — Relative desktop model paths have an unexpected base directory.**  
    `gui/ProseDeck/DeckClient.cs:32–45` · `README.md:47–50`

    **Failing case.** A user copies the README's relative fiction-model path into `PosModel`. With the engine under `target/release`, the app resolves that path relative to the executable directory and fails to load it.

    **Fix.** Document an absolute-path example for `gui.json`, or resolve relative settings against a documented, stable base directory.

**Merge recommendation:** Address findings **1, 16, 17 and 18** first. The original Windows filename escape is fixed, and the profile compatibility logic looks sound. The remaining priority is ensuring that restricted models cannot be misidentified or selected unexpectedly, private audit output stays contained, and benchmark scores genuinely represent one model per column.