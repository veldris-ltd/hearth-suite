#!/usr/bin/env python3
"""Convert the WordNet 3.1 database into the Hearth lexicon dataset (P13.4).

    build_wordnet.py --dict DIR --out FILE.json [--check]

DIR is the WordNet 3.1 `dict` directory (data.* and index.* files). FILE.json
is written in the shape every Hearth lexicon reads (`crates/lexicon`,
`packages/lexicon`): `{ "license": ..., "source": ..., "entries": { word:
{ pos, definitions, synonyms, antonyms } } }`. With `--check` the script
builds into memory and fails if FILE.json differs, so CI can prove the
committed file is exactly what this script makes from the pinned source.

Rules (each is a documented choice in docs/build/programme/status.md, P13.4):

- Keys are the single-word lemmas that the lexicon's `normalize` leaves
  unchanged (`[a-z'-]`). Phrases ("ice_cream") are not keys, because a query
  is normalised to one token, but they appear as synonyms ("ice cream").
- Senses follow WordNet's own frequency order. A word's parts of speech are
  ordered by tagged frequency (index.sense); `pos` is the first. Senses of
  any other part of speech start with it, as "(noun) ".
- A definition is the gloss before its usage examples, with a capital letter
  and a full stop.
- Synonyms are the other members of the word's synsets, in sense order, then
  for adjectives the members of "similar to" synsets (WordNet's adjective
  clusters).
  Antonyms are WordNet's lexical antonym pointers from the word itself.
- Caps keep the dataset small: MAX_DEFINITIONS (each part of speech first
  gets up to PER_POS_FIRST senses), MAX_SYNONYMS, MAX_ANTONYMS.

Standard library only. Output is deterministic (sorted keys, fixed caps).
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from collections import defaultdict
from pathlib import Path

MAX_DEFINITIONS = 6
PER_POS_FIRST = 2
MAX_SYNONYMS = 16
MAX_ANTONYMS = 8

# WordNet file suffix -> Hearth part of speech. Satellites ("s") are adjectives.
POS_FILES = {"noun": "noun", "verb": "verb", "adj": "adjective", "adv": "adverb"}
SS_TYPE = {"n": "noun", "v": "verb", "a": "adjective", "s": "adjective", "r": "adverb"}
POS_ORDER = ["noun", "verb", "adjective", "adverb"]
# index.sense lex_sense ss_type digit -> part of speech (1 n, 2 v, 3 a, 4 r, 5 s).
SENSE_POS = {"1": "noun", "2": "verb", "3": "adjective", "4": "adverb", "5": "adjective"}

KEY = re.compile(r"^[a-z'-]+$")
# Adjective position markers in data.adj: "(a)", "(p)", "(ip)".
MARKER = re.compile(r"\((?:a|p|ip)\)$")

LICENSE = (
    "WordNet 3.1 Copyright 2011 by Princeton University. All rights reserved. "
    "Used under the WordNet licence (permissive; see NOTICE and "
    "docs/dependency-licences.md). THIS DATABASE IS PROVIDED \"AS IS\" AND "
    "PRINCETON UNIVERSITY MAKES NO REPRESENTATIONS OR WARRANTIES, EXPRESS OR "
    "IMPLIED. Converted for Hearth Suite by scripts/lexicon/build_wordnet.py; "
    "definitions are trimmed to the gloss before its examples."
)
SOURCE = "wordnet-3.1"


def is_licence_line(line: str) -> bool:
    """WordNet data and index files open with numbered licence lines ("  1 ...")."""
    return line.startswith("  ")


def word_text(raw: str) -> str:
    return MARKER.sub("", raw).replace("_", " ")


def definition(gloss: str) -> str:
    """The gloss before its examples, capitalised, ending with a full stop."""
    text = gloss.strip()
    # Examples follow as `; "..."`; a gloss may also start straight with one.
    cut = text.find('"')
    if cut != -1:
        text = text[:cut]
    text = text.strip().rstrip(";").strip()
    if not text:
        return ""
    # Capitalise the first letter, after a leading domain such as "(baseball) ".
    lead = re.match(r"^(\([^)]*\)\s*)?", text).end()
    if lead < len(text):
        text = text[:lead] + text[lead].upper() + text[lead + 1 :]
    if text[-1] not in ".!?":
        text += "."
    return text


def parse_data(path: Path) -> dict[int, dict]:
    """offset -> { words, antonyms: {word_index: [(offset, pos, word_index)]}, similar, definition, pos }."""
    synsets: dict[int, dict] = {}
    with path.open(encoding="utf-8") as fh:
        for line in fh:
            if is_licence_line(line):
                continue
            head, _, gloss = line.partition(" | ")
            fields = head.split()
            offset = int(fields[0])
            w_cnt = int(fields[3], 16)
            words = [fields[4 + 2 * i] for i in range(w_cnt)]
            i = 4 + 2 * w_cnt
            p_cnt = int(fields[i])
            i += 1
            antonyms: dict[int, list[tuple[int, str, int]]] = defaultdict(list)
            similar: list[int] = []
            for _ in range(p_cnt):
                symbol, target, target_pos, src_tgt = fields[i : i + 4]
                i += 4
                if symbol == "&":
                    similar.append(int(target))
                elif symbol == "!":
                    src, tgt = int(src_tgt[:2], 16), int(src_tgt[2:], 16)
                    antonyms[src].append((int(target), SS_TYPE[target_pos], tgt))
            synsets[offset] = {
                "words": words,
                "antonyms": antonyms,
                "similar": similar,
                "definition": definition(gloss),
                "pos": SS_TYPE[fields[2]],
            }
    return synsets


def parse_index(path: Path) -> dict[str, list[int]]:
    """lemma -> synset offsets in WordNet's sense-frequency order."""
    lemmas: dict[str, list[int]] = {}
    with path.open(encoding="utf-8") as fh:
        for line in fh:
            if is_licence_line(line):
                continue
            fields = line.split()
            lemma = fields[0]
            synset_cnt = int(fields[2])
            lemmas[lemma] = [int(o) for o in fields[-synset_cnt:]]
    return lemmas


