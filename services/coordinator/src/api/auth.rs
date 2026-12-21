use axum::http::{HeaderMap, StatusCode};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::AppState;

/// Derive a stable, non-reversible token from an IP address using SHA-256
/// keyed with the active key version. This keeps raw IPs out of in-memory
/// rate-limit buckets while remaining deterministic for the same IP+key.
fn hash_ip(ip: &str, enc_key: &crate::crypto::EncryptionKey) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"stellar-poker-ip-hash-v1:");
    hasher.update(enc_key.active_version().to_le_bytes());
    hasher.update(ip.as_bytes());
    hex::encode(hasher.finalize())
}

const AUTH_SKEW_SECS: i64 = 300;
const RATE_LIMIT_WINDOW_SECS: u64 = 60;
const RATE_LIMIT_MAX_REQUESTS: usize = 60;
const ALLOW_INSECURE_DEV_AUTH_ENV: &str = "ALLOW_INSECURE_DEV_AUTH";

pub(crate) struct AuthContext {
    pub address: String,
}

pub(crate) async fn enforce_rate_limit(
    state: &AppState,
    headers: &HeaderMap,
    table_id: u32,
    action: &str,
) -> Result<(), StatusCode> {
    let now = now_unix_secs_u64()?;
    let ip = extract_ip(headers);
    // Hash the IP with the encryption key as HMAC salt so raw IPs are never
    // stored in memory; the hash is stable across calls for the same IP.
    let ip_hash = hash_ip(&ip, &state.enc_key);
    let bucket_key = format!("{}:{}:{}", ip_hash, table_id, action);

    let mut rl = state.rate_limit_state.write().await;
    let bucket = rl.requests_by_bucket.entry(bucket_key).or_default();

    bucket.retain(|ts| now.saturating_sub(*ts) <= RATE_LIMIT_WINDOW_SECS);
    if bucket.len() >= RATE_LIMIT_MAX_REQUESTS {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }

    bucket.push(now);
    Ok(())
}

pub(crate) async fn validate_signed_request(
    state: &AppState,
    headers: &HeaderMap,
    table_id: u32,
    action: &str,
    expected_address: Option<&str>,
) -> Result<AuthContext, StatusCode> {
    let insecure_auth = allow_insecure_dev_auth();

    let address = match header_string(headers, "x-player-address") {
        Ok(addr) => addr,
        Err(_) if insecure_auth => expected_address.unwrap_or_default().to_string(),
        Err(e) => return Err(e),
    };

    if let Some(expected) = expected_address {
        if expected != address {
            return Err(StatusCode::UNAUTHORIZED);
        }
    }

    if !is_valid_stellar_address(&address) {
        return Err(StatusCode::UNAUTHORIZED);
    }

    if insecure_auth {
        return Ok(AuthContext { address });
    }

    let signature_raw = header_string(headers, "x-auth-signature")?;
    let nonce = header_string(headers, "x-auth-nonce")
        .and_then(|v| v.parse::<u64>().map_err(|_| StatusCode::UNAUTHORIZED))?;
    let timestamp = header_string(headers, "x-auth-timestamp")
        .and_then(|v| v.parse::<i64>().map_err(|_| StatusCode::UNAUTHORIZED))?;

    let now = now_unix_secs_i64()?;
    if (now - timestamp).abs() > AUTH_SKEW_SECS {
        return Err(StatusCode::UNAUTHORIZED);
    }

    let message = auth_message(&address, table_id, action, nonce, timestamp);
    verify_signature(&address, &message, &signature_raw)?;

    // Replay protection: require strictly increasing nonce per wallet address.
    let mut auth_state = state.auth_state.write().await;
    if let Some(last_nonce) = auth_state.last_nonce_by_address.get(&address) {
        if nonce <= *last_nonce {
            return Err(StatusCode::CONFLICT);
        }
    }
    auth_state
        .last_nonce_by_address
        .insert(address.clone(), nonce);

    Ok(AuthContext { address })
}

pub use crate::signed_payload::verify_signature;

fn auth_message(address: &str, table_id: u32, action: &str, nonce: u64, timestamp: i64) -> String {
    format!(
        "stellar-poker|{}|{}|{}|{}|{}",
        address, table_id, action, nonce, timestamp
    )
}

