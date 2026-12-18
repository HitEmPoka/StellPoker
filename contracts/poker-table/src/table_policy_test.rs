//! Tests for the buy-in floor (#915), creation limits and bond (#914).
//! Written but not executed, per the request.

#![cfg(test)]

extern crate std;

use crate::table_policy::CreationPolicy;
use crate::types::*;
use crate::{PokerTableContract, PokerTableContractClient};
use soroban_sdk::{
    contract, contractimpl,
    testutils::Address as _,
    token::{StellarAssetClient, TokenClient},
    Address, Env,
};

#[contract]
pub struct PolicyHubMock;

#[contractimpl]
impl PolicyHubMock {
    pub fn start_game(_env: Env, _g: Address, _s: u32, _a: Address, _b: Address, _x: i128, _y: i128) {}
    pub fn end_game(_env: Env, _s: u32, _w: bool) {}
}

struct P<'a> {
    env: Env,
    client: PokerTableContractClient<'a>,
    token: TokenClient<'a>,
    token_admin: StellarAssetClient<'a>,
    admin: Address,
}

fn setup() -> P<'static> {
    let env = Env::default();
    env.mock_all_auths();
    env.cost_estimate().budget().reset_unlimited();
    let contract_id = env.register(PokerTableContract, ());
    let client = PokerTableContractClient::new(&env, &contract_id);
    let sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let token = TokenClient::new(&env, &sac.address());
    let token_admin = StellarAssetClient::new(&env, &sac.address());
    let admin = Address::generate(&env);
    P { env, client, token, token_admin, admin }
}

// Big blind 10, so the default floor is 20 * 10 = 200.
fn cfg(p: &P) -> TableConfig {
    TableConfig {
        token: p.token.address.clone(),
        min_buy_in: 100,
        max_buy_in: 10_000,
        betting_structure: BettingStructure::NoLimit,
        blinds_schedule: BlindsSchedule::fixed(&p.env, 5, 10),
        min_players: 2,
        max_players: 6,
        timeout_ledgers: 100,
        committee: Address::generate(&p.env),
        verifier: p.env.register(crate::verifier::ZkVerifierContract, ()),
        game_hub: p.env.register(PolicyHubMock, ()),
        rake_bps: 0,
        max_rebuys: 0,
        jackpot_rake_share_bps: 0,
        min_bad_beat_category: 7,
        min_bad_beat_rank: 12,
        street_time_limit: OptionalStreetTimeLimit::None,
        treasury: None,
        dead_chip_timeout_ledgers: 0,
        reclaim_period_ledgers: 0,
    }
}

fn funded(p: &P, amount: i128) -> Address {
    let a = Address::generate(&p.env);
    p.token_admin.mint(&a, &amount);
    a
}

#[test]
fn buy_in_below_20_big_blinds_reverts() {
    let p = setup();
    let t = p.client.create_table(&p.admin, &cfg(&p));
    let player = funded(&p, 1_000);
    let r = p.client.try_join_table(&t, &player, &199);
    assert_eq!(r, Err(Ok(PokerTableError::BuyInBelowMinimum)));
}

#[test]
fn buy_in_of_exactly_20_big_blinds_is_accepted() {
    let p = setup();
    let t = p.client.create_table(&p.admin, &cfg(&p));
    let player = funded(&p, 1_000);
    assert!(p.client.try_join_table(&t, &player, &200).is_ok());
    assert_eq!(p.client.get_min_buy_in(&t), 200);
}

#[test]
fn table_can_opt_into_a_lower_minimum() {
    let p = setup();
    let t = p.client.create_table(&p.admin, &cfg(&p));
    p.client.set_min_buy_in_bb(&t, &10);
    // 10 BB = 100, which equals the configured min_buy_in.
    let player = funded(&p, 1_000);
    assert!(p.client.try_join_table(&t, &player, &100).is_ok());
}

#[test]
fn creation_beyond_per_account_cap_reverts() {
    let p = setup();
    p.client.set_creation_policy(&p.admin, &CreationPolicy {
        bond: 0,
        max_open_per_account: 1,
        max_per_window: 0,
        window_ledgers: 0,
    });
    p.client.create_table(&p.admin, &cfg(&p));
    let r = p.client.try_create_table(&p.admin, &cfg(&p));
    assert_eq!(r, Err(Ok(PokerTableError::TableCreationLimitReached)));
}

#[test]
fn creation_bond_is_escrowed_on_create() {
    let p = setup();
    p.client.set_creation_policy(&p.admin, &CreationPolicy {
        bond: 500,
        max_open_per_account: 0,
        max_per_window: 0,
        window_ledgers: 0,
    });
    p.token_admin.mint(&p.admin, &500);
    let before = p.token.balance(&p.admin);
    p.client.create_table(&p.admin, &cfg(&p));
    assert_eq!(p.token.balance(&p.admin), before - 500);
}
