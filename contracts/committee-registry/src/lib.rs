#![no_std]
#![allow(deprecated)]
//! Committee Registry Soroban contract.
//!
//! Exposes the on-chain committee registry API used by StellPoker.


use soroban_sdk::{
    contract, contractimpl, contracttype, token, Address, BytesN, Env, Symbol, Vec,
};

mod constant_time;

#[cfg(test)]
mod slashing_sim_test;

/// Committee Registry contract.
///
/// Manages MPC committee membership, staking bonds, and slashing hooks.
/// The committee is responsible for:
/// - Shuffling the deck via MPC
/// - Generating ZK proofs via coNoir
/// - Delivering private cards to players
/// - Responding to reveal requests within timeout
#[contract]
pub struct CommitteeRegistryContract;

#[contracttype]
#[derive(Clone, Debug)]
/// Struct committee member.
pub struct CommitteeMember {
    pub address: Address,
    pub stake: i128,
    pub endpoint: soroban_sdk::String, // MPC node endpoint URL
    pub region: soroban_sdk::String,   // Geographic region (e.g., us-east-1)
    /// Cloud/infrastructure operator (e.g., aws, gcp, bare-metal). Empty
    /// string means not yet declared; set via `set_operator` after
    /// registration (#577). Geographic diversity enforcement at
    /// `create_epoch` only compares operators when both sides have
    /// declared one.
    pub operator: soroban_sdk::String,
    pub active: bool,
    pub slash_count: u32,
    /// Total stake delegated to this node by external delegators.
    pub total_delegated_stake: i128,
    /// Accumulated rewards per unit of delegated stake, scaled by REWARD_SCALE.
    /// Increases monotonically whenever fees are distributed to this node.
    pub rewards_per_stake: i128,
    /// Node-operator fee rate in basis points (0–10000). The node keeps this
    /// fraction of any fee distribution; the remainder goes to delegators.
    pub fee_rate_bps: u32,
}

#[contracttype]
#[derive(Clone, Debug)]
/// Struct committee epoch.
pub struct CommitteeEpoch {
    pub epoch_id: u32,
    pub members: Vec<Address>,
    pub threshold: u32, // Minimum members needed (2 of 3)
    pub start_ledger: u32,
    pub end_ledger: u32, // 0 = no end (current epoch)
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
/// Enum game phase.
pub enum GamePhase {
    /// Deal.
    Deal,
    /// Reveal.
    Reveal,
    /// Showdown.
    Showdown,
}

#[contracttype]
#[derive(Clone, Debug)]
/// Struct game liveness.
pub struct GameLiveness {
    pub game_id: u32,
    pub phase: GamePhase,
    pub last_progress_ledger: u32,
    pub affected_players: Vec<Address>,
    pub resolved: bool,
}

#[contracttype]
#[derive(Clone, Debug)]
/// Struct timeout config.
pub struct TimeoutConfig {
    pub deal_ledgers: u32,
    pub reveal_ledgers: u32,
    pub showdown_ledgers: u32,
}

/// Snapshot of the fee pool: what is waiting to be split, what has been
/// credited to nodes but not yet withdrawn, and the lifetime total.
#[contracttype]
#[derive(Clone, Debug)]
pub struct FeePoolState {
    /// Rake deposited but not yet split among the active nodes.
    pub undistributed: i128,
    /// Credited to nodes and awaiting withdrawal.
    pub pending: i128,
    /// Total credited to nodes over the registry's lifetime.
    pub total_distributed: i128,
    /// Minimum balance a node must have accrued before it can withdraw.
    pub min_withdrawal: i128,
}

#[contracttype]
#[derive(Clone, Debug)]
/// Enum registry key.
pub enum RegistryKey {
    /// Admin.
    Admin,
    /// Stake token.
    StakeToken,
    /// Min stake.
    MinStake,
    /// Member.
    Member(Address),
    /// Current epoch.
    CurrentEpoch,
    /// Epoch.
    Epoch(u32),
    SlashEvent(u32), // slash event counter
    /// Timeout config.
    TimeoutConfig,
    /// Game.
    Game(u32),
    /// Paused.
    Paused,
    /// All members.
    AllMembers,
    /// Rake deposited but not yet split among active nodes.
    FeePool,
    /// Rake credited to a node, awaiting withdrawal.
    PendingReward(Address),
    /// Sum of all `PendingReward` entries, so the split between stake and fees
    /// in the contract's token balance is readable without a scan.
    PendingTotal,
    /// Lifetime total credited to nodes.
    TotalDistributed,
    /// Minimum accrued balance before a node may withdraw.
    MinWithdrawal,
    /// Delegation record: (delegator, node).
    Delegation(Address, Address),
    /// List of delegators for a node.
    NodeDelegators(Address),
    /// Pending undelegation: (delegator, node).
    PendingUndelegation(Address, Address),
    /// Cooldown period in ledgers for undelegation.
    DelegationCooldown,
    /// Stake unbonding request: (node).
    StakeUnbonding(Address),
    /// SHA-256 transcript hash of a member's Feldman key-ceremony commitments
    /// (#884): (member). Set once per registration by `set_commitment_hash`.
    CommitmentHash(Address),
}

/// A delegation from a delegator to an MPC node.
#[contracttype]
#[derive(Clone, Debug)]
pub struct DelegationRecord {
    pub amount: i128,
    /// Snapshot of `rewards_per_stake` at last checkpoint.
    pub debt_snapshot: i128,
    /// Rewards accumulated but not yet claimed.
    pub pending_rewards: i128,
}

/// A pending undelegation awaiting cooldown.
#[contracttype]
#[derive(Clone, Debug)]
pub struct UndelegationRequest {
    pub amount: i128,
    pub unlock_ledger: u32,
}

/// A pending stake unbonding for a node operator.
#[contracttype]
#[derive(Clone, Debug)]
pub struct StakeUnbondingRequest {
    pub amount: i128,
    pub unlock_ledger: u32,
}

/// Fixed-point scale for `rewards_per_stake`. Using 1e12 gives sub-stroop
/// precision even for nodes with only a few hundred delegators.
const REWARD_SCALE: i128 = 1_000_000_000_000;

#[contractimpl]
impl CommitteeRegistryContract {
    /// Initialize the registry.
    ///
    /// * `delegation_cooldown_ledgers` — number of ledgers a delegator must
    ///   wait between calling `undelegate` and being able to `withdraw_undelegation`.
    ///   A value of 0 disables the cooldown (useful for tests).
    pub fn initialize(
        env: Env,
        admin: Address,
        stake_token: Address,
        min_stake: i128,
        delegation_cooldown_ledgers: u32,
    ) {
        admin.require_auth();
        assert!(
            !env.storage().instance().has(&RegistryKey::Admin),
            "already initialized"
        );

        env.storage().instance().set(&RegistryKey::Admin, &admin);
        env.storage()
            .instance()
            .set(&RegistryKey::StakeToken, &stake_token);
        env.storage()
            .instance()
            .set(&RegistryKey::MinStake, &min_stake);
        env.storage().instance().set(
            &RegistryKey::TimeoutConfig,
            &TimeoutConfig {
                deal_ledgers: 120,
                reveal_ledgers: 120,
                showdown_ledgers: 120,
            },
        );
        env.storage().instance().set(
            &RegistryKey::DelegationCooldown,
            &delegation_cooldown_ledgers,
        );
    }

    /// Admin configures timeout windows for the phases that depend on MPC nodes.
    pub fn set_timeout_config(
        env: Env,
        admin: Address,
        deal_ledgers: u32,
        reveal_ledgers: u32,
        showdown_ledgers: u32,
    ) {
        admin.require_auth();
        Self::require_admin(&env, &admin);
        assert!(deal_ledgers > 0, "deal timeout must be positive");
        assert!(reveal_ledgers > 0, "reveal timeout must be positive");
        assert!(showdown_ledgers > 0, "showdown timeout must be positive");

        let config = TimeoutConfig {
            deal_ledgers,
            reveal_ledgers,
            showdown_ledgers,
        };
        env.storage()
            .instance()
            .set(&RegistryKey::TimeoutConfig, &config);
        env.events().publish(
            (Symbol::new(&env, "timeout_config_updated"),),
            (deal_ledgers, reveal_ledgers, showdown_ledgers),
        );
    }

    /// Admin records the phase and affected players for a game. Poker-table or
    /// coordinator integrations call this whenever MPC-dependent progress moves.
    pub fn track_game_phase(
        env: Env,
        admin: Address,
        game_id: u32,
        phase: GamePhase,
        affected_players: Vec<Address>,
    ) {
        admin.require_auth();
        Self::require_admin(&env, &admin);
        assert!(!affected_players.is_empty(), "no affected players");

        let liveness = GameLiveness {
            game_id,
            phase: phase.clone(),
            last_progress_ledger: env.ledger().sequence(),
            affected_players: affected_players.clone(),
            resolved: false,
        };
        env.storage()
            .persistent()
            .set(&RegistryKey::Game(game_id), &liveness);
        env.events().publish(
            (Symbol::new(&env, "game_phase_tracked"), game_id),
            (phase, affected_players),
        );
    }

    /// Report an MPC node that failed to respond within the tracked phase
    /// timeout. The node is slashed immediately and the slashed amount is split
    /// among affected players; any odd stroop goes to the earliest listed player.
    pub fn report_timeout(env: Env, game_id: u32, node_id: Address) -> i128 {
        let mut game: GameLiveness = env
            .storage()
            .persistent()
            .get(&RegistryKey::Game(game_id))
            .expect("game not tracked");
        assert!(!game.resolved, "timeout already resolved");

        let config: TimeoutConfig = env
            .storage()
            .instance()
            .get(&RegistryKey::TimeoutConfig)
            .expect("not initialized");
        let timeout = Self::timeout_for_phase(&config, &game.phase);
        assert!(
            env.ledger().sequence() >= game.last_progress_ledger + timeout,
            "timeout not reached"
        );

        let slashed = Self::slash_member_stake(&env, &node_id, Symbol::new(&env, "timeout"));
        Self::redistribute_slashed_stake(&env, &game.affected_players, slashed);

        game.resolved = true;
        env.storage()
            .persistent()
            .set(&RegistryKey::Game(game_id), &game);
        env.events().publish(
            (Symbol::new(&env, "timeout_reported"), game_id),
            (node_id, game.phase, slashed),
        );
        slashed
    }

    /// Pause the registry (admin only). All mutable operations revert while paused.
    /// NOTE: for production consider a timelock or multi-sig for unpause.
    pub fn pause(env: Env, admin: Address) {
        admin.require_auth();
        let stored_admin: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::Admin)
            .expect("not initialized");
        assert!(
            constant_time::address_eq(&env, &admin, &stored_admin),
            "not admin"
        );
        env.storage().instance().set(&RegistryKey::Paused, &true);
        env.events()
            .publish((Symbol::new(&env, "registry_paused"),), admin);
    }

