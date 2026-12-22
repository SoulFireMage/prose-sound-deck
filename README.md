# Prose Sound Deck

A prose analyser and mixer. It measures how a chapter *sounds*: consonant texture, assonance, alliteration, sentence rhythm, pause friction, echo, concreteness and page air. It outputs **waveforms** (time series mapped to exact byte spans of the source), not single chapter averages.

It is also a **prose mixer**: put a chapter in, set sliders, get a changed chapter out. Edits that code can make safely are made in code, for free. The rest go to a model in one cheap batched call, and a score gate puts back any paragraph that came out worse. The full design is in [spec_v2.md](spec_v2.md). It was worked out in a three-way debate between Claude (Opus 5.5), Gemini 4 Neon and GPT 6.3 Astra; the transcripts are in [debate/](debate/).

## Status

| Phase | What | State |
|---|---|---|
| **P0** | Preprocessor, pronunciation chain, Tier 1 signals, `deck analyze` | **Built** |
| **P1** | Profiles, `compare`, `suggest`, deterministic transforms, one-shot mix mode, `--stdio` | **Built** |
| **P2** | Windows desktop app (`gui/ProseDeck`) | **Built** |
| **P2** | Native POS tagger, POS-checked transforms, families 9, 11b and 13, `correlate` | **Built**; fiction benchmark run, fiction-trained model optional and non-commercial (see below) |
| **P3** | Review mode (in the desktop app), profile and curve targets | **Built**: targets, review mode, the judge, `deck apply` and the review screen |
| **P4** | Experiments: stress rhythm (family 4), spaCy sentence structure (families 7 and 8) | **Built** (experimental): stress rhythm; syntax signals from a pinned spaCy subprocess, with a fiction benchmark. No native parser yet (see below) |
| Later | Local web viewer (`deck serve`) | Deferred |

The core crate makes no network, LLM or file calls: analysis, transforms, planning, prompts and the score gate are deterministic. Only `deck-mix` talks to a model.

## Build

Requires a recent stable Rust (built and tested with 1.100).

```powershell
./scripts/fetch-assets.ps1      # downloads CMUdict and the Brysbaert concreteness list into ./assets (git-ignored)
./scripts/fetch-assets.ps1 -Treebank   # optional: also fetches UD English-EWT and trains the POS model
./scripts/fetch-assets.ps1 -Fiction    # also trains a second, fiction-tuned model (non-commercial), used only on request
cargo build --release
cargo test
```

### The POS model

The part-of-speech tagger is a greedy averaged perceptron (17 Universal Dependencies tags) written in Rust; there is no Python at run time. It is trained on your machine from Universal Dependencies treebanks, and the models are never committed, because the treebanks are share-alike. The treebanks are pinned to a commit and checked against SHA-256 sums, so scores can be reproduced:

| Switch | Model | Trains on | Licence of the data | Used |
|---|---|---|---|---|
| `-Treebank` | `assets/pos.bin`, about 4 MB | UD English-EWT (web text, about 19 MB) | CC BY-SA 4.0 | by default |
| `-Fiction` | also `assets/pos-fiction.bin`, about 7 MB | EWT plus UD English-GUM (14 genres including fiction, about 27 MB) and UD English-LinES (mostly literature, about 7 MB) | GUM and LinES are **CC BY-NC-SA 4.0**: **non-commercial use only** | only when asked |

By hand:

```powershell
cargo run --release -p deck-train -- assets                     # EWT only, writes assets/pos.bin (about 3 s)
cargo run --release -p deck-train -- assets --with gum,lines    # fiction treebanks too, writes assets/pos-fiction.bin (about 6 s)
deck tags chapter.md                                            # every word with its tag (--json: spans too)
deck --pos-model assets/pos-fiction.bin analyze chapter.md      # use the fiction model
```

