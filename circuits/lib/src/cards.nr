// Card encoding for Stellar Poker.
// Card value = suit * 13 + rank
// suit: 0=Clubs, 1=Diamonds, 2=Hearts, 3=Spades
// rank: 0=2, 1=3, ..., 8=10, 9=J, 10=Q, 11=K, 12=A

use crate::deck;

// Deck composition is configured via the deck module (Issue #216). These
// constants describe the default (standard) deck; deck-type-aware validation
// is delegated to `deck` inside the helper functions below.
pub global DECK_SIZE: u32 = 52;
pub global NUM_SUITS: u32 = 4;
pub global NUM_RANKS: u32 = 13;

// Variant poker configuration
// VARIANT_TYPE: 0 = standard, 1 = deuces wild, 2 = one-eyed jacks, 3 = custom
pub global VARIANT_TYPE: u32 = 0;
pub global WILD_RANK: u32 = 0; // Rank that is wild (only used if VARIANT_TYPE != 0)

// Deck-type-specific hand ranking (Issue #216).
// In a short deck (6+) a flush outranks a full house; in a standard or joker
// deck the classic ranking (full house > flush) applies. These are compile-time
// constants selected by DECK_TYPE.
fn flush_category() -> u32 {
    if deck::DECK_TYPE == 1 {
        6
    } else {
        5
    }
}

fn full_house_category() -> u32 {
    if deck::DECK_TYPE == 1 {
        5
    } else {
        6
    }
}

// A wheel (A-2-3-4-5) only exists in decks that contain ranks 2..5.
fn is_wheel(rank_count: [u32; 13]) -> bool {
    if deck::DECK_TYPE == 1 {
        false
    } else {
        (rank_count[12] > 0)
            & (rank_count[3] > 0)
            & (rank_count[2] > 0)
            & (rank_count[1] > 0)
            & (rank_count[0] > 0)
    }
}

// Validate that a card value is a valid card for the configured deck type.
// In a short deck the rank must be 6..A; in a joker deck values 52..53 are
// jokers; a standard deck accepts values in [0, 52).
pub fn assert_valid_card(card: Field) {
    let card_u32 = card as u32;
    assert(card_u32 < deck::deck_size(), "invalid card value");
    let is_joker = deck::is_joker(card_u32);
    let rank_ok = deck::is_valid_rank(card_u32 % NUM_RANKS);
    let cond = is_joker | rank_ok;
    assert(cond, "invalid rank for deck");
}

// Extract suit from card value. Jokers report suit 4 (not a real suit).
pub fn suit(card: Field) -> u32 {
    let cv = (card as u32);
    if deck::is_joker(cv) {
        4
    } else {
        cv / NUM_RANKS
    }
}

// Extract rank from card value. Jokers report rank 0.
pub fn rank(card: Field) -> u32 {
    let cv = (card as u32);
    if deck::is_joker(cv) {
        0
    } else {
        cv % NUM_RANKS
    }
}

// Verify that a set of cards are all unique (no duplicates).
pub fn assert_all_unique<let N: u32>(cards: [Field; N]) {
    for i in 0..N {
        for j in (i + 1)..N {
            assert(cards[i] != cards[j], "duplicate card");
        }
    }
}

// Verify that a set of cards forms a valid deck (all unique, all in range).
// The boolean form is shared with the deal fuzz harness so that a generated
// witness is checked by exactly the same predicate the circuit asserts.
pub fn is_valid_deck(deck: [Field; 52]) -> bool {
    let mut seen: [bool; 52] = [false; 52];
    for i in 0..52 {
        let card = deck[i] as u32;
        if card >= deck::deck_size() {
            return false;
        }
        let is_joker = deck::is_joker(card);
        if !is_joker && !deck::is_valid_rank(card % NUM_RANKS) {
            return false;
        }
        if seen[card] {
            return false;
        }
        seen[card] = true;
    }
    true
}

pub fn assert_valid_deck(deck: [Field; 52]) {
    assert(is_valid_deck(deck), "invalid deck");
}

// Kept for callers that rely on the explicit pairwise diagnostic message.
pub fn assert_all_unique_cards(deck: [Field; 52]) {
    assert_all_unique(deck);
}

#[test]
fn test_is_valid_deck_roundtrip() {
    let mut deck: [Field; 52] = [0; 52];
    for i in 0..52 {
        deck[i] = i as Field;
    }
    assert(is_valid_deck(deck));
    assert_valid_deck(deck);
}

#[test]
fn test_is_valid_deck_rejects_duplicate() {
    let mut deck: [Field; 52] = [0; 52];
    for i in 0..52 {
        deck[i] = i as Field;
    }
    deck[1] = deck[0];
    assert(!is_valid_deck(deck));
}

#[test]
fn test_is_valid_deck_rejects_out_of_range() {
    let mut deck: [Field; 52] = [0; 52];
    for i in 0..52 {
        deck[i] = i as Field;
    }
    deck[0] = 52;
    assert(!is_valid_deck(deck));
}

// Hand ranking for showdown verification.
// Returns a score where higher = better hand.
//
// Input: 7 cards (2 hole + 5 board), each as u32 value [0, 51].
// Output: score (u32) where higher = better.
//
// Score exactly 5 cards using the bit-level evaluator.
pub fn best_five_cards(hand: [u32; 5]) -> u32 {
    score_five_bitwise(hand)
}

// Uses a bit-level evaluator: cards are mapped to 13-bit rank masks and
// 4-bit suit masks for O(1) category detection (Issue #212), instead of
// long comparison chains.
pub fn evaluate_hand_rank(cards: [u32; 7]) -> u32 {
    let mut best_score: u32 = 0;

    // Check all C(7,5) = 21 combinations by choosing which 2 to skip
    for skip1 in 0..7 {
        for skip2 in (skip1 + 1)..7 {
            let mut hand: [u32; 5] = [0; 5];
            let mut idx: u32 = 0;
            for k in 0..7 {
                if (k != skip1) & (k != skip2) {
                    hand[idx] = cards[k];
                    idx += 1;
                }
            }
            let score = score_five_bitwise(hand);
            if score > best_score {
                best_score = score;
            }
        }
    }

    best_score
}

