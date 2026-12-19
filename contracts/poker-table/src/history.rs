use soroban_sdk::xdr::ToXdr;
use soroban_sdk::{Bytes, BytesN, Env, Symbol, Vec};

use crate::constant_time;
use crate::metrics;
use crate::ttl;
use crate::types::*;

/// Completed hands retained per table. The buffer is circular — once it is
/// full, archiving a new hand overwrites the oldest record. Keeping the window
/// small bounds both storage rent and the cost of a full history read.
pub const HAND_HISTORY_CAPACITY: u32 = 16;

/// Upper bound on the actions summarised for a single hand. A hand that runs
/// longer than this is truncated: the record stays a *summary*, so the write
/// cost of settling a hand never grows without bound.
pub const MAX_ACTIONS_PER_HAND: u32 = 64;

/// Append a betting action to the current hand's summary. Silently stops
/// recording past `MAX_ACTIONS_PER_HAND` so a pathologically long hand cannot
/// inflate the settlement write.
pub fn record_action(env: &Env, table: &mut TableState, seat: u32, action: &Action, amount: i128) {
    if table.hand_actions.len() >= MAX_ACTIONS_PER_HAND {
        return;
    }
    let _ = env;
    let kind = match action {
        Action::Fold => ActionKind::Fold,
        Action::Check => ActionKind::Check,
        Action::Call => ActionKind::Call,
        Action::Bet(_) => ActionKind::Bet,
        Action::Raise(_) | Action::RaiseTo(_) | Action::RaiseBy(_) => ActionKind::Raise,
        Action::AllIn => ActionKind::AllIn,
    };
    table.hand_actions.push_back(ActionRecord {
        seat,
        phase: table.phase.clone(),
        kind,
        amount,
    });
}

/// Clear the action summary at the start of a new hand.
pub fn reset_actions(env: &Env, table: &mut TableState) {
    table.hand_actions = Vec::new(env);
}

fn push_bytes(preimage: &mut Bytes, bytes: &[u8]) {
    for b in bytes {
        preimage.push(*b);
    }
}

fn push_u32(preimage: &mut Bytes, value: u32) {
    push_bytes(preimage, &value.to_le_bytes());
}

fn push_i128(preimage: &mut Bytes, value: i128) {
    push_bytes(preimage, &value.to_le_bytes());
}

fn action_kind_tag(kind: &ActionKind) -> u8 {
    match kind {
        ActionKind::Fold => 1,
        ActionKind::Check => 2,
        ActionKind::Call => 3,
        ActionKind::Bet => 4,
        ActionKind::Raise => 5,
        ActionKind::AllIn => 6,
    }
}

/// Digest of one archived hand: binds the hand number, the dealt players, the
/// board, the action summary, the payouts, the pot/rake split and the settling
/// ledger (#920). Anything a standings commitment relies on is covered here.
fn hand_digest(env: &Env, record: &HandRecord) -> BytesN<32> {
    let mut preimage = Bytes::new(env);
    push_u32(&mut preimage, record.hand_number);
    push_u32(&mut preimage, record.players.len());
    for i in 0..record.players.len() {
        if let Some(address) = record.players.get(i) {
            preimage.append(&address.to_xdr(env));
        }
    }
    push_u32(&mut preimage, record.board.len());
    for i in 0..record.board.len() {
        push_u32(&mut preimage, record.board.get(i).unwrap_or(0));
    }
    push_u32(&mut preimage, record.actions.len());
    for i in 0..record.actions.len() {
        if let Some(action) = record.actions.get(i) {
            push_u32(&mut preimage, action.seat);
            preimage.push(action_kind_tag(&action.kind));
            push_i128(&mut preimage, action.amount);
        }
    }
    push_u32(&mut preimage, record.payouts.len());
    for i in 0..record.payouts.len() {
        if let Some(payout) = record.payouts.get(i) {
            push_u32(&mut preimage, payout.seat);
            preimage.append(&payout.address.to_xdr(env));
            push_i128(&mut preimage, payout.amount);
        }
    }
    push_i128(&mut preimage, record.total_pot);
    push_i128(&mut preimage, record.rake);
    preimage.push(record.showdown as u8);
    push_u32(&mut preimage, record.settled_ledger);
    let digest: BytesN<32> = env.crypto().keccak256(&preimage).into();
    digest
}