    /// Unpause the registry (admin only).
    /// NOTE: for production consider a timelock or multi-sig here.
    pub fn unpause(env: Env, admin: Address) {
        admin.require_auth();
        let stored_admin: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::Admin)
            .expect("not initialized");
        assert!(
            constant_time::address_eq(&env, &admin, &stored_admin),
            "not admin"
        );
        env.storage().instance().set(&RegistryKey::Paused, &false);
        env.events()
            .publish((Symbol::new(&env, "registry_unpaused"),), admin);
    }

    /// Returns true if the registry is currently paused.
    pub fn is_paused(env: Env) -> bool {
        env.storage()
            .instance()
            .get::<RegistryKey, bool>(&RegistryKey::Paused)
            .unwrap_or(false)
    }

    /// Propose a new admin (step 1 of two-step transfer).
    /// Only the current admin can propose. The new admin must accept via `accept_admin`.
    /// Emits `admin_proposed` event.
    pub fn propose_admin(env: Env, current_admin: Address, new_admin: Address) {
        current_admin.require_auth();
        let stored_admin: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::Admin)
            .expect("not initialized");
        assert!(
            constant_time::address_eq(&env, &current_admin, &stored_admin),
            "not admin"
        );

        env.storage()
            .instance()
            .set(&RegistryKey::PendingAdmin, &new_admin);

        env.events().publish(
            (Symbol::new(&env, "admin_proposed"),),
            (current_admin, new_admin.clone()),
        );
    }

    /// Accept admin role (step 2 of two-step transfer).
    /// Only the pending admin can accept. Completes the transfer.
    /// Emits `admin_transferred` event.
    pub fn accept_admin(env: Env, new_admin: Address) {
        new_admin.require_auth();

        let pending_admin: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::PendingAdmin)
            .expect("no pending admin transfer");

        assert!(
            constant_time::address_eq(&env, &new_admin, &pending_admin),
            "not pending admin"
        );

        let old_admin: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::Admin)
            .expect("not initialized");

        env.storage()
            .instance()
            .set(&RegistryKey::Admin, &new_admin);
        env.storage().instance().remove(&RegistryKey::PendingAdmin);

        env.events().publish(
            (Symbol::new(&env, "admin_transferred"),),
            (old_admin, new_admin),
        );
    }

    /// Cancel a pending admin transfer (can be called by current admin).
    /// Emits `admin_proposal_cancelled` event.
    pub fn cancel_admin_transfer(env: Env, current_admin: Address) {
        current_admin.require_auth();
        let stored_admin: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::Admin)
            .expect("not initialized");
        assert!(
            constant_time::address_eq(&env, &current_admin, &stored_admin),
            "not admin"
        );

        let pending_admin: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::PendingAdmin)
            .expect("no pending admin transfer");

        env.storage().instance().remove(&RegistryKey::PendingAdmin);

        env.events().publish(
            (Symbol::new(&env, "admin_proposal_cancelled"),),
            (current_admin, pending_admin),
        );
    }

    /// Get the current admin address.
    pub fn get_admin(env: Env) -> Address {
        env.storage()
            .instance()
            .get(&RegistryKey::Admin)
            .expect("not initialized")
    }

    /// Get the pending admin address, if any.
    pub fn get_pending_admin(env: Env) -> Option<Address> {
        env.storage().instance().get(&RegistryKey::PendingAdmin)
    }

    /// Register as a committee member with a stake and region metadata.
    pub fn register_member(
        env: Env,
        member: Address,
        stake: i128,
        endpoint: soroban_sdk::String,
        region: soroban_sdk::String,
        fee_rate_bps: u32,
    ) {
        member.require_auth();
        assert!(
            !env.storage()
                .instance()
                .get::<RegistryKey, bool>(&RegistryKey::Paused)
                .unwrap_or(false),
            "contract paused"
        );

        assert!(fee_rate_bps <= 10_000, "fee_rate_bps must be <= 10000");

        let min_stake: i128 = env
            .storage()
            .instance()
            .get(&RegistryKey::MinStake)
            .expect("not initialized");
        assert!(stake >= min_stake, "insufficient stake");

        // Transfer stake to contract
        let token_addr: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::StakeToken)
            .unwrap();
        let token = token::Client::new(&env, &token_addr);
        token.transfer(&member, &env.current_contract_address(), &stake);

        let member_state = CommitteeMember {
            address: member.clone(),
            stake,
            endpoint,
            region,
            operator: soroban_sdk::String::from_str(&env, ""),
            active: true,
            slash_count: 0,
            total_delegated_stake: 0,
            rewards_per_stake: 0,
            fee_rate_bps,
        };

        env.storage()
            .persistent()
            .set(&RegistryKey::Member(member.clone()), &member_state);

        // A fresh registration comes with a fresh key ceremony: forget the
        // transcript hash of any earlier one so it cannot be mistaken for the new
        // node's (#884).
        env.storage()
            .persistent()
            .remove(&RegistryKey::CommitmentHash(member.clone()));

        // Maintain list of all members for discovery
        let mut all_members: Vec<Address> = env
            .storage()
            .instance()
            .get(&RegistryKey::AllMembers)
            .unwrap_or_else(|| Vec::new(&env));

        let mut exists = false;
        for i in 0..all_members.len() {
            if all_members.get(i).unwrap() == member {
                exists = true;
                break;
            }
        }
        if !exists {
            all_members.push_back(member.clone());
            env.storage()
                .instance()
                .set(&RegistryKey::AllMembers, &all_members);
        }

        env.events()
            .publish((Symbol::new(&env, "member_registered"),), member);
    }

    /// Declare or update the cloud/infrastructure operator for an already-
    /// registered member (#577). Kept separate from `register_member` so
    /// existing callers of that entry point are unaffected; `operator`
    /// defaults to an empty string (not yet declared) at registration.
    pub fn set_operator(env: Env, member: Address, operator: soroban_sdk::String) {
        member.require_auth();
        let mut m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(member.clone()))
            .expect("member not registered");
        m.operator = operator;
        env.storage()
            .persistent()
            .set(&RegistryKey::Member(member.clone()), &m);
    }

    /// Record the transcript hash of the member's key-ceremony commitments
    /// (#884).
    ///
    /// `mpc-enroll generate` shares the node key with Feldman's verifiable
    /// scheme and binds the public commitments, the node id, the member address
    /// and the share count into one SHA-256 hash. Storing that hash here makes
    /// the ceremony transcript queryable on-chain (`get_commitment_hash`), so a
    /// node can confirm at session start that the commitments it holds are the
    /// ones the member enrolled with before it checks its share against them.
    ///
    /// The hash can be set once per registration: a hash that could be swapped
    /// later would let a member present commitments for shares they never
    /// dealt. Re-enrolling goes through `deregister_member` or a fresh
    /// `register_member`, both of which clear it.
    pub fn set_commitment_hash(env: Env, member: Address, hash: BytesN<32>) {
        member.require_auth();
        Self::require_not_paused(&env);

        assert!(
            env.storage()
                .persistent()
                .has(&RegistryKey::Member(member.clone())),
            "member not registered"
        );

        let key = RegistryKey::CommitmentHash(member.clone());
        assert!(
            !env.storage().persistent().has(&key),
            "commitment hash already set"
        );
        env.storage().persistent().set(&key, &hash);

        env.events()
            .publish((Symbol::new(&env, "commitment_set"), member), hash);
    }

    /// The commitment transcript hash recorded for `member`, if any (#884).
    pub fn get_commitment_hash(env: Env, member: Address) -> Option<BytesN<32>> {
        env.storage()
            .persistent()
            .get(&RegistryKey::CommitmentHash(member))
    }

    /// Withdraw stake and deregister (only when not in active epoch).
    pub fn deregister_member(env: Env, member: Address) -> i128 {
        member.require_auth();
        assert!(
            !env.storage()
                .instance()
                .get::<RegistryKey, bool>(&RegistryKey::Paused)
                .unwrap_or(false),
            "contract paused"
        );

        let mut m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(member.clone()))
            .expect("not a member");

        // Check not in active epoch
        if let Some(epoch) = Self::get_current_epoch(env.clone()) {
            for i in 0..epoch.members.len() {
                assert!(
                    constant_time::address_ne(&env, &epoch.members.get(i).unwrap(), &member),
                    "cannot deregister during active epoch"
                );
            }
        }

        let stake = m.stake;
        m.active = false;
        m.stake = 0;

        // Return stake
        let token_addr: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::StakeToken)
            .unwrap();
        let token = token::Client::new(&env, &token_addr);
        token.transfer(&env.current_contract_address(), &member, &stake);

        env.storage()
            .persistent()
            .set(&RegistryKey::Member(member.clone()), &m);

        // The node's key ceremony ends with its membership (#884).
        env.storage()
            .persistent()
            .remove(&RegistryKey::CommitmentHash(member.clone()));

        env.events()
            .publish((Symbol::new(&env, "member_deregistered"),), member);

        stake
    }

    /// Admin removes a node from committee due to threshold failures.
    /// Emits NodeDeregistered event and marks member inactive.
    pub fn deregister_node_on_failure(env: Env, admin: Address, node: Address) {
        admin.require_auth();
        let stored_admin: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::Admin)
            .expect("not initialized");
        assert!(
            constant_time::address_eq(&env, &admin, &stored_admin),
            "not admin"
        );
        assert!(
            !env.storage()
                .instance()
                .get::<RegistryKey, bool>(&RegistryKey::Paused)
                .unwrap_or(false),
            "contract paused"
        );

        let mut m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(node.clone()))
            .expect("node not registered");

        assert!(m.active, "node already inactive");

        m.active = false;
        m.slash_count = m.slash_count.saturating_add(1);

        env.storage()
            .persistent()
            .set(&RegistryKey::Member(node.clone()), &m);

        env.events().publish(
            (Symbol::new(&env, "node_deregistered"), node.clone()),
            (Symbol::new(&env, "failure_threshold"), m.slash_count),
        );
    }

    /// Admin creates a new committee epoch with selected members.
    pub fn create_epoch(env: Env, admin: Address, members: Vec<Address>, threshold: u32) -> u32 {
        admin.require_auth();
        let stored_admin: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::Admin)
            .expect("not initialized");
        assert!(
            constant_time::address_eq(&env, &admin, &stored_admin),
            "not admin"
        );
        assert!(
            !env.storage()
                .instance()
                .get::<RegistryKey, bool>(&RegistryKey::Paused)
                .unwrap_or(false),
            "contract paused"
        );
        assert!(
            members.len() >= threshold,
            "not enough members for threshold"
        );

        // Verify all members are registered and active, and collect their
        // state for the geographic/operator diversity check below.
        let mut member_states: Vec<CommitteeMember> = Vec::new(&env);
        for i in 0..members.len() {
            let addr = members.get(i).unwrap();
            let m: CommitteeMember = env
                .storage()
                .persistent()
                .get(&RegistryKey::Member(addr.clone()))
                .expect("member not registered");
            assert!(m.active, "member not active");
            member_states.push_back(m);
        }

        // #577: hard geographic diversity policy — no two members in the
        // same epoch may share a region. Operators are only compared when
        // both sides have declared one via `set_operator` (an empty string
        // means "not yet declared", not "same provider").
        for i in 0..member_states.len() {
            let mi = member_states.get(i).unwrap();
            for j in (i + 1)..member_states.len() {
                let mj = member_states.get(j).unwrap();
                assert!(
                    mi.region != mj.region,
                    "duplicate region among epoch members"
                );
                if mi.operator.len() > 0 && mj.operator.len() > 0 {
                    assert!(
                        mi.operator != mj.operator,
                        "duplicate operator among epoch members"
                    );
                }
            }
        }

        // Close previous epoch
        let prev_epoch_id: u32 = env
            .storage()
            .instance()
            .get(&RegistryKey::CurrentEpoch)
            .unwrap_or(0);

        if prev_epoch_id > 0 {
            let mut prev: CommitteeEpoch = env
                .storage()
                .persistent()
                .get(&RegistryKey::Epoch(prev_epoch_id))
                .unwrap();
            prev.end_ledger = env.ledger().sequence();
            env.storage()
                .persistent()
                .set(&RegistryKey::Epoch(prev_epoch_id), &prev);
        }

        let epoch_id = prev_epoch_id + 1;
        let epoch = CommitteeEpoch {
            epoch_id,
            members: members.clone(),
            threshold,
            start_ledger: env.ledger().sequence(),
            end_ledger: 0,
        };

        env.storage()
            .persistent()
            .set(&RegistryKey::Epoch(epoch_id), &epoch);
        env.storage()
            .instance()
            .set(&RegistryKey::CurrentEpoch, &epoch_id);

        env.events()
            .publish((Symbol::new(&env, "epoch_created"), epoch_id), members);

        epoch_id
    }

    /// Trigger a slashing event against a committee member.
    /// Called by PokerTable contract when committee fails to act within timeout.
    pub fn report_slash(env: Env, reporter: Address, member: Address, reason: Symbol) {
        reporter.require_auth();
        assert!(
            !env.storage()
                .instance()
                .get::<RegistryKey, bool>(&RegistryKey::Paused)
                .unwrap_or(false),
            "contract paused"
        );

        // In production, verify reporter is an authorized PokerTable contract
        // For v1, any address can report (admin will adjudicate)

        Self::slash_member_record(&env, &member, reason);
    }

    /// Return all registered members that are currently active.
    pub fn get_active_members(env: Env) -> Vec<CommitteeMember> {
        let all_addresses: Vec<Address> = env
            .storage()
            .instance()
            .get(&RegistryKey::AllMembers)
            .unwrap_or_else(|| Vec::new(&env));

        let mut active_members = Vec::new(&env);
        for i in 0..all_addresses.len() {
            let addr = all_addresses.get(i).unwrap();
            let m: CommitteeMember = env
                .storage()
                .persistent()
                .get(&RegistryKey::Member(addr))
                .expect("member state missing");
            if m.active {
                active_members.push_back(m);
            }
        }
        active_members
    }

    /// View the current epoch.
    pub fn get_current_epoch(env: Env) -> Option<CommitteeEpoch> {
        let epoch_id: u32 = env
            .storage()
            .instance()
            .get(&RegistryKey::CurrentEpoch)
            .unwrap_or(0);

        if epoch_id == 0 {
            return None;
        }

        env.storage()
            .persistent()
            .get(&RegistryKey::Epoch(epoch_id))
    }

    /// View a member's state.
    pub fn get_member(env: Env, member: Address) -> CommitteeMember {
        env.storage()
            .persistent()
            .get(&RegistryKey::Member(member))
            .expect("not a member")
    }

    // ========================================================================
    // Fee distribution
    //
    // Rake collected by a poker table is paid into this registry and split
    // among the active MPC nodes in proportion to their stake — the nodes that
    // have the most at risk from a slash earn the most for the work. Deposit,
    // distribution and withdrawal are three separate steps so that a table can
    // pay in cheaply, the split runs once per batch rather than once per
    // deposit, and a node chooses when to take its balance out.
    // ========================================================================

    /// Pay collected rake into the fee pool.
    ///
    /// `from` is whoever holds the rake — typically a table admin who has just
    /// called `withdraw_rake` on a poker table. The chips sit in the pool until
    /// `distribute_fees` splits them.
    pub fn deposit_rake(env: Env, from: Address, amount: i128) {
        from.require_auth();
        Self::require_not_paused(&env);
        assert!(amount > 0, "deposit must be positive");

        let token_addr: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::StakeToken)
            .expect("not initialized");
        let token = token::Client::new(&env, &token_addr);
        token.transfer(&from, &env.current_contract_address(), &amount);

        let pool = Self::fee_pool(&env) + amount;
        env.storage().instance().set(&RegistryKey::FeePool, &pool);

        env.events()
            .publish((Symbol::new(&env, "rake_deposited"),), (from, amount, pool));
    }

    /// Split the fee pool among the active committee members, proportional to
    /// stake. Returns the amount credited.
    ///
    /// Permissionless: it only moves the pool into per-node ledgers by a fixed
    /// rule, so there is nothing to gain by calling it (or by withholding it).
    ///
    /// Each node's share is `floor(pool * stake / total_stake)`. The floors
    /// leave a few stroops of dust, which stay in the pool and roll into the
    /// next distribution rather than being stranded.
    pub fn distribute_fees(env: Env) -> i128 {
        Self::require_not_paused(&env);

        let pool = Self::fee_pool(&env);
        if pool <= 0 {
            return 0;
        }

        let members = Self::get_active_members(env.clone());
        let mut total_effective: i128 = 0;
        for i in 0..members.len() {
            let m = members.get(i).unwrap();
            total_effective += m.stake + m.total_delegated_stake;
        }
        // With nobody to pay, the pool waits for the next epoch rather than
        // being burned.
        if total_effective <= 0 {
            return 0;
        }

        let mut distributed: i128 = 0;
        for i in 0..members.len() {
            let m = members.get(i).unwrap();
            let effective = m.stake + m.total_delegated_stake;
            let share = pool * effective / total_effective;
            if share <= 0 {
                continue;
            }
            Self::credit_reward(&env, &m.address, share);
            distributed += share;
        }

        // Dust from the floors rolls over.
        env.storage()
            .instance()
            .set(&RegistryKey::FeePool, &(pool - distributed));

        let total: i128 = env
            .storage()
            .instance()
            .get(&RegistryKey::TotalDistributed)
            .unwrap_or(0);
        env.storage()
            .instance()
            .set(&RegistryKey::TotalDistributed, &(total + distributed));

        let pending: i128 = env
            .storage()
            .instance()
            .get(&RegistryKey::PendingTotal)
            .unwrap_or(0);
        env.storage()
            .instance()
            .set(&RegistryKey::PendingTotal, &(pending + distributed));

        env.events().publish(
            (Symbol::new(&env, "fees_distributed"),),
            (distributed, members.len(), pool - distributed),
        );
        distributed
    }

    /// Withdraw a node's accrued fees. Returns the amount transferred.
    ///
    /// The balance must have reached `min_withdrawal`, which keeps nodes from
    /// paying more in transaction fees than a dust payout is worth. A node that
    /// has been deregistered or slashed can still withdraw what it earned while
    /// it was active.
    pub fn withdraw_rewards(env: Env, member: Address) -> i128 {
        member.require_auth();
        Self::require_not_paused(&env);

        let amount = Self::get_pending_reward(env.clone(), member.clone());
        let threshold: i128 = env
            .storage()
            .instance()
            .get(&RegistryKey::MinWithdrawal)
            .unwrap_or(0);
        assert!(amount > 0, "nothing to withdraw");
        assert!(amount >= threshold, "below minimum withdrawal");

        env.storage()
            .persistent()
            .set(&RegistryKey::PendingReward(member.clone()), &0i128);
        let pending: i128 = env
            .storage()
            .instance()
            .get(&RegistryKey::PendingTotal)
            .unwrap_or(0);
        env.storage()
            .instance()
            .set(&RegistryKey::PendingTotal, &(pending - amount));

        let token_addr: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::StakeToken)
            .expect("not initialized");
        let token = token::Client::new(&env, &token_addr);
        token.transfer(&env.current_contract_address(), &member, &amount);

        env.events()
            .publish((Symbol::new(&env, "rewards_withdrawn"),), (member, amount));
        amount
    }

    /// Set the minimum balance a node must accrue before withdrawing (admin
    /// only). `0` disables the threshold.
    pub fn set_min_withdrawal(env: Env, admin: Address, min_withdrawal: i128) {
        admin.require_auth();
        Self::require_admin(&env, &admin);
        assert!(min_withdrawal >= 0, "threshold cannot be negative");

        env.storage()
            .instance()
            .set(&RegistryKey::MinWithdrawal, &min_withdrawal);
        env.events().publish(
            (Symbol::new(&env, "min_withdrawal_updated"),),
            min_withdrawal,
        );
    }

    /// Fees credited to a node and awaiting withdrawal.
    pub fn get_pending_reward(env: Env, member: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&RegistryKey::PendingReward(member))
            .unwrap_or(0)
    }

    /// Fee pool accounting in one read.
    pub fn get_fee_pool(env: Env) -> FeePoolState {
        FeePoolState {
            undistributed: Self::fee_pool(&env),
            pending: env
                .storage()
                .instance()
                .get(&RegistryKey::PendingTotal)
                .unwrap_or(0),
            total_distributed: env
                .storage()
                .instance()
                .get(&RegistryKey::TotalDistributed)
                .unwrap_or(0),
            min_withdrawal: env
                .storage()
                .instance()
                .get(&RegistryKey::MinWithdrawal)
                .unwrap_or(0),
        }
    }

    /// Get timeout config.
    ///
    /// # Parameters
    ///
    /// # Returns
    /// - `TimeoutConfig`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn get_timeout_config(env: Env) -> TimeoutConfig {
        env.storage()
            .instance()
            .get(&RegistryKey::TimeoutConfig)
            .expect("not initialized")
    }

    /// Get game liveness.
    ///
    /// # Parameters
    /// - `game_id`: parameter
    ///
    /// # Returns
    /// - `GameLiveness`
    ///
    /// # Errors
    /// Returns an error if the operation fails.
    ///
    /// # Authorization
    /// Requires appropriate authorization.
    pub fn get_game_liveness(env: Env, game_id: u32) -> GameLiveness {
        env.storage()
            .persistent()
            .get(&RegistryKey::Game(game_id))
            .expect("game not tracked")
    }

    fn require_not_paused(env: &Env) {
        assert!(
            !env.storage()
                .instance()
                .get::<RegistryKey, bool>(&RegistryKey::Paused)
                .unwrap_or(false),
            "contract paused"
        );
    }

    fn fee_pool(env: &Env) -> i128 {
        env.storage()
            .instance()
            .get(&RegistryKey::FeePool)
            .unwrap_or(0)
    }

    /// Add `amount` to a node's withdrawable balance.
    fn credit_reward(env: &Env, member: &Address, amount: i128) {
        let key = RegistryKey::PendingReward(member.clone());
        let current: i128 = env.storage().persistent().get(&key).unwrap_or(0);
        env.storage().persistent().set(&key, &(current + amount));
    }

    fn require_admin(env: &Env, admin: &Address) {
        let stored_admin: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::Admin)
            .expect("not initialized");
        assert!(
            constant_time::address_eq(env, admin, &stored_admin),
            "not admin"
        );
    }

    fn timeout_for_phase(config: &TimeoutConfig, phase: &GamePhase) -> u32 {
        match phase {
            GamePhase::Deal => config.deal_ledgers,
            GamePhase::Reveal => config.reveal_ledgers,
            GamePhase::Showdown => config.showdown_ledgers,
        }
    }

    fn slash_member_stake(env: &Env, member: &Address, reason: Symbol) -> i128 {
        let mut m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(member.clone()))
            .expect("not a member");
        m.slash_count += 1;
        let slashed = m.stake / 2;
        m.stake -= slashed;
        m.active = false;

        // Slash delegators proportionally (same 50 % haircut).
        let mut total_delegation_slashed: i128 = 0;
        let delegators: Vec<Address> = env
            .storage()
            .persistent()
            .get(&RegistryKey::NodeDelegators(member.clone()))
            .unwrap_or_else(|| Vec::new(env));
        for i in 0..delegators.len() {
            let delegator = delegators.get(i).unwrap();
            let del_key = RegistryKey::Delegation(delegator.clone(), member.clone());
            if let Some(mut rec) = env
                .storage()
                .persistent()
                .get::<RegistryKey, DelegationRecord>(&del_key)
            {
                // Checkpoint rewards before slashing the amount.
                rec.pending_rewards += Self::calc_pending(&rec, m.rewards_per_stake);
                rec.debt_snapshot = m.rewards_per_stake;
                let slash_amount = rec.amount / 2;
                rec.amount -= slash_amount;
                total_delegation_slashed += slash_amount;
                m.total_delegated_stake -= slash_amount;
                env.storage().persistent().set(&del_key, &rec);
            }
            // Also haircut any pending (cooling-down) undelegation.
            let pend_key = RegistryKey::PendingUndelegation(delegator.clone(), member.clone());
            if let Some(mut pend) = env
                .storage()
                .persistent()
                .get::<RegistryKey, UndelegationRequest>(&pend_key)
            {
                let slash_amount = pend.amount / 2;
                pend.amount -= slash_amount;
                total_delegation_slashed += slash_amount;
                env.storage().persistent().set(&pend_key, &pend);
            }
        }

        env.events().publish(
            (Symbol::new(env, "slash_reported"), m.slash_count),
            (member.clone(), reason),
        );
        env.storage()
            .persistent()
            .set(&RegistryKey::Member(member.clone()), &m);

        // Total slashed is node stake + delegator stake haircut.
        slashed + total_delegation_slashed
    }

    fn slash_member_record(env: &Env, member: &Address, reason: Symbol) -> CommitteeMember {
        let mut m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(member.clone()))
            .expect("not a member");

        m.slash_count += 1;
        env.events().publish(
            (Symbol::new(env, "slash_reported"), m.slash_count),
            (member.clone(), reason),
        );

        if m.slash_count >= 3 {
            let slashed = m.stake / 2;
            m.stake -= slashed;
            m.active = false;
        }

        env.storage()
            .persistent()
            .set(&RegistryKey::Member(member.clone()), &m);
        m
    }

    fn redistribute_slashed_stake(env: &Env, players: &Vec<Address>, amount: i128) {
        if amount <= 0 || players.is_empty() {
            return;
        }
        let token_addr: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::StakeToken)
            .unwrap();
        let token = token::Client::new(env, &token_addr);
        let share = amount / players.len() as i128;
        let mut remainder = amount % players.len() as i128;
        for i in 0..players.len() {
            let player = players.get(i).unwrap();
            let odd = if remainder > 0 {
                remainder -= 1;
                1
            } else {
                0
            };
            token.transfer(&env.current_contract_address(), &player, &(share + odd));
        }
    }

    /// Calculate unclaimed rewards for a delegation record.
    fn calc_pending(rec: &DelegationRecord, current_rewards_per_stake: i128) -> i128 {
        if rec.amount == 0 {
            return 0;
        }
        let delta = current_rewards_per_stake - rec.debt_snapshot;
        if delta <= 0 {
            return 0;
        }
        rec.amount * delta / REWARD_SCALE
    }

    // ========================================================================
    // Delegation
    // ========================================================================

    /// Delegate tokens to an MPC node. The delegator's tokens are transferred
    /// into the contract; they earn a share of the node's fee revenue.
    pub fn delegate(env: Env, delegator: Address, node: Address, amount: i128) {
        delegator.require_auth();
        Self::require_not_paused(&env);
        assert!(amount > 0, "amount must be positive");

        let mut m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(node.clone()))
            .expect("node not registered");
        assert!(m.active, "node not active");

        let token_addr: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::StakeToken)
            .unwrap();
        let token = token::Client::new(&env, &token_addr);
        token.transfer(&delegator, &env.current_contract_address(), &amount);

        let del_key = RegistryKey::Delegation(delegator.clone(), node.clone());
        let mut rec: DelegationRecord =
            env.storage()
                .persistent()
                .get(&del_key)
                .unwrap_or(DelegationRecord {
                    amount: 0,
                    debt_snapshot: m.rewards_per_stake,
                    pending_rewards: 0,
                });

        // Checkpoint any accrued rewards before changing the amount.
        rec.pending_rewards += Self::calc_pending(&rec, m.rewards_per_stake);
        rec.debt_snapshot = m.rewards_per_stake;
        rec.amount += amount;

        env.storage().persistent().set(&del_key, &rec);

        m.total_delegated_stake += amount;
        env.storage()
            .persistent()
            .set(&RegistryKey::Member(node.clone()), &m);

        // Track delegator in the node's delegator list.
        let list_key = RegistryKey::NodeDelegators(node.clone());
        let mut delegators: Vec<Address> = env
            .storage()
            .persistent()
            .get(&list_key)
            .unwrap_or_else(|| Vec::new(&env));
        let mut found = false;
        for i in 0..delegators.len() {
            if delegators.get(i).unwrap() == delegator {
                found = true;
                break;
            }
        }
        if !found {
            delegators.push_back(delegator.clone());
            env.storage().persistent().set(&list_key, &delegators);
        }

        env.events()
            .publish((Symbol::new(&env, "delegated"),), (delegator, node, amount));
    }

    /// Start undelegating `amount` from a node. Begins a cooldown.
    pub fn undelegate(env: Env, delegator: Address, node: Address, amount: i128) {
        delegator.require_auth();
        Self::require_not_paused(&env);
        assert!(amount > 0, "amount must be positive");

        let pend_key = RegistryKey::PendingUndelegation(delegator.clone(), node.clone());
        assert!(
            !env.storage().persistent().has(&pend_key),
            "existing undelegation pending; withdraw first"
        );

        let del_key = RegistryKey::Delegation(delegator.clone(), node.clone());
        let mut rec: DelegationRecord = env
            .storage()
            .persistent()
            .get(&del_key)
            .expect("no delegation found");
        assert!(rec.amount >= amount, "insufficient delegation");

        let mut m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(node.clone()))
            .expect("node not registered");

        // Checkpoint rewards before changing amount.
        rec.pending_rewards += Self::calc_pending(&rec, m.rewards_per_stake);
        rec.debt_snapshot = m.rewards_per_stake;
        rec.amount -= amount;
        env.storage().persistent().set(&del_key, &rec);

        m.total_delegated_stake -= amount;
        env.storage()
            .persistent()
            .set(&RegistryKey::Member(node.clone()), &m);

        let cooldown: u32 = env
            .storage()
            .instance()
            .get(&RegistryKey::DelegationCooldown)
            .unwrap_or(0);

        let unlock_ledger = env.ledger().sequence() + cooldown;
        env.storage().persistent().set(
            &pend_key,
            &UndelegationRequest {
                amount,
                unlock_ledger,
            },
        );

        env.events().publish(
            (Symbol::new(&env, "undelegated"),),
            (delegator, node, amount, unlock_ledger),
        );
    }

    /// Withdraw a completed undelegation after cooldown.
    pub fn withdraw_undelegation(env: Env, delegator: Address, node: Address) -> i128 {
        delegator.require_auth();
        Self::require_not_paused(&env);

        let pend_key = RegistryKey::PendingUndelegation(delegator.clone(), node.clone());
        let req: UndelegationRequest = env
            .storage()
            .persistent()
            .get(&pend_key)
            .expect("no pending undelegation");

        assert!(
            env.ledger().sequence() >= req.unlock_ledger,
            "cooldown not elapsed"
        );

        env.storage().persistent().remove(&pend_key);

        let token_addr: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::StakeToken)
            .unwrap();
        let token = token::Client::new(&env, &token_addr);
        token.transfer(&env.current_contract_address(), &delegator, &req.amount);

        env.events().publish(
            (Symbol::new(&env, "undelegation_withdrawn"),),
            (delegator, node, req.amount),
        );
        req.amount
    }

    /// Query a delegation record.
    pub fn get_delegation(env: Env, delegator: Address, node: Address) -> Option<DelegationRecord> {
        env.storage()
            .persistent()
            .get(&RegistryKey::Delegation(delegator, node))
    }

    /// Query a pending undelegation.
    pub fn get_pending_undelegation(
        env: Env,
        delegator: Address,
        node: Address,
    ) -> Option<UndelegationRequest> {
        env.storage()
            .persistent()
            .get(&RegistryKey::PendingUndelegation(delegator, node))
    }

    /// Compute pending (unclaimed) delegation rewards.
    pub fn pending_rewards(env: Env, delegator: Address, node: Address) -> i128 {
        let m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(node.clone()))
            .expect("node not registered");
        let rec: DelegationRecord = env
            .storage()
            .persistent()
            .get(&RegistryKey::Delegation(delegator, node))
            .unwrap_or(DelegationRecord {
                amount: 0,
                debt_snapshot: 0,
                pending_rewards: 0,
            });
        rec.pending_rewards + Self::calc_pending(&rec, m.rewards_per_stake)
    }

    /// Claim accumulated delegation rewards.
    pub fn claim_rewards(env: Env, delegator: Address, node: Address) -> i128 {
        delegator.require_auth();
        Self::require_not_paused(&env);

        let m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(node.clone()))
            .expect("node not registered");

        let del_key = RegistryKey::Delegation(delegator.clone(), node.clone());
        let mut rec: DelegationRecord = env
            .storage()
            .persistent()
            .get(&del_key)
            .expect("no delegation found");

        let total = rec.pending_rewards + Self::calc_pending(&rec, m.rewards_per_stake);
        assert!(total > 0, "no rewards to claim");

        rec.pending_rewards = 0;
        rec.debt_snapshot = m.rewards_per_stake;
        env.storage().persistent().set(&del_key, &rec);

        let token_addr: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::StakeToken)
            .unwrap();
        let token = token::Client::new(&env, &token_addr);
        token.transfer(&env.current_contract_address(), &delegator, &total);

        env.events().publish(
            (Symbol::new(&env, "rewards_claimed"),),
            (delegator, node, total),
        );
        total
    }

    /// Distribute fee revenue from a payer to a specific node, splitting
    /// between the node operator (fee_rate_bps) and delegators.
    pub fn distribute_node_fees(env: Env, payer: Address, node: Address, amount: i128) {
        payer.require_auth();
        Self::require_not_paused(&env);
        assert!(amount > 0, "amount must be positive");

        let token_addr: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::StakeToken)
            .unwrap();
        let token = token::Client::new(&env, &token_addr);
        token.transfer(&payer, &env.current_contract_address(), &amount);

        let mut m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(node.clone()))
            .expect("node not registered");

        if m.total_delegated_stake == 0 {
            // No delegators: all goes to the node operator.
            token.transfer(&env.current_contract_address(), &m.address, &amount);
        } else {
            // Split: operator gets fee_rate_bps, delegators get the rest.
            let operator_share = amount * m.fee_rate_bps as i128 / 10_000;
            let delegator_share = amount - operator_share;

            token.transfer(&env.current_contract_address(), &m.address, &operator_share);

            // Update rewards_per_stake for delegators.
            let rps_delta = delegator_share * REWARD_SCALE / m.total_delegated_stake;
            m.rewards_per_stake += rps_delta;
            env.storage()
                .persistent()
                .set(&RegistryKey::Member(node.clone()), &m);
        }

        env.events().publish(
            (Symbol::new(&env, "fees_distributed_to_node"),),
            (node, amount),
        );
    }

    /// Admin sets the delegation cooldown period.
    pub fn set_delegation_cooldown(env: Env, admin: Address, cooldown_ledgers: u32) {
        admin.require_auth();
        Self::require_admin(&env, &admin);
        env.storage()
            .instance()
            .set(&RegistryKey::DelegationCooldown, &cooldown_ledgers);
        env.events().publish(
            (Symbol::new(&env, "delegation_cooldown_updated"),),
            cooldown_ledgers,
        );
    }

    // ========================================================================
    // Stake top-up and unbonding
    // ========================================================================

    /// Top up a node operator's own stake. The additional tokens are
    /// transferred into the contract and the member's `stake` increases
    /// immediately. The effective stake for rewards updates at the next
    /// fee distribution.
    pub fn top_up_stake(env: Env, member: Address, amount: i128) {
        member.require_auth();
        Self::require_not_paused(&env);
        assert!(amount > 0, "amount must be positive");

        let mut m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(member.clone()))
            .expect("not a member");
        assert!(m.active, "member not active");

        let token_addr: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::StakeToken)
            .unwrap();
        let token = token::Client::new(&env, &token_addr);
        token.transfer(&member, &env.current_contract_address(), &amount);

        m.stake += amount;
        env.storage()
            .persistent()
            .set(&RegistryKey::Member(member.clone()), &m);

        env.events().publish(
            (Symbol::new(&env, "stake_topped_up"),),
            (member, amount, m.stake),
        );
    }

    /// Begin unbonding part of a node operator's stake. The unbonding
    /// amount is subtracted from `stake` immediately (so it no longer
    /// counts for fee splits) but the tokens are locked until the
    /// delegation cooldown period elapses.
    pub fn begin_stake_unbonding(env: Env, member: Address, amount: i128) {
        member.require_auth();
        Self::require_not_paused(&env);
        assert!(amount > 0, "amount must be positive");

        let unbond_key = RegistryKey::StakeUnbonding(member.clone());
        assert!(
            !env.storage().persistent().has(&unbond_key),
            "existing unbonding pending; complete it first"
        );

        let mut m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(member.clone()))
            .expect("not a member");

        let min_stake: i128 = env
            .storage()
            .instance()
            .get(&RegistryKey::MinStake)
            .expect("not initialized");
        assert!(
            m.stake - amount >= min_stake,
            "remaining stake below minimum"
        );

        m.stake -= amount;
        env.storage()
            .persistent()
            .set(&RegistryKey::Member(member.clone()), &m);

        let cooldown: u32 = env
            .storage()
            .instance()
            .get(&RegistryKey::DelegationCooldown)
            .unwrap_or(0);
        let unlock_ledger = env.ledger().sequence() + cooldown;

        env.storage().persistent().set(
            &unbond_key,
            &StakeUnbondingRequest {
                amount,
                unlock_ledger,
            },
        );

        env.events().publish(
            (Symbol::new(&env, "stake_unbonding_started"),),
            (member, amount, unlock_ledger),
        );
    }

    /// Complete stake unbonding after the cooldown period.
    pub fn complete_stake_unbonding(env: Env, member: Address) -> i128 {
        member.require_auth();
        Self::require_not_paused(&env);

        let unbond_key = RegistryKey::StakeUnbonding(member.clone());
        let req: StakeUnbondingRequest = env
            .storage()
            .persistent()
            .get(&unbond_key)
            .expect("no pending unbonding");

        assert!(
            env.ledger().sequence() >= req.unlock_ledger,
            "cooldown not elapsed"
        );

        env.storage().persistent().remove(&unbond_key);

        let token_addr: Address = env
            .storage()
            .instance()
            .get(&RegistryKey::StakeToken)
            .unwrap();
        let token = token::Client::new(&env, &token_addr);
        token.transfer(&env.current_contract_address(), &member, &req.amount);

        env.events().publish(
            (Symbol::new(&env, "stake_unbonding_completed"),),
            (member, req.amount),
        );
        req.amount
    }

    /// Query a pending stake unbonding request.
    pub fn get_stake_unbonding(env: Env, member: Address) -> Option<StakeUnbondingRequest> {
        env.storage()
            .persistent()
            .get(&RegistryKey::StakeUnbonding(member))
    }

    /// Effective stake for a node: own stake + total delegated stake.
    /// This is what fee distribution uses to weight rewards.
    pub fn effective_stake(env: Env, member: Address) -> i128 {
        let m: CommitteeMember = env
            .storage()
            .persistent()
            .get(&RegistryKey::Member(member))
            .expect("not a member");
        m.stake + m.total_delegated_stake
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use soroban_sdk::{
        testutils::{Address as _, Ledger as _},
        token::{StellarAssetClient, TokenClient},
    };

    struct Setup<'a> {
        env: Env,
        client: CommitteeRegistryContractClient<'a>,
        token: TokenClient<'a>,
        admin: Address,
        member: Address,
    }

    fn setup() -> Setup<'static> {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(CommitteeRegistryContract, ());
        let client = CommitteeRegistryContractClient::new(&env, &contract_id);

        let token_admin_addr = Address::generate(&env);
        let sac = env.register_stellar_asset_contract_v2(token_admin_addr);
        let token = TokenClient::new(&env, &sac.address());
        let token_admin = StellarAssetClient::new(&env, &sac.address());

        let admin = Address::generate(&env);
        let member = Address::generate(&env);
        client.initialize(&admin, &token.address, &1_000, &100);
        token_admin.mint(&member, &2_000);
        client.register_member(
            &member,
            &1_000,
            &soroban_sdk::String::from_str(&env, "node-0"),
            &soroban_sdk::String::from_str(&env, "us-east-1"),
            &1_000, // 10% fee rate
        );

        Setup {
            env,
            client,
            token,
            admin,
            member,
        }
    }

    #[test]
    fn get_active_members_returns_all_registered() {
        let s = setup();
        let env = &s.env;

        let member2 = Address::generate(env);
        let token_admin = StellarAssetClient::new(env, &s.token.address);
        token_admin.mint(&member2, &2_000);

        s.client.register_member(
            &member2,
            &1_000,
            &soroban_sdk::String::from_str(env, "node-1"),
            &soroban_sdk::String::from_str(env, "eu-west-1"),
            &500, // 5% fee rate
        );

        let active = s.client.get_active_members();
        assert_eq!(active.len(), 2);

        let m1 = active.get(0).unwrap();
        let m2 = active.get(1).unwrap();

        assert_eq!(m1.address, s.member);
        assert_eq!(m1.region, soroban_sdk::String::from_str(env, "us-east-1"));

        assert_eq!(m2.address, member2);
        assert_eq!(m2.region, soroban_sdk::String::from_str(env, "eu-west-1"));
    }

    #[test]
    fn timeout_config_defaults_and_updates() {
        let s = setup();
        let config = s.client.get_timeout_config();
        assert_eq!(config.deal_ledgers, 120);
        assert_eq!(config.reveal_ledgers, 120);
        assert_eq!(config.showdown_ledgers, 120);

        s.client.set_timeout_config(&s.admin, &5, &7, &9);
        let config = s.client.get_timeout_config();
        assert_eq!(config.deal_ledgers, 5);
        assert_eq!(config.reveal_ledgers, 7);
        assert_eq!(config.showdown_ledgers, 9);
    }

    #[test]
    fn report_timeout_slashes_and_redistributes_to_affected_players() {
        let s = setup();
        s.client.set_timeout_config(&s.admin, &2, &4, &6);
        let p1 = Address::generate(&s.env);
        let p2 = Address::generate(&s.env);
        let players = Vec::from_array(&s.env, [p1.clone(), p2.clone()]);
        s.client
            .track_game_phase(&s.admin, &42, &GamePhase::Deal, &players);

        s.env.ledger().with_mut(|ledger| {
            ledger.sequence_number += 2;
        });

        let slashed = s.client.report_timeout(&42, &s.member);
        assert_eq!(slashed, 500);

        let member = s.client.get_member(&s.member);
        assert_eq!(member.stake, 500);
        assert!(!member.active);
        assert_eq!(member.slash_count, 1);
        assert_eq!(s.token.balance(&p1), 250);
        assert_eq!(s.token.balance(&p2), 250);

        let game = s.client.get_game_liveness(&42);
        assert!(game.resolved);
    }

    // -----------------------------------------------------------------------
    // Fee distribution (#73)
    // -----------------------------------------------------------------------

    /// Register an extra active member with the given stake and return it.
    fn add_member(s: &Setup, stake: i128, label: &str) -> Address {
        let member = Address::generate(&s.env);
        StellarAssetClient::new(&s.env, &s.token.address).mint(&member, &stake);
        s.client.register_member(
            &member,
            &stake,
            &soroban_sdk::String::from_str(&s.env, label),
            &soroban_sdk::String::from_str(&s.env, "us-east-1"),
            &0,
        );
        member
    }

    /// Mint `amount` to a fresh payer and deposit it as rake.
    fn deposit(s: &Setup, amount: i128) -> Address {
        let payer = Address::generate(&s.env);
        StellarAssetClient::new(&s.env, &s.token.address).mint(&payer, &amount);
        s.client.deposit_rake(&payer, &amount);
        payer
    }

    #[test]
    fn deposit_rake_accumulates_in_the_pool() {
        let s = setup();
        deposit(&s, 400);
        deposit(&s, 600);

        let pool = s.client.get_fee_pool();
        assert_eq!(pool.undistributed, 1_000);
        assert_eq!(pool.pending, 0);
        assert_eq!(pool.total_distributed, 0);
    }

    #[test]
    fn distribute_fees_splits_proportionally_to_stake() {
        let s = setup();
        // s.member already staked 1_000; add a node with three times that.
        let big = add_member(&s, 3_000, "node-1");

        deposit(&s, 1_000);
        let distributed = s.client.distribute_fees();
        assert_eq!(distributed, 1_000);

        // 1_000 * 1_000 / 4_000 = 250, and 1_000 * 3_000 / 4_000 = 750.
        assert_eq!(s.client.get_pending_reward(&s.member), 250);
        assert_eq!(s.client.get_pending_reward(&big), 750);

        let pool = s.client.get_fee_pool();
        assert_eq!(pool.undistributed, 0);
        assert_eq!(pool.pending, 1_000);
        assert_eq!(pool.total_distributed, 1_000);
    }

    #[test]
    fn distribute_fees_rolls_dust_into_the_next_round() {
        let s = setup();
        add_member(&s, 1_000, "node-1");
        add_member(&s, 1_000, "node-2");

        // 10 does not divide evenly by three equal stakes: 3 each, 1 left over.
        deposit(&s, 10);
        assert_eq!(s.client.distribute_fees(), 9);
        assert_eq!(s.client.get_fee_pool().undistributed, 1);

        // The stranded stroop is picked up by the next distribution.
        deposit(&s, 2);
        assert_eq!(s.client.distribute_fees(), 3);
        assert_eq!(s.client.get_fee_pool().undistributed, 0);
    }

    #[test]
    fn distribute_fees_skips_inactive_nodes() {
        let s = setup();
        let other = add_member(&s, 1_000, "node-1");

        // Knock the original member out of the active set.
        s.client.deregister_node_on_failure(&s.admin, &s.member);

        deposit(&s, 500);
        assert_eq!(s.client.distribute_fees(), 500);
        assert_eq!(s.client.get_pending_reward(&s.member), 0);
        assert_eq!(s.client.get_pending_reward(&other), 500);
    }

    #[test]
    fn distribute_fees_is_a_noop_without_active_stake() {
        let s = setup();
        s.client.deregister_node_on_failure(&s.admin, &s.member);

        deposit(&s, 500);
        assert_eq!(s.client.distribute_fees(), 0);
        // Nothing is burned; the pool waits for the next epoch.
        assert_eq!(s.client.get_fee_pool().undistributed, 500);
    }

    #[test]
    fn distribute_fees_on_an_empty_pool_is_free() {
        let s = setup();
        assert_eq!(s.client.distribute_fees(), 0);
        assert_eq!(s.client.get_fee_pool().total_distributed, 0);
    }

    #[test]
    fn withdraw_rewards_pays_out_and_clears_the_balance() {
        let s = setup();
        deposit(&s, 800);
        s.client.distribute_fees();

        let before = s.token.balance(&s.member);
        let paid = s.client.withdraw_rewards(&s.member);
        assert_eq!(paid, 800);
        assert_eq!(s.token.balance(&s.member), before + 800);
        assert_eq!(s.client.get_pending_reward(&s.member), 0);
        assert_eq!(s.client.get_fee_pool().pending, 0);
    }

    #[test]
    fn withdraw_rewards_accumulates_across_distributions() {
        let s = setup();
        deposit(&s, 300);
        s.client.distribute_fees();
        deposit(&s, 200);
        s.client.distribute_fees();

        assert_eq!(s.client.get_pending_reward(&s.member), 500);
        assert_eq!(s.client.withdraw_rewards(&s.member), 500);
    }

    #[test]
    #[should_panic(expected = "below minimum withdrawal")]
    fn withdraw_rewards_enforces_the_minimum_threshold() {
        let s = setup();
        s.client.set_min_withdrawal(&s.admin, &1_000);

        deposit(&s, 100);
        s.client.distribute_fees();
        s.client.withdraw_rewards(&s.member);
    }

    #[test]
    fn withdraw_rewards_succeeds_once_the_threshold_is_reached() {
        let s = setup();
        s.client.set_min_withdrawal(&s.admin, &1_000);
        assert_eq!(s.client.get_fee_pool().min_withdrawal, 1_000);

        deposit(&s, 600);
        s.client.distribute_fees();
        deposit(&s, 400);
        s.client.distribute_fees();

        assert_eq!(s.client.withdraw_rewards(&s.member), 1_000);
    }

    #[test]
    #[should_panic(expected = "nothing to withdraw")]
    fn withdraw_rewards_with_no_balance_reverts() {
        let s = setup();
        s.client.withdraw_rewards(&s.member);
    }

    #[test]
    fn slashed_node_keeps_fees_it_already_earned() {
        let s = setup();
        let other = add_member(&s, 1_000, "node-1");
        deposit(&s, 1_000);
        s.client.distribute_fees();
        assert_eq!(s.client.get_pending_reward(&s.member), 500);

        // Being knocked out stops future earnings but does not confiscate the
        // fees already credited for work performed.
        s.client.deregister_node_on_failure(&s.admin, &s.member);
        assert_eq!(s.client.withdraw_rewards(&s.member), 500);

        // Subsequent rake goes entirely to the node still on duty.
        deposit(&s, 400);
        s.client.distribute_fees();
        assert_eq!(s.client.get_pending_reward(&s.member), 0);
        assert_eq!(
            s.client.get_pending_reward(&other),
            900,
            "500 from the first split plus the whole 400 from the second"
        );
    }

    #[test]
    fn fees_never_draw_down_staked_collateral() {
        let s = setup();
        let contract = s.client.address.clone();
        // Only the member's 1_000 stake is held so far.
        assert_eq!(s.token.balance(&contract), 1_000);

        deposit(&s, 700);
        assert_eq!(s.token.balance(&contract), 1_700);

        s.client.distribute_fees();
        s.client.withdraw_rewards(&s.member);

        // The stake is untouched — only the deposited rake left the contract.
        assert_eq!(s.token.balance(&contract), 1_000);
        assert_eq!(s.client.get_member(&s.member).stake, 1_000);
    }

    #[test]
    #[should_panic(expected = "deposit must be positive")]
    fn deposit_rake_rejects_non_positive_amounts() {
        let s = setup();
        let payer = Address::generate(&s.env);
        s.client.deposit_rake(&payer, &0);
    }

    #[test]
    #[should_panic(expected = "not admin")]
    fn set_min_withdrawal_is_admin_only() {
        let s = setup();
        let stranger = Address::generate(&s.env);
        s.client.set_min_withdrawal(&stranger, &10);
    }

    #[test]
    #[should_panic(expected = "contract paused")]
    fn paused_registry_blocks_fee_distribution() {
        let s = setup();
        deposit(&s, 100);
        s.client.pause(&s.admin);
        s.client.distribute_fees();
    }

    #[test]
    #[should_panic(expected = "contract paused")]
    fn paused_registry_blocks_reward_withdrawal() {
        let s = setup();
        deposit(&s, 100);
        s.client.distribute_fees();
        s.client.pause(&s.admin);
        s.client.withdraw_rewards(&s.member);
    }

    #[test]
    #[should_panic(expected = "timeout not reached")]
    fn report_timeout_before_window_reverts() {
        let s = setup();
        s.client.set_timeout_config(&s.admin, &10, &10, &10);
        let player = Address::generate(&s.env);
        let players = Vec::from_array(&s.env, [player]);
        s.client
            .track_game_phase(&s.admin, &7, &GamePhase::Showdown, &players);

        s.client.report_timeout(&7, &s.member);
    }

    // ── Commitment transcript hash (#884) ───────────────────────────────────

    fn commitment_hash(env: &Env, byte: u8) -> BytesN<32> {
        BytesN::from_array(env, &[byte; 32])
    }

    #[test]
    fn commitment_hash_is_unset_until_the_member_records_it() {
        let s = setup();
        assert_eq!(s.client.get_commitment_hash(&s.member), None);
    }

    #[test]
    fn member_can_record_and_query_the_commitment_hash() {
        let s = setup();
        let hash = commitment_hash(&s.env, 7);
        s.client.set_commitment_hash(&s.member, &hash);
        assert_eq!(s.client.get_commitment_hash(&s.member), Some(hash));
    }

    #[test]
    fn recording_the_hash_requires_the_members_authorization() {
        let s = setup();
        s.client
            .set_commitment_hash(&s.member, &commitment_hash(&s.env, 7));
        let auths = s.env.auths();
        assert_eq!(auths.len(), 1);
        assert_eq!(auths[0].0, s.member);
    }

    #[test]
    fn commitment_hashes_are_kept_per_member() {
        let s = setup();
        let env = &s.env;
        let other = Address::generate(env);
        StellarAssetClient::new(env, &s.token.address).mint(&other, &2_000);
        s.client.register_member(
            &other,
            &1_000,
            &soroban_sdk::String::from_str(env, "node-1"),
            &soroban_sdk::String::from_str(env, "eu-west-1"),
            &0,
        );

        s.client
            .set_commitment_hash(&s.member, &commitment_hash(env, 1));
        assert_eq!(s.client.get_commitment_hash(&other), None);

        s.client.set_commitment_hash(&other, &commitment_hash(env, 2));
        assert_eq!(
            s.client.get_commitment_hash(&s.member),
            Some(commitment_hash(env, 1))
        );
        assert_eq!(
            s.client.get_commitment_hash(&other),
            Some(commitment_hash(env, 2))
        );
    }

    #[test]
    #[should_panic(expected = "commitment hash already set")]
    fn commitment_hash_cannot_be_overwritten() {
        let s = setup();
        s.client
            .set_commitment_hash(&s.member, &commitment_hash(&s.env, 1));
        s.client
            .set_commitment_hash(&s.member, &commitment_hash(&s.env, 2));
    }

    #[test]
    #[should_panic(expected = "member not registered")]
    fn an_unregistered_address_cannot_record_a_commitment_hash() {
        let s = setup();
        let stranger = Address::generate(&s.env);
        s.client
            .set_commitment_hash(&stranger, &commitment_hash(&s.env, 1));
    }

    #[test]
    #[should_panic(expected = "contract paused")]
    fn the_commitment_hash_cannot_be_recorded_while_paused() {
        let s = setup();
        s.client.pause(&s.admin);
        s.client
            .set_commitment_hash(&s.member, &commitment_hash(&s.env, 1));
    }

    #[test]
    fn deregistering_clears_the_commitment_hash() {
        let s = setup();
        s.client
            .set_commitment_hash(&s.member, &commitment_hash(&s.env, 1));

        s.client.deregister_member(&s.member);

        assert_eq!(s.client.get_commitment_hash(&s.member), None);
    }

    #[test]
    fn re_registering_clears_the_previous_commitment_hash() {
        let s = setup();
        let env = &s.env;
        s.client
            .set_commitment_hash(&s.member, &commitment_hash(env, 1));

        // Fresh registration, fresh ceremony: the old hash must not carry over.
        s.client.register_member(
            &s.member,
            &1_000,
            &soroban_sdk::String::from_str(env, "node-0-new-endpoint"),
            &soroban_sdk::String::from_str(env, "us-east-1"),
            &0,
        );
        assert_eq!(s.client.get_commitment_hash(&s.member), None);

        s.client
            .set_commitment_hash(&s.member, &commitment_hash(env, 9));
        assert_eq!(
            s.client.get_commitment_hash(&s.member),
            Some(commitment_hash(env, 9))
        );
    }
}

