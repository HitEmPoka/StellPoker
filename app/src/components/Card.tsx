"use client";

import type { CSSProperties } from "react";
import { isReducedDataMode } from "@/lib/reduced-data-mode";
import { useReducedMotion } from "@/lib/reduced-motion";
import { cardLabel, decodeCard } from "@/lib/cards";
import type { HandStrength } from "@/lib/hand-strength";
import { getHandStrengthColor, getHandStrengthLabel } from "@/lib/hand-strength";

interface CardProps {
  value?: number;
  faceDown?: boolean;
  size?: "sm" | "md" | "lg";
  /**
   * Play a 3D back-to-front flip when the (face-up) card mounts — used for
   * dealing hole cards and revealing community cards. Ignored for face-down
   * cards. Respects `prefers-reduced-motion` and the in-app override.
   */
  flip?: boolean;
  /** Stagger delay in seconds applied to the flip animation. */
  flipDelay?: number;
  /**
   * Offset (in px, relative to this card's own resting position) the card
   * slides in from before landing and flipping — simulates dealing from a
   * deck at the table's center. Only applies when `flip` is set. Defaults
   * to straight down from directly above (`{ x: 0, y: -60 }`).
   */
  dealFrom?: { x: number; y: number };
  /** 1-based dealing order shown as a static cue when reduced motion is active. */
  dealOrder?: number;
  /** Marks a newly revealed card with a static highlight when reduced motion is active. */
  newlyDealt?: boolean;
  /** Hand strength indicator color ring (shown for own hole cards after flop). */
  strength?: HandStrength | null;
  /** Enable WCAG-AA 4-color + pattern-fill palette for colorblind accessibility. */
  colorblindSafe?: boolean;
}

type CardDims = {
  w: number;
  h: number;
  suitSize: string;
  rankSize: string;
};

const DIMS: Record<NonNullable<CardProps["size"]>, CardDims> = {
  sm: { w: 44, h: 62, suitSize: "16px", rankSize: "7px" },
  md: { w: 56, h: 80, suitSize: "22px", rankSize: "9px" },
  lg: { w: 72, h: 100, suitSize: "28px", rankSize: "11px" },
};

const SUIT_SYMBOLS: Record<string, string> = {
  hearts: '♥',
  diamonds: '♦',
  clubs: '♣',
  spades: '♠',
};

const COLORBLIND_SUIT_COLORS: Record<string, string> = {
  hearts: '#b91c1c',
  diamonds: '#1d4ed8',
  clubs: '#15803d',
  spades: '#111827',
};

const COLORBLIND_SUIT_PATTERNS: Record<string, string> = {
  hearts: 'repeating-linear-gradient(45deg, transparent, transparent 4px, rgba(185,28,28,0.08) 4px, rgba(185,28,28,0.08) 8px)',
  diamonds: 'radial-gradient(rgba(29,78,216,0.12) 1.5px, transparent 1.5px)',
  clubs: 'repeating-linear-gradient(0deg, transparent, transparent 5px, rgba(21,128,61,0.08) 5px, rgba(21,128,61,0.08) 6px)',
  spades: 'none',
};

function isColorblindPaletteEnabled(explicit?: boolean): boolean {
  if (explicit !== undefined) return explicit;
  if (typeof window === 'undefined') return false;
  try {
    return window.localStorage.getItem('stellpoker.colorblindPalette') === 'true';
  } catch {
    return false;
  }
}

/* Pixel card back: dark blue with a small star/S pattern */
function CardBack({ w, h }: { w: number; h: number }) {
  return (
    <div
      className="pixel-border-thin flex items-center justify-center"
      style={{
        width: `${w}px`,
        height: `${h}px`,
        background:
          'linear-gradient(180deg, var(--card-back-start, #1a3a5c) 0%, var(--card-back-end, #0d2137) 100%)',
        position: 'relative',
        overflow: 'hidden',
      }}
    >
      {/* Crosshatch pixel pattern */}
      <div style={{
        position: 'absolute',
        inset: '6px',
        border: '2px solid var(--card-back-border, #2a5a8c)',
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
      }}>
        <div style={{
          color: 'var(--card-back-symbol, #3498db)',
          fontSize: '10px',
          textShadow: '1px 1px 0 var(--card-back-end, #0d2137)',
        }}>
          S
        </div>
      </div>
    </div>
  );
}

