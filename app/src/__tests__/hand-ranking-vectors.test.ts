import { describe, it, expect } from "vitest";
import fs from "fs";
import path from "path";
import { bestHandRank, compareHandRank } from "@/lib/hand-rank";

interface Vector { id: string; hand: number[]; category: number; category_name: string; tiebreak: number[]; }
interface Comparison { id: string; a: string; b: string; ordering: number; }
interface File { schema: string; version: number; vectors: Vector[]; comparisons: Comparison[]; }

const file = JSON.parse(fs.readFileSync(path.resolve(__dirname, "../../../fixtures/hand-ranking/v1/vectors.json"), "utf-8")) as File;
const CATEGORY_NAMES = ["HighCard","OnePair","TwoPair","ThreeOfAKind","Straight","Flush","FullHouse","FourOfAKind","StraightFlush","RoyalFlush"];

describe("golden hand-ranking vectors (Issue #989)", () => {
  it("has expected schema", () => {
    expect(file.schema).toBe("stellpoker.hand-ranking-vectors/v1");
    expect(file.version).toBe(1);
  });

  it("matches every shared vector", () => {
    for (const v of file.vectors) {
      const r = bestHandRank(v.hand);
      expect(r, v.id).not.toBeNull();
      expect(r!.category, `${v.id} category`).toBe(v.category);
      expect(CATEGORY_NAMES[r!.category], `${v.id} name`).toBe(v.category_name);
      expect(r!.tiebreak, `${v.id} tiebreak`).toEqual(v.tiebreak);
    }
  });

  it("matches comparison ordering and covers wheels/ties", () => {
    const by = new Map(file.vectors.map(v => [v.id, v]));
    let sawWheel = false;
    let sawTie = false;
    for (const c of file.comparisons) {
      const a = bestHandRank(by.get(c.a)!.hand)!;
      const b = bestHandRank(by.get(c.b)!.hand)!;
      expect(Math.sign(compareHandRank(a,b)), c.id).toBe(c.ordering);
      if (c.id.includes("wheel")) sawWheel = true;
      if (c.ordering === 0) sawTie = true;
    }
    expect(sawWheel).toBe(true);
    expect(sawTie).toBe(true);
  });
});
