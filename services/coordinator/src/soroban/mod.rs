//! Soroban on-chain proof submission via `stellar contract invoke`.
//!
//! Shells out to the Stellar CLI to submit proofs and game state to
//! the on-chain poker-table contract. Uses the same `tokio::process::Command`
//! pattern as `mpc.rs` for co-noir subprocess execution.
//!
//! State-changing invocations are simulated first and only submitted when
//! the simulation succeeds — see [`simulation`] (Issue #137).

mod actions;
mod proofs;
mod simulation;
pub mod threshold_signing;

pub use actions::*;
pub use proofs::*;
pub use threshold_signing::*;

use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContractVersionRoute {
    pub version: u32,
    pub contract: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TableContractRoute {
    pub table_id: u32,
    pub version: u32,
}

/// Configuration for Soroban interactions.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SorobanConfig {
    pub rpc_url: String,
    pub secret_key: String,
    pub poker_table_contract: String,
    pub contract_versions: Vec<ContractVersionRoute>,
    pub table_contract_versions: Vec<TableContractRoute>,
    pub committee_registry_contract: String,
    pub network_passphrase: String,
    pub onchain_table_id: Option<u32>,
    pub player_identities: Vec<(String, String)>,
    /// Stake (in the configured token's smallest unit) a rotated committee
    /// identity registers with when `key_rotation` cuts over to it.
    pub committee_member_min_stake: i128,
    /// MPC node HTTP endpoint advertised when (re-)registering the committee
    /// identity after a key rotation.
    pub committee_member_endpoint: String,
    /// Geographic region advertised when (re-)registering the committee
    /// identity after a key rotation.
    pub committee_member_region: String,
}

