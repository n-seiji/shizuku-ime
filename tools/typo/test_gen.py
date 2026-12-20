import gen


def test_del_dup_swap_near_edits():
    got = {(v, k, p) for v, k, p in gen.edits("ab")}
    assert ("b", "del", 0) in got
    assert ("aab", "dup", 0) in got
    assert ("ba", "swap", 0) in got
    assert ("sb", "near", 0) in got  # s is next to a on QWERTY


def test_swap_of_equal_keys_is_not_an_edit():
    assert all(k != "swap" for _, k, _ in gen.edits("aa"))


def test_to_kana_accepts_alternate_spellings():
    assert gen.to_kana("si") == gen.to_kana("shi") == "し"
    assert gen.to_kana("kanta") == gen.to_kana("kannta") == "かんた"
    assert gen.to_kana("kitte") == "きって"


def test_to_kana_rejects_leftovers():
    assert gen.to_kana("kyouhat") is None


def test_another_spelling_of_the_same_kana_is_dropped():
    assert all(v != "kannta" for v, _, _ in gen.variants("kanta"))
    assert "kanta" not in {v for v, _, _ in gen.variants("kannta")}


def test_n_before_vowel_changes_the_reading():
    assert "konitiha" in {v for v, _, _ in gen.variants("konnitiha")}


def test_original_and_duplicates_never_appear():
    vs = [v for v, _, _ in gen.variants("arigatou")]
    assert "arigatou" not in vs and len(vs) == len(set(vs))


def test_moras_split_romaji():
    assert gen.moras("tokoro") == ["to", "ko", "ro"]
    assert gen.moras("kitto") == ["ki", "tto"]
    assert gen.moras("konnnitiha") == ["ko", "nn", "ni", "ti", "ha"]
    assert gen.moras("kyouha") == ["kyo", "u", "ha"]


def test_mora_transposition_swaps_whole_moras():
    got = {(v, p) for v, k, p in gen.edits("tokoro") if k == "mswap"}
    assert ("kotoro", 0) in got and ("toroko", 2) in got


def test_mora_transposition_skips_identical_moras():
    assert all(k != "mswap" for _, k, _ in gen.edits("kaka"))


def test_look_ahead_and_look_behind_substitutions():
    by_kind = {k: {v for v, kk, _ in gen.edits("otibaga") if kk == k} for k in ("la", "lb")}
    assert "otigaga" in by_kind["la"]  # ba takes the consonant of the ga after it
    assert "otitaga" in by_kind["lb"]  # ba takes the consonant of the ti before it


def test_a_variant_reachable_two_ways_is_named_by_the_specific_mechanism():
    assert ("otigaga", "la", 3) in gen.variants("otibaga")  # g is also a QWERTY neighbour of b


def test_extra_key_inserts_a_neighbour_before_or_after():
    got = {v for v, k, _ in gen.edits("ka") if k == "extra"}
    assert "kja" in got and "kaz" in got and "kka" not in got


def test_every_kind_has_a_stratum_and_a_weight():
    assert set(gen.KINDS) == set(gen.STRATUM) == set(gen.KIND_WEIGHT)


def test_sample_is_deterministic_and_capped():
    a = gen.sample("yorosiku", 12, 1)
    assert a == gen.sample("yorosiku", 12, 1)
    assert len(a) == 12 and a != gen.sample("yorosiku", 12, 2)


def test_sample_follows_the_kind_weights():
    counts = {s: 0 for s in set(gen.STRATUM.values())}
    for seed in range(300):
        for _, kind, _ in gen.sample("arigatougozaimasu", 5, seed):
            counts[gen.STRATUM[kind]] += 1
    total = sum(counts.values())
    assert 0.45 < counts["key-sub"] / total < 0.65
    assert 0.15 < counts["key-ins"] / total < 0.30
    assert 0.10 < counts["key-del"] / total < 0.25
    assert counts["key-swap"] + counts["mora-swap"] < 0.12 * total


def test_consonants_are_substituted_more_often_than_vowels():
    hits = {"cons": 0, "vowel": 0}
    for seed in range(400):
        for _, kind, pos in gen.sample("kakikukeko", 3, seed):
            if kind == "near":
                hits["cons" if "kakikukeko"[pos] not in "aiueo" else "vowel"] += 1
    assert hits["cons"] > 1.5 * hits["vowel"] * 0.9


def test_prefixes_are_proper_and_at_least_three_long():
    assert gen.prefixes(["admin"]) == ["admin\tadm", "admin\tadmi"]


def test_shared_language_prefixes_are_measured_once_from_two_keys():
    rows = gen.prefixes(["website", "websaito"], min_length=2)
    assert [row.split("\t")[1] for row in rows] == [
        "we", "web", "webs", "websi", "websit", "websa", "websai", "websait",
    ]