#[cfg(test)]
mod test_paused {
    use super::*;
    use soroban_sdk::{
        testutils::Address as _, token::StellarAssetClient, Address, Env, String, Vec,
    };

    /// A freshly initialized registry with no members yet.
    fn setup_paused() -> (Env, CommitteeRegistryContractClient<'static>, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(CommitteeRegistryContract, ());
        let client = CommitteeRegistryContractClient::new(&env, &contract_id);
        let token_admin = Address::generate(&env);
        let sac = env.register_stellar_asset_contract_v2(token_admin);
        let admin = Address::generate(&env);
        client.initialize(&admin, &sac.address(), &100, &0);
        (env, client, admin)
    }

    #[test]
    fn test_pause_and_unpause() {
        let (_env, client, admin) = setup_paused();
        assert!(!client.is_paused());
        client.pause(&admin);
        assert!(client.is_paused());
        client.unpause(&admin);
        assert!(!client.is_paused());
    }

    #[test]
    #[should_panic(expected = "contract paused")]
    fn test_paused_blocks_register_member() {
        let (env, client, admin) = setup_paused();
        client.pause(&admin);

        let member = Address::generate(&env);
        let endpoint = String::from_str(&env, "http://node0:8101");
        let region = String::from_str(&env, "us-east-1");
        client.register_member(&member, &500, &endpoint, &region, &0);
    }

