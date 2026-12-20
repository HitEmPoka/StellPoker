"use client";

import { useState, useEffect, useCallback, useRef } from "react";
import Link from "next/link";
import { useRouter } from "next/navigation";
import {
  CHAT_EMOTES,
  CHAT_MAX_MESSAGE_LENGTH,
  createChatRateLimiter,
  isChatEmote,
  parseIncomingChatFrame,
  sanitizeChatAlias,
  sanitizeChatText,
} from "@/lib/chat-sanitize";
import { Board } from "./Board";
import { TableLiveAnnouncer } from "./TableLiveAnnouncer";
import { Card } from "./Card";
import { PlayerSeat } from "./PlayerSeat";
import { ActionPanel } from "./ActionPanel";
import { PixelWorld } from "./PixelWorld";
import { PixelCat } from "./PixelCat";
import { PixelChip } from "./PixelChip";
import {
  LazyAutoRebuySettings,
  LazyEmoteRadialMenu,
  LazyGameBoyModal,
  LazyHandHistoryPanel,
  LazyHandReplayer,
  LazyHandTimeline,
  LazyProofExplorerPanel,
  LazyTableMiniMap,
  LazyTransactionSimulation,
  LazyTutorialOverlay,
} from "./table-lazy-panels";
import type { GameState, GamePhase } from "@/lib/game-state";
import { createInitialState } from "@/lib/game-state";
import * as api from "@/lib/api";
import {
  trySilentReconnect,
  getActiveAddress,
  type WalletSession,
} from "@/lib/wallet";
import { useWalletMonitor } from "@/lib/use-wallet-monitor";
import { GameBoyButton } from "./GameBoyButton";
import { TableRulesPopover } from "./TableRulesPopover";
import { MobileActionBar } from "./MobileActionBar";
import { MpcNodeIndicator } from "./MpcNodeIndicator";
import { SpectatorCount } from "./SpectatorCount";
import { spectateHref } from "@/lib/spectator";
import { TableTabs } from "./TableTabs";
import { ThemeSelector } from "./ThemeSelector";
import { Skeleton } from "./Skeleton";
import { LanguageSelector } from "./LanguageSelector";
import {
  saveTableCache,
  isCacheStale,
  formatLastUpdated,
} from "@/lib/lobby-cache";
import { useI18n, useT } from "@/lib/i18n/context";
import { usePokerActions } from "@/lib/use-poker-actions";
import { getDealerLine } from "@/lib/dealer-lines";
import { getAlias, setAlias } from "@/lib/alias-store";
import { stellarExpertUrl } from "@/lib/explorer";
import {
  loadHandHistory,
  saveHandHistoryEntry,
  buildHandRankName,
  actionsFromTimeline,
  type HandHistoryEntry,
  type Street,
} from "@/lib/hand-history";
import {
  loadStackTrends,
  recordStacks,
  saveStackTrends,
  type StackTrends,
} from "@/lib/stack-trend";
import { readTableStakes, saveSeatPreference } from "@/lib/quick-seat";
import {
  useTurnNotification,
  requestPermissionOnJoin,
} from "@/lib/use-notifications";
import {
  appendEvent,
  observeEvent,
  snapshotAt,
  loadTimeline,
  saveTimeline,
  type TimelineEvent,
  type TimelineStreet,
} from "@/lib/hand-timeline";
import { useTutorial } from "@/lib/use-tutorial";
import { TutorialHelpButton } from "./TutorialHelpButton";
import { playSound } from "@/lib/sound-engine";
import { useAutoRebuy } from "@/lib/use-auto-rebuy";
import { useTableAssetPreload } from "@/lib/use-table-asset-preload";
import { TurnTimerSettings } from "./TurnTimerSettings";
import { TurnCountdownBanner } from "./TurnCountdownBanner";
import { useTurnTimer } from "@/lib/use-turn-timer";
import { getSeatPrivacyMode, setSeatPrivacyMode, type SeatPrivacyMode } from "@/lib/seat-privacy";
import { DEFAULT_SHORTCUTS, loadShortcuts, saveShortcuts, type ShortcutMap } from "@/lib/shortcut-store";
import { TableInviteCard } from "./TableInviteCard";
import { forgetPendingTransaction, loadPendingTransactions, type PendingTransaction } from "@/lib/pending-transactions";
import { useReducedMotion } from "@/lib/reduced-motion";

type ActiveRequest = "deal" | "flop" | "turn" | "river" | "showdown" | null;
type PlayMode = "single" | "headsup" | "multi";

interface TableProps {
  tableId: number;
  initialPlayMode?: PlayMode;
  autoJoin?: boolean;
}

function isStellarAddress(address: string): boolean {
  return /^G[A-Z2-7]{55}$/.test(address.trim());
}

function shortAddress(address: string): string {
  return `${address.slice(0, 6)}...${address.slice(-6)}`;
}

function toNumber(value: unknown, fallback: number): number {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (typeof value === "string") {
    const parsed = Number(value);
    if (Number.isFinite(parsed)) return parsed;
  }
  return fallback;
}

function mapOnChainPhase(phase: string): GamePhase | null {
  switch (phase) {
    case "Waiting":
      return "waiting";
    case "Dealing":
      return "dealing";
    case "Preflop":
      return "preflop";
    case "Flop":
      return "flop";
    case "Turn":
      return "turn";
    case "River":
      return "river";
    case "Showdown":
      return "showdown";
    case "Settlement":
      return "settlement";
    case "DealingFlop":
      return "preflop";
    case "DealingTurn":
      return "flop";
    case "DealingRiver":
      return "turn";
    default:
      return null;
  }
}

/** Renders Table.
 * @param props(object) - props(object).
 */