impl SorobanConfig {
    pub fn from_env() -> Self {
        let mut player_identities = Vec::new();
        for idx in 1..=6 {
            let address_key = format!("PLAYER{}_ADDRESS", idx);
            if let Ok(address) = std::env::var(&address_key) {
                if address.trim().is_empty() {
                    continue;
                }
                let identity_key = format!("PLAYER{}_IDENTITY", idx);
                let identity =
                    std::env::var(&identity_key).unwrap_or_else(|_| format!("player{}-local", idx));
                player_identities.push((address, identity));
            }
        }

        let poker_table_contract = std::env::var("POKER_TABLE_CONTRACT")
            .unwrap_or_else(|_| String::new());
        let contract_versions = parse_contract_versions(
            &std::env::var("POKER_TABLE_CONTRACT_VERSIONS").unwrap_or_default(),
            &poker_table_contract,
        );
        let table_contract_versions = parse_table_contract_versions(
            &std::env::var("TABLE_CONTRACT_VERSIONS").unwrap_or_default(),
        );

        Self {
            rpc_url: std::env::var("SOROBAN_RPC")
                .unwrap_or_else(|_| "http://localhost:8000/soroban/rpc".to_string()),
            secret_key: std::env::var("COMMITTEE_SECRET")
                .unwrap_or_else(|_| "test_secret".to_string()),
            poker_table_contract,
            contract_versions,
            table_contract_versions,
            committee_registry_contract: std::env::var("COMMITTEE_REGISTRY_CONTRACT")
                .unwrap_or_else(|_| String::new()),
            network_passphrase: std::env::var("NETWORK_PASSPHRASE")
                .unwrap_or_else(|_| "Test SDF Network ; September 2015".to_string()),
            onchain_table_id: std::env::var("ONCHAIN_TABLE_ID")
                .ok()
                .or_else(|| std::env::var("TABLE_ID").ok())
                .and_then(|s| s.parse().ok()),
            player_identities,
            committee_member_min_stake: std::env::var("COMMITTEE_MEMBER_MIN_STAKE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            committee_member_endpoint: std::env::var("COMMITTEE_MEMBER_ENDPOINT")
                .unwrap_or_default(),
            committee_member_region: std::env::var("COMMITTEE_MEMBER_REGION")
                .unwrap_or_else(|_| "us-east-1".to_string()),
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.poker_table_contract.is_empty() && self.secret_key != "test_secret"
    }

    pub fn contract_version_for_table(&self, table_id: u32) -> u32 {
        let resolved = if table_id == 0 {
            self.onchain_table_id.unwrap_or(0)
        } else {
            table_id
        };
        self.table_contract_versions
            .iter()
            .find(|route| route.table_id == resolved)
            .map(|route| route.version)
            .unwrap_or(1)
    }

    pub fn contract_for_table(&self, table_id: u32) -> String {
        let version = self.contract_version_for_table(table_id);
        self.contract_versions
            .iter()
            .find(|route| route.version == version)
            .map(|route| route.contract.clone())
            .filter(|contract| !contract.is_empty())
            .unwrap_or_else(|| self.poker_table_contract.clone())
    }

    pub fn active_contract_versions(&self) -> Vec<u32> {
        let mut versions: Vec<u32> = self
            .contract_versions
            .iter()
            .map(|route| route.version)
            .collect();
        versions.sort_unstable();
        versions.dedup();
        versions
    }

    /// Derive the Stellar public address (G...) from the committee secret key (S...).
    pub fn committee_address(&self) -> Result<String, String> {
        let sk = stellar_strkey::ed25519::PrivateKey::from_string(&self.secret_key)
            .map_err(|e| format!("invalid committee secret key: {:?}", e))?;
        let signing_key = SigningKey::from_bytes(&sk.0);
        let public_key = signing_key.verifying_key().to_bytes();
        Ok(stellar_strkey::ed25519::PublicKey(public_key).to_string())
    }

    pub(crate) fn identity_for_player(&self, player_address: &str) -> Option<&str> {
        self.player_identities
            .iter()
            .find(|(address, _)| address == player_address)
            .map(|(_, identity)| identity.as_str())
    }

    pub fn has_identity_for_player(&self, player_address: &str) -> bool {
        self.identity_for_player(player_address).is_some()
    }
}

fn parse_contract_versions(raw: &str, default_contract: &str) -> Vec<ContractVersionRoute> {
    let mut routes: Vec<ContractVersionRoute> = Vec::new();
    for entry in raw.split(|ch| ch == ',' || ch == ' ' || ch == '\n') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((version, contract)) = entry.split_once('=').or_else(|| entry.split_once(':'))
        else {
            continue;
        };
        if let (Ok(version), true) = (version.trim().parse::<u32>(), !contract.trim().is_empty()) {
            routes.push(ContractVersionRoute {
                version,
                contract: contract.trim().to_string(),
            });
        }
    }
    routes.sort_by_key(|route| route.version);
    if !routes.iter().any(|route| route.version == 1) && !default_contract.is_empty() {
        routes.insert(
            0,
            ContractVersionRoute {
                version: 1,
                contract: default_contract.to_string(),
            },
        );
    }
    routes
}

fn parse_table_contract_versions(raw: &str) -> Vec<TableContractRoute> {
    let mut routes: Vec<TableContractRoute> = Vec::new();
    for entry in raw.split(|ch| ch == ',' || ch == ' ' || ch == '\n') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((table_id, version)) = entry.split_once('=').or_else(|| entry.split_once(':'))
        else {
            continue;
        };
        if let (Ok(table_id), Ok(version)) = (table_id.trim().parse(), version.trim().parse()) {
            routes.push(TableContractRoute { table_id, version });
        }
    }
    routes.sort_by_key(|route| route.table_id);
    routes
}

const INSTRUCTION_LEEWAY_STEPS: [u64; 4] = [0, 50_000_000, 200_000_000, 500_000_000];

