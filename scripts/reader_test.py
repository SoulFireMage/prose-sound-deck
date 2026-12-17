"""Blinded reader test for the experimental signals (spec §1 "Perceive", §7 "Validation"): can a
reader, shown pairs of passages but never the engine's scores or expected answers, hear the
difference the engine measures?

    .venv/Scripts/python -I scripts/reader_test.py prepare --out trials/reader-test chapter.md ...
    (open trials/reader-test/test.html, answer every pair, copy the answer code)
    .venv/Scripts/python -I scripts/reader_test.py score --out trials/reader-test --answers "RT1...."

`prepare` cuts each chapter into passages of 50 to 90 words: consecutive narration-only sentences
in one scene (dialogue would add a second voice to judge). All passages are measured together by
`deck analyze`, one scene each (checked: one scene per passage, the same words, every sample
inside its passage), with the dependency parser if --deps-python is given (else the syntax
signals are skipped). A passage's value for a signal is the mean of its samples, if they number
enough and cover at least 60% of it; the passage-window signal sees each whole passage as one
window. Passages that share wording (drafts of one chapter: 15% of their 3-word runs) are grouped as one piece of material:
two from one group are never paired, and a group is used once per signal and at most --max-uses
times in all.

For each signal, pairs match a passage the engine scores high with one it scores low, at least
half a standard deviation apart, within 20% on length, 15% on mean sentence length, one paragraph
and three commas per 100 words, clearest contrasts first, shared out between the signals in turn.
What else differs between the sides (length, sentence length and its spread, commas, other pauses,
every other measured signal) is reported, since a reader could be answering to that instead. A
signal with fewer than --min-pairs pairs (default 20, the fewest that can give a verdict) is left
out. Each pair gets its signal's question; the side the engine expects
is in key.json only, never in the page. About a tenth of each signal's pairs (at least two) come
back with the sides swapped, at least a fifth of the test after the first showing, to measure
consistency (a repeat that cannot be placed that far on is left out, and the count says so). Order
and sides come from a fresh random seed (recorded in key.json; --seed only for reproducible
development runs), so the page cannot be decoded from the script. The page takes the pairs strictly
in order and an answer, once the next pair is shown, is final (only the last answer can be undone),
so no first answer is given after its repeat. An existing test is never replaced without --replace:
its key is what scores its answer codes.

`score` reads the answer code. Until every item is answered it reports progress only (no
verdicts, so no stopping when the numbers look good). Then, per signal: agreement among decided
first showings with its 95% Wilson interval, the can't-tell count, consistency on repeats, and an
exact two-sided binomial p against guessing, Holm-adjusted across the signals in the test, and a
verdict:
    heard          20+ decided, 70%+ agreement, adjusted p < 0.05, a quarter or fewer can't tell
    reversed       20+ decided, under half agreement, adjusted p < 0.05: heard the opposite way
    below the bar  20+ decided, and the interval's upper end is under 70%
    inconclusive   anything else
A test built from drafts of one chapter is a pilot: promotion out of "experimental" needs a test
from chapters held out from every profile, and the decision stays a person's.

Everything written holds chapter text: inside the repository the output must be under trials/.
"""

import argparse
import bisect
import hashlib
import json
import math
import os
import random
import re
import secrets
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUTPUTS = ("key.json", "key.json.tmp", "test.html", "test.html.tmp", "prepare.lock")
MIN_WORDS, MAX_WORDS = 50, 90
MIN_COVERAGE = 0.6

# Each signal's question (no counting cues: the reader judges how the passage reads), which
# passage the engine expects ("high" or "low" value), the fewest samples a passage needs, and
# whether the signal needs the parser.
AXES = {
    "stress.npvi": ("Read both aloud. Which has the steadier, more even beat?", "low", 2, False),
    "stress.ac2": ("Read both aloud. Which falls more into an every-other-syllable swing (da-DUM da-DUM)?", "high", 2, False),
    "stress.ac3": ("Read both aloud. Which falls more into a three-step lilt (DUM-da-da DUM-da-da)?", "high", 2, False),
    "syntax.depth": ("Which passage's sentences are built more in layers, parts stacked inside parts, rather than laid end to end?", "high", 2, True),
    "syntax.subord_frac": ("Which passage hangs more of its ideas off a main statement, rather than setting them side by side as equals?", "high", 2, True),
    "syntax.root_pos": ("In which passage do sentences hold back their main verb until further along, rather than reaching it early?", "high", 2, True),
    "echo.anaphora": ("Which passage repeats more of the same wording at the starts of neighbouring sentences?", "high", 2, False),
    "echo.epistrophe": ("Which passage repeats more of the same wording at the ends of neighbouring sentences?", "high", 2, False),
    "orn.manner_adv_density": ("Which passage leans more on adverbs saying how things are done?", "high", 1, False),
}
# syntax.depth_resid is not tested: it asks the same question as syntax.depth, adjusted for each
# unit's length, and a reader cannot be asked to make that adjustment. Pairs are matched on
# sentence length instead.


def deck_exe():
    name = "deck.exe" if os.name == "nt" else "deck"
    found = [p for p in (ROOT / "target" / b / name for b in ("release", "debug")) if p.is_file()]
    if not found:
        sys.exit("deck not found under target/: cargo build --release")
    return max(found, key=lambda p: p.stat().st_mtime)  # the newest build


def check_out(out_dir):
    out = out_dir.resolve()
    if out.is_relative_to(ROOT) and not out.is_relative_to(ROOT / "trials"):
        sys.exit(f"{out_dir} is inside the repository: the test holds chapter text, so put it under trials/ or outside the repository")
    for name in OUTPUTS:
        if (out_dir / name).is_symlink():
            sys.exit(f"{out_dir / name} is a link; the test only writes plain files")
    return out


def run_deck(args):
    r = subprocess.run([str(deck_exe())] + args, capture_output=True)
    if r.returncode != 0:
        sys.exit(f"deck {args[0]} failed: {r.stderr.decode('utf-8', 'replace').strip()}")
    return r.stdout.decode("utf-8")


def tags(path, quote=None):
    q = ["--quote-style", quote] if quote else []
    return [json.loads(l) for l in run_deck(["tags", str(path), "--json"] + q).splitlines() if l.strip()]


