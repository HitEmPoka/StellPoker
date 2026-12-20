use soroban_sdk::{Address, Env, Symbol, Vec};

use crate::anti_snipe;
use crate::constant_time;
use crate::game_hub;
use crate::history;
use crate::pot;
use crate::types::*;

/// Initialize state for a new hand.
pub fn start_new_hand(env: &Env, table: &mut TableState) -> Result<(), PokerTableError> {
    table.hand_number += 1;

    // A player who sat out the last hand for the big blind is dealt back in
    // and owes that blind (#859). Seats are bits: at most 6 seats.
    let mut requests = sit_out_requests(env, table.id);
    let mut returning: u32 = 0;
    for i in 0..table.players.len() {
        let mut p = table
            .players
            .get(i)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        if !p.sitting_out {
            continue;
        }
        if let Some(r) = requests.first_index_of(&p.address) {
            requests.remove(r);
            p.sitting_out = false;
            returning |= 1 << i;
            table.players.set(i, p);
        }
    }
    if returning != 0 {
        env.storage()
            .instance()
            .set(&DataKey::SitOutNextBb(table.id), &requests);
    }

    // Late-join anti-snipe (#921). A seat younger than the join cooldown is
    // held out of this deal, exactly like a sit-out seat: no cards, no blinds,
    // no antes. A seat whose cooldown has elapsed is dealt back in. The first
    // hand of a brand-new table exempts every seat, so a new table can deal
    // immediately.
    let first_hand = anti_snipe::is_first_hand(table);
    for i in 0..table.players.len() {
        let mut p = table
            .players
            .get(i)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        if first_hand || anti_snipe::seat_is_eligible(env, table, &p.address) {
            if p.sitting_out && !requests.contains(&p.address) {
                p.sitting_out = false;
                table.players.set(i, p);
            }
            continue;
        }
        if !p.sitting_out {
            p.sitting_out = true;
            env.events().publish(
                (Symbol::new(env, "join_cooldown_hold"), table.id),
                (p.address.clone(), table.hand_number),
            );
        }
        table.players.set(i, p);
    }

    // Rotate dealer button
    let previous_dealer = table.dealer_seat;
    let next_dealer =
        next_active_seat(table, table.dealer_seat).ok_or(PokerTableError::NotEnoughPlayers)?;
    table.dealer_seat = next_dealer;

    if previous_dealer != next_dealer {
        env.events().publish(
            (Symbol::new(env, "button_position_changed"), table.id),
            (previous_dealer, next_dealer),
        );
    }

    // Reset player states
    for i in 0..table.players.len() {
        let mut p = table
            .players
            .get(i)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        // A sitting-out seat is not dealt into the hand.
        p.folded = p.sitting_out;
        p.all_in = false;
        p.bet_this_round = 0;
        p.committed = 0;
        table.players.set(i, p);
    }

    advance_blind_level_if_due(env, table)?;

    // Check if a break is active — if so, deny starting a new hand.
    if table.break_ends_at > 0 {
        let now = env.ledger().timestamp();
        if now < table.break_ends_at {
            return Err(PokerTableError::HandAlreadyInProgress);
        }
        // Break has elapsed; clear it and advance to next level.
        table.break_ends_at = 0;
        let num_levels = table.config.blinds_schedule.levels.len();
        if table.current_blind_level + 1 < num_levels {
            table.current_blind_level += 1;
            table.level_started_at = now;
            env.events().publish(
                (Symbol::new(env, "blind_level_advanced"), table.id),
                table.current_blind_level,
            );
            env.events().publish(
                (Symbol::new(env, "level_up"), table.id),
                table.current_blind_level,
            );
            apply_color_up_if_due(env, table)?;
        }
    }

    let level = current_blind_level(table)?;
    let bomb_ante = bomb_pot_ante(env, table);

    let num_players = table.players.len() as u32;

    // The big blind skips a player who asked to sit it out (#859), as long as
    // two other players are left to play the hand.
    loop {
        let (_, bb) = blind_seats(table)?;
        let mut p = table
            .players
            .get(bb)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        // The request stays listed while they sit out, marking them as returning.
        if !requests.contains(&p.address) || active_player_count_for_new_hand(table) < 3 {
            break;
        }
        p.sitting_out = true;
        p.folded = true;
        table.players.set(bb, p);
    }

    // Collect antes from every seated player before blinds. Antes go
    // straight to the pot and do not count toward `bet_this_round` (unlike
    // blinds), matching standard tournament ante semantics: they aren't
    // part of what a player must call to stay in the hand.
    let ante_amount = match level.ante {
        AnteMode::Fixed(a) => a,
        AnteMode::Percentage(p) => {
            if p > 100 {
                return Err(PokerTableError::InvalidAntePercentage);
            }
            (level.big_blind * p as i128) / 100
        }
        AnteMode::None => 0,
    };
    // A bomb pot takes its own ante in place of the blinds (below), not this one.
    if bomb_ante.is_none() {
        post_antes(table, ante_amount)?;
    }

    // Post blinds
    let (sb_seat, bb_seat) = blind_seats(table)?;

    match bomb_ante {
        // Bomb pot: every player antes instead of posting blinds, and no straddle.
        Some(ante) => post_antes(table, ante)?,
        None => {
            post_blind(table, sb_seat, level.small_blind)?;
            post_blind(table, bb_seat, level.big_blind)?;
        }
    }
    // commit_deal opens preflop left of here when a seat sits out (#859).
    table.bb_action_taken = false;
    table.acted_seats = 0;
    table.action_reopened = false;
    table.current_turn = if active_player_count_for_new_hand(table) == 2 {
        sb_seat
    } else {
        bb_seat
    };

    // A returning player posts the big blind they skipped, dead (into the pot,
    // not their bet), unless they post it as the big blind now (#859).
    for seat in 0..num_players {
        if returning & (1 << seat) != 0 && (bomb_ante.is_some() || seat != bb_seat) {
            post_ante(table, seat, level.big_blind)?;
        }
    }

    // Update last_blind_posted for small and big blind
    if let Some(mut p) = table.players.get(sb_seat) {
        p.last_blind_posted = Some(table.current_blind_level);
        table.players.set(sb_seat, p);
    }
    if let Some(mut p) = table.players.get(bb_seat) {
        p.last_blind_posted = Some(table.current_blind_level);
        table.players.set(bb_seat, p);
    }

    // Collect antes based on ante mode. Antes go straight to the pot and do
    // not count toward `bet_this_round` (unlike blinds), matching standard
    // tournament ante semantics: they aren't part of what a player must call
    // to stay in the hand.
    match level.ante {
        AnteMode::None => {
            // No ante to collect
        }
        AnteMode::PerPlayer { amount } => {
            if amount > 0 {
                for i in 0..table.players.len() {
                    if let Some(p) = table.players.get(i) {
                        if !p.sitting_out && p.stack > 0 {
                            post_ante(table, p.seat_index, amount)?;
                        }
                    }
                }
            }
        }
        AnteMode::BigBlind { amount } => {
            // Big-blind ante: only the big blind posts the ante
            if amount > 0 {
                if let Some(p) = table.players.get(bb_seat) {
                    if !p.sitting_out && p.stack > 0 {
                        post_ante(table, bb_seat, amount)?;
                    }
                }
            }
        }
    }

    env.storage()
        .instance()
        .remove(&DataKey::ActiveStraddleSeat(table.id));
    env.storage()
        .instance()
        .remove(&DataKey::ActiveStraddleState(table.id));
    // Replenish time banks at the start of the hand (if configured)
    crate::time_bank::replenish_all(env, table);
    // Handle optional straddle (including Mississippi any-position)
    if let Some(straddle) = env
        .storage()
        .instance()
        .get::<DataKey, StraddleConfig>(&DataKey::StraddleConfig(table.id))
    {
        if straddle.multiplier != 0 && bomb_ante.is_none() {
            // Resolve seat and raw amount based on position
            let resolved: Option<(u32, i128, bool)> = match straddle.position.clone() {
                StraddlePosition::BigBlind => Some((
                    bb_seat,
                    straddle.effective_amount(level.big_blind, true),
                    true,
                )),
                StraddlePosition::Utg => Some((
                    (table.dealer_seat + 3) % num_players,
                    straddle.effective_amount(level.big_blind, false),
                    false,
                )),
                StraddlePosition::Button => Some((
                    table.dealer_seat,
                    straddle.effective_amount(level.big_blind, false),
                    false,
                )),
                StraddlePosition::Mississippi | StraddlePosition::Any => {
                    // Mississippi: check for a pending volunteer straddle
                    if let Some(pending) = env.storage().instance().get::<
                        DataKey,
                        MississippiStraddle,
                    >(&DataKey::MississippiPending(table.id))
                    {
                        let amt = if pending.amount > 0 {
                            if straddle.amount_cap > 0 && pending.amount > straddle.amount_cap {
                                straddle.amount_cap
                            } else {
                                pending.amount
                            }
                        } else {
                            straddle.effective_amount(level.big_blind, false)
                        };
                        Some((pending.seat, amt, false))
                    } else {
                        // No volunteer — default to button for backward compat, or skip if no button desired
                        // We post from button as the natural Mississippi default
                        Some((
                            table.dealer_seat,
                            straddle.effective_amount(level.big_blind, false),
                            false,
                        ))
                    }
                }
                StraddlePosition::Custom(seat) => {
                    if seat < num_players {
                        Some((
                            seat,
                            straddle.effective_amount(level.big_blind, false),
                            false,
                        ))
                    } else {
                        None
                    }
                }
            };
            if let Some((seat, amount, is_bb)) = resolved {
                // Enforce cap already via effective_amount; double-check
                let capped = if straddle.amount_cap > 0 && amount > straddle.amount_cap {
                    straddle.amount_cap
                } else {
                    amount
                };
                if capped > 0 {
                    // For big-blind straddle, the amount is *additional* over the BB already posted
                    let post_amount = if is_bb {
                        // BB already posted level.big_blind, so only the extra
                        capped
                    } else {
                        capped
                    };
                    post_blind(table, seat, post_amount)?;
                    let active = ActiveStraddle {
                        seat,
                        amount: post_amount,
                        live_only: straddle.live_only,
                        allow_reraise: straddle.allow_reraise,
                        position: straddle.position.clone(),
                    };
                    env.storage()
                        .instance()
                        .set(&DataKey::ActiveStraddleSeat(table.id), &seat);
                    env.storage()
                        .instance()
                        .set(&DataKey::ActiveStraddleState(table.id), &active);
                    // Clear Mississippi pending once consumed
                    env.storage()
                        .instance()
                        .remove(&DataKey::MississippiPending(table.id));
                    env.events().publish(
                        (Symbol::new(env, "straddle_posted"), table.id),
                        (seat, straddle.multiplier, straddle.live_only, capped, straddle.allow_reraise),
                    );
                }
            }
        }
    }

    // Clear board state
    table.board_cards = Vec::new(env);
    table.dealt_indices = Vec::new(env);
    table.hand_commitments = Vec::new(env);
    table.side_pots = Vec::new(env);
    table.rit_state = crate::types::OptionalRitState::None;
    history::reset_actions(env, table);

    // Reset minimum-raise size to one big blind for the new hand.
    table.last_raise_size = level.big_blind;

    // Transition to dealing phase (committee will shuffle + deal)
    table.phase = GamePhase::Dealing;
    table.last_action_ledger = env.ledger().sequence();
    table.action_deadline = 0; // No action deadline during Dealing phase
    Ok(())
}