/// Submission-window policy for Issue #955. The RPC close time is used to
/// estimate the next ledger boundary; submissions close to that boundary are
/// held until the next window opens instead of being sent into a likely miss.
fn submission_window_config() -> (Duration, Duration, Duration) {
    let ledger_close = std::env::var("SOROBAN_LEDGER_CLOSE_SECONDS")
        .ok().and_then(|v| v.parse().ok()).unwrap_or(5);
    let minimum_remaining = std::env::var("SOROBAN_MIN_SUBMISSION_WINDOW_MS")
        .ok().and_then(|v| v.parse().ok()).unwrap_or(1_200);
    let lead = std::env::var("SOROBAN_SUBMISSION_LEAD_MS")
        .ok().and_then(|v| v.parse().ok()).unwrap_or(250);
    (Duration::from_secs(ledger_close), Duration::from_millis(minimum_remaining), Duration::from_millis(lead))
}

async fn wait_for_submission_window(config: &SorobanConfig) -> Result<(), String> {
    if matches!(std::env::var("SOROBAN_LEDGER_WINDOW_GATING").ok().as_deref(), Some("0" | "false" | "off")) {
        return Ok(());
    }
    let (ledger_close, minimum_remaining, lead) = submission_window_config();
    let response = reqwest::Client::new()
        .post(&config.rpc_url)
        .json(&serde_json::json!({"jsonrpc":"2.0","id":1,"method":"getLatestLedger"}))
        .send().await.map_err(|e| format!("latest-ledger request failed: {e}"))?;
    let body: serde_json::Value = response.json().await.map_err(|e| format!("latest-ledger response failed: {e}"))?;
    let close_time = body.pointer("/result/closeTime").and_then(|v| v.as_u64())
        .or_else(|| body.pointer("/result/close_time").and_then(|v| v.as_u64()));
    let Some(close_time) = close_time else { return Ok(()); };
    let next_close = std::time::UNIX_EPOCH + Duration::from_secs(close_time).saturating_add(ledger_close);
    let remaining = next_close.duration_since(std::time::SystemTime::now()).unwrap_or_default();
    if remaining < minimum_remaining {
        let deadline_ms = std::env::var("MPC_HAND_DEADLINE_UNIX_MS").ok().and_then(|v| v.parse::<u128>().ok());
        let wake = next_close + lead;
        if let Some(deadline_ms) = deadline_ms {
            let wake_ms = wake.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
            if wake_ms >= deadline_ms {
                tracing::warn!(remaining_ms = remaining.as_millis(), "submission window too short and hand deadline prevents waiting");
                return Err("submission window too short before hand timeout".to_string());
            }
        }
        let wait = wake.duration_since(std::time::SystemTime::now()).unwrap_or_default();
        tracing::info!(wait_ms = wait.as_millis(), remaining_ms = remaining.as_millis(), "waiting for next Soroban ledger submission window");
        tokio::time::sleep(wait).await;
    }
    Ok(())
}

fn is_transient_invoke_error(output: &std::process::Output) -> bool {
    if output.status.success() {
        return false;
    }

    let stderr = String::from_utf8_lossy(&output.stderr).to_lowercase();
    stderr.contains("resourcelimitexceeded")
        || stderr.contains("connection reset by peer")
        || stderr.contains("timed out")
        || stderr.contains("timeout")
        || stderr.contains("temporarily unavailable")
        || stderr.contains("networking or low-level protocol error")
}

pub(crate) async fn invoke_contract_with_retries(
    config: &SorobanConfig,
    contract_args: Vec<String>,
) -> Result<std::process::Output, String> {
    wait_for_submission_window(config).await?;
    let mut last_output: Option<std::process::Output> = None;

    for (attempt_idx, leeway) in INSTRUCTION_LEEWAY_STEPS.iter().enumerate() {
        let mut args: Vec<String> = vec![
            "contract".to_string(),
            "invoke".to_string(),
            "--id".to_string(),
            config.contract_for_table(0),
            "--source".to_string(),
            config.secret_key.clone(),
            "--rpc-url".to_string(),
            config.rpc_url.clone(),
            "--network-passphrase".to_string(),
            config.network_passphrase.clone(),
        ];

        if *leeway > 0 {
            args.push("--instruction-leeway".to_string());
            args.push(leeway.to_string());
        }

        args.push("--".to_string());
        args.extend(contract_args.iter().cloned());

        let output = simulation::run_invoke(args).await?;

        if output.status.success() {
            return Ok(output);
        }

        let is_resource_limit = is_transient_invoke_error(&output)
            && String::from_utf8_lossy(&output.stderr).contains("ResourceLimitExceeded");
        let has_next_attempt = attempt_idx + 1 < INSTRUCTION_LEEWAY_STEPS.len();

        if is_resource_limit && has_next_attempt {
            tracing::warn!(
                "stellar invoke hit ResourceLimitExceeded; retrying with higher instruction leeway (attempt {}/{})",
                attempt_idx + 1,
                INSTRUCTION_LEEWAY_STEPS.len()
            );
            last_output = Some(output);
            continue;
        }

        return Ok(output);
    }

    last_output.ok_or_else(|| "stellar invoke failed before any attempt completed".to_string())
}