def plain(text):
    """Source text as a reader should see it: Markdown links, HTML, escapes and emphasis removed.
    (Every passage is checked afterwards to hold exactly the words deck read in the source.)"""
    text = re.sub(r"\\(.)", lambda m: chr(0xE000 + ord(m.group(1))) if ord(m.group(1)) < 128 else m.group(1), text)  # escaped: kept
    text = re.sub(r"<!--.*?-->|</?[A-Za-z][^<>]*>", "", text, flags=re.S)
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", text)
    text = re.sub(r"\]\([^)]*\)", "", text)
    text = re.sub(r"[*`\[\]]", "", text)
    text = re.sub(r"(?<![A-Za-z0-9])_|_(?![A-Za-z0-9])", "", text)
    text = re.sub(r"(^|\n)\s*>\s?", r"\1", text)
    text = re.sub("[\ue000-\ue07f]", lambda m: chr(ord(m.group(0)) - 0xE000), text)
    return re.sub(r"[ \t]*\n[ \t]*", " ", text).strip()


def passages(path):
    """Narration-only passages of MIN..MAX words from one chapter. (A passage closes on the sentence
    that takes it to 50 words, so long sentences end passages more often than others; both sides of
    every pair are cut the same way, so this shapes the material rather than the contrast.)"""
    data = path.read_bytes()  # deck's spans are byte offsets into the file as it is
    out, cur = [], []

    def nwords(ss):
        return sum(len(s["words"]) for s in ss)

    def flush():
        if MIN_WORDS <= nwords(cur) <= MAX_WORDS:
            paras = []
            for s in cur:
                a, b = s["span"]
                if (len(data[:a]) - len(data[:a].rstrip(b"\\"))) % 2 == 1:
                    a -= 1  # deck's span starts on an escaped character: keep its backslash, so it stays literal
                t = plain(data[a:b].decode("utf-8"))
                if paras and paras[-1][0] == s["para"]:
                    paras[-1][1].append(t)
                else:
                    paras.append((s["para"], [t]))
            words = [w["text"] for s in cur for w in s["words"]]
            lens = [len(x["words"]) for x in cur]
            mean = len(words) / len(cur)
            out.append({"file": path.name, "sentences": [cur[0]["index"], cur[-1]["index"]], "words": len(words),
                        "word_texts": words, "sentence_words": mean, "n_sentences": len(cur),
                        "sentence_sd": (sum((n - mean) ** 2 for n in lens) / len(lens)) ** 0.5,
                        "text": "\n\n".join(" ".join(ts) for _, ts in paras)})

    for s in tags(path):
        narr = s["words"] and not any(w["dialogue"] for w in s["words"])
        if not narr or (cur and (s["scene"] != cur[-1]["scene"] or s["index"] != cur[-1]["index"] + 1)):
            flush()
            cur = []
        if not narr:
            continue
        if nwords(cur) + len(s["words"]) > MAX_WORDS:
            flush()
            cur = []
        cur.append(s)
        if nwords(cur) >= MIN_WORDS:
            flush()
            cur = []
    flush()
    return out


def group_material(ps):
    """Group passages that share wording (runs of 3 words), as drafts of one chapter do."""
    def shingles(p):
        w = [x.lower().replace("\u2019", "'").replace("\u2018", "'") for x in p["word_texts"]]
        return {tuple(w[i:i + 3]) for i in range(len(w) - 2)}
    sh = [shingles(p) for p in ps]
    parent = list(range(len(ps)))

    def find(x):
        while parent[x] != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x
    index = {}
    for i, s in enumerate(sh):
        for g in s:
            index.setdefault(g, []).append(i)
    shared = {}
    for ids in index.values():
        for a in ids:
            for b in ids:
                if a < b:
                    shared[(a, b)] = shared.get((a, b), 0) + 1
    for (a, b), n in shared.items():
        if n >= 0.15 * min(len(sh[a]), len(sh[b])):
            parent[find(a)] = find(b)
    for i, p in enumerate(ps):
        p["group"] = find(i)


def measure(ps, deps):
    """Every passage's value for every signal: all passages in one document, one scene each."""
    sep = "\n\n* * *\n\n"
    doc = sep.join(p["text"] for p in ps) + "\n"
    bounds, at = [], 0
    for p in ps:
        n = len(p["text"].encode("utf-8"))
        bounds.append((at, at + n))
        at += n + len(sep.encode("utf-8"))
    with tempfile.TemporaryDirectory() as d:
        f = Path(d) / "passages.md"
        f.write_bytes(doc.encode("utf-8"))
        cfg = Path(d) / "deck.toml"  # defaults, whatever ./deck.toml says
        cfg.write_text("", encoding="utf-8")
        # Double quotes: the passages hold no dialogue, so no apostrophe may be read as a quote.
        report = json.loads(run_deck(["analyze", str(f), "--format", "json", "--config", str(cfg), "--quote-style", "double",
                                      "--stream", "all", "--passage-words", str(MAX_WORDS)] + deps))
        sents = tags(f, "double")
    if report["document"]["scenes"] != len(ps):
        sys.exit(f"the passages came back as {report['document']['scenes']} scenes, not {len(ps)}")
    # Each passage must hold exactly the words deck read from the chapter (a display text that lost
    # or gained a word would be measured and judged on something else).
    seen, nsent, starts = {}, {}, {}
    for s in sents:
        seen.setdefault(s["scene"], []).extend(w["text"] for w in s["words"])
        nsent[s["scene"]] = nsent.get(s["scene"], 0) + 1
        starts.setdefault(s["scene"], []).append(s["span"][0])
    bad = {k for k, p in enumerate(ps) if seen.get(k) != p["word_texts"] or nsent.get(k) != p["n_sentences"]}
    for p in ps:
        p["values"], p["coverage"] = {}, {}
    for sid, sig in report["signals"].items():
        by = {}
        for s in (sig.get("streams", {}).get("all") or {}).get("samples") or []:
            if not 0 <= s.get("scene", -1) < len(ps):
                continue
            a, b = bounds[s["scene"]]
            if not (a <= s["span"][0] and s["span"][1] <= b):
                if sid in AXES:
                    sys.exit(f"a {sid} sample lies outside its passage: the scene-to-passage mapping is off")
                continue  # a signal not tested here: only used in the balance report
            if s["value"] is not None:
                by.setdefault(s["scene"], []).append(s)
        for k, ss in by.items():
            a, b = bounds[k]
            spans = []
            for s in ss:
                x, y = s["span"]
                if sid.startswith("echo."):  # an echo sample spans the later sentence; the earlier one is measured too
                    j = bisect.bisect_right(starts.get(k, []), x) - 1
                    if j > 0:
                        x = starts[k][j - 1]
                spans.append((x, y))
            cover = covered(spans) / (b - a)
            if len(ss) >= (AXES[sid][2] if sid in AXES else 1) and cover >= MIN_COVERAGE and k not in bad:
                ps[k]["values"][sid] = sum(s["value"] for s in ss) / len(ss)
                ps[k]["coverage"][sid] = round(cover, 2)
    return report["version"].get("parser", "?"), len(bad)


