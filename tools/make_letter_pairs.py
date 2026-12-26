"""Rebuild data/letter_pairs.json from word lists: make_letter_pairs.py FILE:ENCODING ...

For each pair of letters it stores log10 of the chance that the second follows the first,
taken from the language where the pair is most common. The shipped file was built from
LibreOffice's pl_PL.dic (ISO-8859-2) and /usr/share/dict/words (UTF-8).
"""

import json
import math
import re
import sys
import unicodedata
from collections import Counter
from pathlib import Path
from string import ascii_lowercase as LETTERS

OUT = Path(__file__).resolve().parent.parent / "data" / "letter_pairs.json"


def plain(word):
    """Lower case without accents: Polish letters are typed as AltGr plus the plain key."""
    word = word.lower().replace("ł", "l")
    return "".join(c for c in unicodedata.normalize("NFD", word) if not unicodedata.combining(c))


def pair_scores(words):
    pairs = Counter(a + b for w in words for a, b in zip(w, w[1:]))
    firsts = Counter(a for w in words for a in w[:-1])
    return {a + b: math.log10((pairs[a + b] + 1) / (firsts[a] + 26)) for a in LETTERS for b in LETTERS}


def main():
    languages = []
    for arg in sys.argv[1:]:
        path, encoding = arg.rsplit(":", 1)
        entries = (plain(line.split("/")[0].strip()) for line in open(path, encoding=encoding))
        languages.append(pair_scores([w for w in entries if re.fullmatch("[a-z]+", w)]))
    best = {pair: round(max(scores[pair] for scores in languages), 2) for pair in languages[0]}
    OUT.write_text(json.dumps(best) + "\n")


if __name__ == "__main__":
    main()
