use soroban_sdk::{contracterror, contracttype, Address, BytesN, Env, Vec};

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum BettingStructure {
    NoLimit,
    PotLimit,
    FixedLimit(FixedLimitConfig),
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct FixedLimitConfig {
    pub small_bet: i128,
    pub big_bet: i128,
}

/// Per-street action time limits in seconds. Allows different time limits
/// for each betting street (e.g. shorter for preflop in turbo tables).
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreetTimeLimit {
    /// Time limit for preflop actions, in seconds.
    pub preflop_seconds: u64,
    /// Time limit for flop actions, in seconds.
    pub flop_seconds: u64,
    /// Time limit for turn actions, in seconds.
    pub turn_seconds: u64,
    /// Time limit for river actions, in seconds.
    pub river_seconds: u64,
}

/// Soroban-compatible optional wrapper for [`StreetTimeLimit`].
///
/// The Soroban SDK's `#[contracttype]` macro does not generate the
/// `From<T> for ScVal` trait impl needed by `Option<T>` in test mode,
/// so we wrap it in an explicit enum.
#[contracttype]
#[derive(Clone, Debug)]
pub enum OptionalStreetTimeLimit {
    None,
    Some(StreetTimeLimit),
}

impl OptionalStreetTimeLimit {
    pub fn is_none(&self) -> bool {
        matches!(self, OptionalStreetTimeLimit::None)
    }
    pub fn is_some(&self) -> bool {
        matches!(self, OptionalStreetTimeLimit::Some(_))
    }
    pub fn as_ref_inner(&self) -> Option<&StreetTimeLimit> {
        match self {
            OptionalStreetTimeLimit::Some(v) => Some(v),
            OptionalStreetTimeLimit::None => None,
        }
    }
}

impl From<Option<StreetTimeLimit>> for OptionalStreetTimeLimit {
    fn from(opt: Option<StreetTimeLimit>) -> Self {
        match opt {
            Some(v) => OptionalStreetTimeLimit::Some(v),
            None => OptionalStreetTimeLimit::None,
        }
    }
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct TableConfig {
    pub token: Address, // Payment token (e.g., USDC)
    pub min_buy_in: i128,
    pub max_buy_in: i128,
    pub betting_structure: BettingStructure,
    /// Blinds/ante structure for this table. A single-level schedule with
    /// `duration_seconds: 0` behaves as fixed blinds; multiple levels with
    /// nonzero `duration_seconds` produce an escalating (tournament-style)
    /// structure, optionally with an ante at any level.
    pub blinds_schedule: BlindsSchedule,
    /// Minimum seated players required to start a hand.
    pub min_players: u32,
    /// Maximum seated players allowed at the table. Capped at 6.
    pub max_players: u32,
    pub timeout_ledgers: u32, // Ledgers before timeout (~5 sec each)
    pub committee: Address,   // MPC committee address
    pub verifier: Address,    // ZK verifier contract address
    pub game_hub: Address,    // Game hub contract for start_game/end_game
    /// Rake taken from every pot, in basis points (100 = 1%). Capped at
    /// `MAX_RAKE_BPS` (500 = 5%); enforced on table creation.
    pub rake_bps: u32,
    /// How many times a seated player may top their stack up during one
    /// session at this table. `0` means unlimited. The counter resets when a
    /// player leaves and rejoins.
    pub max_rebuys: u32,
    /// Share of the total rake (in basis points) that is diverted into the
    /// bad-beat jackpot pool instead of going to the house. `0` disables the
    /// jackpot entirely.
    pub jackpot_rake_share_bps: u32,
    /// Minimum hand category required for a bad-beat qualifying hand
    /// (e.g. `7` = FourOfAKind).  Used alongside `min_bad_beat_rank` to
    /// compute the qualifying score threshold.
    pub min_bad_beat_category: u32,
    /// Minimum rank of the quad / trips / card required within the
    /// qualifying category (e.g. `12` = Ace).
    pub min_bad_beat_rank: u32,
    /// Per-street action time limits in seconds. Allows different time
    /// limits for each betting street (e.g. shorter for turbo tables).
    /// `None` falls back to the global `timeout_ledgers` converted to seconds.
    pub street_time_limit: OptionalStreetTimeLimit,
    /// Treasury contract address for sweeping uncollected/dead chips.
    /// When set, unclaimed chips from abandoned tables are transferred here
    /// after the dead chip timeout expires.
    pub treasury: Option<Address>,
    /// Ledgers after which uncollected chips in Settlement phase are considered
    /// "dead" and can be swept to the treasury. `0` disables dead chip sweeping.
    pub dead_chip_timeout_ledgers: u32,
    /// Ledgers after sweeping during which players can reclaim their swept chips
    /// by proving ownership (calling `reclaim_dead_chips` with a signed message).
    /// `0` disables reclaim period (chips are permanently transferred to treasury).
    pub reclaim_period_ledgers: u32,
    /// Maximum total token exposure the table may hold across all player stacks
    /// and the pot at any one time. Joins and rebuys that would push the aggregate
    /// above this ceiling are rejected with `ExposureCapExceeded`. `0` means
    /// unlimited (no cap). Can only be lowered below the current exposure for
    /// new entries — existing chips are unaffected (issue #902).
    pub max_exposure: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum AnteMode {
    None,
    /// Per-player ante: every seated player posts this amount.
    /// The amount can be fixed or computed as a percentage of the big blind.
    PerPlayer { amount: i128 },
    /// Big-blind ante: only the big blind posts a single ante for the table.
    /// The amount is charged to the big blind in addition to their blind.
    BigBlind { amount: i128 },
}

/// A single blinds/ante level in a table's schedule.
#[contracttype]
#[derive(Clone, Debug)]
pub struct BlindLevel {
    pub small_blind: i128,
    pub big_blind: i128,
    /// Ante collected from every seated player at the start of each hand
    /// while this level is active.
    pub ante: AnteMode,
    /// How long this level lasts once active, in seconds, before the
    /// schedule advances to the next level. Ignored on the final level
    /// (which lasts indefinitely once reached). `0` on a single-level
    /// schedule means the level never advances (fixed blinds).
    pub duration_seconds: u64,
    /// Optional break duration in seconds after this level expires, before
    /// the next level starts. During a break no hands are dealt; the
    /// coordinator must wait for the break to elapse before starting a new
    /// hand. `0` means no break. Break is only meaningful on non-final
    /// levels with a nonzero `duration_seconds`.
    pub break_seconds: u64,
}

/// Ordered blinds levels for a table. `levels[0]` is active from table
/// creation; the active level advances by wall-clock time as hands are
/// played (checked at the start of each new hand).
#[contracttype]
#[derive(Clone, Debug)]
pub struct BlindsSchedule {
    pub levels: Vec<BlindLevel>,
}

impl BlindsSchedule {
    /// A single-level, non-escalating schedule: fixed blinds, no ante.
    pub fn fixed(env: &Env, small_blind: i128, big_blind: i128) -> Self {
        let mut levels = Vec::new(env);
        levels.push_back(BlindLevel {
            small_blind,
            big_blind,
            ante: AnteMode::None,
            duration_seconds: 0,
            break_seconds: 0,
        });
        BlindsSchedule { levels }
    }
}

/// A player waiting for a seat to open at a full table. `buy_in` has
/// already been transferred into contract escrow at queue-join time, so no
/// further authorization is needed from the player when they're auto-seated.
#[contracttype]
#[derive(Clone, Debug)]
pub struct QueueEntry {
    pub player: Address,
    pub buy_in: i128,
}

/// A pending contract-wasm upgrade, committed to at `propose_upgrade` time
/// and only executable once `execute_after` has passed. `execute_upgrade`
/// always uses the hash stored here rather than one passed in again, so the
/// executed upgrade is guaranteed to match what was originally proposed.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct UpgradeProposal {
    pub new_wasm_hash: BytesN<32>,
    pub execute_after: u64, // ledger timestamp (seconds)
}

/// Record of the most recently *executed* upgrade for a table, kept so
/// `revert_last_upgrade` can fast-rollback without a new timelock if the
/// new code's error rate spikes post-rollout (issue #348 — see
/// docs/adr/ADR-006-canary-contract-upgrades.md).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct UpgradeRecord {
    /// Hash the contract was upgraded *from*. `None` when this is the
    /// first upgrade this mechanism has ever tracked for the table — its
    /// genesis wasm hash was never recorded on-chain, so there's nothing
    /// to revert to.
    pub previous_wasm_hash: Option<BytesN<32>>,
    pub new_wasm_hash: BytesN<32>,
    pub executed_at: u64, // ledger timestamp (seconds)
}

/// Position where a straddle is posted.
///
/// Mississippi straddle extends support so *any* position can straddle,
/// not just the classic BigBlind/UTG spots. See docs for live/dormant semantics.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum StraddlePosition {
    BigBlind,
    Utg,
    Button,
    /// Mississippi straddle — any seated player may post the straddle.
    /// When configured, the straddle seat is chosen dynamically via
    /// `post_mississippi_straddle` or defaults to the button if nobody volunteers.
    Mississippi,
    /// Any position (alias for Mississippi for API ergonomics).
    Any,
    /// Explicit seat index.
    Custom(u32),
}

/// Configuration for an optional straddle (2x or 3x big blind) that
/// can be posted before cards are dealt.
///
/// Extended (v2) with Mississippi support and config flags:
/// - `live_only`: when true the straddle is a live blind (straddler acts last preflop)
/// - `amount_cap`: maximum straddle amount (0 = no cap). If the computed amount
///   exceeds the cap, it is capped rather than reverting.
/// - `allow_reraise`: when false the straddler has no re-raise option (must check
///   if unraised).
#[contracttype]
#[derive(Clone, Debug)]
pub struct StraddleConfig {
    pub multiplier: u32, // 0 = disabled, 2 = 2x, 3 = 3x
    pub position: StraddlePosition,
    pub live_only: bool,
    pub amount_cap: i128,
    pub allow_reraise: bool,
}

impl StraddleConfig {
    pub fn new(
        multiplier: u32,
        position: StraddlePosition,
        live_only: bool,
        amount_cap: i128,
        allow_reraise: bool,
    ) -> Self {
        Self {
            multiplier,
            position,
            live_only,
            amount_cap,
            allow_reraise,
        }
    }

    /// Disabled.
    ///
    /// # Parameters
    ///
    /// # Returns
    /// - `Self`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn disabled() -> Self {
        Self {
            multiplier: 0,
            position: StraddlePosition::BigBlind,
            live_only: false,
            amount_cap: 0,
            allow_reraise: true,
        }
    }

    /// Effective straddle amount after applying the cap.
    pub fn effective_amount(&self, big_blind: i128, is_big_blind_straddle: bool) -> i128 {
        let raw = if is_big_blind_straddle {
            big_blind * (self.multiplier as i128 - 1).max(0)
        } else {
            big_blind * self.multiplier as i128
        };
        if self.amount_cap > 0 && raw > self.amount_cap {
            self.amount_cap
        } else {
            raw
        }
    }
}

/// Mississippi straddle pending entry — a player volunteers to straddle for the
/// next hand.
#[contracttype]
#[derive(Clone, Debug)]
pub struct MississippiStraddle {
    pub player: Address,
    pub seat: u32,
    pub amount: i128,
    pub live_only: bool,
    pub allow_reraise: bool,
}

/// Active straddle state for the current hand (includes live/re-raise flags).
#[contracttype]
#[derive(Clone, Debug)]
pub struct ActiveStraddle {
    pub seat: u32,
    pub amount: i128,
    pub live_only: bool,
    pub allow_reraise: bool,
    pub position: StraddlePosition,
}

impl StreetTimeLimit {
    /// Standard time limits: 30s preflop, 60s for other streets.
    pub fn standard() -> Self {
        StreetTimeLimit {
            preflop_seconds: 30,
            flop_seconds: 60,
            turn_seconds: 60,
            river_seconds: 60,
        }
    }

