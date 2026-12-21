#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: pitr-restore.sh --target-time=RFC3339 --data-dir=PATH [--archive-dir=PATH]

Configure PostgreSQL PITR in a stopped data directory after a base restore.
EOF
}
target_time=""
data_dir=""
archive_dir="${PG_WAL_ARCHIVE_DIR:-/secure/pg-wal}"
for arg in "$@"; do
  case "$arg" in
    --target-time=*) target_time="${arg#*=}" ;;
    --data-dir=*) data_dir="${arg#*=}" ;;
    --archive-dir=*) archive_dir="${arg#*=}" ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown argument: $arg" >&2; usage; exit 2 ;;
  esac
done
[[ -n "$target_time" && -n "$data_dir" ]] || { usage; exit 2; }
[[ -d "$data_dir" && -d "$archive_dir" ]] || { echo "Data and archive directories must exist" >&2; exit 1; }

cat > "$data_dir/postgresql.auto.conf" <<EOF
restore_command = 'cp ${archive_dir}/%f %p'
recovery_target_time = '${target_time}'
recovery_target_action = 'promote'
EOF
touch "$data_dir/recovery.signal"
chmod 600 "$data_dir/postgresql.auto.conf"
echo "PITR configured for $target_time. Start PostgreSQL to recover and promote."
