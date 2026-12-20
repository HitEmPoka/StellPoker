use soroban_sdk::{Address, Env, Symbol};

use crate::constant_time;
use crate::game;
use crate::history;
use crate::types::*;

/// Process a player's betting action.
pub fn process_action(
    env: &Env,
    table: &mut TableState,
    player: &Address,
    action: &Action,
) -> Result<(), PokerTableError> {
    let betting_paused = env
        .storage()
        .instance()
        .get::<crate::DataKey, bool>(&crate::DataKey::BettingPaused(table.id))
        .unwrap_or(false);
    if betting_paused {
        return Err(PokerTableError::ContractPaused);
    }

    let (seat, mut p, current_bet) = find_player_and_max_bet(env, table, player)?;
    if constant_time::u32_ne(seat, table.current_turn) {
        return Err(PokerTableError::NotYourTurn);
    }
    if p.folded {
        return Err(PokerTableError::PlayerAlreadyFolded);
    }
    if p.all_in {
        return Err(PokerTableError::PlayerAlreadyAllIn);
    }

    let pot_before = table.pot;
    table.action_reopened = false;
    table.acted_seats |= 1u32 << seat;
    if matches!(table.phase, GamePhase::Preflop)
        && game::big_blind_seat(table).ok() == Some(seat)
    {
        table.bb_action_taken = true;
    }

    match action {
        Action::Fold => {
            p.folded = true;
            table.players.set(seat, p.clone());

            // Check if only one player remains
            if game::active_player_count(table) == 1 {
                emit_action(env, table, player, action, 0);
                history::record_action(env, table, seat, action, 0);
                game::settle_fold_win(env, table)?;
                return Ok(());
            }
        }
        Action::Check => {
            if p.bet_this_round != current_bet {
                return Err(PokerTableError::MustCallOrFold);
            }
        }
        Action::Call => {
            let to_call = current_bet - p.bet_this_round;
            if to_call <= 0 {
                return Err(PokerTableError::NothingToCall);
            }
            let actual = core::cmp::min(to_call, p.stack);

            p.stack -= actual;
            p.bet_this_round += actual;
            p.committed += actual;
            table.pot += actual;

            if p.stack == 0 {
                p.all_in = true;
            }
            table.players.set(seat, p.clone());
        }
        Action::Bet(amount) => {
            if current_bet != 0 {
                return Err(PokerTableError::CannotBetWhenOutstandingBet);
            }
            let big_blind = game::current_blind_level(table)?.big_blind;
            if *amount < big_blind {
                return Err(PokerTableError::BetTooSmall);
            }
            if *amount > p.stack {
                return Err(PokerTableError::NotEnoughChips);
            }

            match table.config.betting_structure {
                BettingStructure::NoLimit => {}
                BettingStructure::PotLimit => {
                    if *amount > table.pot {
                        return Err(PokerTableError::ExceedsPotLimit);
                    }
                }
                BettingStructure::FixedLimit(ref cfg) => {
                    let allowed_bet = match table.phase {
                        GamePhase::Preflop | GamePhase::Flop => cfg.small_bet,
                        _ => cfg.big_bet,
                    };
                    if *amount != allowed_bet {
                        return Err(PokerTableError::InvalidFixedLimitBet);
                    }
                }
            }

            p.stack -= *amount;
            p.bet_this_round += *amount;
            p.committed += *amount;
            table.pot += *amount;
            table.last_raise_size = *amount;
            table.last_full_raise_size = *amount;
            table.action_reopened = true;
            table.acted_seats = 1u32 << seat;

            if p.stack == 0 {
                p.all_in = true;
            }
            table.players.set(seat, p.clone());
        }
        Action::Raise(_) => {
            return Err(PokerTableError::AmbiguousRaiseIntent);
        }
        Action::RaiseBy(increment) => {
            apply_raise(env, table, seat, &mut p, current_bet, *increment)?;
        }
        Action::RaiseTo(total) => {
            let increment = total
                .checked_sub(current_bet)
                .ok_or(PokerTableError::IllegalRaiseIncrement)?;
            apply_raise(env, table, seat, &mut p, current_bet, increment)?;
        }
        Action::AllIn => {
            let amount = p.stack;
            let previous_bet = current_bet;
            p.stack = 0;
            p.bet_this_round += amount;
            p.committed += amount;
            table.pot += amount;
            p.all_in = true;
            let effective_increment = p.bet_this_round - previous_bet;
            if effective_increment > 0 {
                table.last_raise_size = effective_increment;
                let full_raise = core::cmp::max(
                    table.last_full_raise_size,
                    game::current_blind_level(table)?.big_blind,
                );
                if effective_increment >= full_raise {
                    table.last_full_raise_size = effective_increment;
                    table.action_reopened = true;
                    table.acted_seats = 1u32 << seat;
                } else {
                    table.action_reopened = false;
                }
            } else {
                table.action_reopened = false;
            }
            table.players.set(seat, p.clone());
        }
    }

    // A river bet, raise or all-in that tops the highest bet makes this seat
    // the one to show first at showdown (#866).
    if matches!(table.phase, GamePhase::River) && p.bet_this_round > current_bet {
        env.storage().instance().set(
            &DataKey::LastAggressor(table.id),
            &(table.hand_number, seat),
        );
    }

    // Emit a per-action event so the frontend can react without polling. The
    // amount is the chips added to the pot by this action (0 for fold/check).
    emit_action(env, table, player, action, table.pot - pot_before);
    history::record_action(env, table, seat, action, table.pot - pot_before);

    table.last_action_ledger = env.ledger().sequence();
    // Reset action deadline for the next player
    table.action_deadline = env.ledger().sequence() + table.config.timeout_ledgers;

    // Only the actor's bet can have changed, so the round's highest bet is
    // known without another pass over the players.
    let round_max = core::cmp::max(current_bet, p.bet_this_round);
    advance_turn(env, table, round_max)
}