    #[test]
    #[should_panic(expected = "contract paused")]
    fn test_paused_blocks_create_epoch() {
        let (env, client, admin) = setup_paused();
        client.pause(&admin);

        let members: Vec<Address> = Vec::new(&env);
        client.create_epoch(&admin, &members, &2);
    }

    #[test]
    fn test_admin_can_read_while_paused() {
        let (_env, client, admin) = setup_paused();
        client.pause(&admin);
        // get_current_epoch is a read and must not panic
        let epoch = client.get_current_epoch();
        assert!(epoch.is_none());
    }

    #[test]
    fn test_unpause_allows_operations_again() {
        let env = Env::default();
        env.mock_all_auths();
        let token_admin = Address::generate(&env);
        let sac2 = env.register_stellar_asset_contract_v2(token_admin.clone());
        let token_sac2 = StellarAssetClient::new(&env, &sac2.address());
        let admin2 = Address::generate(&env);
        let contract_id2 = env.register(CommitteeRegistryContract, ());
        let client2 = CommitteeRegistryContractClient::new(&env, &contract_id2);
        client2.initialize(&admin2, &sac2.address(), &100, &0);

        let member = Address::generate(&env);
        token_sac2.mint(&member, &500);

        client2.pause(&admin2);
        client2.unpause(&admin2);

        let endpoint = String::from_str(&env, "http://node0:8101");
        let region = String::from_str(&env, "us-east-1");
        client2.register_member(&member, &500, &endpoint, &region, &0);
        let m = client2.get_member(&member);
        assert!(m.active);
    }

