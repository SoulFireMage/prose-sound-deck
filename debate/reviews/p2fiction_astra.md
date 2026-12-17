I found **two serious issues** involving non-commercial model selection and output-path validation, plus several problems affecting benchmark integrity and reproducibility.

This was a static, read-only review. I ran no commands and did not open either restricted directory. I could check the published arithmetic, but could not independently reproduce the benchmark results.

1. **Serious — Fiction training silently changes the model used by subsequent analyses.**  
   `crates/deck-train/src/main.rs:68,145–152` · `scripts/fetch-assets.ps1:60–61` · `crates/deck-cli/src/main.rs:66–75` · `crates/deck-core/src/analysis.rs:180–182`

   Both training modes overwrite `pos.bin`. The CLI automatically loads it, and the analysis report identifies every loaded model as `pos-perceptron/1 (UD English-EWT)`, including fiction-trained models. The binary format contains no training-data provenance.

   **Failing case:** Someone runs `-Fiction` for an experiment, then uses the desktop app for a commercial project a month later. The app automatically uses the non-commercial model, and its analysis metadata misleadingly identifies EWT alone.

   **Fix:** Default fiction training to `pos-fiction.bin`, require explicit selection, and persist training-treebank and licence metadata in the model. Report that metadata through the CLI and desktop interface. Prevent accidental use of the ordinary default filename for restricted models.

