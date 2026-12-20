"use client";

import { formatChips } from "@/lib/i18n/format";

import { useEffect, useRef } from "react";
import { Card } from "./Card";
import { PotChipPile } from "./PixelChip";
import { useReducedMotion } from "@/lib/reduced-motion";

interface BoardProps {
  cards: number[];
  pot: number;
}

/** Stagger between consecutive cards flipping in, in seconds. */
const FLIP_STAGGER = 0.1;

function boardStreetLabel(count: number): string | null {
  if (count >= 5) return "RIVER (#5)";
  if (count === 4) return "TURN (#4)";
  if (count === 3) return "FLOP (#1-#3)";
  return null;
}

/** Renders Board.
 * @param props(object) - props(object).
 */
export function Board({ cards, pot }: BoardProps) {
  const { reduced: reducedMotion } = useReducedMotion();
  // Track how many cards were already on the board so that only the
  // newly-revealed cards (flop, then turn, then river) animate, and they
  // stagger starting from zero rather than from their absolute index.
  const revealedCountRef = useRef(0);
  const firstNewIndex = revealedCountRef.current;
  useEffect(() => {
    revealedCountRef.current = cards.length;
  }, [cards.length]);

  const streetCue = reducedMotion ? boardStreetLabel(cards.length) : null;

  return (
    <div className="flex flex-col items-center gap-3">
      {/* Pot display */}
      <div className="flex items-center gap-2">
        <PotChipPile amount={pot} size={2} />
        <span className="text-[12px]" style={{
          color: '#f1c40f',
          textShadow: '1px 1px 0 rgba(0,0,0,0.6)',
          marginLeft: '4px',
        }}>
          POT: {formatChips(pot)} CHIPS
        </span>
      </div>

      {/* Community cards */}
      <div className="flex gap-2 items-center">
        {cards.map((card, i) => (
          <Card
            key={i}
            value={card}
            size="md"
            flip={!reducedMotion}
            flipDelay={Math.max(0, i - firstNewIndex) * FLIP_STAGGER}
            dealOrder={i + 1}
            newlyDealt={i >= firstNewIndex}
          />
        ))}
        {/* Empty slots */}
        {Array.from({ length: 5 - cards.length }).map((_, i) => (
          <div
            key={`empty-${i}`}
            style={{
              width: '56px',
              height: '80px',
              border: '3px dashed rgba(139, 105, 20, 0.3)',
              background: 'rgba(0, 0, 0, 0.15)',
            }}
          />
        ))}
      </div>

      {streetCue && (
        <div
          className="text-[8px] px-2 py-0.5"
          data-testid="board-deal-order-cue"
          style={{
            color: '#f1c40f',
            background: 'rgba(12, 10, 24, 0.8)',
            border: '1px solid #8b6914',
          }}
        >
          DEAL ORDER: {streetCue}
        </div>
      )}
    </div>
  );
}
