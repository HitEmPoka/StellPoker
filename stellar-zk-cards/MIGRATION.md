# Migrating `stellar-zk-cards` from `0.x` to `1.0`

This guide covers every breaking change between the `0.1.x`–`0.3.x` series and `1.0.0` of `stellar-zk-cards`, along with before/after examples for card encoding and hand evaluation and a per-release compatibility matrix.

---

## Compatibility Table

| `stellar-zk-cards` | `soroban-sdk` | Minimum Rust (`MSRV`) | Stellar Protocol | Status |
|---|---|---|---|---|
| `0.1.x` | `20.0.0` – `21.x` | `1.74.0` | Protocol 20–21 | Legacy (pinned `u32` inputs, panicking `Card::new`) |
| `0.2.x` | `22.0.0` | `1.81.0` | Protocol 22–24 | Transitional (`#![no_std]` fixed-array evaluator, `HandRank::beats`) |
| `0.3.x` | `22.0.0` | `1.84.0` | Protocol 25–26 (X-Ray / Yardstick) | Pre-1.0 (`CardError`, `TryFrom<u32>`, `HandRank::category() -> HandCategory`) |
| `1.0.0` | `22.0.0`+ | `1.84.0` | Protocol 25–26+ | Stable 1.0 API |

---

## Summary of Breaking Changes (`0.1.0` -> `1.0.0`)

### 1. Fallible Card Construction (`0.1.0` / `0.2.x` -> `0.3.0` / `1.0.0`)
- **`0.1.0`–`0.2.x`:** `Card::new(suit: u32, rank: u32) -> Card` panicked when `suit >= 4` or `rank >= 13`, and `Card { value }` allowed out-of-range values unless `card.is_valid()` was checked manually.
- **`1.0.0`:** `Card::try_new(suit: u8, rank: u8) -> Result<Card, CardError>` and `TryFrom<u32> for Card` validate bounds (`0..52`) without panicking in Soroban contracts. `Card::value` is `u32` (6-bit range `0..=51`) and `Card::from_raw_unchecked` is marked `unsafe` or gated behind explicit validation.

### 2. Typed `Suit` and `Rank` Accessors (`0.2.x` -> `1.0.0`)
- **`0.1.0`:** `card.suit()` and `card.rank()` returned raw `u32` indices (`0..=3` and `0..=12`).
- **`1.0.0`:** `Suit` (`Clubs`, `Diamonds`, `Hearts`, `Spades`) and `Rank` (`Two`..`Ace`) enums are `#[contracttype]`-compatible and implement `From<Suit> for u32` / `From<Rank> for u32` for Noir BN254 field serialization.

### 3. Fixed-Size Stack Arrays in `evaluate_hand` (`0.1.0` -> `0.2.0` -> `1.0.0`)
- **`0.1.0`:** Early prototypes accepted `Vec<Card>` or `soroban_sdk::Vec<u32>`, incurring host/heap overhead.
- **`0.2.0`–`1.0.0`:** `evaluate_hand` operates purely on `#![no_std]` fixed-size slices/arrays (`&[u32; 7]` or `&[Card; 7]`) with zero heap allocation, keeping Soroban CPU instruction budgets deterministic across all `C(7, 5) = 21` combinations.

### 4. Strongly Typed `HandRank::category()` (`0.1.0` -> `0.3.0` -> `1.0.0`)
- **`0.1.0`–`0.2.x`:** `HandRank::category(&self)` returned `u32` (`self.score >> 28`), requiring callers to cast `HandCategory::FullHouse as u32` for comparisons.
- **`1.0.0`:** `HandRank::category(&self)` returns `HandCategory` directly. `HandRank::category_raw(&self) -> u32` remains available for compact serialization.

### 5. `HandRank::new` Validation & Tiebreaker Masking (`0.1.0` -> `1.0.0`)
- **`0.1.0`:** `HandRank::new(category: u32, tiebreaker: u32)` silently masked `tiebreaker` with `0x0FFF_FFFF` without checking `category <= 9`.
- **`1.0.0`:** `HandRank::from_category(category: HandCategory, tiebreaker: u32)` replaces raw integer construction so invalid category indices cannot be forged.

