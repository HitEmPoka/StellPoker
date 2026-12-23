//! TLS for the MPC node HTTP server.
//!
//! - Issue #967: the node authenticates the coordinator with a client
//!   certificate. Connections without a valid client certificate are rejected.
//! - Issue #968: certificates are re-read from disk on an interval and swapped
//!   in for new connections, so renewal needs no restart.
//!
//! # Configuration
//!
//! Server TLS (node presents a certificate to callers):
//! - `TLS_SERVER_CERT_PATH`   – path to the node's PEM (leaf + chain) or DER server cert
//! - `TLS_SERVER_CERT_B64`    – base64-encoded DER of the node's server cert
//! - `TLS_SERVER_KEY_PATH`    – path to the node's PEM or DER private key
//! - `TLS_SERVER_KEY_B64`     – base64-encoded DER of the node's private key
//!
//! Client authentication (one of these is required whenever TLS is on):
//! - `MPC_CLIENT_CA_PATH` – PEM bundle of the private CA that issues coordinator
//!   client certificates. Recommended: it survives short-lived cert renewal.
//!   - `MPC_CLIENT_CRL_PATHS` – comma-separated CRL files (PEM or DER) from that CA.
//!   - `MPC_ALLOWED_CLIENT_IDS` – comma-separated URI SANs allowed to connect,
//!     e.g. `stellpoker://coordinator/coord-0`. When unset, any certificate from
//!     the CA carrying a `stellpoker://coordinator/` URI SAN is accepted.
//! - Legacy pins (docker-compose, `scripts/setup-dkg.sh`):
//!   - `COORDINATOR_TLS_PIN_PUBKEY_HASH` – hex SHA-256 of the coordinator's SPKI DER.
//!     Takes priority over the full-cert pin.
//!   - `COORDINATOR_TLS_PIN_CERT_PATH` / `COORDINATOR_TLS_PIN_CERT_B64` – full cert pin.
//! - `MPC_ALLOW_UNAUTHENTICATED_CLIENTS=true` – explicit opt-out, development only.
//!
//! Rotation:
//! - `TLS_RELOAD_INTERVAL_SECS` – how often the files above are re-read (default 60).
//!
//! If none of the server TLS variables are set the node continues to serve
//! plain HTTP (backwards-compatible with the existing docker-compose setup).

use base64::Engine as _;
use rustls::pki_types::{CertificateDer, CertificateRevocationListDer, PrivateKeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::server::WebPkiClientVerifier;
use rustls::{DistinguishedName, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256};
use std::sync::{Arc, RwLock};
use x509_cert::der::{Decode as _, Encode as _};

/// URI SAN prefix carried by coordinator client certificates.
pub const COORDINATOR_ID_PREFIX: &str = "stellpoker://coordinator/";

/// Parsed TLS server credentials and client-authentication config.
pub struct NodeTlsConfig {
    pub server_certs: Vec<CertificateDer<'static>>,
    pub server_key: PrivateKeyDer<'static>,
    /// SHA-256 of the coordinator's SPKI DER bytes, if configured.
    pub pinned_spki_hash: Option<[u8; 32]>,
    /// Full DER bytes of the pinned coordinator cert, if configured.
    pub pinned_cert_der: Option<Vec<u8>>,
    /// CA certificates trusted to issue coordinator client certificates.
    pub client_ca_ders: Vec<Vec<u8>>,
    /// Revocation lists issued by the client CA.
    pub client_crl_ders: Vec<Vec<u8>>,
    /// URI SANs allowed to connect (empty: any `stellpoker://coordinator/` id).
    pub allowed_client_ids: Vec<String>,
    pub allow_unauthenticated: bool,
}

impl NodeTlsConfig {
    pub fn client_auth_mode(&self) -> &'static str {
        if !self.client_ca_ders.is_empty() {
            "mTLS with client CA"
        } else if self.pinned_spki_hash.is_some() {
            "mTLS with SPKI hash pin"
        } else if self.pinned_cert_der.is_some() {
            "mTLS with full cert pin"
        } else {
            "TLS without client authentication"
        }
    }

    /// Days until the server leaf certificate expires (negative once expired).
    pub fn server_cert_days_left(&self) -> Option<f64> {
        let leaf = self.server_certs.first()?;
        let (_, not_after) = validity(leaf.as_ref()).ok()?;
        let now = UnixTime::now().as_secs() as f64;
        Some((not_after as f64 - now) / 86400.0)
    }

    /// Hash of every input, so a reload only rebuilds when something changed.
    fn fingerprint(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        for c in &self.server_certs {
            h.update(c.as_ref());
        }
        h.update(self.server_key.secret_der());
        for d in self.client_ca_ders.iter().chain(&self.client_crl_ders) {
            h.update(d);
        }
        h.finalize().into()
    }
}

type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Try to load TLS configuration from environment variables.
///
/// Returns `None` when no server cert/key is configured (plain HTTP mode).
/// Returns an error string if env vars are set but invalid.
pub fn load_from_env() -> Result<Option<NodeTlsConfig>, String> {
    load_with(&|k| std::env::var(k).ok())
}

