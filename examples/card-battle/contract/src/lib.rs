#![no_std]

use soroban_sdk::{contract, contracterror, contractimpl, contracttype, symbol_short, Address, Env, Symbol};
use stellar_zk_cards::Card;

const LAST_BATTLE: Symbol = symbol_short!("LAST_BTL");

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum BattleError {
    InvalidCard = 1,
    SameCard = 2,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BattleResult {
    pub player_one: Address,
    pub player_two: Address,
    pub card_one: Card,
    pub card_two: Card,
    pub winner: Address,
}

#[contract]
pub struct CardBattleContract;

#[contractimpl]
impl CardBattleContract {
    /// Resolve a high-card battle between two players using `stellar_zk_cards::Card`.
    /// Higher rank wins; ties on rank break by suit (Spades > Hearts > Diamonds > Clubs).
    pub fn play(
        env: Env,
        player_one: Address,
        card_one_raw: u32,
        player_two: Address,
        card_two_raw: u32,
    ) -> Result<BattleResult, BattleError> {
        player_one.require_auth();
        player_two.require_auth();

        let card_one = Card { value: card_one_raw };
        let card_two = Card { value: card_two_raw };

        if !card_one.is_valid() || !card_two.is_valid() {
            return Err(BattleError::InvalidCard);
        }
        if card_one.value == card_two.value {
            return Err(BattleError::SameCard);
        }

        let one_wins = (card_one.rank(), card_one.suit()) > (card_two.rank(), card_two.suit());
        let winner = if one_wins {
            player_one.clone()
        } else {
            player_two.clone()
        };

        let result = BattleResult {
            player_one,
            player_two,
            card_one,
            card_two,
            winner,
        };
        env.storage().instance().set(&LAST_BATTLE, &result);
        Ok(result)
    }

    pub fn last_battle(env: Env) -> Option<BattleResult> {
        env.storage().instance().get(&LAST_BATTLE)
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use soroban_sdk::testutils::Address as _;
    use stellar_zk_cards::DECK_SIZE;

    #[test]
    fn higher_rank_wins_and_stores_result() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(CardBattleContract, ());
        let client = CardBattleContractClient::new(&env, &contract_id);

        let p1 = Address::generate(&env);
        let p2 = Address::generate(&env);
        let ace_spades = Card::new(3, 12).value;
        let king_hearts = Card::new(2, 11).value;

        let res = client.play(&p1, &ace_spades, &p2, &king_hearts);
        assert_eq!(res.winner, p1);
        assert_eq!(client.last_battle().unwrap().winner, p1);
    }

    #[test]
    fn rejects_out_of_range_card() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(CardBattleContract, ());
        let client = CardBattleContractClient::new(&env, &contract_id);

        let p1 = Address::generate(&env);
        let p2 = Address::generate(&env);
        let res = client.try_play(&p1, &DECK_SIZE, &p2, &0);
        assert_eq!(res, Err(Ok(BattleError::InvalidCard)));
    }
}