### 6. `soroban-sdk` 20 -> 22 Alignment (`0.1.0` -> `0.2.0+`)
- **`0.1.0`:** Targeted `soroban-sdk = "20.0.0"`.
- **`0.2.0`–`1.0.0`:** Targets `soroban-sdk = "22.0.0"` with `#[contracttype]` XDR layout stability for `Card`, `HandCategory`, and `HandRank`.

---

## Before / After Migration Snippets

### Card Encoding

**Before (`0.1.x`):**

```rust
use stellar_zk_cards::{Card, DECK_SIZE};

let ace_spades = Card::new(3, 12); // panics on out-of-range suit/rank
assert!(ace_spades.is_valid());
assert_eq!(ace_spades.value, 51);
assert_eq!(ace_spades.suit(), 3);
assert_eq!(ace_spades.rank(), 12);
assert!(ace_spades.value < DECK_SIZE);
```

**After (`1.0.0`):**

```rust
use stellar_zk_cards::{Card, CardError, Rank, Suit};

let ace_spades = Card::try_new(Suit::Spades, Rank::Ace)?;
assert_eq!(ace_spades.value(), 51);
assert_eq!(ace_spades.suit(), Suit::Spades);
assert_eq!(ace_spades.rank(), Rank::Ace);

// Converting from a Noir BN254 public input u32:
let decoded = Card::try_from(51u32)?;
assert_eq!(decoded, ace_spades);
# Ok::<(), CardError>(())
```

### Hand Evaluation and Comparison

**Before (`0.1.x`):**

```rust
use stellar_zk_cards::{Card, HandCategory, evaluate_hand};

let hole1 = Card::new(3, 12); // Ace of Spades
let hole2 = Card::new(2, 11); // King of Hearts
let board = [
    Card::new(0, 12),
    Card::new(1, 12),
    Card::new(0, 11),
    Card::new(1, 11),
    Card::new(2, 10),
];

let seven = [
    hole1.value,
    hole2.value,
    board[0].value,
    board[1].value,
    board[2].value,
    board[3].value,
    board[4].value,
];

let rank = evaluate_hand(&seven);
assert_eq!(rank.category(), HandCategory::FullHouse as u32);
```

**After (`1.0.0`):**

```rust
use stellar_zk_cards::{Card, HandCategory, Rank, Suit, evaluate_hand};

let hole = [
    Card::try_new(Suit::Spades, Rank::Ace)?,
    Card::try_new(Suit::Hearts, Rank::King)?,
];
let board = [
    Card::try_new(Suit::Clubs, Rank::Ace)?,
    Card::try_new(Suit::Diamonds, Rank::Ace)?,
    Card::try_new(Suit::Clubs, Rank::King)?,
    Card::try_new(Suit::Diamonds, Rank::King)?,
    Card::try_new(Suit::Hearts, Rank::Queen)?,
];

let seven = [
    hole[0].value(),
    hole[1].value(),
    board[0].value(),
    board[1].value(),
    board[2].value(),
    board[3].value(),
    board[4].value(),
];

let rank = evaluate_hand(&seven);
assert_eq!(rank.category(), HandCategory::FullHouse);

let other = evaluate_hand(&[0, 1, 2, 3, 13, 14, 15]);
assert!(rank.beats(&other));
```

---

## Upgrade Checklist

1. Bump `stellar-zk-cards` and `soroban-sdk = "22"` in `Cargo.toml`.
2. Replace `Card::new(suit, rank)` with `Card::try_new(Suit::..., Rank::...)` or `Card::try_from(raw_u32)` and propagate `CardError` in contract methods.
3. Update `rank.category() == HandCategory::... as u32` checks to direct enum comparisons (`rank.category() == HandCategory::...`).
4. Ensure all card arrays passed to `evaluate_hand` are fixed-size `[u32; 7]` slices with values in `0..=51`.
5. Re-run `cargo test` and Soroban budget profiling (`./scripts/check_soroban_budgets.py`) to verify contract instruction counts.