/* The face (rank + suit) of a revealed card. */
function CardFace({
  value,
  d,
  className,
  strength,
  colorblindSafe,
  dealOrder,
  newlyDealt,
}: {
  value: number;
  d: CardDims;
  className?: string;
  strength?: HandStrength | null;
  colorblindSafe?: boolean;
  dealOrder?: number;
  newlyDealt?: boolean;
}) {
  const card = decodeCard(value);
  const useColorblind = isColorblindPaletteEnabled(colorblindSafe);
  const color = useColorblind
    ? (COLORBLIND_SUIT_COLORS[card.suit] ?? '#111827')
    : (card.color === 'red' ? '#e74c3c' : '#2c3e50');
  const patternBg = useColorblind ? COLORBLIND_SUIT_PATTERNS[card.suit] : undefined;
  const suitSymbol = SUIT_SYMBOLS[card.suit] || '♠';
  const strengthColor = strength ? getHandStrengthColor(strength) : null;
  const strengthLabel = strength ? getHandStrengthLabel(strength) : null;

  return (
    <div
      data-suit-pattern={useColorblind ? card.suit : undefined}
      className={`pixel-border-white flex flex-col items-center justify-between${className ? ` ${className}` : ''}`}
      style={{
        width: `${d.w}px`,
        height: `${d.h}px`,
        background: '#fefefe',
        ...(patternBg && patternBg !== 'none' ? { backgroundImage: patternBg, backgroundSize: card.suit === 'diamonds' ? '8px 8px' : undefined } : {}),
        padding: '4px',
        imageRendering: 'auto',
        position: 'relative',
        ...(strengthColor ? {
          boxShadow: `inset 0 0 0 3px ${strengthColor}, 0 0 8px ${strengthColor}40`,
        } : newlyDealt ? {
          boxShadow: 'inset 0 0 0 2px #f1c40f',
        } : {}),
      }}
    >
      {dealOrder !== undefined && (
        <span
          className="card-deal-order"
          data-testid="card-deal-order"
          aria-hidden="true"
        >
          #{dealOrder}
        </span>
      )}
      {strengthLabel && (
        <div
          className="absolute -top-2.5 left-1/2 -translate-x-1/2 px-1.5 py-0.5"
          style={{
            background: strengthColor ?? '#27ae60',
            color: '#fff',
            fontSize: '6px',
            lineHeight: 1,
            whiteSpace: 'nowrap',
            zIndex: 10,
            border: '1px solid rgba(255,255,255,0.3)',
          }}
        >
          {strengthLabel}
        </div>
      )}
      {/* Top-left rank + suit */}
      <div className="w-full flex flex-col items-start" style={{
        color,
        lineHeight: 1,
        paddingLeft: '2px',
      }}>
        <span style={{ fontSize: d.rankSize }}>{card.rank}</span>
        <span style={{ fontSize: d.rankSize, fontFamily: 'serif' }}>{suitSymbol}</span>
      </div>

      {/* Center suit */}
      <div className="flex items-center justify-center flex-1" style={{
        color,
        fontSize: d.suitSize,
        fontFamily: 'serif',
        lineHeight: 1,
      }}>
        {suitSymbol}
      </div>

      {/* Bottom-right rank + suit (inverted) */}
      <div className="w-full flex flex-col items-end" style={{
        color,
        lineHeight: 1,
        paddingRight: '2px',
        transform: 'rotate(180deg)',
      }}>
        <span style={{ fontSize: d.rankSize }}>{card.rank}</span>
        <span style={{ fontSize: d.rankSize, fontFamily: 'serif' }}>{suitSymbol}</span>
      </div>
    </div>
  );
}

/** Renders Card.
 * @param props(object) - props(object).
 */
export function Card({
  value,
  faceDown = false,
  size = "md",
  flip = false,
  flipDelay = 0,
  dealFrom,
  dealOrder,
  newlyDealt = false,
  strength = null,
  colorblindSafe,
}: CardProps) {
  const d = DIMS[size];
  const reducedData = isReducedDataMode();
  const { reduced: reducedMotion } = useReducedMotion();
  const skipMotion = reducedData || reducedMotion;

  if (faceDown || value === undefined) {
    return (
      <div className="card-responsive inline-block" role="img" aria-label="Face down card">
        <CardBack w={d.w} h={d.h} />
      </div>
    );
  }

  // 3D flip: render both faces and rotate from back (180deg) to front (0deg).
  if (flip && !skipMotion) {
    return (
      <div className="card-responsive inline-block" role="img" aria-label={cardLabel(value)}>
        <div
          className="card-flip"
          style={{
            width: `${d.w}px`,
            height: `${d.h}px`,
            "--flip-delay": `${flipDelay}s`,
            "--deal-x": `${dealFrom?.x ?? 0}px`,
            "--deal-y": `${dealFrom?.y ?? -60}px`,
          } as CSSProperties}
        >
          <div className="card-flip-inner">
            <div className="card-flip-face card-flip-back">
              <CardBack w={d.w} h={d.h} />
            </div>
            <div className="card-flip-face card-flip-front">
              <CardFace value={value} d={d} strength={strength} colorblindSafe={colorblindSafe} />
            </div>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="card-responsive inline-block" role="img" aria-label={cardLabel(value)}>
      <CardFace
        value={value}
        d={d}
        className={skipMotion ? undefined : "animate-card-deal"}
        strength={strength}
        colorblindSafe={colorblindSafe}
        dealOrder={reducedMotion ? dealOrder : undefined}
        newlyDealt={reducedMotion && newlyDealt}
      />
    </div>
  );
}