/// The bomb-pot ante when the current hand is a bomb pot (#857): every
/// `interval`-th hand set by `configure_bomb_pot`. `None` otherwise.
pub(crate) fn bomb_pot_ante(env: &Env, table: &TableState) -> Option<i128> {
    let (interval, ante): (u32, i128) = env
        .storage()
        .instance()
        .get(&DataKey::BombPotConfig(table.id))?;
    (interval > 0 && table.hand_number.is_multiple_of(interval)).then_some(ante)
}

/// The blinds/ante level currently active for `table`.
pub(crate) fn current_blind_level(table: &TableState) -> Result<BlindLevel, PokerTableError> {
    table
        .config
        .blinds_schedule
        .levels
        .get(table.current_blind_level)
        .ok_or(PokerTableError::InvalidBlindLevel)
}

/// Advance `table.current_blind_level` by one if the active level's
/// duration has elapsed. A no-op on the final level (which lasts
/// indefinitely) or if the schedule has only one level.
///
/// If the expiring level has a nonzero `break_seconds`, the schedule
/// enters a break period instead of immediately advancing. During the
/// break no hands may be started; the next hand triggers the actual
/// level advance.
fn advance_blind_level_if_due(env: &Env, table: &mut TableState) -> Result<(), PokerTableError> {
    let num_levels = table.config.blinds_schedule.levels.len();
    if table.current_blind_level + 1 >= num_levels {
        return Ok(());
    }
    // Already in a break — do not double-advance.
    if table.break_ends_at > 0 {
        return Ok(());
    }
    let level = match table
        .config
        .blinds_schedule
        .levels
        .get(table.current_blind_level)
    {
        Some(l) => l,
        None => return Ok(()),
    };
    if level.duration_seconds == 0 {
        return Ok(());
    }
    let now = env.ledger().timestamp();
    if now >= table.level_started_at + level.duration_seconds {
        if level.break_seconds > 0 {
            // Enter break period. The next hand will advance the level.
            table.break_ends_at = now + level.break_seconds;
            env.events().publish(
                (Symbol::new(env, "blind_break_started"), table.id),
                (table.current_blind_level, level.break_seconds),
            );
        } else {
            // No break — advance immediately.
            table.current_blind_level += 1;
            table.level_started_at = now;
            env.events().publish(
                (Symbol::new(env, "blind_level_advanced"), table.id),
                table.current_blind_level,
            );
            env.events().publish(
                (Symbol::new(env, "level_up"), table.id),
                (table.current_blind_level, current_blind_level(table)),
            );
            apply_color_up_if_due(env, table)?;
        }
    }
    Ok(())
}

