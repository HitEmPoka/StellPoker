"use client";

import { useEffect, useRef, useState } from "react";
import { useI18n } from "@/lib/i18n/context";
import { formatChips } from "@/lib/i18n/format";

interface TableLiveAnnouncerProps {
  /** Seat/player label whose turn it currently is, or null when no turn is active. */
  activeTurnSeat: string | null;
  /** Whether it is the local player's turn. */
  isYourTurn: boolean;
  /** Last action performed (e.g. "bet", "call", "fold", "check", "raise"). */
  lastAction?: string | null;
  /** Amount associated with the last action, if any. */
  lastActionAmount?: number | null;
  /** Current pot size in chips. */
  pot: number;
  /** Debounce delay (ms) for pot updates to prevent announcement floods. */
  potDebounceMs?: number;
}

/**
 * Announces turn changes and debounced pot updates to screen readers (#932).
 */
export function TableLiveAnnouncer({
  activeTurnSeat,
  isYourTurn,
  lastAction,
  lastActionAmount,
  pot,
  potDebounceMs = 300,
}: TableLiveAnnouncerProps) {
  const { locale, t } = useI18n();
  const [turnAnnouncement, setTurnAnnouncement] = useState("");
  const [potAnnouncement, setPotAnnouncement] = useState("");

  const prevTurnKeyRef = useRef<string | null>(null);
  const prevPotRef = useRef<number>(pot);

  useEffect(() => {
    const turnKey = `${activeTurnSeat ?? ""}|${isYourTurn}|${lastAction ?? ""}|${lastActionAmount ?? ""}`;
    if (prevTurnKeyRef.current === turnKey) return;
    prevTurnKeyRef.current = turnKey;

    if (!activeTurnSeat && !lastAction) {
      setTurnAnnouncement("");
      return;
    }

    const parts: string[] = [];
    if (lastAction && activeTurnSeat) {
      if (lastActionAmount && lastActionAmount > 0) {
        parts.push(
          t("a11y.actionWithAmount", {
            seat: activeTurnSeat,
            action: lastAction,
            amount: formatChips(lastActionAmount, locale),
          })
        );
      } else {
        parts.push(
          t("a11y.actionWithoutAmount", {
            seat: activeTurnSeat,
            action: lastAction,
          })
        );
      }
    }

    if (activeTurnSeat) {
      parts.push(
        isYourTurn
          ? t("a11y.yourTurn")
          : t("a11y.seatTurn", { seat: activeTurnSeat })
      );
    }

    setTurnAnnouncement(parts.join(". "));
  }, [activeTurnSeat, isYourTurn, lastAction, lastActionAmount, locale, t]);

  useEffect(() => {
    if (pot === prevPotRef.current) return;
    const timer = window.setTimeout(() => {
      prevPotRef.current = pot;
      setPotAnnouncement(
        t("a11y.potUpdated", { amount: formatChips(pot, locale) })
      );
    }, potDebounceMs);

    return () => window.clearTimeout(timer);
  }, [pot, potDebounceMs, locale, t]);

  return (
    <>
      <div
        role="status"
        aria-live="polite"
        aria-atomic="true"
        className="sr-only"
        data-testid="turn-live-region"
      >
        {turnAnnouncement}
      </div>
      <div
        role="status"
        aria-live="polite"
        aria-atomic="true"
        className="sr-only"
        data-testid="pot-live-region"
      >
        {potAnnouncement}
      </div>
    </>
  );
}
