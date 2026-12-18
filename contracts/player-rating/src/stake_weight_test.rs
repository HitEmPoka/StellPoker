//! Pure tests for stake weighting (#917). Written but not executed, per the request.

#![cfg(test)]

use crate::{scale_delta, stake_weight_bps, MIN_RATING_STAKE, STAKE_FULL_WEIGHT};

#[test]
fn stakes_below_minimum_weigh_nothing() {
    assert_eq!(stake_weight_bps(0), 0);
    assert_eq!(stake_weight_bps(MIN_RATING_STAKE - 1), 0);
}

#[test]
fn full_weight_at_and_above_the_reference_stake() {
    assert_eq!(stake_weight_bps(STAKE_FULL_WEIGHT), 10_000);
    assert_eq!(stake_weight_bps(STAKE_FULL_WEIGHT * 100), 10_000);
}

#[test]
fn low_stake_farming_gains_less_than_high_stake_for_same_result() {
    // Same delta for the same result. A wallet with a tenth of the stake gains a tenth of the rating.
    let delta = 32;
    let high = scale_delta(delta, stake_weight_bps(STAKE_FULL_WEIGHT));
    let low = scale_delta(delta, stake_weight_bps(STAKE_FULL_WEIGHT / 10));
    assert!(low < high);
    assert_eq!(high, delta);
}

#[test]
fn splitting_one_stake_across_wallets_does_not_multiply_gain() {
    // Ten wallets at a tenth of the stake each gain at most what one full-stake wallet gains.
    let single = scale_delta(32, stake_weight_bps(STAKE_FULL_WEIGHT));
    let split_total: i32 = (0..10)
        .map(|_| scale_delta(32, stake_weight_bps(STAKE_FULL_WEIGHT / 10)))
        .sum();
    assert!(split_total <= single);
}

#[test]
fn negative_deltas_scale_toward_zero() {
    assert_eq!(scale_delta(-32, 5_000), -16);
    assert_eq!(scale_delta(-32, 0), 0);
}