pub fn load_with(env: Env) -> Result<Option<NodeTlsConfig>, String> {
    // ── Server certificate ──────────────────────────────────────────────────
    let server_certs = load_ders(env, "TLS_SERVER_CERT_PATH", "TLS_SERVER_CERT_B64")?;
    let server_key_der = load_der(env, "TLS_SERVER_KEY_PATH", "TLS_SERVER_KEY_B64")?;

    let (server_certs, server_key_der) = match (server_certs, server_key_der) {
        (Some(c), Some(k)) => (c, k),
        (None, None) => {
            tracing::info!("TLS_SERVER_CERT_PATH/B64 not set – running plain HTTP");
            return Ok(None);
        }
        (Some(_), None) => {
            return Err(
                "TLS_SERVER_CERT_PATH/B64 is set but TLS_SERVER_KEY_PATH/B64 is missing"
                    .to_string(),
            )
        }
        (None, Some(_)) => {
            return Err(
                "TLS_SERVER_KEY_PATH/B64 is set but TLS_SERVER_CERT_PATH/B64 is missing"
                    .to_string(),
            )
        }
    };

    let server_certs = server_certs.into_iter().map(CertificateDer::from).collect();
    let server_key = PrivateKeyDer::try_from(server_key_der)
        .map_err(|e| format!("invalid server private key: {}", e))?;

    // ── Coordinator pin (SPKI hash takes priority over full-cert pin) ───────
    let pinned_spki_hash = if let Some(hash_hex) = env("COORDINATOR_TLS_PIN_PUBKEY_HASH") {
        let hash_hex = hash_hex.trim().to_string();
        let bytes = hex::decode(&hash_hex)
            .map_err(|e| format!("COORDINATOR_TLS_PIN_PUBKEY_HASH is not valid hex: {}", e))?;
        if bytes.len() != 32 {
            return Err(format!(
                "COORDINATOR_TLS_PIN_PUBKEY_HASH must be 32 bytes (64 hex chars), got {}",
                bytes.len()
            ));
        }
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&bytes);
        Some(arr)
    } else {
        None
    };

    let pinned_cert_der = load_der(
        env,
        "COORDINATOR_TLS_PIN_CERT_PATH",
        "COORDINATOR_TLS_PIN_CERT_B64",
    )?;

    // ── Client CA, CRLs and allowed identities ──────────────────────────────
    let client_ca_ders = match env("MPC_CLIENT_CA_PATH") {
        Some(path) => pem_blocks(read_file("MPC_CLIENT_CA_PATH", &path)?),
        None => Vec::new(),
    };
    let mut client_crl_ders = Vec::new();
    for path in split_list(env("MPC_CLIENT_CRL_PATHS")) {
        client_crl_ders.extend(pem_blocks(read_file("MPC_CLIENT_CRL_PATHS", &path)?));
    }
    let allowed_client_ids = split_list(env("MPC_ALLOWED_CLIENT_IDS"));
    let allow_unauthenticated =
        env("MPC_ALLOW_UNAUTHENTICATED_CLIENTS").is_some_and(|v| matches!(v.trim(), "true" | "1"));

    if !client_crl_ders.is_empty() && client_ca_ders.is_empty() {
        return Err("MPC_CLIENT_CRL_PATHS requires MPC_CLIENT_CA_PATH".to_string());
    }
    if client_ca_ders.is_empty()
        && pinned_spki_hash.is_none()
        && pinned_cert_der.is_none()
        && !allow_unauthenticated
    {
        return Err(
            "TLS is enabled but no client authentication is configured: set \
             MPC_CLIENT_CA_PATH (or a COORDINATOR_TLS_PIN_* pin), or \
             MPC_ALLOW_UNAUTHENTICATED_CLIENTS=true for development"
                .to_string(),
        );
    }

    Ok(Some(NodeTlsConfig {
        server_certs,
        server_key,
        pinned_spki_hash,
        pinned_cert_der,
        client_ca_ders,
        client_crl_ders,
        allowed_client_ids,
        allow_unauthenticated,
    }))
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Build a `rustls::ServerConfig` from a `NodeTlsConfig`.
pub fn build_server_config(cfg: &NodeTlsConfig) -> Result<Arc<rustls::ServerConfig>, String> {
    let builder = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("failed to build TLS server config: {}", e))?;
    let builder = match client_verifier(cfg)? {
        Some(verifier) => builder.with_client_cert_verifier(verifier),
        None => builder.with_no_client_auth(),
    };
    let mut server_cfg = builder
        .with_single_cert(cfg.server_certs.clone(), cfg.server_key.clone_key())
        .map_err(|e| format!("failed to build TLS server config: {}", e))?;

    server_cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(server_cfg))
}