def covered(spans):
    """Bytes covered by the union of the spans."""
    total, end = 0, None
    for x, y in sorted(spans):
        if end is None or x > end:
            total += y - x
            end = y
        elif y > end:
            total += y - end
            end = y
    return total


def commas(p):
    return 100 * p["text"].count(",") / p["words"]


def pauses(p):
    """Pauses other than commas, per 100 words: semicolons, colons, dashes, brackets."""
    return 100 * sum(p["text"].count(c) for c in ";:\u2014\u2013(") / p["words"]


def matched(hi, lo):
    """Close enough on what a reader could answer to instead of the signal."""
    return (max(hi["words"], lo["words"]) <= 1.2 * min(hi["words"], lo["words"])
            and max(hi["sentence_words"], lo["sentence_words"]) <= 1.15 * min(hi["sentence_words"], lo["sentence_words"])
            and abs(hi["text"].count("\n\n") - lo["text"].count("\n\n")) <= 1
            and abs(commas(hi) - commas(lo)) <= 3)


def candidates(ps, sid, rng):
    """Every matched high/low pair for one signal, clearest first (ties in random order), and the
    signal's standard deviation across passages."""
    have = [i for i, p in enumerate(ps) if sid in p["values"]]
    vals = [ps[i]["values"][sid] for i in have]
    if len(vals) < 4:
        return [], None
    mean = sum(vals) / len(vals)
    sd = (sum((v - mean) ** 2 for v in vals) / (len(vals) - 1)) ** 0.5
    if sd == 0:
        return [], None
    cands = []
    for x in have:
        for y in have:
            hi, lo = ps[x], ps[y]
            d = hi["values"][sid] - lo["values"][sid]
            if d < 0.5 * sd or hi["group"] == lo["group"] or not matched(hi, lo):
                continue
            if sid in ("stress.ac2", "stress.ac3") and hi["values"][sid] <= 0:
                continue  # "high" must have a real beat at that spacing, not merely less of the other
            cands.append((d, x, y))
    rng.shuffle(cands)
    cands.sort(key=lambda c: -c[0])
    return cands, sd


def max_matching(n, adj):
    """Maximum-cardinality matching in a general graph (Edmonds' blossom algorithm). adj: list of
    neighbour lists. Returns match, where match[v] is v's partner or -1."""
    match, p, base = [-1] * n, [-1] * n, list(range(n))
    used, blossom = [False] * n, [False] * n

    def lca(a, b):
        seen = [False] * n
        while True:
            a = base[a]
            seen[a] = True
            if match[a] == -1:
                break
            a = p[match[a]]
        while True:
            b = base[b]
            if seen[b]:
                return b
            b = p[match[b]]

    def mark(v, b, child):
        while base[v] != b:
            blossom[base[v]] = blossom[base[match[v]]] = True
            p[v] = child
            child = match[v]
            v = p[match[v]]

    def find_path(root):
        used[:] = [False] * n
        p[:] = [-1] * n
        base[:] = list(range(n))
        used[root] = True
        q, head = [root], 0
        while head < len(q):
            v = q[head]
            head += 1
            for to in adj[v]:
                if base[v] == base[to] or match[v] == to:
                    continue
                if to == root or (match[to] != -1 and p[match[to]] != -1):
                    cur = lca(v, to)
                    blossom[:] = [False] * n
                    mark(v, cur, to)
                    mark(to, cur, v)
                    for i in range(n):
                        if blossom[base[i]]:
                            base[i] = cur
                            if not used[i]:
                                used[i] = True
                                q.append(i)
                elif p[to] == -1:
                    p[to] = v
                    if match[to] == -1:
                        return to
                    used[match[to]] = True
                    q.append(match[to])
        return -1

    for i in range(n):
        if match[i] == -1:
            v = find_path(i)
            while v != -1:
                pv = p[v]
                ppv = match[pv]
                match[v], match[pv] = pv, v
                v = ppv
    return match


def matching_first(ps, cands):
    """The same candidates, reordered: a maximum set of pairs, no piece of material twice (so as
    many pairs as the material allows), clearest first, then the rest clearest first. Clearest
    first alone can strand material (10-v-0 and 8-v-2 leave every 5 unpaired)."""
    cs, sd = cands
    groups = sorted({ps[i]["group"] for _, x, y in cs for i in (x, y)})
    at = {g: k for k, g in enumerate(groups)}
    best = {}
    for c in cs:  # the clearest candidate between each two pieces of material (cs is clearest first)
        key = tuple(sorted((at[ps[c[1]]["group"]], at[ps[c[2]]["group"]])))
        best.setdefault(key, c)
    adj = [[] for _ in groups]
    for a, b in best:
        adj[a].append(b)
        adj[b].append(a)
    match = max_matching(len(groups), adj)
    chosen = sorted((best[(a, match[a])] for a in range(len(groups)) if match[a] > a), key=lambda c: -c[0])
    taken = {id(c) for c in chosen}
    return chosen + [c for c in cs if id(c) not in taken], sd


