#[cfg(test)]
mod tests {
    use crate::errors::EngineError;
    use crate::liquidate::calculate_bonus;
    use soroban_sdk::Env;

    #[test]
    fn test_calculate_bonus_eight_percent() {
        // repaid=1_000_000_000 => bonus = ceil(1_000_000_000 * 800 / 10_000) = 80_000_000
        let env = Env::default();
        let result = calculate_bonus(env, 1_000_000_000i128);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), 80_000_000);
    }

    #[test]
    fn test_calculate_bonus_rejects_non_positive() {
        let env = Env::default();
        assert_eq!(
            calculate_bonus(env.clone(), 0),
            Err(EngineError::InvalidAmount)
        );
        assert_eq!(calculate_bonus(env, -100), Err(EngineError::InvalidAmount));
    }

    #[test]
    fn test_calculate_bonus_small_amount() {
        // ceil_div(1 * 800, 10_000) = ceil(0.08) = 1
        let env = Env::default();
        assert_eq!(calculate_bonus(env, 1).unwrap(), 1);
    }

    #[test]
    fn test_calculate_bonus_large_amount() {
        // 10_000_000_000 * 800 / 10_000 = 800_000_000 (exact)
        let env = Env::default();
        assert_eq!(calculate_bonus(env, 10_000_000_000).unwrap(), 800_000_000);
    }

    #[test]
    fn test_calculate_bonus_overflow_protection() {
        let env = Env::default();
        assert_eq!(calculate_bonus(env, i128::MAX), Err(EngineError::Overflow));
    }

    #[test]
    fn test_calculate_bonus_rounding() {
        let env = Env::default();
        // 100 * 800 / 10_000 = 8 (exact)
        assert_eq!(calculate_bonus(env.clone(), 100).unwrap(), 8);
        // 101 * 800 = 80_800; ceil(80_800 / 10_000) = ceil(8.08) = 9
        assert_eq!(calculate_bonus(env, 101).unwrap(), 9);
    }

    #[test]
    fn test_calculate_bonus_various_amounts() {
        let env = Env::default();
        let cases: &[(i128, i128)] = &[
            (10, 1),       // ceil(8_000 / 10_000) = 1
            (125, 10),     // 100_000 / 10_000 = 10, exact
            (1250, 100),   // 1_000_000 / 10_000 = 100, exact
            (12500, 1000), // 10_000_000 / 10_000 = 1_000, exact
        ];

        for &(repaid, expected) in cases {
            let result = calculate_bonus(env.clone(), repaid);
            assert!(result.is_ok(), "Failed for repaid={repaid}");

            let bonus = result.unwrap();
            assert_eq!(
                bonus, expected,
                "Mismatch for repaid={repaid}: expected {expected}, got {bonus}"
            );
        }
    }

    // -----------------------------------------------------------------------
    // calculate_partial_repayment — pure arithmetic fixtures
    // -----------------------------------------------------------------------

    #[test]
    fn test_partial_repay_math_architecture_fixture() {
        // Collateral=10_000, Debt=8_100, LT=8_000 bps, TARGET=11_000, BONUS=800
        let collateral_value = 10_000i128;
        let debt = 8_100i128;
        let lt_bps = 8_000i128;
        let target_hf_bps = 11_000i128;
        let bonus_bps = 800i128;

        // numerator = 11_000*8_100 - 10_000*8_000 = 89_100_000 - 80_000_000 = 9_100_000
        let numerator = target_hf_bps * debt - collateral_value * lt_bps;
        assert_eq!(numerator, 9_100_000);

        // denominator_sub = (10_000+800)*8_000 / 10_000 = 86_400_000/10_000 = 8_640 (exact)
        let denominator_sub = (10_000 + bonus_bps) * lt_bps / 10_000;
        let denominator = target_hf_bps - denominator_sub;
        assert_eq!(denominator, 2_360);

        // R = ceil(9_100_000 / 2_360) = ceil(3855.93) = 3_856
        let uncapped_r = (numerator + denominator - 1) / denominator;
        assert_eq!(uncapped_r, 3_856);

        // close_factor = 8_100*5_000/10_000 = 4_050
        let close_factor = debt * 5_000 / 10_000;
        assert_eq!(close_factor, 4_050);

        // 3_856 < 4_050 → repay = 3_856
        assert_eq!(uncapped_r.min(close_factor).min(debt), 3_856);
    }

    #[test]
    fn test_partial_repay_bonus_calculation_in_fixture() {
        let repay = 3_856i128;
        // seized_value = floor(3_856 * 10_800 / 10_000) = floor(4164.48) = 4_164
        assert_eq!(repay * (10_000 + 800) / 10_000, 4_164);
        // bonus = ceil(3_856 * 800 / 10_000) = ceil(308.48) = 309
        assert_eq!((repay * 800 + 10_000 - 1) / 10_000, 309);
    }

    #[test]
    fn test_health_factor_calculation_fixture() {
        let collateral_value = 10_000i128;
        let debt = 8_100i128;
        let lt_bps = 8_000i128;

        // HF = floor(10_000 * 8_000 / 8_100) = floor(9876.54) = 9_876
        assert_eq!((collateral_value * lt_bps) / debt, 9876);

        // After repay=3_856, seize=4_164:
        let remaining_collateral = collateral_value - 4_164; // 5_836
        let remaining_debt = debt - 3_856; // 4_244
        assert_eq!(remaining_collateral, 5_836);
        assert_eq!(remaining_debt, 4_244);

        // post-HF = floor(5_836 * 8_000 / 4_244) = floor(10998.6) = 11_000 (int div)
        let post_hf = (remaining_collateral * lt_bps) / remaining_debt;
        assert_eq!(post_hf, 11_000);
    }

    // -----------------------------------------------------------------------
    // Regression tests: denominator_sub uses ceil_div so that repayment is
    // sufficient to reach TARGET_HF_BPS after calculate_bonus rounds up.
    // -----------------------------------------------------------------------

    #[test]
    fn test_partial_repayment_non_exact_fixture_reaches_target_hf() {
        // Fixture: Collateral=10_000, Debt=8_000, LT=7_777 bps, TARGET=11_000, BONUS=800
        // Current HF = floor(10_000 * 7_777 / 8_000) = 9_721 (liquidatable)
        let collateral = 10_000i128;
        let debt = 8_000i128;
        let lt_bps = 7_777i128;
        let target = shared::TARGET_HF_BPS; // 11_000
        let bps = shared::BPS_DENOMINATOR; // 10_000
        let bonus_bps = shared::LIQUIDATION_BONUS_BPS as i128; // 800

        let numerator = target * debt - collateral * lt_bps; // 10_230_000
        assert_eq!(numerator, 10_230_000);

        // denominator_sub uses ceil_div: ceil(10_800 * 7_777 / 10_000) = ceil(8_399.16) = 8_400
        let temp = (bps + bonus_bps) * lt_bps;
        let denominator_sub = shared::ceil_div(temp, bps).unwrap();
        assert_eq!(denominator_sub, 8_400);

        let denominator = target - denominator_sub;
        assert_eq!(denominator, 2_600);

        // R = ceil(10_230_000 / 2_600) = ceil(3934.61) = 3_935
        let repay = shared::ceil_div(numerator, denominator).unwrap();
        assert_eq!(repay, 3_935);

        // calculate_bonus rounds up: ceil(3_935 * 800 / 10_000) = ceil(314.8) = 315
        let env = Env::default();
        let bonus = calculate_bonus(env, repay).unwrap();
        assert_eq!(bonus, 315);

        let seized = repay + bonus;
        assert_eq!(seized, 4_250);

        let remaining_collateral = collateral - seized;
        assert_eq!(remaining_collateral, 5_750);

        let remaining_debt = debt - repay;
        assert_eq!(remaining_debt, 4_065);

        // post-HF = 5_750 * 7_777 / 4_065 = 11_000 >= TARGET_HF_BPS
        let post_hf = remaining_collateral * lt_bps / remaining_debt;
        assert!(
            post_hf >= target,
            "post-HF {post_hf} must reach TARGET_HF_BPS {target}"
        );
        assert_eq!(post_hf, 11_000);
    }

    // -----------------------------------------------------------------------
    // Dutch auction pricing & fill preview math (#901)
    // -----------------------------------------------------------------------

    #[test]
    fn test_auction_price_schedule_table_start_intermediate_final_expired() {
        use crate::auction::{calculate_auction_price_bps, default_auction_params};

        let params = default_auction_params(); // start=10_000, floor=8_000, duration=3_600
        let started_at: u64 = 1_000;
        let expires_at: u64 = started_at + params.duration_secs; // 4_600

        // (timestamp, expected Result<u32, EngineError>)
        let cases: &[(u64, Result<u32, EngineError>)] = &[
            (started_at, Ok(10_000)),        // start: 100% of oracle
            (started_at + 1, Ok(10_000)),    // floor(2000 * 1 / 3600) = 0 -> rounds up
            (started_at + 900, Ok(9_500)),   // 25% elapsed
            (started_at + 1_800, Ok(9_000)), // 50% elapsed (Example 3 in docs/liquidations.md)
            (started_at + 2_700, Ok(8_500)), // 75% elapsed
            (expires_at - 1, Ok(8_001)), // final active second: floor(2000 * 3599 / 3600) = 1999
            (expires_at, Err(EngineError::AuctionExpired)),
            (expires_at + 100, Err(EngineError::AuctionExpired)),
        ];

        for &(now, expected) in cases {
            assert_eq!(
                calculate_auction_price_bps(&params, started_at, expires_at, now),
                expected,
                "mismatch at now={now}"
            );
        }
    }

    #[test]
    fn test_auction_price_schedule_respects_floor_and_premium_start() {
        use crate::auction::calculate_auction_price_bps;
        use crate::types::AuctionParams;

        let params = AuctionParams {
            duration_secs: 600,
            start_price_bps: 10_500, // +5% start premium
            price_floor_bps: 7_500,  // 25% max discount
            max_discount_bps: 2_500,
            executor_reward_bps: 0,
        };
        let started_at = 10_000;
        let expires_at = started_at + params.duration_secs;

        assert_eq!(
            calculate_auction_price_bps(&params, started_at, expires_at, started_at),
            Ok(10_500)
        );
        // Midpoint: 10_500 - (3_000 * 300 / 600) = 9_000
        assert_eq!(
            calculate_auction_price_bps(&params, started_at, expires_at, started_at + 300),
            Ok(9_000)
        );
        // Final active second: 10_500 - floor(3_000 * 599 / 600) = 10_500 - 2_995 = 7_505 >= 7_500
        let final_bps =
            calculate_auction_price_bps(&params, started_at, expires_at, expires_at - 1).unwrap();
        assert_eq!(final_bps, 7_505);
        assert!(final_bps >= params.price_floor_bps);
    }

    #[test]
    fn test_auction_seized_quote_and_tokens_across_decimals_and_tiny_fills() {
        use crate::auction::{seized_quote_for_repay, tokens_for_quote_floor};

        let env = Env::default();

        // Example 3 from docs/liquidations.md: repay=40.0000000 at 9_000 bps -> 44.4444444 RWA
        let quote = seized_quote_for_repay(400_000_000, 9_000).unwrap();
        assert_eq!(quote, 444_444_444);

        // Table across different (token_decimals, oracle_price_decimals, oracle_price, quote_value, expected_tokens)
        let decimal_cases: &[(u32, u32, i128, i128, i128)] = &[
            // 7-dec token @ $1.00 (7-dec price), $44.4444444 -> 444_444_444 base units
            (7, 7, 10_000_000, 444_444_444, 444_444_444),
            // 6-dec token @ $1.00 (8-dec price = 100_000_000), $44.4444444 -> floor(44.4444444 * 1e6) = 44_444_444
            (6, 8, 100_000_000, 444_444_444, 44_444_444),
            // 8-dec token @ $2.00 (8-dec price = 200_000_000), $10.00 (100_000_000) -> 5.00000000 tokens = 500_000_000
            (8, 8, 200_000_000, 100_000_000, 500_000_000),
            // 18-dec token @ $1.00 (7-dec price = 10_000_000), $1.00 (10_000_000) -> 1e18
            (18, 7, 10_000_000, 10_000_000, 1_000_000_000_000_000_000),
            // Tiny fill: 1 stroop ($0.0000001) on 6-dec token @ $1.00 -> rounds down to 0 tokens (never over-seizes)
            (6, 7, 10_000_000, 1, 0),
            // Tiny fill: 1 stroop on 7-dec token @ $10.00 -> rounds down to 0 tokens
            (7, 7, 100_000_000, 1, 0),
            // Tiny fill: 1 stroop on 7-dec token @ $0.50 -> 2 base units
            (7, 7, 5_000_000, 1, 2),
        ];

        for &(tok_dec, price_dec, price, quote_val, expected_tokens) in decimal_cases {
            let tokens =
                tokens_for_quote_floor(&env, quote_val, price, tok_dec, price_dec).unwrap();
            assert_eq!(
                tokens, expected_tokens,
                "mismatch for tok_dec={tok_dec} price_dec={price_dec} price={price} quote={quote_val}"
            );
            // Invariant: actual quote value of returned tokens NEVER exceeds requested quote value.
            let actual_quote =
                shared::valuation::quote_value(&env, tokens, price, tok_dec, price_dec).unwrap();
            assert!(
                actual_quote <= quote_val,
                "floor rounding violated: actual_quote={actual_quote} > quote_val={quote_val}"
            );
        }

        // Tiny repay (1 stroop) at floor 8_000 bps: floor(1 * 10_000 / 8_000) = 1
        assert_eq!(seized_quote_for_repay(1, 8_000), Ok(1));
        assert_eq!(
            seized_quote_for_repay(0, 8_000),
            Err(EngineError::InvalidAmount)
        );
        assert_eq!(
            seized_quote_for_repay(100, 0),
            Err(EngineError::InvalidAuctionParams)
        );
        assert_eq!(
            seized_quote_for_repay(i128::MAX, 8_000),
            Err(EngineError::Overflow)
        );
    }

    #[test]
    fn test_preview_liquidation_agrees_with_execution_and_enforces_guards() {
        use crate::{LiquidationContract, LiquidationContractClient};
        use collateral_vault::{VaultContract, VaultContractClient};
        use lending_pool::{PoolContract, PoolContractClient};
        use oracle_adapter::{OracleContract, OracleContractClient};
        use soroban_sdk::testutils::{Address as _, Ledger};
        use soroban_sdk::{token, Address};

        let env = Env::default();
        env.mock_all_auths();
        env.ledger().set_timestamp(1_000);

        let admin = Address::generate(&env);
        let user = Address::generate(&env);
        let lp = Address::generate(&env);
        let liquidator = Address::generate(&env);

        let oracle_id = env.register(OracleContract, (&admin,));
        let oracle = OracleContractClient::new(&env, &oracle_id);
        oracle.initialize(&admin, &60, &soroban_sdk::Map::new(&env));

        let vault_id = env.register(VaultContract, (&admin,));
        let vault = VaultContractClient::new(&env, &vault_id);

        let pool_id = env.register(PoolContract, (&admin,));
        let pool = PoolContractClient::new(&env, &pool_id);

        let engine_id = env.register(LiquidationContract, (&admin,));
        let engine = LiquidationContractClient::new(&env, &engine_id);

        let usdc_sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
        let usdc = usdc_sac.address();
        let usdc_admin = token::StellarAssetClient::new(&env, &usdc);

        let rwa_a_sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
        let rwa_a = rwa_a_sac.address();
        let rwa_a_admin = token::StellarAssetClient::new(&env, &rwa_a);
        let rwa_a_client = token::Client::new(&env, &rwa_a);

        let rwa_b_sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
        let rwa_b = rwa_b_sac.address();
        let rwa_b_admin = token::StellarAssetClient::new(&env, &rwa_b);
        let rwa_b_client = token::Client::new(&env, &rwa_b);

        vault.initialize(&admin, &pool_id, &oracle_id, &engine_id);
        pool.initialize(&admin, &vault_id, &oracle_id, &usdc, &800);
        engine.initialize(&admin, &vault_id, &pool_id, &oracle_id);

        vault.add_supported_asset(&rwa_a, &shared::AssetConfig::default());
        vault.add_supported_asset(&rwa_b, &shared::AssetConfig::default());
        oracle.set_price(&admin, &rwa_a, &10_000_000, &997);
        oracle.set_price(&admin, &rwa_b, &10_000_000, &997);

        usdc_admin.mint(&lp, &50_000_000_000);
        pool.supply(&lp, &50_000_000_000);
        usdc_admin.mint(&liquidator, &50_000_000_000);

        // Single-collateral healthy position rejects preview_liquidation.
        rwa_a_admin.mint(&user, &10_000_000_000); // 1,000 RWA-A
        vault.deposit(&user, &rwa_a, &10_000_000_000);
        pool.borrow(&user, &usdc, &5_000_000_000); // $500 debt
        assert_eq!(
            engine.try_preview_liquidation(&user, &i128::MAX),
            Err(Ok(EngineError::NotLiquidatable))
        );
        assert_eq!(
            engine.try_preview_liquidation(&user, &0),
            Err(Ok(EngineError::InvalidAmount))
        );

        // Drop price to $0.60 -> liquidatable; single-collateral preview matches execution.
        oracle.set_price(&admin, &rwa_a, &6_000_000, &1_000);
        let single_preview = engine.preview_liquidation(&user, &1_000_000_000);
        assert_eq!(single_preview.borrow_asset, usdc);
        assert_eq!(single_preview.debt, 5_000_000_000);
        assert_eq!(single_preview.repay_amount, 1_000_000_000);
        assert!(single_preview.direct_available);
        assert_eq!(single_preview.active_lot_id, None);
        assert_eq!(single_preview.collateral_out.len(), 1);
        let single_before = rwa_a_client.balance(&liquidator);
        let single_result = engine.liquidate(&liquidator, &user, &1_000_000_000);
        assert_eq!(single_result.repaid, single_preview.repay_amount);
        assert_eq!(single_result.seized, single_preview.seized_value_quote);
        assert_eq!(
            rwa_a_client.balance(&liquidator) - single_before,
            single_preview.collateral_out.get(0).unwrap().amount
        );

        // Stale oracle price rejects preview_liquidation.
        env.ledger().set_timestamp(1_061);
        assert!(engine
            .try_preview_liquidation(&user, &1_000_000_000)
            .is_err());

        // Refresh prices and test mixed collateral (RWA-A: 400 @ $0.50 = $200, RWA-B: 300 @ $0.50 = $150, debt = $300).
        let user_mix = Address::generate(&env);
        oracle.set_price(&admin, &rwa_a, &10_000_000, &1_061);
        oracle.set_price(&admin, &rwa_b, &10_000_000, &1_061);
        rwa_a_admin.mint(&user_mix, &4_000_000_000);
        rwa_b_admin.mint(&user_mix, &3_000_000_000);
        vault.deposit(&user_mix, &rwa_a, &4_000_000_000);
        vault.deposit(&user_mix, &rwa_b, &3_000_000_000);
        pool.borrow(&user_mix, &usdc, &3_400_000_000);
        env.ledger().set_timestamp(1_062);
        oracle.set_price(&admin, &rwa_a, &5_000_000, &1_062);
        oracle.set_price(&admin, &rwa_b, &5_000_000, &1_062);

        // The shared basket builder must retain the current per-asset sale policy.
        let mut policy = engine.get_sale_policy(&rwa_a);
        policy.direct_enabled = false;
        engine.set_sale_policy(&rwa_a, &policy);
        assert_eq!(
            engine.try_preview_liquidation(&user_mix, &i128::MAX),
            Err(Ok(EngineError::SaleRouteDisabled))
        );
        let limited = engine.preview_liquidation(&user_mix, &100_000_000);
        assert_eq!(limited.collateral_out.len(), 1);
        assert_eq!(limited.collateral_out.get(0).unwrap().asset, rwa_b);
        let before_a = rwa_a_client.balance(&liquidator);
        let before_b = rwa_b_client.balance(&liquidator);
        let limited_result = engine.liquidate(&liquidator, &user_mix, &100_000_000);
        assert_eq!(limited_result.repaid, limited.repay_amount);
        assert_eq!(rwa_a_client.balance(&liquidator), before_a);
        assert_eq!(
            rwa_b_client.balance(&liquidator) - before_b,
            limited.collateral_out.get(0).unwrap().amount
        );
        policy.direct_enabled = true;
        engine.set_sale_policy(&rwa_a, &policy);

        // Pause reflects direct_available = false without hiding the preview.
        vault.pause_operation(
            &collateral_vault::PauseFlag::Liquidation,
            &soroban_sdk::Symbol::new(&env, "maint"),
        );
        let paused_preview = engine.preview_liquidation(&user_mix, &i128::MAX);
        assert!(!paused_preview.direct_available);
        vault.unpause_operation(&collateral_vault::PauseFlag::Liquidation);

        // Open an auction and verify active_lot_id is surfaced, then compare preview vs liquidate.
        let lot = engine.open_auction(&user_mix);
        let mixed_preview = engine.preview_liquidation(&user_mix, &i128::MAX);
        assert!(mixed_preview.direct_available);
        assert_eq!(mixed_preview.active_lot_id, Some(lot.lot_id));
        assert_eq!(mixed_preview.collateral_out.len(), 2);
        assert_eq!(mixed_preview.collateral_out.get(0).unwrap().asset, rwa_a);
        assert_eq!(mixed_preview.collateral_out.get(1).unwrap().asset, rwa_b);

        let before_a = rwa_a_client.balance(&liquidator);
        let before_b = rwa_b_client.balance(&liquidator);
        let result = engine.liquidate(&liquidator, &user_mix, &i128::MAX);
        assert_eq!(result.repaid, mixed_preview.repay_amount);
        assert_eq!(result.bonus, mixed_preview.bonus);
        assert_eq!(result.seized, mixed_preview.seized_value_quote);
        assert_eq!(
            rwa_a_client.balance(&liquidator) - before_a,
            mixed_preview.collateral_out.get(0).unwrap().amount
        );
        assert_eq!(
            rwa_b_client.balance(&liquidator) - before_b,
            mixed_preview.collateral_out.get(1).unwrap().amount
        );

        // Bounded rounding guard: high-unit-value 7-decimal token rejects 1-USDC preview when ceiling rounds up by > 1 stroop.
        let indivisible_sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
        let indivisible = indivisible_sac.address();
        let indivisible_admin = token::StellarAssetClient::new(&env, &indivisible);
        let user2 = Address::generate(&env);
        vault.add_supported_asset(&indivisible, &shared::AssetConfig::default());
        oracle.set_price(&admin, &indivisible, &1_000_000_000_000_000, &1_062);
        indivisible_admin.mint(&user2, &2); // 2 stroops worth $10 each = $20
        vault.deposit(&user2, &indivisible, &2);
        pool.borrow(&user2, &usdc, &100_000_000); // $10 debt
        env.ledger().set_timestamp(1_063);
        oracle.set_price(&admin, &indivisible, &600_000_000_000_000, &1_063); // 2 stroops worth $6 each = $12
        assert_eq!(
            engine.try_preview_liquidation(&user2, &10_000_000),
            Err(Ok(EngineError::InvalidAmount))
        );
    }
}
