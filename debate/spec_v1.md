# Prose Sound Deck: Functional Specification

## 1. Purpose and Scope

The Prose Sound Deck is a deterministic text analysis engine. The engine measures 14 numeric prose axes across three structural scales (grains). The engine outputs time-series numeric arrays (waveforms) instead of single chapter averages.

The project delivers two build targets from one shared core library:
* A standalone command-line executable.
* An embeddable plugin library for a host application.

A compiled systems language, such as Rust, provides high execution speed and low memory overhead. The core library runs locally. The core library makes zero network calls and zero Large Language Model (LLM) calls.

---

## 2. System Architecture

### 2.1 Build Targets
1. **Core Library:** Parses UTF-8 text, runs phonetic and syntactic analysis, and computes all 14 waveforms.
2. **Standalone Executable:** Reads UTF-8 text from a file path or standard input. Writes JSON waveform arrays to a file path or standard output.
3. **Plugin Interface:** Exposes the core library through a stable C-compatible Foreign Function Interface (FFI) or WebAssembly (WASM) boundary. The host application passes a UTF-8 text buffer and receives structured waveform data in memory.

### 2.2 Determinism Tiers
The engine divides the 14 axes into two determinism tiers:
* **Tier 1 (Strict Rules):** Uses exact lookup tables, character rules, and arithmetic. Tier 1 produces identical output on every run.
* **Tier 2 (Fixed Local Parser):** Uses a local part-of-speech (POS) tagger and dependency parser with pinned model weights. Tier 2 produces repeatable output for one model version. Tier 2 has a small parse error rate (3% to 5%) on short or non-standard dialogue.

### 2.3 Required Static Data Assets
The core library requires four local assets:
* A pronunciation dictionary in ARPAbet format (such as CMUdict).
* A deterministic grapheme-to-phoneme (G2P) fallback module for unknown words.
* A concreteness rating lexicon in Brysbaert format (numeric scale from 1.0 to 5.0).
* A local POS tagger and dependency parser (for example, a native statistical parser or an embedded ONNX model).

---

## 3. Grain 1: Phoneme and Syllable Axes

The engine samples Grain 1 axes over each clause or over a sliding window of 5 to 12 words. The engine converts each word to ARPAbet phonemes with primary stress markers (`1`).

| ID | Axis Name | Tier | Measurement Target | Computation Method |
| :--- | :--- | :--- | :--- | :--- |
| **1** | **Consonant Hardness** | Tier 1 | Acoustic sharpness versus smoothness. | Compute the ratio of stop and affricate consonants (`P, B, T, D, K, G, CH, JH`) to sonorant consonants (`L, R, M, N, NG, W, Y`). |
| **2** | **Vowel Resonance** | Tier 1 | Assonance and internal vowel echo. | Compute the distance-weighted recurrence of identical stressed vowel phonemes inside a 5-word sliding window. |
| **3** | **Consonant Percussion** | Tier 1 | Alliteration and consonance density. | Compute the distance-weighted recurrence of identical word-initial or word-final consonants inside a 5-word sliding window. |
| **4** | **Stress Cadence** | Tier 1 | Metrical regularity versus uneven speech rhythm. | Compute the normalized pairwise variability index (nPVI) of intervals between primary stress markers. Also compute stress-lag autocorrelation at lags 2 and 3. |
| **5** | **Syllabic Weight** | Tier 1 | Word length independent of sentence length. | Compute the mean syllable count per content word. Also compute the ratio of one-syllable words to total words. |

---

## 4. Grain 2: Clause and Sentence Axes

The engine samples Grain 2 axes once per sentence. The engine tracks each signal across a rolling sequence of 5 to 10 sentences.

| ID | Axis Name | Tier | Measurement Target | Computation Method |
| :--- | :--- | :--- | :--- | :--- |
| **6** | **Sentence Length and Contrast** | Tier 1 | Sentence span and adjacent length variation. | Output two values per sentence: total word count, and the absolute word-count difference from the previous sentence divided by the local mean length. |
| **7** | **Syntactic Depth** | Tier 2 | Flat clause chaining versus nested complexity. | Compute the maximum depth of the dependency tree. Also compute the ratio of subordinate clauses (`advcl`, `relcl`, `ccomp`) to coordinated clauses (`conj`, `cc`). |
| **8** | **Clause Weighting** | Tier 2 | Position of the main action inside the sentence. | Divide the token index of the `ROOT` verb by the sentence word count. Values near 0.15 show front-loaded action. Values near 0.80 show delayed resolution. |
| **9** | **Syntactic Parallelism** | Tier 2 | Repeated grammatical patterns across adjacent units. | Compute the normalized Levenshtein similarity (or n-gram overlap) of coarse POS-tag sequences between adjacent clauses or sentences. |
| **10** | **Pause Friction** | Tier 1 | Interruption frequency inside phrasing. | Compute weighted punctuation density (commas, em-dashes, semicolons, colons, and parentheses) per 100 words. Also compute the mean word count between pauses. |

---

## 5. Grain 3: Paragraph and Passage Axes

The engine samples Grain 3 axes once per paragraph or over a sliding window of 150 words.

| ID | Axis Name | Tier | Measurement Target | Computation Method |
| :--- | :--- | :--- | :--- | :--- |
| **11** | **Structural Refrain and Echo** | Tier 1 | Intentional rhetorical callbacks versus accidental repetition. | Match identical sentence openings (anaphora) and sentence closings (epistrophe). Compute the word-gap distribution between repeated content stems or lemmas across paragraphs. |
| **12** | **Sensory Concreteness** | Tier 1 | Physical detail versus abstract concepts. | Look up each content word in the Brysbaert lexicon. Compute the mean concreteness score per window. |
| **13** | **Ornament Load** | Tier 2 | Descriptive modifier density independent of concreteness. | Compute the ratio of adjectives and adverbs (`ADJ`, `ADV`) to nouns and lexical verbs (`NOUN`, `VERB`). |
| **14** | **Page Air and Dialogue Velocity** | Tier 1 | Visual spacing and dialogue pace. | Output three series: the ratio of words inside quotation marks, the word count per paragraph, and the frequency of speaker turns. |

---

## 6. Implementation and Calibration Rules

Follow these rules during engine implementation and agent testing:

1. Normalize British and regional spelling variants before dictionary lookup.
2. Run the deterministic G2P fallback for every word that is absent from the pronunciation dictionary.
3. Provide a configuration flag that excludes proper nouns from Axis 2 and Axis 3. This flag prevents character names from creating false sound spikes.
4. Smooth every Tier 2 axis over a 5-sentence sliding window. Do not enforce Tier 2 targets on a single sentence, because parsers fail on short dialogue fragments.
5. Run all 14 extractors on 20 reference human chapters before optimization begins.
6. Compute a correlation matrix across the 14 axes from the reference chapters.
7. If two axes correlate at a value greater than 0.75, remove the weaker axis or replace it with a length-normalized residual (for example, syntactic depth per 10 words).
8. Match the variance envelope and dynamic spikes of reference human waveforms. Do not optimize toward flat static averages or maximum single-axis scores.