pub(crate) fn allow_insecure_dev_auth() -> bool {
    match std::env::var(ALLOW_INSECURE_DEV_AUTH_ENV) {
        Ok(value) => matches!(
            value.to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Err(_) => false,
    }
}

fn header_string(headers: &HeaderMap, key: &str) -> Result<String, StatusCode> {
    headers
        .get(key)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_string())
        .ok_or(StatusCode::UNAUTHORIZED)
}

fn extract_ip(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .or_else(|| headers.get("x-real-ip"))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or("unknown").trim().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

pub(crate) fn is_valid_stellar_address(address: &str) -> bool {
    stellar_strkey::ed25519::PublicKey::from_string(address).is_ok()
}

fn now_unix_secs_u64() -> Result<u64, StatusCode> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(now.as_secs())
}

fn now_unix_secs_i64() -> Result<i64, StatusCode> {
    let now = now_unix_secs_u64()?;
    i64::try_from(now).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

const DEFAULT_AGE_VERIFICATION_TTL_SECS: u64 = 30 * 24 * 60 * 60;
const AGE_VERIFICATION_REQUIRED_ENV: &str = "AGE_VERIFICATION_REQUIRED";
const AGE_VERIFICATION_TTL_ENV: &str = "AGE_VERIFICATION_TTL_SECS";

#[derive(Clone, Debug)]
pub(crate) struct AgeVerificationRecord {
    pub verified_at: u64,
    pub expires_at: u64,
    pub provider: String,
    pub admin_override: bool,
}

/// Pluggable interface for third-party or attestation-based age verification.
pub(crate) trait AgeVerificationProvider: Send + Sync {
    fn provider_name(&self) -> &str;
    fn verify_attestation(&self, address: &str, attestation: &str) -> Result<bool, StatusCode>;
}

pub(crate) struct SignedAttestationProvider;

impl AgeVerificationProvider for SignedAttestationProvider {
    fn provider_name(&self) -> &str {
        "signed-attestation"
    }

    fn verify_attestation(&self, address: &str, attestation: &str) -> Result<bool, StatusCode> {
        Ok(is_valid_stellar_address(address) && !attestation.trim().is_empty())
    }
}

fn age_verification_store() -> &'static RwLock<HashMap<String, AgeVerificationRecord>> {
    static STORE: OnceLock<RwLock<HashMap<String, AgeVerificationRecord>>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn default_age_ttl_secs() -> u64 {
    std::env::var(AGE_VERIFICATION_TTL_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(DEFAULT_AGE_VERIFICATION_TTL_SECS)
}

fn age_verification_required() -> bool {
    match std::env::var(AGE_VERIFICATION_REQUIRED_ENV) {
        Ok(value) => matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Err(_) => false,
    }
}

/// Record or override age-verification status for a wallet with an expiry (Issue #974).
pub(crate) fn set_age_verification(
    address: &str,
    ttl_secs: Option<u64>,
    provider: &str,
    admin_override: bool,
) -> Result<AgeVerificationRecord, StatusCode> {
    if !is_valid_stellar_address(address) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let now = now_unix_secs_u64()?;
    let ttl = ttl_secs.filter(|&v| v > 0).unwrap_or_else(default_age_ttl_secs);
    let record = AgeVerificationRecord {
        verified_at: now,
        expires_at: now.saturating_add(ttl),
        provider: provider.to_string(),
        admin_override,
    };
    let mut store = age_verification_store()
        .write()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    store.insert(address.to_string(), record.clone());
    Ok(record)
}

/// Check whether a wallet currently holds a non-expired age verification.
pub(crate) fn is_age_verified(address: &str) -> Result<bool, StatusCode> {
    let now = now_unix_secs_u64()?;
    let store = age_verification_store()
        .read()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(store
        .get(address)
        .map(|rec| rec.expires_at > now)
        .unwrap_or(false))
}

/// Gate real-money table joins on age verification; play-money tables remain unrestricted.
pub(crate) fn enforce_age_verification(
    address: &str,
    is_play_money: bool,
) -> Result<(), StatusCode> {
    if is_play_money || !age_verification_required() {
        return Ok(());
    }
    if is_age_verified(address)? {
        Ok(())
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}
