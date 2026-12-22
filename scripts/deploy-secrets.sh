#!/usr/bin/env bash
# Decrypt secrets/<env>.enc.yaml at deploy time and apply it as a Kubernetes
# Secret (Issue #966). The plaintext only exists in this pipe, never on disk.
#
#   SOPS_AGE_KEY_FILE=... scripts/deploy-secrets.sh <env> <namespace> [secret-name]
#
# The default secret name matches the coordinator chart's `existingSecret`
# (key `committee-secret`). For hosts without Kubernetes, inject the values
# into the process environment instead of writing a .env file:
#   sops exec-env secrets/<env>.enc.yaml 'docker compose up -d'
set -euo pipefail
env_name="${1:?usage: deploy-secrets.sh <env> <namespace> [secret-name]}"
namespace="${2:?usage: deploy-secrets.sh <env> <namespace> [secret-name]}"
secret_name="${3:-stellpoker-${env_name}}"
file="$(git rev-parse --show-toplevel)/secrets/${env_name}.enc.yaml"

sops -d --output-type dotenv "${file}" \
  | kubectl -n "${namespace}" create secret generic "${secret_name}" \
      --from-env-file=/dev/stdin --dry-run=client -o yaml \
  | kubectl -n "${namespace}" apply -f -