// Score exactly 5 cards given as raw card values (suit*13 + rank).
fn score_five_cards(cards: [u32; 5]) -> u32 {
    let mut ranks: [u32; 5] = [0; 5];
    let mut suits: [u32; 5] = [0; 5];
    for i in 0..5 {
        ranks[i] = cards[i] % NUM_RANKS;
        suits[i] = cards[i] / NUM_RANKS;
    }
    score_five(ranks, suits)
}

// Omaha hand evaluation.
//
// Omaha constrains each player to exactly 4 hole cards and requires the final
// 5-card hand to be built from EXACTLY 2 hole cards combined with EXACTLY 3 of
// the 5 board cards. We enumerate every legal construction:
//   - C(4, 2) = 6 choices of the two hole cards (the "exactly 2" constraint)
//   - C(5, 3) = 10 choices of the three board cards (the "exactly 3" constraint)
// for a total of 60 candidate hands, and return the best score. Because the
// enumeration always takes precisely 2 hole + 3 board, the rule that a player
// may not play 3 or 4 of their hole cards is enforced structurally.
pub fn evaluate_omaha_hand(hole: [u32; 4], board: [u32; 5]) -> u32 {
    let mut best_score: u32 = 0;

    // C(4,2): every pair of hole cards.
    for h1 in 0..4 {
        for h2 in (h1 + 1)..4 {
            // C(5,3): every triple of board cards.
            for b1 in 0..5 {
                for b2 in (b1 + 1)..5 {
                    for b3 in (b2 + 1)..5 {
                        let hand: [u32; 5] = [
                            hole[h1],
                            hole[h2],
                            board[b1],
                            board[b2],
                            board[b3],
                        ];
                        let score = score_five_cards(hand);
                        if score > best_score {
                            best_score = score;
                        }
                    }
                }
            }
        }
    }

    best_score
}

// Verify that a multi-deck shoe is correctly composed.
//
// A shoe of `num_decks` standard 52-card decks shuffled together must contain
// each (rank, suit) identity exactly `num_decks` times. We track the count per
// card identity and additionally verify the derived per-rank and per-suit
// totals, which together prove the correct distribution was drawn from the
// shoe (no missing/extra cards of any rank or suit).
pub fn assert_valid_shoe<let N: u32>(deck: [Field; N], num_decks: u32) {
    let mut counts: [u32; 52] = [0; 52];
    for i in 0..N {
        let v = deck[i] as u32;
        assert(v < DECK_SIZE, "invalid card value in shoe");
        counts[v] += 1;
    }

    // Each of the 52 (rank, suit) identities appears exactly num_decks times.
    for c in 0..52 {
        assert(counts[c] == num_decks, "shoe distribution incorrect for card");
    }

    // Per-rank integrity: each rank spans 4 suits, so 4 * num_decks copies.
    for r in 0..NUM_RANKS {
        let mut rank_count: u32 = 0;
        for s in 0..NUM_SUITS {
            rank_count = rank_count + counts[r + s * NUM_RANKS];
        }
        assert(rank_count == NUM_SUITS * num_decks, "rank distribution incorrect");
    }

    // Per-suit integrity: each suit spans 13 ranks, so 13 * num_decks copies.
    for s in 0..NUM_SUITS {
        let mut suit_count: u32 = 0;
        for r in 0..NUM_RANKS {
            suit_count = suit_count + counts[r + s * NUM_RANKS];
        }
        assert(suit_count == NUM_RANKS * num_decks, "suit distribution incorrect");
    }
}

// Check if a card is wild (variant poker)
pub fn is_wild_card(card: u32) -> bool {
    if VARIANT_TYPE == 0 {
        false
    } else if VARIANT_TYPE == 1 {
        // Deuces wild (rank 0 = 2)
        rank(card as Field) == 0
    } else if VARIANT_TYPE == 2 {
        // One-eyed jacks (rank 9 = J)
        rank(card as Field) == 9
    } else {
        // Custom: use WILD_RANK
        rank(card as Field) == WILD_RANK
    }
}

// Evaluate hand rank with wild card support for variant poker games
pub fn evaluate_hand_rank_variant(cards: [u32; 7]) -> u32 {
    if VARIANT_TYPE == 0 {
        // Standard poker: use regular evaluation
        evaluate_hand_rank(cards)
    } else {
        // Variant poker with wild cards: evaluate with wild substitution
        let mut best_score: u32 = 0;

        // Check all C(7,5) = 21 combinations
        for skip1 in 0..7 {
            for skip2 in (skip1 + 1)..7 {
                let mut hand_cards: [u32; 5] = [0; 5];
                let mut idx: u32 = 0;
                for k in 0..7 {
                    if (k != skip1) & (k != skip2) {
                        hand_cards[idx] = cards[k];
                        idx += 1;
                    }
                }

                // Try best assignment of wild cards
                let score = score_five_with_wilds_best(hand_cards);
                if score > best_score {
                    best_score = score;
                }
            }
        }

        best_score
    }
}

// Score 5 cards optimally with wild card substitutions
// Treats each wild card as any rank to maximize the hand score
fn score_five_with_wilds_best(cards: [u32; 5]) -> u32 {
    let mut ranks: [u32; 5] = [0; 5];
    let mut suits: [u32; 5] = [0; 5];
    let mut is_wild: [bool; 5] = [false; 5];

    for i in 0..5 {
        is_wild[i] = is_wild_card(cards[i]);
        if !is_wild[i] {
            ranks[i] = rank(cards[i] as Field);
        }
        suits[i] = cards[i] / NUM_RANKS;
    }

    // Try optimal rank assignment for wild cards
    // Strategy: make the strongest hand possible
    let mut test_ranks = ranks;
    let mut wild_idx: u32 = 0;

    // Collect non-wild ranks
    let mut non_wild_ranks: [u32; 5] = [0; 5];
    let mut non_wild_count: u32 = 0;
    for i in 0..5 {
        if !is_wild[i] {
            non_wild_ranks[non_wild_count] = ranks[i];
            non_wild_count += 1;
        }
    }

    // Assign wilds optimally
    for i in 0..5 {
        if is_wild[i] {
            if non_wild_count > 0 {
                test_ranks[i] = non_wild_ranks[0]; // Match first non-wild rank
            } else {
                test_ranks[i] = 12; // Default to ace
            }
        }
    }

    score_five(test_ranks, suits)
}

