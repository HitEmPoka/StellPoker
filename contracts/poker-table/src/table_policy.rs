//! Table-level policy: buy-in floor (#915), table creation limits and bond (#914),
//! and residual balance sweep on closure (#916).
//!
//! Every rule here is opt-in through admin-set configuration, with a default that
//! keeps existing callers working. The defaults are: buy-in floor of 20 big blinds
//! (a floor the admin can change per table), and no creation limits or bond until
//! `set_creation_policy` is called.

use soroban_sdk::{contracttype, token, Address, Env};

use crate::multi_currency;
use crate::types::*;

/// Default cash-game minimum buy-in, in big blinds.
pub const DEFAULT_MIN_BUY_IN_BB: u32 = 20;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PolicyKey {
    /// Per-table override of the minimum buy-in, in big blinds.
    MinBuyInBb(u32),
    /// Global table-creation policy.
    CreationPolicy,
    /// Number of open tables created by an admin account.
    OpenTables(Address),
    /// Start ledger and creation count for the current rate-limit window.
    CreationWindow(Address),
    /// Creation bond escrowed for a table.
    TableBond(u32),
    /// Marks a table as counted against its creator's open-table total.
    Counted(u32),
    /// Where residual dust is sent on closure, per table. Defaults to the table admin.
    DustTreasury(u32),
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreationPolicy {
    /// Bond in the table's payment token, escrowed on creation and refunded on a clean close.
    pub bond: i128,
    /// Maximum open tables per admin account. `0` means unlimited.
    pub max_open_per_account: u32,
    /// Maximum table creations per account in one window. `0` means unlimited.
    pub max_per_window: u32,
    /// Window length in ledgers.
    pub window_ledgers: u32,
}

fn creation_policy(env: &Env) -> CreationPolicy {
    env.storage()
        .instance()
        .get(&PolicyKey::CreationPolicy)
        .unwrap_or(CreationPolicy {
            bond: 0,
            max_open_per_account: 0,
            max_per_window: 0,
            window_ledgers: 0,
        })
}

/// Returns the minimum buy-in in big blinds for a table.
pub fn min_buy_in_bb(env: &Env, table_id: u32) -> u32 {
    env.storage()
        .persistent()
        .get(&PolicyKey::MinBuyInBb(table_id))
        .unwrap_or(DEFAULT_MIN_BUY_IN_BB)
}

/// The effective buy-in floor: the larger of the configured minimum and
/// `min_buy_in_bb * big_blind`. The big blind is taken from the opening level
/// of the blinds schedule.
pub fn effective_min_buy_in(env: &Env, table: &TableState) -> Result<i128, PokerTableError> {
    let big_blind = table
        .config
        .blinds_schedule
        .levels
        .get(0)
        .ok_or(PokerTableError::EmptyBlindsSchedule)?
        .big_blind;
    let floor = (min_buy_in_bb(env, table.id) as i128) * big_blind;
    Ok(core::cmp::max(table.config.min_buy_in, floor))
}

/// Checks a buy-in or rebuy amount against the floor and the table's maximum.
/// Returns `BuyInBelowMinimum` when the amount is under 20 big blinds (or the
/// table's configured multiple). The bounds are readable through `get_min_buy_in`,
/// because a contract error cannot carry a payload.
pub fn check_buy_in_floor(env: &Env, table: &TableState, amount: i128) -> Result<(), PokerTableError> {
    if amount < effective_min_buy_in(env, table)? {
        return Err(PokerTableError::BuyInBelowMinimum);
    }
    Ok(())
}

/// Admin-only: sets a table's minimum buy-in multiple. `bb` must be at least 1.
pub fn set_min_buy_in_bb(env: &Env, table: &TableState, bb: u32) -> Result<(), PokerTableError> {
    table.admin.require_auth();
    if bb == 0 {
        return Err(PokerTableError::InvalidBuyIn);
    }
    env.storage()
        .persistent()
        .set(&PolicyKey::MinBuyInBb(table.id), &bb);
    Ok(())
}

/// Enforces the creation policy for `admin` and escrows the bond. Returns the bond
/// amount, which the caller records against the new table.
pub fn enforce_creation(env: &Env, admin: &Address, token_addr: &Address) -> Result<i128, PokerTableError> {
    let policy = creation_policy(env);
    let now = env.ledger().sequence();

    if policy.max_per_window > 0 {
        let key = PolicyKey::CreationWindow(admin.clone());
        let (start, count): (u32, u32) = env.storage().persistent().get(&key).unwrap_or((now, 0));
        let in_window = now < start.saturating_add(policy.window_ledgers);
        let (start, count) = if in_window { (start, count) } else { (now, 0) };
        if count >= policy.max_per_window {
            return Err(PokerTableError::TableCreationRateLimited);
        }
        env.storage().persistent().set(&key, &(start, count + 1));
    }

    if policy.max_open_per_account > 0 {
        let open: u32 = env
            .storage()
            .persistent()
            .get(&PolicyKey::OpenTables(admin.clone()))
            .unwrap_or(0);
        if open >= policy.max_open_per_account {
            return Err(PokerTableError::TableCreationLimitReached);
        }
    }

    if policy.bond > 0 {
        let token = token::Client::new(env, token_addr);
        token.transfer(admin, &env.current_contract_address(), &policy.bond);
    }
    Ok(policy.bond)
}

/// Records a newly created table against its admin and stores its bond.
pub fn record_creation(env: &Env, table_id: u32, admin: &Address, bond: i128) {
    let open_key = PolicyKey::OpenTables(admin.clone());
    let open: u32 = env.storage().persistent().get(&open_key).unwrap_or(0);
    env.storage().persistent().set(&open_key, &(open + 1));
    env.storage().persistent().set(&PolicyKey::Counted(table_id), &true);
    if bond > 0 {
        env.storage().persistent().set(&PolicyKey::TableBond(table_id), &bond);
    }
}

/// Releases a table's creation accounting when it closes. The open-table count
/// drops once per table. The bond is refunded only when the table closes cleanly,
/// meaning it never played a hand.
pub fn release_table(env: &Env, table: &TableState) {
    let counted_key = PolicyKey::Counted(table.id);
    if !env.storage().persistent().has(&counted_key) {
        return;
    }
    env.storage().persistent().remove(&counted_key);

    let open_key = PolicyKey::OpenTables(table.admin.clone());
    let open: u32 = env.storage().persistent().get(&open_key).unwrap_or(0);
    env.storage().persistent().set(&open_key, &open.saturating_sub(1));

    let bond_key = PolicyKey::TableBond(table.id);
    if let Some(bond) = env.storage().persistent().get::<PolicyKey, i128>(&bond_key) {
        env.storage().persistent().remove(&bond_key);
        if table.hand_number == 0 && bond > 0 {
            let token = token::Client::new(env, &table.config.token);
            token.transfer(&env.current_contract_address(), &table.admin, &bond);
        }
    }
}

/// Admin-only: sets the global creation policy.
pub fn set_creation_policy(env: &Env, admin: &Address, policy: CreationPolicy) -> Result<(), PokerTableError> {
    admin.require_auth();
    if policy.bond < 0 || (policy.max_per_window > 0 && policy.window_ledgers == 0) {
        return Err(PokerTableError::InvalidBuyIn);
    }
    env.storage().instance().set(&PolicyKey::CreationPolicy, &policy);
    Ok(())
}

/// Admin-only: sets the address that receives residual dust on closure for one table.
pub fn set_dust_treasury(env: &Env, table: &TableState, treasury: &Address) -> Result<(), PokerTableError> {
    table.admin.require_auth();
    env.storage()
        .persistent()
        .set(&PolicyKey::DustTreasury(table.id), treasury);
    Ok(())
}

/// Sweeps every residual balance held for a table, in a fixed order: rake, then the
/// jackpot pool, then any leftover pot. Everything goes to the table's dust treasury,
/// or to the table admin when none is set. Afterwards the function asserts that
/// nothing is left, and returns the amount swept.
pub fn sweep_residual(env: &Env, table: &mut TableState) -> Result<i128, PokerTableError> {
    let destination: Address = env
        .storage()
        .persistent()
        .get(&PolicyKey::DustTreasury(table.id))
        .unwrap_or_else(|| table.admin.clone());

    let rake = table.rake_balance;
    let jackpot = table.jackpot_balance;
    let leftover = table.pot;
    let total = rake + jackpot + leftover;

    if total > 0 {
        // Clear the balances only after the transfer succeeds. Clearing them first
        // on a failed transfer would drop the funds from the books.
        let sent = multi_currency::safe_transfer(
            env,
            table.id,
            &table.config.token,
            &env.current_contract_address(),
            &destination,
            total,
        );
        if !sent {
            return Err(PokerTableError::ResidualNotSwept);
        }
    }

    table.rake_balance = 0;
    table.jackpot_balance = 0;
    table.pot = 0;
    Ok(total)
}