pub(crate) fn resolve_onchain_table_id(config: &SorobanConfig, table_id: u32) -> u32 {
    if table_id == 0 {
        config.onchain_table_id.unwrap_or(0)
    } else {
        table_id
    }
}

pub(crate) async fn invoke_contract_with_source(
    config: &SorobanConfig,
    source: &str,
    contract_args: Vec<String>,
) -> Result<std::process::Output, String> {
    wait_for_submission_window(config).await?;
    let mut args: Vec<String> = vec![
        "contract".to_string(),
        "invoke".to_string(),
        "--id".to_string(),
        config.contract_for_table(0),
        "--source".to_string(),
        source.to_string(),
        "--rpc-url".to_string(),
        config.rpc_url.clone(),
        "--network-passphrase".to_string(),
        config.network_passphrase.clone(),
        "--".to_string(),
    ];
    args.extend(contract_args);

    simulation::run_invoke(args).await
}

/// Like [`invoke_contract_with_source`], but targets the committee-registry
/// contract instead of the poker-table contract. Used for committee
/// membership operations (registration, deregistration, key rotation).
pub(crate) async fn invoke_committee_registry_with_source(
    config: &SorobanConfig,
    source: &str,
    contract_args: Vec<String>,
) -> Result<std::process::Output, String> {
    if config.committee_registry_contract.is_empty() {
        return Err("Committee Registry contract address not configured".to_string());
    }

    let mut args: Vec<String> = vec![
        "contract".to_string(),
        "invoke".to_string(),
        "--id".to_string(),
        config.committee_registry_contract.clone(),
        "--source".to_string(),
        source.to_string(),
        "--rpc-url".to_string(),
        config.rpc_url.clone(),
        "--network-passphrase".to_string(),
        config.network_passphrase.clone(),
        "--".to_string(),
    ];
    args.extend(contract_args);

    simulation::run_invoke(args).await
}

pub(crate) async fn invoke_contract_with_source_retries(
    config: &SorobanConfig,
    source: &str,
    contract_args: Vec<String>,
) -> Result<std::process::Output, String> {
    const MAX_RETRIES: usize = 3;
    let mut last_output: Option<std::process::Output> = None;

    for attempt in 1..=MAX_RETRIES {
        let output = invoke_contract_with_source(config, source, contract_args.clone()).await?;
        if output.status.success() {
            return Ok(output);
        }

        let should_retry = is_transient_invoke_error(&output) && attempt < MAX_RETRIES;
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        tracing::warn!(
            "stellar invoke (source={}, attempt {}/{}) failed{}: {}",
            source,
            attempt,
            MAX_RETRIES,
            if should_retry { ", retrying" } else { "" },
            stderr.trim()
        );

        if !should_retry {
            return Ok(output);
        }

        last_output = Some(output);
        tokio::time::sleep(std::time::Duration::from_millis(300 * attempt as u64)).await;
    }

    last_output.ok_or_else(|| "stellar invoke failed before any attempt completed".to_string())
}