/// Apply any configured tournament color-up rule matching `table.current_blind_level` (#870).
pub(crate) fn apply_color_up_if_due(
    env: &Env,
    table: &mut TableState,
) -> Result<(), PokerTableError> {
    let schedule = env
        .storage()
        .instance()
        .get::<DataKey, ColorUpSchedule>(&DataKey::ColorUpSchedule(table.id));
    if let Some(sched) = schedule {
        for i in 0..sched.rules.len() {
            if let Some(rule) = sched.rules.get(i) {
                if rule.level_index == table.current_blind_level {
                    apply_color_up(env, table, &rule)?;
                }
            }
        }
    }
    Ok(())
}

/// Execute a deterministic tournament chip-race and color-up on `table` (#870).
///
/// Every seated player's stack is floored to a multiple of `rule.denomination`.
/// All fractional remainders are pooled and converted into whole chips of
/// `rule.denomination`, awarded one each according to `rule.rounding`, with any
/// sub-denomination residual awarded to the first eligible seat so that total
/// chips in play are conserved exactly. Emits a `color_up` event containing
/// `(level_index, denomination, before_stacks, after_stacks)`.
pub fn apply_color_up(
    env: &Env,
    table: &mut TableState,
    rule: &ColorUpRule,
) -> Result<(), PokerTableError> {
    if rule.denomination <= 0 {
        return Err(PokerTableError::InvalidColorUpConfig);
    }
    let n = table.players.len();
    if n == 0 {
        return Ok(());
    }

    let mut before_stacks: Vec<(u32, i128)> = Vec::new(env);
    let mut remainders: Vec<i128> = Vec::new(env);
    let mut total_remainder: i128 = 0;

    for i in 0..n {
        let mut p = table
            .players
            .get(i)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        before_stacks.push_back((p.seat_index, p.stack));
        let rem = p.stack % rule.denomination;
        p.stack -= rem;
        total_remainder += rem;
        remainders.push_back(rem);
        table.players.set(i, p);
    }

    if total_remainder > 0 {
        // Order candidates with nonzero remainder clockwise from the button.
        let mut candidates: Vec<(u32, i128)> = Vec::new(env);
        for offset in 1..=n {
            let idx = (table.dealer_seat + offset) % n;
            let rem = remainders.get(idx).unwrap_or(0);
            if rem > 0 {
                candidates.push_back((idx, rem));
            }
        }

        if matches!(rule.rounding, ColorUpRounding::HighestRemainderClockwise) {
            // Stable insertion sort by remainder descending; clockwise order is
            // preserved for equal remainders.
            for i in 1..candidates.len() {
                let mut j = i;
                while j > 0 {
                    let prev = candidates.get(j - 1).unwrap();
                    let curr = candidates.get(j).unwrap();
                    if curr.1 > prev.1 {
                        candidates.set(j - 1, curr);
                        candidates.set(j, prev);
                        j -= 1;
                    } else {
                        break;
                    }
                }
            }
        }

        let mut full_chips = total_remainder / rule.denomination;
        let residual = total_remainder % rule.denomination;
        let cand_len = candidates.len();

        for ci in 0..cand_len {
            if full_chips <= 0 {
                break;
            }
            let (idx, _) = candidates.get(ci).unwrap();
            let mut p = table
                .players
                .get(idx)
                .ok_or(PokerTableError::InvalidPlayerIndex)?;
            p.stack += rule.denomination;
            table.players.set(idx, p);
            full_chips -= 1;
        }

        if residual > 0 && cand_len > 0 {
            let (idx, _) = candidates.get(0).unwrap();
            let mut p = table
                .players
                .get(idx)
                .ok_or(PokerTableError::InvalidPlayerIndex)?;
            p.stack += residual;
            table.players.set(idx, p);
        }
    }

    let mut after_stacks: Vec<(u32, i128)> = Vec::new(env);
    for i in 0..n {
        let p = table
            .players
            .get(i)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        after_stacks.push_back((p.seat_index, p.stack));
    }

    env.events().publish(
        (Symbol::new(env, "color_up"), table.id),
        (
            rule.level_index,
            rule.denomination,
            before_stacks,
            after_stacks,
        ),
    );
    Ok(())
}