    /// Turbo time limits: 15s preflop, 20s for other streets.
    pub fn turbo() -> Self {
        StreetTimeLimit {
            preflop_seconds: 15,
            flop_seconds: 20,
            turn_seconds: 20,
            river_seconds: 20,
        }
    }

    /// Get the time limit for a given game phase.
    pub fn for_phase(&self, phase: &GamePhase) -> u64 {
        match phase {
            GamePhase::Preflop => self.preflop_seconds,
            GamePhase::Flop => self.flop_seconds,
            GamePhase::Turn => self.turn_seconds,
            GamePhase::River => self.river_seconds,
            _ => self.preflop_seconds,
        }
    }
}

/// A cryptographic commitment to a player's action, stored on-chain for
/// dispute resolution. The coordinator submits commitments; in case of
/// dispute, anyone can request the coordinator to reveal the action data,
/// which is verified against the stored commitment.
#[contracttype]
#[derive(Clone, Debug)]
pub struct ActionCommitment {
    /// The action the player took.
    pub action: Action,
    /// Amount for bet/raise actions.
    pub amount: i128,
    /// The seat of the player who took the action.
    pub seat: u32,
    /// The game phase when the action was taken.
    pub phase: GamePhase,
    /// Ledger timestamp when the commitment was stored.
    pub committed_at: u64,
    /// Whether this commitment has been revealed in a dispute.
    pub revealed: bool,
}

/// Aggregate hand type distribution statistics across all tables.
/// Used for proving randomness and fairness of the deal.
#[contracttype]
#[derive(Clone, Debug)]
pub struct HandTypeDistribution {
    /// Count of each hand type: [HighCard, OnePair, TwoPair, ThreeOfAKind,
    /// Straight, Flush, FullHouse, FourOfAKind, StraightFlush, RoyalFlush]
    pub counts: Vec<u64>,
    /// Total number of hands observed.
    pub total_hands: u64,
    /// Total number of showdown hands (non-fold).
    pub total_showdowns: u64,
}

impl HandTypeDistribution {
    /// New.
    ///
    /// # Parameters
    ///
    /// # Returns
    /// - `Self`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn new(env: &Env) -> Self {
        let counts = Vec::from_array(env, [0u64; 10]);
        HandTypeDistribution {
            counts,
            total_hands: 0,
            total_showdowns: 0,
        }
    }
}

/// Bookkeeping for per-table action commitments used in dispute resolution.
#[contracttype]
#[derive(Clone, Debug)]
pub struct ActionCommitmentMeta {
    /// Next action index for the current hand.
    pub next_index: u32,
    /// Number of commitments stored for the current hand.
    pub stored: u32,
}

#[contracterror]
#[repr(u32)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum PokerTableError {
    TableNotFound = 1,
    TableNotAcceptingPlayers = 2,
    TableFull = 3,
    InvalidBuyIn = 4,
    AlreadySeated = 5,
    PlayerNotAtTable = 6,
    CannotLeaveDuringActiveHand = 7,
    HandAlreadyInProgress = 8,
    NotEnoughPlayers = 9,
    InvalidPlayerIndex = 10,
    NotYourTurn = 11,
    PlayerAlreadyFolded = 12,
    PlayerAlreadyAllIn = 13,
    MustCallOrFold = 14,
    NothingToCall = 15,
    CannotBetWhenOutstandingBet = 16,
    BetTooSmall = 17,
    RaiseTooSmall = 18,
    NotEnoughChips = 19,
    NotInBettingPhase = 20,
    NotInDealingPhase = 21,
    NotInRevealPhase = 22,
    NotInShowdownPhase = 23,
    WrongCommitmentCount = 24,
    WrongCardCount = 25,
    NotAuthorizedCommittee = 26,
    DealProofVerificationFailed = 27,
    RevealProofVerificationFailed = 28,
    ShowdownProofVerificationFailed = 29,
    BoardNotComplete = 30,
    InvalidHoleCards = 31,
    TimeoutNotReached = 32,
    TimeoutNotApplicable = 33,
    HoleCardMismatch = 34,
    WinnerNotEligibleForPot = 35,
    RakeBpsExceedsMax = 36,
    InvalidPlayerCount = 37,
    CannotChangeMinPlayersMidHand = 38,
    ContractPaused = 39,
    ForceFoldNotAvailable = 40,
    TargetNotActive = 41,
    CannotRebuyDuringActiveHand = 42,
    RebuyLimitReached = 43,
    InvalidRebuyAmount = 44,
    NotInRitPhase = 45,
    RitAlreadyDecided = 46,
    NotHeadsUpAllIn = 47,
    RunItTwiceNotEnabled = 48,
    RitAlreadyActive = 49,
    BoardAlreadyRevealedForRun = 50,
    // Governance (Issue #504): timelock + multi-sig gated upgrades.
    NotAnUpgradeSigner = 51,
    NotEnoughUpgradeApprovals = 52,
    UpgradeTimelockPending = 53,
    NoPendingUpgrade = 54,
    InvalidGovernanceConfig = 55,
    UpgradeAlreadyApproved = 56,
    NotQueued = 57,
    QueueFull = 58,
    NoUpgradeProposal = 59,
    UpgradeDelayNotElapsed = 60,
    UpgradeDelayTooShort = 61,
    InvalidVarianceConfig = 62,
    TableClosureNotProposed = 63,
    TableClosureNoticeActive = 64,
    TableClosureNotReady = 65,
    TableClosureInProgress = 66,
    InvalidStraddleConfig = 67,
    EmergencyWithdrawalNotApplicable = 68,
    EmergencyTimelockActive = 69,
    AlreadyApprovedEmergencyWithdrawal = 70,
    ActionAlreadyCommitted = 71,
    ActionCommitmentNotFound = 72,
    InvalidActionReveal = 73,
    InvalidHandType = 74,
    /// Treasury contract not configured for this table.
    TreasuryNotConfigured = 75,
    /// Dead chip timeout not configured (dead_chip_timeout_ledgers is 0).
    DeadChipTimeoutNotConfigured = 76,
    /// Cannot sweep dead chips in current phase (only allowed in Settlement).
    DeadChipsNotSweepable = 77,
    /// Dead chip timeout not yet reached.
    DeadChipTimeoutNotReached = 78,
    /// Dead chips have already been swept for this table.
    DeadChipsAlreadySwept = 79,
    /// No dead chip sweep state found for this table.
    DeadChipsNotSwept = 80,
    /// Reclaim period not configured (reclaim_period_ledgers is 0).
    ReclaimPeriodNotConfigured = 81,
    /// Reclaim period has elapsed.
    ReclaimPeriodElapsed = 82,
    /// No dead chips to reclaim for this player.
    NoDeadChipsToReclaim = 83,
    /// Invalid signature provided for reclaim.
    InvalidSignature = 84,
    // --- Straddle extensions (Mississippi) ---
    StraddleNotAllowed = 85,
    StraddleCapExceeded = 86,
    MississippiStraddleAlreadyPosted = 87,
    NoMississippiStraddle = 88,
    // --- Time bank ---
    TimeBankNotConfigured = 89,
    TimeBankExhausted = 90,
    TimeBankAlreadyUsed = 91,
    InvalidTimeBankConfig = 92,
    NotYourTurnForTimeBank = 93,
    // --- RBAC ---
    RbacNotConfigured = 94,
    InsufficientPermission = 95,
    // --- Jackpot verifier ---
    JackpotProofInvalid = 96,
    JackpotNotEnabled = 97,
    JackpotAlreadyClaimed = 98,
    InvalidAction = 99,
    NoUpgradeToRevert = 100,
    RollbackWindowExpired = 101,
    // --- Betting structure errors ---
    ExceedsPotLimit = 102,
    InvalidFixedLimitBet = 103,
    InvalidAntePercentage = 104,
    // --- Jackpot ---
    JackpotNotConfigured = 105,
    BadBeatHandDataInvalid = 106,
    // --- Blinds / queue ---
    StaleActionSequence = 107,
    EmptyBlindsSchedule = 108,
    InvalidBlindLevel = 109,
    AlreadyQueued = 110,
    // --- Settlement dispute window ---
    DisputeWindowNotOpen = 111,
    DisputeWindowExpired = 112,
    SettlementAlreadyChallenged = 113,
    ChallengeNotFound = 114,
    ChallengeNotResolved = 115,
    InvalidEvidenceHash = 116,
    // --- Token allowlist ---
    TokenNotAllowlisted = 117,
    TokenAlreadyAllowlisted = 118,
    // --- Sunset ---
    /// The table has been sunset: it is frozen and takes no new deposits.
    TableSunset = 119,
    /// The table still holds player chips or a live hand, so it cannot be sunset yet.
    SunsetNotReady = 120,
    // --- Batched reads ---
    /// A batched read was given more table ids than `MAX_POSITIONS_BATCH`.
    BatchTooLarge = 121,
    // --- Versioned upgrades (Issue #111) ---
    /// A versioned upgrade must target a version newer than the active one.
    InvalidContractVersion = 122,
    // --- Seven-deuce bounty (#856) ---
    /// A bounty deposit must be positive.
    InvalidBountyAmount = 123,
    // --- Bomb pots (#857) ---
    /// A bomb-pot interval needs a positive ante.
    InvalidBombPotConfig = 124,
    // --- Rabbit hunt (#858) ---
    /// The current hand has not settled without a showdown, or its board is
    /// already complete.
    RabbitHuntNotAvailable = 125,
    /// Rabbit-hunt cards must be the next unused deck indices, in order.
    InvalidRabbitHuntIndices = 126,
    // --- Raise intent validation (#868) ---
    /// Legacy/ambiguous `Action::Raise` payload rejected at contract boundary.
    AmbiguousRaiseIntent = 127,
    /// Raise increment is non-positive or `RaiseTo` does not exceed `current_bet`.
    IllegalRaiseIncrement = 128,
    // --- Tournament color-up (#870) ---
    /// Color-up rule has non-positive denomination or invalid level index.
    InvalidColorUpConfig = 129,
    /// SAC token uses an unsupported decimal scale; amounts cannot be normalized safely.
    UnsupportedTokenScale = 130,
    /// A join or rebuy would push the table's aggregate exposure above its configured cap.
    ExposureCapExceeded = 131,
}

/// Point-in-time solvency report for a single table (issue #903).
///
/// `total_liability` is the sum of every seated player's stack, any chips
/// committed to the pot, the accumulated rake balance, and the jackpot pool.
/// `token_balance` is the actual on-chain token balance held by the contract.
/// The table is solvent when `token_balance >= total_liability`; a shortfall
/// indicates chips have been lost or were never escrowed correctly.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SolvencyReport {
    pub table_id: u32,
    /// Sum of all seated player stacks.
    pub total_stacks: i128,
    /// Chips currently in the pot (live hand only; 0 between hands).
    pub pot: i128,
    /// Accumulated house rake not yet withdrawn.
    pub rake_balance: i128,
    /// Bad-beat jackpot pool balance.
    pub jackpot_balance: i128,
    /// Total chips the contract must be able to cover (`total_stacks + pot + rake_balance + jackpot_balance`).
    pub total_liability: i128,
    /// Actual token balance held by the contract address.
    pub token_balance: i128,
    /// `true` when `token_balance >= total_liability`.
    pub solvent: bool,
}