    #[test]
    #[should_panic(expected = "not admin")]
    fn test_non_admin_cannot_pause() {
        let (env, client, _admin) = setup_paused();
        let stranger = Address::generate(&env);
        client.pause(&stranger);
    }
}

#[cfg(test)]
mod test_delegation {
    use super::*;
    use soroban_sdk::{
        testutils::{Address as _, Ledger as _},
        token::{StellarAssetClient, TokenClient},
        Env, String,
    };

    /// Helper: set up a registry with one node already registered.
    /// Returns (env, client, token, admin, node).
    fn setup() -> (
        Env,
        CommitteeRegistryContractClient<'static>,
        TokenClient<'static>,
        Address,
        Address,
    ) {
        let env = Env::default();
        env.mock_all_auths();

        let contract_id = env.register(CommitteeRegistryContract, ());
        let client = CommitteeRegistryContractClient::new(&env, &contract_id);

        let token_admin = Address::generate(&env);
        let sac = env.register_stellar_asset_contract_v2(token_admin.clone());
        let token = TokenClient::new(&env, &sac.address());
        let token_sac = StellarAssetClient::new(&env, &sac.address());

        let admin = Address::generate(&env);
        let node = Address::generate(&env);

        // cooldown = 10 ledgers
        client.initialize(&admin, &sac.address(), &1_000, &10);

        token_sac.mint(&node, &5_000);
        // fee_rate_bps = 1000 (10%)
        client.register_member(
            &node,
            &1_000,
            &String::from_str(&env, "node-0"),
            &String::from_str(&env, "us-east-1"),
            &1_000,
        );

        (env, client, token, admin, node)
    }