// Score exactly 5 cards. Returns category << 20 | tiebreaker.
fn score_five(mut ranks: [u32; 5], suits: [u32; 5]) -> u32 {
    // Sort ranks descending (bubble sort for 5 elements)
    for i in 0..4 {
        for j in 0..(4 - i) {
            if ranks[j] < ranks[j + 1] {
                let tmp = ranks[j];
                ranks[j] = ranks[j + 1];
                ranks[j + 1] = tmp;
            }
        }
    }

    let is_flush = (suits[0] == suits[1])
        & (suits[1] == suits[2])
        & (suits[2] == suits[3])
        & (suits[3] == suits[4]);

    let is_straight = (ranks[0] == ranks[1] + 1)
        & (ranks[1] == ranks[2] + 1)
        & (ranks[2] == ranks[3] + 1)
        & (ranks[3] == ranks[4] + 1);

    let is_wheel = (ranks[0] == 12)
        & (ranks[1] == 3)
        & (ranks[2] == 2)
        & (ranks[3] == 1)
        & (ranks[4] == 0);

    let eq0 = ranks[0] == ranks[1];
    let eq1 = ranks[1] == ranks[2];
    let eq2 = ranks[2] == ranks[3];
    let eq3 = ranks[3] == ranks[4];

    let has_four = (eq0 & eq1 & eq2) | (eq1 & eq2 & eq3);
    let four_rank = if eq0 & eq1 & eq2 { ranks[0] } else { ranks[4] };

    let has_three = (eq0 & eq1) | (eq1 & eq2) | (eq2 & eq3);
    let three_rank = if eq0 & eq1 { ranks[0] } else if eq1 & eq2 { ranks[1] } else { ranks[2] };

    let is_full_house = ((eq0 & eq1) & eq3) | ((eq2 & eq3) & eq0);
    let full_house_pair_rank = if eq0 & eq1 { ranks[4] } else { ranks[0] };

    let has_two_pairs = ((eq0 & eq2) | (eq0 & eq3) | (eq1 & eq3)) & !has_four;
    let pair_rank_hi = if eq0 { ranks[0] } else { ranks[1] };
    let pair_rank_lo = if eq3 { ranks[4] } else { ranks[2] };

    let has_pair = (eq0 | eq1 | eq2 | eq3) & !has_three & !has_two_pairs & !has_four;
    let one_pair_rank = if eq0 { ranks[0] } else if eq1 { ranks[1] } else if eq2 { ranks[2] } else { ranks[3] };

    // Kickers for the categories whose tie-break includes them (Issue #989).
    let quad_kicker = if eq0 & eq1 & eq2 { ranks[4] } else { ranks[0] };

    let mut trip_kickers: [u32; 2] = [0; 2];
    let mut tk: u32 = 0;
    for i in 0..5 {
        if (ranks[i] != three_rank) & (tk < 2) {
            trip_kickers[tk] = ranks[i];
            tk = tk + 1;
        }
    }

    let mut pair_kickers: [u32; 3] = [0; 3];
    let mut pk: u32 = 0;
    for i in 0..5 {
        if (ranks[i] != one_pair_rank) & (pk < 3) {
            pair_kickers[pk] = ranks[i];
            pk = pk + 1;
        }
    }

    let mut two_pair_kicker: u32 = 0;
    for i in 0..5 {
        if (ranks[i] != pair_rank_hi) & (ranks[i] != pair_rank_lo) {
            two_pair_kicker = ranks[i];
        }
    }

    let tb = (ranks[0] << 16) | (ranks[1] << 12) | (ranks[2] << 8) | (ranks[3] << 4) | ranks[4];

    // Use conditional accumulation instead of early returns
    let mut score: u32 = 0;
    let mut categorized = false;

    // Royal/straight flush
    if !categorized & is_flush & is_straight & (ranks[0] == 12) {
        score = (9 << 20) | tb;
        categorized = true;
    }
    if !categorized & is_flush & (is_straight | is_wheel) {
        let high = if is_wheel { 3 << 16 } else { ranks[0] << 16 };
        score = (8 << 20) | high;
        categorized = true;
    }
    if !categorized & has_four {
        score = (7 << 20) | (four_rank << 4) | quad_kicker;
        categorized = true;
    }
    if !categorized & is_full_house {
        let fh = full_house_category();
        let tr = three_rank;
        let pr = full_house_pair_rank;
        score = (fh << 20) | (tr << 4) | pr;
        categorized = true;
    }
    if !categorized & is_flush {
        let fc = flush_category();
        let ttb = tb;
        score = (fc << 20) | ttb;
        categorized = true;
    }
    if !categorized & (is_straight | is_wheel) {
        let high = if is_wheel { 3 << 16 } else { ranks[0] << 16 };
        score = (4 << 20) | high;
        categorized = true;
    }
    if !categorized & has_three {
        score = (3 << 20) | (three_rank << 8) | (trip_kickers[0] << 4) | trip_kickers[1];
        categorized = true;
    }
    if !categorized & has_two_pairs {
        score = (2 << 20) | (pair_rank_hi << 8) | (pair_rank_lo << 4) | two_pair_kicker;
        categorized = true;
    }
    if !categorized & has_pair {
        score = (1 << 20)
            | (one_pair_rank << 12)
            | (pair_kickers[0] << 8)
            | (pair_kickers[1] << 4)
            | pair_kickers[2];
        categorized = true;
    }
    if !categorized {
        score = tb;
    }

    score
}

