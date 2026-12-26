#![cfg(test)]

use soroban_sdk::testutils::{Address as _, Events, Ledger};
use soroban_sdk::{contract, contractimpl, contracttype, token, Address, Env};

use super::super::*;
use crate::errors::EngineError;
use crate::liquidate::{PoolPauseFlag, VaultPauseFlag};

// ---------------------------------------------------------------------------
// Minimal mock Vault / Pool / Oracle contracts.
//
// These fixtures isolate engine decisions. The integration suite exercises
// the same entry points against all four production contracts.
// ---------------------------------------------------------------------------

#[contracttype]
#[derive(Clone)]
enum VaultKey {
    Engine,
    Position(Address),
    AssetConfig(Address),
    HealthFactor(Address),
    CollateralValue(Address),
    Paused(VaultPauseFlag),
}

#[contract]
struct MockVaultContract;

#[contractimpl]
impl MockVaultContract {
    pub fn set_liquidation_engine(env: Env, engine: Address) {
        env.storage().persistent().set(&VaultKey::Engine, &engine);
    }

    pub fn set_position(env: Env, position: shared::Position) {
        env.storage()
            .persistent()
            .set(&VaultKey::Position(position.user.clone()), &position);
    }

    pub fn set_asset_config(env: Env, asset: Address, config: shared::AssetConfig) {
        env.storage()
            .persistent()
            .set(&VaultKey::AssetConfig(asset), &config);
    }

    pub fn set_health_factor(env: Env, user: Address, hf: i128) {
        env.storage()
            .persistent()
            .set(&VaultKey::HealthFactor(user), &hf);
    }

    pub fn set_collateral_value(env: Env, user: Address, value: i128) {
        env.storage()
            .persistent()
            .set(&VaultKey::CollateralValue(user), &value);
    }

    pub fn set_operation_paused(env: Env, operation: VaultPauseFlag, paused: bool) {
        env.storage()
            .persistent()
            .set(&VaultKey::Paused(operation), &paused);
    }

    pub fn is_operation_paused(env: Env, operation: VaultPauseFlag) -> bool {
        env.storage()
            .persistent()
            .get(&VaultKey::Paused(operation))
            .unwrap_or(false)
    }

    pub fn get_liquidation_engine(env: Env) -> Option<Address> {
        env.storage().persistent().get(&VaultKey::Engine)
    }

    pub fn get_position(env: Env, user: Address) -> shared::Position {
        env.storage()
            .persistent()
            .get(&VaultKey::Position(user))
            .expect("no position")
    }

    pub fn get_asset_config(env: Env, asset: Address) -> shared::AssetConfig {
        env.storage()
            .persistent()
            .get(&VaultKey::AssetConfig(asset))
            .expect("no asset config")
    }

    pub fn get_health_factor(env: Env, user: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&VaultKey::HealthFactor(user))
            .unwrap_or(i128::MAX)
    }

    pub fn get_collateral_value(env: Env, user: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&VaultKey::CollateralValue(user))
            .unwrap_or(0)
    }

    pub fn seize_batch(
        env: Env,
        liquidation_engine: Address,
        _user: Address,
        _pool: Address,
        _oracle: Address,
        basket: soroban_sdk::Vec<shared::CollateralAsset>,
    ) {
        liquidation_engine.require_auth();
        for item in basket.iter() {
            token::Client::new(&env, &item.asset).transfer(
                &env.current_contract_address(),
                &liquidation_engine,
                &item.amount,
            );
        }
    }
}

#[contracttype]
#[derive(Clone)]
enum PoolKey {
    BorrowAsset,
    Debt(Address),
    LastRepay,
    Paused(PoolPauseFlag),
}

#[contract]
struct MockPoolContract;

#[contractimpl]
impl MockPoolContract {
    pub fn set_borrow_asset(env: Env, asset: Address) {
        env.storage()
            .persistent()
            .set(&PoolKey::BorrowAsset, &asset);
    }

    pub fn set_debt(env: Env, user: Address, debt: i128) {
        env.storage().persistent().set(&PoolKey::Debt(user), &debt);
    }

    pub fn set_operation_paused(env: Env, operation: PoolPauseFlag, paused: bool) {
        env.storage()
            .persistent()
            .set(&PoolKey::Paused(operation), &paused);
    }

