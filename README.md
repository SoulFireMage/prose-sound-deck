# Prose Sound Deck

A deterministic prose analyser that measures how a chapter *sounds*: consonant texture, assonance, alliteration, sentence rhythm, pause friction, echo, concreteness and page air. It outputs **waveforms** (time series mapped to exact byte spans of the source), not single chapter averages.

It is the measuring half of a planned **prose mixer**: put a chapter in, set sliders, get a changed chapter out. The full design is in [spec_v2.md](spec_v2.md). It was worked out in a three-way debate between Claude (Opus 5.5), Gemini 4 Neon and GPT 6.3 Astra; the transcripts are in [debate/](debate/).

## Status: P0 (the analyser)

| Phase | What | State |
|---|---|---|
| **P0** | Preprocessor, pronunciation chain, Tier 1 signals, `deck analyze` | **Built** |
| P1 | Profiles, `compare`, deterministic transforms, one-shot mix mode | Planned |
| P2 | Native POS tagger, more signals, local web viewer | Planned |
| P3 | Review mode, profile and curve targets | Planned |

The core crate makes no network, LLM or file calls. Everything is deterministic: the same text, assets and config always give the same output.

## Build

Requires a recent stable Rust (built and tested with 1.100).

```powershell
./scripts/fetch-assets.ps1      # downloads CMUdict and the Brysbaert concreteness list into ./assets (git-ignored)
cargo build --release
cargo test
```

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

## Signals (P0)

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

`deck signals` gives the exact definition of each. Signals are computed for three **streams**: `all`, `narration` and `dialogue`. Filtered streams never bridge excluded text unless `stream_bridge = true`.

### How it works
- **Preprocessing:** Markdown is removed with an offset map back to the original bytes. The sentence segmenter is fiction-aware: `"Really?" Mara asked.` is one sentence, `"Leave." She sighed.` is two, and interrupted speech, abbreviations and initials are handled. British single-quote dialogue is resolved against apostrophes, in auto mode per paragraph as well.
- **Pronunciation:** project override → CMUdict → UK→US spelling variants → hyphen split → stem recovery with allomorphs (*wanted* = *want* + /ɪd/) → prefix recovery and closed compounds → letter-to-sound rules with a fallback stress rule. Every sample reports how each word was resolved.
- **Names:** words capitalised mid-sentence anywhere in the chapter are masked wherever they appear capitalised, so a character's name does not create false sound spikes.

## A first trial

Three models' drafts of the same chapter (about 3,000 words each) took about 10 ms each to analyse, plus 0.2 s to load the dictionary. The clearest separation was `echo.near`: one draft repeated nearby word stems about three times as often as the other two (7.9% of content words, against 2.7% and 2.6%). That is the kind of accidental repetition an editor removes by hand.

## Layout

```
crates/deck-core   analysis library (no I/O)
crates/deck-cli    the `deck` binary
scripts/           asset download
spec_v2.md         the specification
debate/            the design debate (spec v1, three rounds, prompts)
```

## Licence

MIT. See [LICENSE](LICENSE).
