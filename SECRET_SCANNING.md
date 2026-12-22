# Secret Scanning

StellPoker keeps no plaintext secret in git (Issue #966). Real values live in
SOPS-encrypted files under `secrets/`; see `docs/secrets-management.md`.

## What CI checks

`scripts/check-secrets.sh <git-range>` runs in `ci.yml` on every PR (base..head)
and push (before..after). It fails when:

1. a real env file is tracked (anything matching `.env*` that is not `*.example`);
2. a file under `secrets/` is not SOPS-encrypted;
3. gitleaks finds a secret in the commits in range, using `.gitleaks.toml`:
   - the upstream default rules (cloud keys, tokens, private keys, ...);
   - `stellar-secret-seed`: Stellar `S...` secret seeds (committee, treasury,
     operator keys);
   - `database-url-password`: database URLs with an inline password.

`security-regression.yml` also scans the full PR history with the gitleaks
action and runs the SOPS rotation drill (`scripts/secrets-rotation-drill.sh`).

## Allowlisting

- Placeholder values (`S...`, `password`, `${VAR}`, `<value>`) are allowlisted
  by value in `.gitleaks.toml`. Use one of those in examples and docs.
- Do not allowlist whole files: a real key pasted into `.env.example` is
  exactly the leak this is meant to catch.
- For a reviewed false positive, add its fingerprint to `.gitleaksignore`.

## Run locally

```bash
scripts/check-secrets.sh origin/main..HEAD
```

## If a secret was committed

1. Treat it as compromised: rotate it now (`docs/secrets-management.md`).
   Removing the commit does not help once it was pushed.
2. Remove it from the branch before merge.
3. Record the incident (`docs/incident-response.md`).
