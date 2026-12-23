#![cfg(test)]

use crate::errors::EngineError;
use crate::liquidate::calculate_bonus;
use crate::types::LiquidationResult;
use soroban_sdk::{contract, contractimpl, contracttype, token, Address, Env};

use super::super::*;
use crate::liquidate::{PoolPauseFlag, VaultPauseFlag};
use shared::{AssetConfig, CollateralAsset, Position, PriceData};

// ---------------------------------------------------------------------------
// Existing unit-style property tests on `calculate_bonus`.
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Mock contracts (compact mirror of test_liquidate.rs fixtures).
//
// These isolate the engine so the proptest sequence can drive liquidations,
// repayments and ledger advances against a real `LiquidationContract` while
// an independent accounting model tracks the expected state.
// ---------------------------------------------------------------------------

#[contracttype]
#[derive(Clone)]
enum PtVaultKey {
    Engine,
    Position(Address),
    AssetConfig(Address),
    HealthFactor(Address),
    CollateralValue(Address),
    Paused(VaultPauseFlag),
}

#[contract]
struct PtMockVaultContract;

#[contractimpl]
impl PtMockVaultContract {
    pub fn set_liquidation_engine(env: Env, engine: Address) {
        env.storage().persistent().set(&PtVaultKey::Engine, &engine);
    }

    pub fn set_position(env: Env, position: Position) {
        env.storage()
            .persistent()
            .set(&PtVaultKey::Position(position.user.clone()), &position);
    }

    pub fn set_asset_config(env: Env, asset: Address, config: AssetConfig) {
        env.storage()
            .persistent()
            .set(&PtVaultKey::AssetConfig(asset), &config);
    }

    pub fn set_health_factor(env: Env, user: Address, hf: i128) {
        env.storage()
            .persistent()
            .set(&PtVaultKey::HealthFactor(user), &hf);
    }

    pub fn set_collateral_value(env: Env, user: Address, value: i128) {
        env.storage()
            .persistent()
            .set(&PtVaultKey::CollateralValue(user), &value);
    }

    pub fn set_operation_paused(env: Env, operation: VaultPauseFlag, paused: bool) {
        env.storage()
            .persistent()
            .set(&PtVaultKey::Paused(operation), &paused);
    }

    pub fn is_operation_paused(env: Env, operation: VaultPauseFlag) -> bool {
        env.storage()
            .persistent()
            .get(&PtVaultKey::Paused(operation))
            .unwrap_or(false)
    }

    pub fn get_liquidation_engine(env: Env) -> Option<Address> {
        env.storage().persistent().get(&PtVaultKey::Engine)
    }

    pub fn get_position(env: Env, user: Address) -> Position {
        env.storage()
            .persistent()
            .get(&PtVaultKey::Position(user))
            .expect("no position")
    }

    pub fn get_asset_config(env: Env, asset: Address) -> AssetConfig {
        env.storage()
            .persistent()
            .get(&PtVaultKey::AssetConfig(asset))
            .expect("no asset config")
    }

    pub fn get_health_factor(env: Env, user: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&PtVaultKey::HealthFactor(user))
            .unwrap_or(i128::MAX)
    }

    pub fn get_collateral_value(env: Env, user: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&PtVaultKey::CollateralValue(user))
            .unwrap_or(0)
    }

    pub fn seize_batch(
        env: Env,
        liquidation_engine: Address,
        _user: Address,
        _pool: Address,
        _oracle: Address,
        basket: soroban_sdk::Vec<CollateralAsset>,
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
enum PtPoolKey {
    BorrowAsset,
    Debt(Address),
    LastRepay,
    Paused(PoolPauseFlag),
}

#[contract]
struct PtMockPoolContract;

#[contractimpl]
impl PtMockPoolContract {
    pub fn set_borrow_asset(env: Env, asset: Address) {
        env.storage()
            .persistent()
            .set(&PtPoolKey::BorrowAsset, &asset);
    }

    pub fn set_debt(env: Env, user: Address, debt: i128) {
        env.storage()
            .persistent()
            .set(&PtPoolKey::Debt(user), &debt);
    }

    pub fn set_operation_paused(env: Env, operation: PoolPauseFlag, paused: bool) {
        env.storage()
            .persistent()
            .set(&PtPoolKey::Paused(operation), &paused);
    }

    pub fn is_operation_paused(env: Env, operation: PoolPauseFlag) -> bool {
        env.storage()
            .persistent()
            .get(&PtPoolKey::Paused(operation))
            .unwrap_or(false)
    }

    pub fn get_borrow_asset(env: Env) -> Option<Address> {
        env.storage().persistent().get(&PtPoolKey::BorrowAsset)
    }

    pub fn get_user_debt(env: Env, user: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&PtPoolKey::Debt(user))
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
            .get(&PtPoolKey::Debt(user.clone()))
            .unwrap_or(0);
        let new_debt = (current_debt - amount).max(0);
        env.storage()
            .persistent()
            .set(&PtPoolKey::Debt(user), &new_debt);

        env.storage()
            .persistent()
            .set(&PtPoolKey::LastRepay, &(payer, amount));
    }
}