/// Collect `amount` as an ante from every player who has chips.
fn post_antes(table: &mut TableState, amount: i128) -> Result<(), PokerTableError> {
    if amount > 0 {
        for i in 0..table.players.len() {
            if let Some(p) = table.players.get(i) {
                if !p.sitting_out && p.stack > 0 {
                    post_ante(table, p.seat_index, amount)?;
                }
            }
        }
    }
    Ok(())
}

/// Collect an ante from a seat: deducted from stack straight into the pot,
/// without affecting `bet_this_round` (see call site for why).
/// Clamps to the remaining stack and marks the player all-in when exhausted.
fn post_ante(table: &mut TableState, seat: u32, amount: i128) -> Result<(), PokerTableError> {
    let mut player = table
        .players
        .get(seat)
        .ok_or(PokerTableError::InvalidPlayerIndex)?;
    // An ante that empties the stack is all in, so side pots cap this player.
    let actual = if player.stack <= amount {
        player.all_in = true;
        player.stack
    } else {
        amount
    };

    player.stack -= actual;
    player.committed += actual;
    table.pot += actual;
    table.players.set(seat, player);
    Ok(())
}

fn post_blind(table: &mut TableState, seat: u32, amount: i128) -> Result<(), PokerTableError> {
    let mut player = table
        .players
        .get(seat)
        .ok_or(PokerTableError::InvalidPlayerIndex)?;
    let actual = if player.stack <= amount {
        player.all_in = true;
        player.stack
    } else {
        amount
    };

    player.stack -= actual;
    player.bet_this_round += actual;
    player.committed += actual;
    table.pot += actual;
    table.players.set(seat, player);
    Ok(())
}

/// Count players still active (not folded).
pub fn active_player_count(table: &TableState) -> u32 {
    let mut count = 0u32;
    for i in 0..table.players.len() {
        if let Some(p) = table.players.get(i) {
            if !p.folded {
                count += 1;
            }
        }
    }
    count
}

/// Find the single remaining player (when all others folded).
pub fn last_player_standing(table: &TableState) -> Option<u32> {
    if active_player_count(table) != 1 {
        return None;
    }
    for i in 0..table.players.len() {
        if let Some(p) = table.players.get(i) {
            if !p.folded {
                return Some(p.seat_index);
            }
        }
    }
    None
}

pub(crate) fn active_player_count_for_new_hand(table: &TableState) -> u32 {
    let mut count = 0;
    for i in 0..table.players.len() {
        if let Some(p) = table.players.get(i) {
            // Players who owe dead blinds are not counted as active until they pay
            if !p.sitting_out && p.stack > 0 && !p.owes_dead_blind {
                count += 1;
            }
        }
    }
    count
}

