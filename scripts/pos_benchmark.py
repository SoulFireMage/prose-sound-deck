"""POS benchmark on fiction (spec §10, P2 exit): the deck tagger against a spaCy baseline.

    .venv/Scripts/python -I scripts/pos_benchmark.py prepare ch1.md ch2.md ... --out trials/pos-bench
    (hand-check trials/pos-bench/sheet.txt: write corrections into trials/pos-bench/fixes.txt)
    .venv/Scripts/python -I scripts/pos_benchmark.py score --out trials/pos-bench

The output folder holds chapter text, so inside this repository it must be under trials/ (which
git ignores); anywhere outside the repository is fine.

`prepare` samples sentences (5-40 words) across the chapters with a fixed seed, as evenly as the
files allow, tags them with `deck tags --json` and with spaCy (en_core_web_sm), and lines spaCy's
tokens up with the engine's words: trailing clitics ('s, n't) are dropped, then a hyphenated word
takes its last token's tag and any other split word (cannot, gonna) its first token's, as the
trainer treats treebank multiword tokens. spaCy sees the chapter with a byte-order mark, ATX
heading lines (the engine's rule) and Markdown emphasis marks (* _ `) blanked to spaces, so
offsets still match. Other Markdown (Setext headings, links, mid-word markup) is not cleaned; it
is rare in prose, and words spaCy gives no token or shares between two engine words are counted.
Where the two taggers agree, that tag is the provisional gold; where they disagree, it is open.

The checker reads every sentence in sheet.txt and writes one line per gold tag that differs from
what the sheet shows, as `<sentence id> <word number> <TAG>`, into fixes.txt (a later line for the
same word wins). Every open word must be resolved there. fixes.txt is tied to its sample by a
fingerprint, so a new sample never inherits old corrections. `score` reports, for both taggers,
accuracy over all words and recall for each gold tag, then what the differences do downstream.
"""

import argparse
import hashlib
import json
import random
import subprocess
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TAGS = {"ADJ", "ADP", "ADV", "AUX", "CCONJ", "DET", "INTJ", "NOUN", "NUM", "PART", "PRON", "PROPN", "PUNCT", "SCONJ", "SYM", "VERB", "X"}
CONTENT = {"NOUN", "PROPN", "VERB", "ADJ", "ADV"}
INTENSIFIERS = {"very", "really", "rather", "somewhat"}
WH = {"where", "when", "how"}
# deck_core::pos::coarse: the classes syntax.pos_parallel compares.
COARSE = {"NOUN": "N", "PROPN": "N", "PRON": "N", "NUM": "N", "VERB": "V", "AUX": "V", "ADJ": "M", "ADV": "M",
          "ADP": "F", "DET": "F", "CCONJ": "F", "SCONJ": "F", "PART": "F"}
PARALLEL_SPAN = 12


def deck_exe():
    for p in (ROOT / "target/release/deck.exe", ROOT / "target/release/deck"):
        if p.is_file():
            return str(p)
    sys.exit("build the engine first: cargo build --release")


def is_clitic(form):
    f = form.lower().replace("’", "'")
    return f.startswith("'") or f in ("n't", "nt")


def for_spacy(text):
    """The chapter as spaCy should see it: the same length, with markup the engine strips blanked."""
    text = text.replace("\ufeff", " ")
    lines = []
    for line in text.split("\n"):
        lines.append(" " * len(line) if is_heading(line) else line)
    return "\n".join(lines).translate(str.maketrans("*_`", "   "))


def is_heading(line):
    """deck_core::text::is_heading: one to six # and a space."""
    t = line.lstrip()
    hashes = len(t) - len(t.lstrip("#"))
    return 1 <= hashes <= 6 and t[hashes:].startswith(" ")


def spacy_tag(word, toks):
    toks = list(toks)
    while len(toks) > 1 and is_clitic(toks[-1].text):
        toks.pop()
    if not toks:
        return None
    return toks[-1].pos_ if "-" in word or len(toks) == 1 else toks[0].pos_


def check_out_dir(out_dir):
    out = out_dir.resolve()
    if out.is_relative_to(ROOT) and not out.is_relative_to(ROOT / "trials"):
        sys.exit(f"{out_dir} is inside the repository: the benchmark holds chapter text, so put it under trials/ or outside the repository")
    for name in ("bench.json", "sheet.txt", "fixes.txt"):
        if (out_dir / name).is_symlink():
            sys.exit(f"{out_dir / name} is a link; the benchmark only writes plain files")