export function Table({ tableId, initialPlayMode, autoJoin = false }: TableProps) {
  const router = useRouter();
  const t = useT();
  const { locale } = useI18n();
  const { reduced: reducedMotion } = useReducedMotion();
  // Warm seat sprites + pixel font and unlock audio before the first deal (#938).
  useTableAssetPreload();
  const [game, setGame] = useState<GameState>(() => createInitialState(tableId));
  const [wallet, setWallet] = useState<WalletSession | null>(null);
  const [playMode, setPlayMode] = useState<PlayMode>(initialPlayMode ?? "headsup");
  const [error, setError] = useState<string | null>(null);
  const [spectatorCount, setSpectatorCount] = useState(0);
  const [walletVerificationError, setWalletVerificationError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [joiningTable, setJoiningTable] = useState(false);
  const [activeRequest, setActiveRequest] = useState<ActiveRequest>(null);
  const [onChainPhase, setOnChainPhase] = useState<string>("unknown");
  const [winnerAddress, setWinnerAddress] = useState<string | null>(null);
  const [lobby, setLobby] = useState<api.TableLobbyResponse | null>(null);
  const [isWalletDisconnected, setIsWalletDisconnected] = useState(false);
  const [tableCachedAt, setTableCachedAt] = useState<number>(0);
  const [showSkeleton, setShowSkeleton] = useState<boolean>(true);
  const [botLine, setBotLine] = useState<string | null>(null);
  const [gameboyOpen, setGameboyOpen] = useState(false);
  const [autoRebuyOpen, setAutoRebuyOpen] = useState(false);
  const [turnTimerOpen, setTurnTimerOpen] = useState(false);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [proofPanelOpen, setProofPanelOpen] = useState(false);
  const [loadingSkeletonTest, setLoadingSkeletonTest] = useState(false);
  const [recoveredPending, setRecoveredPending] = useState<PendingTransaction[]>([]);
  const autoJoinAttemptedRef = useRef(false);
  const [historyEntries, setHistoryEntries] = useState<HandHistoryEntry[]>(() =>
    loadHandHistory(tableId)
  );
  // Hand chosen for step-through replay from the history panel (#62). The
  // replayer and the panel's `onReplay` callback were both wired up already,
  // but the state connecting them was missing, which broke the type-check.
  const [replayEntry, setReplayEntry] = useState<HandHistoryEntry | null>(null);
  // Each seat's settled stack over recent hands, for the sparklines (#157).
  const [stackTrends, setStackTrends] = useState<StackTrends>(() =>
    loadStackTrends(tableId)
  );
  // Live hand timeline (#176): every moment of the hand in progress, plus the
  // moment currently being reviewed (null while pinned to live).
  const [timeline, setTimeline] = useState<TimelineEvent[]>([]);
  const [scrubIndex, setScrubIndex] = useState<number | null>(null);
  const [elapsed, setElapsed] = useState(0);
  const [, bumpAliasTick] = useState(0);
  const [betAmount, setBetAmount] = useState(0);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [shortcuts, setShortcuts] = useState<ShortcutMap>(() => loadShortcuts());
  const [privacyMode, setPrivacyMode] = useState<SeatPrivacyMode>(() => getSeatPrivacyMode());
  const [chatOpen, setChatOpen] = useState(false);
  const [chatInput, setChatInput] = useState("");
  const [chatMessages, setChatMessages] = useState<Array<{ alias: string; text: string; senderColor: string }>>([]);
  const [chatNotice, setChatNotice] = useState<string | null>(null);
  const chatRateLimiterRef = useRef(createChatRateLimiter());
  const [newMessagesCount, setNewMessagesCount] = useState(0);
  const [seatEmotes, setSeatEmotes] = useState<Record<number, string>>({});

  // Seat occupancy (#622): addresses that took a seat since the last update,
  // so their seat can play its arrival animation. The first render only
  // records who is already seated, so opening a busy table animates nobody.
  const seatedAddressesRef = useRef<Set<string> | null>(null);
  const [justSeatedAddresses, setJustSeatedAddresses] = useState<Set<string>>(() => new Set());
  useEffect(() => {
    const current = new Set(game.players.map((p) => p.address));
    const previous = seatedAddressesRef.current;
    seatedAddressesRef.current = current;
    if (!previous) return;
    const arrived = [...current].filter((address) => !previous.has(address));
    if (arrived.length === 0) return;
    setJustSeatedAddresses(new Set(arrived));
    const timer = window.setTimeout(() => setJustSeatedAddresses(new Set()), 1200);
    return () => window.clearTimeout(timer);
  }, [game.players]);
  const wsRef = useRef<WebSocket | null>(null);
  const chatScrollRef = useRef<HTMLDivElement>(null);
  const autoStreetRef = useRef<string>("");
  const inferredModeRef = useRef(false);
  const seatPreferenceRef = useRef<string | null>(null);
  useEffect(() => {
    setShortcuts(loadShortcuts());
    setPrivacyMode(getSeatPrivacyMode());
  }, []);
  const streetLogRef = useRef<{ handNumber: number; streets: { street: Street; pot: number; boardCards: number[] }[] }>({
    handNumber: 0,
    streets: [],
  });

  const userAddress = wallet?.address;
  const userPlayer = userAddress
    ? game.players.find((p) => p.address === userAddress)
    : undefined;
  const isSoloBettingPhase =
    playMode === "single" &&
    ["preflop", "flop", "turn", "river"].includes(game.phase);
  const onChainTurnAddress = game.players[game.currentTurn]?.address;
  const displayedTurnAddress = isSoloBettingPhase
    ? userAddress
    : onChainTurnAddress;
  const isMyTurn = !!userAddress && displayedTurnAddress === userAddress;

  // Issue #164: check the player's auto-rebuy preference whenever the table
  // settles into "waiting" between hands, and submit an on-chain rebuy if
  // their configured rule triggers.
  useAutoRebuy({
    tableId,
    wallet,
    phase: game.phase,
    currentStack: userPlayer?.stack ?? 0,
  });

  // Issue #47: browser notification + sound when it becomes the user's turn.
  useTurnNotification({ isMyTurn, tableName: `Table #${tableId}` });

  // Issue #154: per-turn countdown. The hook computes everything and on
  // timeout we dispatch the configured auto-action (fold / check-if-possible).
  const userCallAmount = userPlayer
    ? Math.max(
        Math.max(...game.players.map((p) => p.betThisRound), 0) - userPlayer.betThisRound,
        0
      )
    : 0;
  const turnTimer = useTurnTimer(
    {
      tableId,
      address: userAddress ?? "",
      turnAddress: displayedTurnAddress,
      phase: game.phase,
      handNumber: game.handNumber,
      callAmount: userCallAmount,
    },
    (action) => {
      if (loading) return;
      if (action === "check") {
        const liveCall =
          userPlayer
            ? Math.max(
                Math.max(...game.players.map((p) => p.betThisRound), 0) -
                  userPlayer.betThisRound,
                0
              )
            : 0;
        if (liveCall <= 0) {
          void handleAction("check");
        } else {
          void handleAction("fold");
        }
      } else {
        void handleAction("fold");
      }
    }
  );

  // Shared table turn-clock: tracks remaining seconds for whoever is currently
  // acting. This shows up on opponent seats too, not just the user's.
  const sharedTimerDuration = turnTimer.durationSeconds;
  const [sharedTimeLeft, setSharedTimeLeft] = useState(sharedTimerDuration);
  const sharedTurnKey = `${game.handNumber ?? 0}|${game.phase}|${displayedTurnAddress ?? ""}|${sharedTimerDuration}`;
  const sharedTurnActive =
    !!displayedTurnAddress && ["preflop", "flop", "turn", "river"].includes(game.phase);
  useEffect(() => {
    if (!sharedTurnActive) {
      setSharedTimeLeft(sharedTimerDuration);
      return;
    }
    setSharedTimeLeft(sharedTimerDuration);
    const started = Date.now();
    const id = window.setInterval(() => {
      const left = sharedTimerDuration - Math.floor((Date.now() - started) / 1000);
      if (left <= 0) {
        setSharedTimeLeft(0);
        window.clearInterval(id);
        return;
      }
      setSharedTimeLeft(left);
    }, 250);
    return () => window.clearInterval(id);
  }, [sharedTurnKey, sharedTurnActive, sharedTimerDuration]);
  const sharedTimerUrgent =
    sharedTurnActive && sharedTimerDuration > 0 && sharedTimeLeft / sharedTimerDuration <= 0.2;

  // Issue #61: tutorial overlay for new players.
  const tutorial = useTutorial();

  // Issue #63: sound effects
  // Ref to track the previous phase so we only fire on transitions.
  const prevPhaseRef = useRef<string>("");
  const prevBoardCountRef = useRef<number>(0);
  const prevWinnerRef = useRef<string | null>(null);

  // Card shuffle when deal starts (waiting → preflop)
  useEffect(() => {
    const phase = game.phase;
    if (prevPhaseRef.current !== phase) {
      if (phase === "preflop" && prevPhaseRef.current === "waiting") {
        void playSound("shuffle");
      }
      prevPhaseRef.current = phase;
    }
  }, [game.phase]);

  // Card flip when community cards are revealed (board grows)
  useEffect(() => {
    const count = game.boardCards.length;
    if (count > prevBoardCountRef.current) {
      // Stagger one flip sound per new card
      const newCards = count - prevBoardCountRef.current;
      for (let i = 0; i < newCards; i++) {
        setTimeout(() => void playSound("flip"), i * 110);
      }
    }
    prevBoardCountRef.current = count;
  }, [game.boardCards.length]);

  // Winner celebration when a winner is determined
  useEffect(() => {
    if (winnerAddress && winnerAddress !== prevWinnerRef.current) {
      void playSound("winner");
    }
    prevWinnerRef.current = winnerAddress;
  }, [winnerAddress]);

  const isWalletSeated = !!wallet && !!userPlayer;
  const seatedAddresses = game.players
    .filter((p) => isStellarAddress(p.address))
    .map((p) => p.address);
  const tableSeatLabel =
    seatedAddresses.length > 0
      ? seatedAddresses.map(shortAddress).join(" vs ")
      : "NO SEATS YET";

  const syncOnChainState = useCallback(async () => {
    try {
      const [tableState, lobbyState] = await Promise.all([
        api.getParsedTableState(tableId),
        api.getTableLobby(tableId).catch(() => null),
      ]);
      const { parsed } = tableState;
      if (!parsed) return;
      if (lobbyState) {
        setLobby(lobbyState);
      }

      // Hide skeleton after first successful sync
      setShowSkeleton(false);

      const phaseRaw = typeof parsed.phase === "string" ? parsed.phase : null;
      if (phaseRaw) {
        setOnChainPhase(phaseRaw);
      }
      const mappedPhase = phaseRaw ? mapOnChainPhase(phaseRaw) : null;

      const boardCards = Array.isArray(parsed.board_cards)
        ? parsed.board_cards
            .map((v) => toNumber(v, -1))
            .filter((v) => v >= 0)
        : null;

      const rawPlayers = Array.isArray(parsed.players)
        ? (parsed.players as Array<Record<string, unknown>>)
        : null;
      const walletByChain = new Map<string, string>();
      if (lobbyState?.seats) {
        for (const seat of lobbyState.seats) {
          if (seat.wallet_address) {
            walletByChain.set(seat.chain_address, seat.wallet_address);
          }
        }
      }

      setGame((prev) => {
        const rawHasWallet =
          !!userAddress &&
          !!rawPlayers?.some((raw) => typeof raw.address === "string" && raw.address === userAddress);
        const prevHasWallet = !!userAddress && prev.players.some((p) => p.address === userAddress);
        const aliasWalletSeatForLocalDev =
          !!userAddress && !!rawPlayers && rawPlayers.length > 0 && !rawHasWallet && phaseRaw !== "Waiting";
        const preserveLocalSeatAddresses =
          !!userAddress &&
          prevHasWallet &&
          !!rawPlayers &&
          rawPlayers.length === prev.players.length &&
          !rawHasWallet &&
          prev.phase !== "waiting";

        const mergedPlayers =
          rawPlayers && rawPlayers.length > 0
            ? rawPlayers.map((raw, index) => {
                const chainAddress =
                  typeof raw.address === "string"
                    ? raw.address
                    : prev.players[index]?.address ?? `seat-${index}`;
                const lobbyAddress = walletByChain.get(chainAddress);
                const address = preserveLocalSeatAddresses
                  ? prev.players[index]?.address ?? chainAddress
                  : lobbyAddress ?? chainAddress;
                const normalizedAddress =
                  aliasWalletSeatForLocalDev && index === 0 ? userAddress ?? address : address;
                const existing =
                  prev.players.find((p) => p.address === normalizedAddress) ?? prev.players[index];
                return {
                  address: normalizedAddress,
                  seat: toNumber(raw.seat_index, existing?.seat ?? index),
                  stack:
                    playMode === "single"
                      ? existing?.stack ?? 100
                      : toNumber(raw.stack, existing?.stack ?? 0),
                  betThisRound:
                    playMode === "single"
                      ? existing?.betThisRound ?? 0
                      : toNumber(raw.bet_this_round, existing?.betThisRound ?? 0),
                  folded: Boolean(raw.folded),
                  allIn: Boolean(raw.all_in),
                  cards: existing?.cards,
                };
              })
            : prev.players;

        return {
          ...prev,
          phase: mappedPhase ?? prev.phase,
          boardCards: boardCards ?? prev.boardCards,
          pot: playMode === "single" ? prev.pot : toNumber(parsed.pot, prev.pot),
          currentTurn: toNumber(parsed.current_turn, prev.currentTurn),
          dealerSeat: toNumber(parsed.dealer_seat, prev.dealerSeat),
          handNumber: toNumber(parsed.hand_number, prev.handNumber),
          players: mergedPlayers,
        };
      });
    } catch {
      // Non-fatal; UI still works off latest known state.
    }
  }, [playMode, tableId, userAddress]);

  const hydrateMyCards = useCallback(
    async (auth: WalletSession) => {
      try {
        const cards = await api.getPlayerCards(tableId, auth.address, auth);
        setGame((prev) => ({
          ...prev,
          players: prev.players.map((p) =>
            p.address === auth.address
              ? { ...p, cards: [cards.card1, cards.card2] }
              : p
          ),
        }));
      } catch {
        // Cards may not be available yet; keep UI usable.
      }
    },
    [tableId]
  );

  const {
    handleJoinTable,
    handleReveal,
    handleShowdown,
    handleAction,
    joinSimulation,
    actionSimulation,
    pendingAction,
  } = usePokerActions({
    tableId,
    wallet,
    playMode,
    game,
    lobby,
    setGame,
    setError,
    setLoading,
    setActiveRequest,
    setWinnerAddress,
    setBotLine,
    setJoiningTable,
    syncOnChainState,
    hydrateMyCards,
  });

  useEffect(() => {
    const pending = loadPendingTransactions().filter((tx) => tx.tableId === tableId);
    if (pending.length > 0) setRecoveredPending(pending);
  }, [tableId]);

  useEffect(() => {
    if (recoveredPending.length === 0) return;
    if (isWalletSeated) {
      recoveredPending.filter((tx) => tx.kind === "join-table").forEach((tx) => forgetPendingTransaction(tx.id));
      setRecoveredPending((current) => current.filter((tx) => tx.kind !== "join-table"));
    }
  }, [isWalletSeated, recoveredPending]);

  useEffect(() => {
    if (!autoJoin || autoJoinAttemptedRef.current || !wallet || !lobby || game.phase !== "waiting" || isWalletSeated) return;
    autoJoinAttemptedRef.current = true;
    void handleJoinTable();
  }, [autoJoin, game.phase, handleJoinTable, isWalletSeated, lobby, wallet]);

  useEffect(() => {
    void syncOnChainState();

    // Event-driven refresh: subscribe to the poker table contract's events and
    // re-sync immediately whenever a state transition is emitted.
    // `@/lib/events` pulls in the Stellar SDK RPC client, so it is loaded on
    // demand rather than shipped in the table's initial chunk (Issue #937).
    let unsubscribeChainEvents: (() => void) | undefined;
    let effectDisposed = false;
    void import("@/lib/events")
      .then(({ subscribePokerTableEvents }) =>
        subscribePokerTableEvents(() => {
          void syncOnChainState();
        })
      )
      .then((sub) => {
        if (effectDisposed) {
          sub.stop();
          return;
        }
        unsubscribeChainEvents = sub.stop;
      })
      .catch(() => {
        // Event subscription unavailable — fall back to interval polling only.
      });

    // Coordinator WebSocket push (Issue #105): the coordinator notifies us
    // the instant a deal/reveal/showdown/player action lands, so we don't
    // have to wait on the slower interval below. `subscribeGameState`
    // returns null on browsers without WebSocket support, in which case the
    // interval poll is the only refresh mechanism.
    const gameStateSocket = api.subscribeGameState(tableId, (msg) => {
      // Spectator join/leave frames (Issue #171) only update the indicator.
      if (api.isSpectatorCountEvent(msg)) {
        setSpectatorCount(msg.spectator_count);
        return;
      }
      if (typeof msg.spectator_count === "number") {
        setSpectatorCount(msg.spectator_count);
      }
      void syncOnChainState();
    });

    // Safety net in case a chain event or WebSocket push is missed or the
    // browser has no WebSocket support at all.
    const interval = setInterval(() => {
      void syncOnChainState();
    }, 8000);
    return () => {
      effectDisposed = true;
      clearInterval(interval);
      unsubscribeChainEvents?.();
      gameStateSocket?.stop();
    };
  }, [syncOnChainState, tableId]);

  // Infer sensible default play mode from table capacity when no explicit mode was provided.
  useEffect(() => {
    if (inferredModeRef.current) return;
    if (initialPlayMode) {
      inferredModeRef.current = true;
      return;
    }
    if (!lobby) return;
    setPlayMode(lobby.max_players >= 3 ? "multi" : "headsup");
    inferredModeRef.current = true;
  }, [initialPlayMode, lobby]);

  // Silent reconnect on mount + request notification permission (#47).
  useEffect(() => {
    void requestPermissionOnJoin();
    if (!wallet) {
      void trySilentReconnect().then((session) => {
        if (session) {
          setWallet(session);
        }
      });
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Periodic wallet spoofing and ownership verification check
  useEffect(() => {
    if (!wallet) {
      setWalletVerificationError(null);
      return;
    }

    let isSubscribed = true;
    let timerId: NodeJS.Timeout;

    const performVerification = async () => {
      try {
        const activeAddr = await getActiveAddress();
        if (!isSubscribed) return;

        if (!activeAddr) {
          setWalletVerificationError("Freighter wallet is locked or disconnected. Please unlock Freighter.");
          return;
        }

        if (activeAddr.trim().toLowerCase() !== wallet.address.trim().toLowerCase()) {
          setWalletVerificationError(
            `Wallet mismatch detected! Active Freighter account (${activeAddr.slice(0, 6)}...${activeAddr.slice(-4)}) does not match playing account (${wallet.address.slice(0, 6)}...${wallet.address.slice(-4)}).`
          );
          return;
        }

        // Silent check succeeded, now perform cryptographic challenge-response
        const { challenge } = await api.getWalletChallenge(wallet.address);
        if (!isSubscribed) return;

        const signature = await wallet.signMessage(challenge);
        if (!isSubscribed) return;

        const { verified } = await api.verifyWalletChallenge(wallet.address, challenge, signature);
        if (!isSubscribed) return;

        if (!verified) {
          setWalletVerificationError("Cryptographic verification failed. Wallet spoofing detected!");
        } else {
          setWalletVerificationError(null);
        }
      } catch (err) {
        if (!isSubscribed) return;
        setWalletVerificationError(
          "Wallet ownership verification failed: " +
            (err instanceof Error ? err.message : String(err))
        );
      }
    };

    // Run verification immediately, then every 30 seconds
    void performVerification();
    timerId = setInterval(() => {
      void performVerification();
    }, 30000);

    return () => {
      isSubscribed = false;
      clearInterval(timerId);
    };
  }, [wallet]);

  // Auto-logout when wallet disconnects (#322, #618).
  // Preserves table state for read-only / spectator view with stale indicators.
  useWalletMonitor({
    wallet,
    onDisconnect: () => {
      setWallet(null);
      setIsWalletDisconnected(true);
      const now = Date.now();
      setTableCachedAt(now);
      saveTableCache(tableId, game, now);
    },
  });

  // Elapsed timer while loading
  useEffect(() => {
    if (loading) {
      setElapsed(0);
      const interval = setInterval(() => {
        setElapsed((prev) => prev + 1);
      }, 1000);
      return () => clearInterval(interval);
    } else {
      setElapsed(0);
    }
  }, [loading]);

  // Capture a street-by-street snapshot (pot + board) as each hand progresses,
  // then persist a hand-history entry locally once the hand reaches
  // settlement so it stays viewable for the rest of the session even after
  // the live table state moves on to the next hand.
  useEffect(() => {
    if (streetLogRef.current.handNumber !== game.handNumber) {
      streetLogRef.current = { handNumber: game.handNumber, streets: [] };
    }

    const street = game.phase;
    if (street === "preflop" || street === "flop" || street === "turn" || street === "river") {
      const alreadyLogged = streetLogRef.current.streets.some((s) => s.street === street);
      if (!alreadyLogged) {
        streetLogRef.current.streets.push({
          street,
          pot: game.pot,
          boardCards: [...game.boardCards],
        });
      }
      return;
    }

    if (street === "settlement" && streetLogRef.current.streets.length > 0) {
      const entry: HandHistoryEntry = {
        tableId,
        handNumber: game.handNumber,
        timestamp: Date.now(),
        streets: streetLogRef.current.streets,
        finalPot: game.pot,
        boardCards: game.boardCards,
        holeCards: userPlayer?.cards,
        handRankName: buildHandRankName(userPlayer?.cards, game.boardCards),
        winnerAddress,
        txHash: game.lastTxHash,
        // Who was dealt in and how the betting went, for the export (#158).
        heroAddress: userAddress,
        players: game.players.map(({ address, seat }) => ({ address, seat })),
        actions: actionsFromTimeline(game.handNumber, timeline),
      };
      saveHandHistoryEntry(entry);
      setHistoryEntries(loadHandHistory(tableId));
      streetLogRef.current = { handNumber: game.handNumber, streets: [] };
    }
  }, [game.phase, game.handNumber, game.pot, game.boardCards, game.lastTxHash, game.players, tableId, timeline, userAddress, userPlayer, winnerAddress]);

  // Chip stack trend per seat (#157). Stacks are only recorded between hands,
  // once the pot has been paid out, so each point is where a player's stack
  // settled after a hand rather than wherever it stood mid-bet.
  useEffect(() => {
    if (game.phase !== "waiting" && game.phase !== "settlement") return;
    setStackTrends((previous) => {
      const next = recordStacks(previous, game.handNumber, game.players);
      if (next !== previous) {
        saveStackTrends(tableId, next);
      }
      return next;
    });
  }, [game.phase, game.handNumber, game.players, tableId]);

  // Quick seat (#159): remember the table size, stakes and seat the player is
  // sitting in, so the lobby can seat them somewhere similar next time.
  useEffect(() => {
    if (!userAddress || !userPlayer || !lobby || playMode === "single") return;
    const key = `${userAddress}:${tableId}`;
    if (seatPreferenceRef.current === key) return;
    seatPreferenceRef.current = key;

    const { max_players: maxPlayers } = lobby;
    const seatIndex = userPlayer.seat;
    api
      .getParsedTableState(tableId)
      .then(({ parsed }) => {
        const stakes = readTableStakes(parsed);
        if (!stakes) return;
        saveSeatPreference(userAddress, {
          maxPlayers,
          buyIn: stakes.buyIn.toString(),
          token: stakes.token,
          seatIndex,
        });
      })
      .catch(() => {
        // Non-fatal: quick seat keeps whatever it remembered before.
      });
  }, [lobby, playMode, tableId, userAddress, userPlayer]);

  // ── Live hand timeline (#176) ──────────────────────────────────────────────
  // Every state sync is an observation; `observeEvent` decides whether this
  // one is a moment worth a marker, and `appendEvent` makes recording it
  // idempotent — which matters because the table re-syncs from a chain
  // subscription, a WebSocket push, and an interval poll all at once.
  useEffect(() => {
    if (game.handNumber === 0) return;

    setTimeline((previous) => {
      // A new hand starts a fresh timeline, restoring anything a reload
      // mid-hand left behind.
      const base =
        previous.length > 0 && previous[0].id.startsWith(`${game.handNumber}:`)
          ? previous
          : loadTimeline(tableId, game.handNumber);

      const observed = observeEvent(
        {
          handNumber: game.handNumber,
          phase: game.phase as TimelineStreet,
          pot: game.pot,
          boardCards: game.boardCards,
          turnAddress: displayedTurnAddress,
        },
        base[base.length - 1],
        Date.now()
      );

      const next = observed ? appendEvent(base, observed) : base;
      if (next !== previous) {
        saveTimeline(tableId, game.handNumber, next);
      }
      return next;
    });
  }, [
    game.handNumber,
    game.phase,
    game.pot,
    game.boardCards,
    displayedTurnAddress,
    tableId,
  ]);

  // A new moment while reviewing must not yank the player back to live, but a
  // new hand should — the old hand's timeline is gone.
  useEffect(() => {
    setScrubIndex(null);
  }, [game.handNumber]);

  const liveIndex = Math.max(0, timeline.length - 1);
  const timelineIndex = scrubIndex ?? liveIndex;
  const reviewing = scrubIndex !== null && scrubIndex !== liveIndex;
  const reviewedMoment = reviewing ? snapshotAt(timeline, timelineIndex) : null;

  const currentBet = Math.max(...game.players.map((p) => p.betThisRound), 0);
  const displayCurrentBet = currentBet;
  // While a past moment is selected the felt shows that moment's board and pot
  // instead of the live ones; every control stays bound to the live state.
  const displayPot = reviewedMoment ? reviewedMoment.pot : game.pot;
  const displayBoardCards = reviewedMoment
    ? reviewedMoment.boardCards
    : game.boardCards;
  const displayMyBet = userPlayer?.betThisRound || 0;
  const displayMyStack = userPlayer?.stack || 0;
  const canStartHand = !!wallet && isWalletSeated;
  const seatStatusHint =
    wallet && !isWalletSeated && seatedAddresses.length > 0
      ? "Connected wallet is not seated in this hand. Click JOIN TABLE first, then DEAL."
      : null;

  useEffect(() => {
    if (!wallet || loading) {
      return;
    }

    const key = `${game.handNumber}:${onChainPhase}`;
    let next: (() => Promise<void>) | null = null;

    switch (onChainPhase) {
      case "DealingFlop":
        next = async () => handleReveal("flop");
        break;
      case "DealingTurn":
        next = async () => handleReveal("turn");
        break;
      case "DealingRiver":
        next = async () => handleReveal("river");
        break;
      case "Showdown":
        next = handleShowdown;
        break;
      case "Waiting":
      case "Settlement":
      case "Preflop":
      case "Flop":
      case "Turn":
      case "River":
      case "Dealing":
        autoStreetRef.current = "";
        return;
      default:
        return;
    }

    if (!next || autoStreetRef.current === key) {
      return;
    }
    autoStreetRef.current = key;
    void next();
  }, [game.handNumber, handleReveal, handleShowdown, loading, onChainPhase, wallet]);

  const dealerLine = getDealerLine({
    loading,
    elapsed,
    activeRequest,
    playMode,
    botLine,
    onChainPhase,
    gamePhase: game.phase,
    wallet: !!wallet,
    isWalletSeated,
    seatedAddresses,
    tableSeatLabel,
    winnerAddress,
    userAddress,
    lobby,
    locale,
  });

  // Keyboard shortcuts listener
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement;
      if (
        target.tagName === "INPUT" ||
        target.tagName === "TEXTAREA" ||
        target.isContentEditable
      ) {
        return;
      }

      if (e.key === "?" || e.key === "/") {
        e.preventDefault();
        setShortcutsOpen((prev) => !prev);
        return;
      }

      const disabled = !isMyTurn || loading;
      if (disabled) return;

      const activeBetting = ["preflop", "flop", "turn", "river"].includes(game.phase);
      if (!activeBetting) return;

      const callAmount = Math.max(displayCurrentBet - displayMyBet, 0);
      const minBet = Math.max(displayCurrentBet * 2, 1);

      switch (e.key.toLowerCase()) {
        case shortcuts.fold:
          e.preventDefault();
          handleAction("fold");
          break;
        case shortcuts.check:
          if (callAmount === 0) {
            e.preventDefault();
            handleAction("check");
          }
          break;
        case shortcuts.bet:
          e.preventDefault();
          if (callAmount > 0) {
            handleAction("call", callAmount);
          } else {
            handleAction("bet", betAmount || minBet);
          }
          break;
        case shortcuts.raise:
          if (displayCurrentBet > 0 && displayMyStack > callAmount) {
            e.preventDefault();
            handleAction("raise", betAmount || minBet);
          }
          break;
        case shortcuts.allin:
          if (displayMyStack > 0) {
            e.preventDefault();
            handleAction("allin", displayMyStack);
          }
          break;
        case "1":
        case "2":
        case "3":
        case "4":
        case "5":
          e.preventDefault();
          if (displayMyStack > callAmount) {
            const pot = displayPot;
            let sizeMultiplier = 0.5;
            if (e.key === "2") sizeMultiplier = 2/3;
            else if (e.key === "3") sizeMultiplier = 0.75;
            else if (e.key === "4") sizeMultiplier = 1.0;
            else if (e.key === "5") sizeMultiplier = 2.0;

            const calculated = Math.floor(pot * sizeMultiplier);
            const clamped = Math.max(minBet, Math.min(calculated, displayMyStack));
            setBetAmount(clamped);
          }
          break;
        default:
          break;
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [
    isMyTurn,
    loading,
    game.phase,
    displayCurrentBet,
    displayMyBet,
    displayMyStack,
    displayPot,
    betAmount,
    shortcuts,
    handleAction,
  ]);

  const [emoteRadialOpen, setEmoteRadialOpen] = useState(false);
  const EMOTES = CHAT_EMOTES;

  useEffect(() => {
    if (chatScrollRef.current) {
      chatScrollRef.current.scrollTop = chatScrollRef.current.scrollHeight;
    }
  }, [chatMessages, chatOpen]);

  useEffect(() => {
    let active = true;
    let ws: WebSocket | null = null;
    let reconnectTimeout: NodeJS.Timeout;

    const connect = () => {
      if (!active) return;
      const wsUrl = `${api.coordinatorWsBase()}/api/table/${tableId}/chat/ws`;

      ws = new WebSocket(wsUrl);
      wsRef.current = ws;

      ws.onmessage = (event) => {
        // Untrusted input: validated and reduced to plain text (Issue #140).
        const frame = parseIncomingChatFrame(event.data);
        if (!frame) return;

        if (frame.text) {
          const colors = ["#ff6b6b", "#4dabf7", "#51cf66", "#fcc419", "#cc5de8", "#20c997"];
          const senderColor = colors[frame.seatIndex % colors.length];
          const text = frame.text;
          setChatMessages((prev) => [...prev, { alias: frame.alias, text, senderColor }]);
          if (!chatOpen) {
            setNewMessagesCount((c) => c + 1);
          }
        }

        if (frame.emote) {
          const emote = frame.emote;
          setSeatEmotes((prev) => ({ ...prev, [frame.seatIndex]: emote }));
          setTimeout(() => {
            setSeatEmotes((prev) => {
              const copy = { ...prev };
              delete copy[frame.seatIndex];
              return copy;
            });
          }, 3000);
        }
      };

      ws.onclose = () => {
        if (active) {
          reconnectTimeout = setTimeout(connect, 3000);
        }
      };

      ws.onerror = () => {
        ws?.close();
      };
    };

    connect();

    return () => {
      active = false;
      clearTimeout(reconnectTimeout);
      if (ws) ws.close();
    };
  }, [tableId, chatOpen]);

  const sendChatMessage = (e: React.FormEvent) => {
    e.preventDefault();
    const text = sanitizeChatText(chatInput);
    if (!text || !wsRef.current || wsRef.current.readyState !== WebSocket.OPEN) {
      return;
    }
    if (!chatRateLimiterRef.current.tryConsume(text)) {
      setChatNotice("Slow down — too many messages.");
      return;
    }
    setChatNotice(null);

    const mySeat = userPlayer ? userPlayer.seat : 0;
    const myAlias = sanitizeChatAlias(userAddress ? getAlias(userAddress) : "", mySeat);

    const payload = {
      seat_index: mySeat,
      alias: myAlias,
      text,
    };

    wsRef.current.send(JSON.stringify(payload));
    setChatInput("");
  };

  const sendEmote = (emote: string) => {
    if (!isChatEmote(emote)) return;
    if (!chatRateLimiterRef.current.tryConsume(emote)) {
      setChatNotice("Slow down — too many messages.");
      return;
    }
    const mySeat = userPlayer ? userPlayer.seat : 0;
    const myAlias = sanitizeChatAlias(userAddress ? getAlias(userAddress) : "", mySeat);

    setSeatEmotes((prev) => ({ ...prev, [mySeat]: emote }));
    setTimeout(() => {
      setSeatEmotes((prev) => {
        const copy = { ...prev };
        delete copy[mySeat];
        return copy;
      });
    }, 3000);

    if (wsRef.current && wsRef.current.readyState === WebSocket.OPEN) {
      const payload = {
        seat_index: mySeat,
        alias: myAlias,
        emote,
      };
      wsRef.current.send(JSON.stringify(payload));
    }
  };

  return (
    <PixelWorld>
      <div className="min-h-screen flex flex-col items-center gap-4 p-2 sm:p-4 pt-4 sm:pt-6 relative z-[10]">
        {/* Switcher for a player sitting at several tables at once (#72) */}
        {showSkeleton ? (
          <div className="w-full max-w-3xl p-6">
            <div className="flex gap-4">
              <div style={{ width: 220 }}>
                <Skeleton height="18px" className="mb-3" />
                <Skeleton height="140px" className="mb-2" />
                <div className="flex gap-2 mt-2"><Skeleton width="60px" height="24px" /><Skeleton width="60px" height="24px" /></div>
              </div>
              <div style={{ flex: 1 }}>
                <Skeleton height="18px" className="mb-3" />
                <Skeleton height="220px" className="mb-4" />
                <div className="grid grid-cols-3 gap-2"><Skeleton height="40px" /><Skeleton height="40px" /><Skeleton height="40px" /></div>
              </div>
            </div>
          </div>
        ) : (
          <TableTabs
            activeTableId={tableId}
            activeMode={playMode}
            address={userAddress ?? null}
          />
        )}

        {/* Header bar */}
        <div className="table-header w-full max-w-3xl flex items-center justify-between flex-wrap gap-2">
          <div className="nav-links flex items-center gap-2 sm:gap-3 flex-wrap">
            <Link
              href="/"
              className="text-[24px]"
              style={{
                color: "#f5e6c8",
                textShadow: "2px 2px 0 #2c3e50",
                textDecoration: "none",
                fontFamily: "'Press Start 2P', monospace",
              }}
            >
              ←
            </Link>
            <h1
              className="text-[13px]"
              style={{
                color: "white",
                textShadow: "2px 2px 0 #2c3e50",
              }}
            >
              {t("table.title", { id: tableId })}
            </h1>
            <GameBoyButton onClick={() => setGameboyOpen(true)} />
            <button
              onClick={() => setHistoryOpen(true)}
              className="text-[9px] mr-2"
              style={{
                background: "none",
                border: "none",
                color: "#c8e6ff",
                textDecoration: "underline",
                cursor: "pointer",
                padding: 0,
              }}
              title="Hand History"
            >
              {t("nav.history")}
            </button>
            <button
              onClick={() => setProofPanelOpen((open) => !open)}
              className="text-[9px] mr-2"
              style={{
                background: "none",
                border: "none",
                color: "#c8e6ff",
                textDecoration: "underline",
                cursor: "pointer",
                padding: 0,
              }}
              title="ZK Proof Explorer"
              aria-pressed={proofPanelOpen}
            >
              PROOFS
            </button>
            <TableRulesPopover tableId={tableId} address={userAddress} />
            {userAddress && (
              <button
                onClick={() => setAutoRebuyOpen(true)}
                className="text-[9px] mr-2"
                style={{
                  background: "none",
                  border: "none",
                  color: "#c8e6ff",
                  textDecoration: "underline",
                  cursor: "pointer",
                  padding: 0,
                }}
                title="Auto-Rebuy Settings"
              >
                AUTO-REBUY
              </button>
            )}
            {userAddress && (
              <button
                onClick={() => setTurnTimerOpen(true)}
                className="text-[9px] mr-2"
                style={{
                  background: "none",
                  border: "none",
                  color: "#ffd43b",
                  textDecoration: "underline",
                  cursor: "pointer",
                  padding: 0,
                }}
                title="Turn Timer Settings"
              >
                TIMER
              </button>
            )}
            <button
              onClick={() => setShortcutsOpen(true)}
              className="text-[9px]"
              style={{
                background: "none",
                border: "none",
                color: "#ffc078",
                textDecoration: "underline",
                cursor: "pointer",
                padding: 0,
              }}
              title="Keyboard Shortcuts"
            >
              {t("nav.keys")}
            </button>
            <TutorialHelpButton onClick={tutorial.open} />
            <ThemeSelector />
            <LanguageSelector variant="header" />
          </div>

          <div className="table-header-right flex items-center gap-2 sm:gap-3">
            <a
              href={spectateHref(tableId)}
              target="_blank"
              rel="noopener noreferrer"
              title="Open an anonymous spectator view of this table"
              className="no-underline"
            >
              <SpectatorCount count={spectatorCount} />
            </a>
            <div className="text-[9px]" style={{ color: "#c8e6ff" }}>
              {t("table.hand", { n: game.handNumber })} | {game.phase.toUpperCase()}
            </div>
            <MpcNodeIndicator tableId={tableId} phase={game.phase} />

            {(() => {
              const explorerUrl = game.lastTxHash
                ? stellarExpertUrl("tx", game.lastTxHash)
                : wallet
                  ? stellarExpertUrl("account", wallet.address)
                  : null;
              if (!explorerUrl) return null;
              return (
                <a
                  href={explorerUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="text-[9px]"
                  style={{
                    color: "#ffc078",
                    textDecoration: "none",
                    textShadow: "1px 1px 0 rgba(0,0,0,0.5)",
                  }}
                >
                  {game.lastTxHash ? t("table.viewTx") : t("table.explorer")}
                </a>
              );
            })()}

            {wallet && (
              <div
                className="pixel-border-thin px-2 py-1"
                style={{
                  background: "rgba(39, 174, 96, 0.2)",
                  fontSize: "9px",
                  color: "#27ae60",
                }}
              >
                {shortAddress(wallet.address)}
              </div>
            )}
          </div>
        </div>

        {isWalletDisconnected && (
          <div
            className="pixel-border-thin flex items-center justify-between flex-wrap gap-2 p-2 mb-2 w-full max-w-3xl"
            style={{
              background: "rgba(35, 20, 8, 0.95)",
              borderColor: isCacheStale(tableCachedAt) ? "#e74c3c" : "#f39c12",
              color: "#f1c40f",
              fontSize: "8px",
            }}
            data-testid="table-offline-banner"
          >
            <div className="flex items-center gap-2">
              <span>⚠️</span>
              <span>WALLET DISCONNECTED · READ-ONLY TABLE VIEW</span>
              {tableCachedAt > 0 && (
                <span
                  className="px-1.5 py-0.5 rounded text-[7px]"
                  style={{
                    background: isCacheStale(tableCachedAt) ? "#e74c3c" : "#e67e22",
                    color: "#ffffff",
                  }}
                  data-testid="table-stale-indicator"
                >
                  {isCacheStale(tableCachedAt) ? "STALE" : "CACHED"}
                </span>
              )}
              {tableCachedAt > 0 && (
                <span style={{ color: "#c8e6ff", fontSize: "7px" }}>
                  Last updated: {formatLastUpdated(tableCachedAt)}
                </span>
              )}
            </div>
            <button
              onClick={() => router.push("/")}
              className="pixel-btn pixel-btn-green text-[8px]"
              style={{ padding: "4px 8px" }}
              data-testid="reconnect-table-btn"
            >
              RECONNECT
            </button>
          </div>
        )}

        {/* Dealer line */}
        <div
          className="dealer-line w-full max-w-3xl pixel-border-thin px-3 sm:px-4 py-2"
          style={{
            background: loading
              ? "rgba(40, 20, 8, 0.9)"
              : "rgba(12, 10, 24, 0.88)",
            borderColor: loading ? "#f1c40f" : "#c47d2e",
            animation: loading && !reducedMotion
              ? "dealerPulse 1.5s ease-in-out infinite"
              : undefined,
          }}
        >
          {loading && (
            <div className="flex items-center gap-2 mb-1">
              <div
                style={{
                  width: "8px",
                  height: "8px",
                  border: "2px solid #f1c40f",
                  borderTopColor: "transparent",
                  borderRadius: "50%",
                  animation: "spin 0.6s linear infinite",
                }}
              />
              <span
                className="text-[10px]"
                style={{ color: "#f1c40f", fontWeight: "bold" }}
              >
                GENERATING PROOF...
              </span>
            </div>
          )}
          <span
            className={loading ? "text-[10px]" : "text-[9px]"}
            style={{ color: loading ? "#ffeaa7" : "#f5e6c8" }}
          >
            {dealerLine}
          </span>
        </div>

        <style jsx>{`
          @keyframes dealerPulse {
            0%, 100% { opacity: 1; }
            50% { opacity: 0.85; }
          }
        `}</style>

        {/* Error display */}
        {error && (
          <div
            className="pixel-border-thin px-4 py-2"
            style={{
              background: "rgba(231, 76, 60, 0.2)",
              borderColor: "#e74c3c",
            }}
          >
            <span className="text-[9px]" style={{ color: "#e74c3c" }}>
              {error}
            </span>
          </div>
        )}

        {/* Turn countdown with auto-fold toggle and screen-reader
            announcements (#630). Sits above the table so it is seen on phones
            as well as desktop. */}
        <TurnCountdownBanner
          active={turnTimer.isActive}
          timeLeftSeconds={turnTimer.timeLeftSeconds}
          durationSeconds={turnTimer.durationSeconds}
          autoFoldOn={turnTimer.preference.enabled && turnTimer.preference.autoAction !== "never"}
          onAutoFoldChange={turnTimer.setAutoFold}
        />

        {/* ═══ THE POKER TABLE ═══ */}
        <div className="table-container w-full max-w-3xl relative" style={{ minHeight: "400px" }}>
          <div
            className="table-felt pixel-border relative w-full flex flex-col items-center justify-center gap-4"
            style={{
              background:
                "radial-gradient(ellipse at center, var(--felt-light) 0%, var(--felt-mid) 40%, var(--felt-dark) 100%)",
              borderColor: "#6b4f12",
              padding: "40px 20px 40px 20px",
              minHeight: "360px",
              boxShadow:
                "inset 0 0 60px rgba(0,0,0,0.3), 0 8px 0 0 rgba(0,0,0,0.4), inset -4px -4px 0px 0px rgba(0,0,0,0.3), inset 4px 4px 0px 0px rgba(255,255,255,0.1)",
            }}
          >
            <div
              className="absolute inset-2 pointer-events-none"
              style={{
                border: "2px solid rgba(139, 105, 20, 0.3)",
              }}
            />

            {/* ── OPPONENTS (top) ── */}
            <div className="opponents-row flex flex-wrap gap-4 sm:gap-6 items-end justify-center">
              {game.players
                .filter((p) => !userAddress || p.address !== userAddress)
                .map((player) => (
                  <PlayerSeat
                    key={player.address}
                    player={player}
                    justSeated={justSeatedAddresses.has(player.address)}
                    isCurrentTurn={displayedTurnAddress === player.address}
                    isDealer={player.seat === game.dealerSeat}
                    isUser={false}
                    isWinner={!!winnerAddress && player.address === winnerAddress}
                    isBot={playMode === "single"}
                    alias={getAlias(player.address) ?? undefined}
                    privacyMode={privacyMode}
                    hideChipStats={false}
                    activeEmote={seatEmotes[player.seat]}
                    boardCards={game.boardCards}
                    gamePhase={game.phase}
                    showStatsTooltip={playMode !== "single"}
                    stackTrend={stackTrends[player.address]?.map((p) => p.stack)}
                    turnTimerSecondsLeft={displayedTurnAddress === player.address ? sharedTimeLeft : 0}
                    turnTimerDurationSeconds={displayedTurnAddress === player.address ? sharedTimerDuration : 0}
                    turnTimerUrgent={displayedTurnAddress === player.address ? sharedTimerUrgent : false}
                  />
                ))}

              {game.players.filter((p) => !userAddress || p.address !== userAddress).length === 0 && (
                <>
                  {[
                    { sprite: 17, flipped: false },
                    { sprite: 20, flipped: true },
                  ].map((seat, i) => (
                    <div key={i} className="flex flex-col items-center gap-2" style={{ opacity: 0.25 }}>
                      <PixelCat sprite={seat.sprite} size={48} flipped={seat.flipped} />
                      <div className="flex gap-1">
                        <Card faceDown size="sm" />
                        <Card faceDown size="sm" />
                      </div>
                      <div className="text-[8px]" style={{ color: 'rgba(255,255,255,0.3)' }}>
                        EMPTY
                      </div>
                    </div>
                  ))}
                </>
              )}
            </div>

            {/* ── BOARD (center) ── */}
            <div className="w-full flex flex-col items-center gap-2 my-2" style={{
              borderTop: '2px solid rgba(139, 105, 20, 0.2)',
              borderBottom: '2px solid rgba(139, 105, 20, 0.2)',
              padding: '12px 0',
            }}>
              <div className={reviewing ? "timeline-reviewing" : undefined}>
                <Board cards={displayBoardCards} pot={displayPot} />
              </div>
              <TableLiveAnnouncer
                activeTurnSeat={
                  displayedTurnAddress ? shortAddress(displayedTurnAddress) : null
                }
                isYourTurn={isMyTurn}
                pot={displayPot}
              />

              {game.phase === "waiting" && wallet && !isWalletSeated && playMode !== "single" && (
                <>
                  <button
                    onClick={() => void handleJoinTable()}
                    disabled={loading || joiningTable}
                    className="pixel-btn pixel-btn-blue text-[9px]"
                    style={{ padding: "6px 14px", opacity: loading || joiningTable ? 0.7 : 1 }}
                  >
                    {joiningTable ? "JOINING..." : "JOIN TABLE"}
                  </button>
                  <TableInviteCard tableId={tableId} />
                </>
              )}

              {recoveredPending.length > 0 && (
                <div className="pixel-border-thin px-3 py-2 text-[8px] text-amber-300" role="status">
                  PENDING TRANSACTION DETECTED — synchronizing table state after reload.
                </div>
              )}

              <div className="w-full max-w-xl mt-1">
                <ActionPanel
                  phase={game.phase}
                  isMyTurn={isMyTurn}
                  currentBet={displayCurrentBet}
                  myBet={displayMyBet}
                  myStack={displayMyStack}
                  pot={displayPot}
                  onAction={(action, amount) => {
                    // Issue #63: chip sound on bet/raise/call/allin
                    if (["bet", "raise", "call", "allin"].includes(action)) {
                      void playSound("chip");
                    }
                    return handleAction(action, amount);
                  }}
                  onChainConfirmed={game.onChainConfirmed}
                  canStartHand={canStartHand}
                  canResolveShowdown={!!wallet}
                  statusHint={seatStatusHint}
                  loading={loading}
                  isSolo={playMode === "single"}
                  betAmount={betAmount}
                  setBetAmount={setBetAmount}
                />
              </div>
            </div>

            {/* ── YOU (bottom) ── */}
            <div className="user-seat-row flex gap-4 items-start justify-center">
              {userPlayer ? (
                <PlayerSeat
                  player={userPlayer}
                  justSeated={justSeatedAddresses.has(userPlayer.address)}
                  isCurrentTurn={isMyTurn}
                  isDealer={userPlayer.seat === game.dealerSeat}
                  isUser={true}
                  isWinner={!!winnerAddress && userPlayer.address === winnerAddress}
                  alias={getAlias(userPlayer.address) ?? undefined}
                  privacyMode={privacyMode}
                  onEditAlias={() => {
                    const next = window.prompt(
                      "Set your table alias (max 16 chars):",
                      getAlias(userPlayer.address) ?? ""
                    );
                    if (next !== null) {
                      setAlias(userPlayer.address, next);
                      bumpAliasTick((t) => t + 1);
                    }
                  }}
                  hideChipStats={false}
                  activeEmote={seatEmotes[userPlayer.seat]}
                  boardCards={game.boardCards}
                  gamePhase={game.phase}
                  stackTrend={stackTrends[userPlayer.address]?.map((p) => p.stack)}
                  turnTimerSecondsLeft={turnTimer.isActive ? turnTimer.timeLeftSeconds : 0}
                  turnTimerDurationSeconds={turnTimer.durationSeconds}
                  turnTimerUrgent={turnTimer.isUrgent}
                />
              ) : (
                <div className="flex flex-col items-center gap-2" style={{ opacity: 0.25 }}>
                  <PixelCat sprite={18} size={72} />
                  <div className="flex gap-1">
                    <Card faceDown size="md" />
                    <Card faceDown size="md" />
                  </div>
                  <div className="text-[9px]" style={{ color: 'rgba(255,255,255,0.3)' }}>
                    {wallet ? t("table.waitingToJoin") : t("table.connectWallet")}
                  </div>
                </div>
              )}
            </div>
          </div>
        </div>

        {/* Live hand timeline — step back through this hand without leaving
            the table, for catching up after a disconnect (#176). */}
        <LazyHandTimeline
          events={timeline}
          index={timelineIndex}
          onSeek={(index) => setScrubIndex(index)}
          isLive={!reviewing}
          onReturnToLive={() => setScrubIndex(null)}
        />

        {/* MPC Status footer */}
        <div className="mpc-footer flex flex-col items-center gap-1 mt-2">
          <div className="flex items-center gap-2">
            <div
              style={{
                width: "6px",
                height: "6px",
                background: "#27ae60",
                boxShadow: "0 0 4px #27ae60",
              }}
            />
            <span className="text-[8px]" style={{ color: "#7f8c8d" }}>
              {t("table.mpcStatus")}
            </span>
          </div>
          {game.lastTxHash && (
            <div className="flex items-center gap-1">
              {game.onChainConfirmed ? (
                <PixelChip color="gold" size={2} />
              ) : (
                <div style={{ width: "4px", height: "4px", background: "#f1c40f" }} />
              )}
              <span className="text-[8px]" style={{ color: "#7f8c8d" }}>
                TX:{" "}
                <a
                  href={stellarExpertUrl("tx", game.lastTxHash)}
                  target="_blank"
                  rel="noopener noreferrer"
                  style={{ color: "#ffc078", textShadow: "1px 1px 0 rgba(0,0,0,0.5)" }}
                >
                  {game.lastTxHash.slice(0, 8)}...{game.lastTxHash.slice(-8)}
                </a>
              </span>
            </div>
          )}
        </div>

        <div className="deco-cat fixed bottom-0 left-[5%] z-[5]" style={{ transform: 'translateY(15%)' }}>
          <PixelCat sprite={17} size={36} />
        </div>
        <div className="deco-cat fixed bottom-0 right-[5%] z-[5]" style={{ transform: 'translateY(10%)' }}>
          <PixelCat sprite={21} size={48} flipped />
        </div>
      </div>

      {/* Sticky bottom action bar for phones (#175). Hidden by CSS above the
          mobile breakpoint, where the full action panel is in play instead. */}
      <MobileActionBar
        visible={["preflop", "flop", "turn", "river"].includes(game.phase)}
        isMyTurn={isMyTurn}
        currentBet={displayCurrentBet}
        myBet={displayMyBet}
        myStack={displayMyStack}
        pot={game.pot}
        loading={loading}
        betAmount={betAmount}
        setBetAmount={setBetAmount}
        onAction={(action, amount) => {
          if (["bet", "raise", "call", "allin"].includes(action)) {
            void playSound("chip");
          }
          return handleAction(action, amount);
        }}
      />

      {/* Secondary panels mount only while open, which is when their
          lazily-loaded chunks are fetched (Issue #937). */}
      {gameboyOpen && (
        <LazyGameBoyModal
          open={gameboyOpen}
          onClose={() => setGameboyOpen(false)}
          onLogout={() => setWallet(null)}
        />
      )}

      {historyOpen && (
        <LazyHandHistoryPanel
          open={historyOpen}
          onClose={() => setHistoryOpen(false)}
          entries={historyEntries}
          onReplay={(entry) => setReplayEntry(entry)}
        />
      )}

      {/* Issue #160: proof explorer side panel (bottom sheet on mobile) */}
      {proofPanelOpen && (
      <LazyProofExplorerPanel
        open={proofPanelOpen}
        onClose={() => setProofPanelOpen(false)}
        data={{
          dealTxHash: game.proofTxHashes?.deal,
          revealTxHashes: {
            flop: game.proofTxHashes?.flop,
            turn: game.proofTxHashes?.turn,
            river: game.proofTxHashes?.river,
          },
          showdownTxHash: game.proofTxHashes?.showdown,
          proofSizes: game.proofSizes,
          dealPublicInputs: game.dealPublicInputs,
        }}
      />
      )}

      {userAddress && autoRebuyOpen && (
        <LazyAutoRebuySettings
          open={autoRebuyOpen}
          onClose={() => setAutoRebuyOpen(false)}
          tableId={tableId}
          address={userAddress}
        />
      )}

      {/* Issue #53 — collapsible multi-table overview */}
      <LazyTableMiniMap currentTableId={tableId} defaultCollapsed />

      {shortcutsOpen && (
        <div
          className="fixed inset-0 bg-black/60 flex items-center justify-center z-[1000] p-4"
          onClick={() => setShortcutsOpen(false)}
        >
          <div
            className="pixel-border max-w-sm w-full p-6 text-left relative"
            style={{ background: "#1a120c" }}
            onClick={(e) => e.stopPropagation()}
          >
            <button
              onClick={() => setShortcutsOpen(false)}
              className="absolute top-3 right-3 text-[12px]"
              style={{ background: "none", border: "none", color: "#f5e6c8", cursor: "pointer" }}
            >
              ✕
            </button>
            <h2 className="text-[11px] mb-4 text-[#f1c40f] text-center" style={{ fontFamily: "'Press Start 2P', monospace" }}>KEYBOARD SHORTCUTS</h2>
            <div className="mb-4 flex flex-col gap-2 text-[8px]" style={{ fontFamily: "'Press Start 2P', monospace" }}>
              <label className="flex items-center justify-between gap-2">
                <span>NAMEPLATES</span>
                <select
                  value={privacyMode}
                  onChange={(e) => {
                    const next = e.target.value as SeatPrivacyMode;
                    setPrivacyMode(next);
                    setSeatPrivacyMode(next);
                  }}
                  className="bg-[#2a1b12] text-[#f5e6c8] border border-[#6b4f12] px-1 py-1 text-[8px]"
                  aria-label="Seat nameplate privacy mode"
                >
                  <option value="alias">Alias</option>
                  <option value="address">Address</option>
                  <option value="anonymous">Anonymous</option>
                </select>
              </label>
              <div className="grid grid-cols-2 gap-1">
                {(["fold", "check", "bet", "raise", "allin"] as const).map((action) => (
                  <label key={action} className="flex items-center justify-between gap-1 text-[#bdc3c7]">
                    {action.toUpperCase()}
                    <input
                      value={shortcuts[action].toUpperCase()}
                      maxLength={1}
                      onChange={(e) => {
                        const key = e.target.value.slice(-1).toLowerCase();
                        if (!key) return;
                        const next = { ...shortcuts, [action]: key };
                        setShortcuts(next);
                        saveShortcuts(next);
                      }}
                      className="w-7 bg-[#2a1b12] text-center text-[#f1c40f] border border-[#6b4f12]"
                      aria-label={`${action} shortcut`}
                    />
                  </label>
                ))}
              </div>
              <button
                type="button"
                onClick={() => { setShortcuts({ ...DEFAULT_SHORTCUTS }); saveShortcuts(DEFAULT_SHORTCUTS); }}
                className="self-end text-[7px] text-[#bdc3c7] underline"
              >
                RESET SHORTCUTS
              </button>
            </div>
            <div className="flex flex-col gap-3 text-[8px] leading-relaxed" style={{ fontFamily: "'Press Start 2P', monospace" }}>
              <div className="flex justify-between border-b border-gray-800 pb-1">
                <span>[F]</span> <span style={{ color: "#bdc3c7" }}>Fold</span>
              </div>
              <div className="flex justify-between border-b border-gray-800 pb-1">
                <span>[C]</span> <span style={{ color: "#bdc3c7" }}>Check</span>
              </div>
              <div className="flex justify-between border-b border-gray-800 pb-1">
                <span>[B]</span> <span style={{ color: "#bdc3c7" }}>Bet / Call</span>
              </div>
              <div className="flex justify-between border-b border-gray-800 pb-1">
                <span>[R]</span> <span style={{ color: "#bdc3c7" }}>Raise</span>
              </div>
              <div className="flex justify-between border-b border-gray-800 pb-1">
                <span>[A]</span> <span style={{ color: "#bdc3c7" }}>All-in</span>
              </div>
              <div className="flex justify-between border-b border-gray-800 pb-1">
                <span>[1] - [5]</span> <span style={{ color: "#bdc3c7" }}>Quick Bet: 1/2, 2/3, 3/4, pot, 2x pot</span>
              </div>
              <div className="flex justify-between border-b border-gray-800 pb-1">
                <span>[?]</span> <span style={{ color: "#bdc3c7" }}>Toggle Help Overlay</span>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Emote Radial Menu Toggle Button */}
      <button
        type="button"
        onClick={() => setEmoteRadialOpen((prev) => !prev)}
        className="emote-toggle-btn pixel-btn pixel-btn-yellow text-[9px] fixed bottom-4 right-28 z-40 flex items-center gap-1"
        style={{ padding: "8px 12px" }}
        title="Open Emote Radial Menu"
      >
        <span>💬</span> EMOTE
      </button>

      {/* Emote Radial Menu */}
      {emoteRadialOpen && (
        <LazyEmoteRadialMenu
          isOpen={emoteRadialOpen}
          onClose={() => setEmoteRadialOpen(false)}
          onSelectEmote={(emoteText) => sendEmote(emoteText)}
        />
      )}

      {/* Chat Overlay Toggle Button */}
      <button
        onClick={() => {
          setChatOpen((prev) => !prev);
          setNewMessagesCount(0);
        }}
        className="chat-toggle-btn pixel-btn pixel-btn-blue text-[9px] fixed bottom-4 right-4 z-40"
        style={{ padding: "8px 12px" }}
      >
        CHAT {newMessagesCount > 0 ? `(${newMessagesCount})` : ""}
      </button>

      {/* Floating Chat Drawer */}
      {chatOpen && (
        <div
          className="chat-drawer pixel-border-thin fixed bottom-16 right-4 z-40 flex flex-col w-72 h-64 p-3 gap-2"
          style={{
            background: "rgba(20, 12, 8, 0.95)",
            borderColor: "var(--ui-border)",
          }}
        >
          <div className="flex justify-between items-center border-b border-gray-800 pb-1" style={{ fontFamily: "'Press Start 2P', monospace" }}>
            <span className="text-[9px] text-[#f1c40f]">TABLE CHAT</span>
            <button
              onClick={() => setChatOpen(false)}
              className="text-[9px] text-[#95a5a6]"
              style={{ background: "none", border: "none", cursor: "pointer" }}
            >
              [X]
            </button>
          </div>
          
          {/* Messages list */}
          <div
            ref={chatScrollRef}
            className="flex-1 overflow-y-auto flex flex-col gap-2 text-[8px] text-left p-1"
            style={{ scrollbarWidth: "thin", fontFamily: "'Press Start 2P', monospace", maxHeight: "140px" }}
          >
            {chatMessages.length === 0 ? (
              <div className="text-gray-600 text-center mt-8 italic" style={{ fontSize: "8px" }}>No messages yet.</div>
            ) : (
              // Rendered as React text nodes only — never dangerouslySetInnerHTML (#140).
              chatMessages.map((msg, idx) => (
                <div key={idx} className="leading-relaxed">
                  <span style={{ color: msg.senderColor }}>{msg.alias}: </span>
                  <span className="text-white">{msg.text}</span>
                </div>
              ))
            )}
          </div>
          
          {/* 6 Quick Emotes */}
          <div className="flex justify-between items-center gap-1 mt-1 border-t border-gray-900 pt-2">
            {EMOTES.map((emote, idx) => (
              <button
                key={idx}
                onClick={() => sendEmote(emote)}
                className="hover:scale-110 transition-transform p-1 text-[14px]"
                style={{ background: "none", border: "none", cursor: "pointer" }}
              >
                {emote}
              </button>
            ))}
          </div>
          
          {chatNotice && (
            <div className="text-[#ff6b6b] text-[7px]" role="status">
              {chatNotice}
            </div>
          )}

          {/* Input row */}
          <form onSubmit={sendChatMessage} className="flex gap-1 mt-1">
            <input
              type="text"
              value={chatInput}
              maxLength={CHAT_MAX_MESSAGE_LENGTH}
              onChange={(e) => setChatInput(e.target.value)}
              placeholder="Say something..."
              className="flex-1 px-2 py-1 text-[8px]"
            />
            <button
              type="submit"
              className="pixel-btn pixel-btn-green text-[8px]"
              style={{ padding: "4px 8px" }}
            >
              SEND
            </button>
          </form>
        </div>
      )}

      {/* Wallet Verification Mismatch/Spoof Warning Overlay */}
      {walletVerificationError && (
        <div
          className="fixed inset-0 bg-black/85 flex items-center justify-center z-[9999] p-4 backdrop-blur-sm"
          onClick={(e) => e.stopPropagation()}
        >
          <div
            className="max-w-md w-full pixel-border-thin p-6 text-center flex flex-col gap-4"
            style={{
              background: "rgba(20, 10, 10, 0.95)",
              borderColor: "#ff7675",
              color: "#ff7675",
              boxShadow: "0 0 25px rgba(255, 118, 117, 0.3)",
            }}
          >
            <h2
              className="text-[14px]"
              style={{
                fontFamily: "'Press Start 2P', monospace",
                textShadow: "2px 2px 0 #000",
              }}
            >
              ⚠️ SECURITY WARNING ⚠️
            </h2>
            <p
              className="text-[10px] leading-relaxed"
              style={{
                color: "#ff8c8a",
                fontFamily: "'Press Start 2P', monospace",
              }}
            >
              {walletVerificationError}
            </p>
            <div
              className="text-[9px] mt-2 p-3 bg-red-950/40 border border-red-500/20 text-left"
              style={{ color: "#fab1a0", fontFamily: "'Press Start 2P', monospace", lineHeight: "1.6" }}
            >
              TO RESOLVE THIS:
              <br />
              1. OPEN YOUR FREIGHTER EXTENSION.
              <br />
              2. SWAP BACK TO THE ACCOUNT FOR ADDRESS:
              <br />
              <span className="font-mono text-white select-all break-all block mt-2 text-[8px]">
                {wallet?.address}
              </span>
            </div>
          </div>
        </div>
      )}

      {/* Transaction Simulations */}
      {joinSimulation.showSimulation && joinSimulation.simulation && (
        <LazyTransactionSimulation
          simulation={joinSimulation.simulation}
          loading={joinSimulation.loading}
          buyInAmount={joinSimulation.params?.buyIn}
          onConfirm={() => {
            joinSimulation.confirmJoin();
          }}
          onCancel={() => {
            joinSimulation.cancelSimulation();
          }}
        />
      )}

      {actionSimulation.showSimulation && actionSimulation.simulation && pendingAction && (
        <LazyTransactionSimulation
          simulation={actionSimulation.simulation}
          loading={actionSimulation.loading}
          onConfirm={() => {
            actionSimulation.confirmAction(
              tableId, 
              pendingAction.action, 
              pendingAction.amount
            );
          }}
          onCancel={() => {
            actionSimulation.cancelSimulation();
          }}
        />
      )}

      {/* Issue #62: Hand replayer */}
      {replayEntry && (
        <LazyHandReplayer
          entry={replayEntry}
          onClose={() => setReplayEntry(null)}
        />
      )}

      {/* Issue #61: Tutorial overlay */}
      {tutorial.isOpen && (
      <LazyTutorialOverlay
        isOpen={tutorial.isOpen}
        currentStep={tutorial.currentStep}
        currentIndex={tutorial.currentIndex}
        totalSteps={tutorial.totalSteps}
        isLastStep={tutorial.isLastStep}
        isFirstStep={tutorial.isFirstStep}
        onClose={tutorial.close}
        onNext={tutorial.next}
        onPrev={tutorial.prev}
        onGoTo={tutorial.goTo}
      />
      )}
    </PixelWorld>
  );
}