/// Players at `table_id` who asked to sit out the next big blind (#859).
pub(crate) fn sit_out_requests(env: &Env, table_id: u32) -> Vec<Address> {
    env.storage()
        .instance()
        .get(&DataKey::SitOutNextBb(table_id))
        .unwrap_or_else(|| Vec::new(env))
}

/// Small- and big-blind seats for a new hand: heads-up the button posts the
/// small blind, otherwise the two active seats after the button do.
fn blind_seats(table: &TableState) -> Result<(u32, u32), PokerTableError> {
    let active_players = active_player_count_for_new_hand(table);
    if active_players < 2 {
        return Err(PokerTableError::NotEnoughPlayers);
    }
    let sb_seat = if active_players == 2 {
        table.dealer_seat
    } else {
        next_active_seat(table, table.dealer_seat).ok_or(PokerTableError::NotEnoughPlayers)?
    };
    let bb_seat = next_active_seat(table, sb_seat).ok_or(PokerTableError::NotEnoughPlayers)?;
    Ok((sb_seat, bb_seat))
}

pub(crate) fn big_blind_seat(table: &TableState) -> Result<u32, PokerTableError> {
    let (_, bb_seat) = blind_seats(table)?;
    Ok(bb_seat)
}

/// Seats in the order they show their hole cards at showdown (#866): the last
/// bettor or raiser on the river first or, when the river was checked through,
/// the first player left of the button; then clockwise, skipping folded seats.
pub(crate) fn showdown_order(env: &Env, table: &TableState) -> Vec<u32> {
    let num_players = table.players.len();
    let first = match env
        .storage()
        .instance()
        .get::<DataKey, (u32, u32)>(&DataKey::LastAggressor(table.id))
    {
        Some((hand, seat)) if hand == table.hand_number => seat,
        _ => table.dealer_seat + 1,
    };
    let mut order = Vec::new(env);
    for k in 0..num_players {
        let seat = (first + k) % num_players;
        if let Some(p) = table.players.get(seat) {
            if !p.folded {
                order.push_back(seat);
            }
        }
    }
    order
}

pub(crate) fn next_active_seat(table: &TableState, from_seat: u32) -> Option<u32> {
    let num_players = table.players.len() as u32;
    if num_players == 0 {
        return None;
    }
    for i in 1..=num_players {
        let seat = (from_seat + i) % num_players;
        if let Some(p) = table.players.get(seat) {
            // Players who owe dead blinds are not active until they pay
            if !p.sitting_out && p.stack > 0 && !p.owes_dead_blind {
                return Some(seat);
            }
        }
    }
    None
}

/// Like `next_active_seat`, but also includes players who are already `all_in`
/// for the current hand (e.g. from posting an ante that exhausted their stack).
pub(crate) fn next_in_hand_seat(table: &TableState, from_seat: u32) -> Option<u32> {
    let num_players = table.players.len() as u32;
    if num_players == 0 {
        return None;
    }
    for i in 1..=num_players {
        let seat = (from_seat + i) % num_players;
        if let Some(p) = table.players.get(seat) {
            if !p.sitting_out && (p.stack > 0 || p.all_in) {
                return Some(seat);
            }
        }
    }
    None
}

/// Settle the showdown using the winner_index proved by the ZK circuit.
///
/// The winner_index is a 0-based seat index determined by the showdown_valid
/// circuit, which evaluates all active hands against the secret deck and
/// commitments.  The committee-submitted hole_cards have already been verified
/// against the proof outputs by the caller.
///
/// `bad_beat_scores` is a vector of `(seat_index, hand_score)` pairs for every
/// non-folded player at showdown, submitted by the committee.  The contract
/// checks these against the bad-beat qualifying threshold and, if triggered,
/// pays the jackpot pool to the losing player with a qualifying hand (see
/// [`process_bad_beat_jackpot`]).  Pass an empty vec to skip the bad-beat
/// check (e.g. when the jackpot is not configured).
pub fn settle_showdown(
    env: &Env,
    table: &mut TableState,
    winner_seat: u32,
    tie_mask: u32,
    bad_beat_scores: &Vec<(u32, u32)>,
) -> Result<(), PokerTableError> {
    let settlement_paused = env
        .storage()
        .instance()
        .get::<crate::DataKey, bool>(&crate::DataKey::SettlementPaused(table.id))
        .unwrap_or(false);
    if settlement_paused {
        return Err(PokerTableError::ContractPaused);
    }

    // Return any uncalled bet excess before pot construction and rake (#869)
    // so rake is only charged on contested chips.
    pot::return_uncalled_bets(table)?;
    let total_pot = table.pot;

    // Compute the main pot and any side pots from cumulative contributions,
    // then deduct rake from each pot independently before awarding it to its
    // best eligible contributor. The proved winner is ranked first; the
    // remaining non-folded contenders follow in seat order so that side pots
    // the proved winner cannot win still go to an eligible player.
    let pots = pot::calculate_side_pots(env, table)?;
    let (net_pots, rake) = pot::apply_rake(env, &pots, table.config.rake_bps)?;
    table.side_pots = net_pots.clone();

    // Split rake between house and jackpot pool.
    let (mut house_rake, mut jackpot_rake) =
        pot::split_jackpot_rake(rake, table.config.jackpot_rake_share_bps);
    let variance = crate::record_outcome(env, table, winner_seat)?;
    if variance.triggered && house_rake > 0 {
        let extra_jackpot = (house_rake * variance.extra_jackpot_share_bps as i128) / 10_000;
        house_rake -= extra_jackpot;
        jackpot_rake += extra_jackpot;
        env.events().publish(
            (Symbol::new(env, "variance_jackpot_funded"), table.id),
            (table.hand_number, variance.variance_bps, extra_jackpot),
        );
    }
    table.rake_balance += house_rake;
    table.jackpot_balance += jackpot_rake;

    let (ranking, tied_winners) = build_ranking_and_ties(env, table, winner_seat, tie_mask)?;
    let payouts = pot::distribute_pots_with_ties(env, table, &net_pots, &tied_winners, &ranking)?;

    // Check for a qualifying bad beat before finalising.
    if !bad_beat_scores.is_empty() && table.config.jackpot_rake_share_bps > 0 {
        process_bad_beat_jackpot(env, table, winner_seat, bad_beat_scores)?;
    }

    table.pot = 0;
    table.phase = GamePhase::Settlement;
    table.settlement_entered_ledger = env.ledger().sequence();
    table.last_action_ledger = env.ledger().sequence();

    history::archive_hand(env, table, &payouts, total_pot, rake, true)?;

    // Notify game hub: player1_won = true if the proved winner is seat 0.
    let player1_won = constant_time::u32_eq(winner_seat, 0);
    game_hub::notify_end(env, &table.config.game_hub, table.session_id, player1_won);

    let winner = table
        .players
        .get(winner_seat)
        .ok_or(PokerTableError::InvalidPlayerIndex)?;
    env.events().publish(
        (Symbol::new(env, "hand_settled"), table.id),
        (winner.address.clone(), total_pot, payouts),
    );
    if rake > 0 {
        env.events().publish(
            (Symbol::new(env, "rake_collected"), table.id),
            (
                table.hand_number,
                house_rake,
                jackpot_rake,
                table.rake_balance,
                table.jackpot_balance,
            ),
        );
    }
    Ok(())
}

