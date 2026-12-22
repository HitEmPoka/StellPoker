#!/usr/bin/env python3
"""Golden hand-ranking vectors generator, validator and rank-table generator (Issue #989).

The JSON vector file (`fixtures/hand-ranking/v1/vectors.json`) is the single
source of truth consumed by three independent implementations:

  * Rust contract crate: `stellar-zk-cards/src/lib.rs`
  * Noir circuits library: `circuits/lib/src/cards.nr`
  * TypeScript frontend preview: `app/src/lib/hand-rank.ts`

Each vector describes a seven-card hand (two hole cards followed by five board
cards) and the canonical result every implementation must return:

  * `category`      - 0 (High Card) .. 9 (Royal Flush), matching `HandCategory`
  * `category_name` - the `HandCategory` variant name
  * `tiebreak`      - five rank indices (0 = two .. 12 = ace), most significant
                      first, right-padded with zeros
  * `score`         - canonical 20-bit packed score: `(category << 20) | tb`,
                      where `tb` packs the category's tie-break fields into the
                      bottom 20 bits. This is the exact value the Noir evaluator
                      returns and, with the category shifted to bits 28..31, the
                      `stellar_zk_cards::HandRank::score`.

`comparisons` describe ordered pairs of vectors (`a` vs `b`) and the expected
ordering (`1` = a beats b, `-1` = a loses to b, `0` = tie).

Usage:
    python3 scripts/generate_hand_ranking_vectors.py --check
    python3 scripts/generate_hand_ranking_vectors.py --update
    python3 scripts/generate_hand_ranking_vectors.py --validate path/to/vectors.json

`--check` (default) verifies the committed JSON vectors, the generated Noir test
module and the generated rank table are current. `--validate` checks any JSON
file against the reference evaluator and the corpus acceptance rules (all hand
categories, wheel straights, kicker tie-breaks and split-pot ties).
"""

from __future__ import annotations

import argparse
import itertools
import json
import sys
from collections import Counter
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
VECTORS = ROOT / "fixtures/hand-ranking/v1/vectors.json"
NOIR = ROOT / "circuits/lib/src/hand_ranking_vectors.nr"
RANK_TABLE = ROOT / "circuits/lib/src/rank_table.nr"
SCHEMA = "stellpoker.hand-ranking-vectors/v1"
CATS = [
    "HighCard",
    "OnePair",
    "TwoPair",
    "ThreeOfAKind",
    "Straight",
    "Flush",
    "FullHouse",
    "FourOfAKind",
    "StraightFlush",
    "RoyalFlush",
]
RANK_TABLE_LEAVES = 8192
RANK_TABLE_DEPTH = 13


def card(suit: int, rank: int) -> int:
    """Card value = suit * 13 + rank (suit 0..3, rank 0=2 .. 12=A)."""
    return suit * 13 + rank


