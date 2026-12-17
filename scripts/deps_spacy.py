"""Dependency parses for Prose Sound Deck's experimental syntax signals (spec P4, families 7 and 8).

Not shipped: an offline experiment, run by `deck analyze --deps-python <python> --deps-script
scripts/deps_spacy.py`. It reads one JSON request on stdin and writes one JSON reply on stdout.

Request: {"units": [{"text": "...", "words": [[start, end], ...]}, ...]}
    Each unit is one part of a sentence (its narration or its dialogue), parsed on its own as
    exactly one sentence. `words` are deck's words, as half-open character offsets into `text`.
Reply:   {"parser": {...versions...}, "units": [{"head": [...], "dep": [...], "pos": [...]}, ...]}
    One entry per deck word: the index of its head word in the unit (-1 for the root), and the
    dependency label and coarse POS of the token that heads the word (spaCy may split a word such
    as "don't" into two tokens; punctuation tokens belong to no word and are skipped over). A
    unit that cannot be aligned honestly (a word no token covers, a token over several words, or
    no single root among the words) comes back with empty lists, which deck counts as no parse (null values).

Pinned versions (spec: "a pinned spaCy subprocess"): spaCy and en_core_web_sm as below. Another
version is refused unless --any-version is given, so measurements stay comparable.
"""

import bisect
import json
import sys

PINNED_SPACY = "3.8.21"
PINNED_MODEL = "en_core_web_sm"
PINNED_MODEL_VERSION = "3.8.0"


def fail(msg):
    sys.stderr.write("deps_spacy: " + msg + "\n")
    sys.exit(1)


def load(any_version):
    try:
        import spacy
    except ImportError:
        fail("spaCy is not installed in this Python (pip install spacy==%s)" % PINNED_SPACY)
    # The installed package itself (spacy.load by name would also accept a folder of that name in
    # the working directory).
    try:
        import en_core_web_sm as model
    except ImportError:
        fail("the %s model is not installed (python -m spacy download %s-%s --direct)" % (PINNED_MODEL, PINNED_MODEL, PINNED_MODEL_VERSION))
    nlp = model.load(exclude=["ner", "lemmatizer"])
    got = (spacy.__version__, getattr(model, "__version__", nlp.meta.get("version", "?")))
    if nlp.meta.get("name") != PINNED_MODEL.split("_", 1)[1] or nlp.meta.get("version") != got[1]:
        fail("the installed %s package does not describe itself as that model" % PINNED_MODEL)
    if not any_version and got != (PINNED_SPACY, PINNED_MODEL_VERSION):
        fail(
            "spaCy %s with %s %s is installed, but the pinned versions are spaCy %s with %s %s "
            "(deck: --deps-any-version to use them anyway)" % (got[0], PINNED_MODEL, got[1], PINNED_SPACY, PINNED_MODEL, PINNED_MODEL_VERSION)
        )
    return nlp, {"name": "spacy", "spacy": got[0], "model": PINNED_MODEL, "model_version": got[1], "pinned": got == (PINNED_SPACY, PINNED_MODEL_VERSION)}


def split_at_words(doc, words):
    """Split, before parsing, any token that runs over more than one deck word (spaCy keeps
    "1013/1040" or "e.g." whole where deck reads two words), at the words' edges, so every word
    gets its own tokens and its own place in the tree."""
    cuts = sorted({c for a, b in words for c in (a, b)})
    ends = [e for _, e in words]
    plans = []
    for tok in doc:
        a, b = tok.idx, tok.idx + len(tok.text)
        inner = [c for c in cuts[bisect.bisect_right(cuts, a):bisect.bisect_left(cuts, b)]]
        # Words overlapping the token: those ending after a and starting before b.
        k = bisect.bisect_right(ends, a)
        covered = 0
        while k < len(words) and words[k][0] < b:
            covered += 1
            k += 1
        if covered > 1 and inner:
            edges = [a] + inner + [b]
            plans.append((tok.i, [tok.text[x - a:y - a] for x, y in zip(edges, edges[1:])]))
    if plans:
        with doc.retokenize() as r:
            for i, orths in plans:
                # Every piece starts as its own head (no arcs yet), as unparsed tokens do; the
                # parser then sets every head.
                r.split(doc[i], orths, heads=[(doc[i], j) for j in range(len(orths))])
    return doc


def parse_unit(nlp, text, words):
    n = len(words)
    if n == 0:
        return {"head": [], "dep": [], "pos": []}
    doc = split_at_words(nlp.make_doc(text), words)
    # One unit is one sentence: no sentence breaks inside it.
    for i, tok in enumerate(doc):
        tok.is_sent_start = i == 0
    for _, proc in nlp.pipeline:
        doc = proc(doc)

    # Which deck words each token overlaps (one, or none for punctuation). Tokens over several
    # words were split before parsing; any left (none expected) would have no single place in a
    # word-level tree, so the unit comes back unparsed rather than with an invented attachment.
    ends = [e for _, e in words]
    # Each token's depth in spaCy's tree (the root is 0).
    depth = []
    for tok in doc:
        k, t = 0, tok
        while t.head.i != t.i and k <= len(doc):
            t, k = t.head, k + 1
        depth.append(k)
    owners = []
    tokens_of = [[] for _ in range(n)]
    failed = {"head": [], "dep": [], "pos": []}
    for tok in doc:
        a, b = tok.idx, tok.idx + len(tok.text)
        hits = []
        k = bisect.bisect_right(ends, a)
        while k < n and words[k][0] < b:
            hits.append(k)
            tokens_of[k].append(tok)
            k += 1
        if len(hits) > 1:
            return failed
        owners.append(hits)

    head, dep, pos = [None] * n, ["dep"] * n, ["X"] * n
    for w in range(n):
        toks = tokens_of[w]
        if not toks:
            return failed  # a word no token covers: no honest parse
        # The token that heads the word: a non-punctuation token if there is one (so the "'" of
        # "'em" never stands for the word), and of those the one nearest spaCy's root (the word's
        # own top, not a dependent that happens to attach outside it).
        rep = min(toks, key=lambda t: (t.pos_ == "PUNCT", depth[t.i], t.i))
        # Climb from it past punctuation and the word's own tokens to the governing word.
        tok, steps, h = rep, 0, None
        while tok.head.i != tok.i and steps <= len(doc):
            tok = tok.head
            steps += 1
            if owners[tok.i] and w not in owners[tok.i]:
                h = owners[tok.i][0]
                break
        head[w] = -1 if h is None else h
        dep[w] = "ROOT" if h is None else rep.dep_
        pos[w] = rep.pos_
    if head.count(-1) != 1:
        return failed  # no single root among the words (the root was punctuation)
    for w in range(n):  # every word must reach the root: no word-level cycle
        x, k = w, 0
        while head[x] != -1:
            x, k = head[x], k + 1
            if k > n:
                return failed
    return {"head": head, "dep": dep, "pos": pos}


def main():
    any_version = "--any-version" in sys.argv[1:]
    try:
        req = json.loads(sys.stdin.buffer.read().decode("utf-8"))
        units = req["units"]
    except (ValueError, KeyError, TypeError) as e:
        fail("bad request: %s" % e)
    nlp, parser = load(any_version)
    out = []
    for u in units:
        text, words = u["text"], [tuple(x) for x in u["words"]]
        if any(not (0 <= s < e <= len(text)) for s, e in words):
            fail("bad request: a word lies outside its unit's text")
        out.append(parse_unit(nlp, text, words))
    sys.stdout.buffer.write(json.dumps({"parser": parser, "units": out}).encode("utf-8"))


if __name__ == "__main__":
    main()
