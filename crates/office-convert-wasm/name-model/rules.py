"""rules.py <tests.json> <out>: the names to beat. `rule` is a document's first heading, `rule-line` that or a first line that looks like a title, and `rule-strict` only a heading or bold line that the text starts with."""

import json
import re
import sys
from prep import FIRST
from text import lines, words

GENERIC = {h.lower() for hs in FIRST.values() for h in hs}


def heading(text):
    for l in lines(text):
        if l and l[0] in (1, 2, 3) and l[1]:
            return l[1][:80]
    return None


HELLO = re.compile(
    r"^(dear|hi|hello|hey|to|good (morning|evening|afternoon)|sehr geehrte|liebe[rs]?|hallo|ch[eè]re?s?|madame|monsieur|bonjour|estimad[oa]s?|querid[oa]s?|hola|gentil[ei]|car[oa]|egregi|prezad[oa]s?|szanown[aiy]|beste|geachte)\b",
    re.I,
)


def first(text):
    """The heading, or else a first line that stands on its own, is short and doesn't end like a sentence or greeting."""
    h = None
    for n, l in enumerate(x for x in lines(text) if x):
        if n == 0 and l[0] in (0, 7, 8):
            s = l[1]
            if (
                2 <= len(s) <= 80
                and len(words(s)) <= 14
                and not re.search(r"[.,;:!?。，、：]$", s)
                and not HELLO.match(s)
            ):
                return s
        if l[0] in (1, 2, 3) and l[1]:
            return l[1][:80]
    return h


def strict(text):
    """The heading or bold line a document starts with, after any that only names a kind of text."""
    for l in lines(text):
        if not l or l[1].lower().rstrip(":") in GENERIC:
            continue
        return l[1][:80] if l[0] in (1, 2, 3, 8) and l[1] else None
    return None


if __name__ == "__main__":
    tests, out = json.load(open(sys.argv[1])), sys.argv[2]
    for name, rule in (("rule", heading), ("rule-line", first), ("rule-strict", strict)):
        json.dump(
            {d["id"]: rule(d["text"]) for d in tests}, open(f"{out}-{name}.json", "w"), ensure_ascii=False, indent=1
        )
