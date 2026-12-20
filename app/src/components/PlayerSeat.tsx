"use client";

import { useEffect, useState } from "react";
import { Card } from "./Card";
import { PixelCat, opponentSprite } from "./PixelCat";
import { PixelChip, AnimatedChipCounter } from "./PixelChip";
import { Identicon } from "./Identicon";
import { Avatar } from "./Avatar";
import dynamic from "next/dynamic";
import { PanelSkeleton } from "./table-lazy-panels";

// The avatar picker submits on-chain transactions (Stellar SDK); it only
// mounts when a player opens it, so keep it out of the seat's chunk (Issue #937).
const AvatarSelector = dynamic(
  () => import("./AvatarSelector").then((m) => m.AvatarSelector),
  { loading: () => <PanelSkeleton label="avatar picker" /> }
);
import { StackSparkline } from "./StackSparkline";
import { PixelCountdownRing } from "./PixelCountdownRing";
import type { Player } from "@/lib/game-state";
import { classifyHandStrength } from "@/lib/hand-strength";
import type { HandStrength } from "@/lib/hand-strength";
import { getPlayerHudStats, type PlayerHudStats } from "@/lib/api";
import { useT } from "@/lib/i18n/context";
import type { SeatPrivacyMode } from "@/lib/seat-privacy";
import { displaySeatName } from "@/lib/seat-privacy";
import { useReducedMotion } from "@/lib/reduced-motion";

interface PlayerSeatProps {
  player: Player;
  isCurrentTurn: boolean;
  isDealer: boolean;
  isUser: boolean;
  isWinner?: boolean;
  isBot?: boolean;
  labelOverride?: string;
  /** Client-side display alias for this seat's address, if one has been set. */
  alias?: string;
  privacyMode?: SeatPrivacyMode;
  /** Renders a small edit affordance next to the label (own seat only). */
  onEditAlias?: () => void;
  /** Fired when the user clicks their own avatar to open the customizer (Issue #153). */
  onEditAvatar?: () => void;
  hideChipStats?: boolean;
  activeEmote?: string | null;
  /** Board cards needed for hand strength evaluation. */
  boardCards?: number[];
  /** Current game phase to determine when to show hand strength. */
  gamePhase?: string;
  /** Disable HUD stats tooltip (e.g. storybook / bots). */
  showStatsTooltip?: boolean;
  /** Stack sizes over recent hands, oldest first, for the trend sparkline (#157). */
  stackTrend?: number[];
  /** Countdown seconds remaining (0 = hide timer visual). #154 */
  turnTimerSecondsLeft?: number;
  /** Total turn-timer duration in seconds. #154 */
  turnTimerDurationSeconds?: number;
  /** If true, pulse red near expiration. #154 */
  turnTimerUrgent?: boolean;
  /** Plays the arrival animation: this player has just taken the seat (#622). */
  justSeated?: boolean;
}

function formatPct(n: number): string {
  if (!Number.isFinite(n)) return "—";
  return `${Math.round(n * 10) / 10}%`;
}

function formatAf(n: number): string {
  if (!Number.isFinite(n)) return "—";
  return (Math.round(n * 100) / 100).toFixed(2);
}