    #[test]
    fn delegate_and_query() {
        let (env, client, token, _admin, node) = setup();
        let sac = StellarAssetClient::new(&env, &token.address);

        let delegator = Address::generate(&env);
        sac.mint(&delegator, &2_000);

        client.delegate(&delegator, &node, &500);

        let rec = client.get_delegation(&delegator, &node).unwrap();
        assert_eq!(rec.amount, 500);
        assert_eq!(rec.pending_rewards, 0);

        let m = client.get_member(&node);
        assert_eq!(m.total_delegated_stake, 500);
        // Delegator transferred 500; they now hold 1500.
        assert_eq!(token.balance(&delegator), 1_500);
    }

    #[test]
    fn delegate_accumulates_on_second_call() {
        let (env, client, token, _admin, node) = setup();
        let sac = StellarAssetClient::new(&env, &token.address);
        let delegator = Address::generate(&env);
        sac.mint(&delegator, &3_000);

        client.delegate(&delegator, &node, &500);
        client.delegate(&delegator, &node, &300);

        let rec = client.get_delegation(&delegator, &node).unwrap();
        assert_eq!(rec.amount, 800);
        assert_eq!(token.balance(&delegator), 2_200);
    }

    #[test]
    fn distribute_fees_and_claim_rewards() {
        let (env, client, token, _admin, node) = setup();
        let sac = StellarAssetClient::new(&env, &token.address);

        let delegator = Address::generate(&env);
        sac.mint(&delegator, &2_000);
        client.delegate(&delegator, &node, &1_000);

        // Distribute 1000 tokens as fees.
        // node fee = 10% of 1000 = 100  → sent directly to node
        // delegator share = 900
        let payer = Address::generate(&env);
        sac.mint(&payer, &1_000);
        client.distribute_node_fees(&payer, &node, &1_000);

        // Node operator received 100 directly (node had 4000 remaining after
        // staking 1000, so total balance = 4000 + 100 = 4100).
        assert_eq!(token.balance(&node), 4_100);

        // Delegator should be able to claim ~900 (modulo REWARD_SCALE rounding).
        let pending = client.pending_rewards(&delegator, &node);
        assert_eq!(pending, 900);

        let claimed = client.claim_rewards(&delegator, &node);
        assert_eq!(claimed, 900);
        // Started with 2000, delegated 1000, claimed 900 → 1900.
        assert_eq!(token.balance(&delegator), 1_900);
    }