/// A wallet's position at one table, as returned in bulk by
/// `get_player_positions` for multi-table dashboards.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerPosition {
    pub table_id: u32,
    /// The table exists. When false every other field is a default.
    pub exists: bool,
    /// The wallet holds a seat at the table. When false the chip and seat
    /// fields are zero, but `phase` / `hand_number` still describe the table.
    pub seated: bool,
    pub seat_index: u32,
    /// Chips behind, not in the pot.
    pub stack: i128,
    /// Chips this wallet has put in the pot this hand.
    pub committed: i128,
    /// Total buy-in including rebuys.
    pub total_buy_in: i128,
    /// Sitting out (not dealt in) this hand.
    pub sitting_out: bool,
    /// Asked to sit out the next big blind (#859).
    pub sit_out_next_bb: bool,
    pub phase: GamePhase,
    pub hand_number: u32,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct PlayerState {
    pub address: Address,
    pub stack: i128,
    pub bet_this_round: i128,
    /// Total chips this player has committed to the pot across every betting
    /// round of the current hand. Used to compute multi-way side pots, since a
    /// player can only win the chips they themselves have contributed to.
    pub committed: i128,
    pub folded: bool,
    pub all_in: bool,
    pub sitting_out: bool,
    pub seat_index: u32,
    /// Every chip this player has deposited at the table this session — the
    /// initial buy-in plus every rebuy. Used to compute session profit and to
    /// audit chip conservation independently of the current stack.
    pub total_buy_in: i128,
    /// Rebuys used this session, checked against `TableConfig::max_rebuys`.
    pub rebuy_count: u32,
    /// Last blind level this player posted when they were active. Used to
    /// detect missed blinds when a player sits out and returns. `None` means
    /// the player has never posted blinds at this table.
    pub last_blind_posted: Option<u32>,
    /// If true, this player owes a dead blind (missed blind payment) before
    /// being dealt in. Dead blinds go to the pot but don't count as committed.
    pub owes_dead_blind: bool,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum GamePhase {
    Waiting,      // Waiting for players
    WaitingForPlayers, // Alias for Waiting (legacy)
    Dealing,      // Committee is dealing
    Preflop,      // Betting round: preflop
    DealingFlop,  // Committee revealing flop
    Flop,         // Betting round: flop
    DealingTurn,  // Committee revealing turn
    Turn,         // Betting round: turn
    DealingRiver, // Committee revealing river
    River,        // Betting round: river
    Showdown,     // Revealing hands and determining winner
    Settlement,   // Pot distributed, ready for next hand
    Dispute,      // Something went wrong; funds frozen
    // Run-It-Twice phases
    AwaitingRunItTwice, // Waiting for all-in players to decide on RIT
    ShowdownRun1,       // First run's showdown
    ShowdownRun2,       // Second run's showdown
    RitSettlement,      // Pot split between two runs
}

#[contracttype]
#[derive(Clone, Debug)]
pub enum Action {
    Fold,
    Check,
    Call,
    Bet(i128),
    /// Legacy/ambiguous raise payload; rejected at the contract boundary (#868).
    Raise(i128),
    /// Raise to a target total street bet (#868).
    RaiseTo(i128),
    /// Raise by an explicit increment over the current highest bet (#868).
    RaiseBy(i128),
    AllIn,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct SidePot {
    pub amount: i128,
    pub eligible_players: Vec<u32>, // seat indices
}

/// State tracking for Run-It-Twice when two players are all-in heads-up.
/// RIT deals the remaining board twice and splits the pot based on wins.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct RitState {
    pub active: bool,
    /// Seat indices of the two all-in players who opted in
    pub player1_seat: u32,
    pub player2_seat: u32,
    pub player1_opted_in: bool,
    pub player2_opted_in: bool,
    /// Number of board cards already revealed before RIT was activated
    /// (0 = preflop, 3 = flop, 4 = turn)
    pub shared_board_count: u32,
    /// Which run we're currently dealing (0 = not started, 1 or 2)
    pub current_run: u32,
    /// Deck indices for Run 1's full 5-card board (shared + remaining)
    pub run1_board_indices: Vec<u32>,
    /// Deck indices for Run 2's full 5-card board (shared + run2 remaining)
    pub run2_board_indices: Vec<u32>,
    /// Winner seat for Run 1
    pub run1_winner: u32,
    /// Winner seat for Run 2
    pub run2_winner: u32,
}

/// Soroban-compatible optional wrapper for [`RitState`].
///
/// See [`OptionalStreetTimeLimit`] for rationale.
#[contracttype]
#[derive(Clone, Debug)]
pub enum OptionalRitState {
    None,
    Some(RitState),
}

impl OptionalRitState {
    pub fn is_none(&self) -> bool {
        matches!(self, OptionalRitState::None)
    }
    pub fn is_some(&self) -> bool {
        matches!(self, OptionalRitState::Some(_))
    }
    pub fn as_ref(&self) -> Option<&RitState> {
        match self {
            OptionalRitState::Some(v) => Some(v),
            OptionalRitState::None => None,
        }
    }
    pub fn clone_inner(&self) -> Option<RitState> {
        match self {
            OptionalRitState::Some(v) => Some(v.clone()),
            OptionalRitState::None => None,
        }
    }
    pub fn unwrap(self) -> RitState {
        match self {
            OptionalRitState::Some(v) => v,
            OptionalRitState::None => panic!("called unwrap on OptionalRitState::None"),
        }
    }
    pub fn map<F, U>(&self, f: F) -> Option<U>
    where
        F: FnOnce(&RitState) -> U,
    {
        match self {
            OptionalRitState::Some(v) => Some(f(v)),
            OptionalRitState::None => None,
        }
    }
}

/// The kind of a betting action, without its amount. Stored in hand history
/// where the chips moved are recorded separately in `ActionRecord::amount`.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum ActionKind {
    Fold,
    Check,
    Call,
    Bet,
    Raise,
    AllIn,
}

/// One entry of a hand's action summary.
#[contracttype]
#[derive(Clone, Debug)]
pub struct ActionRecord {
    pub seat: u32,
    /// Betting round the action was taken in.
    pub phase: GamePhase,
    pub kind: ActionKind,
    /// Chips this action added to the pot (0 for fold/check).
    pub amount: i128,
}

/// Chips credited to a single seat when a hand settled.
#[contracttype]
#[derive(Clone, Debug)]
pub struct Payout {
    pub seat: u32,
    pub address: Address,
    pub amount: i128,
}

/// Voluntary single-card reveal by a winning player after settlement (Issue #867).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ShownCardRecord {
    pub seat: u32,
    pub card_index: u32,
    pub card: u32,
}

/// An immutable record of one completed hand, retained in the table's circular
/// hand-history buffer.
#[contracttype]
#[derive(Clone, Debug)]
pub struct HandRecord {
    pub hand_number: u32,
    /// Seat-ordered addresses of the players dealt into the hand.
    pub players: Vec<Address>,
    /// Community cards as they stood when the hand ended (may be shorter than
    /// five if everyone folded before the river).
    pub board: Vec<u32>,
    /// Betting actions in the order they were taken, truncated at
    /// `history::MAX_ACTIONS_PER_HAND`.
    pub actions: Vec<ActionRecord>,
    /// How the pot was split, one entry per paid seat.
    pub payouts: Vec<Payout>,
    /// Pot size before rake was deducted.
    pub total_pot: i128,
    pub rake: i128,
    /// True when the hand ended by showdown, false when everyone else folded.
    pub showdown: bool,
    pub settled_ledger: u32,
}

/// Bookkeeping for a table's circular hand-history buffer.
#[contracttype]
#[derive(Clone, Debug)]
pub struct HandHistoryMeta {
    /// Slot the next archived hand will be written to.
    pub next_slot: u32,
    /// Records currently stored, saturating at the buffer capacity.
    pub stored: u32,
    /// Hands archived over the table's lifetime, including evicted ones.
    pub total_archived: u32,
}

/// A contract upgrade proposed through the governance path (Issue #504).
///
/// `addr(env)`s of the `signers` who already approved are appended by
/// `propose_upgrade`. The upgrade only executes once `approvals.len()` reaches
/// the configured threshold AND the current ledger is at least
/// `started_ledger + delay_ledgers` (the per-network timelock).
#[contracttype]
#[derive(Clone, Debug)]
pub struct PendingUpgrade {
    /// WASM hash the upgrade targets.
    pub wasm_hash: BytesN<32>,
    /// Signers who have approved so far (base64-encoded public keys).
    pub approvals: Vec<Address>,
    /// Ledger sequence the proposal was first opened on.
    pub started_ledger: u32,
}

/// Window during which the coordinator may route a table to either the old or
/// the new contract instance (Issue #111).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ContractMigrationWindow {
    pub from_version: u32,
    pub to_version: u32,
    pub started_at: u64,
    pub ends_at: u64,
}

/// Cumulative winner distribution used to detect unusually concentrated table
/// outcomes. Counts are indexed by seat.
#[contracttype]
#[derive(Clone, Debug)]
pub struct VarianceStats {
    pub hands: u32,
    pub winner_counts: Vec<u32>,
    pub variance_bps: u32,
}

/// Controls when concentrated outcomes receive extra jackpot funding.
#[contracttype]
#[derive(Clone, Debug)]
pub struct VarianceConfig {
    pub threshold_bps: u32,
    pub extra_jackpot_share_bps: u32,
}

/// Tracks the state of dead chip sweeping for a table.
#[contracttype]
#[derive(Clone, Debug)]
pub struct SweepState {
    /// Ledger sequence when the sweep was executed.
    pub swept_at_ledger: u32,
    /// Total amount swept to treasury.
    pub total_swept: i128,
    /// Per-player amounts that were swept (for reclaim verification).
    pub swept_amounts: Vec<(Address, i128)>,
}

/// Per-player time bank for difficult decisions.
///
/// Each player has a personal reservoir of extra seconds that replenishes
/// slowly and can be spent to extend the action deadline when they need more
/// time to think. Enforcement is done at the contract level via deadline checks.
#[contracttype]
#[derive(Clone, Debug)]
pub struct TimeBank {
    /// Seconds remaining in the player's time bank.
    pub remaining_seconds: u64,
    /// Ledger sequence when the bank was last replenished.
    pub last_replenish_ledger: u32,
    /// Number of times this player has dipped into the time bank this hand.
    pub extensions_used_this_hand: u32,
    /// Whether time bank was used for the current decision.
    pub active_extension: bool,
    /// How many seconds the current extension added.
    pub active_extension_seconds: u64,
}

/// Configuration for per-player time banks.
#[contracttype]
#[derive(Clone, Debug)]
pub struct TimeBankConfig {
    /// Initial time bank allocation when a player joins (seconds).
    pub initial_seconds: u64,
    /// Maximum time bank capacity (seconds).
    pub max_seconds: u64,
    /// Replenish rate: seconds added per hand completed.
    pub replenish_per_hand: u64,
    /// Replenish rate: seconds added per ledger (0 = no ledger-based replenish).
    pub replenish_per_ledger: u64,
    /// How many seconds a single extension grants.
    pub extension_seconds: u64,
    /// Maximum extensions a player may use per hand.
    pub max_extensions_per_hand: u32,
}

impl TimeBankConfig {
    /// Default config.
    ///
    /// # Parameters
    ///
    /// # Returns
    /// - `Self`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn default_config() -> Self {
        TimeBankConfig {
            initial_seconds: 60,
            max_seconds: 120,
            replenish_per_hand: 10,
            replenish_per_ledger: 0,
            extension_seconds: 30,
            max_extensions_per_hand: 2,
        }
    }
    /// Disabled.
    ///
    /// # Parameters
    ///
    /// # Returns
    /// - `Self`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn disabled() -> Self {
        TimeBankConfig {
            initial_seconds: 0,
            max_seconds: 0,
            replenish_per_hand: 0,
            replenish_per_ledger: 0,
            extension_seconds: 0,
            max_extensions_per_hand: 0,
        }
    }
    /// Is enabled.
    ///
    /// # Parameters
    ///
    /// # Returns
    /// - `bool`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn is_enabled(&self) -> bool {
        self.max_seconds > 0 && self.extension_seconds > 0
    }
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct TableClosureProposal {
    pub execute_after: u64,
}