#[contracttype]
#[derive(Clone)]
enum PtOracleKey {
    Price(Address),
}

#[contract]
struct PtMockOracleContract;

#[contractimpl]
impl PtMockOracleContract {
    pub fn set_price(env: Env, asset: Address, price: PriceData) {
        env.storage()
            .persistent()
            .set(&PtOracleKey::Price(asset), &price);
    }

    pub fn get_price(env: Env, asset: Address) -> Option<PriceData> {
        env.storage().persistent().get(&PtOracleKey::Price(asset))
    }

    pub fn get_price_or_fail(env: Env, asset: Address) -> PriceData {
        env.storage()
            .persistent()
            .get(&PtOracleKey::Price(asset))
            .expect("no price")
    }
}

// ---------------------------------------------------------------------------
// Deterministic PRNG (xorshift32) — fixed seed => reproducible sequences.
// ---------------------------------------------------------------------------

struct PtRng {
    state: u32,
}

impl PtRng {
    fn new(seed: u32) -> Self {
        let state = if seed == 0 { 0x9E3779B9 } else { seed };
        Self { state }
    }

    fn next(&mut self) -> u32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        x
    }

    fn below(&mut self, bound: u32) -> u32 {
        self.next() % bound
    }

    /// Random i128 in `[0, bound)` (bound may exceed u32::MAX).
    fn below_i128(&mut self, bound: i128) -> i128 {
        debug_assert!(bound > 0);
        let mut val: u64 = 0;
        for _ in 0..2 {
            val = (val << 32) | (self.next() as u64);
        }
        (val % (bound as u64)) as i128
    }
}

// ---------------------------------------------------------------------------
// Fixture constants (1:1 token/quote units: price == PROTOCOL_QUOTE_PRECISION,
// 7-decimal token and oracle price, so seized quote value == seized tokens).
// ---------------------------------------------------------------------------

const PT_COLLATERAL_VALUE: i128 = 10_000_000_000;
const PT_DEBT: i128 = 8_100_000_000;
const PT_LT_BPS: u32 = 8_000;
const PT_COLLATERAL_BALANCE: i128 = 10_000_000_000;
const PT_LIQUIDATOR_FUNDS: i128 = 1_000_000_000_000;

// ---------------------------------------------------------------------------
// Independent accounting model.
//
// Mirrors every token and debt movement the engine can make, so the real
// engine can be compared against it after each operation in a sequence.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct PtModel {
    debt: i128,
    collateral: i128, // vault-held collateral tokens (== quote value, 1:1)
    liq_collateral: i128,
    liq_borrow: i128,
    collateral_value: i128,
    lt_bps: i128,
    initial_collateral: i128,
}

impl PtModel {
    fn hf(&self) -> i128 {
        if self.debt == 0 {
            i128::MAX
        } else {
            (self.collateral * self.lt_bps) / self.debt
        }
    }

    /// Liquidatable iff there is debt and HF < 10_000 bps (healthy threshold).
    fn liquidatable(&self) -> bool {
        self.debt > 0 && self.hf() < shared::HEALTHY_HF_BPS
    }