fn client_verifier(cfg: &NodeTlsConfig) -> Result<Option<Arc<dyn ClientCertVerifier>>, String> {
    if !cfg.client_ca_ders.is_empty() {
        let mut roots = RootCertStore::empty();
        for der in &cfg.client_ca_ders {
            roots
                .add(CertificateDer::from(der.clone()))
                .map_err(|e| format!("invalid MPC_CLIENT_CA_PATH certificate: {}", e))?;
        }
        let crls = cfg
            .client_crl_ders
            .iter()
            .map(|d| CertificateRevocationListDer::from(d.clone()));
        let inner = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider())
            .with_crls(crls)
            .only_check_end_entity_revocation()
            .build()
            .map_err(|e| format!("failed to build client CA verifier: {}", e))?;
        return Ok(Some(Arc::new(IdentityClientVerifier {
            inner,
            allowed_ids: cfg.allowed_client_ids.clone(),
        })));
    }
    if cfg.pinned_spki_hash.is_some() || cfg.pinned_cert_der.is_some() {
        return Ok(Some(Arc::new(PinnedClientCertVerifier::new(
            cfg.pinned_spki_hash,
            cfg.pinned_cert_der.clone(),
        ))));
    }
    Ok(None)
}

// ── Certificate rotation (Issue #968) ────────────────────────────────────────

/// The acceptor new connections use; swapped in place on reload.
pub type SharedAcceptor = Arc<RwLock<tokio_rustls::TlsAcceptor>>;

pub fn current_acceptor(shared: &SharedAcceptor) -> tokio_rustls::TlsAcceptor {
    shared.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Re-reads the TLS inputs and swaps in a new acceptor when they change.
/// Connections already established keep the session they negotiated.
pub struct TlsReloader {
    shared: SharedAcceptor,
    fingerprint: [u8; 32],
}

impl TlsReloader {
    pub fn new(cfg: &NodeTlsConfig) -> Result<Self, String> {
        let acceptor = tokio_rustls::TlsAcceptor::from(build_server_config(cfg)?);
        Ok(Self {
            shared: Arc::new(RwLock::new(acceptor)),
            fingerprint: cfg.fingerprint(),
        })
    }

    pub fn acceptor(&self) -> SharedAcceptor {
        self.shared.clone()
    }

    /// `Ok(Some(cfg))` when new certificates were swapped in, `Ok(None)` when
    /// nothing changed. On error the current certificates stay in service.
    pub fn reload_with(&mut self, env: Env) -> Result<Option<NodeTlsConfig>, String> {
        let cfg =
            load_with(env)?.ok_or("TLS configuration was removed; keeping current certificates")?;
        let fingerprint = cfg.fingerprint();
        if fingerprint == self.fingerprint {
            return Ok(None);
        }
        let acceptor = tokio_rustls::TlsAcceptor::from(build_server_config(&cfg)?);
        *self.shared.write().unwrap_or_else(|e| e.into_inner()) = acceptor;
        self.fingerprint = fingerprint;
        Ok(Some(cfg))
    }
}

pub fn reload_interval_from_env() -> std::time::Duration {
    let secs = std::env::var("TLS_RELOAD_INTERVAL_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|s| *s > 0)
        .unwrap_or(60);
    std::time::Duration::from_secs(secs)
}

// ── IdentityClientVerifier ───────────────────────────────────────────────────

/// Chain, expiry and CRL checks via webpki, then requires the certificate to
/// carry an allowed coordinator identity in its URI SAN.
#[derive(Debug)]
struct IdentityClientVerifier {
    inner: Arc<dyn ClientCertVerifier>,
    allowed_ids: Vec<String>,
}

impl ClientCertVerifier for IdentityClientVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        self.inner.root_hint_subjects()
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        self.inner
            .verify_client_cert(end_entity, intermediates, now)
            .inspect_err(|e| tracing::warn!("client certificate REJECTED: {}", e))?;
        let ids = uri_sans(end_entity.as_ref()).map_err(rustls::Error::General)?;
        let allowed = ids.iter().any(|id| {
            if self.allowed_ids.is_empty() {
                id.starts_with(COORDINATOR_ID_PREFIX)
            } else {
                self.allowed_ids.contains(id)
            }
        });
        if !allowed {
            tracing::warn!(?ids, "client certificate REJECTED: identity not allowed");
            return Err(rustls::Error::General(format!(
                "client certificate identity {:?} is not an allowed coordinator",
                ids
            )));
        }
        tracing::debug!(?ids, "client certificate accepted");
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

// ── PinnedClientCertVerifier ─────────────────────────────────────────────────

/// A `ClientCertVerifier` that accepts a client certificate only if its SPKI
/// hash (or full DER) matches the pinned value and it is within its validity
/// window.
#[derive(Debug)]
struct PinnedClientCertVerifier {
    pinned_spki_hash: Option<[u8; 32]>,
    pinned_cert_der: Option<Vec<u8>>,
}

impl PinnedClientCertVerifier {
    fn new(pinned_spki_hash: Option<[u8; 32]>, pinned_cert_der: Option<Vec<u8>>) -> Self {
        Self {
            pinned_spki_hash,
            pinned_cert_der,
        }
    }
}

impl ClientCertVerifier for PinnedClientCertVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        // Return empty; we don't use a CA chain for pinning.
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        let cert_der = end_entity.as_ref();

        let (not_before, not_after) = validity(cert_der).map_err(rustls::Error::General)?;
        let now = now.as_secs();
        if now < not_before || now > not_after {
            tracing::warn!(
                "TLS pin REJECTED: coordinator certificate is outside its validity window"
            );
            return Err(rustls::Error::General(
                "coordinator certificate is expired or not yet valid".into(),
            ));
        }

        // 1. SPKI hash check (highest priority).
        if let Some(expected_hash) = &self.pinned_spki_hash {
            let actual_hash = spki_hash_of_cert(cert_der).map_err(|e| {
                tracing::warn!("TLS pin: failed to compute SPKI hash: {}", e);
                rustls::Error::General(format!("SPKI hash computation failed: {}", e))
            })?;
            if &actual_hash != expected_hash {
                tracing::warn!(
                    "TLS pin REJECTED: SPKI hash {} does not match pinned {}",
                    hex::encode(actual_hash),
                    hex::encode(expected_hash)
                );
                return Err(rustls::Error::General(
                    "coordinator certificate SPKI hash does not match pinned value".into(),
                ));
            }
            tracing::debug!("TLS pin ACCEPTED (SPKI hash {})", hex::encode(actual_hash));
            return Ok(ClientCertVerified::assertion());
        }

        // 2. Full DER byte comparison.
        if let Some(pinned_der) = &self.pinned_cert_der {
            if cert_der != pinned_der.as_slice() {
                tracing::warn!("TLS pin REJECTED: full cert DER does not match pinned cert");
                return Err(rustls::Error::General(
                    "coordinator certificate does not match pinned certificate".into(),
                ));
            }
            tracing::debug!("TLS pin ACCEPTED (full DER match)");
            return Ok(ClientCertVerified::assertion());
        }

        Err(rustls::Error::General(
            "no coordinator pin configured".into(),
        ))
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

fn split_list(value: Option<String>) -> Vec<String> {
    value
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn read_file(var: &str, path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path.trim())
        .map_err(|e| format!("{} = {:?}: failed to read file: {}", var, path, e))
}

/// Load raw DER bytes from either a file path env var or a base64 env var.
pub fn load_der_from_env(path_var: &str, b64_var: &str) -> Result<Option<Vec<u8>>, String> {
    load_der(&|k| std::env::var(k).ok(), path_var, b64_var)
}

fn load_der(env: Env, path_var: &str, b64_var: &str) -> Result<Option<Vec<u8>>, String> {
    Ok(load_ders(env, path_var, b64_var)?.and_then(|v| v.into_iter().next()))
}

/// Like `load_der`, but keeps every block of a PEM bundle (leaf + chain).
fn load_ders(env: Env, path_var: &str, b64_var: &str) -> Result<Option<Vec<Vec<u8>>>, String> {
    if let Some(path) = env(path_var) {
        return Ok(Some(pem_blocks(read_file(path_var, &path)?)));
    }
    if let Some(b64) = env(b64_var) {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| format!("{}: invalid base64: {}", b64_var, e))?;
        return Ok(Some(vec![raw]));
    }
    Ok(None)
}

/// Split PEM input into the DER of each block; non-PEM input is returned as
/// a single DER block.
fn pem_blocks(raw: Vec<u8>) -> Vec<Vec<u8>> {
    let Ok(text) = std::str::from_utf8(&raw) else {
        return vec![raw];
    };
    if !text.trim_start().starts_with("-----BEGIN") {
        return vec![raw];
    }
    let mut blocks = Vec::new();
    let mut body: Option<String> = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with("-----BEGIN") {
            body = Some(String::new());
        } else if line.starts_with("-----END") {
            if let Some(b64) = body.take() {
                if let Ok(der) = base64::engine::general_purpose::STANDARD.decode(b64) {
                    blocks.push(der);
                }
            }
        } else if let Some(b) = body.as_mut() {
            b.push_str(line);
        }
    }
    blocks
}