/// Contract-wide aggregate counters (Issue #563).
///
/// Every field is a running counter kept up to date by the entrypoint that
/// changes it, so reading them is a single storage read regardless of how many
/// tables or hands the contract has served. See `docs/contract-metrics.md`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContractMetrics {
    /// Tables ever created.
    pub tables_created: u32,
    /// Settlements archived across all tables.
    pub hands_played: u64,
    /// Rake taken across all tables, including the jackpot share. Cumulative:
    /// withdrawing rake does not reduce it.
    pub total_rake: i128,
    /// Players currently seated across all tables (queued players excluded).
    pub active_seats: u32,
}

/// Running per-table totals behind [`TableMetrics`] (Issue #563).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TableTotals {
    pub hands_played: u64,
    pub total_rake: i128,
}

/// Aggregate view of one table (Issue #563).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TableMetrics {
    /// Settlements archived at this table.
    pub hands_played: u64,
    /// Rake taken at this table, including the jackpot share. Cumulative.
    pub total_rake: i128,
    /// Players currently seated at this table.
    pub active_seats: u32,
}

/// What a table's sunset swept and refunded (Issue #564).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SunsetRecord {
    /// Ledger sequence at which the table was frozen.
    pub sunset_at_ledger: u32,
    /// Accrued house rake paid to the table admin.
    pub rake_swept: i128,
    /// Jackpot pool balance paid to the table admin.
    pub jackpot_swept: i128,
    /// Escrowed queue buy-ins refunded to waiting players.
    pub queue_refunded: i128,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct TableState {
    pub id: u32,
    pub admin: Address,
    pub config: TableConfig,
    pub phase: GamePhase,
    pub players: Vec<PlayerState>,
    pub dealer_seat: u32,
    pub current_turn: u32,
    pub pot: i128,
    pub side_pots: Vec<SidePot>,
    pub deck_root: BytesN<32>,
    pub hand_commitments: Vec<BytesN<32>>,
    pub board_cards: Vec<u32>,   // Revealed community cards
    pub dealt_indices: Vec<u32>, // Deck indices already dealt
    pub hand_number: u32,
    pub last_action_ledger: u32, // For timeout calculation
    pub committee: Address,
    pub session_id: u32, // Game hub session ID for current hand
    /// Accumulated rake collected from settled hands, withdrawable by `admin`.
    pub rake_balance: i128,
    /// Accumulated bad-beat jackpot pool, fed by a share of each hand's rake.
    /// Paid out when a qualifying bad beat occurs at showdown.
    pub jackpot_balance: i128,
    /// Ledger sequence by which the current player must act. Any other seated
    /// player may call `force_fold` after this deadline is reached.
    pub action_deadline: u32,
    /// Betting actions taken so far in the current hand. Cleared when a hand
    /// starts and archived into the hand-history buffer when it settles.
    pub hand_actions: Vec<ActionRecord>,
    /// Run-It-Twice state when two players are all-in heads-up.
    pub rit_state: OptionalRitState,
    /// Size of the last bet or raise in the current betting round.
    /// The next raise must be at least this large (standard poker minimum-raise
    /// rule). Cleared to `big_blind` when a new betting round begins.
    pub last_raise_size: i128,
    /// Size of the previous increment that was large enough to constitute a
    /// full raise. A short all-in updates `last_raise_size` for bookkeeping but
    /// must not replace this value or reopen action for players who already acted.
    pub last_full_raise_size: i128,
    /// Bitmask of seats that have acted during the current betting round.
    pub acted_seats: u32,
    /// True when the latest raise was a full raise and action is reopened.
    pub action_reopened: bool,
    /// Big-blind option is pending preflop after a limped pot.
    pub bb_action_taken: bool,
    /// Index into `config.blinds_schedule.levels` of the currently active
    /// blinds level.
    pub current_blind_level: u32,
    /// Ledger timestamp (seconds) at which the current blind level began.
    pub level_started_at: u64,
    /// If the current level has a break, this is the timestamp (seconds) at
    /// which the break ends and the next level becomes active. `0` means no
    /// break is in progress.
    pub break_ends_at: u64,
    /// Ledger sequence when the table entered Settlement phase.
    /// Used to calculate dead chip timeout for uncollected pots.
    pub settlement_entered_ledger: u32,
}

#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Table(u32),
    Paused(u32), // per-table pause flag (legacy: full table pause)
    BettingPaused(u32), // per-table betting pause (blocks new betting actions)
    SettlementPaused(u32), // per-table settlement pause (blocks hand settlement)
    /// One archived hand: (table_id, circular buffer slot).
    HandRecord(u32, u32),
    /// Circular buffer bookkeeping for a table's hand history.
    HandHistoryMeta(u32),
    /// Tables a wallet is currently seated at, for multi-table clients.
    PlayerTables(Address),
    /// Upgrade-governance signer set (Issue #504).
    UpgradeSigners(u32),
    /// N-of-M upgrade threshold (Issue #504).
    UpgradeThreshold(u32),
    /// Timelock delay in ledgers before an approved upgrade may execute (Issue #504).
    UpgradeDelay(u32),
    /// Open upgrade proposal (Issue #504).
    PendingUpgrade(u32),
    /// Most recent on-chain chip-dumping evidence report (Issue #506).
    ChipDumpingReport(u32),
    /// Per-player per-table monotonically increasing action sequence counter.
    /// Used to reject stale or replayed betting actions.
    PlayerActionCounter(u32, Address),
    Queue(u32), // waiting-list queue for a full table
    UpgradeProposal(u32),
    /// The most recently *executed* upgrade for a table (issue #348).
    LastUpgrade(u32),
    /// Per-table outcome distribution and variance state.
    VarianceStats(u32),
    /// Per-table variance-triggered jackpot funding configuration.
    VarianceConfig(u32),
    /// Pending forced closure notice for a table.
    TableClosure(u32),
    /// Per-table straddle configuration.
    StraddleConfig(u32),
    /// Seat index of the player who posted a straddle for the current hand.
    ActiveStraddleSeat(u32),
    /// Addresses of players who approved emergency withdrawal for a table.
    EmergencyApprovals(u32),
    /// Action commitment for dispute resolution: (table_id, hand_number, action_index).
    ActionCommitment(u32, u32, u32),
    /// Bookkeeping for action commitments per table.
    ActionCommitmentMeta(u32),
    /// Aggregate hand type distribution statistics (global).
    HandTypeDistribution,
    /// Dead chip sweep state: (table_id) -> SweepState
    DeadChipSweep(u32),
    /// Per-player time bank: (table_id, player) -> TimeBank
    TimeBank(u32, Address),
    /// Time bank config per table: (table_id) -> TimeBankConfig
    TimeBankConfig(u32),
    /// Mississippi straddle pending: (table_id) -> MississippiStraddle
    MississippiPending(u32),
    /// Extended active straddle state including live/re-raise flags
    ActiveStraddleState(u32),
    /// RBAC: per-table auth manager override (instance storage mirror)
    AuthManager(u32),
    /// RBAC: role assignment audit log position
    RbacAudit(u32),
    /// Jackpot verifier contract per table
    JackpotVerifier(u32),
    /// Jackpot claim history: (table_id, hand_number) -> Address claimant
    JackpotClaim(u32, u32),
    /// Commit-reveal scheme: action hash commitment: (table_id, hand_number, seat) -> hash
    ActionCommitmentHash(u32, u32, u32),
    /// Commit-reveal scheme: nonce hash: (table_id, hand_number, seat) -> nonce hash
    ActionCommitmentNonce(u32, u32, u32),
    /// Current configuration version for a table (Issue #553).
    ConfigVersion(u32),
    /// Configuration change log: (table_id, version) -> ConfigChangeEvent (Issue #553).
    ConfigChangeLog(u32, u32),
    /// Contract-wide aggregate counters for dashboards (Issue #563).
    ContractMetrics,
    /// Per-table hand and rake totals for dashboards (Issue #563).
    TableMetrics(u32),
    /// Sunset record for a table: present once the table is frozen (Issue #564).
    TableSunset(u32),
    /// Number of entries in a table's rake history (Issue #559).
    RakeHistoryLen(u32),
    /// Rake history entry: (table_id, index) -> RakeChange (Issue #559).
    RakeHistory(u32, u32),
    /// Deployed contract schema version for a table (Issue #111).
    ContractVersion(u32),
    /// Activated version details for a table (Issue #111).
    ContractVersionRecord(u32),
    /// Target version recorded when a versioned upgrade is proposed (Issue #111).
    PendingContractVersion(u32),
    /// Version before the most recent executed upgrade, used for rollback (Issue #111).
    ContractVersionBeforeUpgrade(u32),
    /// Details of the version active before the most recent executed upgrade (Issue #111).
    ContractVersionRecordPrev(u32),
    /// Active dual-version routing window for a table (Issue #111).
    ContractMigration(u32),
    /// Outstanding payout deficit after a SAC transfer is blocked or clawed back (#900).
    SettlementDeficit(u32),
    /// Internal claimable balance for a player after a blocked SAC transfer (#900).
    ClaimableBalance(u32, Address),
    /// Unclaimed seven-deuce bounty, escrowed outside the pot (#856).
    SevenDeuceBounty(u32),
    /// Bomb-pot `(interval, ante)`: every `interval`-th hand is a bomb pot (#857).
    BombPotConfig(u32),
    /// Rabbit-hunt progress `(hand_number, cards_revealed)` for a table (#858).
    RabbitHunt(u32),
    /// Players who asked to sit out the next big blind (#859). A listed player
    /// who is also `sitting_out` is sitting that hand out.
    SitOutNextBb(u32),
    /// `(hand_number, seat)` of the last bet or raise on the river (#866).
    LastAggressor(u32),
    /// Per-table tournament color-up schedule (#870).
    ColorUpSchedule(u32),
}

/// Deterministic odd-chip assignment policy for tournament color-ups (#870).
///
/// Every seated player keeps `floor(stack / denomination) * denomination`.
/// Fractional remainders (`stack % denomination`) are pooled, converted into
/// `total_remainder / denomination` whole chips of `denomination`, and awarded
/// one chip at a time in the order selected below. Any sub-denomination
/// residual (`total_remainder % denomination`) is awarded to the first
/// eligible seat in that same order so total chips in play are conserved
/// exactly (`sum(after) == sum(before)`).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum ColorUpRounding {
    /// Highest fractional remainder first; ties broken clockwise from the button.
    HighestRemainderClockwise,
    /// Strictly clockwise starting from the first seat left of the button
    /// among players who had a nonzero remainder.
    ClockwiseFromButton,
}

/// Color-up rule triggered when `current_blind_level` reaches `level_index` (#870).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ColorUpRule {
    /// Blind level index (in `BlindsSchedule::levels`, > 0) at which this color-up fires.
    pub level_index: u32,
    /// Target minimum chip denomination (> 0) to round stacks to.
    pub denomination: i128,
    /// Deterministic odd-chip assignment policy.
    pub rounding: ColorUpRounding,
}

/// Ordered list of color-up rules for a tournament table (#870).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ColorUpSchedule {
    pub rules: Vec<ColorUpRule>,
}

/// Stable format version emitted by `export_table_state`.
pub const TABLE_EXPORT_VERSION: u32 = 1;

#[contracttype]
#[derive(Clone, Debug)]
pub struct ExportSeat {
    pub seat_index: u32,
    pub address: Address,
    pub stack: i128,
    pub bet_this_round: i128,
    pub committed: i128,
    pub folded: bool,
    pub all_in: bool,
    pub sitting_out: bool,
}

