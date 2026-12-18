//! On-chain anti-snipe protection for late joiners (#921).
//!
//! A wallet can otherwise take a seat in the same ledger that a hand starts,
//! read the table's seating and action pattern against known regulars, and be
//! dealt in without ever having contributed to the table's history. The
//! cooldown below makes every seat wait a bounded number of ledgers before it
//! may be dealt in, which removes the information edge of a same-ledger join.
//!
//! State machine, per seat:
//!   join (ledger J) → held out of deals until ledger J + cooldown
//!                   → dealt in from any hand starting at or after J + cooldown
//!
//! Two exemptions keep tables playable:
//!   * the first hand of a brand-new table deals every seated player, so a new
//!     table can start without waiting;
//!   * `cooldown == 0` (the default) disables the hold entirely, which keeps
//!     existing tables and tests on their previous behaviour.
//!
//! The cooldown is clamped to `MAX_JOIN_COOLDOWN_LEDGERS`, so a misconfigured
//! table can be locked for at most a few minutes rather than indefinitely.

use soroban_sdk::{Address, Env};

use crate::ttl;
use crate::types::{DataKey, PokerTableError, TableState};

/// Ledgers a freshly joined seat waits before it can be dealt in.
pub const DEFAULT_JOIN_COOLDOWN_LEDGERS: u32 = 0;

/// Upper bound on the configurable cooldown (#921). ~5 seconds per ledger, so
/// 24 ledgers is roughly two minutes: long enough to kill same-ledger sniping,
/// short enough that a misconfigured table never locks players out of a deal.
pub const MAX_JOIN_COOLDOWN_LEDGERS: u32 = 24;

/// The table's configured join cooldown, clamped to the ceiling.
pub fn cooldown(env: &Env, table_id: u32) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::JoinCooldown(table_id))
        .unwrap_or(DEFAULT_JOIN_COOLDOWN_LEDGERS)
        .min(MAX_JOIN_COOLDOWN_LEDGERS)
}

/// Configure the join cooldown. Rejects values above the ceiling so the setting
/// can never lock a table (#921).
pub fn set_cooldown(env: &Env, table_id: u32, ledgers: u32) -> Result<(), PokerTableError> {
    if ledgers > MAX_JOIN_COOLDOWN_LEDGERS {
        return Err(PokerTableError::InvalidJoinCooldown);
    }
    env.storage()
        .instance()
        .set(&DataKey::JoinCooldown(table_id), &ledgers);
    ttl::bump_instance(env, ttl::TABLE);
    Ok(())
}

/// Record that `player` took their seat in the current ledger.
pub fn record_join(env: &Env, table_id: u32, player: &Address) {
    let key = DataKey::JoinLedger(table_id, player.clone());
    env.storage()
        .persistent()
        .set(&key, &env.ledger().sequence());
    ttl::bump_persistent(env, &key, ttl::TABLE);
}

/// Drop a seat's join record, used when the player leaves the table.
pub fn clear_join(env: &Env, table_id: u32, player: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::JoinLedger(table_id, player.clone()));
}

/// The ledger at which the seat was taken, if recorded.
fn join_ledger(env: &Env, table_id: u32, player: &Address) -> Option<u32> {
    env.storage()
        .persistent()
        .get(&DataKey::JoinLedger(table_id, player.clone()))
}

/// The ledger at or after which `player`'s seat may be dealt in (#921).
///
/// `0` means "eligible now": either the table has no cooldown, or the seat
/// predates the cooldown records and is treated as seasoned.
pub fn seat_eligibility_ledger(env: &Env, table: &TableState, player: &Address) -> u32 {
    let cooldown = cooldown(env, table.id);
    if cooldown == 0 {
        return 0;
    }
    match join_ledger(env, table.id, player) {
        None => 0,
        Some(joined) => joined.saturating_add(cooldown),
    }
}

/// Whether `player`'s seat may be dealt into a hand starting now.
pub fn seat_is_eligible(env: &Env, table: &TableState, player: &Address) -> bool {
    let eligibility = seat_eligibility_ledger(env, table, player);
    eligibility == 0 || env.ledger().sequence() >= eligibility
}

/// Whether the hand about to start is the first hand this table has ever
/// dealt. Such a hand exempts every seated player from the cooldown (#921).
pub fn is_first_hand(table: &TableState) -> bool {
    table.hand_number <= 1
}