def fingerprint(rows):
    return hashlib.sha256(json.dumps(rows, ensure_ascii=False, sort_keys=True).encode("utf-8")).hexdigest()[:16]


def quotas(sizes, n, rng):
    """Split n places across pools of the given sizes as evenly as they allow."""
    want = [0] * len(sizes)
    left = min(n, sum(sizes))
    order = list(range(len(sizes)))
    rng.shuffle(order)
    while left:
        open_ = [i for i in order if want[i] < sizes[i]]
        share = max(1, left // len(open_))
        for i in open_:
            take = min(share, sizes[i] - want[i], left)
            want[i] += take
            left -= take
            if not left:
                break
    return want


def prepare(args):
    import spacy

    if args.n <= 0:
        sys.exit("--n must be positive")
    out_dir = Path(args.out)
    check_out_dir(out_dir)
    fixes = out_dir / "fixes.txt"
    if fixes.exists() and not args.force:
        if any(line.split("#", 1)[0].strip() for line in fixes.read_text(encoding="utf-8-sig").splitlines()):
            sys.exit(f"{fixes} already holds hand corrections for an earlier sample; use another --out, or --force to discard them")
    nlp = spacy.load("en_core_web_sm")
    rng = random.Random(7)
    pools = []
    for path in args.files:
        raw = Path(path).read_bytes()
        out = subprocess.run([deck_exe(), "tags", "--json", path], capture_output=True, check=True).stdout.decode("utf-8")
        sents = [json.loads(line) for line in out.splitlines() if line.strip()]
        candidates = [s for s in sents if 5 <= len(s["words"]) <= 40]
        rng.shuffle(candidates)
        pools.append((path, raw.decode("utf-8"), candidates))
    want = quotas([len(c) for _, _, c in pools], args.n, random.Random(11))
    rows = []
    missing = shared = 0
    for (path, text, candidates), k in zip(pools, want):
        if not k:
            continue
        # The engine reports UTF-8 byte offsets into the file; spaCy works in characters.
        char_at = {}
        b = 0
        for ci, ch in enumerate(text):
            char_at[b] = ci
            b += len(ch.encode("utf-8"))
        char_at[b] = len(text)
        doc = nlp(for_spacy(text))
        for s in sorted(candidates[:k], key=lambda s: s["index"]):
            a, z = char_at[s["span"][0]], char_at[s["span"][1]]
            words = []
            used = Counter()
            for j, w in enumerate(s["words"]):
                span = doc.char_span(char_at[w["span"][0]], char_at[w["span"][1]], alignment_mode="expand")
                toks = [t for t in (span or []) if t.pos_ not in ("PUNCT", "SPACE")]
                used.update(t.i for t in toks)
                sp = spacy_tag(w["text"], toks)
                missing += sp is None
                # What lies between this word and the next: the intensifier rule needs them adjacent.
                nxt = s["words"][j + 1]["span"][0] if j + 1 < len(s["words"]) else w["span"][1]
                # transform.rs next_tight: only ordinary spaces, tabs and line breaks between them.
                gap = text[char_at[w["span"][1]]:char_at[nxt]]
                tight = j + 1 < len(s["words"]) and bool(gap) and all(c in " \t\r\n" for c in gap)
                words.append({"text": w["text"], "deck": w["tag"], "spacy": sp, "number": w["number"],
                              "dialogue": w["dialogue"], "tight": tight})
            shared += sum(1 for c in used.values() if c > 1)
            rows.append({"file": Path(path).name, "index": s["index"], "scene": s["scene"], "text": " ".join(text[a:z].split()), "words": words})
    for i, r in enumerate(rows, 1):
        r["id"] = f"s{i:03d}"
    out_dir.mkdir(parents=True, exist_ok=True)
    fp = fingerprint(rows)
    bench = {"fingerprint": fp, "alignment": {"words_without_spacy_token": missing, "spacy_tokens_shared_by_words": shared}, "rows": rows}
    (out_dir / "bench.json").write_text(json.dumps(bench, ensure_ascii=False, indent=0), encoding="utf-8")
    with open(out_dir / "sheet.txt", "w", encoding="utf-8") as f:
        f.write("# word/TAG where the taggers agree; word/deck|spacy? where they disagree (- = spaCy had no token).\n")
        for r in rows:
            parts = []
            for k, w in enumerate(r["words"], 1):
                d, sp = w["deck"], w["spacy"]
                parts.append(f"{k}:{w['text']}/{d}" if d == sp else f"{k}:{w['text']}/{d}|{sp or '-'}?")
            f.write(f"{r['id']} {r['text']}\n    {' '.join(parts)}\n")
    fixes.write_text(f"# sample {fp}\n# <sentence id> <word number> <GOLD TAG>, one per line; a later line wins\n", encoding="utf-8")
    nwords = sum(len(r["words"]) for r in rows)
    open_ = sum(1 for r in rows for w in r["words"] if w["deck"] != w["spacy"])
    short = f" (only {len(rows)} eligible: asked for {args.n})" if len(rows) < args.n else ""
    print(f"{len(rows)} sentences{short} from {sum(1 for k in want if k)} of {len(want)} files, {nwords} words, {open_} to resolve")
    print(f"alignment: {missing} words without a spaCy token, {shared} spaCy tokens shared by two words")


def load(out_dir):
    bench = json.loads((out_dir / "bench.json").read_text(encoding="utf-8"))
    rows = bench["rows"]
    if fingerprint(rows) != bench["fingerprint"]:
        sys.exit("bench.json has been edited since it was prepared")
    valid = {(r["id"], k) for r in rows for k in range(1, len(r["words"]) + 1)}
    fixes = {}
    tied = False
    for no, line in enumerate((out_dir / "fixes.txt").read_text(encoding="utf-8-sig").splitlines(), 1):
        if line.startswith("# sample"):
            head = line.split()
            if len(head) != 3 or head[2] != bench["fingerprint"]:
                sys.exit(f"fixes.txt line {no}: these corrections belong to another sample")
            tied = True
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        parts = line.split()
        if len(parts) != 3 or not (parts[1].isascii() and parts[1].isdigit()):
            sys.exit(f"fixes.txt line {no}: expected '<sentence id> <word number> <TAG>'")
        sid, k, tag = parts[0], int(parts[1]), parts[2]
        if tag not in TAGS:
            sys.exit(f"fixes.txt line {no}: unknown tag {tag}")
        if (sid, k) not in valid:
            sys.exit(f"fixes.txt line {no}: {sid} has no word {k}")
        fixes[(sid, k)] = tag
    if not tied:
        sys.exit("fixes.txt has no '# sample' line, so it cannot be matched to this sample")
    return bench, rows, fixes


def score(args):
    bench, rows, fixes = load(Path(args.out))
    words = []  # (sentence id, word, deck, spacy, gold, number, dialogue, tight to the next word)
    unresolved = []
    changed = 0
    for r in rows:
        for k, w in enumerate(r["words"], 1):
            d, sp = w["deck"], w["spacy"]
            gold = fixes.get((r["id"], k), d if d == sp else None)
            if gold is None:
                unresolved.append(f"{r['id']} word {k}")
                continue
            changed += d == sp and gold != d
            words.append((r["id"], w["text"], d, sp, gold, w["number"], w["dialogue"], w["tight"]))
    if unresolved:
        sys.exit(f"{len(unresolved)} words unresolved, e.g. {', '.join(unresolved[:5])}")
    if not words:
        sys.exit("the sample is empty")
    n = len(words)
    al = bench["alignment"]
    print(f"{len(rows)} sentences, {n} words; {changed} words where both taggers agreed were corrected by hand")
    print(f"alignment: {al['words_without_spacy_token']} words without a spaCy token (scored as wrong for spaCy), "
          f"{al['spacy_tokens_shared_by_words']} spaCy tokens shared by two words")
    cols = ("ADJ", "ADV", "NOUN", "VERB", "PROPN")
    gold_n = Counter(x[4] for x in words)
    adv_nw = [x for x in words if x[4] == "ADV" and x[1].lower() not in WH]
    print("\nAccuracy over all words, then recall for each gold tag (the share of words with that hand tag the tagger got):")
    print(f"{'':8}{'all':>9}" + "".join(f"{t:>9}" for t in cols) + f"{'ADV-wh':>9}")
    print(f"{'(n)':8}{n:>9}" + "".join(f"{gold_n[t]:>9}" for t in cols) + f"{len(adv_nw):>9}")
    for name, col in (("deck", 2), ("spacy", 3)):
        cells = [f"{sum(x[col] == x[4] for x in words) / n * 100:8.1f}%"]
        for t in cols:
            hit = sum(1 for x in words if x[4] == t and x[col] == t)
            cells.append(f"{hit / gold_n[t] * 100:8.1f}%" if gold_n[t] else f"{'-':>9}")
        cells.append(f"{sum(x[col] == 'ADV' for x in adv_nw) / len(adv_nw) * 100:8.1f}%" if adv_nw else f"{'-':>9}")
        print(f"{name:8}" + "".join(cells))
    print("(ADV-wh: adverbs other than where/when/how, which EWT, and so this tagger, call ADV and spaCy does not)")
    print("\nPrecision (the share of words given the tag that have it by hand) and F1:")
    print(f"{'':8}" + "".join(f"{t + ' P':>9}{t + ' F1':>9}" for t in cols))
    for name, col in (("deck", 2), ("spacy", 3)):
        cells = []
        for t in cols:
            said = sum(1 for x in words if x[col] == t)
            hit = sum(1 for x in words if x[col] == t and x[4] == t)
            p = hit / said if said else 0.0
            r = hit / gold_n[t] if gold_n[t] else 0.0
            cells.append(f"{p * 100:8.1f}%" if said else f"{'-':>9}")
            cells.append(f"{2 * hit / (said + gold_n[t]) * 100:8.1f}%" if said + gold_n[t] else f"{'-':>9}")
        print(f"{name:8}" + "".join(cells))
    downstream(words)


def downstream(words):
    """What the tagging differences do to the POS signals and the intensifier head test.

    Densities follow the engine's family 13 rule: content words are those tagged NOUN, PROPN,
    VERB, ADJ or ADV that are not numbers, and the counts are taken within them. They are pooled
    over the sampled sentences, which are not contiguous, so they show bias, not how well a
    passage-level waveform is kept.
    """
    print("\nPooled densities over the sample, per 100 content words:")
    print(f"{'':8}{'adj':>8}{'adv':>8}")
    for name, col in (("deck", 2), ("spacy", 3), ("gold", 4)):
        content = [x for x in words if x[col] in CONTENT and not x[5]]
        if not content:
            print(f"{name:8}{'-':>8}{'-':>8}")
            continue
        adj = sum(1 for x in content if x[col] == "ADJ") / len(content) * 100
        adv = sum(1 for x in content if x[col] == "ADV") / len(content) * 100
        print(f"{name:8}{adj:8.1f}{adv:8.1f}")
    # Family 9 compares the coarse classes of two sentences' first 12 words.
    by_sentence = {}
    for x in words:
        by_sentence.setdefault(x[0], []).append(x)
    print(f"\nSentence openings (first {PARALLEL_SPAN} words in the coarse classes N/V/M/F/O that syntax.pos_parallel compares):")
    for name, col in (("deck", 2), ("spacy", 3)):
        right = total = whole = 0
        for ws in by_sentence.values():
            # A word spaCy gave no token counts as wrong, never as a lucky "O".
            ok = [x[col] is not None and COARSE.get(x[col], "O") == COARSE.get(x[4], "O") for x in ws[:PARALLEL_SPAN]]
            right += sum(ok)
            total += len(ok)
            whole += all(ok)
        print(f"{name:8}{right / total * 100:6.1f}% of opening words in the right class; "
              f"{whole} of {len(by_sentence)} openings entirely right")
    # lex.intensifiers only looks at narration and at a head directly after the intensifier.
    heads = [i + 1 for i in range(len(words) - 1)
             if words[i][1].lower() in INTENSIFIERS and words[i + 1][0] == words[i][0] and words[i][7]
             and not words[i][6] and not words[i + 1][6]]
    print(f"\nNarration word directly after very/really/rather/somewhat classed ADJ-or-ADV as by hand ({len(heads)} cases; "
          "the transform's other guards are not modelled):")
    for name, col in (("deck", 2), ("spacy", 3)):
        agree = sum(1 for i in heads if words[i][col] is not None and (words[i][col] in ("ADJ", "ADV")) == (words[i][4] in ("ADJ", "ADV")))
        print(f"{name:8}{agree} of {len(heads)}")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("prepare")
    p.add_argument("files", nargs="+")
    p.add_argument("--n", type=int, default=200)
    p.add_argument("--out", required=True)
    p.add_argument("--force", action="store_true", help="discard hand corrections made for an earlier sample")
    s = sub.add_parser("score")
    s.add_argument("--out", required=True)
    args = ap.parse_args()
    prepare(args) if args.cmd == "prepare" else score(args)


if __name__ == "__main__":
    main()
