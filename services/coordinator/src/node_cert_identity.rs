//! Coordinator-side MPC node certificate identity (Issue #967).
//!
//! Node server certificates are issued by a private CA and carry the node's
//! committee id as a URI SAN, `stellpoker://node/<node_id>`. On top of the
//! normal chain, hostname and expiry checks, the coordinator only completes a
//! handshake when that node id is in the committee registry, which maps it to
//! the node's registered on-chain (Stellar) address.
//!
//! Issue #968: the coordinator's own client certificate is re-read from disk
//! by [`ReloadingClientCert`], so renewal needs no restart.

use crate::mpc_identity::CommitteeRegistry;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{ResolvesClientCert, WebPkiServerVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::sign::CertifiedKey;
use rustls::{DigitallySignedStruct, Error, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use x509_cert::der::Decode as _;

pub const NODE_ID_PREFIX: &str = "stellpoker://node/";

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// DER of every block in a PEM bundle; non-PEM input is one DER block.
pub fn pem_bundle_ders(raw: Vec<u8>) -> Vec<Vec<u8>> {
    use base64::Engine as _;
    let Ok(text) = std::str::from_utf8(&raw) else {
        return vec![raw];
    };
    if !text.trim_start().starts_with("-----BEGIN") {
        return vec![raw];
    }
    text.split("-----BEGIN")
        .skip(1)
        .filter_map(|block| {
            let body: String = block
                .lines()
                .skip(1)
                .take_while(|l| !l.starts_with("-----END"))
                .map(str::trim)
                .collect();
            base64::engine::general_purpose::STANDARD.decode(body).ok()
        })
        .collect()
}

/// Node ids (`stellpoker://node/<id>` URI SANs) carried by a certificate.
pub fn node_ids(cert_der: &[u8]) -> Result<Vec<String>, String> {
    use x509_cert::ext::pkix::{name::GeneralName, SubjectAltName};
    let cert = x509_cert::Certificate::from_der(cert_der)
        .map_err(|e| format!("failed to parse X.509 certificate: {}", e))?;
    let san = cert
        .tbs_certificate
        .get::<SubjectAltName>()
        .map_err(|e| format!("invalid subjectAltName: {}", e))?;
    Ok(san
        .map(|(_, san)| san.0)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|name| match name {
            GeneralName::UniformResourceIdentifier(uri) => uri
                .to_string()
                .strip_prefix(NODE_ID_PREFIX)
                .map(String::from),
            _ => None,
        })
        .collect())
}

#[derive(Debug)]
pub struct NodeIdentityVerifier {
    inner: Arc<WebPkiServerVerifier>,
    registry: CommitteeRegistry,
}

impl ServerCertVerifier for NodeIdentityVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.inner.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        )?;
        let ids = node_ids(end_entity.as_ref()).map_err(Error::General)?;
        // ponytail: try_read fails closed while a registry write is in flight;
        // writes only happen on node registration. Switch the registry to a
        // sync lock if that ever shows up as handshake failures.
        let registry = self
            .registry
            .try_read()
            .map_err(|_| Error::General("committee registry busy; retry".into()))?;
        match ids
            .iter()
            .find_map(|id| registry.get(id).map(|addr| (id, addr)))
        {
            Some((id, address)) => {
                tracing::debug!(node_id = %id, %address, "MPC node certificate identity verified");
                Ok(ServerCertVerified::assertion())
            }
            None => {
                tracing::warn!(?ids, server = ?server_name, "MPC node certificate REJECTED: identity not in committee registry");
                Err(Error::General(format!(
                    "MPC node certificate identity {:?} is not a registered committee member",
                    ids
                )))
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// rustls client config for coordinator → node calls: trusts only `ca_ders`,
/// requires a registered node identity, and presents `client_cert` for the
/// node's mTLS check.
pub fn client_config(
    ca_ders: &[Vec<u8>],
    client_cert: Option<Arc<ReloadingClientCert>>,
    registry: CommitteeRegistry,
) -> Result<rustls::ClientConfig, String> {
    let mut roots = RootCertStore::empty();
    for der in ca_ders {
        roots
            .add(CertificateDer::from(der.clone()))
            .map_err(|e| format!("invalid MPC_NODE_CA_PATH certificate: {}", e))?;
    }
    let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider())
        .build()
        .map_err(|e| format!("failed to build MPC node verifier: {}", e))?;
    let builder = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("failed to build MPC TLS config: {}", e))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(NodeIdentityVerifier { inner, registry }));
    let mut config = match client_cert {
        Some(resolver) => builder.with_client_cert_resolver(resolver),
        None => builder.with_no_client_auth(),
    };
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    // A resumed session skips the verifier, so a node removed from the
    // registry would stay trusted until its ticket expired.
    config.resumption = rustls::client::Resumption::disabled();
    Ok(config)
}