/// Validate and apply a raise with an explicit `increment` over `current_bet` (#868).
fn apply_raise(
    env: &Env,
    table: &mut TableState,
    seat: u32,
    p: &mut PlayerState,
    current_bet: i128,
    increment: i128,
) -> Result<(), PokerTableError> {
    // Enforce straddle re-raise rights: when the active straddle is live-only
    // but `allow_reraise` is false, the straddler cannot re-raise.
    if env
        .storage()
        .instance()
        .get::<DataKey, ActiveStraddle>(&DataKey::ActiveStraddleState(table.id))
        .map(|a| a.seat == seat && !a.allow_reraise)
        .unwrap_or(false)
    {
        // Only allow the forced reraise restriction during Preflop where the straddle matters
        if matches!(table.phase, GamePhase::Preflop) {
            return Err(PokerTableError::RaiseTooSmall);
        }
    }
    if increment <= 0 {
        return Err(PokerTableError::IllegalRaiseIncrement);
    }
    let to_call = current_bet - p.bet_this_round;
    // `increment` comes straight from the caller, so the sum can overflow;
    // an amount that large is simply more chips than anyone has.
    let total_needed = to_call
        .checked_add(increment)
        .ok_or(PokerTableError::NotEnoughChips)?;
    // Branch validation on whether the current street has an outstanding bet:
    // on a bet-less street the minimum opening bet is one big blind,
    // whereas a raise over an existing bet must be at least the last
    // full raise size (or one big blind if no raise has happened yet).
    let current_big_blind = game::current_blind_level(table)?.big_blind;
    let min_raise = if current_bet == 0 {
        current_big_blind
    } else {
        core::cmp::max(table.last_raise_size, current_big_blind)
    };
    if increment < min_raise {
        return Err(PokerTableError::RaiseTooSmall);
    }
    if total_needed > p.stack {
        return Err(PokerTableError::NotEnoughChips);
    }

    match table.config.betting_structure {
        BettingStructure::NoLimit => {}
        BettingStructure::PotLimit => {
            let max_raise = table.pot.saturating_add(to_call);
            if increment > max_raise {
                return Err(PokerTableError::ExceedsPotLimit);
            }
        }
        BettingStructure::FixedLimit(ref cfg) => {
            let allowed_bet = match table.phase {
                GamePhase::Preflop | GamePhase::Flop => cfg.small_bet,
                _ => cfg.big_bet,
            };
            if increment != allowed_bet {
                return Err(PokerTableError::InvalidFixedLimitBet);
            }
        }
    }

    p.stack -= total_needed;
    p.bet_this_round += total_needed;
    p.committed += total_needed;
    table.pot += total_needed;
    table.last_raise_size = increment;
    let full_raise = core::cmp::max(table.last_full_raise_size, current_big_blind);
    if increment >= full_raise {
        table.last_full_raise_size = increment;
        table.action_reopened = true;
        table.acted_seats = 1u32 << seat;
    } else {
        table.action_reopened = false;
    }

    if p.stack == 0 {
        p.all_in = true;
    }
    table.players.set(seat, p.clone());
    Ok(())
}

