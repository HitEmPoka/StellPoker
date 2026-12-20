# Card Battle — Example dApp on `stellar-zk-cards`

A minimal two-player on-chain Card Battle game built on [`stellar-zk-cards`](../../stellar-zk-cards) and Stellar Soroban.

Each player submits a `stellar_zk_cards::Card` value (`0..=51`), the contract validates both cards with `Card::is_valid()`, compares ranks (with suit as tiebreaker), and stores the winner on-chain.

## Structure

- `contract/` — `#![no_std]` Soroban smart contract using `stellar-zk-cards`
- `frontend/` — Static HTML/JS UI that decodes `0..=51` card values and submits/simulates battles via Freighter
- `scripts/deploy.sh` — Builds the WASM contract and deploys it to Stellar Testnet

## Quick Start

### 1. Test and Deploy the Contract

```bash
cd examples/card-battle/contract
cargo test

cd ..
DEPLOYER_IDENTITY=alice ./scripts/deploy.sh
```

### 2. Run the Frontend

Serve `examples/card-battle/frontend` with any static file server:

```bash
cd examples/card-battle/frontend
python3 -m http.server 4173
```

Open `http://localhost:4173`, paste the deployed contract ID, and play a round.