/// Default split ratios for the bad-beat jackpot payout (in basis points):
///   - Loser (qualifying hand that lost): 6000 bps = 60%
///   - Winner:                             2000 bps = 20%
///   - Other dealt-in players (shared):    2000 bps = 20%
const JACKPOT_LOSER_SHARE_BPS: i128 = 6000;
const JACKPOT_WINNER_SHARE_BPS: i128 = 2000;
#[allow(dead_code)]
const JACKPOT_OTHERS_SHARE_BPS: i128 = 2000;

/// Check whether the submitted hand scores contain a qualifying bad beat and,
/// if so, pay out the current jackpot balance.
///
/// A bad beat is triggered when at least one non-winner player at showdown has
/// a hand score >= the qualifying threshold (computed from
/// `min_bad_beat_category` and `min_bad_beat_rank`).  The *best* such
/// qualifying losing hand receives the largest share (60%), the winner
/// receives 20%, and the remaining dealt-in players split 20% equally.
///
/// The jackpot balance is reset to zero after payout.
fn process_bad_beat_jackpot(
    env: &Env,
    table: &mut TableState,
    winner_seat: u32,
    scores: &Vec<(u32, u32)>,
) -> Result<(), PokerTableError> {
    if table.jackpot_balance <= 0 {
        return Ok(()); // nothing to pay out
    }

    let threshold = pot::min_bad_beat_qualifying_score(
        table.config.min_bad_beat_category,
        table.config.min_bad_beat_rank,
    );

    // Find the best qualifying losing hand (highest score that is not the
    // winner and meets the threshold).
    let mut best_loser_seat: Option<u32> = None;
    let mut best_loser_score: u32 = 0;

    for i in 0..scores.len() {
        let (seat, score) = scores
            .get(i)
            .ok_or(PokerTableError::BadBeatHandDataInvalid)?;
        if constant_time::u32_eq(seat, winner_seat) {
            continue;
        }
        if score >= threshold && score > best_loser_score {
            best_loser_score = score;
            best_loser_seat = Some(seat);
        }
    }

    let loser_seat = match best_loser_seat {
        Some(s) => s,
        None => return Ok(()), // no qualifying loser
    };

    // Payout the jackpot.
    let jackpot = table.jackpot_balance;
    table.jackpot_balance = 0;

    // 60% to the losing player with the qualifying hand.
    let loser_share = (jackpot * JACKPOT_LOSER_SHARE_BPS) / 10_000;
    let mut remaining = jackpot - loser_share;
    credit_player_by_seat(table, loser_seat, loser_share)?;

    // 20% to the winner.
    let winner_share = (jackpot * JACKPOT_WINNER_SHARE_BPS) / 10_000;
    remaining -= winner_share;
    credit_player_by_seat(table, winner_seat, winner_share)?;

    // 20% split equally among other dealt-in (non-folded, non-winner,
    // non-loser) players.
    let mut other_seats: Vec<u32> = Vec::new(env);
    for i in 0..table.players.len() {
        let p = table
            .players
            .get(i)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        if !p.folded
            && constant_time::u32_ne(p.seat_index, winner_seat)
            && constant_time::u32_ne(p.seat_index, loser_seat)
        {
            other_seats.push_back(p.seat_index);
        }
    }

    let others_total = remaining;
    if !other_seats.is_empty() && others_total > 0 {
        let share = others_total / other_seats.len() as i128;
        let mut remainder = others_total % other_seats.len() as i128;
        for i in 0..other_seats.len() {
            let seat = other_seats
                .get(i)
                .ok_or(PokerTableError::InvalidPlayerIndex)?;
            let odd = if remainder > 0 {
                remainder -= 1;
                1
            } else {
                0
            };
            credit_player_by_seat(table, seat, share + odd)?;
        }
    } else if others_total > 0 {
        // No other players – give the leftover to the loser.
        credit_player_by_seat(table, loser_seat, others_total)?;
    }

    env.events().publish(
        (Symbol::new(env, "bad_beat_jackpot"), table.id),
        (winner_seat, loser_seat, jackpot, loser_share, winner_share),
    );

    Ok(())
}