    pub fn is_operation_paused(env: Env, operation: PoolPauseFlag) -> bool {
        env.storage()
            .persistent()
            .get(&PoolKey::Paused(operation))
            .unwrap_or(false)
    }

    pub fn get_borrow_asset(env: Env) -> Option<Address> {
        env.storage().persistent().get(&PoolKey::BorrowAsset)
    }

    pub fn get_user_debt(env: Env, user: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&PoolKey::Debt(user))
            .unwrap_or(0)
    }

    pub fn is_liquidatable(_env: Env, _user: Address) -> bool {
        false
    }

    pub fn repay_for(env: Env, payer: Address, user: Address, asset: Address, amount: i128) {
        payer.require_auth();

        let pool_addr = env.current_contract_address();
        token::Client::new(&env, &asset).transfer(&payer, &pool_addr, &amount);

        let current_debt: i128 = env
            .storage()
            .persistent()
            .get(&PoolKey::Debt(user.clone()))
            .unwrap_or(0);
        let new_debt = (current_debt - amount).max(0);
        env.storage()
            .persistent()
            .set(&PoolKey::Debt(user), &new_debt);

        env.storage()
            .persistent()
            .set(&PoolKey::LastRepay, &(payer, amount));
    }
}

#[contracttype]
#[derive(Clone)]
enum OracleKey {
    Price(Address),
}

#[contract]
struct MockOracleContract;

#[contractimpl]
impl MockOracleContract {
    pub fn set_price(env: Env, asset: Address, price: shared::types::PriceData) {
        env.storage()
            .persistent()
            .set(&OracleKey::Price(asset), &price);
    }

    pub fn get_price(env: Env, asset: Address) -> Option<shared::types::PriceData> {
        env.storage().persistent().get(&OracleKey::Price(asset))
    }

    pub fn get_price_or_fail(env: Env, asset: Address) -> shared::types::PriceData {
        env.storage()
            .persistent()
            .get(&OracleKey::Price(asset))
            .expect("no price")
    }
}

// ---------------------------------------------------------------------------
// Fixture: a scaled-up version of the numeric fixture used in test_math.rs
// (collateral = 10_000, debt = 8_100, lt = 8_000 bps), multiplied by 1e6 so
// remaining debt stays well above `MIN_REMAINING_DEBT`
// (`PROTOCOL_QUOTE_PRECISION` = 10_000_000) and the dust fallback doesn't
// kick in. Collateral price is set to exactly `PROTOCOL_QUOTE_PRECISION`
// with matching 7-decimal token/oracle precision, so quote-unit values and
// collateral token units are 1:1 and easy to assert on.
// ---------------------------------------------------------------------------
const COLLATERAL_VALUE: i128 = 10_000_000_000;
const DEBT: i128 = 8_100_000_000;
const LT_BPS: u32 = 8_000;
const HEALTH_FACTOR_UNHEALTHY: i128 = 9_876; // floor(10_000_000_000 * 8_000 / 8_100_000_000)
const HEALTH_FACTOR_HEALTHY: i128 = 10_500;
// Exact result of `calculate_partial_repayment`'s ceil_div-based formula for
// this fixture; ceil_div does not scale linearly with the underlying
// fixture, so this is the precise value rather than a naive x1e6 scale-up of
// test_math.rs's 3_856 fixture result.
const EXPECTED_PARTIAL_REPAY: i128 = 3_855_932_204;
const COLLATERAL_BALANCE: i128 = 6_000_000_000;

fn expected_bonus(repay: i128) -> i128 {
    shared::ceil_div(
        repay * shared::LIQUIDATION_BONUS_BPS as i128,
        shared::BPS_DENOMINATOR,
    )
    .unwrap()
}

#[allow(dead_code)]
struct Env_ {
    env: Env,
    engine: LiquidationContractClient<'static>,
    engine_addr: Address,
    vault: MockVaultContractClient<'static>,
    vault_addr: Address,
    pool: MockPoolContractClient<'static>,
    pool_addr: Address,
    oracle: MockOracleContractClient<'static>,
    oracle_addr: Address,
    admin: Address,
    liquidator: Address,
    user: Address,
    borrow_asset: Address,
    borrow_token: token::Client<'static>,
    collateral_asset: Address,
    collateral_token: token::Client<'static>,
}

