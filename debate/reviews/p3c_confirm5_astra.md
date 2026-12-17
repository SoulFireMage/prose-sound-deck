1. **Confirmed.** Both UTF-32 BOMs are rejected before UTF-16 detection. Strict UTF-16 decoding rejects malformed surrogates and odd payload lengths.
2. **Confirmed.** Strict UTF-8 decoding, BOM handling and refusal paths are correct. No new issues found.

Static review only. No commands or tests run.

Clear to commit