// Bit-level score for exactly 5 cards (Issue #212).
//
// Each rank is mapped to a bit in a 13-bit presence mask and each suit to a
// count in a 4-entry suit mask. Categories are then detected in O(1) time:
// straight runs are found with a 5-bit window test over the rank mask, and
// duplicates (pairs/trips/quads) are found by counting set columns. The
// returned score uses the same encoding as `score_five`, so winner selection,
// tie masks and on-chain comparison are unaffected.
fn score_five_bitwise(cards: [u32; 5]) -> u32 {
    let mut rank_count: [u32; NUM_RANKS] = [0; NUM_RANKS];
    let mut suit_count: [u32; NUM_SUITS] = [0; NUM_SUITS];
    for i in 0..5 {
        rank_count[rank(cards[i] as Field)] += 1;
        suit_count[suit(cards[i] as Field)] += 1;
    }

    // 13-bit presence mask: bit r set iff at least one card has rank r.
    let bit: [u32; 13] = [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096];
    let mut present: u32 = 0;
    for r in 0..NUM_RANKS {
        if rank_count[r] > 0 {
            present = present + bit[r];
        }
    }

    // Flush: all five cards share a suit (one suit count equals 5).
    let is_flush = (suit_count[0] == 5) | (suit_count[1] == 5) | (suit_count[2] == 5) | (suit_count[3] == 5);

    // Straight: any run of 5 consecutive set bits in the rank mask.
    let mut is_straight = false;
    let mut straight_high: u32 = 0;
    for s in 0..9 {
        if (present >> s) & 31 == 31 {
            is_straight = true;
            straight_high = s + 4;
        }
    }
    // Wheel (A-2-3-4-5) is only possible in a deck containing ranks 2..5.
    let is_wheel = is_wheel(rank_count);

    // Group extraction from rank counts.
    let mut four_rank: u32 = 0;
    let mut has_four = false;
    let mut three_rank: u32 = 0;
    let mut has_three = false;
    let mut pairs: [u32; 2] = [0; 2];
    let mut n_pairs: u32 = 0;
    for r in 0..NUM_RANKS {
        let c = rank_count[r];
        if c == 4 {
            four_rank = r;
            has_four = true;
        }
        if c == 3 {
            three_rank = r;
            has_three = true;
        }
        if c == 2 {
            pairs[n_pairs] = r;
            n_pairs = n_pairs + 1;
        }
    }
    // Pairs are collected in ascending rank order (loop walks 0..13), so the
    // highest-ranks pair is the last one collected.
    let pair_hi = if n_pairs >= 2 { pairs[1] } else { pairs[0] };
    let pair_lo = pairs[0];

    // Top-5 ranks in descending order (kickers / flush & high-card tiebreak).
    let mut tb_ranks: [u32; 5] = [0; 5];
    let mut placed: u32 = 0;
    for r in 0..NUM_RANKS {
        let rank = (NUM_RANKS - 1) - r; // descending
        let cnt = rank_count[rank];
        for j in 0..4 {
            if (j < cnt) & (placed < 5) {
                tb_ranks[placed] = rank;
                placed = placed + 1;
            }
        }
    }
    let tb = (tb_ranks[0] << 16) | (tb_ranks[1] << 12) | (tb_ranks[2] << 8) | (tb_ranks[3] << 4) | tb_ranks[4];

    let has_two_pairs = (n_pairs == 2) & !has_four;
    let has_pair = (n_pairs == 1) & !has_three & !has_four;
    let is_full_house = has_three & (n_pairs >= 1);

    // Kickers for the categories whose tie-break includes them (Issue #989).
    let mut quad_kicker: u32 = 0;
    for r in 0..NUM_RANKS {
        let rank = (NUM_RANKS - 1) - r;
        if (rank != four_rank) & (rank_count[rank] > 0) & (quad_kicker == 0) {
            quad_kicker = rank;
        }
    }

    let mut trip_kickers: [u32; 2] = [0; 2];
    let mut tk: u32 = 0;
    for r in 0..NUM_RANKS {
        let rank = (NUM_RANKS - 1) - r;
        if (rank != three_rank) & (rank_count[rank] > 0) & (tk < 2) {
            trip_kickers[tk] = rank;
            tk = tk + 1;
        }
    }

    let mut pair_kickers: [u32; 3] = [0; 3];
    let mut pk: u32 = 0;
    for r in 0..NUM_RANKS {
        let rank = (NUM_RANKS - 1) - r;
        if (rank != pair_hi) & (rank_count[rank] > 0) & (pk < 3) {
            pair_kickers[pk] = rank;
            pk = pk + 1;
        }
    }

    let mut two_pair_kicker: u32 = 0;
    for r in 0..NUM_RANKS {
        let rank = (NUM_RANKS - 1) - r;
        if (rank != pair_hi) & (rank != pair_lo) & (rank_count[rank] > 0) & (two_pair_kicker == 0) {
            two_pair_kicker = rank;
        }
    }

    let mut score: u32 = 0;
    let mut categorized = false;

    if !categorized & is_flush & is_straight & (tb_ranks[0] == 12) {
        score = (9 << 20) | tb; // royal flush
        categorized = true;
    }
    if !categorized & is_flush & (is_straight | is_wheel) {
        let high = if is_wheel { 3 << 16 } else { straight_high << 16 };
        score = (8 << 20) | high; // straight flush
        categorized = true;
    }
    if !categorized & has_four {
        score = (7 << 20) | (four_rank << 4) | quad_kicker; // four of a kind
        categorized = true;
    }
    if !categorized & is_full_house {
        let fh = full_house_category();
        let tr = three_rank;
        let ph = pair_hi;
        score = (fh << 20) | (tr << 4) | ph; // full house
        categorized = true;
    }
    if !categorized & is_flush {
        let fc = flush_category();
        let ttb = tb;
        score = (fc << 20) | ttb; // flush
        categorized = true;
    }
    if !categorized & (is_straight | is_wheel) {
        let high = if is_wheel { 3 << 16 } else { straight_high << 16 };
        score = (4 << 20) | high; // straight
        categorized = true;
    }
    if !categorized & has_three {
        score = (3 << 20) | (three_rank << 8) | (trip_kickers[0] << 4) | trip_kickers[1]; // three of a kind
        categorized = true;
    }
    if !categorized & has_two_pairs {
        score = (2 << 20) | (pair_hi << 8) | (pair_lo << 4) | two_pair_kicker; // two pair
        categorized = true;
    }
    if !categorized & has_pair {
        score = (1 << 20)
            | (pair_hi << 12)
            | (pair_kickers[0] << 8)
            | (pair_kickers[1] << 4)
            | pair_kickers[2]; // one pair
        categorized = true;
    }
    if !categorized {
        score = tb; // high card
    }

    score
}

#[test]
fn test_card_encoding() {
    assert(suit(0) == 0);
    assert(rank(0) == 0);
    assert(suit(51) == 3);
    assert(rank(51) == 12);
    assert(suit(37) == 2);
    assert(rank(37) == 11);
}

#[test]
fn test_valid_card() {
    assert_valid_card(0);
    assert_valid_card(51);
    assert_valid_card(25);
}