`deck` uses `assets/pos.bin`, or an older `assets/pos-ewt.bin`, unless `--pos-model` names another; in the desktop app, set `"PosModel"` in `~/.prosedeck/gui.json` to a model's full path. A model from before training notes existed is refused by default (it may hold non-commercial data); retrain it, or name it with `--pos-model` to use it anyway. The trainer writes a model with non-commercial data to `pos-fiction.bin` unless `--out` names another file (a plain name ending `.bin`, always in the assets folder), so it never replaces the default by accident. Each model carries a note of what it was trained on and under which licences: `deck tags` prints it, every analysis report names it (`version.parser`), and the desktop app shows it after analysing. A saved profile records which model measured it, and `deck compare` leaves the POS signals out, saying why, when a chapter is tagged with a different model. The trainer tags the engine's own words (*don't* and *well-known* are one word each), so training and use see the same units, and prints scores on the held-out data of every treebank present. On EWT's test set both models score about **93%**; the fiction model is better on adjectives (89% against 88%) and on GUM's test set (95% against 94%). Without a model, the POS signals report `resource_unavailable`, and the two POS transforms and `phrase_map` entries with a `pos` constraint refuse to run; everything else works.

**Fiction benchmark.** The spec asks for a check on fiction: 200 sentences (3,282 words) sampled from three drafts of one chapter, tagged by the EWT model and by spaCy's `en_core_web_sm` 3.8, with every disagreement decided by hand (53 words where both agreed were also corrected). The hand tags follow EWT's conventions. The fiction model was then scored against the same hand tags.

| | all words | ADJ recall | ADJ precision | ADJ F1 | ADV F1 | NOUN F1 | VERB F1 |
|---|---|---|---|---|---|---|---|
| EWT model | 93.3% | 74.9% | 76.7% | **75.8%** | 85.5% | 90.6% | 93.9% |
| fiction model (`-Fiction`) | **94.4%** | 86.0% | 79.5% | **82.6%** | 85.4% | 92.5% | 95.8% |
| spaCy small | 95.3% | 92.3% | 88.0% | 90.1% | 82.6% | 96.0% | 97.6% |

- **Adjectives were the weak spot, and the fiction treebanks halve the F1 gap to spaCy** (precision closes only about a quarter of its gap). The EWT model reads comparatives as nouns (*the sky grew darker*) and adjectives after a verb as adverbs (*the door swung open*); the fiction model gets most of these. Both still read *cold* or *dark* used as nouns as adjectives at times, and about one adjective tag in five from the fiction model is still wrong, so treat the per-word adjective highlight as a guide.
- **The fiction model's proper-noun losses look like convention rather than error:** *Dad* is 8 of its 9 misses, and GUM and LinES appear to tag *Dad* and *Mum* as common nouns where EWT (and the hand tags) call them names (our reading of the misses, not something the script measures). The engine treats both as content nouns, so no signal changes.
- **Pooled rates:** adjectives per 100 content words come out 12.7 (EWT model), 14.1 (fiction model) and 14.1 (spaCy) against 13.1 by hand; adverbs 14.3, 13.8 and 11.5 against 14.7. The sampled sentences are not contiguous, so this shows overall bias, not whether the 150-word passage waveform is right passage by passage.
- **Adverbs depend partly on convention:** EWT, and so both models, tag *where/when/how* as adverbs, which spaCy does not, and whether a bare *out* or *up* is an adverb or a particle is a judgement call the treebanks make differently.
- **Sentence shape (family 9)** compares the coarse classes (noun-like, verb, modifier, function word) of two sentences' first 12 words. Opening words in the right class: EWT model 95.5%, fiction model 96.8%, spaCy 96.8%; openings entirely right: 130, 140 and 145 of 200. Parallelism itself, which compares neighbouring sentences, was not evaluated.
- **The POS-checked transforms:** for the 4 narration cases of *very/really/rather/somewhat* directly before a word, every tagger agreed with the hand tags on whether that word is an adjective or adverb. That checks only the head test, and 4 is very few. The semicolon transform was not evaluated.
- **Limits:** these figures hold for this sample: one chapter in three drafts, by one author, checked by one annotator (Claude); they do not show how either model does on fiction in general. Words where the EWT model and spaCy agreed were not each checked by hand. The 40 such words the fiction model disagrees with were checked (`score --audit`, though before it was made blind): 4 were corrected and 36 confirmed. Mistakes all three models share can still hide. The proper-noun explanation above comes from reading the misses, not from anything the script reports.

`scripts/pos_benchmark.py` reruns it on any chapters (`deck tags --json` gives the engine's side; spaCy runs in a local `.venv`), and `score --compare NAME=MODEL` scores other models against the same hand tags. It records which model made the deck column and each chapter's checksum, refuses a chapter that has changed since, and `score --audit` lists the unchecked agreed words a compared model disagrees with, so a newcomer is not marked down for correcting both originals. Its output folder holds chapter text, so the script only accepts one under `trials/` or outside the repository, and the hand tags are tied to their sample by a fingerprint. The sentences and hand tags stay on your machine.

The assets are not redistributed by this repository. CMUdict has a BSD-style licence. The Brysbaert et al. (2014) concreteness ratings are research data; check their terms before bundling them anywhere. Without the concreteness file, `lex.concreteness` reports `resource_unavailable` and everything else still works.

## Use

```powershell
deck analyze chapter.md                      # full JSON: every signal, every sample, three streams
deck analyze chapter.md --format table       # summary table
deck analyze chapter.md --format csv -o out.csv
deck analyze chapter.md --signals sound.,sentence. --stream narration
deck analyze - < chapter.md                  # standard input
deck segments chapter.md --words             # check sentence splitting and dialogue tagging
deck signals                                 # the signal catalogue
deck config > deck.toml                      # every slider, with defaults
```

Every slider is a key in `deck.toml` (picked up automatically from the working folder, or passed with `--config`) and most have a flag. Unknown keys are rejected rather than ignored. The output carries a version block: the engine version, the asset hashes and a configuration hash.

Project files:
- `--pronounce pronounce.toml`: pronunciations for invented names and words, e.g. `Kaelen = "K EY1 L AH0 N"`. Capitalised keys also count as names.
- `--names names.txt`: extra proper nouns to mask, one per line.

The `document` block of the output lists the most frequent **guessed** pronunciations (candidates for `pronounce.toml`) and the **names** that were detected and masked.

## Signals

| Family | Signals | Sampled per |
|---|---|---|
| Consonant texture | `sound.stop_frac` `fric_frac` `sonorant_frac` `sibilant_frac` `hardness` | word window (8) |
| Vowel resonance | `sound.assonance` `assonance_same_word` | word window |
| Consonant percussion | `sound.alliteration` (stressed onset) `alliteration_initial` `consonance` | word window |
| Syllabic weight | `word.syllables_mean` `word.mono_frac` | word window |
| Sentence shape | `sentence.length` `sentence.contrast` | sentence |
| Pause friction | `pause.density` and per-mark rates, `pause.span_mean` | sentence |
| Echo | `echo.near` `echo.far` `echo.exact_near` | passage (150 words) |
| Concreteness | `lex.concreteness` | passage |
| Page air | `page.dialogue_frac` `page.para_words` `page.dialogue_paras_per_1k` | passage / paragraph |
| Parallelism (P2, POS) | `syntax.pos_parallel`: how alike a sentence's opening word-class pattern is to the previous one's | sentence |
| Rhetorical echo (P2, experimental) | `echo.anaphora` `echo.epistrophe`: shared opening or closing words with the previous sentence | sentence |
| Ornament (P2, POS) | `orn.adj_density` `orn.adv_density` `orn.manner_adv_density` (experimental): per 100 content words | passage |
| Sentence structure (P4, experimental, needs spaCy) | `syntax.depth` `syntax.depth_resid` `syntax.subord_frac` `syntax.root_pos` | parse unit (a sentence's narration or dialogue part) |
| Stress rhythm (P4, experimental) | `stress.npvi` (how uneven the gaps between stressed syllables are) `stress.ac2` (two-syllable beat) `stress.ac3` (three-syllable beat) | disjoint 30-syllable window |

`deck signals` gives the exact definition of each. Signals are computed for three **streams**: `all`, `narration` and `dialogue`. Filtered streams never bridge excluded text unless `stream_bridge = true`. Without bridging, no sample spans excluded text, though smoothing, profile statistics and the app's outlier steps still treat a scene's samples as neighbours (see the stress section).

### Stress rhythm (P4, experimental)

Each syllable gets a prominence from the dictionary's stress marks: in a content word, primary stress 1, secondary 0.5, unstressed 0. A one-syllable function word (*the, of, and*) counts as unstressed, and a longer one (*about, into*) 0.5 on its main stress and 0 elsewhere. Pronunciations come from the usual chain, so a word outside the dictionary may have a guessed stress (the coverage says so). Names keep their stress, unlike in the sound-recurrence signals: a name is part of the rhythm.

Windows are disjoint and made of whole words, up to 30 syllables (`stress_window_syllables`; a single longer word is a window of its own); the last window of a stretch is kept if it holds at least half that. A number or other word with no pronunciation breaks the run, as do scenes and (unless `stream_bridge = true`) excluded material, and smoothing never averages across a break. In each window, `stress.ac2` and `stress.ac3` are the autocorrelation of the prominence sequence two and three syllables apart (null for a flat window, or one shorter than the lag plus two), and `stress.npvi` is the normalised pairwise variability of the gaps between beats (syllables of 0.5 or more): 0 for a perfectly even beat, null with fewer than three gaps.

Like every experimental signal, these are measured only: they cannot be mix targets yet. Unlike the P2 experimental signals, the P4 ones are also left out of the mixer's collateral-drift checks, so they never veto a rewrite.

A known limit: the stress signals' smoothing respects these breaks (the other windowed signals smooth within a scene), but for every windowed signal, profile statistics (lag-1 autocorrelation, spike runs) and the desktop app's waveform and outlier steps join consecutive samples within a scene, across a dialogue gap or a number.

A sanity check, using text written for it and one of the author's chapters in three drafts (medians):

| Text | `npvi` | `ac2` | `ac3` |
|---|---|---|---|
| Iambic verse (*da-DUM*) | 16 | +0.70 | −0.63 |
| Dactylic verse (*DUM-da-da*) | 32 | −0.34 | +0.54 |
| Chapter prose, narration (three drafts) | 51–55 | −0.09 to −0.04 | −0.03 to 0.00 |

On these samples the measures tell metre from prose and one metre from another. Whether readers hear the differences *within* prose is not yet shown: the spec keeps them experimental until a blinded reader test (about 30 matched pairs) says they do.

### Sentence structure (P4, experimental)

These need a dependency parser, which deck does not ship. Point it at a Python that has spaCy 3.8.21 and `en_core_web_sm` 3.8.0 (the pinned versions; `--deps-any-version` accepts others):

```powershell
python -m venv .venv
.venv\Scripts\python -m pip install spacy==3.8.21
.venv\Scripts\python -m spacy download en_core_web_sm-3.8.0 --direct
deck analyze chapter.md --deps-python .venv\Scripts\python.exe --deps-script scripts\deps_spacy.py
```

`deck parse chapter.md` (same flags) shows each unit's parse. The script runs locally, offline, in Python's isolated mode; it adds a few seconds per chapter. Without the flags, the four signals are simply left out of the report.

A **unit** is a sentence's narration or its dialogue, parsed apart, so a speech tag (*she said*) is not the root of the line it tags; units under 3 words are skipped. Per unit: `syntax.depth` is the depth of the dependency tree (the main word is level 1); `syntax.depth_resid` is that depth minus the depth expected for the unit's length (least squares of depth on ln(words), fitted on the same document's parsed units in the stream; null under 10 parsed units, or when they are all one length; the spec's fit on a reference profile is not built yet); `syntax.subord_frac` is subordinate clauses (advcl, ccomp, csubj, csubjpass, acl, relcl; not xcomp) over all clauses (1 + subordinate + verbs or auxiliaries joined by `conj`); `syntax.root_pos` is where the main word falls (0 first, 1 last), null when it is not a verb or auxiliary. The parser sees each unit as deck reads it, with Markdown (emphasis, links, HTML) removed. Like the stress signals, they are measured only, and never veto a rewrite.

**Fiction benchmark** (spec §10, in part): the 200 sentences of the POS benchmark, as 201 units, checked in spaCy's own labelling scheme. Every unit got its main word and clause counts checked, but only the first 40 units (628 words) every head; §10 asks for heads on all 200, so that part is still a sample. The checkers saw spaCy's parse while checking, which likely flatters it, so read these as optimistic:

| What the signals read | spaCy against the check |
|---|---|
| Main word right and a verb (or rightly verbless) | 89.1% |
| Whether the main word is a verb (`root_pos` measured or null) | 96.5% |
| Subordinate clauses, exact count | 82.1% |
| Verbs joined by `conj`, exact count | 90.5% |
| `subord_frac`, mean absolute error | 0.051 |
| `root_pos`, mean absolute error (182 units where both call the main word a verb) | 0.035 |
| Heads (the 40 fully checked units, 628 words) | 90.1% |
| `depth` on those 40: exact / mean absolute error / mean signed error | 70% / 0.45 levels / +0.25 |

The commonest errors: clauses run together by commas or *and* rooted at a later clause, clause types confused (an adverbial clause read as a joined verb), and a few fragments. Against a typical spread of about 2–9 levels in depth and 0–0.5 in subordinate share, these errors look small enough for passage-level trends but too large to trust any one sentence; that is a judgement from one chapter, not something this benchmark proves. `scripts/deps_benchmark.py` reruns the benchmark.

**No native parser yet.** The spec builds one only if these signals pass validation, and the parse benchmark is only half of that: the other half is whether readers hear the differences (the reader test below). Until then spaCy stays an optional, offline experiment.

### Reader test (validation)

An experimental signal is promoted only if a reader, shown pairs of passages but never the engine's scores or expected answer, hears the difference the engine measures (spec §7: about 30 matched pairs per signal). `scripts/reader_test.py` builds that test from your chapters (it needs the POS model, for `deck tags`):

```powershell
.venv\Scripts\python -I scripts\reader_test.py prepare --out trials\reader-test --deps-python .venv\Scripts\python.exe chapter1.md chapter2.md
# open trials\reader-test\test.html, answer every pair, copy the answer code
.venv\Scripts\python -I scripts\reader_test.py score --out trials\reader-test --answers "RT1...."
```

It cuts the chapters into narration-only passages of 50–90 words and measures them all with the same engine (default settings, whatever `deck.toml` says). For each tested signal it pairs a passage that scores clearly high with one that scores low (at least half a standard deviation apart), matched within 20% on length and 15% on sentence length, within one paragraph and three commas per 100 words, and shares the material out between the signals in turn. A signal with fewer than 20 pairs is left out, since it could not reach a verdict. Passages that share wording (drafts of one chapter) count as one piece of material and are never paired with each other. What else still differs between the sides is reported, since a reader could be answering to that: length, sentence length and its spread, commas and other pauses, and every other signal measured on both sides of a pair (printed where it differs by half an SD or more over 5+ pairs; `key.json` holds every one measured on at least four passages with some spread). A signal that falls short when pairs are taken clearest first is tried with a maximum matching before it is left out. Only the most recently opened tab can answer. Saving is strictly serialised between tabs only where the browser allows its Web Locks API (pages served over https or from localhost); a page opened as a file gets the same checks without that lock, and where the browser keeps no storage each tab is separate and only the code it shows counts. The page shows one pair at a time with a plain question for that signal (for `stress.npvi`: which has the steadier beat?) and *A*, *B* or *Can't tell*; order and sides come from a fresh random seed, and the expected answers stay in `key.json`. About a tenth of the pairs return, sides swapped, at least a fifth of the test later, to measure consistency. The pairs come strictly in order and an answer is final once the next pair shows (only the last can be undone), so no first answer comes after its repeat. The answer code resumes the test where the browser cannot keep progress, but never rolls answers back. Preparing again into the same folder needs `--replace`, since the old key is what scores the old test's codes.

`score` gives verdicts only once every pair is answered. Per signal: agreement among decided answers with a 95% interval, can't-tell count, consistency, and an exact two-sided binomial p against guessing, Holm-adjusted across the signals tested; **heard** (20+ decided, 70%+ agreement, adjusted p < 0.05, a quarter or fewer can't tell), **reversed** (significantly under half), **below the bar** (the interval stays under 70%) or **inconclusive**. Promotion stays a person's decision, and needs a test from chapters held out from every profile: a test from drafts of one chapter is a pilot.

Not tested: `syntax.depth_resid` (it is `syntax.depth` adjusted for each unit's length, which a reader cannot be asked to do; pairs are matched on sentence length instead). The repetition and manner-adverb questions are about noticing words rather than sound, and those signals need chapters with enough clear contrasts: Chapter 71's three drafts give 5 pairs each for the repetition signals and 14 for manner adverbs, so the first test covers the three stress-rhythm and three sentence-structure signals only.

### How it works
- **Preprocessing:** Markdown is removed with an offset map back to the original bytes. The sentence segmenter is fiction-aware: `"Really?" Mara asked.` is one sentence, `"Leave." She sighed.` is two, and interrupted speech, abbreviations and initials are handled. British single-quote dialogue is resolved against apostrophes, in auto mode per paragraph as well.
- **Pronunciation:** project override → CMUdict → UK→US spelling variants → hyphen split → stem recovery with allomorphs (*wanted* = *want* + /ɪd/) → prefix recovery and closed compounds → letter-to-sound rules with a fallback stress rule. Every sample reports how each word was resolved.
- **Names:** words capitalised mid-sentence anywhere in the chapter are masked wherever they appear capitalised, so a character's name does not create false sound spikes.

## Mixing (P1)

### Transforms: free, instant, no model

```powershell
deck transform --list                         # every rule: safe, opinionated or user table
deck transform chapter.md -o clean.md         # the safe rules (quotes, dashes, whitespace)
deck transform chapter.md --enable tag.said_bookism,tag.drop_adverb -o out.md --report edits.json
deck suggest chapter.md                       # what the opinionated rules would change, line by line
```

Safe rules run by default; opinionated ones only when named. Dialogue, numbers, code, URLs, headings, project names and `locked` strings are never edited. Every edit is logged with its byte span.

### Profiles: "how far is this chapter from my usual?"

```powershell
deck profile build --name mine ch01.md ch02.md ch03.md   # stored in ~/.prosedeck/profiles
deck compare ch04.md --profile mine               # robust z per signal, and the passages that sit outside the usual range
deck suggest ch04.md --profile mine
deck correlate --profile mine                     # which signals move together (advisory)
```

`deck correlate` reads a table stored when the profile is built: Spearman r between every pair of signals over aligned sentences (a window signal's value on a sentence is the mean of the windows covering it), per stream, with a 95% interval from resampling whole chapters (three or more chapters). Pairs at |r| ≥ 0.75 are marked as largely overlapping. Nothing is dropped: it tells you which sliders pull the same way. Profiles built before P2 have no table; rebuild them.

### One-shot mix: text in, best-guess text out

```powershell
deck mix chapter.md -r echo.near=-1 -r sentence.contrast=+0.5 --provider anthropic --dry-run
deck mix chapter.md --preset examples/tighten.toml -o mixed.md --report mix.json
```

1. The transforms run first.
2. Each target moves a signal by a number of robust standard deviations of *this* chapter (`-1` = one deviation down).
3. Only the paragraphs that miss the target are sent ("islands"), batched into about one call per 1,500 words. If most of a scene needs work, the whole scene goes, in chunks that carry the previous chunk's ending as context.
   A mix that trims adjectives (`-r orn.adj_density=-1`) also tells the model to cut only filler ("little", "great", "lovely") and to leave comparisons, colours and deliberate emphasis alone, even if the target is missed. That is an instruction, not something the gate can check.
4. The **score gate** checks each returned paragraph for changed names, numbers (digits, and most spelled-out ones, such as "twelve", "a third go" or "half the crew"; "one", "once" and "a second go" are not checked, since those words are usually not numbers), negations, speaker attributions or quoted dialogue, and for copying another paragraph. A paragraph that fails is put back as it was and the rest of its island is judged without it; the whole island goes back if the reply is malformed or most of its changes fail. An island is also put back if it changes length too much, does not move the target, overshoots the band, or pushes another signal out of range. The result is never worse on the objective than the transformed text.
5. `--repair 1` makes one more call for the rejected islands, telling the model why they were rejected.

**Three kinds of target.** Any mix can combine them:

| Kind | Command line | Means |
|---|---|---|
| relative | `-r echo.near=-1` | Move the signal by that many robust deviations of this chapter. |
| profile | `-t echo.near=profile:mine` | Bring the chapter into a stored profile's usual range (its middle half, p25–p75, around the profile's average; each side at least half of `tolerance` × the profile's spread), while keeping the profile's **envelope**: how much its passages vary, how often they spike outside its usual range, and how much each passage follows the last. Mixing only towards the average would flatten the prose, so the envelope's distance is part of the objective (`envelope_weight`, default 0.5) and the target only counts as met when the envelope is close too: a chapter that is in range but too even is asked to vary more (in at most 40% of its passages, the flattest first, never as a whole-scene rewrite), and one that is too spiky to bring its extremes in. With `envelope_weight = 0` the envelope is off: only the range counts. A completely flat rewrite scores as far from the envelope, not as a match. The direction is judged after the transforms, so a transform that carries the chapter past the profile is corrected the other way. The profile must be built with the same configuration and dictionaries, and for the grammar-based signals the same POS model. |
| curve | `--curve shape.toml` | A move that changes along the chapter, set by control points: more tension towards the end, calmer at the start. The chapter is judged in tenths, each sample against the curve at its own position. Only paragraphs in a tenth that is off the curve are sent, each asked to move the way its tenth must, so one island can be asked to go up in one place and down in another. A tenth that loses all its samples counts as far off, so cutting a sentence cannot win. |

For every kind, the gate keeps an island only if it moves at least one of its targets the right way (for a curve or profile: brings the chapter closer to it) and moves none the wrong way, and the islands kept together must not take any curve or profile target further away (one already met only has to stay met). A rewrite that removes every measurement of a target, or of a stretch of a curve, is refused. Measurements are compared where they sit in the transformed chapter, so text that merely shifts because an earlier island grew does not count as moved. Directions are judged after the transforms for every kind. A repair round (`--repair 1`) only retries islands with a target the kept rewrites have not met and still need moving the planned way, with the plan's original brief. A curve stretch counts as measured if any sentence or window still overlaps it. "Vary more" and "even out" requests go to at most 40% of their candidate passages, spread through the chapter.

A curve file lists only `[[target]]` tables (any other section is an error rather than being ignored); a preset can hold curve targets too. `at` is `start`, `end`, a paragraph (`¶12`), the start of a scene (`scene 2`) or a fraction of the chapter (`0.7`), and `delta` is in robust deviations of this chapter, interpolated in between. Paragraph and scene points name the original's paragraphs and scenes and are carried through the transforms' edits; after model rewrites they are approximate (rewrites change lengths), and two points at the same place must agree:

```toml
[[target]]
signal = "sentence.length"
kind = "curve"
points = [{ at = "start", delta = -1 }, { at = "0.7", delta = 1 }, { at = "end", delta = 0 }]
```

In a preset, a profile target is `kind = "profile"` with `profile = "mine"`. Targets given on the command line replace a preset's for the same signal; two on the command line for the same signal are an error. Over `--stdio`, profiles are named by their stored name only, never a path, and the replay provider (which reads a named file) is refused. On Chapter 71's GLM draft, against a profile of the other two drafts, a dry run finds nearby repetition far outside the profile's range (0.079 against 0.014–0.036) and sentence length already within it, so only the repetition is sent.

`--dry-run` shows the plan and the estimated cost and makes no calls. `--max-calls` and `--max-cost` stop a run before it overspends: before each call the run reserves what that call could cost (its whole output allowance, including room for reasoning, and a generous estimate of its input; a cap is firm in practice but not a guarantee, and a run that ends over it says so), and calls that fail after being billed still count (`--max-calls` counts billed calls; a request the provider turns away unbilled, such as a rate-limit reply, is retried at most twice and not counted). Reasoning ("thinking") tokens are not in the estimate, so expect the real cost to be higher; `--effort low` keeps them down. Anthropic models have built-in list prices; for other providers give `--price-in` and `--price-out` (per million tokens) to use `--max-cost`. Replies are cached under `~/.prosedeck/cache` (`deck cache clear` empties it), so re-running the same mix costs nothing. `examples/tighten.toml` is a commented preset.

**Choosing a model.** `deck models` lists what you can use, by company, with live prices in dollars per million tokens: OpenRouter's catalogue by default (no key needed), or `--provider anthropic` / `--provider openai` for what your own key offers. `--company openai` narrows it, `--json` is for other programs. Lists are kept for a day in `~/.prosedeck/cache/models` (`--refresh` fetches again); if a provider cannot be reached, the older list is used and says so.

- Listed: text models on the chat endpoint, with a known price, a reply-length limit (the cost cap relies on it) and room for a 12,000-token reply. OpenAI direct shows those of your models that OpenRouter also lists on these terms, since OpenAI gives no prices. Left out: free variants (they may keep or train on what they are sent), `-latest` aliases, batch variants, routers that choose a model for you, and search models. Any id still works with `--model`, with `--price-in` and `--price-out` for the cap.
- Where a price depends on the time of day, the dearest is shown and used for estimates and the cap. OpenRouter may pass a request to one of several hosts at different prices, so each request says to charge no more than the prices the run was given; if no host will, the call fails and says so. Dearer prices for prompts of 100,000 tokens or more are not shown (a mix sends a few thousand at a time).
- The AI score is the [Artificial Analysis](https://artificialanalysis.ai) Intelligence Index, read from the daily copy kept by [openrouter-claude](https://github.com/SoulFireMage/openrouter-claude) and shown only where the names match exactly. It tests reasoning, not prose.

**Providers and keys.** `anthropic` (default model `claude-opus-5-5`), `openrouter`, `openai` (or any OpenAI-compatible server via `--base-url`), and `replay` (replies from a JSON file, for tests). Keys come only from `ANTHROPIC_API_KEY`, `OPENROUTER_API_KEY` or `OPENAI_API_KEY`, or from `~/.prosedeck/keys.toml`: `deck keys init` creates that file as a commented template to paste keys into, and `deck keys status` shows which providers have a key. There are no key flags, and keys are never printed, logged or cached; anything key-shaped in an error message is redacted. The `anthropic` and `openrouter` providers only talk to their official addresses. A custom `--base-url` never receives an official key: it uses `PROSEDECK_COMPAT_API_KEY` or `compatible = "…"` in `keys.toml`.

### Review mode: choose patch by patch

```
deck mix chapter.md --mode review -r echo.near=-1 --out patches.json
deck apply chapter.md --patches patches.json --accept "T:*,1.1,2.1" --out chapter-mixed.md
```

Review mode plans the same islands as one-shot, then asks for several candidate rewrites of each batch (`--candidates`, default 4, at most 6), each with a different approach: light, balanced, bold, read-aloud, plain and close to the author's wording. Every candidate is checked and scored **on its own** against the transformed chapter, with the same hard checks and gate as one-shot; those that pass become patches, ranked best first by how much they improve the objective. The meaning judge (on by default here; `--no-judge` to skip it) reads each island's best two (`judge_top`) and reports changes of agency, facts, chronology, implication, viewpoint or voice. It flags; it does not remove: the choice is yours. Nothing is applied: the output is a patch set (JSON) holding the chapter's hash, each patch's byte range, expected text and replacement, its score change, target moves, warnings and verdict, plus the transforms as patches of their own (`T:rule`), and the candidates the gate refused, with why.

`deck apply` splices the accepted patches into the chapter: `3.1` is island 3's best candidate, `T:*` every transform, `*` every island's best. A patch set is treated as data: `apply` rebuilds the review's transformed text from the chapter and the embedded preset and refuses the set unless it matches (the same transformed text, the same transform list, every patch's expected text at its byte range, unique ids, no empty passages, finite scores and profile figures). It also refuses a chapter that has changed, two alternatives for one passage, and analysis settings or dictionaries other than those the patches were scored with. Exactly the accepted transforms run (none, if none are accepted); the automatic a/an and spacing repairs run with the rule that caused them and are not a choice of their own. Each patch is traced back through the review's transforms to the original and forward through those that ran, and applied only if its expected text is exactly there; otherwise it is skipped as stale, never moved to a passage that happens to read the same. A transform whose edits differ from those reviewed (more, fewer, or in other places, because one left out made room for it) is named in a warning. A patch is also skipped if, with a transform left out, its passage no longer runs whole paragraphs (a paragraph split left out, say). Accepted patches are applied from the end backwards, and the result is rescored as a whole the same way review scored each patch (measurements in replaced passages are placed back on their old span, so a curve target is not shifted by a longer paragraph), with a warning when they work against each other.

Review's patch set embeds only what scoring needs from a profile (the target signals' statistics and the compatibility hashes), not its chapter list or correlations. `--out` must not be the chapter itself, nor the `--report` file.

`--judge` also works in one-shot mode: each kept island is read, those that change meaning are dropped, and the rest are gated again (an island reverted only alongside a refused one gets another chance, and is judged in turn; a repair only replaces the first attempt if it passed). A judge call that fails leaves its island kept, with a warning, and the report's `judge` line says how many kept islands were read, refused, or kept without a verdict.

Spending: replies already in the cache are free and are served even when a cap has been reached. Before each call that goes out, a reservation is made: every output token allowed, and an input estimate of at least one token per two bytes of prompt, more than tokenisers use on prose. That makes `--max-cost` a firm cap in practice, but not a guarantee; a run that ends over it says so in a warning. If a Claude model declines a passage, a run without a cap lets Anthropic try another of its models, and counts both; with a cap the passage is left as it was, since the second attempt is not in the reservation. A one-shot estimate covers the first round; with `repair = 1` a note gives the most the repair round can add. Prices filled in from the built-in Anthropic list follow the model when it is changed (each price separately, even in a saved preset); prices you give stay. No output or report is ever written over an input: the chapter (except one-shot's or apply's own text, by choice), the preset, the configuration (including an automatic `deck.toml`), curve, replay, profile or patch files; and every file is written as a new file renamed into place, never through a link. Over `--stdio`, `base_url` is refused, so another program cannot send a stored key to a server of its choosing.

On Chapter 71's GLM draft, a capped live review with GLM 5.4 (4 candidates, the judge on) cost $0.14 for 12 calls. Every candidate passed the gate and the judge approved the four it read; applying each island's best with the transforms brought nearby repetition from 0.079 to 0.054, into its band.

### For other programs: `deck --stdio`

One JSON request per line on standard input, one JSON response per line out. The dictionary loads once.

```json
{"id": 1, "op": "mix", "mode": "oneshot", "text": "…", "preset": {"target": [{"signal": "echo.near", "delta": -1}], "provider": {"name": "anthropic", "model": "claude-opus-5-5"}}}
```

Ops: `ping`, `analyze`, `transform`, `mix` (with `"dry_run": true` for an estimate; `"mode": "review"` returns `{"patches", "calls", "estimate", "actual"}`), `apply` (`{"text", "patches", "accept": ["1.1", "T:*"]}`, no model calls), and for front-ends `signals` (the catalogue), `rules` (transforms with their safety class), `profiles`, `compare` (`{"text", "profile"}`) and `keys` (which providers have a key and where it comes from; never the key). Each island in a mix report carries `span`, its byte range in the output text. Responses are `{"id", "ok": true, "result"}` or `{"id", "ok": false, "error"}`.

### Where P1 differs from the spec

- `typo.quote_style` and `lex.contractions` are left out of `deck suggest`: they are a direction the author chooses, not a fix.
- Two transforms (`punct.semicolon_to_stop`, `lex.intensifiers`) and `phrase_map` entries with a `pos` constraint need the POS model; without it, naming them is an error, not a silent no-op.
- Review mode generates candidates per batch of islands, not per span of 1–5 sentences (spec §8.6), so it reuses one-shot's planning, prompts and gate. The judge uses the same provider and model as the candidates.
- In review mode a changed negation or speech-attribution count still rejects a candidate (spec §8.6 makes them warnings there). A flipped "not" is the costliest change to miss when skimming patches; set `hard_negation = false` or `hard_attribution = false` to see such candidates with a warning instead.
- Profiles do not yet store per-signal coverage (spec §7).

## A first trial

Three models' drafts of the same chapter (about 3,000 words each) took about 10 ms each to analyse, plus 0.2 s to load the dictionary. The clearest separation was `echo.near`: one draft repeated nearby word stems about three times as often as the other two (7.9% of content words, against 2.7% and 2.6%). That is the kind of accidental repetition an editor removes by hand.

## A first live mix

Chapter 71's GLM draft, with one target: `-r echo.near=-1` (cut nearby repetition by one deviation). The chapter went as two islands (it needed work throughout).

| Model | Cost | Result |
|---|---|---|
| Claude Opus 5.5 via Anthropic (effort medium) | $0.29 | Second half kept, first half rejected (a dropped negation in one paragraph; this run predates paragraph-level restores). Echo 0.079 → 0.074 |
| GLM 5.4 via OpenRouter (effort low) | $0.04 | Both halves kept, one paragraph restored. Echo 0.079 → 0.058, inside the target band |

The repetition does come down, and some edits are real improvements (a repeated word replaced by a pronoun, a stray echo fixed). Others are thesaurus swaps that flatten the voice. That is the risk the spec names: moving a number is not the same as improving the prose. Judging that, chapter by chapter, is the point of the P1 experiment. The first GLM attempt (before the reasoning headroom fix) was cut off at the token limit on both calls, cost $0.05 and changed nothing.

## The desktop app

`gui/ProseDeck` is a WPF app (.NET 10, Windows 11) that drives the engine through `deck --stdio`. Build the engine first, then:

```powershell
cargo build --release
dotnet run --project gui/ProseDeck -- path\to\chapter.md
```

It finds `deck.exe` next to itself, under `target/release` or `target/debug`, or at `PROSEDECK_ENGINE`. Open a chapter (or drop one on the window) and pick a signal on the left:

- **Waveform.** The signal across the chapter: raw windows as dots, the smoothed line, this chapter's median (dashed) and usual range (shaded). Click the plot to jump to that passage; *Next outlier* walks the passages outside the usual range.
- **Heat-map.** The manuscript is shaded where the selected signal runs low (blue) or high (orange) for this chapter.
- **Mixer.** Move the slider to set a target for the signal (in deviations of this chapter; several signals can have targets at once), tick the free transforms you want, choose an account, company and model from the lists (prices are filled in; *Refresh* fetches them again), then *Transform* (free), *Estimate* (free, shows the plan and cost) or *Mix*. Mix asks before spending.
- **Result.** The result's waveform is drawn over the original, changed paragraphs have a green margin bar and show the original on hover, and *Show original* flips back. *Keep result* replaces the text on screen (then *Save as…*); *Discard* drops it. The panel lists each passage sent to the model with what happened to it; click one to jump there.
- **Review.** Tick *Review mode* and choose how many candidates (2 to 6); the Mix button becomes *Review*, and *Estimate* shows the review's cost (several times a one-shot mix). A review lists each passage with *Keep the original* and its candidate rewrites, best first, each with its approach, score change (lower is better), the judge's verdict and any notes, and the free changes as boxes of their own. Each passage starts on the best candidate the judge did not object to. Every change of choice previews the whole result at once, free (the engine's `apply`, no model): waveform, changed paragraphs and target figures. A choice that cannot go in (a rewrite written on quote-tidied text, with the quotes unticked, say) says why on its passage. *Show* selects the chosen passage in the text (the first place it occurs). *Keep result* or *Save as…* adopts the preview once it shows the latest choices; *Discard* closes the review; *Save patches…* writes the whole review (every candidate) as a patch file for `deck apply`, never over the chapter or into the app's folder (`PROSEDECK_HOME` or `~/.prosedeck`). Each of these, and closing the review or the window, opening another chapter, *Transform* or a new run, asks first while the paid candidates are unsaved. The app reviews a chapter as .NET reads it (Unix line endings, no byte-order mark); `deck apply` accepts the file on disk when it differs only in those ways, and keeps its line endings and mark. A *Max cost* of 0 sends nothing to a model, whatever the prices: only replies already in the cache are used. A cap with both prices at 0 is refused, since it could not limit anything. *Save patches…* offers to save the text too when no file holds it in a form `deck apply` accepts (not saved yet, saved as UTF-16, or mixed line endings on disk); a file that is not UTF-8 or UTF-16 text is not opened, since it would be read with damaged characters, since the patches apply only to that text. Saving the result while closing writes a copy and still asks about the text.

Settings (provider, model, prices, ticked rules) are kept in `~/.prosedeck/gui.json`. Keys stay in `keys.toml` and never pass through the app.

## Layout

```
crates/deck-core   analysis, transforms, profiles, mix planning and the score gate (no I/O)
crates/deck-mix    model providers, reply cache and the one-shot run
crates/deck-cli    the `deck` binary
crates/deck-train  offline POS training (`deck-train-pos`), not part of the `deck` binary
gui/ProseDeck      the Windows desktop app (WPF, talks to `deck --stdio`)
examples/          an example mix preset
scripts/           asset download
spec_v2.md         the specification
debate/            the design debate (spec v1, three rounds, prompts)
```

## Licence

MIT. See [LICENSE](LICENSE).