def allocate(ps, cands, want, max_uses, order, first=(), floor=0):
    """Hand out pairs: the signals in `first` (ones that fell short when sharing) take pairs up to
    `floor` first, one signal at a time; then all share in rounds, one pair per signal per round
    (in the given order), so no signal starves another of material. Each takes its next candidate whose
    material it has not used yet and that has been used fewer than max_uses times in all."""
    uses = {}
    used = {sid: set() for sid in order}
    out = {sid: [] for sid in order}
    nxt = {sid: 0 for sid in order}

    def take(sid):
        cs, sd = cands[sid]
        while nxt[sid] < len(cs) and len(out[sid]) < want:
            d, x, y = cs[nxt[sid]]
            nxt[sid] += 1
            gx, gy = ps[x]["group"], ps[y]["group"]
            if gx in used[sid] or gy in used[sid] or uses.get(gx, 0) >= max_uses or uses.get(gy, 0) >= max_uses:
                continue
            used[sid] |= {gx, gy}
            uses[gx] = uses.get(gx, 0) + 1
            uses[gy] = uses.get(gy, 0) + 1
            out[sid].append({"high": x, "low": y, "difference_sd": round(d / sd, 2)})
            return True
        return False
    for sid in first:
        while len(out[sid]) < floor and take(sid):
            pass
    live = list(order)
    while live:
        for sid in list(live):
            if not take(sid):
                live.remove(sid)
    return out


def balance(ps, pairs, sid, sds):
    """Mean high-minus-low differences in what a reader might answer to instead of the signal."""
    n = len(pairs)
    b = {
        "words_pct": 100 * sum(ps[p["high"]]["words"] / ps[p["low"]]["words"] - 1 for p in pairs) / n,
        "sentence_words_pct": 100 * sum(ps[p["high"]]["sentence_words"] / ps[p["low"]]["sentence_words"] - 1 for p in pairs) / n,
        "commas_per_100": sum(commas(ps[p["high"]]) - commas(ps[p["low"]]) for p in pairs) / n,
        "sentence_sd_words": sum(ps[p["high"]]["sentence_sd"] - ps[p["low"]]["sentence_sd"] for p in pairs) / n,
        "other_pauses_per_100": sum(pauses(ps[p["high"]]) - pauses(ps[p["low"]]) for p in pairs) / n,
    }
    others = {}
    for other, sd in sds.items():
        if other == sid or not sd:
            continue
        ds = [(ps[p["high"]]["values"][other] - ps[p["low"]]["values"][other]) / sd for p in pairs
              if other in ps[p["high"]]["values"] and other in ps[p["low"]]["values"]]
        if ds:  # mean difference in SD, and on how many of the pairs both sides were measured
            others[other] = {"sd": round(sum(ds) / len(ds), 2), "pairs": len(ds)}
    return {k: round(v, 2) for k, v in b.items()} | {"other_signals": others}


