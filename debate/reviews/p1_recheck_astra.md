**2 FIXED, 10 PARTLY.** Read-only review with offline checks using the existing debug executable. No Cargo build, network calls or credential access.

### Original findings

| # | Status | Evidence |
|---|---|---|
| 1 | PARTLY | `provider.rs:132–141,500–505` — Handwritten origin parsing disagrees with the HTTP client on backslashes. Any custom endpoint also receives the shared compatible credential. |
| 2 | PARTLY | `provider.rs:152,171,359–360` — Credentials shorter than eight characters escape redaction, and Anthropic refusal categories are interpolated verbatim. |
| 3 | PARTLY | `deck-mix/src/lib.rs:72–80,102–105` — Full output allowance is reserved, but estimated input × 1.3 + 64 remains an unenforced upper bound. |
| 4 | PARTLY | `provider.rs:198–222`, `lib.rs:119–126` — Billed failures count, but HTTP failures and internal retries still bypass `max_calls`. |
| 5 | FIXED | `preset.rs:261–270`, `mix.rs:1284–1289` — Finite, nonnegative validation and unrounded, finite cost calculations. |
| 6 | PARTLY | `mix.rs:1031–1039,1078–1092` — Paragraph style is preserved, but a second opener overwrites an unclosed quotation's start, losing protected dialogue. |
| 7 | PARTLY | `mix.rs:1126–1134` — Unicode lowercasing works, but possessives are stripped before lowercasing, so registered `Éva` in `ÉVA’S` is missed. |
| 8 | PARTLY | `mix.rs:1103–1113` — Signs and ordering improve, but `.5` → `5` and `5%` → `5` still compare equal. |
| 9 | PARTLY | `mix.rs:848–853,999–1009` — Membership and original-neighbour checks work, but two replacements can introduce identical new bodies. |
| 10 | PARTLY | `mix.rs:681–698,723–725` — Original malformed and unknown IDs are rejected, but `<pid="1">A.</p>` and unmatched trailing `</p>` pass. |
| 11 | PARTLY | `mix.rs:912–921,963–977` — Individual chapter overshoot is vetoed, but combined acceptance checks only the objective. |
| 12 | FIXED | `mix.rs:810–812,942,966,1352` — Candidate, combined and final objectives share the same edit-cost calculation. |

### New blockers

- **Unchanged repetitions defeat paragraph restoration.** `mix.rs:860–869,1001–1007` — Full scope, original finding 9's chapter with the river paragraph repeated twice. Shorten only the crate paragraph to eight words. Both unchanged repetitions count as failures, reverting the valid edit.
- **Protected Markdown gets corrupted.** `transform.rs:425–430` — Confirmed `He waved. <!-- wait\nend --> [see](https://site.example/a--b)` changes the URL to `a—b`. The comment-closing line skips subsequent masking.
- **Wrapped dialogue gets a reversed closing quote.** `transform.rs:1026–1028,1051` — Confirmed `"We really\nmust--" he said.` becomes `“We really\nmust—“ he said.`
- **Anthropic pricing differs by entry point.** `cmds.rs:538–548,735–741` — Confirmed `--stdio` dry run with `claude-opus-5-5`, `max_cost=1` and omitted prices fails validation. The equivalent CLI dry run succeeds.

VERDICT: fix first (1–4, 6–11, repetition handling, Markdown masking, wrapped quotes, stdio pricing).