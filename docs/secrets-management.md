# Secrets management (SOPS + age)

Issue #966. Operator keys, the committee signing key, the treasury account and
database credentials are never committed or left on disk in plaintext.

## Layout

| Path | Contents |
|---|---|
| `secrets/<env>.enc.yaml` | SOPS-encrypted key/value file per environment |
| `.sops.yaml` | which age recipients each environment is encrypted to |
| `.env.example`, `.env.staging.example` | placeholders only, for local development |

Keys in `<env>.enc.yaml` are the Kubernetes Secret keys the charts read, e.g.
`committee-secret` (coordinator `existingSecret`) and `database-url`.

Each environment is encrypted to two age recipients: that environment's
deploy key (held by the deploy pipeline as a CI secret) and an offline
break-glass key held by two maintainers. Nobody else can decrypt.

## Day to day

```bash
# edit (decrypts in memory, re-encrypts on save)
SOPS_AGE_KEY_FILE=~/keys/staging.key sops secrets/staging.enc.yaml

# deploy: decrypt in a pipe straight into a Kubernetes Secret
SOPS_AGE_KEY_FILE=... scripts/deploy-secrets.sh staging stellpoker-staging
```

On hosts without Kubernetes, start the service under `sops exec-env` so the
values only exist in the process environment:

```bash
sops exec-env secrets/staging.enc.yaml 'docker compose up -d'
```

After boot no plaintext secret is required on disk: the coordinator reads
`COMMITTEE_SECRET` and `DATABASE_URL` from its environment, which Kubernetes
fills from the Secret (`secretKeyRef`), not from a mounted file. Do not keep a
`.env` on production hosts; CI rejects tracked `.env` files
(`scripts/check-secrets.sh`).

Not migrated yet: `scripts/deploy-staging.sh` and `docker-compose.staging.yml`
still read `.env.staging` from the host. Move them to `sops exec-env` (and
list the secret variables under `environment:`) before relying on this for
staging.

## Rotation

Rotate on a schedule (quarterly), when someone with access leaves, and
immediately after any suspected leak.

1. **Rotate the secret itself** where it lives: a new committee key
   (`docs/committee-setup.md`, on-chain registration), a new database
   password, a new treasury signer. Re-encryption alone does not help once a
   plaintext value has leaked.
2. Write the new value: `sops secrets/<env>.enc.yaml`.
3. **Rotate the age key** when the deploy key may be exposed:
   1. `age-keygen -o new.key`; put its public key in `.sops.yaml` in place of
      the old deploy key.
   2. `sops updatekeys -y secrets/<env>.enc.yaml` (re-wraps the data key for
      the new recipients).
   3. `sops rotate -i secrets/<env>.enc.yaml` (new data key, so an old copy of
      the file plus the old key is useless).
   4. Replace the deploy key in CI with `new.key`; destroy the old key.
4. Deploy with `scripts/deploy-secrets.sh` and restart the affected pods.
5. Confirm the old value no longer works (old DB password refused, old
   committee key deregistered).

`scripts/secrets-rotation-drill.sh` runs steps 3.1 to 3.3 with throwaway keys
in CI (`security-regression.yml`, "Secrets rotation drill"). It checks that the
new and break-glass keys decrypt, the retired key does not, and no plaintext
remains in the file.

## Leaked backup

A backup that contains only `secrets/*.enc.yaml` exposes nothing without an
age key. If a backup or host copy contained a plaintext value or a deploy
key, treat every value in that environment as leaked and run the full
rotation above.