    #[test]
    fn distribute_fees_no_delegators_all_goes_to_node() {
        let (env, client, token, _admin, node) = setup();
        let sac = StellarAssetClient::new(&env, &token.address);

        let payer = Address::generate(&env);
        sac.mint(&payer, &500);
        client.distribute_node_fees(&payer, &node, &500);

        // No delegators: all 500 go to the node operator.
        // Node minted 5000, staked 1000 → 4000 remaining + 500 fees = 4500.
        assert_eq!(token.balance(&node), 4_500);
    }

    #[test]
    fn undelegate_starts_cooldown() {
        let (env, client, _token, _admin, node) = setup();
        let sac = StellarAssetClient::new(&env, &_token.address);

        let delegator = Address::generate(&env);
        sac.mint(&delegator, &2_000);
        client.delegate(&delegator, &node, &1_000);

        client.undelegate(&delegator, &node, &400);

        // Active delegation reduced.
        let rec = client.get_delegation(&delegator, &node).unwrap();
        assert_eq!(rec.amount, 600);

        // Pending undelegation created.
        let pend = client.get_pending_undelegation(&delegator, &node).unwrap();
        assert_eq!(pend.amount, 400);
        // unlock_ledger = current (0) + 10 cooldown
        assert_eq!(pend.unlock_ledger, 10);

        // Node total_delegated_stake reduced.
        let m = client.get_member(&node);
        assert_eq!(m.total_delegated_stake, 600);
    }

    #[test]
    #[should_panic(expected = "cooldown not elapsed")]
    fn withdraw_before_cooldown_panics() {
        let (env, client, _token, _admin, node) = setup();
        let sac = StellarAssetClient::new(&env, &_token.address);

        let delegator = Address::generate(&env);
        sac.mint(&delegator, &2_000);
        client.delegate(&delegator, &node, &1_000);
        client.undelegate(&delegator, &node, &400);
        // ledger is still at 0; cooldown is 10 → must panic
        client.withdraw_undelegation(&delegator, &node);
    }

    #[test]
    fn withdraw_after_cooldown_returns_tokens() {
        let (env, client, token, _admin, node) = setup();
        let sac = StellarAssetClient::new(&env, &token.address);

        let delegator = Address::generate(&env);
        sac.mint(&delegator, &2_000);
        client.delegate(&delegator, &node, &1_000);
        client.undelegate(&delegator, &node, &400);

        env.ledger().with_mut(|l| l.sequence_number += 10);
        let returned = client.withdraw_undelegation(&delegator, &node);
        assert_eq!(returned, 400);
        assert_eq!(token.balance(&delegator), 1_400); // started 2000, delegated 1000, got 400 back
                                                      // Pending undelegation gone.
        assert!(client.get_pending_undelegation(&delegator, &node).is_none());
    }

    #[test]
    #[should_panic(expected = "existing undelegation pending; withdraw first")]
    fn second_undelegate_before_withdraw_panics() {
        let (env, client, _token, _admin, node) = setup();
        let sac = StellarAssetClient::new(&env, &_token.address);

        let delegator = Address::generate(&env);
        sac.mint(&delegator, &3_000);
        client.delegate(&delegator, &node, &2_000);
        client.undelegate(&delegator, &node, &500);
        // second call before withdraw must panic
        client.undelegate(&delegator, &node, &500);
    }

    #[test]
    fn slash_propagates_to_delegators() {
        let (env, client, token, admin, node) = setup();
        let sac = StellarAssetClient::new(&env, &token.address);

        let delegator = Address::generate(&env);
        sac.mint(&delegator, &2_000);
        client.delegate(&delegator, &node, &1_000);

        // Trigger a timeout slash via report_timeout path.
        client.set_timeout_config(&admin, &2, &2, &2);
        let player = Address::generate(&env);
        let players = Vec::from_array(&env, [player.clone()]);
        client.track_game_phase(&admin, &1, &GamePhase::Deal, &players);
        env.ledger().with_mut(|l| l.sequence_number += 2);
        client.report_timeout(&1, &node);

        // Node stake halved: 1000 → 500
        let m = client.get_member(&node);
        assert_eq!(m.stake, 500);
        assert!(!m.active);

        // Delegator amount halved: 1000 → 500
        let rec = client.get_delegation(&delegator, &node).unwrap();
        assert_eq!(rec.amount, 500);
    }

