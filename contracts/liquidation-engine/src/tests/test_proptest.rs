#![cfg(test)]

use crate::errors::EngineError;
use crate::liquidate::calculate_bonus;
use soroban_sdk::Env;

#[test]
fn prop_bonus_strictly_monotonic_in_repayment() {
    let env = Env::default();
    let amounts = [
        1i128,
        10,
        100,
        1_000,
        10_000,
        100_000,
        1_000_000,
        10_000_000,
        100_000_000,
        1_000_000_000,
        50_000_000_000,
    ];

    for i in 0..amounts.len() - 1 {
        let b1 = calculate_bonus(env.clone(), amounts[i]).unwrap();
        let b2 = calculate_bonus(env.clone(), amounts[i + 1]).unwrap();
        assert!(
            b1 <= b2,
            "Bonus must be monotonic: bonus({})={} > bonus({})={}",
            amounts[i],
            b1,
            amounts[i + 1],
            b2
        );
    }
}

#[test]
fn prop_bonus_within_expected_bounds() {
    let env = Env::default();
    let amounts = [
        1i128, 2, 3, 7, 13, 100, 101, 999, 1_000, 10_000, 123_456, 1_000_000, 99_999_999,
    ];

    for amount in amounts {
        let bonus = calculate_bonus(env.clone(), amount).unwrap();
        let floor_val = (amount * 800) / 10_000;
        let expected_ceil = if (amount * 800) % 10_000 == 0 {
            floor_val
        } else {
            floor_val + 1
        };

        assert_eq!(
            bonus, expected_ceil,
            "Bonus for {amount} must match exact ceil_div calculation"
        );
        assert!(
            bonus >= floor_val,
            "Bonus must never be less than floor calculation"
        );
    }
}

#[test]
fn prop_non_positive_repay_rejected() {
    let env = Env::default();
    let test_amounts = [0i128, -1, -100, -1_000_000, i128::MIN + 1, i128::MIN];

    for amount in test_amounts {
        let res = calculate_bonus(env.clone(), amount);
        assert_eq!(
            res,
            Err(EngineError::InvalidAmount),
            "Non-positive amount {amount} must return InvalidAmount"
        );
    }
}

#[test]
fn prop_auction_price_monotonically_non_increasing_within_bounds() {
    use crate::auction::{calculate_auction_price_bps, seized_quote_for_repay};
    use crate::types::AuctionParams;

    let param_sets = [
        AuctionParams {
            duration_secs: 3_600,
            start_price_bps: 10_000,
            price_floor_bps: 8_000,
            max_discount_bps: 2_000,
            executor_reward_bps: 0,
        },
        AuctionParams {
            duration_secs: 300,
            start_price_bps: 11_000,
            price_floor_bps: 5_000,
            max_discount_bps: 5_000,
            executor_reward_bps: 100,
        },
        AuctionParams {
            duration_secs: 86_400,
            start_price_bps: 10_250,
            price_floor_bps: 9_000,
            max_discount_bps: 1_000,
            executor_reward_bps: 0,
        },
    ];

    for params in param_sets {
        let started_at: u64 = 5_000;
        let expires_at = started_at + params.duration_secs;
        let step = (params.duration_secs / 60).max(1);

        let mut prev_bps = params.start_price_bps;
        let mut prev_quote = 0i128;
        let mut t = started_at;
        while t < expires_at {
            let bps = calculate_auction_price_bps(&params, started_at, expires_at, t).unwrap();
            assert!(
                bps >= params.price_floor_bps && bps <= params.start_price_bps,
                "price_bps={bps} outside [{}, {}] at t={t}",
                params.price_floor_bps,
                params.start_price_bps
            );
            assert!(
                bps <= prev_bps,
                "price increased from {prev_bps} to {bps} at t={t}"
            );

            let quote = seized_quote_for_repay(100_000_000, bps).unwrap();
            assert!(
                quote >= prev_quote,
                "seized quote decreased from {prev_quote} to {quote} as auction progressed"
            );

            prev_bps = bps;
            prev_quote = quote;
            t = t.saturating_add(step);
        }

        // Verify the final active timestamp and exact expiry cutoff.
        let final_bps =
            calculate_auction_price_bps(&params, started_at, expires_at, expires_at - 1).unwrap();
        assert!(final_bps >= params.price_floor_bps && final_bps <= prev_bps);
        assert_eq!(
            calculate_auction_price_bps(&params, started_at, expires_at, expires_at),
            Err(EngineError::AuctionExpired)
        );
    }
}