/// Publish a `player_action` event describing a betting move. Topic carries the
/// action type symbol; data is `(player, amount_added)`.
fn emit_action(env: &Env, table: &TableState, player: &Address, action: &Action, amount: i128) {
    let label = match action {
        Action::Fold => "fold",
        Action::Check => "check",
        Action::Call => "call",
        Action::Bet(_) => "bet",
        Action::Raise(_) | Action::RaiseTo(_) | Action::RaiseBy(_) => "raise",
        Action::AllIn => "all_in",
    };
    env.events().publish(
        (
            Symbol::new(env, "player_action"),
            table.id,
            Symbol::new(env, label),
        ),
        (player.clone(), amount),
    );
}

/// Reset betting state for a new round.
pub fn reset_round(env: &Env, table: &mut TableState) -> Result<(), PokerTableError> {
    // Reset minimum raise size to one big blind for the new betting round.
    table.last_raise_size = match table.config.betting_structure {
        BettingStructure::FixedLimit(ref cfg) => match table.phase {
            GamePhase::Preflop | GamePhase::Flop => cfg.small_bet,
            _ => cfg.big_bet,
        },
        _ => game::current_blind_level(table)?.big_blind,
    };
    table.last_full_raise_size = table.last_raise_size;
    table.acted_seats = 0;
    table.action_reopened = false;
    table.bb_action_taken = false;

    let num_players = table.players.len() as u32;
    if num_players == 0 {
        return Err(PokerTableError::NotEnoughPlayers);
    }

    // One pass from the seat after the dealer clears every bet (writing back
    // only players whose bet changed) and finds the first player to act.
    let mut seat = (table.dealer_seat + 1) % num_players;
    let mut first_to_act: Option<u32> = None;
    for _ in 0..num_players {
        let mut p = table
            .players
            .get(seat)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        if first_to_act.is_none() && !p.folded && !p.all_in && !p.sitting_out && p.stack > 0 && !p.owes_dead_blind {
            first_to_act = Some(seat);
        }
        if p.bet_this_round != 0 {
            p.bet_this_round = 0;
            table.players.set(seat, p);
        }
        seat = (seat + 1) % num_players;
    }

    if let Some(first) = first_to_act {
        table.current_turn = first;
    }
    skip_round_if_all_in(env, table)
}