fn setup() -> Env_ {
    let env = Env::default();
    // The engine authorizes nested contract-to-contract calls it initiates
    // (e.g. the pool pulling repayment tokens from the engine's own balance),
    // which are not root-invocation arguments, so plain `mock_all_auths`
    // isn't enough here.
    env.mock_all_auths_allowing_non_root_auth();

    let admin = Address::generate(&env);
    let engine_id = env.register(LiquidationContract, (&admin,));
    let engine = LiquidationContractClient::new(&env, &engine_id);

    let vault_id = env.register(MockVaultContract, ());
    let vault = MockVaultContractClient::new(&env, &vault_id);

    let pool_id = env.register(MockPoolContract, ());
    let pool = MockPoolContractClient::new(&env, &pool_id);

    let oracle_id = env.register(MockOracleContract, ());
    let oracle = MockOracleContractClient::new(&env, &oracle_id);

    let liquidator = Address::generate(&env);
    let user = Address::generate(&env);

    env.as_contract(&engine_id, || {
        crate::storage::set_admin(&env, &admin);
        crate::storage::set_vault(&env, &vault_id);
        crate::storage::set_pool(&env, &pool_id);
        crate::storage::set_oracle(&env, &oracle_id);
    });

    vault.set_liquidation_engine(&engine_id);

    let borrow_token_admin = Address::generate(&env);
    let borrow_asset = env
        .register_stellar_asset_contract_v2(borrow_token_admin)
        .address();
    let borrow_token = token::Client::new(&env, &borrow_asset);
    let borrow_token_admin_client = token::StellarAssetClient::new(&env, &borrow_asset);
    borrow_token_admin_client.mint(&liquidator, &1_000_000_000_000);
    pool.set_borrow_asset(&borrow_asset);

    let collateral_token_admin = Address::generate(&env);
    let collateral_asset = env
        .register_stellar_asset_contract_v2(collateral_token_admin)
        .address();
    let collateral_token = token::Client::new(&env, &collateral_asset);
    let collateral_token_admin_client = token::StellarAssetClient::new(&env, &collateral_asset);
    collateral_token_admin_client.mint(&vault_id, &COLLATERAL_BALANCE);

    vault.set_asset_config(
        &collateral_asset,
        &shared::AssetConfig {
            token_decimals: 7,
            oracle_price_decimals: 7,
            max_ltv_bps: 7_000,
            liquidation_threshold_bps: LT_BPS,
        },
    );
    oracle.set_price(
        &collateral_asset,
        &shared::types::PriceData {
            price: shared::PROTOCOL_QUOTE_PRECISION,
            timestamp: 1,
            write_timestamp: 1,
        },
    );
    vault.set_position(&shared::Position {
        user: user.clone(),
        collateral: soroban_sdk::vec![
            &env,
            shared::CollateralAsset {
                asset: collateral_asset.clone(),
                amount: COLLATERAL_BALANCE,
            },
        ],
    });

    vault.set_collateral_value(&user, &COLLATERAL_VALUE);
    pool.set_debt(&user, &DEBT);
    vault.set_health_factor(&user, &HEALTH_FACTOR_UNHEALTHY);

    Env_ {
        env,
        engine,
        engine_addr: engine_id,
        vault,
        vault_addr: vault_id,
        pool,
        pool_addr: pool_id,
        oracle,
        oracle_addr: oracle_id,
        admin,
        liquidator,
        user,
        borrow_asset,
        borrow_token,
        collateral_asset,
        collateral_token,
    }
}

// ---------------------------------------------------------------------------
// is_liquidatable
// ---------------------------------------------------------------------------

#[test]
fn test_is_liquidatable_false_when_healthy_or_no_debt() {
    let ctx = setup();

    // Unhealthy + debt -> liquidatable.
    assert!(ctx.engine.is_liquidatable(&ctx.user));

    // No debt -> never liquidatable, regardless of health factor.
    ctx.pool.set_debt(&ctx.user, &0);
    assert!(!ctx.engine.is_liquidatable(&ctx.user));

    // Debt present but healthy -> not liquidatable.
    ctx.pool.set_debt(&ctx.user, &DEBT);
    ctx.vault
        .set_health_factor(&ctx.user, &HEALTH_FACTOR_HEALTHY);
    assert!(!ctx.engine.is_liquidatable(&ctx.user));
}

// ---------------------------------------------------------------------------
// liquidate: happy path
// ---------------------------------------------------------------------------

