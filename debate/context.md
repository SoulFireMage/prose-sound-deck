# Debate context: what the author actually wants

The author (the owner) is a fiction author running a multi-model book pipeline called TaleFlare (models draft chapters; Claude and other models fix them).
`spec_v1.md` is a first-draft spec written by Neon (Gemini 4 Neon) on the web. It is an opening position, not settled.

## Goals, in the author's words, paraphrased
1. A working local implementation, probably in Rust, on his Windows PC.
2. A command-line tool that exposes every "slider" (axis, window size, weight, target) and gives outputs from it.
3. Possibly a GUI in any language suited to GUIs (does not have to be Rust) for experimenting.
4. End goal: use it inside TaleFlare. A separate session will do that integration; this project must give it a clean contract.
5. "Sound-mix" existing chapters: take a chapter, see its waveforms, and push it toward a target sound.
   Edits may be deterministic where possible, or small LLM requests down to sentence level,
   using a user-supplied key: OpenRouter, Anthropic (Claude) and similar, as his other projects do.

## Participants
- Claude (Opus 5.5, Claude Code): moderator, writes the merged spec v2 and will build it.
- Neon (Gemini 4 Neon, via the Antigravity CLI): author of spec v1.
- Astra (GPT 6.3 Astra, via Codex CLI): independent reviewer.

## Rules for the debate
- Be concrete: name algorithms, crates, libraries, data sets, failure cases, numbers.
- Disagree where you disagree. Do not just agree with the previous speaker.
- Separate "measuring" from "mixing" (changing text). Say which of your points apply to which.
- Keep each response under about 1500 words. Use Markdown headings.
