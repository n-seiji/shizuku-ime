"""python3 -I tools/gen_surnames.py JMnedict.xml.gz > resources/surnames.tsv

JMnedict (EDRDG, CC BY-SA 4.0): https://www.edrdg.org/pub/Nihongo/JMnedict.xml.gz
"""

import gzip
import re
import sys
import xml.etree.ElementTree as ET
from collections import defaultdict


def surnames(source):
    names = defaultdict(set)
    unclassified = defaultdict(set)
    for _, entry in ET.iterparse(source):
        if entry.tag != "entry":
            continue
        types = {e.text for e in entry.findall("trans/name_type")}
        if "family or surname" in types or "unclassified name" in types:
            table = names if "family or surname" in types else unclassified
            for reading in entry.findall("r_ele"):
                kana = reading.findtext("reb")
                if not re.fullmatch("[ぁ-ゖー]{2,}", kana):
                    continue
                for word in [e.text for e in reading.findall("re_restr")] or [e.text for e in entry.findall("k_ele/keb")]:
                    if re.fullmatch("[㐀-鿿々豈-﫿𠀀-𲎯ヶケノ]+", word):
                        table[kana].add(word)
        entry.clear()
    # 未分類の読みは、同じ読みの姓と一字違いで、かつ別の読みでも
    # その二表記がともに姓として収録されている場合に限って補う。
    readings = defaultdict(set)
    for kana, words in names.items():
        for word in words:
            readings[word].add(kana)
    for kana, words in names.items():
        variants = {
            word for word in unclassified.get(kana, ())
            if word in readings and word not in words and len(word) >= 2
            and any(
                len(other) == len(word)
                and readings[word] & readings[other]
                and sum(a != b for a, b in zip(word, other)) == 1
                for other in words
            )
        }
        yield kana, sorted(words) + sorted(variants)


with gzip.open(sys.argv[1]) as source:
    for kana, words in sorted(surnames(source)):
        print(kana, *words, sep="\t")