#[test]
fn test_liquidate_success_repays_seizes_and_pays_bonus() {
    let ctx = setup();

    let result = ctx.engine.liquidate(&ctx.liquidator, &ctx.user, &DEBT);

    assert_eq!(result.user, ctx.user);
    assert_eq!(result.repaid, EXPECTED_PARTIAL_REPAY);

    let bonus = expected_bonus(EXPECTED_PARTIAL_REPAY);
    assert_eq!(result.bonus, bonus);
    assert_eq!(result.seized, EXPECTED_PARTIAL_REPAY + bonus);

    // Liquidator paid `repaid` of the borrow asset and received the seized
    // collateral (1:1 token units, given the fixture's price/decimals).
    assert_eq!(
        ctx.borrow_token.balance(&ctx.liquidator),
        1_000_000_000_000 - EXPECTED_PARTIAL_REPAY
    );
    assert_eq!(
        ctx.collateral_token.balance(&ctx.liquidator),
        EXPECTED_PARTIAL_REPAY + bonus
    );
    assert_eq!(
        ctx.collateral_token.balance(&ctx.vault_addr),
        COLLATERAL_BALANCE - (EXPECTED_PARTIAL_REPAY + bonus)
    );

    // Debt fell by the repaid amount (mock pool tracks this via repay_for).
    assert_eq!(
        ctx.pool.get_user_debt(&ctx.user),
        DEBT - EXPECTED_PARTIAL_REPAY
    );
}

#[test]
fn test_liquidate_respects_max_repay_amount() {
    let ctx = setup();

    let max_repay = 1_000_000_000i128;
    assert!(max_repay < EXPECTED_PARTIAL_REPAY);

    let result = ctx.engine.liquidate(&ctx.liquidator, &ctx.user, &max_repay);

    assert_eq!(result.repaid, max_repay);
    let bonus = expected_bonus(max_repay);
    assert_eq!(result.bonus, bonus);
    assert_eq!(result.seized, max_repay + bonus);
    assert_eq!(
        ctx.borrow_token.balance(&ctx.liquidator),
        1_000_000_000_000 - max_repay
    );
    assert_eq!(
        ctx.collateral_token.balance(&ctx.liquidator),
        max_repay + bonus
    );
}

#[test]
fn test_direct_buy_enforces_payment_and_collateral_bounds() {
    let ctx = setup();
    let max_repay = 1_000_000_000i128;
    let expected_collateral = max_repay + expected_bonus(max_repay);
    let mut minimums = soroban_sdk::Vec::new(&ctx.env);
    minimums.push_back(shared::CollateralAsset {
        asset: ctx.collateral_asset.clone(),
        amount: expected_collateral,
    });

    let result = ctx.engine.direct_buy(
        &ctx.liquidator,
        &ctx.user,
        &max_repay,
        &minimums,
        &ctx.env.ledger().timestamp(),
    );

    assert_eq!(result.repaid, max_repay);
    assert_eq!(result.seized, expected_collateral);
    assert_eq!(ctx.pool.get_user_debt(&ctx.user), DEBT - max_repay);
    assert_eq!(
        ctx.collateral_token.balance(&ctx.liquidator),
        expected_collateral
    );
}

#[test]
fn test_direct_buy_rejects_expired_terms_without_moving_balances() {
    let ctx = setup();
    ctx.env.ledger().set_timestamp(100);
    let before = (
        ctx.pool.get_user_debt(&ctx.user),
        ctx.borrow_token.balance(&ctx.liquidator),
        ctx.collateral_token.balance(&ctx.liquidator),
    );
    let minimums = soroban_sdk::Vec::new(&ctx.env);

    let result = ctx
        .engine
        .try_direct_buy(&ctx.liquidator, &ctx.user, &DEBT, &minimums, &99);

    assert_eq!(result, Err(Ok(EngineError::TermsExpired)));
    assert_eq!(
        (
            ctx.pool.get_user_debt(&ctx.user),
            ctx.borrow_token.balance(&ctx.liquidator),
            ctx.collateral_token.balance(&ctx.liquidator),
        ),
        before
    );
}

