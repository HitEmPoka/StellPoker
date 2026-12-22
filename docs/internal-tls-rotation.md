# Internal TLS: client certificates and rotation

Covers coordinator ⇄ MPC node mutual TLS (Issue #967) and certificate
rotation without restarts (Issue #968).

## Identities

A private CA issues every internal certificate. Each certificate names its
holder in a URI subject-alternative name:

| Holder | URI SAN | Checked by |
|---|---|---|
| MPC node `n` (serving cert) | `stellpoker://node/<n>` | coordinator: `n` must be in the committee registry, which maps it to the node's on-chain Stellar address |
| Coordinator instance (client cert) | `stellpoker://coordinator/<instance>` | node: CA chain, expiry, CRL, then `MPC_ALLOWED_CLIENT_IDS` |

The node's DNS name (e.g. `mpc-node-0.mpc-node-headless`) also goes in a DNS
SAN, because the coordinator checks the hostname as usual.

The committee registry is seeded from `MPC_NODE_<n>_ADDRESS` and updated by
`POST /api/mpc/identity/register`. A node whose certificate id is not
registered fails the TLS handshake.

## Configuration

Node (`services/node/src/tls.rs`):

| Variable | Purpose |
|---|---|
| `TLS_SERVER_CERT_PATH`, `TLS_SERVER_KEY_PATH` | serving cert (PEM leaf + chain) and key |
| `MPC_CLIENT_CA_PATH` | CA bundle trusted for coordinator client certs |
| `MPC_CLIENT_CRL_PATHS` | comma-separated CRLs from that CA (optional) |
| `MPC_ALLOWED_CLIENT_IDS` | comma-separated coordinator URIs; unset means any `stellpoker://coordinator/...` from the CA |
| `TLS_RELOAD_INTERVAL_SECS` | how often the files above are re-read (default 60) |
| `MPC_ALLOW_UNAUTHENTICATED_CLIENTS` | `true` disables client auth; development only |

With TLS on, the node refuses to start unless `MPC_CLIENT_CA_PATH`, a
`COORDINATOR_TLS_PIN_*` pin or the explicit opt-out is set. The pin variables
from `scripts/setup-dkg.sh` keep working, but a full-cert pin breaks at every
renewal, so use the CA mode anywhere certificates rotate.

Coordinator (`services/coordinator/src/mpc.rs`):

| Variable | Purpose |
|---|---|
| `MPC_NODE_CA_PATH` | CA bundle for node serving certs; enables identity checks |
| `COORDINATOR_CLIENT_CERT_PATH`, `COORDINATOR_CLIENT_KEY_PATH` | client cert and key, re-read every `TLS_RELOAD_INTERVAL_SECS` |
| `MPC_NODE_0..2` | node URLs; use `https://` |

## Issuing certificates

Recommended lifetime: 7 days, renewed with 56 hours left (cert-manager:
`duration: 168h`, `renewBefore: 56h`). Example with `step`:

```bash
step ca certificate "mpc-node-0.mpc-node-headless" node0.crt node0.key \
  --san mpc-node-0.mpc-node-headless --san stellpoker://node/0 --not-after 168h
step ca certificate "coordinator-a" coord.crt coord.key \
  --san stellpoker://coordinator/coordinator-a --not-after 168h
```

In Kubernetes, issue one `Certificate` per node and per coordinator from a CA
`ClusterIssuer`, and mount each Secret only into its own pod. Kubelet updates
mounted Secret files in place (do not use `subPath`), and the services read
them on their next reload tick. Do not mount every node's Secret into every
pod of the StatefulSet: that would give each node the others' private keys.

## How a renewal is picked up

- Node: every `TLS_RELOAD_INTERVAL_SECS` it re-reads cert, key, CA and CRLs.
  When they changed and build a valid config, new connections use them.
  Open connections keep the session they negotiated. A broken file is logged
  (`TLS reload failed, keeping current certificates`) and the old certificate
  stays in service.
- Coordinator: the client certificate is re-read during the next handshake
  after the interval. Changing `MPC_NODE_CA_PATH` still needs a restart; CA
  rotation is a planned event (see below).

## Revocation

1. Remove the identity from `MPC_ALLOWED_CLIENT_IDS` (node) or deregister the
   node from the committee registry (coordinator). Takes effect on the next
   reload, or on the next handshake for the registry.
2. Publish a CRL that lists the certificate's serial and point
   `MPC_CLIENT_CRL_PATHS` at it. The node rejects the certificate from the
   next reload on.
3. Certificates are checked at the TLS handshake only. A connection that was
   already open when a certificate was revoked keeps working until it closes;
   the coordinator's HTTP pool keeps idle connections for up to 90 s. To cut
   them at once, restart the affected node or coordinator after steps 1-2.
4. Short lifetimes stop a revoked certificate from opening new connections
   once it expires, even if steps 1-2 were missed. They do not end
   connections that are already open.

## Alerting

`infrastructure/monitoring/tls-cert-expiry-rules.yaml`:

- `MpcNodeCertRenewalOverdue` (warning): a node's serving cert has under 1.5
  days left, i.e. renewal at 2.3 days did not happen.
- `MpcNodeCertExpiringSoon` (critical): under 12 hours left.
- `InternalCertRenewalOverdue`: the same check on cert-manager's metric, which
  also covers the coordinator's client certificate.

`mpc_node_cert_expiry_days{cert_type="server"}` comes from the certificate the
node actually loaded and is updated on every reload.

## Staging drill

Run before enabling the CA mode in production and after any issuer change.

1. Issue node and coordinator certificates with a 2-hour lifetime and set
   `TLS_RELOAD_INTERVAL_SECS=30`.
2. Start a load test against staging (`load-testing/`) and leave it running.
3. Re-issue the node 0 certificate in place. Within 30 s the node logs
   `TLS certificates reloaded`, and `mpc_node_cert_expiry_days` jumps.
   No request in the load test may fail.
4. Re-issue the coordinator certificate; check the coordinator log for
   `coordinator client certificate reloaded` with no failed MPC calls.
5. Stop renewal for node 1 and let its certificate run down. The warning
   alert must fire before the critical one, and both before expiry.
6. Revoke the coordinator certificate via CRL. New connections to the nodes
   fail; renew it and confirm recovery without a restart.
7. Record timings and any failed requests in the drill log.

## Emergency renewal

Issue a certificate by hand with the same SANs, write it over the mounted
files (or update the Secret), and wait one reload interval. No restart.

## CA rotation

Add the new CA to `MPC_CLIENT_CA_PATH` and `MPC_NODE_CA_PATH` next to the old
one (bundles may hold several CAs), restart the coordinators, move issuance
to the new CA, wait one full certificate lifetime, then remove the old CA.