/// If bytes start with `-----BEGIN`, strip PEM headers and return the raw DER.
/// Otherwise return as-is (already DER).
#[cfg(test)]
fn pem_or_der(raw: Vec<u8>) -> Vec<u8> {
    pem_blocks(raw).into_iter().next().unwrap_or_default()
}

fn parse_cert(cert_der: &[u8]) -> Result<x509_cert::Certificate, String> {
    x509_cert::Certificate::from_der(cert_der)
        .map_err(|e| format!("failed to parse X.509 certificate: {}", e))
}

/// `(not_before, not_after)` as Unix seconds.
fn validity(cert_der: &[u8]) -> Result<(u64, u64), String> {
    let v = parse_cert(cert_der)?.tbs_certificate.validity;
    Ok((
        v.not_before.to_unix_duration().as_secs(),
        v.not_after.to_unix_duration().as_secs(),
    ))
}

/// URI subject-alternative names of a certificate.
pub fn uri_sans(cert_der: &[u8]) -> Result<Vec<String>, String> {
    use x509_cert::ext::pkix::{name::GeneralName, SubjectAltName};
    let cert = parse_cert(cert_der)?;
    let san = cert
        .tbs_certificate
        .get::<SubjectAltName>()
        .map_err(|e| format!("invalid subjectAltName: {}", e))?;
    Ok(san
        .map(|(_, san)| san.0)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|name| match name {
            GeneralName::UniformResourceIdentifier(uri) => Some(uri.to_string()),
            _ => None,
        })
        .collect())
}