    #[test]
    fn set_delegation_cooldown_updates_value() {
        let (env, client, _token, admin, _node) = setup();
        client.set_delegation_cooldown(&admin, &50);

        // Verify by undelegating and checking the new unlock_ledger.
        let sac = StellarAssetClient::new(&env, &_token.address);
        let delegator = Address::generate(&env);
        sac.mint(&delegator, &2_000);
        client.delegate(&delegator, &_node, &1_000);
        client.undelegate(&delegator, &_node, &200);
        let pend = client.get_pending_undelegation(&delegator, &_node).unwrap();
        assert_eq!(pend.unlock_ledger, 50); // 0 + 50
    }
}

#[cfg(test)]
mod test_stake_topup_unbonding {
    use super::*;
    use soroban_sdk::{
        testutils::{Address as _, Ledger as _},
        token::{StellarAssetClient, TokenClient},
        Env, String,
    };

    fn setup() -> (
        Env,
        CommitteeRegistryContractClient<'static>,
        TokenClient<'static>,
        StellarAssetClient<'static>,
        Address,
        Address,
    ) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(CommitteeRegistryContract, ());
        let client = CommitteeRegistryContractClient::new(&env, &contract_id);

        let token_admin = Address::generate(&env);
        let sac = env.register_stellar_asset_contract_v2(token_admin.clone());
        let token = TokenClient::new(&env, &sac.address());
        let token_sac = StellarAssetClient::new(&env, &sac.address());

        let admin = Address::generate(&env);
        let node = Address::generate(&env);

        // cooldown = 10 ledgers
        client.initialize(&admin, &sac.address(), &1_000, &10);
        token_sac.mint(&node, &5_000);
        client.register_member(
            &node,
            &1_000,
            &String::from_str(&env, "node-0"),
            &String::from_str(&env, "us-east-1"),
            &1_000, // 10% fee rate
        );

        (env, client, token, token_sac, admin, node)
    }

    #[test]
    fn top_up_stake_increases_member_stake() {
        let (env, client, token, token_sac, _admin, node) = setup();
        // Node already staked 1000, has 4000 remaining.
        assert_eq!(client.get_member(&node).stake, 1_000);

        client.top_up_stake(&node, &500);
        assert_eq!(client.get_member(&node).stake, 1_500);
        // 5000 minted - 1000 initial stake - 500 top-up = 3500
        assert_eq!(token.balance(&node), 3_500);
    }

    #[test]
    fn top_up_stake_multiple_times() {
        let (_env, client, _token, _token_sac, _admin, node) = setup();
        client.top_up_stake(&node, &200);
        client.top_up_stake(&node, &300);
        assert_eq!(client.get_member(&node).stake, 1_500);
    }

    #[test]
    #[should_panic(expected = "amount must be positive")]
    fn top_up_stake_rejects_zero() {
        let (_env, client, _token, _token_sac, _admin, node) = setup();
        client.top_up_stake(&node, &0);
    }

    #[test]
    #[should_panic(expected = "member not active")]
    fn top_up_stake_rejects_inactive_member() {
        let (_env, client, _token, _token_sac, admin, node) = setup();
        client.deregister_node_on_failure(&admin, &node);
        client.top_up_stake(&node, &100);
    }

    #[test]
    fn begin_and_complete_stake_unbonding() {
        let (env, client, token, _token_sac, _admin, node) = setup();
        // Top up first so we can unbond without going below min_stake.
        client.top_up_stake(&node, &500);
        client.begin_stake_unbonding(&node, &200);

        // Stake reduced immediately (1000 + 500 - 200 = 1300).
        assert_eq!(client.get_member(&node).stake, 1_300);

        // Unbonding request exists.
        let req = client.get_stake_unbonding(&node).unwrap();
        assert_eq!(req.amount, 200);
        assert_eq!(req.unlock_ledger, 10);

        // Advance past cooldown.
        env.ledger().with_mut(|l| l.sequence_number = 10);
        let returned = client.complete_stake_unbonding(&node);
        assert_eq!(returned, 200);
        // 5000 minted - 1000 initial - 500 top_up + 200 returned = 3700
        assert_eq!(token.balance(&node), 3_700);
        assert!(client.get_stake_unbonding(&node).is_none());
    }

    #[test]
    #[should_panic(expected = "remaining stake below minimum")]
    fn unbonding_below_min_stake_reverts() {
        let (_env, client, _token, _token_sac, _admin, node) = setup();
        // Min stake is 1000, node has 1000. Trying to unbond any amount
        // would bring it below minimum.
        client.begin_stake_unbonding(&node, &1);
    }

    #[test]
    fn unbonding_exactly_to_min_stake() {
        let (_env, client, _token, _token_sac, _admin, node) = setup();
        // Top up to 1500, then unbond 500 to reach exactly min_stake (1000).
        client.top_up_stake(&node, &500);
        client.begin_stake_unbonding(&node, &500);
        assert_eq!(client.get_member(&node).stake, 1_000);
    }

    #[test]
    #[should_panic(expected = "existing unbonding pending; complete it first")]
    fn double_unbonding_reverts() {
        let (_env, client, _token, _token_sac, _admin, node) = setup();
        client.top_up_stake(&node, &1_000);
        client.begin_stake_unbonding(&node, &200);
        client.begin_stake_unbonding(&node, &100);
    }

    #[test]
    #[should_panic(expected = "cooldown not elapsed")]
    fn complete_unbonding_before_cooldown_reverts() {
        let (_env, client, _token, _token_sac, _admin, node) = setup();
        client.top_up_stake(&node, &500);
        client.begin_stake_unbonding(&node, &200);
        client.complete_stake_unbonding(&node);
    }

    #[test]
    fn effective_stake_includes_delegations() {
        let (env, client, _token, token_sac, _admin, node) = setup();
        // Node has 1000 stake, no delegations.
        assert_eq!(client.effective_stake(&node), 1_000);

        // Add a delegation.
        let delegator = Address::generate(&env);
        token_sac.mint(&delegator, &2_000);
        client.delegate(&delegator, &node, &500);
        assert_eq!(client.effective_stake(&node), 1_500);
    }

    #[test]
    fn fee_split_uses_effective_stake() {
        let (env, client, _token, token_sac, _admin, node) = setup();

        // Register a second node with same stake but no delegations.
        let node2 = Address::generate(&env);
        token_sac.mint(&node2, &2_000);
        client.register_member(
            &node2,
            &1_000,
            &String::from_str(&env, "node-1"),
            &String::from_str(&env, "us-east-1"),
            &0,
        );

        // Delegate 1000 to node1 — effective stake = 2000 vs node2's 1000.
        let delegator = Address::generate(&env);
        token_sac.mint(&delegator, &2_000);
        client.delegate(&delegator, &node, &1_000);

        // Deposit 3000 as rake.
        let payer = Address::generate(&env);
        token_sac.mint(&payer, &3_000);
        client.deposit_rake(&payer, &3_000);

        let distributed = client.distribute_fees();
        assert_eq!(distributed, 3_000);

        // node1 effective=2000, node2 effective=1000, total=3000
        // node1 share = 3000 * 2000 / 3000 = 2000
        // node2 share = 3000 * 1000 / 3000 = 1000
        assert_eq!(client.get_pending_reward(&node), 2_000);
        assert_eq!(client.get_pending_reward(&node2), 1_000);
    }
}

#[cfg(test)]
mod test_geo_diversity {
    use super::*;
    use soroban_sdk::{
        testutils::Address as _, token::StellarAssetClient, Address, Env, String, Vec,
    };

    /// A freshly initialized registry with three registered, funded members.
    fn setup_three_members(
        regions: [&str; 3],
    ) -> (
        Env,
        CommitteeRegistryContractClient<'static>,
        Address,
        Vec<Address>,
    ) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(CommitteeRegistryContract, ());
        let client = CommitteeRegistryContractClient::new(&env, &contract_id);
        let token_admin = Address::generate(&env);
        let sac = env.register_stellar_asset_contract_v2(token_admin);
        let token_sac = StellarAssetClient::new(&env, &sac.address());
        let admin = Address::generate(&env);
        client.initialize(&admin, &sac.address(), &100, &0);

        let mut members: Vec<Address> = Vec::new(&env);
        for region in regions {
            let member = Address::generate(&env);
            token_sac.mint(&member, &500);
            client.register_member(
                &member,
                &500,
                &String::from_str(&env, "http://node:8101"),
                &String::from_str(&env, region),
                &0,
            );
            members.push_back(member);
        }
        (env, client, admin, members)
    }

    #[test]
    #[should_panic(expected = "duplicate region among epoch members")]
    fn test_create_epoch_rejects_duplicate_region() {
        let (_env, client, admin, members) =
            setup_three_members(["us-east-1", "us-east-1", "eu-west-1"]);
        client.create_epoch(&admin, &members, &2);
    }

    #[test]
    fn test_create_epoch_accepts_distinct_regions() {
        let (_env, client, admin, members) =
            setup_three_members(["us-east-1", "eu-west-1", "ap-southeast-1"]);
        let epoch_id = client.create_epoch(&admin, &members, &2);
        assert_eq!(epoch_id, 1);
    }

    #[test]
    #[should_panic(expected = "duplicate operator among epoch members")]
    fn test_create_epoch_rejects_duplicate_operator_even_with_distinct_regions() {
        let (env, client, admin, members) =
            setup_three_members(["us-east-1", "eu-west-1", "ap-southeast-1"]);
        client.set_operator(&members.get(0).unwrap(), &String::from_str(&env, "aws"));
        client.set_operator(&members.get(1).unwrap(), &String::from_str(&env, "aws"));
        client.create_epoch(&admin, &members, &2);
    }

    #[test]
    fn test_create_epoch_ignores_undeclared_operators() {
        // Operators default to "" (undeclared) at registration — two
        // undeclared operators must not be treated as a duplicate.
        let (_env, client, admin, members) =
            setup_three_members(["us-east-1", "eu-west-1", "ap-southeast-1"]);
        let epoch_id = client.create_epoch(&admin, &members, &2);
        assert_eq!(epoch_id, 1);
    }

    #[test]
    fn test_set_operator_then_create_epoch_with_distinct_operators() {
        let (env, client, admin, members) =
            setup_three_members(["us-east-1", "eu-west-1", "ap-southeast-1"]);
        client.set_operator(&members.get(0).unwrap(), &String::from_str(&env, "aws"));
        client.set_operator(&members.get(1).unwrap(), &String::from_str(&env, "gcp"));
        client.set_operator(
            &members.get(2).unwrap(),
            &String::from_str(&env, "bare-metal"),
        );
        let epoch_id = client.create_epoch(&admin, &members, &2);
        assert_eq!(epoch_id, 1);
    }
}