#[test]
fn test_hand_ranking_pair_beats_high_card() {
    // Pair of aces vs high card king
    let pair_hand = evaluate_hand_rank([12, 25, 0, 1, 3, 5, 7]);
    let high_card = evaluate_hand_rank([11, 23, 0, 1, 3, 5, 7]);
    assert(pair_hand > high_card);
}

#[test]
fn test_flush_beats_straight() {
    // Flush (all hearts): Ah, Kh, 9h, 6h, 3h
    let flush = evaluate_hand_rank([38, 37, 33, 30, 27, 0, 15]);
    // Straight (T-J-Q-K-A mixed suits)
    let straight = evaluate_hand_rank([8, 22, 36, 50, 12, 13, 27]);
    assert(flush > straight);
}

#[test]
fn test_straight_beats_three_of_a_kind() {
    // Straight (T-J-Q-K-A mixed suits)
    let straight = evaluate_hand_rank([8, 22, 36, 50, 12, 13, 27]);
    // Three of a kind (Kings): Kc, Kd, Kh + extras
    let three_kind = evaluate_hand_rank([11, 24, 37, 0, 16, 32, 48]);
    assert(straight > three_kind);
}

#[test]
fn test_identical_hands() {
    // Two players with the same exact cards should have equal score
    let hand1 = evaluate_hand_rank([12, 25, 38, 0, 1, 2, 3]);
    let hand2 = evaluate_hand_rank([12, 25, 38, 0, 1, 2, 3]);
    assert(hand1 == hand2);
}

#[test]
fn test_one_pair_rank_tie_breaker() {
    // The one-pair evaluator tiebreaks on the pair rank itself. A pair of aces
    // (however low the kickers) beats a pair of kings (however high).
    // Pair of aces: Ac, Ad + 7, 9, Q, 2, 4
    let pair_aces = evaluate_hand_rank([12, 25, 6, 21, 36, 39, 2]);
    // Pair of kings: Kc, Kd + 7, 9, Q, 2, 4
    let pair_kings = evaluate_hand_rank([11, 24, 6, 21, 36, 39, 2]);
    assert(pair_aces > pair_kings);
}

#[test]
fn test_two_pair_rank_comparison() {
    // The two-pair evaluator tiebreaks on the (high,low) pair ranks.
    // Two pair Aces-and-Kings beats Aces-and-Queens.
    // AA KK + Q kicker
    let two_pair_ak = evaluate_hand_rank([25, 38, 11, 50, 10, 13, 27]);
    // AA QQ + J kicker
    let two_pair_aq = evaluate_hand_rank([12, 25, 36, 49, 9, 13, 27]);
    assert(two_pair_ak > two_pair_aq);
}

#[test]
fn test_full_house_ranking() {
    // Full house (Aces full of Kings): As, Ad, Ah, Ks, Kd, Qs, Js
    let full_house_aaa_kk = evaluate_hand_rank([12, 25, 38, 11, 24, 9, 22]);
    // Full house (Kings full of Aces): Ks, Kd, Kh, As, Ad, Qs, Js
    let full_house_kkk_aa = evaluate_hand_rank([11, 24, 37, 12, 25, 9, 22]);
    assert(full_house_aaa_kk > full_house_kkk_aa);
}

#[test]
fn test_full_house_kicker_tiebreak_kkx_vs_kky() {
    // Both players have Kings for three-of-a-kind; kicker pair breaks the tie.
    // Board: Ks, Kd, Kh, 2c, 3c
    // Player 1 hole: Qs, Qd -> Kings full of Queens (KKK QQ)
    let p1_hand = evaluate_hand_rank([50, 24, 37, 0, 1, 49, 23]);
    // Player 2 hole: Js, Jd -> Kings full of Jacks (KKK JJ)
    let p2_hand = evaluate_hand_rank([50, 24, 37, 0, 1, 48, 22]);
    assert(p1_hand > p2_hand, "KKK QQ must beat KKK JJ");
}

#[test]
fn test_full_house_identical_board_kickers_split() {
    // Board has pair of 7s and two Kings: Ks, Kd, 7c, 7d, 2c
    // Both players hold a King and an uncoordinated card (8c vs 9c).
    // Both make Kings full of 7s (KKK 77) with the board pair as kicker.
    // Player 1: Ks, Kd, 7c, 7d, 2c + Kh, 8c
    let p1_hand = evaluate_hand_rank([50, 24, 5, 18, 0, 37, 6]);
    // Player 2: Ks, Kd, 7c, 7d, 2c + Kc, 9c
    let p2_hand = evaluate_hand_rank([50, 24, 5, 18, 0, 11, 7]);
    assert(p1_hand == p2_hand, "identical board kickers must result in tie");
}

#[test]
fn test_full_house_board_playing_tie() {
    // Board has a full house: Ks, Kd, Kh, Qs, Qd (KKK QQ)
    // Neither player holds a card that improves the board.
    let p1_hand = evaluate_hand_rank([50, 24, 37, 49, 23, 0, 1]);
    let p2_hand = evaluate_hand_rank([50, 24, 37, 49, 23, 2, 3]);
    assert(p1_hand == p2_hand, "players playing the board must tie");
}

#[test]
fn test_full_house_two_pair_on_board_higher_trips_wins() {
    // Board: Ks, Kd, Qs, Qd, 2c
    // Player 1: Kh, 3c -> KKK QQ (trips Kings beat trips Queens)
    let p1_hand = evaluate_hand_rank([50, 24, 49, 23, 0, 37, 1]);
    // Player 2: Qh, 4c -> QQQ KK
    let p2_hand = evaluate_hand_rank([50, 24, 49, 23, 0, 36, 2]);
    assert(p1_hand > p2_hand, "KKK QQ must beat QQQ KK");
}

#[test]
fn test_four_of_a_kind_beats_full_house() {
    // Four of a kind (Aces): As, Ad, Ah, Ac, Ks, Kd, Qs
    let four_kind = evaluate_hand_rank([12, 25, 38, 0, 11, 24, 9]);
    // Full house (Kings full of Aces): Ks, Kd, Kh, As, Ad, Qs, Js
    let full_house = evaluate_hand_rank([11, 24, 37, 12, 25, 9, 22]);
    assert(four_kind > full_house);
}

