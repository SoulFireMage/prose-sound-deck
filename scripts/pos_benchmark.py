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
`score --compare NAME=MODEL` also scores other POS models (built by deck-train) against the same
hand tags: the sample and its gold stay fixed, only the tagger changes.

Provenance: `prepare --pos-model` chooses the model for the deck column (default: the one deck
loads), and bench.json records its hash and training note, which `score` prints. Each chapter's
path and SHA-256 are recorded too, and `--compare` refuses a chapter whose bytes have changed (a
moved one can be pointed to with `score --source NAME=PATH`). Chapter file names must be unique.

Gold where deck and spaCy agreed is provisional until checked, which favours those two over a
newcomer that disagrees with them. `score --compare` counts, for each compared model, the
unchecked agreed words it disagrees with, and `--audit` writes them to audit.txt, blind (each word
with its two candidate tags, not which system said which): decide each and record the tag in
fixes.txt (a line repeating the agreed tag marks it checked), then score again, so every system is
judged on the same checked gold. Chapters are tagged from the exact bytes that were hashed, and
each column must come from one model throughout, with the engine version recorded.
"""

import argparse
import hashlib
import json
import os
import random
import re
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


def model_args(model):
    return [f"--pos-model={model}"] if model else []


def engine_version():
    res = subprocess.run([deck_exe(), "--version"], capture_output=True)
    return res.stdout.decode("utf-8", "replace").strip() or "unknown"


def run_tags(raw, model, label):
    """deck tags --json on one chapter's bytes (sent on stdin, so what is tagged is exactly what
    was hashed): (sentences, 'hash: training note' of the model that tagged them)."""
    res = subprocess.run([deck_exe(), *model_args(model), "tags", "--json", "-"], input=raw, capture_output=True)
    if res.returncode:
        sys.exit(f"deck tags on {label} failed: {res.stderr.decode('utf-8', 'replace').strip()}")
    note = next((ln[len("POS model "):] for ln in res.stderr.decode("utf-8", "replace").splitlines() if ln.startswith("POS model ")), None)
    if not note or note.startswith("?"):
        sys.exit(f"deck tags on {label} did not say which POS model it used")
    sents = [json.loads(line) for line in res.stdout.decode("utf-8").splitlines() if line.strip()]
    return sents, note


def one_model(notes, what):
    """The single model identity behind a column: a column must never mix two models."""
    if len(set(notes)) != 1:
        sys.exit(f"{what}: the POS model changed between chapters ({'; '.join(sorted(set(notes)))}); run again")
    return notes[0]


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
    for name in ("bench.json", "sheet.txt", "fixes.txt", "audit.txt"):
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
    names = [Path(p).name for p in args.files]
    dupes = sorted({n for n in names if names.count(n) > 1})
    if dupes:
        sys.exit(f"chapter file names must be unique (rows are keyed by name): {', '.join(dupes)}")
    nlp = spacy.load("en_core_web_sm")
    rng = random.Random(7)
    pools = []
    notes = []
    digests = {}
    for path in args.files:
        raw = Path(path).read_bytes()
        digests[Path(path).name] = hashlib.sha256(raw).hexdigest()
        sents, note = run_tags(raw, args.pos_model, path)
        notes.append(note)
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
    sources = {Path(p).name: {"path": str(Path(p).resolve()), "sha256": digests[Path(p).name]} for p in args.files}
    baseline = {"model": str(Path(args.pos_model).resolve()) if args.pos_model else "(deck default)",
                "pos": one_model(notes, "deck column"), "engine": engine_version()}
    bench = {"fingerprint": fp, "sources": sources, "baseline": baseline, "alignment": {"words_without_spacy_token": missing, "spacy_tokens_shared_by_words": shared}, "rows": rows}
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
    print(f"deck column: POS model {baseline['pos']}")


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


def source_bytes(bench, overrides):
    """Each sampled chapter's bytes, checked against those it had when the sample was prepared."""
    paths = {}
    for name in sorted({r["file"] for r in bench["rows"]}):
        src = bench.get("sources", {}).get(name)
        if not isinstance(src, dict) or "sha256" not in src:
            sys.exit(f"bench.json records no checksum for {name}: prepare the sample again")
        path = overrides.get(name, src["path"])
        if not Path(path).is_file():
            sys.exit(f"cannot find the chapter {name} at {path}; point to it with --source {name}=PATH")
        raw = Path(path).read_bytes()
        if hashlib.sha256(raw).hexdigest() != src["sha256"]:
            sys.exit(f"the chapter {name} at {path} has changed since the sample was prepared")
        paths[name] = raw
    return paths


