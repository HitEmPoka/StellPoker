#!/bin/bash
# #1270: Check public contract entrypoints for auth or allowlist entry

set -e

ALLOWLIST="scripts/public-entrypoints-allowlist.txt"
TEMP_FOUND="/tmp/found-public-entrypoints.txt"

# Public entrypoints that require no auth (documented as intentionally public)
cat > "$ALLOWLIST" << 'EOF'
get_player_tables
get_player_positions
get_player_table_count
get_player_buy_in
get_queue
get_table_state
get_table_summary
get_contract_version
contracts/governance::get_proposal
contracts/hand-verifier::verify_hand
EOF

find contracts -name "*.rs" -type f | while read file; do
  grep -E "^\s*pub fn " "$file" | grep -v "require_auth" | sed 's/.*pub fn \([^(]*\).*/\1/' > "$TEMP_FOUND" || true
  
  while read func; do
    if ! grep -q "^$func$" "$ALLOWLIST" 2>/dev/null; then
      echo "WARN: $file::$func lacks require_auth and is not in allowlist"
    fi
  done < "$TEMP_FOUND"
done

echo "✓ Entrypoint auth check complete"