def schedule(firsts, repeats, rng):
    """Firsts in random order, with the ones to be repeated in the first half; each repeat at least
    a fifth of the test (and at least five pairs) after its first showing. Returns the order and the
    gap; a repeat with no room that far on is left out."""
    gap = max(5, (len(firsts) + len(repeats)) // 5)
    origs = [r["of"] for r in repeats]
    # Distinct places in the first half, all early enough: the j-th original (in order) needs
    # position + gap + 1 <= len(firsts) + j, which holds for any k places below len(firsts) - gap - 1 + k.
    room = min(max(len(origs), len(firsts) // 2), len(firsts) - gap - 1 + len(origs))
    if room < len(origs):
        origs, repeats = [], []  # too small a test for any repeat that far on
    early = rng.sample(range(room), len(origs)) if origs else []
    rest = [f for f in firsts if not any(f is o for o in origs)]
    rng.shuffle(rest)
    slots = dict(zip(early, origs))
    seq = [slots[i] if i in slots else rest.pop() for i in range(len(firsts))]
    repeats = sorted(repeats, key=lambda r: next(i for i, it in enumerate(seq) if it is r["of"]))
    last = max((i for i, it in enumerate(seq) if any(it is o for o in origs)), default=-1)
    for r in repeats:  # each after every reserved original, so no original ever moves
        orig = next(i for i, it in enumerate(seq) if it is r["of"])
        lo = max(orig + gap + 1, last + 1)
        if lo > len(seq):
            continue
        seq.insert(rng.randint(lo, len(seq)), r)
    for i, it in enumerate(seq):
        if it["repeat"]:
            assert next(j for j, x in enumerate(seq) if x is it["of"]) + gap < i
    return seq, gap


def fingerprint(items):
    key = [[it["question"], it["a"], it["b"]] for it in items]
    return hashlib.sha256(json.dumps(key, ensure_ascii=False).encode("utf-8")).hexdigest()[:12]


def prepare(args):
    wanted = args.signals or list(AXES)
    if unknown := [a for a in wanted if a not in AXES]:
        sys.exit(f"not a tested signal: {', '.join(unknown)} (tested: {', '.join(AXES)})")
    if len(set(wanted)) != len(wanted):
        sys.exit("a signal is named twice in --signals")
    if args.signals and not args.deps_python and (need := [a for a in wanted if AXES[a][3]]):
        sys.exit(f"{', '.join(need)} need the dependency parser: add --deps-python")
    for name in ("pairs", "min_pairs", "max_uses"):
        if getattr(args, name) < 1:
            sys.exit(f"--{name.replace('_', '-')} must be at least 1")
    if args.min_pairs > args.pairs:
        sys.exit("--min-pairs cannot be more than --pairs")
    out = check_out(args.out)
    if not args.replace and any((out / n).exists() for n in ("key.json", "test.html")):
        sys.exit(f"{args.out} already holds a test, and its answer codes can only be scored with its key.json: "
                 "score it first, or use another --out, or pass --replace to discard it")
    out.mkdir(parents=True, exist_ok=True)
    deps = []
    if args.deps_python:
        deps = ["--deps-python", str(args.deps_python), "--deps-script", str(args.deps_script or ROOT / "scripts" / "deps_spacy.py")]
    ps = []
    for ch in args.chapters:
        ps += passages(ch)
    if not ps:
        sys.exit("no narration passages of 50 to 90 words in these chapters")
    group_material(ps)
    parser, bad = measure(ps, deps)
    seed = args.seed if args.seed is not None else secrets.randbits(128)
    rng = random.Random(seed)
    axes = [a for a in wanted if deps or not AXES[a][3]]
    groups = {p["group"] for p in ps}
    cands = {sid: candidates(ps, sid, rng) for sid in axes}
    sds = {}  # every measured signal, for the balance report, tested or not
    for sid in sorted({k for p in ps for k in p["values"]}):
        vals = [p["values"][sid] for p in ps if sid in p["values"]]
        if len(vals) >= 4:
            m = sum(vals) / len(vals)
            sds[sid] = (sum((v - m) ** 2 for v in vals) / (len(vals) - 1)) ** 0.5
    # Clearest first can strand material; a signal that falls short that way is tried with a
    # maximum matching first (as many pairs as its material allows) before it is left out.
    gentle = {sid: matching_first(ps, c) for sid, c in cands.items()}

    def best_alone(sid):
        a = len(allocate(ps, {sid: cands[sid]}, args.pairs, args.max_uses, [sid])[sid])
        return a if a >= args.min_pairs else max(a, len(allocate(ps, {sid: gentle[sid]}, args.pairs, args.max_uses, [sid])[sid]))
    alone = {sid: best_alone(sid) for sid in axes}
    got = {a: alone[a] for a in axes if alone[a] < args.min_pairs}  # short even alone: left out, take no material
    order = sorted((a for a in axes if a not in got), key=lambda a: alone[a])
    use, first = dict(cands), []
    # Shared out in turn. While any signal falls short: try it matching first; then let it take its
    # pairs before the others share; only then leave out the one with the fewest.
    while True:
        chosen = allocate(ps, use, args.pairs, args.max_uses, order, first, args.min_pairs)
        short = [a for a in order if len(chosen[a]) < args.min_pairs]
        if not short:
            break
        if (soft := [a for a in short if use[a] is cands[a]]):
            for a in soft:
                use[a] = gentle[a]
            continue
        if (late := sorted((a for a in short if a not in first), key=lambda a: alone[a])):
            first += late
            continue
        worst = min(short, key=lambda a: (len(chosen[a]), alone[a]))
        got[worst] = len(chosen[worst])
        order.remove(worst)
        first.remove(worst)
    kept = {s: chosen[s] for s in axes if s in order}
    got |= {s: len(p) for s, p in kept.items()}
    if not kept:
        sys.exit("no signal has enough clear, matched contrasts in these chapters; add chapters or lower --min-pairs")
    firsts, repeats = [], []
    for sid, pairs in kept.items():
        odd = rng.randrange(2)
        sides = [(k + odd) % 2 == 0 for k in range(len(pairs))]  # half with the high passage first
        rng.shuffle(sides)
        mine = [{"signal": sid, "pair": k, "repeat": False, "high_first": sides[k], **pr} for k, pr in enumerate(pairs)]
        firsts += mine
        for it in rng.sample(mine, min(len(mine), max(2, round(len(mine) / 10)))):
            repeats.append({**it, "repeat": True, "high_first": not it["high_first"], "of": it})
    rng.shuffle(repeats)
    seq, gap = schedule(firsts, repeats, rng)
    shown = sum(it["repeat"] for it in seq)
    for it in seq:
        a, b = (it["high"], it["low"]) if it["high_first"] else (it["low"], it["high"])
        it["a"], it["b"] = ps[a]["text"], ps[b]["text"]
        it["question"] = AXES[it["signal"]][0]
        expect_high = AXES[it["signal"]][1] == "high"
        it["expected"] = "A" if it["high_first"] == expect_high else "B"
        it["passages"] = {side: {k: ps[i][k] for k in ("file", "sentences", "words", "group")}
                          | {"value": ps[i]["values"][it["signal"]], "coverage": ps[i]["coverage"][it["signal"]]}
                          for side, i in (("A", a), ("B", b))}
    fp = fingerprint(seq)
    bal = {sid: balance(ps, pairs, sid, sds) for sid, pairs in kept.items()}
    npairs = sum(len(p) for p in kept.values())
    key = {"fingerprint": fp, "seed": str(seed), "parser": parser, "repeats_planned": len(repeats), "repeat_gap": gap, "chapters": [c.name for c in args.chapters],
           "passages": len(ps), "material_groups": len(groups), "pairs": {s: len(p) for s, p in kept.items()},
           "balance": bal,
           "items": [{k: it[k] for k in ("signal", "pair", "repeat", "expected", "difference_sd", "passages")} for it in seq]}
    page = [{"q": it["question"], "a": it["a"], "b": it["b"]} for it in seq]
    html = HTML.replace("__FP__", fp).replace("__ITEMS__", json.dumps(page, ensure_ascii=False).replace("<", "\\u003c"))
    # Both written before either is moved into place, the key first: if the page then fails to move,
    # the old page's codes carry the old fingerprint and `score` refuses them against the new key.
    # A lock file keeps two preparations from writing at once.
    lock = out / "prepare.lock"
    try:
        lock.open("x").close()
    except FileExistsError:
        sys.exit(f"{lock} exists: another preparation is writing here (delete it if none is running)")
    try:
        if not args.replace and any((out / n).exists() for n in ("key.json", "test.html")):
            sys.exit(f"{args.out} gained a test while this one was prepared; nothing was written")
        _publish(out, html, key)
    finally:
        lock.unlink(missing_ok=True)
    _report(ps, groups, args, bad, fp, seq, npairs, shown, repeats, gap, axes, wanted, got, alone, kept, bal, out)


def _publish(out, html, key):
    tmps = []
    for name, text in (("key.json", json.dumps(key, ensure_ascii=False, indent=1)), ("test.html", html)):
        tmp = out / (name + ".tmp")
        tmp.unlink(missing_ok=True)
        with open(tmp, "x", encoding="utf-8") as f:
            f.write(text)
        tmps.append((tmp, out / name))
    for tmp, path in tmps:
        tmp.replace(path)


def _report(ps, groups, args, bad, fp, seq, npairs, shown, repeats, gap, axes, wanted, got, alone, kept, bal, out):
    print(f"{len(ps)} passages ({len(groups)} distinct pieces of material) from {len(args.chapters)} chapter(s)"
          + (f"; {bad} left unmeasured (their words or sentence breaks did not survive display cleaning)" if bad else ""))
    print(f"test {fp}: {len(seq)} items ({npairs} pairs + {shown} repeats, each at least {gap + 1} items after its first showing)"
          + (f"; {len(repeats) - shown} planned repeats had no room and were left out" if shown < len(repeats) else ""))
    print(f"  {'signal':<24} pairs  alone  balance, high minus low: length %, sentence length %, its spread (words), "
          "commas and other pauses per 100 words")
    for sid in AXES:
        if sid not in axes:
            why = "needs the dependency parser (--deps-python)" if AXES[sid][3] and sid in wanted else "not asked for"
            print(f"  {sid:<24}     -      -  {why}")
            continue
        n = got[sid]
        if sid not in kept:
            print(f"  {sid:<24} {n:>5} {alone[sid]:>6}  left out: under {args.min_pairs} clear, matched contrasts"
                  + ("" if alone[sid] < args.min_pairs else " once shared with the others"))
            continue
        b = bal[sid]
        others = ", ".join(f"{k} {v['sd']:+.1f} SD" + (f" (on {v['pairs']} pairs)" if v["pairs"] < n else "")
                           for k, v in b["other_signals"].items() if abs(v["sd"]) >= 0.5 and v["pairs"] >= 5)
        print(f"  {sid:<24} {n:>5} {alone[sid]:>6}  {b['words_pct']:+.0f}%, {b['sentence_words_pct']:+.0f}%, "
              f"{b['sentence_sd_words']:+.1f}, {b['commas_per_100']:+.1f}, {b['other_pauses_per_100']:+.1f}"
              + (f"; other signals that differ too: {others}" if others else ""))
    print("  (alone: the pairs the signal would get with all the material to itself; other signals are listed where they"
          " differ by half an SD or more over 5+ pairs, and key.json holds every one)")
    print(f"wrote {out / 'test.html'} (the reader's page) and {out / 'key.json'} (the answers: keep it from the reader)")


def binom_upper(k, n):
    """P(X >= k) for X ~ Binomial(n, 1/2)."""
    return sum(math.comb(n, i) for i in range(k, n + 1)) / 2 ** n


def wilson(k, n, z=1.96):
    if n == 0:
        return (float("nan"), float("nan"))
    p = k / n
    c = (p + z * z / (2 * n)) / (1 + z * z / n)
    h = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / (1 + z * z / n)
    return (max(0.0, c - h), min(1.0, c + h))


def holm(ps):
    """Holm-adjusted p-values, in the order given."""
    order = sorted(range(len(ps)), key=lambda i: ps[i])
    adj, run = [0.0] * len(ps), 0.0
    for rank, i in enumerate(order):
        run = max(run, min(1.0, (len(ps) - rank) * ps[i]))
        adj[i] = run
    return adj


def score(args):
    out = check_out(args.out)
    key = json.loads((out / "key.json").read_text(encoding="utf-8"))
    code = args.answers.strip()
    if not code.startswith("RT1."):
        try:
            code = Path(code).read_text(encoding="utf-8-sig").strip()
        except OSError:
            sys.exit("not an answer code (it starts RT1.) or a file holding one")
    m = re.fullmatch(r"RT1\.([0-9a-f]{12})\.([AB.\-]*)", code)
    if not m:
        sys.exit("not an answer code: it starts RT1. and is copied from the test page")
    if not re.fullmatch(r"[AB\-]*\.*", m.group(2)):
        sys.exit("this code has answers out of order: the page takes the pairs strictly in order")
    if m.group(1) != key["fingerprint"]:
        sys.exit(f"this code is for test {m.group(1)}, but key.json is for test {key['fingerprint']}")
    ans, items = m.group(2), key["items"]
    if len(ans) != len(items):
        sys.exit(f"the code holds {len(ans)} answers for {len(items)} items")
    done = sum(a != "." for a in ans)
    print(f"test {key['fingerprint']}, built from {', '.join(key['chapters'])}: {done} of {len(items)} answered")
    if done < len(items):
        print("progress only: verdicts come when every item is answered (so the test is never stopped when the numbers look good)")
        return
    rows = []
    for sid in key["pairs"]:
        mine = [(it, a) for it, a in zip(items, ans) if it["signal"] == sid]
        firsts = {it["pair"]: (it, a) for it, a in mine if not it["repeat"]}
        decided = [(it, a) for it, a in firsts.values() if a in "AB"]
        agree, n = sum(a == it["expected"] for it, a in decided), len(decided)
        same = tot = 0
        for it, a in mine:
            if it["repeat"] and a in "AB":
                f, fa = firsts[it["pair"]]
                if fa in "AB":
                    tot += 1
                    same += (a == it["expected"]) == (fa == f["expected"])  # chose the same passage
        p2 = min(1.0, 2 * min(binom_upper(agree, n), binom_upper(n - agree, n))) if n else 1.0
        rows.append({"sid": sid, "pairs": len(firsts), "n": n, "agree": agree, "same": same, "tot": tot,
                     "reps": sum(it["repeat"] for it, _ in mine), "cant": sum(a == "-" for _, a in firsts.values()), "p": p2})
    # The family is the signals that can reach a verdict (20+ pairs); the rest are inconclusive anyway.
    fam = [r for r in rows if r["pairs"] >= 20]
    for r, a in zip(fam, holm([r["p"] for r in fam])):
        r["adj"] = a
    for r in rows:
        r.setdefault("adj", None)
    print(f"{'signal':<24} {'pairs':>5} {'decided':>7} {'agree':>6} {'95% interval':>13} {'cant':>5} {'adj p':>7} {'repeat':>7}  verdict")
    for r in rows:
        n = r["n"]
        rate = r["agree"] / n if n else float("nan")
        lo, hi = wilson(r["agree"], n)
        sig = r["adj"] is not None and r["adj"] < 0.05
        if n >= 20 and rate >= 0.70 and sig and r["cant"] <= 0.25 * r["pairs"]:
            verdict = "heard"
        elif n >= 20 and rate < 0.5 and sig:
            verdict = "reversed (heard the opposite way)"
        elif n >= 20 and hi < 0.70:
            verdict = "below the bar"
        else:
            capped = rate >= 0.70 and sig and r["cant"] > 0.25 * r["pairs"]
            why = " (under 20 decided)" if n < 20 else (" (over a quarter can't tell)" if capped else "")
            verdict = "inconclusive" + why
        interval = f"{100 * lo:.0f}-{100 * hi:.0f}%" if n else "-"
        repeat = f"{r['same']}/{r['tot']}"
        agree = f"{100 * rate:.0f}%" if n else "-"
        print(f"{r['sid']:<24} {r['pairs']:>5} {n:>7} {agree:>6} {interval:>13} {r['cant']:>5} {'-' if r['adj'] is None else format(r['adj'], '.3f'):>7} {repeat:>7}  {verdict}")
    same, tot, reps = sum(r["same"] for r in rows), sum(r["tot"] for r in rows), sum(r["reps"] for r in rows)
    sides = [a for a in ans if a in "AB"]
    print(f"repeats: {reps} shown, {tot} decided both times, the same passage chosen {same} of {tot}; "
          f"sides chosen: A {sides.count('A')}, B {sides.count('B')}")
    if tot >= 5 and same / tot < 0.6:
        print("warning: the repeats were answered inconsistently, close to chance; read every verdict with caution")
    if sides and max(sides.count("A"), sides.count("B")) / len(sides) > 0.65:
        print("warning: one side was chosen far more than the other; position may have swayed the answers")
    print("agree: share of decided first showings that matched the engine; adj p: exact two-sided binomial against guessing, "
          "Holm-adjusted across these signals; repeat: the same passage chosen on the swapped repeat.")
    print("A test from drafts of one chapter is a pilot. Promotion needs a test from chapters held out from every profile, and a person's decision.")


HTML = r"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Reader test</title>
<style>
:root { color-scheme: light dark; --fg: #1d1d1f; --bg: #fbfaf7; --muted: #6b6b70; --line: #d9d6cf; --card: #ffffff; --accent: #2f5d8a; }
@media (prefers-color-scheme: dark) { :root { --fg: #ececec; --bg: #17181a; --muted: #9a9aa0; --line: #34363a; --card: #202226; --accent: #8fb6dd; } }
* { box-sizing: border-box; }
body { margin: 0; background: var(--bg); color: var(--fg); font: 17px/1.55 Georgia, "Times New Roman", serif; }
main { max-width: 46rem; margin: 0 auto; padding: 1rem 1rem 6rem; }
header { font: 14px/1.4 system-ui, sans-serif; color: var(--muted); display: flex; justify-content: space-between; gap: 1rem; align-items: center; }
.bar { height: 4px; background: var(--line); border-radius: 2px; margin: .5rem 0 1rem; }
.bar > div { height: 100%; background: var(--accent); border-radius: 2px; width: 0; }
h1 { font: 600 1.05rem/1.4 system-ui, sans-serif; margin: .5rem 0 1rem; }
.pass { background: var(--card); border: 1px solid var(--line); border-radius: 8px; padding: .9rem 1rem; margin: 0 0 .8rem; }
.pass b { font: 600 .85rem system-ui, sans-serif; color: var(--muted); display: block; margin-bottom: .3rem; }
.pass p { margin: 0 0 .7rem; } .pass p:last-child { margin: 0; }
nav { position: fixed; left: 0; right: 0; bottom: 0; background: var(--bg); border-top: 1px solid var(--line); padding: .6rem; }
nav div { max-width: 46rem; margin: 0 auto; display: flex; gap: .5rem; }
button { font: 600 1rem system-ui, sans-serif; padding: .7rem .4rem; border-radius: 8px; border: 1px solid var(--line); background: var(--card); color: var(--fg); flex: 1; cursor: pointer; }
button.pick { border-color: var(--accent); }
button:disabled { opacity: .45; cursor: default; }
button.small { flex: 0 0 auto; padding: .7rem .8rem; font-weight: 500; }
textarea { width: 100%; font: 13px ui-monospace, monospace; padding: .5rem; border-radius: 6px; border: 1px solid var(--line); background: var(--card); color: var(--fg); }
.tools { font: 14px/1.5 system-ui, sans-serif; color: var(--muted); margin-top: 1.5rem; border-top: 1px solid var(--line); padding-top: 1rem; }
.tools button { flex: none; font-weight: 500; padding: .45rem .8rem; margin: .3rem .3rem 0 0; }
</style></head><body><main>
<header><span id="count"></span><span>Test __FP__</span></header>
<p id="done" hidden style="font:600 15px system-ui,sans-serif">All answered, thank you. Copy the answer code at the bottom of the page.</p>
<div class="bar"><div id="bar"></div></div>
<div id="pair">
<h1 id="q"></h1>
<div class="pass"><b>A</b><div id="a"></div></div>
<div class="pass"><b>B</b><div id="b"></div></div>
</div>
<div class="tools">
<p>Answer from how the passages read, not from what they say. "Can't tell" is a fair answer. The pairs come in a fixed order and each answer is final once you move on; only your last answer can be undone. Your progress is kept in this browser where it can be; the code below also restores it.</p>
<button id="undo">Undo last answer</button>
<p>Answer code (copy it into the chat, or give it to the score command, when done; or any time, to save progress):</p>
<textarea id="code" rows="3" readonly></textarea>
<button id="copy">Copy code</button> <span id="copied"></span>
<p>Resume from a code:</p>
<textarea id="resume" rows="2" placeholder="Paste an answer code"></textarea>
<button id="load">Restore</button> <span id="msg"></span>
</div>
</main>
<nav><div><button class="pick" data-v="A">A</button><button class="small" data-v="-">Can't tell</button><button class="pick" data-v="B">B</button></div></nav>
<script>
const FP = "__FP__", ITEMS = __ITEMS__, KEY = "reader-test-" + FP, VALID = /^[AB\-]*\.*$/;
let ans = ".".repeat(ITEMS.length).split(""), canUndo = false;
const paras = (t) => t.split("\n\n").map(p => { const e = document.createElement("p"); e.textContent = p; return e; });
const answered = () => { const i = ans.indexOf("."); return i < 0 ? ITEMS.length : i; };
function stored() { try { const s = localStorage.getItem(KEY); return s && s.length === ITEMS.length && VALID.test(s) ? s : null; } catch (e) { return null; } }
function save() { try { localStorage.setItem(KEY, ans.join("")); } catch (e) {} }
// Only the most recently opened tab may answer: it claims the test, and a tab that loses the claim stops.
const TAB = Math.random().toString(36).slice(2);
let lost = false, ready = false;
// Every read-check-write runs under one lock shared by this test's tabs (where the browser has the
// Web Locks API), so a tab cannot claim the test between another's check and its save.
const locked = fn => {
  if (!navigator.locks) return Promise.resolve(fn());
  let ran = false;  // a page whose origin cannot use locks (opened as a file in some browsers) runs unlocked
  return navigator.locks.request(KEY, async () => { ran = true; fn(); }).catch(() => { if (!ran) fn(); });
};
function owner() { try { const t = localStorage.getItem(KEY + ":tab"); return t === null || t === TAB; } catch (e) { return true; } }
// Another tab may have moved on: take its progress if it extends ours; refuse to act if it conflicts.
function sync() {
  if (lost || !owner()) {
    lost = true;
    document.querySelectorAll("nav button, #undo, #load").forEach(b => b.disabled = true);
    document.getElementById("msg").textContent = "This test was opened in another tab; carry on there.";
    return false;
  }
  const s = stored(); if (!s) return true;
  const mine = ans.join(""), n = answered(), m = s.indexOf(".") < 0 ? ITEMS.length : s.indexOf(".");
  if (s === mine) return true;
  if (m >= n && s.slice(0, n) === mine.slice(0, n)) {
    ans = s.split(""); canUndo = false; show();
    document.getElementById("msg").textContent = "Progress from another tab was loaded; this answer was not recorded.";
    return false;
  }
  document.getElementById("msg").textContent = "This test is open in another tab with different answers; close one of them.";
  return false;
}

function show() {
  const done = answered(), finished = done === ITEMS.length;
  document.getElementById("count").textContent = finished ? `All ${ITEMS.length} pairs answered` : `Pair ${done + 1} of ${ITEMS.length}`;
  document.getElementById("bar").style.width = (100 * done / ITEMS.length) + "%";
  document.getElementById("done").hidden = !finished;
  document.getElementById("pair").hidden = finished;
  document.querySelectorAll("nav button").forEach(b => b.disabled = finished || lost || !ready);
  if (!finished) {
    const it = ITEMS[done];
    document.getElementById("q").textContent = it.q;
    document.getElementById("a").replaceChildren(...paras(it.a));
    document.getElementById("b").replaceChildren(...paras(it.b));
  }
  document.getElementById("undo").disabled = !canUndo || done === 0 || lost || !ready;
  document.getElementById("code").value = "RT1." + FP + "." + ans.join("");
  window.scrollTo(0, 0);
}
document.querySelectorAll("nav button").forEach(b => b.onclick = () => locked(() => {
  if (!sync()) return;
  const i = answered(); if (i >= ITEMS.length) return;
  ans[i] = b.dataset.v; canUndo = true; save(); show();
}));
document.getElementById("undo").onclick = () => locked(() => {
  if (!sync()) return;
  const i = answered() - 1; if (!canUndo || i < 0) return;
  ans[i] = "."; canUndo = false; save(); show();
});
document.getElementById("copy").onclick = async () => {
  const t = document.getElementById("code"), note = document.getElementById("copied"); t.select();
  try { await navigator.clipboard.writeText(t.value); note.textContent = "Copied."; }
  catch (e) {
    let ok = false; try { ok = document.execCommand("copy"); } catch (e2) {}
    note.textContent = ok ? "Copied." : "Could not copy: the code is selected, so copy it by hand.";
  }
};
document.getElementById("load").onclick = () => locked(() => {
  const m = document.getElementById("resume").value.trim().match(/^RT1\.([0-9a-f]{12})\.([AB.\-]+)$/);
  const msg = document.getElementById("msg");
  if (!m || m[1] !== FP || m[2].length !== ITEMS.length || !VALID.test(m[2])) { msg.textContent = "That code is not for this test."; return; }
  const n = answered(), got = m[2].split("");
  // A code may only carry progress forward: it must keep every answer already given here.
  if (got.indexOf(".") >= 0 && got.indexOf(".") < n || got.slice(0, n).join("") !== ans.slice(0, n).join("")) {
    msg.textContent = "That code would change answers already given here, so it was not used."; return;
  }
  if (!sync()) return;
  ans = got; canUndo = false; save(); msg.textContent = "Restored."; show();
});
// Claim the test and take its stored progress in one locked step; only then listen to other tabs
// and enable the controls (so nothing another tab does before the claim can lock this one out).
show();
locked(() => {
  try { localStorage.setItem(KEY + ":tab", TAB); } catch (e) {}
  const s0 = stored(); if (s0) ans = s0.split("");
  window.addEventListener("storage", e => { if (e.key === KEY || e.key === KEY + ":tab") sync(); });
  ready = true;
  show();
});
</script></body></html>
"""


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("prepare")
    p.add_argument("chapters", type=Path, nargs="+")
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--pairs", type=int, default=30, help="pairs per signal (default 30)")
    p.add_argument("--signals", nargs="*", help="only these signals (default: every one tested)")
    p.add_argument("--max-uses", type=int, default=3, help="most times one piece of material appears across all signals")
    p.add_argument("--min-pairs", type=int, default=20, help="leave out a signal with fewer pairs than this (default 20, the fewest that can give a verdict)")
    p.add_argument("--replace", action="store_true", help="discard a test already in --out (its answer codes can no longer be scored)")
    p.add_argument("--seed", type=int, help="fixed seed, for reproducible development runs only (default: a fresh random one)")
    p.add_argument("--deps-python", type=Path)
    p.add_argument("--deps-script", type=Path)
    s = sub.add_parser("score")
    s.add_argument("--out", type=Path, required=True)
    s.add_argument("--answers", required=True, help="the answer code, or a file holding it")
    a = ap.parse_args()
    (prepare if a.cmd == "prepare" else score)(a)


if __name__ == "__main__":
    main()
