#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
EXAMPLE_DIR="$(dirname "$SCRIPT_DIR")"
CONTRACT_DIR="$EXAMPLE_DIR/contract"
NETWORK="${NETWORK:-testnet}"
DEPLOYER_IDENTITY="${DEPLOYER_IDENTITY:-alice}"

cd "$CONTRACT_DIR"
stellar contract build

WASM_PATH="target/wasm32-unknown-unknown/release/card_battle_contract.wasm"
CONTRACT_ID="$(stellar contract deploy \
  --wasm "$WASM_PATH" \
  --source "$DEPLOYER_IDENTITY" \
  --network "$NETWORK")"

echo "Deployed CardBattleContract ($NETWORK): $CONTRACT_ID"