/// Versioned full-table snapshot for replay tools (#570).
///
/// Field set is frozen at `version == TABLE_EXPORT_VERSION`: stacks,
/// seats, phase, button (`dealer_seat`) and config. Consumers (e.g. the
/// hand replayer) must reject unknown `version` values.
#[contracttype]
#[derive(Clone, Debug)]
pub struct TableExportV1 {
    pub version: u32,
    pub table_id: u32,
    pub phase: GamePhase,
    pub dealer_seat: u32,
    pub current_turn: u32,
    pub hand_number: u32,
    pub pot: i128,
    pub seats: Vec<ExportSeat>,
    pub board_cards: Vec<u32>,
    pub config: TableConfig,
}
use soroban_sdk::{contracterror, contracttype, Address, BytesN, Env, Vec};

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum BettingStructure {
    NoLimit,
    PotLimit,
    FixedLimit(FixedLimitConfig),
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct FixedLimitConfig {
    pub small_bet: i128,
    pub big_bet: i128,
}

/// Per-street action time limits in seconds. Allows different time limits
/// for each betting street (e.g. shorter for preflop in turbo tables).
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreetTimeLimit {
    /// Time limit for preflop actions, in seconds.
    pub preflop_seconds: u64,
    /// Time limit for flop actions, in seconds.
    pub flop_seconds: u64,
    /// Time limit for turn actions, in seconds.
    pub turn_seconds: u64,
    /// Time limit for river actions, in seconds.
    pub river_seconds: u64,
}

/// Soroban-compatible optional wrapper for [`StreetTimeLimit`].
///
/// The Soroban SDK's `#[contracttype]` macro does not generate the
/// `From<T> for ScVal` trait impl needed by `Option<T>` in test mode,
/// so we wrap it in an explicit enum.
#[contracttype]
#[derive(Clone, Debug)]
pub enum OptionalStreetTimeLimit {
    None,
    Some(StreetTimeLimit),
}

impl OptionalStreetTimeLimit {
    pub fn is_none(&self) -> bool {
        matches!(self, OptionalStreetTimeLimit::None)
    }
    pub fn is_some(&self) -> bool {
        matches!(self, OptionalStreetTimeLimit::Some(_))
    }
    pub fn as_ref_inner(&self) -> Option<&StreetTimeLimit> {
        match self {
            OptionalStreetTimeLimit::Some(v) => Some(v),
            OptionalStreetTimeLimit::None => None,
        }
    }
}

impl From<Option<StreetTimeLimit>> for OptionalStreetTimeLimit {
    fn from(opt: Option<StreetTimeLimit>) -> Self {
        match opt {
            Some(v) => OptionalStreetTimeLimit::Some(v),
            None => OptionalStreetTimeLimit::None,
        }
    }
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct TableConfig {
    pub token: Address, // Payment token (e.g., USDC)
    pub min_buy_in: i128,
    pub max_buy_in: i128,
    pub betting_structure: BettingStructure,
    /// Blinds/ante structure for this table. A single-level schedule with
    /// `duration_seconds: 0` behaves as fixed blinds; multiple levels with
    /// nonzero `duration_seconds` produce an escalating (tournament-style)
    /// structure, optionally with an ante at any level.
    pub blinds_schedule: BlindsSchedule,
    /// Minimum seated players required to start a hand.
    pub min_players: u32,
    /// Maximum seated players allowed at the table. Capped at 6.
    pub max_players: u32,
    pub timeout_ledgers: u32, // Ledgers before timeout (~5 sec each)
    pub committee: Address,   // MPC committee address
    pub verifier: Address,    // ZK verifier contract address
    pub game_hub: Address,    // Game hub contract for start_game/end_game
    /// Rake taken from every pot, in basis points (100 = 1%). Capped at
    /// `MAX_RAKE_BPS` (500 = 5%); enforced on table creation.
    pub rake_bps: u32,
    /// How many times a seated player may top their stack up during one
    /// session at this table. `0` means unlimited. The counter resets when a
    /// player leaves and rejoins.
    pub max_rebuys: u32,
    /// Share of the total rake (in basis points) that is diverted into the
    /// bad-beat jackpot pool instead of going to the house. `0` disables the
    /// jackpot entirely.
    pub jackpot_rake_share_bps: u32,
    /// Minimum hand category required for a bad-beat qualifying hand
    /// (e.g. `7` = FourOfAKind).  Used alongside `min_bad_beat_rank` to
    /// compute the qualifying score threshold.
    pub min_bad_beat_category: u32,
    /// Minimum rank of the quad / trips / card required within the
    /// qualifying category (e.g. `12` = Ace).
    pub min_bad_beat_rank: u32,
    /// Per-street action time limits in seconds. Allows different time
    /// limits for each betting street (e.g. shorter for turbo tables).
    /// `None` falls back to the global `timeout_ledgers` converted to seconds.
    pub street_time_limit: OptionalStreetTimeLimit,
    /// Treasury contract address for sweeping uncollected/dead chips.
    /// When set, unclaimed chips from abandoned tables are transferred here
    /// after the dead chip timeout expires.
    pub treasury: Option<Address>,
    /// Ledgers after which uncollected chips in Settlement phase are considered
    /// "dead" and can be swept to the treasury. `0` disables dead chip sweeping.
    pub dead_chip_timeout_ledgers: u32,
    /// Ledgers after sweeping during which players can reclaim their swept chips
    /// by proving ownership (calling `reclaim_dead_chips` with a signed message).
    /// `0` disables reclaim period (chips are permanently transferred to treasury).
    pub reclaim_period_ledgers: u32,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum AnteMode {
    Fixed(i128),
    Percentage(u32), // percentage of big blind
    None,
}

/// A single blinds/ante level in a table's schedule.
#[contracttype]
#[derive(Clone, Debug)]
pub struct BlindLevel {
    pub small_blind: i128,
    pub big_blind: i128,
    /// Ante collected from every seated player at the start of each hand
    /// while this level is active.
    pub ante: AnteMode,
    /// How long this level lasts once active, in seconds, before the
    /// schedule advances to the next level. Ignored on the final level
    /// (which lasts indefinitely once reached). `0` on a single-level
    /// schedule means the level never advances (fixed blinds).
    pub duration_seconds: u64,
    /// Optional break duration in seconds after this level expires, before
    /// the next level starts. During a break no hands are dealt; the
    /// coordinator must wait for the break to elapse before starting a new
    /// hand. `0` means no break. Break is only meaningful on non-final
    /// levels with a nonzero `duration_seconds`.
    pub break_seconds: u64,
}

/// Ordered blinds levels for a table. `levels[0]` is active from table
/// creation; the active level advances by wall-clock time as hands are
/// played (checked at the start of each new hand).
#[contracttype]
#[derive(Clone, Debug)]
pub struct BlindsSchedule {
    pub levels: Vec<BlindLevel>,
}

impl BlindsSchedule {
    /// A single-level, non-escalating schedule: fixed blinds, no ante.
    pub fn fixed(env: &Env, small_blind: i128, big_blind: i128) -> Self {
        let mut levels = Vec::new(env);
        levels.push_back(BlindLevel {
            small_blind,
            big_blind,
            ante: AnteMode::None,
            duration_seconds: 0,
            break_seconds: 0,
        });
        BlindsSchedule { levels }
    }
}

/// A player waiting for a seat to open at a full table. `buy_in` has
/// already been transferred into contract escrow at queue-join time, so no
/// further authorization is needed from the player when they're auto-seated.
#[contracttype]
#[derive(Clone, Debug)]
pub struct QueueEntry {
    pub player: Address,
    pub buy_in: i128,
}

/// A pending contract-wasm upgrade, committed to at `propose_upgrade` time
/// and only executable once `execute_after` has passed. `execute_upgrade`
/// always uses the hash stored here rather than one passed in again, so the
/// executed upgrade is guaranteed to match what was originally proposed.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct UpgradeProposal {
    pub new_wasm_hash: BytesN<32>,
    pub execute_after: u64, // ledger timestamp (seconds)
}

/// Record of the most recently *executed* upgrade for a table, kept so
/// `revert_last_upgrade` can fast-rollback without a new timelock if the
/// new code's error rate spikes post-rollout (issue #348 — see
/// docs/adr/ADR-006-canary-contract-upgrades.md).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct UpgradeRecord {
    /// Hash the contract was upgraded *from*. `None` when this is the
    /// first upgrade this mechanism has ever tracked for the table — its
    /// genesis wasm hash was never recorded on-chain, so there's nothing
    /// to revert to.
    pub previous_wasm_hash: Option<BytesN<32>>,
    pub new_wasm_hash: BytesN<32>,
    pub executed_at: u64, // ledger timestamp (seconds)
}

/// Position where a straddle is posted.
///
/// Mississippi straddle extends support so *any* position can straddle,
/// not just the classic BigBlind/UTG spots. See docs for live/dormant semantics.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum StraddlePosition {
    BigBlind,
    Utg,
    Button,
    /// Mississippi straddle — any seated player may post the straddle.
    /// When configured, the straddle seat is chosen dynamically via
    /// `post_mississippi_straddle` or defaults to the button if nobody volunteers.
    Mississippi,
    /// Any position (alias for Mississippi for API ergonomics).
    Any,
    /// Explicit seat index.
    Custom(u32),
}

/// Configuration for an optional straddle (2x or 3x big blind) that
/// can be posted before cards are dealt.
///
/// Extended (v2) with Mississippi support and config flags:
/// - `live_only`: when true the straddle is a live blind (straddler acts last preflop)
/// - `amount_cap`: maximum straddle amount (0 = no cap). If the computed amount
///   exceeds the cap, it is capped rather than reverting.
/// - `allow_reraise`: when false the straddler has no re-raise option (must check
///   if unraised).
#[contracttype]
#[derive(Clone, Debug)]
pub struct StraddleConfig {
    pub multiplier: u32, // 0 = disabled, 2 = 2x, 3 = 3x
    pub position: StraddlePosition,
    pub live_only: bool,
    pub amount_cap: i128,
    pub allow_reraise: bool,
}

impl StraddleConfig {
    pub fn new(
        multiplier: u32,
        position: StraddlePosition,
        live_only: bool,
        amount_cap: i128,
        allow_reraise: bool,
    ) -> Self {
        Self {
            multiplier,
            position,
            live_only,
            amount_cap,
            allow_reraise,
        }
    }

    /// Disabled.
    ///
    /// # Parameters
    ///
    /// # Returns
    /// - `Self`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn disabled() -> Self {
        Self {
            multiplier: 0,
            position: StraddlePosition::BigBlind,
            live_only: false,
            amount_cap: 0,
            allow_reraise: true,
        }
    }

    /// Effective straddle amount after applying the cap.
    pub fn effective_amount(&self, big_blind: i128, is_big_blind_straddle: bool) -> i128 {
        let raw = if is_big_blind_straddle {
            big_blind * (self.multiplier as i128 - 1).max(0)
        } else {
            big_blind * self.multiplier as i128
        };
        if self.amount_cap > 0 && raw > self.amount_cap {
            self.amount_cap
        } else {
            raw
        }
    }
}

/// Mississippi straddle pending entry — a player volunteers to straddle for the
/// next hand.
#[contracttype]
#[derive(Clone, Debug)]
pub struct MississippiStraddle {
    pub player: Address,
    pub seat: u32,
    pub amount: i128,
    pub live_only: bool,
    pub allow_reraise: bool,
}

/// Active straddle state for the current hand (includes live/re-raise flags).
#[contracttype]
#[derive(Clone, Debug)]
pub struct ActiveStraddle {
    pub seat: u32,
    pub amount: i128,
    pub live_only: bool,
    pub allow_reraise: bool,
    pub position: StraddlePosition,
}

impl StreetTimeLimit {
    /// Standard time limits: 30s preflop, 60s for other streets.
    pub fn standard() -> Self {
        StreetTimeLimit {
            preflop_seconds: 30,
            flop_seconds: 60,
            turn_seconds: 60,
            river_seconds: 60,
        }
    }

    /// Turbo time limits: 15s preflop, 20s for other streets.
    pub fn turbo() -> Self {
        StreetTimeLimit {
            preflop_seconds: 15,
            flop_seconds: 20,
            turn_seconds: 20,
            river_seconds: 20,
        }
    }

