/**
 * Standard 5-card poker hand ranking, evaluated over the best 5-card
 * combination out of up to 7 cards (2 hole + 5 board). Card values follow
 * the same encoding as `cards.ts`: value = suit * 13 + rankIndex.
 */

export interface HandRank {
  category: number; // 0 (High Card) .. 8 (Straight Flush), 9 (Royal Flush) - aligned to shared vectors
  name: string;
  tiebreak: number[];
}

const CATEGORY_NAMES = [
  "High Card",
  "One Pair",
  "Two Pair",
  "Three of a Kind",
  "Straight",
  "Flush",
  "Full House",
  "Four of a Kind",
  "Straight Flush",
  "Royal Flush",
];

function rankIndex(cardValue: number): number {
  return (cardValue % 13); // 0..12
}

function suitOf(cardValue: number): number {
  return Math.floor(cardValue / 13);
}

function combinations5(cards: number[]): number[][] {
  const result: number[][] = [];
  const n = cards.length;
  for (let a = 0; a < n - 4; a++)
    for (let b = a + 1; b < n - 3; b++)
      for (let c = b + 1; c < n - 2; c++)
        for (let d = c + 1; d < n - 1; d++)
          for (let e = d + 1; e < n; e++)
            result.push([cards[a], cards[b], cards[c], cards[d], cards[e]]);
  return result;
}

function evaluate5(cards: number[]): HandRank {
  const ranks = cards.map(rankIndex).sort((a, b) => b - a);
  const suits = cards.map(suitOf);
  const isFlush = suits.every((s) => s === suits[0]);

  const counts = new Map<number, number>();
  for (const r of ranks) counts.set(r, (counts.get(r) ?? 0) + 1);
  const grouped = [...counts.entries()].sort((a, b) => b[1] - a[1] || b[0] - a[0]);

  const uniqueRanksDesc = [...new Set(ranks)].sort((a, b) => b - a);
  let straightHigh = -1;
  if (uniqueRanksDesc.length === 5) {
    if (uniqueRanksDesc[0] - uniqueRanksDesc[4] === 4) {
      straightHigh = uniqueRanksDesc[0];
    } else if (
      uniqueRanksDesc[0] === 12 &&
      uniqueRanksDesc[1] === 3 &&
      uniqueRanksDesc[2] === 2 &&
      uniqueRanksDesc[3] === 1 &&
      uniqueRanksDesc[4] === 0
    ) {
      straightHigh = 3; // wheel
    }
  }

  if (isFlush && straightHigh === 12) return { category: 9, name: CATEGORY_NAMES[9], tiebreak: ranks };
  if (isFlush && straightHigh >= 0) return { category: 8, name: CATEGORY_NAMES[8], tiebreak: [straightHigh, 0, 0, 0, 0] };
  if (grouped[0][1] === 4) return { category: 7, name: CATEGORY_NAMES[7], tiebreak: [grouped[0][0], grouped[1][0], 0, 0, 0] };
  if (grouped[0][1] === 3 && grouped[1] && grouped[1][1] === 2) return { category: 6, name: CATEGORY_NAMES[6], tiebreak: [grouped[0][0], grouped[1][0], 0, 0, 0] };
  if (isFlush) return { category: 5, name: CATEGORY_NAMES[5], tiebreak: ranks };
  if (straightHigh >= 0) return { category: 4, name: CATEGORY_NAMES[4], tiebreak: [straightHigh, 0, 0, 0, 0] };
  if (grouped[0][1] === 3) {
    const kickers = grouped.filter((g) => g[1] === 1).map((g) => g[0]);
    return { category: 3, name: CATEGORY_NAMES[3], tiebreak: [grouped[0][0], kickers[0], kickers[1], 0, 0] };
  }
  if (grouped[0][1] === 2 && grouped[1] && grouped[1][1] === 2) {
    const pairHigh = Math.max(grouped[0][0], grouped[1][0]);
    const pairLow = Math.min(grouped[0][0], grouped[1][0]);
    const kicker = grouped.find((g) => g[1] === 1)![0];
    return { category: 2, name: CATEGORY_NAMES[2], tiebreak: [pairHigh, pairLow, kicker, 0, 0] };
  }
  if (grouped[0][1] === 2) {
    const kickers = grouped.filter((g) => g[1] === 1).map((g) => g[0]);
    return { category: 1, name: CATEGORY_NAMES[1], tiebreak: [grouped[0][0], kickers[0], kickers[1], kickers[2], 0] };
  }
  return { category: 0, name: CATEGORY_NAMES[0], tiebreak: ranks };
}

export function bestHandRank(cards: number[]): HandRank | null {
  if (cards.length < 5) return null;
  let best: HandRank | null = null;
  for (const combo of combinations5(cards)) {
    const rank = evaluate5(combo);
    if (!best || compareHandRank(rank, best) > 0) best = rank;
  }
  return best;
}

export function compareHandRank(a: HandRank, b: HandRank): number {
  if (a.category !== b.category) return a.category - b.category;
  const len = Math.max(a.tiebreak.length, b.tiebreak.length);
  for (let i = 0; i < len; i++) {
    const diff = (a.tiebreak[i] ?? 0) - (b.tiebreak[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}