/// Run out the board when no bet can be made: at most one player can still
/// act and they have already matched the highest bet, so everyone else is
/// all in or folded. Moves on to the next reveal (or showdown) phase, so each
/// remaining street is still dealt with its own reveal proof.
///
/// Otherwise the turn moves to the first player from `current_turn` on who
/// can act, so a seat that is already all in is never left holding it.
pub(crate) fn skip_round_if_all_in(
    env: &Env,
    table: &mut TableState,
) -> Result<(), PokerTableError> {
    let num_players = table.players.len();
    let mut max_bet: i128 = 0;
    let mut can_act: u32 = 0;
    let mut actor_bet: i128 = 0;
    let mut first_actor: Option<u32> = None;
    for k in 0..num_players {
        let seat = (table.current_turn + k) % num_players;
        let p = table
            .players
            .get(seat)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        max_bet = core::cmp::max(max_bet, p.bet_this_round);
        if !p.folded && !p.all_in && !p.sitting_out && p.stack > 0 {
            can_act += 1;
            actor_bet = p.bet_this_round;
            first_actor.get_or_insert(seat);
        }
    }
    if can_act == 0 || (can_act == 1 && actor_bet >= max_bet) {
        return advance_to_next_phase(env, table);
    }
    if let Some(seat) = first_actor {
        table.current_turn = seat;
    }
    Ok(())
}

/// Advance to the next player's turn, or end the betting round.
///
/// `round_max` is the highest bet this round. A single pass finds the next
/// player to act and checks whether everyone who can still act has matched it.
fn advance_turn(env: &Env, table: &mut TableState, round_max: i128) -> Result<(), PokerTableError> {
    let num_players = table.players.len() as u32;
    if num_players == 0 {
        return Err(PokerTableError::NotEnoughPlayers);
    }
    let mut seat = (table.current_turn + 1) % num_players;
    let mut next: Option<u32> = None;
    let mut round_complete = true;

    if matches!(table.phase, GamePhase::Preflop) {
        if let Ok(bb_seat) = game::big_blind_seat(table) {
            if let Some(bb) = table.players.get(bb_seat) {
                if !bb.folded
                    && !bb.all_in
                    && !bb.sitting_out
                    && bb.stack > 0
                    && !table.bb_action_taken
                {
                    round_complete = false;
                    next = Some(bb_seat);
                }
            }
        }
    }

    for _ in 0..num_players {
        let p = table
            .players
            .get(seat)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        if next.is_none() && !p.folded && !p.all_in && !p.sitting_out && p.stack > 0 && !p.owes_dead_blind {
            next = Some(seat);
        }
        let has_acted = (table.acted_seats & (1u32 << seat)) != 0;
        let matched_or_out =
            p.folded
                || p.all_in
                || p.sitting_out
                || p.stack == 0
                || p.bet_this_round == round_max
                || (!table.action_reopened && has_acted);
        if !matched_or_out {
            round_complete = false;
        }
        seat = (seat + 1) % num_players;
    }

    if round_complete {
        advance_to_next_phase(env, table)?;
    } else {
        // With no one left to act the loop ends back on the seat after the
        // current turn, matching the previous fallback.
        table.current_turn = next.unwrap_or(seat);
    }
    Ok(())
}

/// Check if exactly 2 non-folded players are both all-in (heads-up all-in).
fn is_heads_up_all_in(table: &TableState) -> bool {
    let mut non_folded: u32 = 0;
    let mut all_in_count: u32 = 0;
    for i in 0..table.players.len() {
        if let Some(p) = table.players.get(i) {
            if !p.folded {
                non_folded += 1;
                if p.all_in {
                    all_in_count += 1;
                }
            }
        }
    }
    non_folded == 2 && all_in_count == 2
}

