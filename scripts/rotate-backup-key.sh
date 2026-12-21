#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"

BACKUP_DIR="${BACKUP_DIR:-${PROJECT_ROOT}/backups}"
DB_NAME="${DB_NAME:-coordinator_db}"
BACKUP_KEYRING_DIR="${BACKUP_KEYRING_DIR:-${PROJECT_ROOT}/.keys/backup}"
NEW_KEY_VERSION="${NEW_KEY_VERSION:-}"
NEW_GPG_RECIPIENT="${NEW_GPG_RECIPIENT:-}"
OLD_KEY_VERSION="${OLD_KEY_VERSION:-}"

log() { echo "[$(date +'%Y-%m-%d %H:%M:%S')] $*"; }
error() { echo "[$(date +'%Y-%m-%d %H:%M:%S')] ERROR: $*" >&2; exit 1; }

usage() {
  cat <<EOF
Usage: $0 --new-version VERSION --recipient GPG_RECIPIENT [--old-version VERSION]

Re-wrap backup data-key envelopes with a new GPG key version.
This does NOT decrypt/re-upload backup payloads.

Env:
  BACKUP_DIR          backup root (default: ./backups)
  BACKUP_KEYRING_DIR  directory containing GPG keyrings (default: ./.keys/backup)
  DB_NAME             backup filename prefix (default: coordinator_db)
EOF
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --new-version) NEW_KEY_VERSION="$2"; shift 2;;
    --recipient) NEW_GPG_RECIPIENT="$2"; shift 2;;
    --old-version) OLD_KEY_VERSION="$2"; shift 2;;
    -h|--help) usage;;
    *) error "Unknown arg: $1";;
  esac
done

[ -n "$NEW_KEY_VERSION" ] || error "--new-version is required"
[ -n "$NEW_GPG_RECIPIENT" ] || error "--recipient is required"
command -v gpg >/dev/null 2>&1 || error "gpg is required"

export GNUPGHOME="$BACKUP_KEYRING_DIR"
mkdir -p "$GNUPGHOME"
chmod 700 "$GNUPGHOME"

shopt -s nullglob
mapfile -t envelopes < <(find "$BACKUP_DIR" -type f -name "${DB_NAME}_*.data.key.gpg")
[ ${#envelopes[@]} -gt 0 ] || error "No backup key envelopes found under $BACKUP_DIR"

log "Rotating backup key envelopes to version=$NEW_KEY_VERSION recipient=$NEW_GPG_RECIPIENT"
for env_file in "${envelopes[@]}"; do
  base="${env_file%.data.key.gpg}"
  meta="${base}.metadata"
  # skip if already has new version envelope
  new_env="${base}.data.key.${NEW_KEY_VERSION}.gpg"
  if [ -f "$new_env" ]; then
    log "skip (already wrapped): $(basename "$new_env")"
    continue
  fi

  key_version=""
  if [ -n "$OLD_KEY_VERSION" ]; then
    key_version="$OLD_KEY_VERSION"
  elif [ -f "$meta" ]; then
    key_version=$(sed -n 's/.*"key_version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$meta" | head -1)
  fi

  tmp=$(mktemp)
  trap 'rm -f "$tmp"' EXIT
  # decrypt existing envelope (uses keyring; old key must be present)
  gpg --batch --yes --decrypt -o "$tmp" "$env_file" >/dev/null 2>&1 || error "Failed to decrypt envelope: $env_file (ensure old key is in $GNUPGHOME)"
  gpg --batch --yes --trust-model always -r "$NEW_GPG_RECIPIENT" --encrypt -o "$new_env" "$tmp"
  rm -f "$tmp"
  trap - EXIT

  # Update metadata to record available key versions / current key.
  if [ -f "$meta" ]; then
    python3 - "$meta" "$NEW_KEY_VERSION" <<'PY'
import json,sys
p=sys.argv[1]
v=sys.argv[2]
m=json.load(open(p))
versions=m.get('key_versions') or []
if m.get('key_version') and m['key_version'] not in versions:
    versions.append(m['key_version'])
if v not in versions:
    versions.append(v)
m['key_versions']=versions
m['key_version']=v
m['rewrapped_at']=__import__('datetime').datetime.utcnow().strftime('%Y-%m-%dT%H:%M:%SZ')
open(p,'w').write(json.dumps(m,indent=2)+"\n")
PY
  fi
  log "rewrapped: $(basename "$base") -> $(basename "$new_env")"
done

log "Rotation complete. Verify restore with current key before removing old key material."