    /// Get the time limit for a given game phase.
    pub fn for_phase(&self, phase: &GamePhase) -> u64 {
        match phase {
            GamePhase::Preflop => self.preflop_seconds,
            GamePhase::Flop => self.flop_seconds,
            GamePhase::Turn => self.turn_seconds,
            GamePhase::River => self.river_seconds,
            _ => self.preflop_seconds,
        }
    }
}

/// A cryptographic commitment to a player's action, stored on-chain for
/// dispute resolution. The coordinator submits commitments; in case of
/// dispute, anyone can request the coordinator to reveal the action data,
/// which is verified against the stored commitment.
#[contracttype]
#[derive(Clone, Debug)]
pub struct ActionCommitment {
    /// The action the player took.
    pub action: Action,
    /// Amount for bet/raise actions.
    pub amount: i128,
    /// The seat of the player who took the action.
    pub seat: u32,
    /// The game phase when the action was taken.
    pub phase: GamePhase,
    /// Ledger timestamp when the commitment was stored.
    pub committed_at: u64,
    /// Whether this commitment has been revealed in a dispute.
    pub revealed: bool,
}

/// Aggregate hand type distribution statistics across all tables.
/// Used for proving randomness and fairness of the deal.
#[contracttype]
#[derive(Clone, Debug)]
pub struct HandTypeDistribution {
    /// Count of each hand type: [HighCard, OnePair, TwoPair, ThreeOfAKind,
    /// Straight, Flush, FullHouse, FourOfAKind, StraightFlush, RoyalFlush]
    pub counts: Vec<u64>,
    /// Total number of hands observed.
    pub total_hands: u64,
    /// Total number of showdown hands (non-fold).
    pub total_showdowns: u64,
}

impl HandTypeDistribution {
    /// New.
    ///
    /// # Parameters
    ///
    /// # Returns
    /// - `Self`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn new(env: &Env) -> Self {
        let counts = Vec::from_array(env, [0u64; 10]);
        HandTypeDistribution {
            counts,
            total_hands: 0,
            total_showdowns: 0,
        }
    }
}

/// Bookkeeping for per-table action commitments used in dispute resolution.
#[contracttype]
#[derive(Clone, Debug)]
pub struct ActionCommitmentMeta {
    /// Next action index for the current hand.
    pub next_index: u32,
    /// Number of commitments stored for the current hand.
    pub stored: u32,
}

#[contracterror]
#[repr(u32)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum PokerTableError {
    TableNotFound = 1,
    TableNotAcceptingPlayers = 2,
    TableFull = 3,
    InvalidBuyIn = 4,
    AlreadySeated = 5,
    PlayerNotAtTable = 6,
    CannotLeaveDuringActiveHand = 7,
    HandAlreadyInProgress = 8,
    NotEnoughPlayers = 9,
    InvalidPlayerIndex = 10,
    NotYourTurn = 11,
    PlayerAlreadyFolded = 12,
    PlayerAlreadyAllIn = 13,
    MustCallOrFold = 14,
    NothingToCall = 15,
    CannotBetWhenOutstandingBet = 16,
    BetTooSmall = 17,
    RaiseTooSmall = 18,
    NotEnoughChips = 19,
    NotInBettingPhase = 20,
    NotInDealingPhase = 21,
    NotInRevealPhase = 22,
    NotInShowdownPhase = 23,
    WrongCommitmentCount = 24,
    WrongCardCount = 25,
    NotAuthorizedCommittee = 26,
    DealProofVerificationFailed = 27,
    RevealProofVerificationFailed = 28,
    ShowdownProofVerificationFailed = 29,
    BoardNotComplete = 30,
    InvalidHoleCards = 31,
    TimeoutNotReached = 32,
    TimeoutNotApplicable = 33,
    HoleCardMismatch = 34,
    WinnerNotEligibleForPot = 35,
    RakeBpsExceedsMax = 36,
    InvalidPlayerCount = 37,
    CannotChangeMinPlayersMidHand = 38,
    ContractPaused = 39,
    ForceFoldNotAvailable = 40,
    TargetNotActive = 41,
    CannotRebuyDuringActiveHand = 42,
    RebuyLimitReached = 43,
    InvalidRebuyAmount = 44,
    NotInRitPhase = 45,
    RitAlreadyDecided = 46,
    NotHeadsUpAllIn = 47,
    RunItTwiceNotEnabled = 48,
    RitAlreadyActive = 49,
    BoardAlreadyRevealedForRun = 50,
    // Governance (Issue #504): timelock + multi-sig gated upgrades.
    NotAnUpgradeSigner = 51,
    NotEnoughUpgradeApprovals = 52,
    UpgradeTimelockPending = 53,
    NoPendingUpgrade = 54,
    InvalidGovernanceConfig = 55,
    UpgradeAlreadyApproved = 56,
    NotQueued = 57,
    QueueFull = 58,
    NoUpgradeProposal = 59,
    UpgradeDelayNotElapsed = 60,
    UpgradeDelayTooShort = 61,
    InvalidVarianceConfig = 62,
    TableClosureNotProposed = 63,
    TableClosureNoticeActive = 64,
    TableClosureNotReady = 65,
    TableClosureInProgress = 66,
    InvalidStraddleConfig = 67,
    EmergencyWithdrawalNotApplicable = 68,
    EmergencyTimelockActive = 69,
    AlreadyApprovedEmergencyWithdrawal = 70,
    ActionAlreadyCommitted = 71,
    ActionCommitmentNotFound = 72,
    InvalidActionReveal = 73,
    InvalidHandType = 74,
    /// Treasury contract not configured for this table.
    TreasuryNotConfigured = 75,
    /// Dead chip timeout not configured (dead_chip_timeout_ledgers is 0).
    DeadChipTimeoutNotConfigured = 76,
    /// Cannot sweep dead chips in current phase (only allowed in Settlement).
    DeadChipsNotSweepable = 77,
    /// Dead chip timeout not yet reached.
    DeadChipTimeoutNotReached = 78,
    /// Dead chips have already been swept for this table.
    DeadChipsAlreadySwept = 79,
    /// No dead chip sweep state found for this table.
    DeadChipsNotSwept = 80,
    /// Reclaim period not configured (reclaim_period_ledgers is 0).
    ReclaimPeriodNotConfigured = 81,
    /// Reclaim period has elapsed.
    ReclaimPeriodElapsed = 82,
    /// No dead chips to reclaim for this player.
    NoDeadChipsToReclaim = 83,
    /// Invalid signature provided for reclaim.
    InvalidSignature = 84,
    // --- Straddle extensions (Mississippi) ---
    StraddleNotAllowed = 85,
    StraddleCapExceeded = 86,
    MississippiStraddleAlreadyPosted = 87,
    NoMississippiStraddle = 88,
    // --- Time bank ---
    TimeBankNotConfigured = 89,
    TimeBankExhausted = 90,
    TimeBankAlreadyUsed = 91,
    InvalidTimeBankConfig = 92,
    NotYourTurnForTimeBank = 93,
    // --- RBAC ---
    RbacNotConfigured = 94,
    InsufficientPermission = 95,
    // --- Jackpot verifier ---
    JackpotProofInvalid = 96,
    JackpotNotEnabled = 97,
    JackpotAlreadyClaimed = 98,
    InvalidAction = 99,
    NoUpgradeToRevert = 100,
    RollbackWindowExpired = 101,
    // --- Betting structure errors ---
    ExceedsPotLimit = 102,
    InvalidFixedLimitBet = 103,
    InvalidAntePercentage = 104,
    // --- Jackpot ---
    JackpotNotConfigured = 105,
    BadBeatHandDataInvalid = 106,
    // --- Blinds / queue ---
    StaleActionSequence = 107,
    EmptyBlindsSchedule = 108,
    InvalidBlindLevel = 109,
    AlreadyQueued = 110,
    // --- Settlement dispute window ---
    DisputeWindowNotOpen = 111,
    DisputeWindowExpired = 112,
    SettlementAlreadyChallenged = 113,
    ChallengeNotFound = 114,
    ChallengeNotResolved = 115,
    InvalidEvidenceHash = 116,
    // --- Token allowlist ---
    TokenNotAllowlisted = 117,
    TokenAlreadyAllowlisted = 118,
    // --- Sunset ---
    /// The table has been sunset: it is frozen and takes no new deposits.
    TableSunset = 119,
    /// The table still holds player chips or a live hand, so it cannot be sunset yet.
    SunsetNotReady = 120,
    // --- Batched reads ---
    /// A batched read was given more table ids than `MAX_POSITIONS_BATCH`.
    BatchTooLarge = 121,
    // --- Versioned upgrades (Issue #111) ---
    /// A versioned upgrade must target a version newer than the active one.
    InvalidContractVersion = 122,
    // --- Seven-deuce bounty (#856) ---
    /// A bounty deposit must be positive.
    InvalidBountyAmount = 123,
    // --- Bomb pots (#857) ---
    /// A bomb-pot interval needs a positive ante.
    InvalidBombPotConfig = 124,
    // --- Rabbit hunt (#858) ---
    /// The current hand has not settled without a showdown, or its board is
    /// already complete.
    RabbitHuntNotAvailable = 125,
    /// Rabbit-hunt cards must be the next unused deck indices, in order.
    InvalidRabbitHuntIndices = 126,
    // --- Raise intent validation (#868) ---
    /// Legacy/ambiguous `Action::Raise` payload rejected at contract boundary.
    AmbiguousRaiseIntent = 127,
    /// Raise increment is non-positive or `RaiseTo` does not exceed `current_bet`.
    IllegalRaiseIncrement = 128,
    // --- Tournament color-up (#870) ---
    /// Color-up rule has non-positive denomination or invalid level index.
    InvalidColorUpConfig = 129,
    /// SAC token uses an unsupported decimal scale; amounts cannot be normalized safely.
    UnsupportedTokenScale = 130,
    /// Buy-in or rebuy is below the table's minimum (20 big blinds by default).
    /// Read the bound through `get_min_buy_in`.
    BuyInBelowMinimum = 131,
    /// The creator already has the maximum number of open tables.
    TableCreationLimitReached = 132,
    /// The creator has hit the table-creation rate limit for this window.
    TableCreationRateLimited = 133,
    /// Residual balances could not be swept on closure.
    ResidualNotSwept = 134,
}

