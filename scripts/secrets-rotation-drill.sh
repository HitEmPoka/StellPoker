#!/usr/bin/env bash
# Exercise the SOPS/age rotation procedure in docs/secrets-management.md
# end to end with throwaway keys (Issue #966). Run by CI; needs sops and age.
set -euo pipefail
work="$(mktemp -d)"
trap 'rm -rf "${work}"' EXIT
cd "${work}"

age-keygen -o old.key 2>/dev/null
age-keygen -o new.key 2>/dev/null
age-keygen -o breakglass.key 2>/dev/null
pub() { age-keygen -y "$1"; }

recipients() { printf 'creation_rules:\n  - path_regex: drill\\.enc\\.yaml$\n    age: %s,%s\n' "$1" "$(pub breakglass.key)" > .sops.yaml; }

secret_value="SDRILL$(head -c 24 /dev/urandom | base64 | tr -dc 'A-Z2-7' | head -c 40)"
printf 'committee-secret: %s\ndatabase-url: postgres://drill:%s@db:5432/drill\n' \
  "${secret_value}" "$(head -c 12 /dev/urandom | base64 | tr -dc 'a-zA-Z0-9')" > drill.enc.yaml

recipients "$(pub old.key)"
sops -e -i drill.enc.yaml
grep -q "${secret_value}" drill.enc.yaml && { echo "FAIL: plaintext left after encrypt"; exit 1; }

decrypt_with() { SOPS_AGE_KEY_FILE="$1" sops -d --extract '["committee-secret"]' drill.enc.yaml; }
[[ "$(decrypt_with old.key)" == "${secret_value}" ]] || { echo "FAIL: old key cannot decrypt before rotation"; exit 1; }

# Rotation step 1: replace the deploy recipient, keep break-glass.
recipients "$(pub new.key)"
SOPS_AGE_KEY_FILE=old.key sops updatekeys -y drill.enc.yaml
# Rotation step 2: new data key, so a copy of the old one is useless.
SOPS_AGE_KEY_FILE=new.key sops rotate -i drill.enc.yaml

[[ "$(decrypt_with new.key)" == "${secret_value}" ]] || { echo "FAIL: new key cannot decrypt"; exit 1; }
[[ "$(decrypt_with breakglass.key)" == "${secret_value}" ]] || { echo "FAIL: break-glass key cannot decrypt"; exit 1; }
if decrypt_with old.key >/dev/null 2>&1; then echo "FAIL: retired key still decrypts"; exit 1; fi
grep -q "${secret_value}" drill.enc.yaml && { echo "FAIL: plaintext left after rotation"; exit 1; }

echo "secrets rotation drill passed"