2. **Serious — `--out` can escape the assets directory on Windows.**  
   `crates/deck-train/src/main.rs:81–85,145–148`

   Rejecting `/` and `\` does not reject Windows drive-relative paths. A path containing a drive prefix replaces the base when joined using Rust's Windows path semantics.

   **Failing case:** `--out C:pos.bin` passes validation. With the repository root as the current directory on C:, the output can land in `C:\ProseStylist\pos.bin`, outside the ignored assets directory. A restricted model could consequently be staged for commit. Colons also permit NTFS alternate-stream syntax.

   **Fix:** Require exactly one normal path component and restrict filenames to a portable allowlist, such as ASCII letters, digits, underscores, dots and hyphens. Reject Windows reserved device names as well.

3. **High — Duplicate chapter basenames corrupt the source mapping for comparisons.**  
   `scripts/pos_benchmark.py:170,175,227–237,264–267`

   Both the source dictionary and the retagging lookup identify chapters by basename. The dictionary comprehension silently keeps the last path.

   **Failing case:** Prepare `draft-a/ch01.md` and `draft-b/ch01.md`. Both contribute sampled rows, but comparison retags only the second file. Differing sentences cause a misleading changed-chapter error. Matching word sequences can silently receive predictions from the wrong draft.

   **Fix:** Assign each input a unique source ID and include it in the fingerprinted rows. Alternatively, reject duplicate basenames before preparation.

4. **High — A changed chapter can pass comparison validation while changing the model's predictions.**  
   `scripts/pos_benchmark.py:174–175,224–237,264–267` · `crates/deck-core/src/pos.rs:73–85,174–175,189–191`

   Comparison checks sentence index, word count and word text. The tagger also consumes punctuation immediately before and after words. The comparison therefore does not establish that the original and candidate models received identical inputs.

   **Failing case:** Insert a comma between two words in a sampled sentence without changing its segmentation. The check succeeds, but the candidate sees different punctuation features. The original predictions and downstream adjacency flags remain frozen.

   **Fix:** Store a fingerprinted SHA-256 digest of each original source's bytes and verify it before retagging. Keep the physical paths separately editable so relocated, unchanged chapters remain usable.

5. **High — Interrupted downloads are permanently accepted as cached files.**  
   `scripts/fetch-assets.ps1:48–56` · `crates/deck-train/src/main.rs:28–32,114–133`

   Downloads write directly to their final filenames. Subsequent runs skip anything that exists. The trainer's minimum sentence counts catch some incomplete downloads, but cannot establish completeness.

   **Failing case:** A GUM training download stops after 8,100 complete sentences. A retry skips the file, and training clears the 8,000-sentence threshold. A truncated test split can likewise produce a plausible but invalid published score.

   **Fix:** Download into temporary files, validate them and rename only after success. Pin the treebank revisions and verify checksums, including existing cached files. Apply the same approach to licences and the other downloaded assets.

6. **Moderate — Saved profiles can silently compare measurements made with different POS models.**  
   `crates/deck-core/src/analysis.rs:180–182` · `crates/deck-core/src/profile.rs:42–53,190–219,463–475`

   Analysis records the POS asset hash, but profiles retain only the configuration hash. Changing models leaves that configuration hash unchanged.

   **Failing case:** Build a profile with EWT, install the fiction model, then compare the same prose against the profile. Differences in adjective density or parallelism can appear as changes in writing style.

   **Fix:** Store the POS model hash in profiles and check it when comparing POS-dependent signals. Report incompatible or unknown model provenance, including for older profiles.

7. **Moderate — The benchmark does not record which model supplied its original `deck` predictions.**  
   `scripts/pos_benchmark.py:131–137,167–175,241–257` · `README.md:44–52,68`

   Preparation always uses whichever default model the CLI discovers. Neither the model hash nor its training provenance is saved. The comparison label is supplied entirely by the caller.

   **Failing case:** Run `-Fiction`, prepare a benchmark, then compare `fiction=assets/pos.bin`. The two reported systems can be identical fiction models, despite someone interpreting `deck` as the EWT baseline.

   **Fix:** Support explicit baseline selection during preparation. Record and display model hashes, training provenance and engine version. Warn when a comparison repeats the baseline or another candidate model.

8. **Moderate — Frozen gold systematically favours the original two systems on unchecked agreements.**  
   `scripts/pos_benchmark.py:18–26,256–267` · `README.md:52,66`

   The scoring implementation correctly keeps gold independent of candidate predictions. However, an uncorrected agreement between the original systems automatically becomes gold, even when a new model identifies a genuine error.

   **Failing case:** Both original systems incorrectly predict `NOUN`, the checker leaves the agreement untouched, and a candidate correctly predicts `ADJ`. The candidate loses a point for correcting the mistake.

   The README acknowledges that fiction-model disagreements with previously agreed labels received additional checking. That mitigates this issue for the published comparison, but the general `--compare` workflow offers no equivalent review step.

   **Fix:** Provide a report of candidate disagreements with provisionally agreed gold for blinded adjudication. After review, freeze the revised gold and rescore every system together. For stronger independent evaluation, annotate all sampled words without exposing predictions.

9. **Moderate — A custom asset destination can make restricted data eligible for commit.**  
   `scripts/fetch-assets.ps1:11–15,44–61` · `.gitignore:1–5`

   Only the repository-root `assets/` directory is excluded. The downloader accepts arbitrary destinations without checking whether the resulting files are ignored.

   **Failing case:** `-Dest .\data -Fiction` downloads the treebanks and writes the trained model into a potentially tracked repository directory.

   **Fix:** Reject in-repository destinations outside designated ignored asset directories, or require an explicit acknowledgement. The benchmark already implements a comparable safeguard for its output directory.

10. **Moderate — The shared temporary filename undermines safe model replacement.**  
    `crates/deck-train/src/main.rs:135–148`

    The read-back gate checks the in-memory bytes. Every process targeting the same output then writes the same predictable `.tmp` file.

    **Failing case:** Two trainers finish close together with different training sets. One can replace the other's temporary contents before the first rename, resulting in a successful process publishing a different model from the one it validated. An existing temporary symlink also allows an unrelated file to be overwritten.

    **Fix:** Create a unique temporary file exclusively in the destination directory, write and close it, validate the actual file if desired, and atomically replace the destination. Clean up temporary files on failure.

11. **Minor — Malformed trainer options can silently produce a different model than intended.**  
    `crates/deck-train/src/main.rs:72–89`

    Empty treebank entries are discarded, and repeated `--out` silently uses the last value.

    **Failing cases:** `--with ,` trains EWT alone. `--with gum,,lines` accepts a malformed list. `--out experiment.bin --out pos.bin` overwrites the default model.

    **Fix:** Reject empty list elements and repeated `--out` arguments. The existing deduplication of valid treebank names and support for interleaved positional arguments and options are otherwise sound.

12. **Minor — Model discovery can conceal filesystem errors, and decoding errors omit the offending path.**  
    `crates/deck-cli/src/main.rs:68–75`

    `is_file()` treats metadata failures as absence. Separately, a successfully read but damaged model produces a generic decoder error without identifying the selected file.

    **Failing case:** An inaccessible preferred model can cause the CLI to select the legacy model. A corrupt preferred model causes an error that leaves the user guessing which of the two files failed.

    **Fix:** Fall back only on genuine `NotFound` errors and attach the selected path to decoding errors. Preserve the current behaviour of failing on an explicitly requested missing or damaged model.

13. **Minor — Treebank reporting treats the test file as the sole indicator of a complete installation.**  
    `crates/deck-train/src/main.rs:40–42,127–134` · `README.md:50`

    A missing test file suppresses both scores, while an existing test file with a missing dev file aborts the entire training run.

    **Failing case:** An incomplete, unused GUM installation containing only its test split prevents an otherwise valid EWT-only model from being saved. An EWT installation missing only its test split produces no printed dev score despite the dev gate running.

    **Fix:** Validate selected training dependencies separately from optional evaluation splits. Report available splits independently and warn clearly about incomplete optional installations.

14. **Minor — Comparison-name validation permits visually indistinguishable output rows.**  
    `scripts/pos_benchmark.py:245–250,275–292`

    Exact reserved names and exact duplicates are rejected correctly, but whitespace and control characters are allowed. An empty model value also reaches the subprocess unnecessarily.

    **Failing case:** `--compare "deck =other.bin"` creates a row visually indistinguishable from the original padded `deck` row.

    **Fix:** Require a nonempty model path and a restricted, printable system identifier. Check uniqueness after normalisation.

15. **Minor — Some README conclusions exceed what the reported evidence establishes.**  
    `README.md:27,39,50,60–66` · `scripts/pos_benchmark.py:280–304`

    The reported adjective F1 figures are consistent with the displayed precision and recall. The gap to spaCy falls from 14.3 to 7.5 percentage points, a **47.6% reduction**, so “roughly halves” is reasonable. However, one chapter in three drafts does not establish general superiority across fiction. The scorer also produces no breakdown establishing the asserted treebank-convention explanation for individual proper-noun errors.

    **Failing case:** Reproducing the aggregate tables cannot establish whether particular proper-noun errors reflect annotation conventions or learned misclassifications.

    **Fix:** Qualify the improvement as applying to this sample, identify qualitative error analysis separately, and record the exact model and treebank revisions supporting the published results.

**Checks that passed:** The fiction switch implies treebank fetching correctly, trainer failures propagate through PowerShell, valid repeated treebank names are deduplicated, explicit CLI model selection takes precedence, and the dictionary refactor preserves the accuracy, precision, recall, F1 and downstream calculations. Missing chapters and ordinary word-sequence mismatches stop comparison. I found no automatic model bundling in the inspected project configuration.

I would fix findings **1–5 before merging**, particularly the misleading model provenance and Windows output-path escape.