/// A wallet's position at one table, as returned in bulk by
/// `get_player_positions` for multi-table dashboards.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerPosition {
    pub table_id: u32,
    /// The table exists. When false every other field is a default.
    pub exists: bool,
    /// The wallet holds a seat at the table. When false the chip and seat
    /// fields are zero, but `phase` / `hand_number` still describe the table.
    pub seated: bool,
    pub seat_index: u32,
    /// Chips behind, not in the pot.
    pub stack: i128,
    /// Chips this wallet has put in the pot this hand.
    pub committed: i128,
    /// Total buy-in including rebuys.
    pub total_buy_in: i128,
    /// Sitting out (not dealt in) this hand.
    pub sitting_out: bool,
    /// Asked to sit out the next big blind (#859).
    pub sit_out_next_bb: bool,
    /// Ledger at or after which this seat may be dealt in (#921). A seat is
    /// held out of the deal until its join cooldown elapses; `0` means the
    /// seat is eligible now. Predictable, so clients can show a countdown.
    pub eligible_ledger: u32,
    pub phase: GamePhase,
    pub hand_number: u32,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct PlayerState {
    pub address: Address,
    pub stack: i128,
    pub bet_this_round: i128,
    /// Total chips this player has committed to the pot across every betting
    /// round of the current hand. Used to compute multi-way side pots, since a
    /// player can only win the chips they themselves have contributed to.
    pub committed: i128,
    pub folded: bool,
    pub all_in: bool,
    pub sitting_out: bool,
    pub seat_index: u32,
    /// Every chip this player has deposited at the table this session — the
    /// initial buy-in plus every rebuy. Used to compute session profit and to
    /// audit chip conservation independently of the current stack.
    pub total_buy_in: i128,
    /// Rebuys used this session, checked against `TableConfig::max_rebuys`.
    pub rebuy_count: u32,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum GamePhase {
    Waiting,           // Waiting for players
    WaitingForPlayers, // Alias for Waiting (legacy)
    Dealing,           // Committee is dealing
    Preflop,           // Betting round: preflop
    DealingFlop,       // Committee revealing flop
    Flop,              // Betting round: flop
    DealingTurn,       // Committee revealing turn
    Turn,              // Betting round: turn
    DealingRiver,      // Committee revealing river
    River,             // Betting round: river
    Showdown,          // Revealing hands and determining winner
    Settlement,        // Pot distributed, ready for next hand
    Dispute,           // Something went wrong; funds frozen
    // Run-It-Twice phases
    AwaitingRunItTwice, // Waiting for all-in players to decide on RIT
    ShowdownRun1,       // First run's showdown
    ShowdownRun2,       // Second run's showdown
    RitSettlement,      // Pot split between two runs
}

#[contracttype]
#[derive(Clone, Debug)]
pub enum Action {
    Fold,
    Check,
    Call,
    Bet(i128),
    /// Legacy/ambiguous raise payload; rejected at the contract boundary (#868).
    Raise(i128),
    /// Raise to a target total street bet (#868).
    RaiseTo(i128),
    /// Raise by an explicit increment over the current highest bet (#868).
    RaiseBy(i128),
    AllIn,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct SidePot {
    pub amount: i128,
    pub eligible_players: Vec<u32>, // seat indices
}

/// State tracking for Run-It-Twice when two players are all-in heads-up.
/// RIT deals the remaining board twice and splits the pot based on wins.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct RitState {
    pub active: bool,
    /// Seat indices of the two all-in players who opted in
    pub player1_seat: u32,
    pub player2_seat: u32,
    pub player1_opted_in: bool,
    pub player2_opted_in: bool,
    /// Number of board cards already revealed before RIT was activated
    /// (0 = preflop, 3 = flop, 4 = turn)
    pub shared_board_count: u32,
    /// Which run we're currently dealing (0 = not started, 1 or 2)
    pub current_run: u32,
    /// Deck indices for Run 1's full 5-card board (shared + remaining)
    pub run1_board_indices: Vec<u32>,
    /// Deck indices for Run 2's full 5-card board (shared + run2 remaining)
    pub run2_board_indices: Vec<u32>,
    /// Winner seat for Run 1
    pub run1_winner: u32,
    /// Winner seat for Run 2
    pub run2_winner: u32,
}

/// Soroban-compatible optional wrapper for [`RitState`].
///
/// See [`OptionalStreetTimeLimit`] for rationale.
#[contracttype]
#[derive(Clone, Debug)]
pub enum OptionalRitState {
    None,
    Some(RitState),
}

impl OptionalRitState {
    pub fn is_none(&self) -> bool {
        matches!(self, OptionalRitState::None)
    }
    pub fn is_some(&self) -> bool {
        matches!(self, OptionalRitState::Some(_))
    }
    pub fn as_ref(&self) -> Option<&RitState> {
        match self {
            OptionalRitState::Some(v) => Some(v),
            OptionalRitState::None => None,
        }
    }
    pub fn clone_inner(&self) -> Option<RitState> {
        match self {
            OptionalRitState::Some(v) => Some(v.clone()),
            OptionalRitState::None => None,
        }
    }
    pub fn unwrap(self) -> RitState {
        match self {
            OptionalRitState::Some(v) => v,
            OptionalRitState::None => panic!("called unwrap on OptionalRitState::None"),
        }
    }
    pub fn map<F, U>(&self, f: F) -> Option<U>
    where
        F: FnOnce(&RitState) -> U,
    {
        match self {
            OptionalRitState::Some(v) => Some(f(v)),
            OptionalRitState::None => None,
        }
    }
}

/// The kind of a betting action, without its amount. Stored in hand history
/// where the chips moved are recorded separately in `ActionRecord::amount`.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum ActionKind {
    Fold,
    Check,
    Call,
    Bet,
    Raise,
    AllIn,
}

/// One entry of a hand's action summary.
#[contracttype]
#[derive(Clone, Debug)]
pub struct ActionRecord {
    pub seat: u32,
    /// Betting round the action was taken in.
    pub phase: GamePhase,
    pub kind: ActionKind,
    /// Chips this action added to the pot (0 for fold/check).
    pub amount: i128,
}

/// Chips credited to a single seat when a hand settled.
#[contracttype]
#[derive(Clone, Debug)]
pub struct Payout {
    pub seat: u32,
    pub address: Address,
    pub amount: i128,
}

/// Voluntary single-card reveal by a winning player after settlement (Issue #867).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ShownCardRecord {
    pub seat: u32,
    pub card_index: u32,
    pub card: u32,
}

/// An immutable record of one completed hand, retained in the table's circular
/// hand-history buffer.
#[contracttype]
#[derive(Clone, Debug)]
pub struct HandRecord {
    pub hand_number: u32,
    /// Seat-ordered addresses of the players dealt into the hand.
    pub players: Vec<Address>,
    /// Community cards as they stood when the hand ended (may be shorter than
    /// five if everyone folded before the river).
    pub board: Vec<u32>,
    /// Betting actions in the order they were taken, truncated at
    /// `history::MAX_ACTIONS_PER_HAND`.
    pub actions: Vec<ActionRecord>,
    /// How the pot was split, one entry per paid seat.
    pub payouts: Vec<Payout>,
    /// Pot size before rake was deducted.
    pub total_pot: i128,
    pub rake: i128,
    /// True when the hand ended by showdown, false when everyone else folded.
    pub showdown: bool,
    pub settled_ledger: u32,
}

/// Bookkeeping for a table's circular hand-history buffer.
#[contracttype]
#[derive(Clone, Debug)]
pub struct HandHistoryMeta {
    /// Slot the next archived hand will be written to.
    pub next_slot: u32,
    /// Records currently stored, saturating at the buffer capacity.
    pub stored: u32,
    /// Hands archived over the table's lifetime, including evicted ones.
    pub total_archived: u32,
    /// Rolling hash chain over every archived hand (#920). Each settled hand
    /// folds its digest into the previous root, so a commitment to this root
    /// pins the exact hand sequence that produced it. All-zero before any hand.
    pub root: BytesN<32>,
    /// Hand number of the most recently archived hand (#920). `0` when the
    /// table has not archived a hand yet.
    pub latest_hand_number: u32,
}

/// A contract upgrade proposed through the governance path (Issue #504).
///
/// `addr(env)`s of the `signers` who already approved are appended by
/// `propose_upgrade`. The upgrade only executes once `approvals.len()` reaches
/// the configured threshold AND the current ledger is at least
/// `started_ledger + delay_ledgers` (the per-network timelock).
#[contracttype]
#[derive(Clone, Debug)]
pub struct PendingUpgrade {
    /// WASM hash the upgrade targets.
    pub wasm_hash: BytesN<32>,
    /// Signers who have approved so far (base64-encoded public keys).
    pub approvals: Vec<Address>,
    /// Ledger sequence the proposal was first opened on.
    pub started_ledger: u32,
}

/// Window during which the coordinator may route a table to either the old or
/// the new contract instance (Issue #111).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ContractMigrationWindow {
    pub from_version: u32,
    pub to_version: u32,
    pub started_at: u64,
    pub ends_at: u64,
}

/// Cumulative winner distribution used to detect unusually concentrated table
/// outcomes. Counts are indexed by seat.
#[contracttype]
#[derive(Clone, Debug)]
pub struct VarianceStats {
    pub hands: u32,
    pub winner_counts: Vec<u32>,
    pub variance_bps: u32,
}

/// Controls when concentrated outcomes receive extra jackpot funding.
#[contracttype]
#[derive(Clone, Debug)]
pub struct VarianceConfig {
    pub threshold_bps: u32,
    pub extra_jackpot_share_bps: u32,
}

/// Tracks the state of dead chip sweeping for a table.
#[contracttype]
#[derive(Clone, Debug)]
pub struct SweepState {
    /// Ledger sequence when the sweep was executed.
    pub swept_at_ledger: u32,
    /// Total amount swept to treasury.
    pub total_swept: i128,
    /// Per-player amounts that were swept (for reclaim verification).
    pub swept_amounts: Vec<(Address, i128)>,
}

/// Per-player time bank for difficult decisions.
///
/// Each player has a personal reservoir of extra seconds that replenishes
/// slowly and can be spent to extend the action deadline when they need more
/// time to think. Enforcement is done at the contract level via deadline checks.
#[contracttype]
#[derive(Clone, Debug)]
pub struct TimeBank {
    /// Seconds remaining in the player's time bank.
    pub remaining_seconds: u64,
    /// Ledger sequence when the bank was last replenished.
    pub last_replenish_ledger: u32,
    /// Number of times this player has dipped into the time bank this hand.
    pub extensions_used_this_hand: u32,
    /// Whether time bank was used for the current decision.
    pub active_extension: bool,
    /// How many seconds the current extension added.
    pub active_extension_seconds: u64,
}

/// Configuration for per-player time banks.
#[contracttype]
#[derive(Clone, Debug)]
pub struct TimeBankConfig {
    /// Initial time bank allocation when a player joins (seconds).
    pub initial_seconds: u64,
    /// Maximum time bank capacity (seconds).
    pub max_seconds: u64,
    /// Replenish rate: seconds added per hand completed.
    pub replenish_per_hand: u64,
    /// Replenish rate: seconds added per ledger (0 = no ledger-based replenish).
    pub replenish_per_ledger: u64,
    /// How many seconds a single extension grants.
    pub extension_seconds: u64,
    /// Maximum extensions a player may use per hand.
    pub max_extensions_per_hand: u32,
}

impl TimeBankConfig {
    /// Default config.
    ///
    /// # Parameters
    ///
    /// # Returns
    /// - `Self`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn default_config() -> Self {
        TimeBankConfig {
            initial_seconds: 60,
            max_seconds: 120,
            replenish_per_hand: 10,
            replenish_per_ledger: 0,
            extension_seconds: 30,
            max_extensions_per_hand: 2,
        }
    }
    /// Disabled.
    ///
    /// # Parameters
    ///
    /// # Returns
    /// - `Self`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn disabled() -> Self {
        TimeBankConfig {
            initial_seconds: 0,
            max_seconds: 0,
            replenish_per_hand: 0,
            replenish_per_ledger: 0,
            extension_seconds: 0,
            max_extensions_per_hand: 0,
        }
    }
    /// Is enabled.
    ///
    /// # Parameters
    ///
    /// # Returns
    /// - `bool`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn is_enabled(&self) -> bool {
        self.max_seconds > 0 && self.extension_seconds > 0
    }
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct TableClosureProposal {
    pub execute_after: u64,
}

/// Contract-wide aggregate counters (Issue #563).
///
/// Every field is a running counter kept up to date by the entrypoint that
/// changes it, so reading them is a single storage read regardless of how many
/// tables or hands the contract has served. See `docs/contract-metrics.md`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContractMetrics {
    /// Tables ever created.
    pub tables_created: u32,
    /// Settlements archived across all tables.
    pub hands_played: u64,
    /// Rake taken across all tables, including the jackpot share. Cumulative:
    /// withdrawing rake does not reduce it.
    pub total_rake: i128,
    /// Players currently seated across all tables (queued players excluded).
    pub active_seats: u32,
}

/// Running per-table totals behind [`TableMetrics`] (Issue #563).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TableTotals {
    pub hands_played: u64,
    pub total_rake: i128,
}

/// Aggregate view of one table (Issue #563).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TableMetrics {
    /// Settlements archived at this table.
    pub hands_played: u64,
    /// Rake taken at this table, including the jackpot share. Cumulative.
    pub total_rake: i128,
    /// Players currently seated at this table.
    pub active_seats: u32,
}

