#!/usr/bin/env bash
# Issue or renew internal TLS certificates for the coordinator and MPC nodes
# (Issues #93, #967, #968). See docs/internal-tls-rotation.md.
#
#   scripts/generate-tls-certs.sh [CERT_DIR]
#
# The CA is created once and reused, so re-running this script renews the
# leaf certificates in place; running services pick them up on their next
# TLS reload tick without a restart.
#
# Env:
#   CERT_DAYS        leaf lifetime in days (default 7)
#   CA_DAYS          CA lifetime in days when a new CA is created (default 365)
#   NODE_COUNT       number of MPC nodes (default 3)
#   NODE_DNS_FORMAT  printf format for node DNS names (default mpc-node-%d)
#   COORDINATOR_ID   coordinator instance id (default coordinator)
set -euo pipefail

CERT_DIR="${1:-./certs}"
CERT_DAYS="${CERT_DAYS:-7}"
CA_DAYS="${CA_DAYS:-365}"
NODE_COUNT="${NODE_COUNT:-3}"
NODE_DNS_FORMAT="${NODE_DNS_FORMAT:-mpc-node-%d}"
COORDINATOR_ID="${COORDINATOR_ID:-coordinator}"

mkdir -p "${CERT_DIR}"
umask 077

if [[ ! -f "${CERT_DIR}/ca-key.pem" ]]; then
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
    -days "${CA_DAYS}" -subj "/CN=StellPoker Internal CA" \
    -addext "basicConstraints=critical,CA:TRUE" \
    -addext "keyUsage=critical,keyCertSign,cRLSign" \
    -keyout "${CERT_DIR}/ca-key.pem" -out "${CERT_DIR}/ca-cert.pem" 2>/dev/null
  echo "Created CA ${CERT_DIR}/ca-cert.pem"
fi

# issue <name> <CN> <subjectAltName> <extendedKeyUsage>
issue() {
  local name="$1" cn="$2" san="$3" eku="$4" tmp
  tmp="$(mktemp -d)"
  openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
    -subj "/CN=${cn}" -keyout "${tmp}/key.pem" -out "${tmp}/req.pem" 2>/dev/null
  printf 'subjectAltName=%s\nextendedKeyUsage=%s\nkeyUsage=critical,digitalSignature\nbasicConstraints=critical,CA:FALSE\n' \
    "${san}" "${eku}" > "${tmp}/ext.cnf"
  openssl x509 -req -in "${tmp}/req.pem" -CA "${CERT_DIR}/ca-cert.pem" \
    -CAkey "${CERT_DIR}/ca-key.pem" -CAcreateserial -days "${CERT_DAYS}" \
    -extfile "${tmp}/ext.cnf" -out "${tmp}/cert.pem" 2>/dev/null
  # Rename into place so a reloading service never reads a half-written file.
  mv -f "${tmp}/key.pem" "${CERT_DIR}/${name}-key.pem"
  mv -f "${tmp}/cert.pem" "${CERT_DIR}/${name}-cert.pem"
  rm -rf "${tmp}"
  echo "Issued ${CERT_DIR}/${name}-cert.pem (${CERT_DAYS}d, ${san})"
}

issue coordinator "${COORDINATOR_ID}" \
  "URI:stellpoker://coordinator/${COORDINATOR_ID}" clientAuth

for ((i = 0; i < NODE_COUNT; i++)); do
  # shellcheck disable=SC2059
  dns="$(printf "${NODE_DNS_FORMAT}" "${i}")"
  issue "node${i}" "${dns}" "DNS:${dns},URI:stellpoker://node/${i}" serverAuth
done