/// The coordinator's client certificate. When loaded from files it is
/// re-read at most once per `interval`, during a handshake; a renewed
/// cert/key pair is used from the next connection on.
#[derive(Debug)]
pub struct ReloadingClientCert {
    paths: Option<(String, String)>,
    interval: Duration,
    state: Mutex<ClientCertState>,
}

#[derive(Debug)]
struct ClientCertState {
    checked: Instant,
    key: Arc<CertifiedKey>,
    fingerprint: [u8; 32],
}

impl ReloadingClientCert {
    pub fn from_paths(cert_path: &str, key_path: &str, interval: Duration) -> Result<Self, String> {
        let (cert, key) = read_pair(cert_path, key_path)?;
        let mut me = Self::from_der(cert, key)?;
        me.paths = Some((cert_path.to_string(), key_path.to_string()));
        me.interval = interval;
        Ok(me)
    }

    /// A fixed certificate (base64 env vars); never reloaded.
    pub fn from_der(cert: Vec<u8>, key: Vec<u8>) -> Result<Self, String> {
        let fingerprint = fingerprint(&cert, &key);
        Ok(Self {
            paths: None,
            interval: Duration::MAX,
            state: Mutex::new(ClientCertState {
                checked: Instant::now(),
                key: certified_key(cert, key)?,
                fingerprint,
            }),
        })
    }

    fn current(&self) -> Arc<CertifiedKey> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cert_path, key_path)) = &self.paths {
            if st.checked.elapsed() >= self.interval {
                st.checked = Instant::now();
                let reloaded = read_pair(cert_path, key_path).and_then(|(cert, key)| {
                    let fp = fingerprint(&cert, &key);
                    if fp == st.fingerprint {
                        Ok(None)
                    } else {
                        certified_key(cert, key).map(|k| Some((k, fp)))
                    }
                });
                match reloaded {
                    Ok(Some((key, fp))) => {
                        tracing::info!("coordinator client certificate reloaded");
                        st.key = key;
                        st.fingerprint = fp;
                    }
                    Ok(None) => {}
                    Err(e) => tracing::warn!(
                        "coordinator client certificate reload failed, keeping current: {}",
                        e
                    ),
                }
            }
        }
        st.key.clone()
    }
}

impl ResolvesClientCert for ReloadingClientCert {
    fn resolve(
        &self,
        _root_hint_subjects: &[&[u8]],
        _sigschemes: &[SignatureScheme],
    ) -> Option<Arc<CertifiedKey>> {
        Some(self.current())
    }

    fn has_certs(&self) -> bool {
        true
    }
}

fn read_pair(cert_path: &str, key_path: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
    let read = |path: &str| {
        std::fs::read(path.trim()).map_err(|e| format!("failed to read '{}': {}", path, e))
    };
    let mut certs = pem_bundle_ders(read(cert_path)?);
    let key = pem_bundle_ders(read(key_path)?)
        .into_iter()
        .next()
        .ok_or("coordinator client key file is empty")?;
    // Only the leaf is presented; nodes trust the issuing CA directly.
    let cert = certs
        .drain(..)
        .next()
        .ok_or("coordinator client certificate file is empty")?;
    Ok((cert, key))
}

fn fingerprint(cert: &[u8], key: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(cert)
        .chain_update(key)
        .finalize()
        .into()
}