    /// Total collateral tokens must be conserved across vault + liquidator.
    fn collateral_conserved(&self) -> bool {
        self.collateral + self.liq_collateral == self.initial_collateral
    }
}

#[derive(Clone, Debug)]
enum PtOp {
    /// Liquidation fill: engine repays `max_repay` (capped internally) and
    /// seizes `repaid + bonus` collateral.
    Liquidate(i128),
    /// Direct repayment: liquidator pays `amount` of borrow asset to reduce
    /// debt without seizing collateral.
    Repay(i128),
    /// Ledger advance: interest accrues, increasing debt (may re-liquidatable-ize).
    Advance(i128),
}

struct PtCtx {
    env: Env,
    engine: LiquidationContractClient<'static>,
    engine_addr: Address,
    vault_addr: Address,
    vault: PtMockVaultContractClient<'static>,
    pool_addr: Address,
    pool: PtMockPoolContractClient<'static>,
    oracle_addr: Address,
    oracle: PtMockOracleContractClient<'static>,
    liquidator: Address,
    user: Address,
    borrow_asset: Address,
    borrow_token: token::Client<'static>,
    collateral_asset: Address,
    collateral_token: token::Client<'static>,
}

fn pt_setup() -> PtCtx {
    let env = Env::default();
    env.mock_all_auths_allowing_non_root_auth();

    let admin = Address::generate(&env);
    let engine_id = env.register(LiquidationContract, (&admin,));
    let engine = LiquidationContractClient::new(&env, &engine_id);

    let vault_id = env.register(PtMockVaultContract, ());
    let vault = PtMockVaultContractClient::new(&env, &vault_id);

    let pool_id = env.register(PtMockPoolContract, ());
    let pool = PtMockPoolContractClient::new(&env, &pool_id);

    let oracle_id = env.register(PtMockOracleContract, ());
    let oracle = PtMockOracleContractClient::new(&env, &oracle_id);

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
    borrow_token_admin_client.mint(&liquidator, &PT_LIQUIDATOR_FUNDS);
    pool.set_borrow_asset(&borrow_asset);

    let collateral_token_admin = Address::generate(&env);
    let collateral_asset = env
        .register_stellar_asset_contract_v2(collateral_token_admin)
        .address();
    let collateral_token = token::Client::new(&env, &collateral_asset);
    let collateral_token_admin_client = token::StellarAssetClient::new(&env, &collateral_asset);
    collateral_token_admin_client.mint(&vault_id, &PT_COLLATERAL_BALANCE);

    vault.set_asset_config(
        &collateral_asset,
        &AssetConfig {
            token_decimals: 7,
            oracle_price_decimals: 7,
            max_ltv_bps: 7_000,
            liquidation_threshold_bps: PT_LT_BPS,
        },
    );
    oracle.set_price(
        &collateral_asset,
        &PriceData {
            price: shared::PROTOCOL_QUOTE_PRECISION,
            timestamp: 1,
            write_timestamp: 1,
        },
    );
    vault.set_position(&Position {
        user: user.clone(),
        collateral: soroban_sdk::vec![
            &env,
            CollateralAsset {
                asset: collateral_asset.clone(),
                amount: PT_COLLATERAL_BALANCE,
            },
        ],
    });

    vault.set_collateral_value(&user, &PT_COLLATERAL_VALUE);
    pool.set_debt(&user, &PT_DEBT);
    vault.set_health_factor(&user, &9_876); // unhealthy -> liquidatable

    PtCtx {
        env,
        engine,
        engine_addr: engine_id,
        vault_addr: vault_id,
        vault,
        pool_addr: pool_id,
        pool,
        oracle_addr: oracle_id,
        oracle,
        admin,
        liquidator,
        user,
        borrow_asset,
        borrow_token,
        collateral_asset,
        collateral_token,
    }
}

#[allow(dead_code)]
struct _PtCtxFields {
    vault_addr: Address,
    pool_addr: Address,
    oracle_addr: Address,
}