def eval5(cards: list[int]) -> tuple[int, list[int], int]:
    """Evaluate exactly five cards.

    Returns `(category, canonical_tiebreak, score)` where `score` is
    `(category << 20) | tiebreak_fields` using the exact field layout shared
    by the Rust and Noir evaluators.
    """
    ranks = sorted((c % 13 for c in cards), reverse=True)
    suits = [c // 13 for c in cards]
    flush = len(set(suits)) == 1
    groups = sorted(Counter(ranks).items(), key=lambda kv: (-kv[1], -kv[0]))
    uniq = sorted(set(ranks), reverse=True)

    straight: int | None = None
    if len(uniq) == 5:
        if uniq[0] - uniq[4] == 4:
            straight = uniq[0]
        elif uniq == [12, 3, 2, 1, 0]:
            straight = 3  # wheel: five-high straight

    def canon(ranks5: list[int]) -> list[int]:
        return (ranks5 + [0, 0, 0, 0, 0])[:5]

    def tb_score(tb: list[int]) -> int:
        return (tb[0] << 16) | (tb[1] << 12) | (tb[2] << 8) | (tb[3] << 4) | tb[4]

    # Royal flush
    if flush and straight == 12:
        tb = canon(ranks)
        return 9, tb, (9 << 20) | tb_score(tb)

    # Straight flush (including wheel)
    if flush and straight is not None:
        tb = canon([straight])
        return 8, tb, (8 << 20) | (straight << 16)

    # Four of a kind + kicker
    if groups[0][1] == 4:
        quad = groups[0][0]
        kicker = next(r for r in ranks if r != quad)
        tb = canon([quad, kicker])
        return 7, tb, (7 << 20) | (quad << 4) | kicker

    # Full house (trips rank, then pair rank)
    if groups[0][1] == 3 and len(groups) > 1 and groups[1][1] == 2:
        trips = groups[0][0]
        pair = groups[1][0]
        tb = canon([trips, pair])
        return 6, tb, (6 << 20) | (trips << 4) | pair

    # Flush
    if flush:
        tb = canon(ranks)
        return 5, tb, (5 << 20) | tb_score(tb)

    # Straight (including wheel)
    if straight is not None:
        tb = canon([straight])
        return 4, tb, (4 << 20) | (straight << 16)

    # Three of a kind + two kickers
    if groups[0][1] == 3:
        trips = groups[0][0]
        kickers = [r for r in ranks if r != trips][:2]
        tb = canon([trips, kickers[0], kickers[1]])
        return 3, tb, (3 << 20) | (trips << 8) | (kickers[0] << 4) | kickers[1]

    # Two pair + kicker
    if groups[0][1] == 2 and len(groups) > 1 and groups[1][1] == 2:
        hi = max(groups[0][0], groups[1][0])
        lo = min(groups[0][0], groups[1][0])
        kicker = next(r for r in ranks if r != hi and r != lo)
        tb = canon([hi, lo, kicker])
        return 2, tb, (2 << 20) | (hi << 8) | (lo << 4) | kicker

    # One pair + three kickers
    if groups[0][1] == 2:
        pair = groups[0][0]
        kickers = [r for r in ranks if r != pair][:3]
        tb = canon([pair, kickers[0], kickers[1], kickers[2]])
        return (
            1,
            tb,
            (1 << 20)
            | (pair << 12)
            | (kickers[0] << 8)
            | (kickers[1] << 4)
            | kickers[2],
        )

    # High card
    tb = canon(ranks)
    return 0, tb, tb_score(tb)


def best7(seven: list[int]) -> tuple[int, list[int], int]:
    """Best five-card result from seven cards."""
    if len(seven) != 7 or len(set(seven)) != 7 or any(not 0 <= c < 52 for c in seven):
        raise ValueError(f"hand must contain 7 unique cards in 0..51: {seven}")
    best: tuple[int, list[int], int] | None = None
    for combo in itertools.combinations(seven, 5):
        result = eval5(list(combo))
        if best is None or (result[0], result[2]) > (best[0], best[2]):
            best = result
    assert best is not None
    return best


def V(id: str, hand: list[int], note: str, tags: list[str]) -> dict[str, Any]:
    cat, tb, score = best7(hand)
    return {
        "id": id,
        "hand": hand,
        "category": cat,
        "category_name": CATS[cat],
        "tiebreak": tb,
        "score": score,
        "note": note,
        "tags": tags,
    }


def build() -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    c = card
    vectors = [
        # Straight flush family, including wheel.
        V("royal_flush", [c(3, 12), c(3, 11), c(3, 10), c(3, 9), c(3, 8), c(0, 0), c(1, 1)],
          "Royal flush.", ["royal_flush", "flush"]),
        V("straight_flush_nine_high", [c(2, 7), c(2, 6), c(2, 5), c(2, 4), c(2, 3), c(0, 0), c(1, 1)],
          "Nine-high straight flush.", ["straight_flush", "flush"]),
        V("straight_flush_wheel", [c(3, 12), c(3, 0), c(3, 1), c(3, 2), c(3, 3), c(0, 11), c(1, 10)],
          "Wheel straight flush (A-2-3-4-5).", ["straight_flush", "wheel", "flush"]),
        # Quads with kicker tie-break.
        V("four_of_a_kind_aces_king_kicker", [c(0, 12), c(1, 12), c(2, 12), c(3, 12), c(2, 11), c(1, 10), c(0, 8)],
          "Four aces with a king kicker.", ["four_of_a_kind", "kicker"]),
        V("four_of_a_kind_aces_queen_kicker", [c(0, 12), c(1, 12), c(2, 12), c(3, 12), c(2, 10), c(1, 7), c(0, 5)],
          "Four aces with a queen kicker.", ["four_of_a_kind", "kicker"]),
        # Full house ordering and pair tie-break.
        V("full_house_aces_full_of_kings", [c(0, 12), c(1, 12), c(2, 12), c(2, 11), c(1, 11), c(0, 9), c(3, 8)],
          "Aces full of kings.", ["full_house"]),
        V("full_house_kings_full_of_aces", [c(2, 11), c(1, 11), c(0, 11), c(3, 12), c(1, 12), c(0, 9), c(3, 8)],
          "Kings full of aces.", ["full_house"]),
        V("full_house_kings_full_of_queens", [c(0, 11), c(1, 11), c(2, 11), c(0, 10), c(1, 10), c(2, 0), c(3, 1)],
          "Kings full of queens; pair rank breaks the full-house tie.", ["full_house", "kicker"]),
        V("full_house_kings_full_of_jacks", [c(0, 11), c(1, 11), c(2, 11), c(0, 9), c(1, 9), c(2, 0), c(3, 1)],
          "Kings full of jacks.", ["full_house", "kicker"]),
        # Flush.
        V("flush_ace_high", [c(2, 12), c(2, 11), c(2, 10), c(2, 9), c(2, 7), c(0, 0), c(1, 1)],
          "Ace-high flush.", ["flush"]),
        V("flush_king_high", [c(2, 11), c(2, 10), c(2, 9), c(2, 8), c(2, 6), c(0, 0), c(1, 1)],
          "King-high flush.", ["flush"]),
        # Straights, including wheel.
        V("straight_ace_high", [c(0, 12), c(1, 11), c(2, 10), c(3, 9), c(0, 8), c(1, 0), c(2, 1)],
          "Broadway straight.", ["straight"]),
        V("straight_wheel", [c(3, 12), c(0, 0), c(1, 1), c(2, 2), c(3, 3), c(2, 11), c(1, 10)],
          "Wheel straight (A-2-3-4-5).", ["straight", "wheel"]),
        V("straight_six_high", [c(3, 4), c(0, 3), c(1, 2), c(2, 1), c(3, 0), c(2, 11), c(1, 10)],
          "Six-high straight.", ["straight"]),
        # Trips with kicker tie-break.
        V("three_of_a_kind_aces_king_queen", [c(0, 12), c(1, 12), c(2, 12), c(0, 11), c(1, 10), c(2, 4), c(3, 3)],
          "Trip aces with king and queen kickers.", ["three_of_a_kind", "kicker"]),
        V("three_of_a_kind_aces_king_jack", [c(0, 12), c(1, 12), c(2, 12), c(0, 11), c(1, 9), c(2, 4), c(3, 3)],
          "Trip aces with king and jack kickers.", ["three_of_a_kind", "kicker"]),
        # Two pair with kicker tie-break.
        V("two_pair_aces_kings_queen", [c(0, 12), c(1, 12), c(2, 11), c(1, 11), c(2, 10), c(0, 4), c(3, 2)],
          "Aces and kings with a queen kicker.", ["two_pair", "kicker"]),
        V("two_pair_aces_kings_jack", [c(0, 12), c(1, 12), c(2, 11), c(1, 11), c(2, 9), c(0, 4), c(3, 2)],
          "Aces and kings with a jack kicker.", ["two_pair", "kicker"]),
        # One pair with kicker tie-break.
        V("one_pair_aces_king_queen_jack", [c(0, 12), c(1, 12), c(2, 11), c(1, 10), c(2, 9), c(0, 4), c(3, 2)],
          "Pair of aces with king, queen, jack kickers.", ["one_pair", "kicker"]),
        V("one_pair_aces_king_queen_ten", [c(0, 12), c(1, 12), c(2, 11), c(1, 10), c(2, 8), c(0, 4), c(3, 2)],
          "Pair of aces with king, queen, ten kickers.", ["one_pair", "kicker"]),
        # High card with kicker tie-break.
        V("high_card_ace_king_queen_jack_nine", [c(0, 12), c(1, 11), c(2, 10), c(3, 9), c(0, 7), c(1, 4), c(2, 2)],
          "Ace high with king, queen, jack, nine.", ["high_card", "kicker"]),
        V("high_card_ace_king_queen_jack_eight", [c(0, 12), c(1, 11), c(2, 10), c(3, 9), c(0, 6), c(1, 4), c(2, 2)],
          "Ace high with king, queen, jack, eight.", ["high_card", "kicker"]),
        # Exact split-pot tie (same ranks, different suits).
        V("tie_pair_aces_a", [c(0, 12), c(1, 12), c(2, 11), c(1, 10), c(2, 9), c(0, 4), c(3, 2)],
          "Pair of aces (suits A).", ["one_pair", "tie"]),
        V("tie_pair_aces_b", [c(2, 12), c(3, 12), c(3, 11), c(2, 10), c(3, 9), c(1, 4), c(0, 2)],
          "Pair of aces (suits B), same ranks: split pot.", ["one_pair", "tie"]),
    ]

    by_id = {v["id"]: v for v in vectors}
    comparisons = [
        ("royal_beats_straight_flush", "royal_flush", "straight_flush_nine_high", 1),
        ("wheel_sf_loses_to_nine_high_sf", "straight_flush_wheel", "straight_flush_nine_high", -1),
        ("straight_flush_beats_quads", "straight_flush_nine_high", "four_of_a_kind_aces_king_kicker", 1),
        ("quads_kicker_breaks_tie", "four_of_a_kind_aces_king_kicker", "four_of_a_kind_aces_queen_kicker", 1),
        ("quads_beat_full_house", "four_of_a_kind_aces_king_kicker", "full_house_aces_full_of_kings", 1),
        ("full_house_trips_rank_wins", "full_house_aces_full_of_kings", "full_house_kings_full_of_aces", 1),
        ("full_house_pair_kicker_breaks_tie", "full_house_kings_full_of_queens", "full_house_kings_full_of_jacks", 1),
        ("full_house_beats_flush", "full_house_aces_full_of_kings", "flush_ace_high", 1),
        ("flush_high_card_wins", "flush_ace_high", "flush_king_high", 1),
        ("flush_beats_straight", "flush_ace_high", "straight_ace_high", 1),
        ("straight_ace_high_beats_six_high", "straight_ace_high", "straight_six_high", 1),
        ("wheel_loses_to_six_high", "straight_wheel", "straight_six_high", -1),
        ("straight_beats_trips", "straight_ace_high", "three_of_a_kind_aces_king_queen", 1),
        ("trips_kicker_breaks_tie", "three_of_a_kind_aces_king_queen", "three_of_a_kind_aces_king_jack", 1),
        ("trips_beat_two_pair", "three_of_a_kind_aces_king_queen", "two_pair_aces_kings_queen", 1),
        ("two_pair_kicker_breaks_tie", "two_pair_aces_kings_queen", "two_pair_aces_kings_jack", 1),
        ("two_pair_beats_pair", "two_pair_aces_kings_queen", "one_pair_aces_king_queen_jack", 1),
        ("pair_kicker_breaks_tie", "one_pair_aces_king_queen_jack", "one_pair_aces_king_queen_ten", 1),
        ("pair_beats_high_card", "one_pair_aces_king_queen_jack", "high_card_ace_king_queen_jack_nine", 1),
        ("high_card_kicker_breaks_tie", "high_card_ace_king_queen_jack_nine", "high_card_ace_king_queen_jack_eight", 1),
        ("identical_ranks_tie", "tie_pair_aces_a", "tie_pair_aces_b", 0),
    ]
    out_comparisons = []
    for cid, a, b, ordering in comparisons:
        va, vb = by_id[a], by_id[b]
        actual = 1 if (va["category"], va["score"]) > (vb["category"], vb["score"]) else (
            -1 if (va["category"], va["score"]) < (vb["category"], vb["score"]) else 0
        )
        if actual != ordering:
            raise SystemExit(f"comparison {cid} ({a} vs {b}): expected {ordering}, reference gives {actual}")
        out_comparisons.append({"id": cid, "a": a, "b": b, "ordering": ordering})
    return vectors, out_comparisons


def validate(data: dict[str, Any]) -> list[str]:
    """Validate a vector document against the reference evaluator and corpus rules."""
    errors: list[str] = []
    if data.get("schema") != SCHEMA:
        errors.append(f"schema must be {SCHEMA!r}, got {data.get('schema')!r}")
    if data.get("version") != 1:
        errors.append(f"version must be 1, got {data.get('version')!r}")
    if data.get("category_names") != CATS:
        errors.append("category_names must list HandCategory variants 0..9")
    vectors = data.get("vectors")
    if not isinstance(vectors, list) or not vectors:
        return errors + ["vectors must be a non-empty list"]

    ids: set[str] = set()
    seen_cats: set[int] = set()
    seen_tags: set[str] = set()
    by_id: dict[str, dict[str, Any]] = {}
    for i, v in enumerate(vectors):
        label = v.get("id", f"vectors[{i}]") if isinstance(v, dict) else f"vectors[{i}]"
        if not isinstance(v, dict):
            errors.append(f"{label}: vector must be an object")
            continue
        vid = v.get("id")
        if not isinstance(vid, str) or not vid:
            errors.append(f"{label}: missing id")
        elif vid in ids:
            errors.append(f"{label}: duplicate id")
        else:
            ids.add(vid)
            by_id[vid] = v
        try:
            cat, tb, score = best7(v.get("hand"))
        except (TypeError, ValueError) as exc:
            errors.append(f"{label}: {exc}")
            continue
        if v.get("category") != cat:
            errors.append(f"{label}: category {v.get('category')!r} != reference {cat}")
        if v.get("category_name") != CATS[cat]:
            errors.append(f"{label}: category_name {v.get('category_name')!r} != reference {CATS[cat]!r}")
        if v.get("tiebreak") != tb:
            errors.append(f"{label}: tiebreak {v.get('tiebreak')!r} != reference {tb}")
        if v.get("score") != score:
            errors.append(f"{label}: score {v.get('score')!r} != reference {score}")
        if isinstance(v.get("tags"), list):
            seen_tags.update(t for t in v["tags"] if isinstance(t, str))
        seen_cats.add(cat)

    missing_cats = sorted(set(range(10)) - seen_cats)
    if missing_cats:
        errors.append(f"vectors do not cover categories: {missing_cats}")
    if "wheel" not in seen_tags:
        errors.append("vectors must include wheel straight cases (tag 'wheel')")
    if "tie" not in seen_tags:
        errors.append("vectors must include split-pot tie cases (tag 'tie')")
    if "kicker" not in seen_tags:
        errors.append("vectors must include kicker tie-break cases (tag 'kicker')")

    comparisons = data.get("comparisons")
    if not isinstance(comparisons, list) or not comparisons:
        errors.append("comparisons must be a non-empty list")
    else:
        tied = False
        kicker_decided = False
        for i, comp in enumerate(comparisons):
            label = comp.get("id", f"comparisons[{i}]") if isinstance(comp, dict) else f"comparisons[{i}]"
            if not isinstance(comp, dict):
                errors.append(f"{label}: comparison must be an object")
                continue
            va, vb = by_id.get(comp.get("a")), by_id.get(comp.get("b"))
            if va is None or vb is None:
                errors.append(f"{label}: references unknown vector id")
                continue
            cat_a, _, score_a = best7(va["hand"])
            cat_b, _, score_b = best7(vb["hand"])
            actual = 1 if (cat_a, score_a) > (cat_b, score_b) else (
                -1 if (cat_a, score_a) < (cat_b, score_b) else 0
            )
            if comp.get("ordering") != actual:
                errors.append(f"{label}: ordering {comp.get('ordering')!r} != reference {actual}")
            if actual == 0:
                tied = True
            if actual != 0 and cat_a == cat_b and cat_a in (1, 2, 3, 6, 7):
                kicker_decided = True
        if not tied:
            errors.append("comparisons must include a split-pot tie (ordering 0)")
        if not kicker_decided:
            errors.append("comparisons must include a kicker-decided same-category ordering")
    return errors


def render_json(vectors: list[dict[str, Any]], comparisons: list[dict[str, Any]]) -> str:
    return json.dumps(
        {
            "schema": SCHEMA,
            "version": 1,
            "generator": "python3 scripts/generate_hand_ranking_vectors.py --update",
            "description": (
                "Golden 7-card hand-ranking vectors shared by Rust (stellar-zk-cards), "
                "Noir (circuits/lib) and TypeScript (app) evaluators. Cards are "
                "suit*13+rankIndex. Each hand is 7 cards (2 hole + 5 board). tiebreak is "
                "the canonical five-rank list (0=two..12=ace), descending significance, "
                "right-padded with 0. score is (category << 20) | packed tie-break."
            ),
            "category_names": CATS,
            "vectors": vectors,
            "comparisons": comparisons,
        },
        indent=2,
    ) + "\n"


def render_noir(vectors: list[dict[str, Any]], comparisons: list[dict[str, Any]]) -> str:
    out = [
        "// Golden hand-ranking vectors (Issue #989).",
        "//",
        "// GENERATED by scripts/generate_hand_ranking_vectors.py; do not edit by hand.",
        "// Regenerate with: python3 scripts/generate_hand_ranking_vectors.py --update",
        "// The same vectors live in fixtures/hand-ranking/v1/vectors.json and are",
        "// consumed by the Rust and TypeScript test suites. CI fails when this file",
        "// or the JSON vectors are stale.",
        "",
        "use crate::cards;",
        "",
        "#[test]",
        "fn test_hand_ranking_vectors_categories_and_scores() {",
    ]
    for v in vectors:
        hand = ", ".join(str(x) for x in v["hand"])
        out.append(f"    // {v['id']}: {v['note']}")
        out.append(f"    assert(cards::evaluate_hand_rank([{hand}]) == {v['score']});")
        out.append(f"    assert((cards::evaluate_hand_rank([{hand}]) >> 20) == {v['category']});")
    out += ["}", "", "#[test]", "fn test_hand_ranking_vector_comparisons() {"]
    by = {v["id"]: v for v in vectors}
    for c in comparisons:
        a, b = by[c["a"]], by[c["b"]]
        ah = ", ".join(str(x) for x in a["hand"])
        bh = ", ".join(str(x) for x in b["hand"])
        op = ">" if c["ordering"] > 0 else ("<" if c["ordering"] < 0 else "==")
        expr = (
            f"cards::evaluate_hand_rank([{ah}]) {op} "
            f"cards::evaluate_hand_rank([{bh}])"
        )
        single = f"    assert({expr});"
        if len(single) <= 100:
            out.append(f"    // {c['id']}\n{single}")
        else:
            lhs, rhs = expr.split(f" {op} ", 1)
            out.append(
                f"    // {c['id']}\n"
                f"    assert(\n"
                f"        {lhs}\n"
                f"            {op} {rhs},\n"
                f"    );"
            )
    out.append("}")
    return "\n".join(out) + "\n"


def all_five_card_scores() -> list[int]:
    """Every distinct achievable 5-card score under the canonical encoding (7,462)."""
    scores: set[int] = set()
    for combo in itertools.combinations(range(52), 5):
        _, _, score = eval5(list(combo))
        scores.add(score)
    ordered = sorted(scores)
    if len(ordered) != 7462:
        raise SystemExit(f"expected 7462 distinct 5-card hand scores, got {len(ordered)}")
    return ordered


def render_rank_table() -> str:
    ordered = all_five_card_scores()
    padded = ordered + [0] * (RANK_TABLE_LEAVES - len(ordered))
    lines = [
        "// Merkle-committed rank lookup table (Issue #222, extended for Issue #989).",
        "//",
        "// GENERATED by scripts/generate_hand_ranking_vectors.py; do not edit by hand.",
        "// Regenerate with: python3 scripts/generate_hand_ranking_vectors.py --update",
        "//",
        "// Replaces the inline C(7,5) hand evaluator inside the showdown circuit with a",
        "// table lookup: a hand's rank score is verified to be a member of a Merkle tree",
        "// whose root is committed as a public input, and the verified score is used for",
        "// winner/tie selection.",
        "//",
        "// The table contains every distinct 5-card hand score the reference evaluator",
        "// (`cards::evaluate_hand_rank`) can produce, including full kicker tie-breakers",
        "// for one pair, two pair, three of a kind and four of a kind:",
        "//",
        "//   7,462 distinct achievable scores, stored in an 8,192-leaf tree (depth 13),",
        "//   padded with zeros (no achievable score is zero, so padding cannot collide).",
        "//",
        "// ===== Soundness note =====",
        "// An inclusion proof here shows that `score` is a *valid* hand rank (a member",
        "// of the committed table). It does not, on its own, bind `score` to a particular",
        "// set of hole/board cards; binding the score to the player's actual cards is the",
        "// circuit's responsibility (see showdown_valid). The table and its root are",
        "// deterministic and can be reproduced by any prover.",
        "",
        "use crate::merkle;",
        "",
        f"pub global RANK_TABLE_LEAVES: u32 = {RANK_TABLE_LEAVES};",
        f"pub global RANK_TABLE_DEPTH: u32 = {RANK_TABLE_DEPTH};",
        "",
        "// Sorted list of the 7,462 distinct achievable 5-card scores, padded to an",
        "// 8,192-leaf tree with zeros. Generated offline from the reference evaluator.",
        f"pub global RANK_TABLE: [u32; {RANK_TABLE_LEAVES}] = [",
    ]
    # Emit entries packed to nargo fmt's 100-column limit.
    table_lines: list[str] = []
    cur = ""
    for v in padded:
        piece = f"{v}, "
        if cur and len("    " + (cur + piece).rstrip()) > 100:
            table_lines.append("    " + cur.rstrip())
            cur = piece
        else:
            cur += piece
    if cur:
        table_lines.append("    " + cur.rstrip())
    lines += table_lines
    lines += [
        "];",
        "",
        "// Root of the committed rank table (deterministic; derived from RANK_TABLE).",
        "pub fn rank_table_root() -> Field {",
        f"    merkle::compute_merkle_root_generic::<{RANK_TABLE_LEAVES}, {RANK_TABLE_DEPTH}>(constrain_fields(RANK_TABLE))",
        "}",
        "",
        "// Interpret the constant u32 table as Fields for Merkle hashing.",
        f"fn constrain_fields(table: [u32; {RANK_TABLE_LEAVES}]) -> [Field; {RANK_TABLE_LEAVES}] {{",
        f"    let mut out: [Field; {RANK_TABLE_LEAVES}] = [0; {RANK_TABLE_LEAVES}];",
        f"    for i in 0..{RANK_TABLE_LEAVES} {{",
        "        out[i] = table[i] as Field;",
        "    }",
        "    out",
        "}",
        "",
        "// Verify that `score` is an honestly-placed member of the committed rank table.",
        "// `index` locates the leaf within the 8,192-leaf tree and `path` supplies the",
        "// sibling hashes. On success the circuit may trust `score` for comparison.",
        f"pub fn verify_rank_in_table(score: u32, index: u32, path: [Field; {RANK_TABLE_DEPTH}], root: Field) {{",
        "    // The index must address the populated (non-padding) part of the table:",
        "    // 7,462 real entries followed by zero padding.",
        "    assert(index <= 7461, \"rank index beyond table\");",
        "    assert(score != 0, \"rank score cannot be zero\");",
        f"    merkle::verify_merkle_proof_generic::<{RANK_TABLE_DEPTH}>(score as Field, index, path, root);",
        "}",
        "",
        "// Return the table index at which a given score is stored (linear scan of the",
        "// constant table), or 0 if unknown.",
        "pub fn rank_index_of(score: u32) -> u32 {",
        "    let mut idx: u32 = 0;",
        "    for i in 0..7462 {",
        "        if RANK_TABLE[i] == score {",
        "            idx = i;",
        "        }",
        "    }",
        "    idx",
        "}",
        "",
        "#[test]",
        "fn test_rank_table_root_deterministic() {",
        "    let r1 = rank_table_root();",
        "    let r2 = rank_table_root();",
        "    assert(r1 == r2, \"rank root must be deterministic\");",
        "}",
        "",
        "#[test]",
        "fn test_rank_table_matches_legacy_evaluator() {",
        "    // Regression guard (Issue #222/#989): the committed lookup must contain",
        "    // the score the inline evaluator produces for representative hands.",
        "    let root = rank_table_root();",
        "    let hands: [[u32; 7]; 4] = [",
        "        [51, 50, 49, 48, 47, 0, 1],",
        "        [12, 25, 38, 0, 13, 26, 39],",
        "        [0, 13, 26, 1, 14, 27, 5],",
        "        [13, 3, 31, 47, 23, 1, 38],",
        "    ];",
        "    for h in 0..4 {",
        "        let score = crate::cards::evaluate_hand_rank(hands[h]);",
        "        let idx = rank_index_of(score);",
        "        assert(RANK_TABLE[idx] == score, \"legacy score must be in the table\");",
        "        let path =",
        f"            merkle::compute_merkle_proof_generic::<{RANK_TABLE_LEAVES}, {RANK_TABLE_DEPTH}>(constrain_fields(RANK_TABLE), idx);",
        "        verify_rank_in_table(score, idx, path, root);",
        "    }",
        "}",
        "",
        "#[test]",
        "fn test_rank_table_membership_accepts_real_ranking() {",
        "    // 5 cards: royal flush in spades -> the maximum achievable score.",
        "    let score: u32 = 10271384;",
        "    let idx = rank_index_of(score);",
        "    assert(RANK_TABLE[idx] == score);",
        "    let root = rank_table_root();",
        f"    let path = merkle::compute_merkle_proof_generic::<{RANK_TABLE_LEAVES}, {RANK_TABLE_DEPTH}>(constrain_fields(RANK_TABLE), idx);",
        "    verify_rank_in_table(score, idx, path, root);",
        "}",
        "",
        "#[test]",
        "fn test_rank_table_rejects_unknown_score() {",
        "    let bogus: u32 = 1234567;",
        "    let idx = rank_index_of(bogus);",
        "    assert(RANK_TABLE[idx] != bogus, \"bogus score must not be located\");",
        "}",
        "",
        "#[test]",
        "fn test_rank_table_padding_is_zero() {",
        "    for i in 7462..8192 {",
        "        assert(RANK_TABLE[i] == 0, \"padding must be zero\");",
        "    }",
        "}",
        "",
        "#[test]",
        "fn test_rank_table_fully_populated_prefix() {",
        "    for i in 1..7462 {",
        "        assert(RANK_TABLE[i - 1] < RANK_TABLE[i], \"table must be strictly increasing\");",
        "        assert(RANK_TABLE[i] != 0, \"populated entries must be non-zero\");",
        "    }",
        "    assert(RANK_TABLE[0] != 0, \"first populated entry must be non-zero\");",
        "}",
        "",
    ]
    return "\n".join(lines)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    g = ap.add_mutually_exclusive_group()
    g.add_argument("--check", action="store_true", help="verify generated files are current (default)")
    g.add_argument("--update", action="store_true", help="regenerate vectors, Noir test module and rank table")
    g.add_argument("--validate", type=Path, metavar="PATH", help="validate a vector JSON file against the reference evaluator")
    args = ap.parse_args()

    if args.validate:
        try:
            data = json.loads(args.validate.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            print(f"ERROR: cannot read {args.validate}: {exc}", file=sys.stderr)
            return 1
        errors = validate(data)
        if errors:
            for e in errors:
                print(f"INVALID: {e}", file=sys.stderr)
            return 1
        print(f"{args.validate}: valid ({len(data['vectors'])} vectors, {len(data['comparisons'])} comparisons)")
        return 0

    vectors, comparisons = build()
    data = json.loads(render_json(vectors, comparisons))
    errors = validate(data)
    if errors:
        for e in errors:
            print(f"INVALID: {e}", file=sys.stderr)
        return 1

    wants = {
        VECTORS: render_json(vectors, comparisons),
        NOIR: render_noir(vectors, comparisons),
        RANK_TABLE: render_rank_table(),
    }
    if args.update:
        for path, content in wants.items():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")
            print(f"wrote {path.relative_to(ROOT)}")
        return 0

    bad = [str(p.relative_to(ROOT)) for p, content in wants.items()
           if not p.exists() or p.read_text(encoding="utf-8") != content]
    if bad:
        print("stale hand-ranking artifacts:")
        for b in bad:
            print(" -", b)
        print("run: python3 scripts/generate_hand_ranking_vectors.py --update")
        return 1
    print("hand-ranking vectors, Noir tests and rank table are current")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