fn certified_key(cert: Vec<u8>, key: Vec<u8>) -> Result<Arc<CertifiedKey>, String> {
    let key = PrivateKeyDer::try_from(key)
        .map_err(|e| format!("invalid coordinator client key: {}", e))?;
    let signing_key = provider()
        .key_provider
        .load_private_key(key)
        .map_err(|e| format!("invalid coordinator client key: {}", e))?;
    Ok(Arc::new(CertifiedKey::new(
        vec![CertificateDer::from(cert)],
        signing_key,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair, SanType};
    use std::collections::HashMap;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct Ca {
        cert: rcgen::Certificate,
        key: KeyPair,
    }

    fn ca() -> Ca {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        Ca { cert, key }
    }

    fn node_cert(ca: &Ca, uri: Option<&str>) -> (Vec<u8>, Vec<u8>) {
        let mut params = CertificateParams::new(vec!["node0.local".to_string()]).unwrap();
        if let Some(uri) = uri {
            params
                .subject_alt_names
                .push(SanType::URI(uri.try_into().unwrap()));
        }
        let key = KeyPair::generate().unwrap();
        let cert = params.signed_by(&key, &ca.cert, &ca.key).unwrap();
        (cert.der().to_vec(), key.serialize_der())
    }

    fn registry(entries: &[(&str, &str)]) -> CommitteeRegistry {
        let map: HashMap<String, String> = entries
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Arc::new(tokio::sync::RwLock::new(map))
    }

    /// Handshake against a node presenting `server`; returns the client verdict.
    async fn connect(
        trusted_ca: &Ca,
        server: (Vec<u8>, Vec<u8>),
        registry: CommitteeRegistry,
    ) -> Result<(), String> {
        let server_cfg = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(server.0)],
                PrivateKeyDer::try_from(server.1).unwrap(),
            )
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_cfg));
        let client_cfg = client_config(&[trusted_ca.cert.der().to_vec()], None, registry).unwrap();
        let connector = tokio_rustls::TlsConnector::from(Arc::new(client_cfg));
        let (client_io, server_io) = tokio::io::duplex(16 * 1024);

        tokio::spawn(async move {
            if let Ok(mut s) = acceptor.accept(server_io).await {
                let _ = s.write_all(b"k").await;
                let _ = s.flush().await;
            }
        });
        let name = ServerName::try_from("node0.local").unwrap();
        let mut s = connector
            .connect(name, client_io)
            .await
            .map_err(|e| e.to_string())?;
        let mut buf = [0u8; 1];
        s.read_exact(&mut buf).await.map_err(|e| e.to_string())?;
        Ok(())
    }

    const ADDR: &str = "GAAZI4TCR3TY5OJHCTJC2A4QSY6CJWJH5IAJTGKIN2ER7LBNVKOCCWN7";

    #[tokio::test]
    async fn accepts_registered_node_identity() {
        let ca = ca();
        let server = node_cert(&ca, Some("stellpoker://node/0"));
        assert_eq!(connect(&ca, server, registry(&[("0", ADDR)])).await, Ok(()));
    }

    #[tokio::test]
    async fn rejects_unregistered_node_identity() {
        let ca = ca();
        let server = node_cert(&ca, Some("stellpoker://node/7"));
        let err = connect(&ca, server, registry(&[("0", ADDR)]))
            .await
            .unwrap_err();
        assert!(err.contains("not a registered committee member"), "{err}");
    }

    #[tokio::test]
    async fn rejects_cert_without_node_identity() {
        let ca = ca();
        let server = node_cert(&ca, None);
        assert!(connect(&ca, server, registry(&[("0", ADDR)]))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn rejects_cert_from_untrusted_ca() {
        let (trusted, rogue) = (ca(), ca());
        let server = node_cert(&rogue, Some("stellpoker://node/0"));
        assert!(connect(&trusted, server, registry(&[("0", ADDR)]))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn deregistered_node_is_rejected_on_next_connection() {
        let ca = ca();
        let server = node_cert(&ca, Some("stellpoker://node/0"));
        let reg = registry(&[("0", ADDR)]);
        let client_cfg =
            Arc::new(client_config(&[ca.cert.der().to_vec()], None, reg.clone()).unwrap());
        let server_cfg = Arc::new(
            rustls::ServerConfig::builder_with_provider(provider())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![CertificateDer::from(server.0)],
                    PrivateKeyDer::try_from(server.1).unwrap(),
                )
                .unwrap(),
        );
        let once = |client_cfg: Arc<rustls::ClientConfig>,
                    server_cfg: Arc<rustls::ServerConfig>| async move {
            let (c, s) = tokio::io::duplex(16 * 1024);
            tokio::spawn(async move {
                if let Ok(mut s) = tokio_rustls::TlsAcceptor::from(server_cfg).accept(s).await {
                    let _ = s.write_all(b"k").await;
                    let _ = s.flush().await;
                }
            });
            let mut conn = tokio_rustls::TlsConnector::from(client_cfg)
                .connect(ServerName::try_from("node0.local").unwrap(), c)
                .await?;
            let mut b = [0u8; 1];
            conn.read_exact(&mut b).await.map(|_| ())
        };
        assert!(once(client_cfg.clone(), server_cfg.clone()).await.is_ok());
        reg.write().await.clear();
        assert!(once(client_cfg, server_cfg).await.is_err());
    }

    #[tokio::test]
    async fn rejects_while_registry_write_in_flight() {
        let ca = ca();
        let server = node_cert(&ca, Some("stellpoker://node/0"));
        let reg = registry(&[("0", ADDR)]);
        let _write = reg.clone().write_owned().await;
        assert!(connect(&ca, server, reg).await.is_err());
    }

    #[test]
    fn node_ids_ignores_other_uris() {
        let ca = ca();
        let (der, _) = node_cert(&ca, Some("stellpoker://coordinator/c0"));
        assert!(node_ids(&der).unwrap().is_empty());
        let (der, _) = node_cert(&ca, Some("stellpoker://node/2"));
        assert_eq!(node_ids(&der).unwrap(), ["2"]);
    }

    #[test]
    fn client_config_rejects_bad_ca_and_key() {
        assert!(client_config(&[vec![1, 2, 3]], None, registry(&[])).is_err());
        let ca = ca();
        let (cert, _) = node_cert(&ca, None);
        assert!(ReloadingClientCert::from_der(cert, vec![0u8; 4]).is_err());
    }

    fn pem(label: &str, der: &[u8]) -> String {
        use base64::Engine as _;
        let b64 = base64::engine::general_purpose::STANDARD.encode(der);
        format!("-----BEGIN {label}-----\n{b64}\n-----END {label}-----\n")
    }

    #[test]
    fn pem_bundle_ders_splits_blocks() {
        let bundle = pem("CERTIFICATE", &[1, 2]) + &pem("CERTIFICATE", &[3]);
        assert_eq!(
            pem_bundle_ders(bundle.into_bytes()),
            vec![vec![1, 2], vec![3]]
        );
        assert_eq!(pem_bundle_ders(vec![0x30, 1]), vec![vec![0x30, 1]]);
    }

    #[test]
    fn client_cert_reloads_renewed_files_and_survives_bad_ones() {
        let dir = tempfile::tempdir().unwrap();
        let (cert_path, key_path) = (dir.path().join("c.pem"), dir.path().join("k.pem"));
        let ca = ca();
        let write = |(cert, key): &(Vec<u8>, Vec<u8>)| {
            std::fs::write(&cert_path, pem("CERTIFICATE", cert)).unwrap();
            std::fs::write(&key_path, pem("PRIVATE KEY", key)).unwrap();
        };
        let first = node_cert(&ca, Some("stellpoker://coordinator/c0"));
        write(&first);
        let resolver = ReloadingClientCert::from_paths(
            cert_path.to_str().unwrap(),
            key_path.to_str().unwrap(),
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(resolver.current().cert[0].as_ref(), first.0.as_slice());

        let second = node_cert(&ca, Some("stellpoker://coordinator/c0"));
        write(&second);
        assert_eq!(resolver.current().cert[0].as_ref(), second.0.as_slice());

        std::fs::write(&key_path, b"garbage").unwrap();
        assert_eq!(resolver.current().cert[0].as_ref(), second.0.as_slice());
        assert!(resolver.has_certs());
    }

    #[test]
    fn fixed_client_cert_is_never_reloaded() {
        let ca = ca();
        let (cert, key) = node_cert(&ca, Some("stellpoker://coordinator/c0"));
        let resolver = ReloadingClientCert::from_der(cert.clone(), key).unwrap();
        assert_eq!(resolver.current().cert[0].as_ref(), cert.as_slice());
    }

    #[tokio::test]
    async fn node_requiring_client_auth_accepts_coordinator_cert() {
        let ca = ca();
        let (node_der, node_key) = node_cert(&ca, Some("stellpoker://node/0"));
        let (coord_der, coord_key) = node_cert(&ca, Some("stellpoker://coordinator/c0"));
        let mut roots = RootCertStore::empty();
        roots.add(ca.cert.der().clone()).unwrap();
        let client_verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
            Arc::new(roots),
            provider(),
        )
        .build()
        .unwrap();
        let server_cfg = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_client_cert_verifier(client_verifier)
            .with_single_cert(
                vec![CertificateDer::from(node_der)],
                PrivateKeyDer::try_from(node_key).unwrap(),
            )
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_cfg));
        let resolver =
            Arc::new(ReloadingClientCert::from_der(coord_der.clone(), coord_key).unwrap());
        let client_cfg = client_config(
            &[ca.cert.der().to_vec()],
            Some(resolver),
            registry(&[("0", ADDR)]),
        )
        .unwrap();
        let connector = tokio_rustls::TlsConnector::from(Arc::new(client_cfg));
        let (client_io, server_io) = tokio::io::duplex(16 * 1024);
        let server = tokio::spawn(async move {
            let mut s = acceptor.accept(server_io).await.unwrap();
            s.write_all(b"k").await.unwrap();
            s.flush().await.unwrap();
            let (_, conn) = s.get_ref();
            conn.peer_certificates().unwrap()[0].to_vec()
        });
        let mut s = connector
            .connect(ServerName::try_from("node0.local").unwrap(), client_io)
            .await
            .unwrap();
        let mut buf = [0u8; 1];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(server.await.unwrap(), coord_der);
    }
}
