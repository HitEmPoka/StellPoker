#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage:
  privacy-request.sh export <wallet> <output.json>
  privacy-request.sh erase <wallet>

Environment: DATABASE_URL or DB_HOST/DB_PORT/DB_NAME/DB_USER/DB_PASSWORD.
EOF
}

command="${1:-}"
wallet="${2:-}"
[[ -n "$command" && -n "$wallet" ]] || { usage; exit 2; }
psql_args=(-v ON_ERROR_STOP=1)
for pair in DB_HOST DB_PORT DB_NAME DB_USER; do :; done
host="${DB_HOST:-localhost}"; port="${DB_PORT:-5432}"; name="${DB_NAME:-coordinator_db}"; user="${DB_USER:-coordinator}"

export PGPASSWORD="${DB_PASSWORD:-}"

escape_sql() {
  printf "%s" "$1" | sed "s/'/''/g"
}
wallet_sql=$(escape_sql "$wallet")

case "$command" in
  export)
    output="${3:?output path is required}"
    request_id=$(cat /proc/sys/kernel/random_uuid 2>/dev/null || uuidgen)
    psql -h "$host" -p "$port" -U "$user" -d "$name" "${psql_args[@]}" -c \
      "INSERT INTO data_subject_requests (request_id,wallet_address,action,status,completed_at) VALUES ('$request_id','$wallet_sql','export','completed',NOW())" >/dev/null
    {
      echo "{"
      for spec in \
        "auth_nonces:address='$wallet_sql'" \
        "player_stats:address='$wallet_sql'" \
        "audit_logs:requester_address='$wallet_sql'" \
        "rate_limit_configs:wallet_address='$wallet_sql'" \
        "game_tables:('$wallet_sql'=ANY(player_order) OR showdown_winner='$wallet_sql')"; do
        table=${spec%%:*}; where=${spec#*:}
        echo "  \"$table\": "
        psql -h "$host" -p "$port" -U "$user" -d "$name" -t -A -c "SELECT coalesce(json_agg(row_to_json(t)), '[]'::json) FROM (SELECT * FROM $table WHERE $where) t" |
          sed '2,$s/^/  /'
        echo ","
      done
      echo "  \"generated_at\": \"$(date -u +%Y-%m-%dT%H:%M:%SZ)\""
      echo "}"
    } > "$output"
    chmod 600 "$output"
    echo "Exported off-chain data to $output"
    ;;
  erase)
    request_id=$(cat /proc/sys/kernel/random_uuid 2>/dev/null || uuidgen)
    psql -h "$host" -p "$port" -U "$user" -d "$name" "${psql_args[@]}" <<SQL
BEGIN;
INSERT INTO data_subject_requests (request_id, wallet_address, action, status)
VALUES ('$request_id', '$wallet_sql', 'erasure', 'completed');
UPDATE game_tables SET player_order=array_replace(player_order, '$wallet_sql', '[REDACTED]'),
  showdown_winner=CASE WHEN showdown_winner='$wallet_sql' THEN '[REDACTED]' ELSE showdown_winner END
WHERE '$wallet_sql'=ANY(player_order) OR showdown_winner='$wallet_sql';
DELETE FROM auth_nonces WHERE address='$wallet_sql';
DELETE FROM player_stats WHERE address='$wallet_sql';
UPDATE audit_logs SET requester_address='[REDACTED]', ip_address='[REDACTED]'
WHERE requester_address='$wallet_sql';
UPDATE rate_limit_configs SET wallet_address=NULL WHERE wallet_address='$wallet_sql';
UPDATE data_subject_requests SET completed_at=NOW() WHERE request_id='$request_id';
COMMIT;
SQL
    echo "Erasure request $request_id completed"
    ;;
  *) usage; exit 2 ;;
esac
