"""Dependency benchmark on fiction (spec §10, P4): spaCy's parses against hand checks, on the same
200 sentences as the POS benchmark, before the syntax signals (families 7 and 8) are trusted.

    .venv/Scripts/python -I scripts/deps_benchmark.py prepare --bench trials/pos-bench --out trials/deps-bench
    (check trials/deps-bench/sheet.txt by hand and write trials/deps-bench/gold.txt)
    .venv/Scripts/python -I scripts/deps_benchmark.py score --out trials/deps-bench

The output folder holds chapter text, so inside this repository it must be under trials/ (git
ignores it). `prepare` reads the POS benchmark's sample (bench.json: each sentence's chapter and
index), refuses a chapter whose bytes changed since (SHA-256), runs `deck parse --json` on each
chapter with scripts/deps_spacy.py, and keeps the units of the sampled sentences. A unit is a
sentence's narration or dialogue part of at least 3 words, as the signals measure it.

Every sampled sentence must still give exactly the units its recorded words imply (maximal runs
of narration or dialogue of 3+ words, with the same words), or `prepare` stops. units.json carries a
fingerprint of the units (id, chapter, sentence, stream, words); the sheet's first line names it, and gold.txt
must start with the same line, so hand checks never carry over to a different set of units.

gold.txt has one line per unit (every unit, each once), written by the checker after reading it:
    <unit id> <root word> <subordinate clauses> <coordinated verb clauses>
with words numbered from 1 and root 0 when the unit has no verb at its head (a fragment). For the
first FULL units the line goes on with the gold head of every word (0 for the root):
    <unit id> <root> <sub> <coord> | h1 h2 h3 ...
`score` reports, against that gold: root accuracy, whether the root is a verb (root_pos measured
or null), exact subordinate and coordinated counts, the error of syntax.subord_frac, and on the
fully checked units head accuracy (UAS) and depth. The sheet shows spaCy's parse, so the gold is
spaCy corrected, not blind: it is likely to favour spaCy, so the figures probably flatter it. A
unit spaCy's reply could not be measured for (a malformed or unaligned parse) is reported, counts
as wrong in every percentage, and is left out of the mean errors (whose counts are printed).
"""

import argparse
import hashlib
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FULL = 40
OUTPUTS = ("units.json", "units.json.tmp", "sheet.txt", "sheet.txt.tmp", "gold.txt")


def deck_exe():
    names = ("deck.exe", "deck")
    for p in [ROOT / "target" / build / name for build in ("release", "debug") for name in names]:
        if p.is_file():
            return p
    sys.exit("deck not found under target/: cargo build --release")


def check_out(out_dir):
    out = out_dir.resolve()
    if out.is_relative_to(ROOT) and not out.is_relative_to(ROOT / "trials"):
        sys.exit(f"{out_dir} is inside the repository: the benchmark holds chapter text, so put it under trials/ or outside the repository")
    for name in OUTPUTS:
        if (out_dir / name).is_symlink():
            sys.exit(f"{out_dir / name} is a link; the benchmark only writes plain files")
    return out


def write_fresh(path, text):
    """Write a new file and move it into place, so a link (symbolic or hard) at the path is
    replaced, never written through."""
    tmp = path.with_name(path.name + ".tmp")
    tmp.unlink(missing_ok=True)  # removes a link itself, never its target
    with open(tmp, "x", encoding="utf-8") as f:
        f.write(text)
    tmp.replace(path)


def pos_fingerprint(rows):
    # As scripts/pos_benchmark.py computes it.
    return hashlib.sha256(json.dumps(rows, ensure_ascii=False, sort_keys=True).encode("utf-8")).hexdigest()[:16]


def units_fingerprint(units):
    key = [[u["id"], u["file"], u["sentence"], u["dialogue"], u["words"]] for u in units]
    return hashlib.sha256(json.dumps(key, ensure_ascii=False).encode("utf-8")).hexdigest()[:16]


def expected_units(words):
    """The units deck should build from a sampled sentence's recorded words: maximal runs of
    narration or dialogue, 3 words or more, as (dialogue, words)."""
    runs = []
    for w in words:
        if runs and runs[-1][0] == w["dialogue"]:
            runs[-1][1].append(w["text"])
        else:
            runs.append((w["dialogue"], [w["text"]]))
    return [r for r in runs if len(r[1]) >= 3]