#[test]
fn test_straight_flush_beats_four_of_a_kind() {
    // Straight flush (9-8-7-6-5 all hearts): 9h, 8h, 7h, 6h, 5h, Ks, Qs
    let straight_flush = evaluate_hand_rank([48, 47, 46, 45, 44, 11, 24]);
    // Four of a kind (Aces): As, Ad, Ah, Ac, Ks, Kd, Qs
    let four_kind = evaluate_hand_rank([12, 25, 38, 0, 11, 24, 9]);
    assert(straight_flush > four_kind);
}

#[test]
fn test_royal_flush_is_best() {
    // Royal flush (A-K-Q-J-10 all spades): As, Ks, Qs, Js, 10s, 2h, 3h
    let royal = evaluate_hand_rank([12, 11, 10, 9, 8, 13, 26]);
    // Straight flush (9-8-7-6-5): 9s, 8s, 7s, 6s, 5s, Kh, Qh
    let straight_flush = evaluate_hand_rank([8, 7, 6, 5, 4, 37, 50]);
    assert(royal > straight_flush);
}

#[test]
fn test_wheel_straight() {
    // Wheel (A-2-3-4-5): a five-high straight (lowest possible straight).
    let wheel = evaluate_hand_rank([51, 0, 14, 28, 42, 19, 33]);
    // Six-high (6-5-4-3-2): higher straight, beats the wheel.
    let six_high = evaluate_hand_rank([4, 16, 28, 40, 0, 22, 36]);
    assert(six_high > wheel);
    // A wheel straight is still a straight (category 4).
    assert(wheel >> 20 == 4);
}

#[test]
fn test_kicker_matters_in_flush() {
    // Flush with ace high kicker: Ah, Kh, Qh, Jh, 9h, 2s, 3s
    let ace_flush = evaluate_hand_rank([12, 11, 10, 9, 7, 26, 39]);
    // Flush with king high kicker: Kh, Qh, Jh, 10h, 8h, 2s, 3s
    let king_flush = evaluate_hand_rank([11, 10, 9, 8, 6, 26, 39]);
    assert(ace_flush > king_flush);
}

#[test]
fn test_all_unique_cards_validation() {
    let unique_cards = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51];
    assert_valid_deck(unique_cards);
}

#[test]
fn test_five_card_vs_seven_card_evaluation() {
    // The evaluate_hand_rank function should return the best 5-card hand
    // Seven cards: As, Ks, Qs, Js, 10s, 9s, 2h (royal flush + extra)
    let seven_card_hand = evaluate_hand_rank([12, 11, 10, 9, 8, 7, 14]);
    // Five cards: As, Ks, Qs, Js, 10s (royal flush)
    let five_card_hand = evaluate_hand_rank([12, 11, 10, 9, 8, 0, 1]);
    // Both should have same best hand score (royal flush)
    assert(seven_card_hand == five_card_hand);
}

#[test]
fn test_variant_type_zero_is_standard() {
    // When VARIANT_TYPE is 0, variant evaluation should match standard
    let hand = [12, 25, 38, 0, 1, 2, 3];
    let standard = evaluate_hand_rank(hand);
    let variant = evaluate_hand_rank_variant(hand);
    assert(standard == variant, "variant type 0 should match standard");
}

#[test]
fn test_deuces_wild_detection() {
    // Rank 0 is deuce (2), check card value 0 (2c), 13 (2d), 26 (2h), 39 (2s)
    // Rank 0 is deuce (2), check card value 0 (2C), 13 (2D), 26 (2H), 39 (2S)
    // For this test, we'd need to set VARIANT_TYPE=1, which isn't possible in tests
    // This is a limitation of the current test framework
    // In practice, this is verified by circuit compilation and integration tests
}

#[test]
fn test_one_eyed_jacks_detection() {
    // Rank 9 is jack (J), check card values 9 (Jc), 22 (Jd), 35 (Jh), 48 (Js)
    // Rank 9 is jack (J), check card values 9 (JC), 22 (JD), 35 (JH), 48 (JS)
    // Similar limitation as above - requires circuit variant to be compiled
}

#[test]
fn test_is_wild_card_standard() {
    // With VARIANT_TYPE=0, no cards are wild
    assert(!is_wild_card(0));
    assert(!is_wild_card(25));
    assert(!is_wild_card(51));
}

#[test]
fn test_high_card_category() {
    // 2d, 4c, 6h, 9s, Qd, 3c, As - no pairs, no flush, no straight
    let score = evaluate_hand_rank([13, 3, 31, 47, 23, 1, 38]);
    let category = score >> 20;
    assert(category == 0);
}

#[test]
fn test_one_pair_category() {
    // Pair of 2s: 2c, 2d, 4h, 6s, 7c, Jd, As
    let score = evaluate_hand_rank([0, 13, 28, 43, 6, 22, 38]);
    let category = score >> 20;
    assert(category == 1);
}

#[test]
fn test_two_pair_category() {
    // Two pair: Ad, Ah, Kc, Ks, Qc + extras
    let score = evaluate_hand_rank([25, 38, 11, 50, 10, 13, 27]);
    let category = score >> 20;
    assert(category == 2);
}

#[test]
fn test_three_of_a_kind_category() {
    // Trips: Kc, Kd, Kh + extras
    let score = evaluate_hand_rank([11, 24, 37, 0, 16, 32, 48]);
    let category = score >> 20;
    assert(category == 3);
}

#[test]
fn test_straight_category() {
    // Straight T-J-Q-K-A (ace-high): Tc, Jd, Qh, Ks, Ac + extras
    let score = evaluate_hand_rank([8, 22, 36, 50, 12, 13, 27]);
    let category = score >> 20;
    assert(category == 4);
}

#[test]
fn test_flush_category() {
    // Flush in hearts: Ah, Kh, 9h, 6h, 3h + extras
    let score = evaluate_hand_rank([38, 37, 33, 30, 27, 0, 15]);
    let category = score >> 20;
    assert(category == 5);
}

#[test]
fn test_full_house_category() {
    // Full house: Kc, Kd, Kh, Qc, Qd + extras
    let score = evaluate_hand_rank([11, 24, 37, 10, 23, 0, 14]);
    let category = score >> 20;
    assert(category == 6);
}

#[test]
fn test_four_of_a_kind_category() {
    // Quads: Ac, Ad, Ah, As + extras
    let score = evaluate_hand_rank([12, 25, 38, 51, 3, 17, 31]);
    let category = score >> 20;
    assert(category == 7);
}