/// Pay the table's seven-deuce bounty (#856) to `winner_seat` when it won the
/// showdown outright (no other seat in `tie_mask`) holding 7-2 offsuit.
///
/// The bounty is escrowed outside the pot, so rake never touches it. It is
/// paid once, from the hand's single settlement, and the balance is cleared.
pub fn pay_seven_deuce_bounty(
    env: &Env,
    table: &mut TableState,
    winner_seat: u32,
    tie_mask: u32,
    winner_cards: (u32, u32),
) -> Result<(), PokerTableError> {
    let key = DataKey::SevenDeuceBounty(table.id);
    let bounty: i128 = env.storage().instance().get(&key).unwrap_or(0);
    let outright = (tie_mask & !(1u32 << winner_seat)) == 0;
    if bounty <= 0 || !outright || !pot::is_seven_deuce_offsuit(winner_cards.0, winner_cards.1) {
        return Ok(());
    }

    env.storage().instance().remove(&key);
    credit_player_by_seat(table, winner_seat, bounty)?;
    let winner = table
        .players
        .get(winner_seat)
        .ok_or(PokerTableError::InvalidPlayerIndex)?;
    env.events().publish(
        (Symbol::new(env, "seven_deuce_bounty_paid"), table.id),
        (table.hand_number, winner.address, bounty),
    );
    Ok(())
}

fn credit_player_by_seat(
    table: &mut TableState,
    seat: u32,
    amount: i128,
) -> Result<(), PokerTableError> {
    let mut player = table
        .players
        .get(seat)
        .ok_or(PokerTableError::InvalidPlayerIndex)?;
    player.stack += amount;
    table.players.set(seat, player);
    Ok(())
}

/// Build the best-first ranking of contenders and the set of tied winners in
/// one pass over the players.
///
/// The ZK showdown proof establishes the single overall winner; the ranking
/// places that seat first and appends the remaining non-folded players in seat
/// order. For the common case (no side pots, or the proved winner eligible
/// everywhere) this awards the entire pot to the proved winner. When side pots
/// exist that the proved winner did not contribute to, the next eligible
/// contender wins them. Tied winners are the proved winner plus every
/// non-folded seat set in `tie_mask`.
fn build_ranking_and_ties(
    env: &Env,
    table: &TableState,
    winner_seat: u32,
    tie_mask: u32,
) -> Result<(Vec<u32>, Vec<u32>), PokerTableError> {
    let mut ranking: Vec<u32> = Vec::new(env);
    ranking.push_back(winner_seat);
    let mut winners: Vec<u32> = Vec::new(env);
    for i in 0..table.players.len() {
        let p = table
            .players
            .get(i)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        if p.folded {
            continue;
        }
        let seat = p.seat_index;
        if constant_time::u32_ne(seat, winner_seat) {
            ranking.push_back(seat);
        }
        let tied = constant_time::u32_eq(seat, winner_seat)
            || constant_time::u32_ne(tie_mask & (1u32 << seat), 0);
        if tied {
            winners.push_back(seat);
        }
    }
    if winners.is_empty() {
        return Err(PokerTableError::WinnerNotEligibleForPot);
    }
    Ok((ranking, winners))
}

/// Award pot to last player standing (all others folded).
pub fn settle_fold_win(env: &Env, table: &mut TableState) -> Result<(), PokerTableError> {
    let settlement_paused = env
        .storage()
        .instance()
        .get::<crate::DataKey, bool>(&crate::DataKey::SettlementPaused(table.id))
        .unwrap_or(false);
    if settlement_paused {
        return Err(PokerTableError::ContractPaused);
    }

    if let Some(winner_seat) = last_player_standing(table) {
        pot::return_uncalled_bets(table)?;
        let total_pot = table.pot;
        let rake = (total_pot * table.config.rake_bps as i128) / 10_000;
        let winnings = total_pot - rake;
        let mut winner = table
            .players
            .get(winner_seat)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        winner.stack += winnings;
        table.players.set(winner_seat, winner.clone());
        table.pot = 0;
        table.rake_balance += rake;
        table.phase = GamePhase::Settlement;
        table.settlement_entered_ledger = env.ledger().sequence();
        table.last_action_ledger = env.ledger().sequence();

        let mut payouts: Vec<(u32, i128)> = Vec::new(env);
        payouts.push_back((winner_seat, winnings));
        history::archive_hand(env, table, &payouts, total_pot, rake, false)?;

        // Notify game hub
        let player1_won = constant_time::u32_eq(winner_seat, 0);
        game_hub::notify_end(env, &table.config.game_hub, table.session_id, player1_won);

        env.events().publish(
            (Symbol::new(env, "fold_win"), table.id),
            (winner.address.clone(), winnings),
        );
        if rake > 0 {
            env.events().publish(
                (Symbol::new(env, "rake_collected"), table.id),
                (table.hand_number, rake, table.rake_balance),
            );
        }
    }
    Ok(())
}