def retag(chapters, model, name):
    """The engine's tags for every sampled sentence under another POS model, keyed like the sample."""
    out = {}
    notes = []
    for file, raw in chapters.items():
        sents, note = run_tags(raw, model, file)
        notes.append(note)
        for sent in sents:
            out[(file, sent["index"])] = sent["words"]
    return out, one_model(notes, name)


def score(args):
    out_dir = Path(args.out)
    bench, rows, fixes = load(out_dir)
    systems = ["deck", "spacy"]
    specs = {}
    for spec in args.compare or []:
        name, sep, model = spec.partition("=")
        if not sep or not re.fullmatch(r"[A-Za-z0-9_.-]{1,24}", name) or name.lower() in ("deck", "spacy", "gold") \
                or name.lower() in (n.lower() for n in specs) or not model.strip():
            sys.exit(f"--compare takes NAME=MODEL, NAME new and made of letters, digits, . _ - (not {spec!r})")
        specs[name] = model
    overrides = {}
    for spec in args.source or []:
        name, sep, path = spec.partition("=")
        if not sep or not name or not path:
            sys.exit(f"--source takes NAME=PATH, not {spec!r}")
        overrides[name] = path
    unresolved = [f"{r['id']} word {k}" for r in rows for k, w in enumerate(r["words"], 1)
                  if (r["id"], k) not in fixes and w["deck"] != w["spacy"]]
    if unresolved:
        sys.exit(f"{len(unresolved)} words unresolved, e.g. {', '.join(unresolved[:5])}")
    base = bench.get("baseline", {})
    print(f"deck column: POS model {base.get('pos', 'not recorded')} ({base.get('engine', 'engine version not recorded')})")
    others = {}
    idents = {}
    if specs:
        chapters = source_bytes(bench, overrides)
        print(f"compared with: {engine_version()}")
        seen = {base.get("pos", "").split(":", 1)[0]: "deck"}
        for name, model in specs.items():
            others[name], note = retag(chapters, model, name)
            idents[name] = note
            print(f"{name}: POS model {note}")
            h = note.split(":", 1)[0]
            if h in seen:
                print(f"  warning: {name} is the same model as {seen[h]}")
            seen.setdefault(h, name)
            systems.append(name)
    words = []
    changed = 0
    audit = []
    for r in rows:
        for k, w in enumerate(r["words"], 1):
            d, sp = w["deck"], w["spacy"]
            checked = (r["id"], k) in fixes
            gold = fixes.get((r["id"], k), d)
            changed += d == sp and gold != d
            tags = {"deck": d, "spacy": sp}
            for name, table in others.items():
                ws = table.get((r["file"], r["index"]))
                if ws is None or len(ws) != len(r["words"]) or ws[k - 1]["text"] != w["text"]:
                    sys.exit(f"{name}: the chapter {r['file']} has changed since the sample was prepared")
                tags[name] = ws[k - 1]["tag"]
                if not checked and tags[name] != gold:
                    audit.append((name, r, k, w["text"], gold, tags[name]))
            words.append({"sid": r["id"], "text": w["text"], "gold": gold, "number": w["number"],
                          "dialogue": w["dialogue"], "tight": w["tight"], "tags": tags})
    if not words:
        sys.exit("the sample is empty")
    n = len(words)
    width = max(8, max(len(s) for s in systems) + 2)
    al = bench["alignment"]
    print(f"{len(rows)} sentences, {n} words; {changed} words where deck and spaCy agreed were corrected by hand")
    for name in others:
        k = sum(1 for a in audit if a[0] == name)
        print(f"{name}: disagrees with {k} unchecked words where deck and spaCy agreed"
              + (" (scored against the agreed tag; --audit lists them)" if k else ""))
    if args.audit:
        write_audit(out_dir, bench, idents, audit)
    print(f"alignment: {al['words_without_spacy_token']} words without a spaCy token (scored as wrong for spaCy), "
          f"{al['spacy_tokens_shared_by_words']} spaCy tokens shared by two words")
    cols = ("ADJ", "ADV", "NOUN", "VERB", "PROPN")
    gold_n = Counter(x["gold"] for x in words)
    adv_nw = [x for x in words if x["gold"] == "ADV" and x["text"].lower() not in WH]
    print("\nAccuracy over all words, then recall for each gold tag (the share of words with that hand tag the tagger got):")
    print(f"{'':{width}}{'all':>9}" + "".join(f"{t:>9}" for t in cols) + f"{'ADV-wh':>9}")
    print(f"{'(n)':{width}}{n:>9}" + "".join(f"{gold_n[t]:>9}" for t in cols) + f"{len(adv_nw):>9}")
    for name in systems:
        cells = [f"{sum(x['tags'][name] == x['gold'] for x in words) / n * 100:8.1f}%"]
        for t in cols:
            hit = sum(1 for x in words if x["gold"] == t and x["tags"][name] == t)
            cells.append(f"{hit / gold_n[t] * 100:8.1f}%" if gold_n[t] else f"{'-':>9}")
        cells.append(f"{sum(x['tags'][name] == 'ADV' for x in adv_nw) / len(adv_nw) * 100:8.1f}%" if adv_nw else f"{'-':>9}")
        print(f"{name:{width}}" + "".join(cells))
    print("(ADV-wh: adverbs other than where/when/how, which EWT, and so this tagger, call ADV and spaCy does not)")
    print("\nPrecision (the share of words given the tag that have it by hand) and F1:")
    print(f"{'':{width}}" + "".join(f"{t + ' P':>9}{t + ' F1':>9}" for t in cols))
    for name in systems:
        cells = []
        for t in cols:
            said = sum(1 for x in words if x["tags"][name] == t)
            hit = sum(1 for x in words if x["tags"][name] == t and x["gold"] == t)
            cells.append(f"{hit / said * 100:8.1f}%" if said else f"{'-':>9}")
            cells.append(f"{2 * hit / (said + gold_n[t]) * 100:8.1f}%" if said + gold_n[t] else f"{'-':>9}")
        print(f"{name:{width}}" + "".join(cells))
    downstream(words, systems, width)