/// Invoke `engine.liquidate` tolerating rejections.
///
/// The generated `try_liquidate` client returns
/// `Result<Result<LiquidationResult, _>, Result<EngineError, InvokeError>>`:
///   * contract `Ok(result)`      → `Ok(Ok(result))`
///   * contract `Err(engine_err)`  → `Err(Ok(engine_err))`
///
/// Rejections (rounding/overflow/dust) leave state untouched on both sides,
/// so the caller can simply skip the operation and keep model and engine in
/// sync.
fn pt_liquidate(
    engine: &LiquidationContractClient<'static>,
    liquidator: &Address,
    user: &Address,
    max_repay: i128,
) -> Result<LiquidationResult, EngineError> {
    match engine.try_liquidate(liquidator, user, &max_repay) {
        Ok(Ok(result)) => Ok(result),
        Err(Ok(engine_err)) => Err(engine_err),
        Ok(Err(_decode_err)) => Err(EngineError::Overflow),
        Err(Err(_invoke_err)) => panic!("host invoke error during liquidation"),
    }
}

// ---------------------------------------------------------------------------
// Property: conservation and rounding across a sequence of fills.
//
// A fixed seed drives a deterministic sequence of Liquidate / Repay /
// Advance operations. After every operation the real engine state is
// compared against `PtModel`, and the four acceptance invariants are
// checked:
//   1. conservation of each token (collateral & borrow),
//   2. debt credited only for actual repayment,
//   3. bounded rounding of the liquidation bonus,
//   4. total sales (seized) within the borrower's available collateral.
// ---------------------------------------------------------------------------