/// Fold `hand_digest` into the table's rolling history root (#920).
///
/// `root' = keccak256(prev_root || digest(hand))`, so a commitment to the root
/// pins the whole ordered hand sequence, not just the latest hand. Eviction
/// from the circular buffer does not rewind the root.
fn advance_root(env: &Env, previous: &BytesN<32>, digest: &BytesN<32>) -> BytesN<32> {
    let mut preimage = Bytes::new(env);
    push_bytes(&mut preimage, &previous.to_array());
    push_bytes(&mut preimage, &digest.to_array());
    let root: BytesN<32> = env.crypto().keccak256(&preimage).into();
    root
}


/// Archive a settled hand into the table's circular buffer.
///
/// `payouts` are the `(seat, amount)` credits produced by pot distribution;
/// they are resolved to addresses here so a history reader never has to
/// cross-reference the live table (whose seating may have changed since).
pub fn archive_hand(
    env: &Env,
    table: &TableState,
    payouts: &Vec<(u32, i128)>,
    total_pot: i128,
    rake: i128,
    showdown: bool,
) -> Result<(), PokerTableError> {
    let mut players: Vec<soroban_sdk::Address> = Vec::new(env);
    for i in 0..table.players.len() {
        let p = table
            .players
            .get(i)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        players.push_back(p.address);
    }

    // Resolve payout seats from the addresses collected above rather than
    // reading each player record a second time.
    let mut resolved: Vec<Payout> = Vec::new(env);
    for i in 0..payouts.len() {
        let (seat, amount) = payouts.get(i).ok_or(PokerTableError::InvalidPlayerIndex)?;
        let address = players
            .get(seat)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        resolved.push_back(Payout {
            seat,
            address,
            amount,
        });
    }

    let record = HandRecord {
        hand_number: table.hand_number,
        players,
        board: table.board_cards.clone(),
        actions: table.hand_actions.clone(),
        payouts: resolved,
        total_pot,
        rake,
        showdown,
        settled_ledger: env.ledger().sequence(),
    };

    let mut meta = load_meta(env, table.id);
    let digest = hand_digest(env, &record);
    let root = advance_root(env, &meta.root, &digest);
    let slot = meta.next_slot;
    let key = DataKey::HandRecord(table.id, slot);
    env.storage().persistent().set(&key, &record);
    ttl::bump_persistent(env, &key, ttl::HISTORY);

    meta.next_slot = (slot + 1) % HAND_HISTORY_CAPACITY;
    if meta.stored < HAND_HISTORY_CAPACITY {
        meta.stored += 1;
    }
    meta.total_archived = meta.total_archived.saturating_add(1);
    meta.root = root;
    meta.latest_hand_number = record.hand_number;
    save_meta(env, table.id, &meta);
    metrics::record_hand_settled(env, table.id, rake);

    env.events().publish(
        (Symbol::new(env, "hand_archived"), table.id),
        (record.hand_number, slot, total_pot),
    );
    Ok(())
}

/// The table's rolling hand-history root (#920). All-zero until the first hand
/// archives; afterwards a commitment to this value pins the exact ordered hand
/// sequence that settled, which is what a tournament standings commitment is
/// verified against.
pub fn history_root(env: &Env, table_id: u32) -> BytesN<32> {
    load_meta(env, table_id).root
}

/// Hand number of the most recently archived hand (#920). `0` when the table
/// has not settled a hand yet.
pub fn last_hand_number(env: &Env, table_id: u32) -> u32 {
    load_meta(env, table_id).latest_hand_number
}


/// Read up to `limit` archived hands, newest first. A `limit` of 0 (or one
/// larger than the buffer) returns every stored record.
pub fn get_history(env: &Env, table_id: u32, limit: u32) -> Vec<HandRecord> {
    let meta = load_meta(env, table_id);
    let mut out: Vec<HandRecord> = Vec::new(env);
    if meta.stored == 0 {
        return out;
    }
    let take = if limit == 0 || limit > meta.stored {
        meta.stored
    } else {
        limit
    };

    // Walk backwards from the most recently written slot.
    let mut slot = (meta.next_slot + HAND_HISTORY_CAPACITY - 1) % HAND_HISTORY_CAPACITY;
    for _ in 0..take {
        if let Some(record) = load_record(env, table_id, slot) {
            out.push_back(record);
        }
        slot = (slot + HAND_HISTORY_CAPACITY - 1) % HAND_HISTORY_CAPACITY;
    }
    out
}