def parse_tag_counts(path: Path) -> dict[tuple[str, str], int]:
    """(lemma, pos) -> total tagged frequency, from index.sense."""
    counts: dict[tuple[str, str], int] = defaultdict(int)
    with path.open(encoding="utf-8") as fh:
        for line in fh:
            sense_key, _offset, _number, tag_cnt = line.split()
            lemma, _, lex_sense = sense_key.partition("%")
            counts[(lemma, SENSE_POS[lex_sense[0]])] += int(tag_cnt)
    return counts


def pick_definitions(present: list[str], senses: dict[str, list[str]]) -> list[str]:
    """Up to MAX_DEFINITIONS senses, grouped by part of speech in `present` order.

    Each part of speech first gets up to PER_POS_FIRST of its most frequent
    senses, so "run" shows its noun senses as well as its many verb senses;
    the remaining slots go to further senses in part-of-speech order.
    """
    chosen = {pos: senses[pos][:PER_POS_FIRST] for pos in present}
    room = MAX_DEFINITIONS - sum(len(v) for v in chosen.values())
    for pos in present:
        extra = senses[pos][len(chosen[pos]) : len(chosen[pos]) + max(room, 0)]
        chosen[pos] += extra
        room -= len(extra)
    out: list[str] = []
    for pos in present:
        # The entry's `pos` labels its own senses; other parts of speech say theirs.
        label = f"({pos}) " if pos != present[0] else ""
        out += [label + d for d in chosen[pos]]
    return out[:MAX_DEFINITIONS]


def build(dict_dir: Path) -> dict:
    data: dict[str, dict[int, dict]] = {}
    index: dict[str, dict[str, list[int]]] = {}
    for suffix, pos in POS_FILES.items():
        data[pos] = parse_data(dict_dir / f"data.{suffix}")
        index[pos] = parse_index(dict_dir / f"index.{suffix}")
    tags = parse_tag_counts(dict_dir / "index.sense")

    def synset(pos: str, offset: int) -> dict:
        return data[pos][offset]

    entries: dict[str, dict] = {}
    lemmas = sorted({lemma for pos in POS_ORDER for lemma in index[pos]})
    for lemma in lemmas:
        if not KEY.match(lemma):
            continue
        present = [pos for pos in POS_ORDER if lemma in index[pos]]
        # Most frequently tagged part of speech first; ties keep POS_ORDER.
        present.sort(key=lambda pos: -tags.get((lemma, pos), 0))
        senses = {pos: [d for o in index[pos][lemma] if (d := synset(pos, o)["definition"])] for pos in present}
        definitions = pick_definitions(present, senses)
        synonyms: list[str] = []
        antonyms: list[str] = []
        for pos in present:
            for offset in index[pos][lemma]:
                ss = synset(pos, offset)
                for n, raw in enumerate(ss["words"], start=1):
                    word = word_text(raw)
                    if word.lower() == lemma:
                        for target, target_pos, tgt in ss["antonyms"].get(n, []):
                            other = word_text(synset(target_pos, target)["words"][tgt - 1])
                            if other not in antonyms:
                                antonyms.append(other)
                    elif word not in synonyms and word.lower() != lemma:
                        synonyms.append(word)
        # Adjectives keep most near-synonyms in "similar to" clusters (head and
        # satellite synsets); they follow the direct synonyms.
        if "adjective" in present:
            for offset in index["adjective"][lemma]:
                for other in synset("adjective", offset)["similar"]:
                    for raw in synset("adjective", other)["words"]:
                        word = word_text(raw)
                        if word not in synonyms and word.lower() != lemma:
                            synonyms.append(word)
        if not definitions:
            continue
        entries[lemma] = {
            "pos": present[0],
            "definitions": definitions,
            "synonyms": synonyms[:MAX_SYNONYMS],
            "antonyms": antonyms[:MAX_ANTONYMS],
        }
    return {"license": LICENSE, "source": SOURCE, "entries": entries}


def render(dataset: dict) -> str:
    # One entry per line: compact, yet reviewable as a line diff.
    lines = [
        "{",
        f'"license": {json.dumps(dataset["license"])},',
        f'"source": {json.dumps(dataset["source"])},',
        '"entries": {',
    ]
    items = sorted(dataset["entries"].items())
    for n, (word, record) in enumerate(items):
        sep = "," if n < len(items) - 1 else ""
        body = json.dumps(record, ensure_ascii=False, separators=(",", ":"))
        lines.append(f"{json.dumps(word)}:{body}{sep}")
    lines += ["}", "}", ""]
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dict", required=True, type=Path, help="WordNet 3.1 dict directory")
    parser.add_argument("--out", required=True, type=Path, help="dataset JSON to write or check")
    parser.add_argument("--check", action="store_true", help="fail if --out differs")
    args = parser.parse_args()

    text = render(build(args.dict))
    if args.check:
        current = args.out.read_text(encoding="utf-8") if args.out.exists() else ""
        if current != text:
            print(f"build_wordnet: {args.out} is not what this script makes", file=sys.stderr)
            return 1
        print(f"build_wordnet: {args.out} matches the pinned WordNet 3.1 source")
        return 0
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(text, encoding="utf-8")
    count = text.count("\n") - 6
    print(f"build_wordnet: wrote {count} entries to {args.out} ({len(text.encode()):,} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