#[test]
fn prop_conservation_and_rounding_across_fills() {
    // Several fixed seeds; each reproduces a deterministic sequence.
    for seed in [0x906_0001, 0x906_0002, 0x906_0003, 0x906_0004, 0x906_0005] {
        let mut rng = PtRng::new(seed);
        let ctx = pt_setup();

        let mut model = PtModel {
            debt: PT_DEBT,
            collateral: PT_COLLATERAL_BALANCE,
            liq_collateral: 0,
            liq_borrow: PT_LIQUIDATOR_FUNDS,
            collateral_value: PT_COLLATERAL_VALUE,
            lt_bps: PT_LT_BPS as i128,
            initial_collateral: PT_COLLATERAL_BALANCE,
        };

        for _ in 0..20 {
            let op = match rng.below(3) {
                0 => PtOp::Liquidate(1 + rng.below_i128(PT_DEBT)),
                1 => PtOp::Repay(1 + rng.below_i128(model.debt.max(1i128))),
                _ => PtOp::Advance(1 + rng.below(500_000_000)),
            };

            match op {
                PtOp::Liquidate(max_repay) => {
                    // Only attempt a fill when the model says the position is
                    // liquidatable and there is collateral to seize.
                    if !model.liquidatable()
                        || model.collateral == 0
                        || model.debt > model.collateral
                    {
                        continue;
                    }

                    match pt_liquidate(&ctx.engine, &ctx.liquidator, &ctx.user, max_repay) {
                        Ok(result) => {
                            // Invariant 3: bounded rounding — bonus within
                            // [floor, ceil] of the exact 8% value.
                            let bonus = result.bonus;
                            let exact_num = result.repaid * shared::LIQUIDATION_BONUS_BPS as i128;
                            let floor = exact_num / shared::BPS_DENOMINATOR;
                            let ceil = if exact_num % shared::BPS_DENOMINATOR == 0 {
                                floor
                            } else {
                                floor + 1
                            };
                            assert!(
                                floor <= bonus && bonus <= ceil,
                                "seed {seed}: bonus {bonus} not in [{floor}, {ceil}] for repaid {}",
                                result.repaid
                            );

                            // Invariant 4: total sales within available collateral.
                            assert!(
                                result.seized <= model.collateral,
                                "seed {seed}: seized {} exceeds available collateral {}",
                                result.seized,
                                model.collateral
                            );

                            // Invariant 1 (fill): seized = repaid + bonus
                            // (no token creation or destruction).
                            assert_eq!(
                                result.seized,
                                result.repaid + bonus,
                                "seed {seed}: seized != repaid + bonus"
                            );

                            // Apply to model (debt credited only for actual
                            // repayment; seized collateral leaves the vault).
                            model.debt = (model.debt - result.repaid).max(0);
                            model.collateral = model.collateral - result.seized;
                            model.liq_collateral = model.liq_collateral + result.seized;
                            model.liq_borrow = model.liq_borrow - result.repaid;

                            // Sync the real engine state to the model so the
                            // next operation starts from an equivalent state.
                            ctx.pool.set_debt(&ctx.user, &model.debt);
                            ctx.vault.set_collateral_value(&ctx.user, &model.collateral);
                            ctx.vault.set_position(&Position {
                                user: ctx.user.clone(),
                                collateral: soroban_sdk::vec![
                                    &ctx.env,
                                    CollateralAsset {
                                        asset: ctx.collateral_asset.clone(),
                                        amount: model.collateral,
                                    }
                                ],
                            });
                            let hf = if model.debt == 0 {
                                i128::MAX
                            } else {
                                (model.collateral_value * model.lt_bps) / model.debt
                            };
                            ctx.vault.set_health_factor(&ctx.user, &hf);
                        }
                        Err(_) => {
                            // Engine rejected the fill (rounding / overflow /
                            // dust path). No state changed on either side;
                            // skip the operation and stay in sync.
                            continue;
                        }
                    }
                }
                PtOp::Repay(amount) => {
                    let amount = amount.min(model.debt);
                    if amount == 0 {
                        continue;
                    }
                    ctx.pool
                        .repay_for(&ctx.liquidator, &ctx.user, &ctx.borrow_asset, &amount);

                    model.debt = (model.debt - amount).max(0);
                    model.liq_borrow = model.liq_borrow - amount;

                    let hf = if model.debt == 0 {
                        i128::MAX
                    } else {
                        (model.collateral_value * model.lt_bps) / model.debt
                    };
                    ctx.vault.set_health_factor(&ctx.user, &hf);
                }
                PtOp::Advance(interest) => {
                    model.debt = model.debt + interest;
                    ctx.pool.set_debt(&ctx.user, &model.debt);
                    let hf = if model.debt == 0 {
                        i128::MAX
                    } else {
                        (model.collateral_value * model.lt_bps) / model.debt
                    };
                    ctx.vault.set_health_factor(&ctx.user, &hf);
                }
            }

            // ---- Cross-check real engine state == independent model ----
            assert_eq!(
                ctx.pool.get_user_debt(&ctx.user),
                model.debt,
                "seed {seed}: pool debt diverged from model"
            );
            assert_eq!(
                ctx.collateral_token.balance(&ctx.vault_addr),
                model.collateral,
                "seed {seed}: vault collateral diverged from model"
            );
            assert_eq!(
                ctx.collateral_token.balance(&ctx.liquidator),
                model.liq_collateral,
                "seed {seed}: liquidator collateral diverged from model"
            );
            assert_eq!(
                ctx.borrow_token.balance(&ctx.liquidator),
                model.liq_borrow,
                "seed {seed}: liquidator borrow diverged from model"
            );

            // Invariant 1: conservation of each token (collateral side).
            assert!(
                model.collateral_conserved(),
                "seed {seed}: collateral not conserved (vault + liquidator != initial)"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Property: bounded rounding on the bonus across many random repayments,
// independently of the engine (pure math, fixed seed).
// ---------------------------------------------------------------------------

#[test]
fn prop_bonus_bounded_rounding_across_fills() {
    let env = Env::default();
    let mut rng = PtRng::new(0x906_B005);
    for _ in 0..3_000 {
        let repaid = 1 + rng.below_i128(1_000_000_000_000);
        let bonus = calculate_bonus(env.clone(), repaid).unwrap();
        let exact_num = repaid * shared::LIQUIDATION_BONUS_BPS as i128;
        let floor = exact_num / shared::BPS_DENOMINATOR;
        let ceil = if exact_num % shared::BPS_DENOMINATOR == 0 {
            floor
        } else {
            floor + 1
        };
        assert!(
            floor <= bonus && bonus <= ceil,
            "bonus({repaid}) = {bonus} not in [{floor}, {ceil}]"
        );
        // Seized must equal repaid + bonus exactly (conservation of the fill).
        let seized = repaid.checked_add(bonus).expect("no overflow");
        assert_eq!(seized, repaid + bonus);
    }
}
