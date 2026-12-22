#!/usr/bin/env bash
# Block plaintext secrets in tracked files (Issue #966).
#
#   scripts/check-secrets.sh [GIT_LOG_RANGE]
#
# 1. Only *.example env templates may be tracked; real .env files never.
# 2. Everything under secrets/ must be SOPS-encrypted.
# 3. gitleaks (.gitleaks.toml) over GIT_LOG_RANGE, or over HEAD when omitted.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
fail=0

while IFS= read -r f; do
  echo "::error file=${f}::plaintext env file is tracked; commit an encrypted secrets/*.enc.yaml instead"
  fail=1
done < <(git ls-files | grep -E '(^|/)\.env(\.[^/]*)?$' | grep -vE '\.example$' || true)

while IFS= read -r f; do
  case "${f}" in secrets/README.md) continue ;; esac
  if ! grep -qE '^sops:|"sops":|^sops_version=' "${f}"; then
    echo "::error file=${f}::not SOPS-encrypted (run: sops -e -i ${f})"
    fail=1
  fi
done < <(git ls-files secrets)

range="${1:-HEAD~1..HEAD}"
if ! gitleaks git --no-banner --redact --config .gitleaks.toml --log-opts="${range}" .; then
  echo "::error::gitleaks found secrets in ${range}"
  fail=1
fi

exit "${fail}"
