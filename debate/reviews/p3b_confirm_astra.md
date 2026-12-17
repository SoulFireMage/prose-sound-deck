## P3b final re-check

**Verdict — Hold for one remaining input-protection gap.** Both previous commit blockers are resolved.

| # | Verdict | Finding |
|---|---|---|
| 1 | ✅ Confirmed | All named writers use exclusive temporary files, rename and failure cleanup. |
| 2 | ⚠️ Partial | Explicit inputs are protected. Implicit configuration, preset-specified replay files and profile files remain exposed. All three named path tests are present. |
| 3 | ✅ Confirmed | Checked arithmetic, UTF-8 boundaries, empty replacements, zero lengths and paragraph counts are handled. |
| 4 | ✅ Confirmed | Gate, review and apply use equivalent edit distances and normalization. |
| 5 | ✅ Confirmed | Independent price provenance and strengthened round-trip assertions are present. |
| 6 | ✅ Confirmed | `Billed::Usage` preserves and prefers reported cost. |
| 7 | ⚠️ Partial | Interaction warning and CLI help are fixed. README lines 175 and 194 still claim the maximum possible cost is reserved. |

### Remaining findings

- **Blocker:** `cmds.rs:901–914` checks explicit arguments only. A dry-run report can still overwrite an automatically loaded `deck.toml`, for example. Protect resolved input paths before writing.
- **Outside P3b:** `main.rs:473` still uses `std::fs::write` for analysis output, retaining the hard-link vulnerability.
- **Minor:** The mixed-price test uses `4.0` as the explicit input price, identical to Opus's default. Use a distinct value to prove preservation.

**Fix the remaining input collision before committing.** The other findings can follow separately.

Static file review only. No commands or tests run, and neither excluded directory was opened.