/// Compute the SHA-256 hash of the SubjectPublicKeyInfo DER encoding inside an
/// X.509 certificate DER.
pub fn spki_hash_of_cert(cert_der: &[u8]) -> Result<[u8; 32], String> {
    let spki_der = parse_cert(cert_der)?
        .tbs_certificate
        .subject_public_key_info
        .to_der()
        .map_err(|e| format!("failed to encode SPKI: {}", e))?;
    Ok(Sha256::digest(&spki_der).into())
}

/// Compute the SPKI hash of a certificate and return it as a hex string.
///
/// Convenience wrapper used by `setup-dkg.sh` tooling.
#[allow(dead_code)]
pub fn spki_hash_hex(cert_der: &[u8]) -> Result<String, String> {
    let hash = spki_hash_of_cert(cert_der)?;
    Ok(hex::encode(hash))
}

// ── Unit tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{
        BasicConstraints, CertificateParams, CertificateRevocationListParams, IsCa, KeyIdMethod,
        KeyPair, RevokedCertParams, SanType, SerialNumber,
    };
    use std::collections::HashMap;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct Ca {
        cert: rcgen::Certificate,
        key: KeyPair,
    }

    fn ca(name: &str) -> Ca {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        let key = KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        Ca { cert, key }
    }

    struct Leaf {
        der: Vec<u8>,
        key: KeyPair,
    }

    fn leaf(ca: &Ca, uri: &str, serial: u64, expired: bool) -> Leaf {
        let mut params = CertificateParams::new(vec!["node.local".to_string()]).unwrap();
        params
            .subject_alt_names
            .push(SanType::URI(uri.try_into().unwrap()));
        params.serial_number = Some(SerialNumber::from(serial));
        if expired {
            params.not_before = rcgen::date_time_ymd(2020, 1, 1);
            params.not_after = rcgen::date_time_ymd(2021, 1, 1);
        }
        let key = KeyPair::generate().unwrap();
        let cert = params.signed_by(&key, &ca.cert, &ca.key).unwrap();
        Leaf {
            der: cert.der().to_vec(),
            key,
        }
    }

    fn crl(ca: &Ca, revoked_serial: u64) -> Vec<u8> {
        let now = time::OffsetDateTime::now_utc();
        let params = CertificateRevocationListParams {
            this_update: now - time::Duration::days(1),
            next_update: now + time::Duration::days(30),
            crl_number: SerialNumber::from(1u64),
            issuing_distribution_point: None,
            revoked_certs: vec![RevokedCertParams {
                serial_number: SerialNumber::from(revoked_serial),
                revocation_time: now - time::Duration::hours(1),
                reason_code: None,
                invalidity_date: None,
            }],
            key_identifier_method: KeyIdMethod::Sha256,
        };
        params.signed_by(&ca.cert, &ca.key).unwrap().der().to_vec()
    }

    fn server_config(server_ca: &Ca, client_ca: &Ca) -> NodeTlsConfig {
        let server = leaf(server_ca, "stellpoker://node/0", 1, false);
        NodeTlsConfig {
            server_certs: vec![CertificateDer::from(server.der)],
            server_key: PrivateKeyDer::try_from(server.key.serialize_der()).unwrap(),
            pinned_spki_hash: None,
            pinned_cert_der: None,
            client_ca_ders: vec![client_ca.cert.der().to_vec()],
            client_crl_ders: Vec::new(),
            allowed_client_ids: Vec::new(),
            allow_unauthenticated: false,
        }
    }

    /// Full handshake + one byte round trip; returns the server's verdict.
    async fn handshake(
        acceptor: tokio_rustls::TlsAcceptor,
        server_ca: &Ca,
        client: Option<&Leaf>,
    ) -> Result<Vec<u8>, String> {
        let mut roots = RootCertStore::empty();
        roots.add(server_ca.cert.der().clone()).unwrap();
        let builder = rustls::ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots);
        let client_cfg = match client {
            Some(c) => builder
                .with_client_auth_cert(
                    vec![CertificateDer::from(c.der.clone())],
                    PrivateKeyDer::try_from(c.key.serialize_der()).unwrap(),
                )
                .unwrap(),
            None => builder.with_no_client_auth(),
        };
        let connector = tokio_rustls::TlsConnector::from(Arc::new(client_cfg));
        let (client_io, server_io) = tokio::io::duplex(16 * 1024);

        let server = async move {
            let mut s = acceptor
                .accept(server_io)
                .await
                .map_err(|e| e.to_string())?;
            s.write_all(b"k").await.map_err(|e| e.to_string())?;
            s.flush().await.map_err(|e| e.to_string())?;
            let (_, conn) = s.get_ref();
            Ok::<_, String>(
                conn.peer_certificates()
                    .map(|c| c[0].to_vec())
                    .unwrap_or_default(),
            )
        };
        let client = async move {
            let name = rustls::pki_types::ServerName::try_from("node.local").unwrap();
            let mut s = connector
                .connect(name, client_io)
                .await
                .map_err(|e| e.to_string())?;
            let mut buf = [0u8; 1];
            s.read_exact(&mut buf).await.map_err(|e| e.to_string())?;
            let (_, conn) = s.get_ref();
            Ok::<_, String>(conn.peer_certificates().unwrap()[0].to_vec())
        };
        let (server_result, _client_result) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(server, client)
        })
        .await
        .expect("handshake timed out");
        server_result
    }

    fn acceptor(cfg: &NodeTlsConfig) -> tokio_rustls::TlsAcceptor {
        tokio_rustls::TlsAcceptor::from(build_server_config(cfg).unwrap())
    }

    #[tokio::test]
    async fn ca_mode_accepts_valid_coordinator_cert() {
        let (server_ca, client_ca) = (ca("server"), ca("client"));
        let coordinator = leaf(&client_ca, "stellpoker://coordinator/coord-0", 10, false);
        let result = handshake(
            acceptor(&server_config(&server_ca, &client_ca)),
            &server_ca,
            Some(&coordinator),
        )
        .await;
        assert_eq!(result.unwrap(), coordinator.der);
    }

    #[tokio::test]
    async fn ca_mode_rejects_missing_client_cert() {
        let (server_ca, client_ca) = (ca("server"), ca("client"));
        let result = handshake(
            acceptor(&server_config(&server_ca, &client_ca)),
            &server_ca,
            None,
        )
        .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn ca_mode_rejects_cert_from_untrusted_ca() {
        let (server_ca, client_ca, rogue_ca) = (ca("server"), ca("client"), ca("rogue"));
        let impostor = leaf(&rogue_ca, "stellpoker://coordinator/coord-0", 10, false);
        let result = handshake(
            acceptor(&server_config(&server_ca, &client_ca)),
            &server_ca,
            Some(&impostor),
        )
        .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn ca_mode_rejects_revoked_cert() {
        let (server_ca, client_ca) = (ca("server"), ca("client"));
        let revoked = leaf(&client_ca, "stellpoker://coordinator/coord-0", 42, false);
        let still_valid = leaf(&client_ca, "stellpoker://coordinator/coord-1", 43, false);
        let mut cfg = server_config(&server_ca, &client_ca);
        cfg.client_crl_ders = vec![crl(&client_ca, 42)];
        assert!(handshake(acceptor(&cfg), &server_ca, Some(&revoked))
            .await
            .is_err());
        assert!(handshake(acceptor(&cfg), &server_ca, Some(&still_valid))
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn ca_mode_rejects_expired_cert() {
        let (server_ca, client_ca) = (ca("server"), ca("client"));
        let expired = leaf(&client_ca, "stellpoker://coordinator/coord-0", 10, true);
        let result = handshake(
            acceptor(&server_config(&server_ca, &client_ca)),
            &server_ca,
            Some(&expired),
        )
        .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn ca_mode_rejects_identity_outside_allow_list() {
        let (server_ca, client_ca) = (ca("server"), ca("client"));
        let other = leaf(&client_ca, "stellpoker://coordinator/coord-9", 10, false);
        let allowed = leaf(&client_ca, "stellpoker://coordinator/coord-0", 11, false);
        let mut cfg = server_config(&server_ca, &client_ca);
        cfg.allowed_client_ids = vec!["stellpoker://coordinator/coord-0".to_string()];
        assert!(handshake(acceptor(&cfg), &server_ca, Some(&other))
            .await
            .is_err());
        assert!(handshake(acceptor(&cfg), &server_ca, Some(&allowed))
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn ca_mode_rejects_node_cert_presented_as_client() {
        // A node certificate from the same CA must not impersonate the coordinator.
        let (server_ca, client_ca) = (ca("server"), ca("client"));
        let node = leaf(&client_ca, "stellpoker://node/1", 10, false);
        let result = handshake(
            acceptor(&server_config(&server_ca, &client_ca)),
            &server_ca,
            Some(&node),
        )
        .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn pin_mode_accepts_match_and_rejects_others() {
        let (server_ca, client_ca) = (ca("server"), ca("client"));
        let pinned = leaf(&client_ca, "stellpoker://coordinator/coord-0", 10, false);
        let other = leaf(&client_ca, "stellpoker://coordinator/coord-0", 11, false);
        let mut cfg = server_config(&server_ca, &client_ca);
        cfg.client_ca_ders.clear();
        cfg.pinned_spki_hash = Some(spki_hash_of_cert(&pinned.der).unwrap());
        assert!(handshake(acceptor(&cfg), &server_ca, Some(&pinned))
            .await
            .is_ok());
        assert!(handshake(acceptor(&cfg), &server_ca, Some(&other))
            .await
            .is_err());
        assert!(handshake(acceptor(&cfg), &server_ca, None).await.is_err());
    }

    #[tokio::test]
    async fn pin_mode_rejects_expired_pinned_cert() {
        let (server_ca, client_ca) = (ca("server"), ca("client"));
        let expired = leaf(&client_ca, "stellpoker://coordinator/coord-0", 10, true);
        let mut cfg = server_config(&server_ca, &client_ca);
        cfg.client_ca_ders.clear();
        cfg.pinned_cert_der = Some(expired.der.clone());
        assert!(handshake(acceptor(&cfg), &server_ca, Some(&expired))
            .await
            .is_err());
    }

    // ── Env loading ──────────────────────────────────────────────────────────

    struct Files(tempfile::TempDir);

    impl Files {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }
        fn write(&self, name: &str, bytes: &[u8]) -> String {
            let path = self.0.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        }
    }

    fn pem(label: &str, der: &[u8]) -> String {
        let b64 = base64::engine::general_purpose::STANDARD.encode(der);
        let body: Vec<&str> = b64
            .as_bytes()
            .chunks(64)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect();
        format!(
            "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
            body.join("\n")
        )
    }

    fn env_of(vars: HashMap<&'static str, String>) -> impl Fn(&str) -> Option<String> {
        move |k| vars.get(k).cloned()
    }

    fn server_files(
        files: &Files,
        server_ca: &Ca,
        client_ca: &Ca,
        serial: u64,
    ) -> (HashMap<&'static str, String>, Vec<u8>) {
        let server = leaf(server_ca, "stellpoker://node/0", serial, false);
        let chain = pem("CERTIFICATE", &server.der) + &pem("CERTIFICATE", server_ca.cert.der());
        let vars = HashMap::from([
            (
                "TLS_SERVER_CERT_PATH",
                files.write("server.pem", chain.as_bytes()),
            ),
            (
                "TLS_SERVER_KEY_PATH",
                files.write("server.key", server.key.serialize_pem().as_bytes()),
            ),
            (
                "MPC_CLIENT_CA_PATH",
                files.write("client-ca.pem", client_ca.cert.pem().as_bytes()),
            ),
        ]);
        (vars, server.der)
    }

    #[test]
    fn plain_http_when_unset() {
        assert!(load_with(&|_| None).unwrap().is_none());
    }

    #[test]
    fn tls_without_client_auth_is_refused_unless_opted_out() {
        let (files, server_ca, client_ca) = (Files::new(), ca("server"), ca("client"));
        let (mut vars, _) = server_files(&files, &server_ca, &client_ca, 1);
        vars.remove("MPC_CLIENT_CA_PATH");
        let err = load_with(&env_of(vars.clone())).err().unwrap();
        assert!(err.contains("no client authentication"), "{err}");

        vars.insert("MPC_ALLOW_UNAUTHENTICATED_CLIENTS", "true".into());
        let cfg = load_with(&env_of(vars)).unwrap().unwrap();
        assert_eq!(cfg.client_auth_mode(), "TLS without client authentication");
    }

    #[test]
    fn crl_without_ca_is_refused() {
        let (files, server_ca, client_ca) = (Files::new(), ca("server"), ca("client"));
        let (mut vars, _) = server_files(&files, &server_ca, &client_ca, 1);
        vars.remove("MPC_CLIENT_CA_PATH");
        vars.insert("COORDINATOR_TLS_PIN_PUBKEY_HASH", "00".repeat(32));
        vars.insert(
            "MPC_CLIENT_CRL_PATHS",
            files.write("ca.crl", &crl(&client_ca, 1)),
        );
        assert!(load_with(&env_of(vars))
            .err()
            .unwrap()
            .contains("requires MPC_CLIENT_CA_PATH"));
    }

    #[test]
    fn loads_pem_chain_crls_and_allow_list() {
        let (files, server_ca, client_ca) = (Files::new(), ca("server"), ca("client"));
        let (mut vars, leaf_der) = server_files(&files, &server_ca, &client_ca, 1);
        vars.insert(
            "MPC_CLIENT_CRL_PATHS",
            format!(
                "{}, {}",
                files.write("a.crl", &crl(&client_ca, 1)),
                files.write("b.crl", pem("X509 CRL", &crl(&client_ca, 2)).as_bytes())
            ),
        );
        vars.insert(
            "MPC_ALLOWED_CLIENT_IDS",
            "stellpoker://coordinator/a, stellpoker://coordinator/b".into(),
        );
        let cfg = load_with(&env_of(vars)).unwrap().unwrap();
        assert_eq!(cfg.server_certs.len(), 2);
        assert_eq!(cfg.server_certs[0].as_ref(), leaf_der.as_slice());
        assert_eq!(cfg.client_crl_ders.len(), 2);
        assert_eq!(
            cfg.allowed_client_ids,
            ["stellpoker://coordinator/a", "stellpoker://coordinator/b"]
        );
        assert_eq!(cfg.client_auth_mode(), "mTLS with client CA");
        let days = cfg.server_cert_days_left().unwrap();
        assert!(days > 300.0, "rcgen default validity, got {days}");
        build_server_config(&cfg).unwrap();
    }

    #[test]
    fn bad_pin_hash_is_refused() {
        let (files, server_ca, client_ca) = (Files::new(), ca("server"), ca("client"));
        let (mut vars, _) = server_files(&files, &server_ca, &client_ca, 1);
        vars.insert("COORDINATOR_TLS_PIN_PUBKEY_HASH", "abcd".into());
        assert!(load_with(&env_of(vars)).err().unwrap().contains("32 bytes"));
    }

    // ── Rotation ─────────────────────────────────────────────────────────────

    #[tokio::test]
    async fn reload_swaps_certificates_without_restart() {
        let (files, server_ca, client_ca) = (Files::new(), ca("server"), ca("client"));
        let coordinator = leaf(&client_ca, "stellpoker://coordinator/coord-0", 10, false);
        let (vars, first_der) = server_files(&files, &server_ca, &client_ca, 1);
        let env = env_of(vars);

        let mut reloader = TlsReloader::new(&load_with(&env).unwrap().unwrap()).unwrap();
        let shared = reloader.acceptor();
        assert!(
            reloader.reload_with(&env).unwrap().is_none(),
            "unchanged files must not rebuild"
        );

        // Renewal: new leaf written over the same paths.
        let (_, second_der) = server_files(&files, &server_ca, &client_ca, 2);
        assert!(reloader.reload_with(&env).unwrap().is_some());

        let presented =
            handshake_client_view(current_acceptor(&shared), &server_ca, &coordinator).await;
        assert_eq!(presented, second_der);
        assert_ne!(presented, first_der);
    }

    #[tokio::test]
    async fn failed_reload_keeps_current_certificates() {
        let (files, server_ca, client_ca) = (Files::new(), ca("server"), ca("client"));
        let coordinator = leaf(&client_ca, "stellpoker://coordinator/coord-0", 10, false);
        let (vars, first_der) = server_files(&files, &server_ca, &client_ca, 1);
        let env = env_of(vars.clone());
        let mut reloader = TlsReloader::new(&load_with(&env).unwrap().unwrap()).unwrap();

        std::fs::write(&vars["TLS_SERVER_KEY_PATH"], b"not a key").unwrap();
        assert!(reloader.reload_with(&env).is_err());
        let presented = handshake_client_view(
            current_acceptor(&reloader.acceptor()),
            &server_ca,
            &coordinator,
        )
        .await;
        assert_eq!(presented, first_der);
    }

    /// The server certificate the client saw.
    async fn handshake_client_view(
        acceptor: tokio_rustls::TlsAcceptor,
        server_ca: &Ca,
        client: &Leaf,
    ) -> Vec<u8> {
        let mut roots = RootCertStore::empty();
        roots.add(server_ca.cert.der().clone()).unwrap();
        let cfg = rustls::ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_client_auth_cert(
                vec![CertificateDer::from(client.der.clone())],
                PrivateKeyDer::try_from(client.key.serialize_der()).unwrap(),
            )
            .unwrap();
        let connector = tokio_rustls::TlsConnector::from(Arc::new(cfg));
        let (client_io, server_io) = tokio::io::duplex(16 * 1024);
        let server = tokio::spawn(async move {
            let mut s = acceptor.accept(server_io).await.unwrap();
            s.write_all(b"k").await.unwrap();
            s.flush().await.unwrap();
        });
        let name = rustls::pki_types::ServerName::try_from("node.local").unwrap();
        let mut s = connector.connect(name, client_io).await.unwrap();
        let mut buf = [0u8; 1];
        s.read_exact(&mut buf).await.unwrap();
        server.await.unwrap();
        let (_, conn) = s.get_ref();
        conn.peer_certificates().unwrap()[0].to_vec()
    }

    // ── Helpers ──────────────────────────────────────────────────────────────

    #[test]
    fn pem_or_der_passthrough_for_der() {
        let der = vec![0x30, 0x82, 0x01, 0x00]; // starts with SEQUENCE
        assert_eq!(pem_or_der(der.clone()), der);
    }

    #[test]
    fn pem_or_der_strips_pem_header() {
        let der = vec![0x30, 0x00, 0x41, 0x42];
        assert_eq!(pem_or_der(pem("CERTIFICATE", &der).into_bytes()), der);
    }

    #[test]
    fn pem_blocks_splits_bundle() {
        let bundle = pem("CERTIFICATE", &[1, 2]) + &pem("CERTIFICATE", &[3, 4, 5]);
        assert_eq!(
            pem_blocks(bundle.into_bytes()),
            vec![vec![1, 2], vec![3, 4, 5]]
        );
    }

    #[test]
    fn spki_hash_is_deterministic_and_key_specific() {
        let c = ca("client");
        let a = leaf(&c, "stellpoker://coordinator/a", 1, false);
        let b = leaf(&c, "stellpoker://coordinator/a", 2, false);
        assert_eq!(
            spki_hash_of_cert(&a.der).unwrap(),
            spki_hash_of_cert(&a.der).unwrap()
        );
        assert_ne!(
            spki_hash_of_cert(&a.der).unwrap(),
            spki_hash_of_cert(&b.der).unwrap()
        );
        assert_eq!(spki_hash_hex(&a.der).unwrap().len(), 64);
    }

    #[test]
    fn uri_sans_reads_identity() {
        let c = ca("client");
        let a = leaf(&c, "stellpoker://coordinator/coord-7", 1, false);
        assert_eq!(
            uri_sans(&a.der).unwrap(),
            ["stellpoker://coordinator/coord-7"]
        );
        assert!(uri_sans(c.cert.der()).unwrap().is_empty());
    }

    #[test]
    fn load_der_from_env_returns_none_when_unset() {
        let result = load_der_from_env(
            "TEST_TLS_NONEXISTENT_PATH_XYZZY",
            "TEST_TLS_NONEXISTENT_B64_XYZZY",
        );
        assert!(result.unwrap().is_none());
    }
}