#[test]
fn test_direct_buy_rejects_unmet_or_duplicate_collateral_minimums() {
    let ctx = setup();
    let mut too_much = soroban_sdk::Vec::new(&ctx.env);
    too_much.push_back(shared::CollateralAsset {
        asset: ctx.collateral_asset.clone(),
        amount: COLLATERAL_BALANCE + 1,
    });
    let result = ctx
        .engine
        .try_direct_buy(&ctx.liquidator, &ctx.user, &DEBT, &too_much, &100);
    assert_eq!(result, Err(Ok(EngineError::CollateralLimit)));

    let mut duplicate = soroban_sdk::Vec::new(&ctx.env);
    duplicate.push_back(shared::CollateralAsset {
        asset: ctx.collateral_asset.clone(),
        amount: 1,
    });
    duplicate.push_back(shared::CollateralAsset {
        asset: ctx.collateral_asset.clone(),
        amount: 1,
    });
    let result = ctx
        .engine
        .try_direct_buy(&ctx.liquidator, &ctx.user, &DEBT, &duplicate, &100);
    assert_eq!(result, Err(Ok(EngineError::CollateralLimit)));
}

// ---------------------------------------------------------------------------
// liquidate: rejections
// ---------------------------------------------------------------------------

#[test]
fn test_liquidate_rejects_healthy_user() {
    let ctx = setup();
    ctx.vault
        .set_health_factor(&ctx.user, &HEALTH_FACTOR_HEALTHY);

    let collateral_balance_before = ctx.collateral_token.balance(&ctx.vault_addr);
    let liquidator_collateral_before = ctx.collateral_token.balance(&ctx.liquidator);
    let events_before = ctx.env.events().all();

    let res = ctx.engine.try_liquidate(&ctx.liquidator, &ctx.user, &DEBT);

    assert_eq!(res, Err(Ok(EngineError::NotLiquidatable)));
    assert_eq!(
        ctx.collateral_token.balance(&ctx.vault_addr),
        collateral_balance_before,
        "healthy position collateral must not be seized"
    );
    assert_eq!(
        ctx.collateral_token.balance(&ctx.liquidator),
        liquidator_collateral_before,
        "liquidator must not receive collateral from a healthy position"
    );

    let events_after = ctx.env.events().all();
    let liquidation_events = events_after
        .iter()
        .skip(events_before.len() as usize)
        .filter(|event| event.0 == ctx.engine_addr)
        .count();
    assert_eq!(
        liquidation_events, 0,
        "liquidating a healthy position must not emit a Liquidated event"
    );
}

#[test]
fn test_liquidate_rejects_self_liquidation() {
    let ctx = setup();

    let res = ctx.engine.try_liquidate(&ctx.user, &ctx.user, &DEBT);

    assert_eq!(res, Err(Ok(EngineError::Unauthorized)));
}

/// A zero `max_repay_amount` is not a repayment and must be rejected with
/// `InvalidAmount` (issue #767).
#[test]
fn test_liquidate_rejects_zero_max_repay() {
    let ctx = setup();

    let res = ctx.engine.try_liquidate(&ctx.liquidator, &ctx.user, &0);

    assert_eq!(res, Err(Ok(EngineError::InvalidAmount)));
}

/// Every negative `max_repay_amount`, including `i128::MIN`, must be rejected
/// with `InvalidAmount` (issue #767).
#[test]
fn test_liquidate_rejects_negative_max_repay() {
    let ctx = setup();

    for amount in [-1i128, -1_000_000_000, i128::MIN] {
        let res = ctx
            .engine
            .try_liquidate(&ctx.liquidator, &ctx.user, &amount);
        assert_eq!(res, Err(Ok(EngineError::InvalidAmount)), "amount {amount}");
    }
}

#[test]
fn test_liquidate_requires_liquidator_auth() {
    // No `mock_all_auths` / explicit auth for the liquidator: the very first
    // `liquidator.require_auth()` in `liquidate` must fail the call.
    let env = Env::default();

    let engine_id = env.register(LiquidationContract, (&Address::generate(&env),));
    let engine = LiquidationContractClient::new(&env, &engine_id);

    let liquidator = Address::generate(&env);
    let user = Address::generate(&env);

    let res = engine.try_liquidate(&liquidator, &user, &1_000);
    assert!(res.is_err());
}

#[test]
fn test_liquidate_fails_if_vault_engine_mismatch() {
    let ctx = setup();

    let other_engine = Address::generate(&ctx.env);
    ctx.vault.set_liquidation_engine(&other_engine);

    let res = ctx.engine.try_liquidate(&ctx.liquidator, &ctx.user, &DEBT);

    assert_eq!(res, Err(Ok(EngineError::Unauthorized)));
}