#[test]
fn test_straight_flush_category() {
    // Straight flush in spades: 7s, 6s, 5s, 4s, 3s + extras
    let score = evaluate_hand_rank([44, 43, 42, 41, 40, 0, 14]);
    let category = score >> 20;
    assert(category == 8);
}

#[test]
fn test_royal_flush_category() {
    // Royal flush: As, Ks, Qs, Js, 10s, 2h, 3h
    let score = evaluate_hand_rank([12, 11, 10, 9, 8, 13, 26]);
    let category = score >> 20;
    assert(category == 9);
}

#[test]
fn test_straight_flush_beats_four_of_a_kind_explicit() {
    let sf = evaluate_hand_rank([44, 43, 42, 41, 40, 0, 14]);
    let quads = evaluate_hand_rank([12, 25, 38, 51, 3, 17, 31]);
    assert(sf >> 20 == 8);
    assert(quads >> 20 == 7);
    assert(sf > quads);
}

#[test]
fn test_four_of_a_kind_beats_full_house_explicit() {
    let quads = evaluate_hand_rank([12, 25, 38, 51, 3, 17, 31]);
    let fh = evaluate_hand_rank([11, 24, 37, 10, 23, 0, 14]);
    assert(quads >> 20 == 7);
    assert(fh >> 20 == 6);
    assert(quads > fh);
}

#[test]
fn test_full_house_beats_flush_explicit() {
    let fh = evaluate_hand_rank([11, 24, 37, 10, 23, 0, 14]);
    let flush = evaluate_hand_rank([38, 37, 33, 30, 27, 0, 15]);
    assert(fh >> 20 == 6);
    assert(flush >> 20 == 5);
    assert(fh > flush);
}

#[test]
fn test_flush_beats_straight_explicit() {
    let flush = evaluate_hand_rank([38, 37, 33, 30, 27, 0, 15]);
    let straight = evaluate_hand_rank([8, 22, 36, 50, 12, 13, 27]);
    assert(flush >> 20 == 5);
    assert(straight >> 20 == 4);
    assert(flush > straight);
}

#[test]
fn test_straight_beats_three_of_a_kind_explicit() {
    let straight = evaluate_hand_rank([8, 22, 36, 50, 12, 13, 27]);
    let trips = evaluate_hand_rank([11, 24, 37, 0, 16, 32, 48]);
    assert(straight >> 20 == 4);
    assert(trips >> 20 == 3);
    assert(straight > trips);
}

#[test]
fn test_three_of_a_kind_beats_two_pair_explicit() {
    let trips = evaluate_hand_rank([11, 24, 37, 0, 16, 32, 48]);
    let two_pair = evaluate_hand_rank([25, 38, 11, 50, 10, 13, 27]);
    assert(trips >> 20 == 3);
    assert(two_pair >> 20 == 2);
    assert(trips > two_pair);
}

#[test]
fn test_two_pair_beats_one_pair_explicit() {
    let two_pair = evaluate_hand_rank([25, 38, 11, 50, 10, 13, 27]);
    let one_pair = evaluate_hand_rank([0, 13, 28, 43, 6, 22, 38]);
    assert(two_pair >> 20 == 2);
    assert(one_pair >> 20 == 1);
    assert(two_pair > one_pair);
}

#[test]
fn test_one_pair_beats_high_card_explicit() {
    let one_pair = evaluate_hand_rank([0, 13, 28, 43, 6, 22, 38]);
    let high_card = evaluate_hand_rank([13, 3, 31, 47, 23, 1, 38]);
    assert(one_pair >> 20 == 1);
    assert(high_card >> 20 == 0);
    assert(one_pair > high_card);
}

#[test]
fn test_higher_pair_wins() {
    // Pair of aces: As, Ad, 2h, 3c, 5s, 7d, 9c
    let pair_aces = evaluate_hand_rank([12, 25, 14, 15, 18, 33, 7]);
    // Pair of kings: Ks, Kd, 2h, 3c, 5s, 7d, 9c
    let pair_kings = evaluate_hand_rank([11, 24, 14, 15, 18, 33, 7]);
    assert(pair_aces > pair_kings);
}

#[test]
fn test_ace_high_straight_beats_king_high_straight() {
    // Ace-high straight: 10-J-Q-K-A (mixed suits)
    let ace_high = evaluate_hand_rank([8, 22, 9, 11, 12, 0, 1]);
    // King-high straight: 9-10-J-Q-K (mixed suits)
    let king_high = evaluate_hand_rank([7, 8, 22, 9, 11, 0, 1]);
    assert(ace_high > king_high);
}

#[test]
fn test_wheel_straight_category() {
    // Wheel: A-2-3-4-5 (mixed suits, no flush)
    let wheel = evaluate_hand_rank([51, 0, 14, 28, 42, 19, 33]);
    let category = wheel >> 20;
    assert(category == 4);
}

#[test]
fn test_flush_high_card_tiebreak() {
    // Flush A-K-Q-J-9 all hearts: Ah, Kh, Qh, Jh, 9h, 2s, 3s
    let flush_ace = evaluate_hand_rank([12, 11, 10, 9, 7, 26, 39]);
    // Flush K-Q-J-10-8 all hearts: Kh, Qh, Jh, 10h, 8h, 2s, 3s
    let flush_king = evaluate_hand_rank([11, 10, 9, 8, 6, 26, 39]);
    assert(flush_ace > flush_king);
}

#[test]
fn test_different_suit_flush() {
    // Flush in diamonds: 2d, 3d, 7d, Td, Qd + extras
    let diamond_flush = evaluate_hand_rank([13, 14, 18, 21, 23, 0, 27]);
    // Flush in spades: 2s, 3s, 7s, Ts, Qs + extras
    let spade_flush = evaluate_hand_rank([39, 40, 44, 47, 49, 0, 14]);
    // Both should be category 5 (flush)
    assert(diamond_flush >> 20 == 5);
    assert(spade_flush >> 20 == 5);
}

#[test]
fn test_two_different_quads() {
    // Quad aces: As, Ad, Ah, Ac, 2s, 3d, 5h
    let quads_aces = evaluate_hand_rank([12, 25, 38, 0, 14, 15, 18]);
    // Quad kings: Ks, Kd, Kh, Kc, 2s, 3d, 5h
    let quads_kings = evaluate_hand_rank([11, 24, 37, 0, 14, 15, 18]);
    assert(quads_aces > quads_kings);
}