def prepare(args):
    bench = json.loads((args.bench / "bench.json").read_text(encoding="utf-8"))
    if pos_fingerprint(bench["rows"]) != bench["fingerprint"]:
        sys.exit("the POS sample (bench.json) has been edited since it was prepared")
    out = check_out(args.out)
    out.mkdir(parents=True, exist_ok=True)
    rows = {(r["file"], r["index"]): expected_units(r["words"]) for r in bench["rows"]}
    got = {}
    units = []
    parser = "?"
    for name, src in bench["sources"].items():
        data = Path(src["path"]).read_bytes()
        if hashlib.sha256(data).hexdigest() != src["sha256"]:
            sys.exit(f"{name}: the chapter changed since the POS sample was taken")
        if not any(f == name for f, _ in rows):
            continue
        cmd = [str(deck_exe()), "parse", "-", "--json", "--deps-python", sys.executable, "--deps-script", str(ROOT / "scripts" / "deps_spacy.py")]
        r = subprocess.run(cmd, input=data, capture_output=True)
        if r.returncode != 0:
            sys.exit(f"deck parse failed on {name}: {r.stderr.decode('utf-8', 'replace')}")
        this = r.stderr.decode("utf-8", "replace").strip()
        if parser != "?" and this != parser:
            sys.exit(f"{name} was parsed by a different parser ({this}) than the other chapters ({parser})")
        parser = this
        for line in r.stdout.decode("utf-8").splitlines():
            u = json.loads(line)
            if (name, u["sentence"]) not in rows:
                continue
            u["file"] = name
            units.append(u)
            got.setdefault((name, u["sentence"]), []).append((u["dialogue"], u["words"]))
    # Every sampled sentence must give exactly the units its recorded words imply.
    for key, want in rows.items():
        if got.get(key, []) != want:
            sys.exit(f"{key[0]} sentence {key[1]}: deck's units no longer match the POS sample's words; the segmentation changed")
    covered = set(got)
    for k, u in enumerate(units):
        u["id"] = k + 1
    fp = units_fingerprint(units)
    write_fresh(out / "units.json", json.dumps({"fingerprint": fp, "parser": parser, "units": units}, ensure_ascii=False))
    lines = [f"# units {fp}", ""]
    for u in units:
        lines.append(f"## {u['id']}  {u['file']} sentence {u['sentence']}{' dialogue' if u['dialogue'] else ''}"
                     f"{'  [FULL: give every head]' if u['id'] <= FULL else ''}")
        n = len(u["words"])
        ok = u["depth"] is not None
        for k, w in enumerate(u["words"]):
            if ok:
                h = u["head"][k]
                lines.append(f"  {k + 1:>2} {w:<16} {u['pos'][k]:<6} {u['dep'][k]:<10} <- {0 if h < 0 else h + 1}")
            else:
                lines.append(f"  {k + 1:>2} {w}")
        if ok:
            root = u["head"].index(-1) + 1
            coord = u["clauses"] - 1 - u["subordinate"]
            lines.append(f"  spaCy: root {root}{'' if u['root_pos'] is not None else ' (not a verb)'}, "
                         f"subordinate {u['subordinate']}, coordinated {coord}, depth {u['depth']}")
        else:
            lines.append(f"  spaCy: no usable parse for this unit ({n} words)")
        lines.append("")
    write_fresh(out / "sheet.txt", "\n".join(lines))
    gold = out / "gold.txt"
    if gold.exists() and not gold.read_text(encoding="utf-8-sig").startswith(f"# units {fp}"):
        print(f"note: {gold} belongs to other units (or has no '# units' line); score will refuse it")
    print(f"{len(units)} units from {len(covered)} of {len(rows)} sampled sentences "
          f"({len(rows) - len(covered)} have no unit of 3+ words); {parser}")
    print(f"wrote {out / 'sheet.txt'}: write {gold} by hand, starting with the line '# units {fp}'")


def tree_depth(heads):
    """Depth of a tree given 1-based heads (0 = root); None if it is not a tree."""
    n = len(heads)
    if heads.count(0) != 1 or any(not (0 <= h <= n) for h in heads):
        return None
    best = 0
    for w in range(n):
        x, k = w, 1
        while heads[x] != 0:
            x = heads[x] - 1
            k += 1
            if k > n:
                return None
        best = max(best, k)
    return best