/// What a table's sunset swept and refunded (Issue #564).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SunsetRecord {
    /// Ledger sequence at which the table was frozen.
    pub sunset_at_ledger: u32,
    /// Accrued house rake paid to the table admin.
    pub rake_swept: i128,
    /// Jackpot pool balance paid to the table admin.
    pub jackpot_swept: i128,
    /// Escrowed queue buy-ins refunded to waiting players.
    pub queue_refunded: i128,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct TableState {
    pub id: u32,
    pub admin: Address,
    pub config: TableConfig,
    pub phase: GamePhase,
    pub players: Vec<PlayerState>,
    pub dealer_seat: u32,
    pub current_turn: u32,
    pub pot: i128,
    pub side_pots: Vec<SidePot>,
    pub deck_root: BytesN<32>,
    pub hand_commitments: Vec<BytesN<32>>,
    pub board_cards: Vec<u32>,   // Revealed community cards
    pub dealt_indices: Vec<u32>, // Deck indices already dealt
    pub hand_number: u32,
    pub last_action_ledger: u32, // For timeout calculation
    pub committee: Address,
    pub session_id: u32, // Game hub session ID for current hand
    /// Accumulated rake collected from settled hands, withdrawable by `admin`.
    pub rake_balance: i128,
    /// Accumulated bad-beat jackpot pool, fed by a share of each hand's rake.
    /// Paid out when a qualifying bad beat occurs at showdown.
    pub jackpot_balance: i128,
    /// Ledger sequence by which the current player must act. Any other seated
    /// player may call `force_fold` after this deadline is reached.
    pub action_deadline: u32,
    /// Betting actions taken so far in the current hand. Cleared when a hand
    /// starts and archived into the hand-history buffer when it settles.
    pub hand_actions: Vec<ActionRecord>,
    /// Run-It-Twice state when two players are all-in heads-up.
    pub rit_state: OptionalRitState,
    /// Size of the last bet or raise in the current betting round.
    /// The next raise must be at least this large (standard poker minimum-raise
    /// rule). Cleared to `big_blind` when a new betting round begins.
    pub last_raise_size: i128,
    /// Size of the previous increment that was large enough to constitute a
    /// full raise. A short all-in updates `last_raise_size` for bookkeeping but
    /// must not replace this value or reopen action for players who already acted.
    pub last_full_raise_size: i128,
    /// Bitmask of seats that have acted during the current betting round.
    pub acted_seats: u32,
    /// True when the latest raise was a full raise and action is reopened.
    pub action_reopened: bool,
    /// Big-blind option is pending preflop after a limped pot.
    pub bb_action_taken: bool,
    /// Index into `config.blinds_schedule.levels` of the currently active
    /// blinds level.
    pub current_blind_level: u32,
    /// Ledger timestamp (seconds) at which the current blind level began.
    pub level_started_at: u64,
    /// If the current level has a break, this is the timestamp (seconds) at
    /// which the break ends and the next level becomes active. `0` means no
    /// break is in progress.
    pub break_ends_at: u64,
    /// Ledger sequence when the table entered Settlement phase.
    /// Used to calculate dead chip timeout for uncollected pots.
    pub settlement_entered_ledger: u32,
}

#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Table(u32),
    Paused(u32),           // per-table pause flag (legacy: full table pause)
    BettingPaused(u32),    // per-table betting pause (blocks new betting actions)
    SettlementPaused(u32), // per-table settlement pause (blocks hand settlement)
    /// One archived hand: (table_id, circular buffer slot).
    HandRecord(u32, u32),
    /// Circular buffer bookkeeping for a table's hand history.
    HandHistoryMeta(u32),
    /// Tables a wallet is currently seated at, for multi-table clients.
    PlayerTables(Address),
    /// Upgrade-governance signer set (Issue #504).
    UpgradeSigners(u32),
    /// N-of-M upgrade threshold (Issue #504).
    UpgradeThreshold(u32),
    /// Timelock delay in ledgers before an approved upgrade may execute (Issue #504).
    UpgradeDelay(u32),
    /// Open upgrade proposal (Issue #504).
    PendingUpgrade(u32),
    /// Most recent on-chain chip-dumping evidence report (Issue #506).
    ChipDumpingReport(u32),
    /// Per-player per-table monotonically increasing action sequence counter.
    /// Used to reject stale or replayed betting actions.
    PlayerActionCounter(u32, Address),
    Queue(u32), // waiting-list queue for a full table
    UpgradeProposal(u32),
    /// The most recently *executed* upgrade for a table (issue #348).
    LastUpgrade(u32),
    /// Per-table outcome distribution and variance state.
    VarianceStats(u32),
    /// Per-table variance-triggered jackpot funding configuration.
    VarianceConfig(u32),
    /// Pending forced closure notice for a table.
    TableClosure(u32),
    /// Per-table straddle configuration.
    StraddleConfig(u32),
    /// Seat index of the player who posted a straddle for the current hand.
    ActiveStraddleSeat(u32),
    /// Addresses of players who approved emergency withdrawal for a table.
    EmergencyApprovals(u32),
    /// Action commitment for dispute resolution: (table_id, hand_number, action_index).
    ActionCommitment(u32, u32, u32),
    /// Bookkeeping for action commitments per table.
    ActionCommitmentMeta(u32),
    /// Aggregate hand type distribution statistics (global).
    HandTypeDistribution,
    /// Dead chip sweep state: (table_id) -> SweepState
    DeadChipSweep(u32),
    /// Per-player time bank: (table_id, player) -> TimeBank
    TimeBank(u32, Address),
    /// Time bank config per table: (table_id) -> TimeBankConfig
    TimeBankConfig(u32),
    /// Mississippi straddle pending: (table_id) -> MississippiStraddle
    MississippiPending(u32),
    /// Extended active straddle state including live/re-raise flags
    ActiveStraddleState(u32),
    /// RBAC: per-table auth manager override (instance storage mirror)
    AuthManager(u32),
    /// RBAC: role assignment audit log position
    RbacAudit(u32),
    /// Jackpot verifier contract per table
    JackpotVerifier(u32),
    /// Jackpot claim history: (table_id, hand_number) -> Address claimant
    JackpotClaim(u32, u32),
    /// Commit-reveal scheme: action hash commitment: (table_id, hand_number, seat) -> hash
    ActionCommitmentHash(u32, u32, u32),
    /// Commit-reveal scheme: nonce hash: (table_id, hand_number, seat) -> nonce hash
    ActionCommitmentNonce(u32, u32, u32),
    /// Current configuration version for a table (Issue #553).
    ConfigVersion(u32),
    /// Configuration change log: (table_id, version) -> ConfigChangeEvent (Issue #553).
    ConfigChangeLog(u32, u32),
    /// Contract-wide aggregate counters for dashboards (Issue #563).
    ContractMetrics,
    /// Per-table hand and rake totals for dashboards (Issue #563).
    TableMetrics(u32),
    /// Sunset record for a table: present once the table is frozen (Issue #564).
    TableSunset(u32),
    /// Number of entries in a table's rake history (Issue #559).
    RakeHistoryLen(u32),
    /// Rake history entry: (table_id, index) -> RakeChange (Issue #559).
    RakeHistory(u32, u32),
    /// Deployed contract schema version for a table (Issue #111).
    ContractVersion(u32),
    /// Activated version details for a table (Issue #111).
    ContractVersionRecord(u32),
    /// Target version recorded when a versioned upgrade is proposed (Issue #111).
    PendingContractVersion(u32),
    /// Version before the most recent executed upgrade, used for rollback (Issue #111).
    ContractVersionBeforeUpgrade(u32),
    /// Details of the version active before the most recent executed upgrade (Issue #111).
    ContractVersionRecordPrev(u32),
    /// Active dual-version routing window for a table (Issue #111).
    ContractMigration(u32),
    /// Outstanding payout deficit after a SAC transfer is blocked or clawed back (#900).
    SettlementDeficit(u32),
    /// Internal claimable balance for a player after a blocked SAC transfer (#900).
    ClaimableBalance(u32, Address),
    /// Unclaimed seven-deuce bounty, escrowed outside the pot (#856).
    SevenDeuceBounty(u32),
    /// Bomb-pot `(interval, ante)`: every `interval`-th hand is a bomb pot (#857).
    BombPotConfig(u32),
    /// Rabbit-hunt progress `(hand_number, cards_revealed)` for a table (#858).
    RabbitHunt(u32),
    /// Players who asked to sit out the next big blind (#859). A listed player
    /// who is also `sitting_out` is sitting that hand out.
    SitOutNextBb(u32),
    /// Snapshot of jackpot configuration captured at hand start (#912).
    HandJackpotSnapshot(u32),
    /// Total pending pull-payment withdrawals reserved per token asset (#913).
    PendingWithdrawals(Address),
    /// `(hand_number, seat)` of the last bet or raise on the river (#866).
    LastAggressor(u32),
    /// Per-table tournament color-up schedule (#870).
    ColorUpSchedule(u32),
    /// Per-table join cooldown in ledgers (#921). A seat younger than this is
    /// not dealt into a hand until the cooldown elapses.
    JoinCooldown(u32),
    /// Ledger sequence at which a seat was taken (#921):
    /// (table_id, player).
    JoinLedger(u32, Address),
}

/// Deterministic odd-chip assignment policy for tournament color-ups (#870).
///
/// Every seated player keeps `floor(stack / denomination) * denomination`.
/// Fractional remainders (`stack % denomination`) are pooled, converted into
/// `total_remainder / denomination` whole chips of `denomination`, and awarded
/// one chip at a time in the order selected below. Any sub-denomination
/// residual (`total_remainder % denomination`) is awarded to the first
/// eligible seat in that same order so total chips in play are conserved
/// exactly (`sum(after) == sum(before)`).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum ColorUpRounding {
    /// Highest fractional remainder first; ties broken clockwise from the button.
    HighestRemainderClockwise,
    /// Strictly clockwise starting from the first seat left of the button
    /// among players who had a nonzero remainder.
    ClockwiseFromButton,
}

/// Color-up rule triggered when `current_blind_level` reaches `level_index` (#870).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ColorUpRule {
    /// Blind level index (in `BlindsSchedule::levels`, > 0) at which this color-up fires.
    pub level_index: u32,
    /// Target minimum chip denomination (> 0) to round stacks to.
    pub denomination: i128,
    /// Deterministic odd-chip assignment policy.
    pub rounding: ColorUpRounding,
}

/// Ordered list of color-up rules for a tournament table (#870).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ColorUpSchedule {
    pub rules: Vec<ColorUpRule>,
}

/// Stable format version emitted by `export_table_state`.
pub const TABLE_EXPORT_VERSION: u32 = 1;

#[contracttype]
#[derive(Clone, Debug)]
pub struct ExportSeat {
    pub seat_index: u32,
    pub address: Address,
    pub stack: i128,
    pub bet_this_round: i128,
    pub committed: i128,
    pub folded: bool,
    pub all_in: bool,
    pub sitting_out: bool,
}

/// Versioned full-table snapshot for replay tools (#570).
///
/// Field set is frozen at `version == TABLE_EXPORT_VERSION`: stacks,
/// seats, phase, button (`dealer_seat`) and config. Consumers (e.g. the
/// hand replayer) must reject unknown `version` values.
#[contracttype]
#[derive(Clone, Debug)]
pub struct TableExportV1 {
    pub version: u32,
    pub table_id: u32,
    pub phase: GamePhase,
    pub dealer_seat: u32,
    pub current_turn: u32,
    pub hand_number: u32,
    pub pot: i128,
    pub seats: Vec<ExportSeat>,
    pub board_cards: Vec<u32>,
    pub config: TableConfig,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JackpotSnapshot {
    pub hand_number: u32,
    pub jackpot_enabled: bool,
    pub jackpot_share_bps: u32,
}
