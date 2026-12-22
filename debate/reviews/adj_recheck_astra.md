1. **High — `crates/deck-core/src/mix.rs:2172–2175`**. Changing “a twenty-one-year-old” to “a twenty-year-old” passes the gate. Both yield `["twenty"]`. Likewise, “a half-mile walk” can become “a mile walk”. Recognise numeric prefixes of age and measurement compounds while retaining the exclusions for idiomatic compounds.

2. **Medium — `crates/deck-core/src/mix.rs:2183–2187`**. Changing “She chose the first.” to “She chose the second.” passes because both ordinals require a following word. Allow definite and possessive ordinals at punctuation or paragraph boundaries. Add regression tests for both.

3. **Medium — `crates/deck-core/src/mix.rs:2189`**. Changing “at half past six” to “at six” passes, shifting the time by thirty minutes. Count `half` before `past`, as the existing quarter rule already does.

Fix first