#[test]
fn test_calculate_partial_repayment_non_exact_lt_reaches_target_hf() {
    let ctx = setup();
    let debt = 8_000_000_000i128;
    ctx.pool.set_debt(&ctx.user, &debt);

    let non_exact_lt = 7_777u32;
    ctx.vault.set_asset_config(
        &ctx.collateral_asset,
        &shared::AssetConfig {
            token_decimals: 7,
            oracle_price_decimals: 7,
            max_ltv_bps: 7_000,
            liquidation_threshold_bps: non_exact_lt,
        },
    );
    // User is liquidatable with HF < 10_000
    ctx.vault.set_health_factor(&ctx.user, &9_721);

    let repay = ctx.engine.calculate_partial_repayment(&ctx.user);

    let bonus = expected_bonus(repay);
    let seized = repay + bonus;
    let remaining_collateral = COLLATERAL_VALUE - seized;
    let remaining_debt = debt - repay;
    let post_hf = (remaining_collateral * non_exact_lt as i128) / remaining_debt;

    assert!(
        post_hf >= shared::TARGET_HF_BPS,
        "post-HF {post_hf} must reach TARGET_HF_BPS {}",
        shared::TARGET_HF_BPS
    );
    assert_eq!(post_hf, shared::TARGET_HF_BPS);
}

// ---------------------------------------------------------------------------
// liquidate: pause gate (vault `Liquidation`, pool `Repay`)
// ---------------------------------------------------------------------------

/// Snapshot of every balance a liquidation could move, so the pause tests can
/// prove a rejected call left state untouched.
fn balances(ctx: &Env_) -> (i128, i128, i128, i128) {
    (
        ctx.pool.get_user_debt(&ctx.user),
        ctx.borrow_token.balance(&ctx.liquidator),
        ctx.collateral_token.balance(&ctx.liquidator),
        ctx.collateral_token.balance(&ctx.vault_addr),
    )
}

#[test]
fn test_liquidate_fails_when_vault_liquidation_paused() {
    let ctx = setup();
    ctx.vault
        .set_operation_paused(&VaultPauseFlag::Liquidation, &true);
    let before = balances(&ctx);

    let result = ctx.engine.try_liquidate(&ctx.liquidator, &ctx.user, &DEBT);

    assert_eq!(result, Err(Ok(EngineError::VaultPaused)));
    assert_eq!(balances(&ctx), before);
    assert_eq!(ctx.pool.get_user_debt(&ctx.user), DEBT);
}

#[test]
fn test_liquidate_fails_when_pool_repay_paused() {
    let ctx = setup();
    ctx.pool.set_operation_paused(&PoolPauseFlag::Repay, &true);
    let before = balances(&ctx);

    let result = ctx.engine.try_liquidate(&ctx.liquidator, &ctx.user, &DEBT);

    assert_eq!(result, Err(Ok(EngineError::PoolPaused)));
    assert_eq!(balances(&ctx), before);
    assert_eq!(ctx.pool.get_user_debt(&ctx.user), DEBT);
}

#[test]
fn test_liquidate_succeeds_when_unpaused() {
    let ctx = setup();
    // Explicitly unpaused on both sides, not just defaulted.
    ctx.vault
        .set_operation_paused(&VaultPauseFlag::Liquidation, &false);
    ctx.pool.set_operation_paused(&PoolPauseFlag::Repay, &false);

    let result = ctx.engine.liquidate(&ctx.liquidator, &ctx.user, &DEBT);

    assert_eq!(result.repaid, EXPECTED_PARTIAL_REPAY);
    assert_eq!(
        ctx.pool.get_user_debt(&ctx.user),
        DEBT - EXPECTED_PARTIAL_REPAY
    );
}

#[test]
fn test_liquidate_ignores_unrelated_pause_flags() {
    let ctx = setup();
    // Pausing other operations must not block liquidations.
    ctx.vault
        .set_operation_paused(&VaultPauseFlag::Deposit, &true);
    ctx.vault
        .set_operation_paused(&VaultPauseFlag::Withdraw, &true);
    ctx.pool.set_operation_paused(&PoolPauseFlag::Borrow, &true);
    ctx.pool.set_operation_paused(&PoolPauseFlag::Supply, &true);

    let result = ctx.engine.liquidate(&ctx.liquidator, &ctx.user, &DEBT);

    assert_eq!(result.repaid, EXPECTED_PARTIAL_REPAY);
}