def write_audit(out_dir, bench, idents, audit):
    """audit.txt, blind: each word to check with the two candidate tags in alphabetical order, not
    which system gave which, so the checker is not steered. Rewritten on every --audit run, so an
    old list never outlives its answers."""
    check_out_dir(out_dir)
    sites = {}
    for name, r, k, text, gold, tag in audit:
        sites.setdefault((r["id"], k), (r, text, set()))[2].update((gold, tag))
    lines = [f"# sample {bench['fingerprint']}; compared: " + "; ".join(f"{n} = {v}" for n, v in idents.items()),
             "# Unchecked words where a compared model disagrees with the provisional tag. Decide each",
             "# and record it in fixes.txt as '<sentence id> <word number> <TAG>' (one of the two, or",
             f"# another). {len(sites)} to check."]
    for (sid, k), (r, text, tags) in sorted(sites.items()):
        lines.append(f"{sid} {k} {text}: {' or '.join(sorted(tags))}?\n    {r['text']}")
    target = out_dir / "audit.txt"
    tmp = out_dir / f"audit.{os.getpid()}.tmp"
    with open(tmp, "x", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    os.replace(tmp, target)
    print(f"wrote {target} ({len(sites)} words to check)")


def downstream(words, systems, width):
    """What the tagging differences do to the POS signals and the intensifier head test.

    Densities follow the engine's family 13 rule: content words are those tagged NOUN, PROPN,
    VERB, ADJ or ADV that are not numbers, and the counts are taken within them. They are pooled
    over the sampled sentences, which are not contiguous, so they show bias, not how well a
    passage-level waveform is kept.
    """
    print("\nPooled densities over the sample, per 100 content words:")
    print(f"{'':{width}}{'adj':>8}{'adv':>8}")
    for name in systems + ["gold"]:
        tag = (lambda x: x["gold"]) if name == "gold" else (lambda x, name=name: x["tags"][name])
        content = [x for x in words if tag(x) in CONTENT and not x["number"]]
        if not content:
            print(f"{name:{width}}{'-':>8}{'-':>8}")
            continue
        adj = sum(1 for x in content if tag(x) == "ADJ") / len(content) * 100
        adv = sum(1 for x in content if tag(x) == "ADV") / len(content) * 100
        print(f"{name:{width}}{adj:8.1f}{adv:8.1f}")
    # Family 9 compares the coarse classes of two sentences' first 12 words.
    by_sentence = {}
    for x in words:
        by_sentence.setdefault(x["sid"], []).append(x)
    print(f"\nSentence openings (first {PARALLEL_SPAN} words in the coarse classes N/V/M/F/O that syntax.pos_parallel compares):")
    for name in systems:
        right = total = whole = 0
        for ws in by_sentence.values():
            # A word spaCy gave no token counts as wrong, never as a lucky "O".
            ok = [x["tags"][name] is not None and COARSE.get(x["tags"][name], "O") == COARSE.get(x["gold"], "O")
                  for x in ws[:PARALLEL_SPAN]]
            right += sum(ok)
            total += len(ok)
            whole += all(ok)
        print(f"{name:{width}}{right / total * 100:6.1f}% of opening words in the right class; "
              f"{whole} of {len(by_sentence)} openings entirely right")
    # lex.intensifiers only looks at narration and at a head directly after the intensifier.
    heads = [i + 1 for i in range(len(words) - 1)
             if words[i]["text"].lower() in INTENSIFIERS and words[i + 1]["sid"] == words[i]["sid"] and words[i]["tight"]
             and not words[i]["dialogue"] and not words[i + 1]["dialogue"]]
    print(f"\nNarration word directly after very/really/rather/somewhat classed ADJ-or-ADV as by hand ({len(heads)} cases; "
          "the transform's other guards are not modelled):")
    for name in systems:
        agree = sum(1 for i in heads if words[i]["tags"][name] is not None
                    and (words[i]["tags"][name] in ("ADJ", "ADV")) == (words[i]["gold"] in ("ADJ", "ADV")))
        print(f"{name:{width}}{agree} of {len(heads)}")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("prepare")
    p.add_argument("files", nargs="+")
    p.add_argument("--n", type=int, default=200)
    p.add_argument("--out", required=True)
    p.add_argument("--force", action="store_true", help="discard hand corrections made for an earlier sample")
    p.add_argument("--pos-model", metavar="MODEL", help="the POS model for the deck column (default: deck's own choice)")
    s = sub.add_parser("score")
    s.add_argument("--out", required=True)
    s.add_argument("--compare", action="append", metavar="NAME=MODEL", help="also score this POS model (repeatable)")
    s.add_argument("--source", action="append", metavar="NAME=PATH", help="where a sampled chapter now lives, if moved (repeatable)")
    s.add_argument("--audit", action="store_true", help="write audit.txt: unchecked agreed words a compared model disagrees with")
    args = ap.parse_args()
    prepare(args) if args.cmd == "prepare" else score(args)


if __name__ == "__main__":
    main()