/** Renders Player Seat */
export function PlayerSeat({
  player,
  isCurrentTurn,
  isDealer,
  isUser,
  isWinner = false,
  isBot = false,
  labelOverride,
  alias,
  privacyMode = "alias",
  onEditAlias,
  onEditAvatar,
  hideChipStats = false,
  activeEmote = null,
  boardCards = [],
  gamePhase = "",
  showStatsTooltip = true,
  stackTrend,
  turnTimerSecondsLeft,
  turnTimerDurationSeconds,
  turnTimerUrgent,
  justSeated = false,
}: PlayerSeatProps) {
  const [showAvatarPicker, setShowAvatarPicker] = useState(false);
  const t = useT();
  const { reduced: reducedMotion } = useReducedMotion();
  const [hud, setHud] = useState<PlayerHudStats | null>(null);
  const [hudLoaded, setHudLoaded] = useState(false);

  useEffect(() => {
    if (!showStatsTooltip || isBot || !player.address) return;
    let cancelled = false;
    getPlayerHudStats(player.address)
      .then((stats) => {
        if (!cancelled) {
          setHud(stats);
          setHudLoaded(true);
        }
      })
      .catch(() => {
        if (!cancelled) setHudLoaded(true);
      });
    return () => {
      cancelled = true;
    };
  }, [player.address, showStatsTooltip, isBot]);

  const sprite = isUser ? 18 : opponentSprite(player.seat);
  const cardSize = isUser ? "md" : "sm";
  const fallbackLabel = isBot ? t("seat.aiBot") : displaySeatName({
    address: player.address,
    alias,
    seat: player.seat,
    isUser,
    mode: privacyMode,
  });
  const displayLabel = labelOverride ?? fallbackLabel;

  const showStrength = isUser && player.cards && boardCards.length >= 3 && ["flop", "turn", "river"].includes(gamePhase);
  const handStrength: HandStrength | null = showStrength
    ? classifyHandStrength(player.cards!, boardCards)
    : null;

  return (
    <div
      className={`relative flex flex-col items-center gap-1${showStatsTooltip && !isBot ? " has-stats-tooltip" : ""}${justSeated && !reducedMotion ? " seat-arrive" : ""}`}
      style={{
        opacity: player.folded ? 0.5 : 1,
        // Pulse glow on user's own seat when it's their turn (#47).
        boxShadow:
          isCurrentTurn && isUser && !player.folded
            ? "0 0 0 3px #f1c40f, 0 0 18px 6px rgba(241,196,15,0.45)"
            : undefined,
        borderRadius: isCurrentTurn && isUser ? 6 : undefined,
        animation:
          isCurrentTurn && isUser && !player.folded && !reducedMotion
            ? "seatPulse 1.2s ease-in-out infinite"
            : undefined,
        transition: reducedMotion ? "none" : "box-shadow 0.3s",
      }}
    >
      {showStatsTooltip && !isBot && (
        <div className="stats-tooltip" role="tooltip">
          {!hudLoaded && (
            <div style={{ color: "#7f8c8d" }}>{t("stats.loadingStats")}</div>
          )}
          {hudLoaded && hud && (
            <>
              <div className="stats-tooltip-row">
                <span className="stats-tooltip-label">{t("stats.vpip")}</span>
                <span className="stats-tooltip-value">{formatPct(hud.vpip)}</span>
              </div>
              <div className="stats-tooltip-row">
                <span className="stats-tooltip-label">{t("stats.pfr")}</span>
                <span className="stats-tooltip-value">{formatPct(hud.pfr)}</span>
              </div>
              <div className="stats-tooltip-row">
                <span className="stats-tooltip-label">{t("stats.aggression")}</span>
                <span className="stats-tooltip-value">{formatAf(hud.aggression_factor)}</span>
              </div>
              <div className="stats-tooltip-row">
                <span className="stats-tooltip-label">{t("stats.hands")}</span>
                <span className="stats-tooltip-value">{hud.hands_played}</span>
              </div>
            </>
          )}
          {hudLoaded && !hud && (
            <div style={{ color: "#7f8c8d" }}>—</div>
          )}
        </div>
      )}
      {activeEmote && (
        <div
          className="absolute z-50 bg-[#1a120c] border-2 border-[#8b6914] px-2 py-1 text-[16px] animate-float-up pointer-events-none text-center"
          style={{
            top: "-30px",
            boxShadow: "0 4px 0 rgba(0,0,0,0.3)",
          }}
        >
          {activeEmote}
          {/* Small Speech Bubble Tail */}
          <div
            className="absolute left-1/2 bottom-[-6px] translate-x-[-50%] w-0 h-0 border-l-[6px] border-l-transparent border-r-[6px] border-r-transparent border-t-[6px] border-t-[#1a120c]"
          />
          <div
            className="absolute left-1/2 bottom-[-8px] translate-x-[-50%] w-0 h-0 border-l-[6px] border-l-transparent border-r-[6px] border-r-transparent border-t-[6px] border-t-[#8b6914] z-[-1]"
          />
        </div>
      )}
      {/* Turn indicator + countdown ring (Issue #154) */}
      {isCurrentTurn && !player.folded && (
        <div
          className="flex items-center gap-2"
          style={{
            marginBottom: '2px',
          }}
        >
          {typeof turnTimerSecondsLeft === "number" && turnTimerSecondsLeft > 0 &&
           typeof turnTimerDurationSeconds === "number" && turnTimerDurationSeconds > 0 && (
            <PixelCountdownRing
              size={22}
              durationSeconds={turnTimerDurationSeconds}
              timeLeftSeconds={turnTimerSecondsLeft}
              urgent={!!turnTimerUrgent}
              label=""
            />
          )}
          <div style={{
            animation: reducedMotion ? undefined : 'textPulse 1s ease-in-out infinite',
            fontSize: '9px',
            color: '#f1c40f',
            textShadow: '1px 1px 0 rgba(0,0,0,0.6)',
            whiteSpace: 'nowrap',
          }}>
            {isUser ? t("seat.yourTurn") : t("seat.theirTurn")}
          </div>
        </div>
      )}

      {/* Winner badge */}
      {isWinner && (
        <div style={{
          fontSize: "9px",
          color: "#f1c40f",
          textShadow: "1px 1px 0 rgba(0,0,0,0.6)",
          marginBottom: '2px',
        }}>
          {t("seat.winner")}
        </div>
      )}

      {/* Label */}
      <div className="text-[9px] mb-1 flex items-center gap-1" style={{
        color: isUser ? '#f1c40f' : '#95a5a6',
        textShadow: '1px 1px 0 rgba(0,0,0,0.5)',
      }}>
        <span>{displayLabel}</span>
        {!hideChipStats && stackTrend && <StackSparkline values={stackTrend} />}
        {isDealer && <span style={{ color: '#f1c40f' }}>{t("seat.dealer")}</span>}
        {onEditAlias && (
          <button
            onClick={onEditAlias}
            title={t("seat.editAlias")}
            style={{
              background: 'none',
              border: 'none',
              cursor: 'pointer',
              color: '#95a5a6',
              fontSize: '8px',
              padding: 0,
            }}
          >
            {t("seat.edit")}
          </button>
        )}
      </div>

      {/* Avatar — Issue #153: on-chain SVG / NFT profile pics with Identicon fallback */}
      <div style={{ marginBottom: '4px', position: 'relative' }}>
        {isBot ? (
          <img
            src="/cat_sprites/bot.png"
            alt="AI Bot"
            width={48}
            height={48}
            style={{ imageRendering: "pixelated" }}
          />
        ) : (
          <>
            <div
              onClick={
                isUser
                  ? () => {
                      if (onEditAvatar) {
                        onEditAvatar();
                      } else {
                        setShowAvatarPicker(true);
                      }
                    }
                  : undefined
              }
              title={isUser ? t("seat.editAvatar") ?? "Click to customize avatar" : undefined}
            >
              <Avatar
                address={player.address}
                size={isUser ? 56 : 40}
                pixelated={true}
                showIdenticonBadge={true}
              />
            </div>
            {/* Legacy PixelCat is shown behind the custom avatar for the
                seat-position visual marker — keeps the "your seat" glow and
                opponent sprite cycling intact. */}
            <div
              style={{
                position: 'absolute',
                inset: 0,
                zIndex: -1,
                opacity: isUser ? 0.15 : 0,
                pointerEvents: 'none',
              }}
              aria-hidden="true"
            >
              <PixelCat
                sprite={sprite}
                size={isUser ? 56 : 40}
                isUser={isUser}
              />
            </div>
          </>
        )}
      </div>
      {/* Inline avatar picker modal (local to this seat) */}
      {showAvatarPicker && (
        <AvatarSelector
          onClose={() => setShowAvatarPicker(false)}
          onUpdated={() => setShowAvatarPicker(false)}
        />
      )}

      {/* Cards */}
      <div className="flex gap-1">
        {player.cards ? (
          <>
            <Card value={player.cards[0]} size={cardSize} faceDown={!isUser} flip={isUser && !reducedMotion} dealFrom={{ x: -10, y: -60 }} dealOrder={1} strength={handStrength} />
            <Card value={player.cards[1]} size={cardSize} faceDown={!isUser} flip={isUser && !reducedMotion} flipDelay={0.08} dealFrom={{ x: 10, y: -60 }} dealOrder={2} strength={handStrength} />
          </>
        ) : (
          <>
            <Card faceDown size={cardSize} />
            <Card faceDown size={cardSize} />
          </>
        )}
      </div>

      {!hideChipStats && (
        <>
          {/* Stack */}
          <div className="flex items-center gap-1 mt-1">
            <PixelChip color={player.stack >= 5000 ? "gold" : player.stack >= 500 ? "blue" : "red"} size={isUser ? 2 : 1} />
            <span className="text-[10px]" style={{
              color: '#27ae60',
              textShadow: '1px 1px 0 rgba(0,0,0,0.4)',
            }}>
              <AnimatedChipCounter value={player.stack} suffix={` ${t("seat.chips")}`} />
            </span>
          </div>

          {/* Bet */}
          {player.betThisRound > 0 && (
            <div
              className="flex items-center gap-1"
              style={{
                animation: reducedMotion ? undefined : "chipBounce 0.4s ease-out",
              }}
            >
              <PixelChip color="gold" size={1} />
              <span className="text-[9px]" style={{ color: '#f1c40f' }}>
                {t("seat.bet")}: <AnimatedChipCounter value={player.betThisRound} />
              </span>
            </div>
          )}
        </>
      )}

      {/* Status tags */}
      {player.folded && (
        <div className="text-[9px]" style={{ color: '#e74c3c' }}>{t("seat.folded")}</div>
      )}
      {player.allIn && (
        <div className="text-[9px]" style={{
          color: '#e67e22',
          animation: reducedMotion ? undefined : 'textPulse 0.8s ease-in-out infinite',
        }}>
          {t("seat.allIn")}
        </div>
      )}
    </div>
  );
}