/// Settle Run-It-Twice pot split.
/// The pot is split based on who won each of the two runs:
/// - Same player wins both → they take the entire pot
/// - Different winners → split 50/50 (odd chip to earliest seat)
pub fn settle_rit(env: &Env, table: &mut TableState) -> Result<(), PokerTableError> {
    let settlement_paused = env
        .storage()
        .instance()
        .get::<crate::DataKey, bool>(&crate::DataKey::SettlementPaused(table.id))
        .unwrap_or(false);
    if settlement_paused {
        return Err(PokerTableError::ContractPaused);
    }

    let rit = table
        .rit_state
        .as_ref()
        .ok_or(PokerTableError::RunItTwiceNotEnabled)?;

    pot::return_uncalled_bets(table)?;
    let total_pot = table.pot;
    let rake = (total_pot * table.config.rake_bps as i128) / 10_000;
    let net_pot = total_pot - rake;
    table.rake_balance += rake;

    let winner1 = rit.run1_winner;
    let winner2 = rit.run2_winner;

    let mut payouts: Vec<(u32, i128)> = Vec::new(env);

    if constant_time::u32_eq(winner1, winner2) {
        let mut winner = table
            .players
            .get(winner1)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        winner.stack += net_pot;
        table.players.set(winner1, winner);
        payouts.push_back((winner1, net_pot));
    } else {
        let half = net_pot / 2;
        let remainder = net_pot % 2;

        let seat1 = core::cmp::min(winner1, winner2);
        let seat2 = core::cmp::max(winner1, winner2);

        let early_amount = half + remainder;
        let late_amount = half;

        let mut p1 = table
            .players
            .get(seat1)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        p1.stack += early_amount;
        table.players.set(seat1, p1);
        payouts.push_back((seat1, early_amount));

        let mut p2 = table
            .players
            .get(seat2)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        p2.stack += late_amount;
        table.players.set(seat2, p2);
        payouts.push_back((seat2, late_amount));
    }

    table.pot = 0;
    table.phase = GamePhase::Settlement;
    table.settlement_entered_ledger = env.ledger().sequence();
    table.last_action_ledger = env.ledger().sequence();

    history::archive_hand(env, table, &payouts, total_pot, rake, true)?;

    let player1_won = constant_time::u32_eq(winner1, 0) || constant_time::u32_eq(winner2, 0);
    game_hub::notify_end(env, &table.config.game_hub, table.session_id, player1_won);

    env.events().publish(
        (Symbol::new(env, "rit_settled"), table.id),
        (winner1, winner2, net_pot, rake),
    );
    if rake > 0 {
        env.events().publish(
            (Symbol::new(env, "rake_collected"), table.id),
            (table.hand_number, rake, table.rake_balance),
        );
    }

    Ok(())
}

/// Detect players who have returned after sitting out and missed blind levels.
/// Mark them as owing a dead blind before they can be dealt in again.
fn detect_and_mark_missed_blinds(table: &mut TableState) {
    let current_level = table.current_blind_level;
    
    for i in 0..table.players.len() {
        if let Some(mut p) = table.players.get(i) {
            // Skip players who are sitting out or already owe a dead blind
            if p.sitting_out || p.owes_dead_blind {
                continue;
            }
            
            // If player has posted blinds before and the current level is higher,
            // they missed blind levels and owe a dead blind
            if let Some(last_posted) = p.last_blind_posted {
                if last_posted < current_level {
                    p.owes_dead_blind = true;
                    table.players.set(i, p);
                }
            }
        }
    }
}

/// Post a dead blind for a returning player. Dead blinds are added to the pot
/// but do NOT count toward the player's committed amount (they cannot win
/// money they didn't commit to the hand). This satisfies the blind obligation
/// without giving the player equity in the pot.
pub fn post_dead_blind(
    table: &mut TableState,
    seat: u32,
) -> Result<(), PokerTableError> {
    let mut player = table
        .players
        .get(seat)
        .ok_or(PokerTableError::InvalidPlayerIndex)?;
    
    if !player.owes_dead_blind {
        return Ok(()); // Nothing to post
    }
    
    // Dead blind amount is the big blind at the current level
    let level = current_blind_level(table)?;
    let dead_blind_amount = level.big_blind;
    
    let actual = if player.stack < dead_blind_amount {
        // Player can only post what they have
        player.all_in = true;
        player.stack
    } else {
        dead_blind_amount
    };
    
    if actual > 0 {
        player.stack -= actual;
        table.pot += actual;
        // Note: we do NOT add to player.committed — dead blinds are not
        // eligible to win back. They're essentially a penalty for missing blinds.
    }
    
    // Clear the obligation
    player.owes_dead_blind = false;
    player.last_blind_posted = Some(table.current_blind_level);
    table.players.set(seat, player);
    
    Ok(())
}