/// Advance to the next game phase, checking for Run-It-Twice condition.
pub(crate) fn advance_to_next_phase(
    env: &Env,
    table: &mut TableState,
) -> Result<(), PokerTableError> {
    // If only one player left, settle immediately
    if game::active_player_count(table) == 1 {
        game::settle_fold_win(env, table)?;
        return Ok(());
    }

    // Check for RIT condition: 2 players heads-up both all-in, RIT not yet decided
    if table.rit_state.is_none()
        && is_heads_up_all_in(table)
        && !matches!(table.phase, GamePhase::River)
    {
        table.phase = GamePhase::AwaitingRunItTwice;
        table.last_action_ledger = env.ledger().sequence();
        // No action deadline during RIT decision (committee phases)
        table.action_deadline = 0;
        env.events().publish(
            (Symbol::new(env, "phase_change"), table.id),
            table.phase.clone(),
        );
        return Ok(());
    }

    // If RIT is active, handle special phase transitions
    if let crate::types::OptionalRitState::Some(ref rit) = table.rit_state {
        if rit.active {
            if matches!(table.phase, GamePhase::River) {
                // River completes -> go to appropriate showdown phase
                table.phase = if rit.current_run == 2 {
                    GamePhase::ShowdownRun2
                } else {
                    GamePhase::ShowdownRun1
                };
                table.last_action_ledger = env.ledger().sequence();
                table.action_deadline = 0;
                env.events().publish(
                    (Symbol::new(env, "phase_change"), table.id),
                    table.phase.clone(),
                );
                return Ok(());
            }
            // For RIT phases, skip betting (all-in) and go straight to next deal
            table.phase = match table.phase {
                GamePhase::Preflop => GamePhase::DealingFlop,
                GamePhase::Flop => GamePhase::DealingTurn,
                GamePhase::Turn => GamePhase::DealingRiver,
                _ => return Ok(()),
            };
            table.last_action_ledger = env.ledger().sequence();
            table.action_deadline = 0;
            env.events().publish(
                (Symbol::new(env, "phase_change"), table.id),
                table.phase.clone(),
            );
            return Ok(());
        }
    }

    table.phase = match table.phase {
        GamePhase::Preflop => GamePhase::DealingFlop,
        GamePhase::Flop => GamePhase::DealingTurn,
        GamePhase::Turn => GamePhase::DealingRiver,
        GamePhase::River => GamePhase::Showdown,
        _ => return Ok(()),
    };
    table.last_action_ledger = env.ledger().sequence();
    // No action deadline during committee phases (Dealing/Reveal/Showdown)
    table.action_deadline = 0;

    env.events().publish(
        (Symbol::new(env, "phase_change"), table.id),
        table.phase.clone(),
    );
    Ok(())
}

/// Find `player`'s seat and record, and the highest bet this round, in one
/// pass over the players.
fn find_player_and_max_bet(
    env: &Env,
    table: &TableState,
    player: &Address,
) -> Result<(u32, PlayerState, i128), PokerTableError> {
    let mut found: Option<PlayerState> = None;
    let mut max_bet: i128 = 0;
    for i in 0..table.players.len() {
        let p = table
            .players
            .get(i)
            .ok_or(PokerTableError::InvalidPlayerIndex)?;
        if p.bet_this_round > max_bet {
            max_bet = p.bet_this_round;
        }
        if found.is_none() && constant_time::address_eq(env, &p.address, player) {
            found = Some(p);
        }
    }
    let p = found.ok_or(PokerTableError::PlayerNotAtTable)?;
    Ok((p.seat_index, p, max_bet))
}

/// Clamps a requested bet/raise amount to the player's effective stack depth (#872).
pub fn clamp_to_effective_stack(requested: i128, stack: i128) -> i128 {
    if requested <= 0 || stack <= 0 {
        return 0;
    }
    core::cmp::min(requested, stack)
}

#[cfg(test)]
mod stack_depth_tests {
    use super::clamp_to_effective_stack;

    #[test]
    fn clamps_over_bet_to_effective_stack_and_preserves_exact_stack() {
        assert_eq!(clamp_to_effective_stack(500, 1_000), 500);
        assert_eq!(clamp_to_effective_stack(1_000, 1_000), 1_000);
        assert_eq!(clamp_to_effective_stack(2_500, 1_000), 1_000);
        assert_eq!(clamp_to_effective_stack(-50, 1_000), 0);
    }
}
