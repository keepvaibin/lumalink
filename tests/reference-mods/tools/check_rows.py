# SPDX-FileCopyrightText: 2026 keepvaibin
# SPDX-License-Identifier: GPL-3.0-only

"""check_rows.py: proves the trip log's lines are properly written in all 14 game languages.

    python -X utf8 -I tools/check_rows.py        (from tests/reference-mods; exit code 0 when every check holds)

For each key of 03-hud-change/layers/base/merge/MessageData/messages.json: a row for each of the game's 14 languages, no row empty,
no row the English line unless that line is the same in the language (a name or a symbol), the placeholders {count} the
same as the English line's, and a line of each non-Latin language in its own script (Japanese kana or kanji, Korean
hangul, Chinese han characters).
"""
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
LANGS = ["UsEnglish", "EuEnglish", "UsFrench", "EuFrench", "UsSpanish", "EuSpanish", "EuGerman", "EuItalian", "EuDutch",
         "UsPortuguese", "JpJapanese", "KrKorean", "CnSimpChinese", "TwTradChinese"]
SCRIPT = {"JpJapanese": r"[぀-ヿ一-鿿]", "KrKorean": r"[가-힣]",
          "CnSimpChinese": r"[一-鿿]", "TwTradChinese": r"[一-鿿]"}
SAME_AS_ENGLISH_OK = set()
bad = []
lines = json.load(open(os.path.join(HERE, "..", "03-hud-change", "layers", "base", "merge", "MessageData", "messages.json"),
                       encoding="utf-8"))["lines"]
for key, row in lines.items():
    english = row["default"]
    holes = set(re.findall(r"\{(\w+)\}", english))
    for lang in LANGS:
        s = row.get(lang)
        if not s:
            bad.append("%s: no row for %s" % (key, lang))
            continue
        if set(re.findall(r"\{(\w+)\}", s)) != holes:
            bad.append("%s %s: placeholders %s, the English line has %s" % (key, lang, sorted(re.findall(r"\{(\w+)\}", s)), sorted(holes)))
        if lang in SCRIPT and not re.search(SCRIPT[lang], s):
            bad.append("%s %s: not in the language's script: %s" % (key, lang, s))
        if lang not in ("UsEnglish", "EuEnglish") and s == english and key not in SAME_AS_ENGLISH_OK:
            bad.append("%s %s: the English line" % (key, lang))
    if row["UsFrench"] == row["UsSpanish"] or row["EuGerman"] == row["EuDutch"]:
        bad.append("%s: two languages share a line" % key)
print("%d keys, %d languages: %s" % (len(lines), len(LANGS), "all rows good" if not bad else "%d problems" % len(bad)))
for b in bad:
    print("  ", b)
sys.exit(1 if bad else 0)