pub(crate) fn parse_i128_value(value: &serde_json::Value) -> Option<i128> {
    match value {
        serde_json::Value::String(s) => s.parse::<i128>().ok(),
        serde_json::Value::Number(n) => n.as_i64().map(|v| v as i128),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitteeMember {
    pub address: String,
    pub stake: i128,
    pub endpoint: String,
    pub region: String,
    pub active: bool,
    pub slash_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitteeEpoch {
    pub epoch_id: u32,
    pub members: Vec<String>,
    pub threshold: u32,
    pub start_ledger: u32,
    pub end_ledger: u32,
}

/// Fetch all active committee members from the CommitteeRegistry contract.
pub async fn fetch_active_nodes_from_registry(
    config: &SorobanConfig,
) -> Result<Vec<CommitteeMember>, String> {
    if config.committee_registry_contract.is_empty() {
        return Err("Committee Registry contract address not configured".to_string());
    }

    let args: Vec<String> = vec![
        "contract".to_string(),
        "invoke".to_string(),
        "--id".to_string(),
        config.committee_registry_contract.clone(),
        "--source".to_string(),
        config.secret_key.clone(),
        "--rpc-url".to_string(),
        config.rpc_url.clone(),
        "--network-passphrase".to_string(),
        config.network_passphrase.clone(),
        "--".to_string(),
        "get_active_members".to_string(),
    ];

    let output = Command::new("stellar")
        .args(&args)
        .output()
        .await
        .map_err(|e| format!("Failed to invoke stellar CLI: {}", e))?;

    if !output.status.success() {
        return Err(format!(
            "Failed to fetch active members: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(&stdout)
        .map_err(|e| format!("Failed to parse members JSON: {}. Stdout: {}", e, stdout))
}

/// Fetch the registry's current epoch. Active membership alone is not enough:
/// a newly registered node must not be selected until an epoch includes it.
pub async fn fetch_current_epoch_from_registry(
    config: &SorobanConfig,
) -> Result<Option<CommitteeEpoch>, String> {
    if config.committee_registry_contract.is_empty() {
        return Err("Committee Registry contract address not configured".to_string());
    }
    let args = vec![
        "contract", "invoke", "--id", &config.committee_registry_contract,
        "--source", &config.secret_key, "--rpc-url", &config.rpc_url,
        "--network-passphrase", &config.network_passphrase, "--", "get_current_epoch",
    ];
    let output = Command::new("stellar").args(args).output().await
        .map_err(|e| format!("Failed to invoke stellar CLI: {e}"))?;
    if !output.status.success() {
        return Err(format!("Failed to fetch current epoch: {}", String::from_utf8_lossy(&output.stderr)));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(&stdout)
        .map_err(|e| format!("Failed to parse current epoch JSON: {e}. Stdout: {stdout}"))
}

/// Ensure every node selected from discovery belongs to the active on-chain
/// epoch. This prevents a registered-but-not-yet-epoch member from proving.
pub fn validate_epoch_members(epoch: &CommitteeEpoch, members: &[CommitteeMember]) -> Result<(), String> {
    let expected: std::collections::HashSet<&str> = epoch.members.iter().map(String::as_str).collect();
    let actual: std::collections::HashSet<&str> = members.iter().map(|m| m.address.as_str()).collect();
    if expected != actual {
        return Err(format!("committee epoch {} does not match discovered members", epoch.epoch_id));
    }
    Ok(())
}

pub(crate) fn parse_u32_value(value: &serde_json::Value) -> Option<u32> {
    match value {
        serde_json::Value::String(s) => s.parse::<u32>().ok(),
        serde_json::Value::Number(n) => n.as_u64().and_then(|v| u32::try_from(v).ok()),
        _ => None,
    }
}

/// Parse the tx hash from stellar CLI output.
pub(crate) fn parse_tx_result(output: std::process::Output) -> Result<String, String> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    if !output.status.success() {
        return Err(format!("stellar contract invoke failed: {}", stderr.trim()));
    }

    // The stellar CLI prints the tx hash or result to stdout
    let tx_hash = stdout.trim().to_string();
    if tx_hash.is_empty() {
        // Some versions don't print a hash on success
        Ok("submitted".to_string())
    } else {
        Ok(tx_hash)
    }
}

fn parse_u32_from_stdout(stdout: &str) -> Option<u32> {
    for line in stdout.lines().rev() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if let Ok(v) = t.parse::<u32>() {
            return Some(v);
        }
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(t) {
            if let Some(v) = json.as_u64().and_then(|n| u32::try_from(n).ok()) {
                return Some(v);
            }
            if let Some(v) = json
                .get("u32")
                .and_then(|n| n.as_u64())
                .and_then(|n| u32::try_from(n).ok())
            {
                return Some(v);
            }
        }
    }
    None
}

#[cfg(test)]
mod error_handling_tests {
    //! Coverage for the **Soroban RPC timeout** and **on-chain state-store
    //! connection failure** error paths.
    //!
    //! The coordinator has no SQL database: all durable game state lives
    //! on-chain and is read/written through the Stellar RPC via the `stellar`
    //! CLI. A dropped RPC connection or a request timeout is therefore this
    //! service's equivalent of a "database connection failure". Such errors
    //! must be classified as *transient* so the invoke layer retries, while
    //! genuine contract-logic errors must NOT be retried.
    use super::*;

    fn config() -> SorobanConfig {
        SorobanConfig {
            rpc_url: "http://localhost:8000/soroban/rpc".to_string(),
            secret_key: "test_secret".to_string(),
            poker_table_contract: String::new(),
            contract_versions: Vec::new(),
            table_contract_versions: Vec::new(),
            committee_registry_contract: String::new(),
            network_passphrase: "Test SDF Network ; September 2015".to_string(),
            onchain_table_id: None,
            player_identities: Vec::new(),
            committee_member_min_stake: 0,
            committee_member_endpoint: String::new(),
            committee_member_region: "us-east-1".to_string(),
        }
    }

    // `std::process::Output` cannot be built portably; on unix we synthesize an
    // exit status from a raw wait code (0 = success, 256 = exit code 1).
    #[cfg(unix)]
    fn failed_output(stderr: &str) -> std::process::Output {
        use std::os::unix::process::ExitStatusExt;
        std::process::Output {
            status: std::process::ExitStatus::from_raw(256),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    #[cfg(unix)]
    fn success_output(stdout: &str) -> std::process::Output {
        use std::os::unix::process::ExitStatusExt;
        std::process::Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: stdout.as_bytes().to_vec(),
            stderr: Vec::new(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn rpc_timeout_is_classified_transient() {
        for msg in [
            "transaction simulation failed: timed out",
            "request timeout after 30s",
            "error: resource temporarily unavailable",
            "networking or low-level protocol error: stream closed",
        ] {
            assert!(
                is_transient_invoke_error(&failed_output(msg)),
                "expected transient classification for: {msg}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn rpc_connection_reset_is_transient() {
        // The on-chain state store dropped the connection -- treat as transient.
        assert!(is_transient_invoke_error(&failed_output(
            "error sending request: connection reset by peer"
        )));
    }

    #[cfg(unix)]
    #[test]
    fn resource_limit_is_transient() {
        assert!(is_transient_invoke_error(&failed_output(
            "HostError: ResourceLimitExceeded"
        )));
    }

    #[cfg(unix)]
    #[test]
    fn genuine_contract_error_is_not_retried() {
        // A real contract-logic failure must NOT be classified transient --
        // retrying it would be pointless and could double-submit.
        assert!(!is_transient_invoke_error(&failed_output(
            "HostError: Error(Contract, #5) NotAuthorizedCommittee"
        )));
    }

    #[cfg(unix)]
    #[test]
    fn successful_output_is_never_transient() {
        assert!(!is_transient_invoke_error(&success_output("ok")));
    }

    #[cfg(unix)]
    #[test]
    fn parse_tx_result_propagates_invoke_failure() {
        let err = parse_tx_result(failed_output("rpc unreachable")).unwrap_err();
        assert!(err.contains("stellar contract invoke failed"), "got: {err}");
        assert!(err.contains("rpc unreachable"), "got: {err}");
    }

    #[cfg(unix)]
    #[test]
    fn parse_tx_result_returns_hash_on_success() {
        assert_eq!(
            parse_tx_result(success_output("deadbeefhash")).unwrap(),
            "deadbeefhash"
        );
        // Some CLI versions print nothing on success.
        assert_eq!(parse_tx_result(success_output("   ")).unwrap(), "submitted");
    }

    #[test]
    fn committee_address_rejects_invalid_secret() {
        let err = config().committee_address().unwrap_err();
        assert!(err.contains("invalid committee secret key"), "got: {err}");
    }

    #[test]
    fn unconfigured_soroban_is_reported() {
        // Default secret + empty contract => not configured (submissions skipped).
        assert!(!config().is_configured());
    }

    #[test]
    fn resolve_onchain_table_id_prefers_explicit_then_fallback() {
        let mut cfg = config();
        assert_eq!(resolve_onchain_table_id(&cfg, 7), 7);
        assert_eq!(resolve_onchain_table_id(&cfg, 0), 0);
        cfg.onchain_table_id = Some(42);
        assert_eq!(resolve_onchain_table_id(&cfg, 0), 42);
    }

    #[test]
    fn value_parsers_reject_malformed_values() {
        assert_eq!(parse_i128_value(&serde_json::json!("123")), Some(123));
        assert_eq!(parse_i128_value(&serde_json::json!(45)), Some(45));
        assert_eq!(parse_i128_value(&serde_json::json!("not-a-number")), None);
        assert_eq!(parse_i128_value(&serde_json::json!(true)), None);
        assert_eq!(parse_u32_value(&serde_json::json!("9")), Some(9));
        assert_eq!(parse_u32_value(&serde_json::json!(-1)), None);
        assert_eq!(parse_u32_value(&serde_json::json!("xx")), None);
    }
}

#[cfg(test)]
mod contract_version_routing_tests {
    use super::*;

    fn config() -> SorobanConfig {
        SorobanConfig {
            rpc_url: "http://localhost:8000/soroban/rpc".to_string(),
            secret_key: "test_secret".to_string(),
            poker_table_contract: "CDEFAULT".to_string(),
            contract_versions: vec![
                ContractVersionRoute {
                    version: 1,
                    contract: "CDEFAULT".to_string(),
                },
                ContractVersionRoute {
                    version: 2,
                    contract: "CV2".to_string(),
                },
            ],
            table_contract_versions: vec![TableContractRoute {
                table_id: 42,
                version: 2,
            }],
            committee_registry_contract: String::new(),
            network_passphrase: "Test SDF Network ; September 2015".to_string(),
            onchain_table_id: None,
            player_identities: Vec::new(),
            committee_member_min_stake: 0,
            committee_member_endpoint: String::new(),
            committee_member_region: "us-east-1".to_string(),
        }
    }

    #[test]
    fn parses_version_routes_and_adds_legacy_default() {
        let routes = parse_contract_versions("2=CV2, 3:CV3, bad", "CDEFAULT");
        assert_eq!(routes.len(), 3);
        assert_eq!(routes[0].version, 1);
        assert_eq!(routes[0].contract, "CDEFAULT");
        assert_eq!(routes[1].contract, "CV2");
        assert_eq!(routes[2].contract, "CV3");
    }

    #[test]
    fn routes_tables_to_their_configured_contract_version() {
        let cfg = config();
        assert_eq!(cfg.contract_for_table(1), "CDEFAULT");
        assert_eq!(cfg.contract_version_for_table(42), 2);
        assert_eq!(cfg.contract_for_table(42), "CV2");
        assert_eq!(cfg.active_contract_versions(), vec![1, 2]);
    }

    #[test]
    fn table_zero_uses_the_fallback_table_id() {
        let mut cfg = config();
        cfg.onchain_table_id = Some(42);
        assert_eq!(cfg.contract_for_table(0), "CV2");
    }
}