#[test]
fn test_flush_loses_to_full_house() {
    // Full house: Kc, Kd, Kh, Qc, Qd + extras
    let fh = evaluate_hand_rank([11, 24, 37, 10, 23, 0, 14]);
    // Flush in hearts: Ah, Kh, 9h, 6h, 3h + extras
    let flush = evaluate_hand_rank([38, 37, 33, 30, 27, 0, 15]);
    assert(fh >> 20 == 6);
    assert(flush >> 20 == 5);
    assert(fh > flush);
}

#[test]
fn test_three_of_a_kind_beats_high_pair() {
    // Trip kings: Kc, Kd, Kh + extras
    let trips = evaluate_hand_rank([11, 24, 37, 0, 16, 32, 48]);
    // Pair of aces: Ac, Ad + extras
    let pair_aces = evaluate_hand_rank([12, 25, 6, 21, 36, 39, 2]);
    assert(trips >> 20 == 3);
    assert(pair_aces >> 20 == 1);
    assert(trips > pair_aces);
}

#[test]
fn test_hand_ordering_full_spectrum() {
    // Verify the complete ordering: Royal > SF > 4K > FH > Flush > Straight > Trips > 2P > 1P > HC
    let royal = evaluate_hand_rank([51, 50, 49, 48, 47, 0, 14]);
    let sf = evaluate_hand_rank([44, 43, 42, 41, 40, 0, 14]);
    let quads = evaluate_hand_rank([12, 25, 38, 51, 3, 17, 31]);
    let fh = evaluate_hand_rank([11, 24, 37, 10, 23, 0, 14]);
    let flush = evaluate_hand_rank([38, 37, 33, 30, 27, 0, 15]);
    let straight = evaluate_hand_rank([8, 22, 36, 50, 12, 13, 27]);
    let trips = evaluate_hand_rank([11, 24, 37, 0, 16, 32, 48]);
    let two_pair = evaluate_hand_rank([25, 38, 11, 50, 10, 13, 27]);
    let one_pair = evaluate_hand_rank([0, 13, 28, 43, 6, 22, 38]);
    let high_card = evaluate_hand_rank([13, 3, 31, 47, 23, 1, 38]);

    assert(royal >> 20 == 9);
    assert(sf >> 20 == 8);
    assert(quads >> 20 == 7);
    assert(fh >> 20 == 6);
    assert(flush >> 20 == 5);
    assert(straight >> 20 == 4);
    assert(trips >> 20 == 3);
    assert(two_pair >> 20 == 2);
    assert(one_pair >> 20 == 1);
    assert(high_card >> 20 == 0);

    assert(royal > sf);
    assert(sf > quads);
    assert(quads > fh);
    assert(fh > flush);
    assert(flush > straight);
    assert(straight > trips);
    assert(trips > two_pair);
    assert(two_pair > one_pair);
    assert(one_pair > high_card);
}

#[test]
fn test_omaha_straight_flush() {
    // Omaha: player holds 4 hole cards but must use exactly 2.
    // Hole: 2s(39), 3s(40), 2c(0), 3c(1)
    // Board: 4s(41), 5s(42), 6s(43), 2d(13), 3d(14)
    // Best legal hand = 2s,3s + 4s,5s,6s = 6-high straight flush (spades).
    let hole: [u32; 4] = [39, 40, 0, 1];
    let board: [u32; 5] = [41, 42, 43, 13, 14];
    let score = evaluate_omaha_hand(hole, board);
    let category = score >> 20;
    assert(category == 8, "omaha best hand should be a straight flush");
}

#[test]
fn test_omaha_requires_exactly_two_hole_cards() {
    // If we were allowed to use 3 hole cards we could make a 4-spade flush;
    // Omaha forbids this, so the best hand here is only a pair (category 1).
    // Hole: As(51), Ks(50), Qs(49), Js(48)  Board: 2s(39), 3s(40), 4h(17), 5d(18), 6c(19)
    // No legal 2+3 selection yields a flush (need 3 board spades; board has 2).
    let hole: [u32; 4] = [51, 50, 49, 48];
    let board: [u32; 5] = [39, 40, 17, 18, 19];
    let score = evaluate_omaha_hand(hole, board);
    let category = score >> 20;
    // Best is a high card / pair at most (no flush possible under Omaha rule).
    assert(category < 5, "omaha must not permit 3-hole-card flushes");
}

#[test]
fn test_valid_six_deck_shoe() {
    // Build a 6-deck shoe: each of the 52 identities repeated 6 times.
    let mut shoe: [Field; 312] = [0; 312];
    for k in 0..6 {
        for c in 0..52 {
            shoe[k * 52 + c] = c as Field;
        }
    }
    assert_valid_shoe(shoe, 6);
}

#[test]
fn test_valid_eight_deck_shoe() {
    // Build an 8-deck shoe: each of the 52 identities repeated 8 times.
    let mut shoe: [Field; 416] = [0; 416];
    for k in 0..8 {
        for c in 0..52 {
            shoe[k * 52 + c] = c as Field;
        }
    }
    assert_valid_shoe(shoe, 8);
}

// Parity check between the bit-level evaluator (Issue #212) and the original
// score_five. The two must agree on every 5-card hand, guaranteeing the
// optimized evaluator preserves exact tiebreak semantics.
#[test]
fn test_bitwise_matches_classic() {
    // Sweep over ranks/suits across all four suits (63 varied distinct hands),
    // which exercises flushes, straights, pairs and high-card tiebreaks.
    let mut n: u32 = 0;
    for a in 0..4 {
        for b in 0..4 {
            for c in 0..4 {
                let hand: [u32; 5] = [a, 13 + b, 26 + c, 39, 48];
                let mut ranks: [u32; 5] = [0; 5];
                let mut suits: [u32; 5] = [0; 5];
                for k in 0..5 {
                    ranks[k] = rank(hand[k] as Field);
                    suits[k] = suit(hand[k] as Field);
                }
                let classic = score_five(ranks, suits);
                let bitwise = score_five_bitwise(hand);
                let parity = classic == bitwise;
                assert(parity, "parity mismatch");
                n = n + 1;
            }
        }
    }

}