def read_gold(out, units):
    by_id = {u["id"]: u for u in units}
    fp = units_fingerprint(units)
    text = (out / "gold.txt").read_text(encoding="utf-8-sig")
    lines = text.splitlines()
    if not lines or lines[0].strip() != f"# units {fp}":
        sys.exit(f"gold.txt must start with '# units {fp}': its checks belong to other units, or the line is missing")
    gold = {}
    for ln, line in enumerate(lines[1:], 2):
        line = line.split("#")[0].strip()
        if not line:
            continue
        main, bar, heads = line.partition("|")
        try:
            uid, root, sub, coord = map(int, main.split())  # exactly four numbers
            hs = [int(x) for x in heads.split()] if bar else None
        except ValueError:
            sys.exit(f"gold.txt line {ln}: expected '<id> <root> <sub> <coord> [| heads]'")
        if uid not in by_id:
            sys.exit(f"gold.txt line {ln}: no unit {uid}")
        if uid in gold:
            sys.exit(f"gold.txt line {ln}: unit {uid} has two lines")
        n = len(by_id[uid]["words"])
        if not (0 <= root <= n) or sub < 0 or coord < 0:
            sys.exit(f"gold.txt line {ln}: root must be 0..{n} and the counts 0 or more")
        if hs is not None:
            if len(hs) != n or tree_depth(hs) is None:
                sys.exit(f"gold.txt line {ln}: the heads must be {n} numbers forming one tree (one 0, no cycles)")
            if root != 0 and hs.index(0) + 1 != root:
                sys.exit(f"gold.txt line {ln}: the root field ({root}) is not the word the heads make the root")
        elif uid <= FULL:
            sys.exit(f"gold.txt line {ln}: unit {uid} is a FULL unit and needs every head")
        gold[uid] = (root, sub, coord, hs)
    missing = [u["id"] for u in units if u["id"] not in gold]
    if missing:
        sys.exit(f"{len(missing)} units have no gold line, first {missing[:5]}")
    return gold


def score(args):
    out = check_out(args.out)
    data = json.loads((out / "units.json").read_text(encoding="utf-8"))
    units = data["units"]
    if [u["id"] for u in units] != list(range(1, len(units) + 1)) or units_fingerprint(units) != data.get("fingerprint"):
        sys.exit("units.json's list of units (ids, chapters, sentences, streams, words) has been edited since it was prepared")
    gold = read_gold(out, units)
    n = len(units)
    failed = root_ok = verb_ok = sub_ok = coord_ok = 0
    frac_err, pos_err = [], []
    uas_n = uas_ok = 0
    depth_exact = depth_n = 0
    depth_err = []
    for u in units:
        g_root, g_sub, g_coord, g_heads = gold[u["id"]]
        g_verb = g_root != 0
        if g_heads is not None:
            depth_n += 1
            uas_n += len(g_heads)
        if u["depth"] is None:
            # The parser's reply could not be measured: wrong in every percentage, left out of the mean errors.
            failed += 1
            continue
        s_root = u["head"].index(-1) + 1
        s_verb = u["root_pos"] is not None
        # Right: the same main word and both call it a verb, or both call the unit verbless.
        root_ok += (s_verb and s_root == g_root) if g_verb else (not s_verb)
        verb_ok += s_verb == g_verb
        if s_verb and g_verb:
            pos_err.append(abs(s_root - g_root) / (len(u["words"]) - 1))
        s_sub = u["subordinate"]
        s_coord = u["clauses"] - 1 - s_sub
        sub_ok += s_sub == g_sub
        coord_ok += s_coord == g_coord
        frac_err.append(abs(s_sub / u["clauses"] - g_sub / (1 + g_sub + g_coord)))
        if g_heads is not None:
            s_heads = [0 if h < 0 else h + 1 for h in u["head"]]
            uas_ok += sum(a == b for a, b in zip(s_heads, g_heads))
            g_depth = tree_depth(g_heads)
            depth_exact += u["depth"] == g_depth
            depth_err.append(u["depth"] - g_depth)
    pct = lambda a, b: f"{100.0 * a / b:.1f}%" if b else "n/a"
    mean = lambda xs: sum(xs) / len(xs) if xs else float("nan")
    print(f"{n} units; {failed} with no usable parse (counted wrong in the percentages, left out of the mean errors); {data.get('parser', '?')}")
    print(f"main word right and a verb (or rightly verbless): {pct(root_ok, n)}")
    print(f"root is a verb, agreed:                   {pct(verb_ok, n)}")
    print(f"subordinate clauses, exact count:         {pct(sub_ok, n)}")
    print(f"coordinated verb clauses, exact count:    {pct(coord_ok, n)}")
    print(f"syntax.subord_frac mean absolute error:   {mean(frac_err):.3f} (over {len(frac_err)} parsed units)")
    print(f"syntax.root_pos mean absolute error:      {mean(pos_err):.3f} (over the {len(pos_err)} units both call verb-rooted)")
    if depth_n:
        print(f"fully checked units: {depth_n} ({uas_n} words): head accuracy (UAS) {pct(uas_ok, uas_n)}")
        print(f"  syntax.depth on those: exact {pct(depth_exact, depth_n)}; over the {len(depth_err)} parsed: mean absolute "
              f"error {mean([abs(x) for x in depth_err]):.2f} levels, mean signed error {mean(depth_err):+.2f}")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("prepare")
    p.add_argument("--bench", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    s = sub.add_parser("score")
    s.add_argument("--out", type=Path, required=True)
    a = ap.parse_args()
    (prepare if a.cmd == "prepare" else score)(a)


if __name__ == "__main__":
    main()