/// Read a chunk of archived hands with offset-based pagination (newest first).
///
/// * `offset` — how many records to skip from the newest (0 = start at newest).
/// * `limit` — max records to return (capped at HAND_HISTORY_CAPACITY).
///
/// Each record read has its TTL extended (bump/footprint pattern).
pub fn get_history_chunk(env: &Env, table_id: u32, offset: u32, limit: u32) -> Vec<HandRecord> {
    let meta = load_meta(env, table_id);
    let mut out: Vec<HandRecord> = Vec::new(env);
    if meta.stored == 0 || offset >= meta.stored {
        return out;
    }
    let take = core::cmp::min(limit, meta.stored.saturating_sub(offset));
    if take == 0 {
        return out;
    }

    // Walk backwards from the most recently written slot, skipping `offset`
    // records, then taking `take` records.
    let newest_slot = (meta.next_slot + HAND_HISTORY_CAPACITY - 1) % HAND_HISTORY_CAPACITY;
    let start_slot = (newest_slot + HAND_HISTORY_CAPACITY - offset) % HAND_HISTORY_CAPACITY;

    let mut slot = start_slot;
    for _ in 0..take {
        if let Some(record) = load_record(env, table_id, slot) {
            out.push_back(record);
        }
        // Wrap backwards; underflow is prevented by the circular buffer math.
        slot = (slot + HAND_HISTORY_CAPACITY - 1) % HAND_HISTORY_CAPACITY;
    }
    out
}

/// Look up a single archived hand by its hand number, if still in the window.
pub fn get_hand(env: &Env, table_id: u32, hand_number: u32) -> Option<HandRecord> {
    let meta = load_meta(env, table_id);
    for slot in 0..meta.stored {
        if let Some(record) = load_record(env, table_id, slot) {
            if constant_time::u32_eq(record.hand_number, hand_number) {
                return Some(record);
            }
        }
    }
    None
}

/// Load meta.
///
/// # Parameters
/// - `table_id`: parameter
///
/// # Returns
/// - `HandHistoryMeta`
///
/// # Errors
/// Returns an error if the operation fails.
///
/// # Authorization
/// Requires appropriate authorization.
pub fn load_meta(env: &Env, table_id: u32) -> HandHistoryMeta {
    env.storage()
        .persistent()
        .get(&DataKey::HandHistoryMeta(table_id))
        .unwrap_or(HandHistoryMeta {
            next_slot: 0,
            stored: 0,
            total_archived: 0,
            root: BytesN::from_array(env, &[0u8; 32]),
            latest_hand_number: 0,
        })
}

fn save_meta(env: &Env, table_id: u32, meta: &HandHistoryMeta) {
    let key = DataKey::HandHistoryMeta(table_id);
    env.storage().persistent().set(&key, meta);
    ttl::bump_persistent(env, &key, ttl::HISTORY);
}

fn load_record(env: &Env, table_id: u32, slot: u32) -> Option<HandRecord> {
    let key = DataKey::HandRecord(table_id, slot);
    let record: Option<HandRecord> = env.storage().persistent().get(&key);
    if record.is_some() {
        ttl::bump_persistent(env, &key, ttl::HISTORY);
    }
    record
}

/// Record a single voluntarily disclosed card for `(table_id, hand_number)`.
/// Rejects a second reveal from the same seat so only one card is ever stored.
pub fn record_shown_card(
    env: &Env,
    table_id: u32,
    hand_number: u32,
    entry: ShownCardRecord,
) -> Result<(), PokerTableError> {
    let key = DataKey::ShownCards(table_id, hand_number);
    let mut records: Vec<ShownCardRecord> = env
        .storage()
        .persistent()
        .get(&key)
        .unwrap_or_else(|| Vec::new(env));

    for i in 0..records.len() {
        if let Some(existing) = records.get(i) {
            if existing.seat == entry.seat {
                return Err(PokerTableError::CardAlreadyShown);
            }
        }
    }

    records.push_back(entry);
    env.storage().persistent().set(&key, &records);
    ttl::bump_persistent(env, &key, ttl::HISTORY);
    Ok(())
}

/// Return all voluntarily shown single cards for `(table_id, hand_number)`.
pub fn get_shown_cards(env: &Env, table_id: u32, hand_number: u32) -> Vec<ShownCardRecord> {
    let key = DataKey::ShownCards(table_id, hand_number);
    let records: Option<Vec<ShownCardRecord>> = env.storage().persistent().get(&key);
    if records.is_some() {
        ttl::bump_persistent(env, &key, ttl::HISTORY);
    }
    records.unwrap_or_else(|| Vec::new(env))
}
