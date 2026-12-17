"""Checks for scripts/deps_spacy.py's word alignment (needs the pinned spaCy and model):

    .venv/Scripts/python -I scripts/test_deps_spacy.py
"""
import importlib.util
from pathlib import Path

spec = importlib.util.spec_from_file_location("deps_spacy", Path(__file__).with_name("deps_spacy.py"))
d = importlib.util.module_from_spec(spec)
spec.loader.exec_module(d)
import en_core_web_sm  # noqa: E402

nlp = en_core_web_sm.load(exclude=["ner", "lemmatizer"])


def tree_ok(head):
    """One root, and every word climbs to it."""
    if head.count(-1) != 1:
        return False
    for w in range(len(head)):
        x, k = w, 0
        while head[x] != -1:
            x, k = head[x], k + 1
            if k > len(head):
                return False
    return True


# A token deck reads as two words is split at the word edges, each piece its own head before parsing.
doc = d.split_at_words(nlp.make_doc("Scores 1013/1040"), [(0, 6), (7, 11), (12, 16)])
assert [t.text for t in doc] == ["Scores", "1013", "/", "1040"]
assert all(t.head.i == t.i for t in doc)

# After parsing, every word has a place in one tree, whichever piece becomes the root (in the
# first case the later piece, "1040").
for text, words in [
    ("1013/1040", [(0, 4), (5, 9)]),
    ("Done e.g. well", [(0, 4), (5, 6), (7, 8), (10, 14)]),
    ("He went 3/4 home", [(0, 2), (3, 7), (8, 9), (10, 11), (12, 16)]),
    ("I don't think so", [(0, 1), (2, 7), (8, 13), (14, 16)]),
]:
    r = d.parse_unit(nlp, text, words)
    assert len(r["head"]) == len(words) and tree_ok(r["head"]), (text, r)
    if text == "1013/1040":
        assert r["head"] == [1, -1], r  # the later piece is the root (pinned spaCy 3.8.21)
print("ok")
