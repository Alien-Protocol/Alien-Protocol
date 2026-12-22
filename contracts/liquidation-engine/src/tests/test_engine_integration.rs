#![cfg(test)]

//! Native integration tests with the real oracle, vault, lending pool and liquidation engine.

use collateral_vault::{VaultContract, VaultContractClient};
use lending_pool::{PoolContract, PoolContractClient};
use soroban_sdk::testutils::{Address as _, Ledger};
use soroban_sdk::{contract, contractimpl, contracttype, token, Address, Env};

use super::super::*;
use crate::errors::EngineError;

use oracle_adapter::{OracleContract, OracleContractClient};

/// 8% APR, matching `shared::V1_BORROW_APR_BPS`.
const INTEREST_RATE_BPS: u32 = 800;
/// $1.00 per token at the default 7-decimal oracle/token precision.
const INITIAL_COLLATERAL_PRICE: i128 = 10_000_000;
/// Collateral deposit of 1,000 tokens ($1,000 value at initial price).
const COLLATERAL_DEPOSIT: i128 = 10_000_000_000;
/// Borrow-side liquidity available in the pool ($5,000).
const LIQUIDITY_SUPPLY: i128 = 50_000_000_000;
/// Borrow amount of $500, within the 70% max-LTV limit ($700 on $1,000 collateral).
const BORROW_AMOUNT: i128 = 5_000_000_000;
/// Ample borrow asset minted to the liquidator to execute liquidations.
const LIQUIDATOR_FUNDS: i128 = 50_000_000_000;

#[contracttype]
enum BlockedTokenKey {
    Balance(Address),
    Blocked,
}

#[contract]
struct BlockedTokenContract;

#[contractimpl]
impl BlockedTokenContract {
    pub fn decimals(_env: Env) -> u32 {
        7
    }

    pub fn mint(env: Env, to: Address, amount: i128) {
        let balance = env
            .storage()
            .persistent()
            .get(&BlockedTokenKey::Balance(to.clone()))
            .unwrap_or(0);
        env.storage()
            .persistent()
            .set(&BlockedTokenKey::Balance(to), &(balance + amount));
    }

    pub fn set_blocked(env: Env, address: Address) {
        env.storage()
            .persistent()
            .set(&BlockedTokenKey::Blocked, &address);
    }

    pub fn balance(env: Env, address: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&BlockedTokenKey::Balance(address))
            .unwrap_or(0)
    }

    pub fn transfer(env: Env, from: Address, to: Address, amount: i128) {
        from.require_auth();
        let blocked: Option<Address> = env.storage().persistent().get(&BlockedTokenKey::Blocked);
        if blocked == Some(to.clone()) {
            panic!("blocked recipient");
        }
        let from_balance = Self::balance(env.clone(), from.clone());
        let to_balance = Self::balance(env.clone(), to.clone());
        env.storage()
            .persistent()
            .set(&BlockedTokenKey::Balance(from), &(from_balance - amount));
        env.storage()
            .persistent()
            .set(&BlockedTokenKey::Balance(to), &(to_balance + amount));
    }
}

#[soroban_sdk::contractclient(name = "BlockedTokenClient")]
#[allow(dead_code)]
trait BlockedToken {
    fn decimals(env: Env) -> u32;
    fn mint(env: Env, to: Address, amount: i128);
    fn set_blocked(env: Env, address: Address);
    fn balance(env: Env, address: Address) -> i128;
    fn transfer(env: Env, from: Address, to: Address, amount: i128);
}

#[allow(dead_code)]
struct TestSetup {
    env: Env,
    vault: VaultContractClient<'static>,
    pool: PoolContractClient<'static>,
    engine: LiquidationContractClient<'static>,
    admin: Address,
    oracle: OracleContractClient<'static>,
    collateral_token: Address,
    collateral_admin: token::StellarAssetClient<'static>,
    collateral_client: token::Client<'static>,
    borrow_token: Address,
    borrow_admin: token::StellarAssetClient<'static>,
    borrow_client: token::Client<'static>,
    user: Address,
    lp: Address,
    liquidator: Address,
}

extern crate std;

fn register_contract(
    env: &Env,
    admin: &Address,
    name: &str,
    native: impl FnOnce() -> Address,
) -> Address {
    if let Some(directory) = std::env::var_os("ALIEN_PROTOCOL_WASM_DIR") {
        let path = std::path::Path::new(&directory).join(std::format!("{name}.wasm"));
        let wasm = std::fs::read(&path).expect("build the release WASMs before running the suite");
        env.register(wasm.as_slice(), (admin,))
    } else {
        native()
    }
}

fn setup() -> TestSetup {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000);

    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let lp = Address::generate(&env);
    let liquidator = Address::generate(&env);

    let oracle_id = register_contract(&env, &admin, "oracle_adapter", || {
        env.register(OracleContract, (&admin,))
    });
    let oracle = OracleContractClient::new(&env, &oracle_id);

    oracle.initialize(&admin, &60, &soroban_sdk::Map::new(&env));

    let vault_id = register_contract(&env, &admin, "collateral_vault", || {
        env.register(VaultContract, (&admin,))
    });
    let vault = VaultContractClient::new(&env, &vault_id);

    let pool_id = register_contract(&env, &admin, "lending_pool", || {
        env.register(PoolContract, (&admin,))
    });
    let pool = PoolContractClient::new(&env, &pool_id);

    let engine_id = register_contract(&env, &admin, "liquidation_engine", || {
        env.register(LiquidationContract, (&admin,))
    });
    let engine = LiquidationContractClient::new(&env, &engine_id);

    let collateral_contract = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let collateral_token = collateral_contract.address();
    let collateral_admin = token::StellarAssetClient::new(&env, &collateral_token);
    let collateral_client = token::Client::new(&env, &collateral_token);

    let borrow_contract = env.register_stellar_asset_contract_v2(Address::generate(&env));
    borrow_contract
        .issuer()
        .set_flag(soroban_sdk::testutils::IssuerFlags::RevocableFlag);
    let borrow_token = borrow_contract.address();
    let borrow_admin = token::StellarAssetClient::new(&env, &borrow_token);
    let borrow_client = token::Client::new(&env, &borrow_token);

    // Initialize vault with a placeholder engine address, then wire `set_liquidation_engine`
    // to verify the engine ID registration path explicitly.
    let dummy_engine = Address::generate(&env);
    vault.initialize(&admin, &pool_id, &oracle_id, &dummy_engine);
    vault.set_liquidation_engine(&engine_id);
    assert_eq!(vault.get_liquidation_engine(), Some(engine_id));

    pool.initialize(
        &admin,
        &vault_id,
        &oracle_id,
        &borrow_token,
        &INTEREST_RATE_BPS,
    );

    engine.initialize(&admin, &vault_id, &pool_id, &oracle_id);

    vault.add_supported_asset(&collateral_token, &shared::AssetConfig::default());
    oracle.set_price(&admin, &collateral_token, &INITIAL_COLLATERAL_PRICE, &997);

    // Provide liquidity to the pool from the LP
    borrow_admin.mint(&lp, &LIQUIDITY_SUPPLY);
    pool.supply(&lp, &LIQUIDITY_SUPPLY);

    // Mint borrow asset to liquidator
    borrow_admin.mint(&liquidator, &LIQUIDATOR_FUNDS);

    TestSetup {
        env,
        vault,
        pool,
        engine,
        admin,
        oracle,
        collateral_token,
        collateral_admin,
        collateral_client,
        borrow_token,
        borrow_admin,
        borrow_client,
        user,
        lp,
        liquidator,
    }
}

/// Scenario:
/// 1. Deposit collateral (1,000 tokens @ $1.00 = $1,000 value).
/// 2. Supply liquidity to pool ($5,000 available).
/// 3. Borrow under LTV limit ($500 borrowed, max LTV is 70% = $700 limit).
/// 4. Health factor is initially 1.60 (healthy).
/// 5. Crash oracle price to $0.60, causing HF to drop to 0.96 (unhealthy, < 1.0).
/// 6. Liquidate user via liquidation engine.
/// 7. Assert debt is down, liquidator bonus is ~8% of repaid value,
///    and user leftover HF is either 0 (full close) or >= 10_000 (healthy).
#[test]
fn test_deposit_borrow_price_crash_liquidate_lifecycle() {
    let TestSetup {
        vault,
        pool,
        engine,
        admin,
        oracle,
        collateral_token,
        collateral_admin,
        user,
        liquidator,
        ..
    } = setup();

    // 1. Deposit collateral
    collateral_admin.mint(&user, &COLLATERAL_DEPOSIT);
    vault.deposit(&user, &collateral_token, &COLLATERAL_DEPOSIT);
    assert_eq!(
        vault.get_position_balance(&user, &collateral_token),
        COLLATERAL_DEPOSIT
    );
    assert_eq!(vault.get_collateral_value(&user), COLLATERAL_DEPOSIT);

    // 2. Borrow under LTV limit (max limit is 70% of $1,000 = $700)
    let limit = pool.calculate_limit(&user);
    assert_eq!(limit, 7_000_000_000);
    pool.borrow(&user, &pool.get_borrow_asset().unwrap(), &BORROW_AMOUNT);

    let initial_debt = pool.get_user_debt(&user);
    assert_eq!(initial_debt, BORROW_AMOUNT);

    // Position is initially healthy: HF = (1,000 * 0.80) / 500 = 1.60 = 16_000 bps
    let initial_hf = vault.get_health_factor(&user);
    assert_eq!(initial_hf, 16_000);
    assert!(!engine.is_liquidatable(&user));

    // 3. Price crash: collateral price drops from $1.00 to $0.60
    // Collateral value becomes $600.
    // HF = (600 * 0.80) / 500 = 0.96 = 9_600 bps (< 10_000 bps)
    let crashed_price: i128 = 6_000_000; // $0.60
    oracle.set_price(&admin, &collateral_token, &crashed_price, &1_000);

    let crashed_hf = vault.get_health_factor(&user);
    assert_eq!(crashed_hf, 9_600);
    assert!(crashed_hf < shared::HEALTHY_HF_BPS);
    assert!(engine.is_liquidatable(&user));
    assert!(pool.is_liquidatable(&user));

    // Only the liquidator signs. The nested authorization pays the pool directly.
    use soroban_sdk::{
        testutils::{MockAuth, MockAuthInvoke},
        IntoVal,
    };
    let env = &engine.env;
    let repay = engine.calculate_partial_repayment(&user);
    let asset = pool.get_borrow_asset().unwrap();
    env.mock_auths(&[MockAuth {
        address: &liquidator,
        invoke: &MockAuthInvoke {
            contract: &engine.address,
            fn_name: "liquidate",
            args: (liquidator.clone(), user.clone(), i128::MAX).into_val(env),
            sub_invokes: &[MockAuthInvoke {
                contract: &pool.address,
                fn_name: "repay_for",
                args: (liquidator.clone(), user.clone(), asset.clone(), repay).into_val(env),
                sub_invokes: &[MockAuthInvoke {
                    contract: &asset,
                    fn_name: "transfer",
                    args: (liquidator.clone(), pool.address.clone(), repay).into_val(env),
                    sub_invokes: &[],
                }],
            }],
        },
    }]);
    let result = engine.liquidate(&liquidator, &user, &i128::MAX);

    // 5. Assert debt down
    let remaining_debt = pool.get_user_debt(&user);
    assert!(
        remaining_debt < initial_debt,
        "debt must decrease after liquidation"
    );
    assert_eq!(result.repaid, initial_debt - remaining_debt);

    // 6. Assert liquidator profit / bonus is 8% of repaid value
    let expected_bonus = shared::ceil_div(
        result.repaid * (shared::LIQUIDATION_BONUS_BPS as i128),
        10_000,
    )
    .unwrap();
    assert_eq!(result.bonus, expected_bonus);
    assert_eq!(result.seized, result.repaid + result.bonus);

    // 7. Assert user leftover HF is either 0 (full close) or >= 10_000 (healthy)
    if remaining_debt == 0 {
        // Full close path: remaining debt is cleared
        assert_eq!(remaining_debt, 0);
    } else {
        // Partial liquidation path: remaining position must be healthy
        let leftover_hf = vault.get_health_factor(&user);
        assert!(
            leftover_hf >= shared::HEALTHY_HF_BPS,
            "leftover HF must be >= 10_000 bps, got {leftover_hf}"
        );
    }
}

/// Verifies that the liquidation bonus paid to the liquidator is exactly 8%
/// of the repaid value, and that token balances correctly reflect this transfer.
#[test]
fn test_liquidation_bonus_is_eight_percent_of_repaid_value() {
    let TestSetup {
        vault,
        pool,
        engine,
        admin,
        oracle,
        collateral_token,
        collateral_admin,
        collateral_client,
        borrow_client,
        user,
        liquidator,
        ..
    } = setup();

    // Deposit collateral and borrow
    collateral_admin.mint(&user, &COLLATERAL_DEPOSIT);
    vault.deposit(&user, &collateral_token, &COLLATERAL_DEPOSIT);
    pool.borrow(&user, &pool.get_borrow_asset().unwrap(), &BORROW_AMOUNT);

    // Crash price to trigger liquidation
    let crashed_price: i128 = 6_000_000; // $0.60
    oracle.set_price(&admin, &collateral_token, &crashed_price, &1_000);

    let liquidator_borrow_before = borrow_client.balance(&liquidator);
    let liquidator_collateral_before = collateral_client.balance(&liquidator);
    let pool_borrow_before = borrow_client.balance(&pool.address);

    let result = engine.liquidate(&liquidator, &user, &i128::MAX);

    let liquidator_borrow_after = borrow_client.balance(&liquidator);
    let liquidator_collateral_after = collateral_client.balance(&liquidator);
    let pool_borrow_after = borrow_client.balance(&pool.address);

    // Liquidator paid exactly `result.repaid` of borrow asset
    let borrow_spent = liquidator_borrow_before - liquidator_borrow_after;
    assert_eq!(borrow_spent, result.repaid);
    assert_eq!(pool_borrow_after - pool_borrow_before, result.repaid);

    // Liquidator received collateral tokens
    let collateral_received = liquidator_collateral_after - liquidator_collateral_before;
    assert!(collateral_received > 0);

    // Bonus is strictly 8% of repaid value (LIQUIDATION_BONUS_BPS = 800)
    let expected_bonus = shared::ceil_div(result.repaid * 800, 10_000).unwrap();
    assert_eq!(result.bonus, expected_bonus);
    assert_eq!(result.seized, result.repaid + result.bonus);

    // Bonus percentage is 8% (scaled by 10_000 bps)
    let bonus_bps = (result.bonus * 10_000) / result.repaid;
    assert_eq!(bonus_bps, 800);

    // Converted to quote units, collateral received equals `result.seized`
    let seized_quote_value =
        (collateral_received * crashed_price) / shared::PROTOCOL_QUOTE_PRECISION;
    assert_eq!(seized_quote_value, result.seized);
}

/// Second scenario:
/// Verifies both liquidation execution branches matching the math:
/// 1. `max_repay_amount` below the close-factor cap executes a partial liquidation
///    when the leftover stays healthy. Asserts the partial liquidation path ran.
/// 2. In a deep price crash where a close-factor capped partial repayment would leave
///    the position unhealthy (post-HF < 1.0), the issue 12 fallback triggers and
///    executes a full close. Asserts the full-close path ran.
#[test]
fn test_max_repay_partial_or_full_close_matches_math() {
    let TestSetup {
        env,
        vault,
        pool,
        engine,
        admin,
        oracle,
        collateral_token,
        collateral_admin,
        borrow_admin,
        liquidator,
        ..
    } = setup();

    // -----------------------------------------------------------------------
    // Branch 1: max_repay_amount below close-factor cap -> partial liquidation
    // -----------------------------------------------------------------------
    let user1 = Address::generate(&env);
    collateral_admin.mint(&user1, &COLLATERAL_DEPOSIT);
    vault.deposit(&user1, &collateral_token, &COLLATERAL_DEPOSIT);
    pool.borrow(&user1, &pool.get_borrow_asset().unwrap(), &BORROW_AMOUNT);

    // Price drops to $0.60:
    // Collateral value = $600, debt = $500.
    // Close factor cap is 50% = $250.
    // calculate_partial_repayment returns $250, leaving leftover HF = 10_560 (>= 10_000).
    oracle.set_price(&admin, &collateral_token, &6_000_000, &998);

    // Liquidator specifies max_repay_amount = $150 (below the $250 close-factor cap)
    let max_repay: i128 = 1_500_000_000;
    let res1 = engine.liquidate(&liquidator, &user1, &max_repay);

    // Assert partial liquidation path ran
    assert_eq!(res1.repaid, max_repay);
    let debt1_after = pool.get_user_debt(&user1);
    assert_eq!(debt1_after, BORROW_AMOUNT - max_repay);
    assert!(debt1_after > 0, "partial liquidation leaves positive debt");

    let hf1_after = vault.get_health_factor(&user1);
    assert!(
        hf1_after >= shared::HEALTHY_HF_BPS,
        "leftover HF must remain healthy (>= 10_000), got {hf1_after}"
    );

    // Reset price to initial $1.00 so user2 has full LTV headroom to borrow $500
    oracle.set_price(&admin, &collateral_token, &INITIAL_COLLATERAL_PRICE, &999);

    let user2 = Address::generate(&env);
    collateral_admin.mint(&user2, &COLLATERAL_DEPOSIT);
    vault.deposit(&user2, &collateral_token, &COLLATERAL_DEPOSIT);
    pool.borrow(&user2, &pool.get_borrow_asset().unwrap(), &BORROW_AMOUNT);

    // Reset price temporarily so user2 borrow succeeds
    // Now crash price deeply to $0.55 (5_500_000):
    // Collateral value = $550, debt = $500.
    // Pre-HF = (550 * 0.80) / 500 = 0.88 = 8_800 bps.
    // If capped at 50% ($250):
    // Seized value = 250 * 1.08 = $270.
    // Remaining collateral value = $550 - $270 = $280.
    // Remaining debt = $500 - $250 = $250.
    // Post-HF = (280 * 0.80) / 250 = 0.896 = 8_960 bps (< 10_000 bps!).
    // Because post-HF would be unhealthy, calculate_partial_repayment triggers
    // the issue 12 unsafe leftover fallback and returns the FULL debt ($500).
    oracle.set_price(&admin, &collateral_token, &5_500_000, &1_000);

    let calculated_repay = engine.calculate_partial_repayment(&user2);
    let debt2_before = pool.get_user_debt(&user2);
    assert_eq!(
        calculated_repay, debt2_before,
        "fallback must return full debt when capped repayment cannot restore health"
    );

    // Liquidator liquidates user2
    borrow_admin.mint(&liquidator, &LIQUIDATOR_FUNDS);
    let res2 = engine.liquidate(&liquidator, &user2, &i128::MAX);

    // Assert full close path ran
    assert_eq!(res2.repaid, debt2_before);
    let debt2_after = pool.get_user_debt(&user2);
    assert_eq!(debt2_after, 0, "full close must clear all debt");
}

/// Verifies that a healthy position (HF >= 1.0) cannot be liquidated,
/// end-to-end with real contracts.
#[test]
fn test_healthy_position_cannot_be_liquidated_end_to_end() {
    let TestSetup {
        vault,
        pool,
        engine,
        collateral_token,
        collateral_admin,
        user,
        liquidator,
        ..
    } = setup();

    // Deposit collateral ($1,000) and borrow ($500)
    collateral_admin.mint(&user, &COLLATERAL_DEPOSIT);
    vault.deposit(&user, &collateral_token, &COLLATERAL_DEPOSIT);
    pool.borrow(&user, &pool.get_borrow_asset().unwrap(), &BORROW_AMOUNT);

    // Price remains $1.00 -> HF is 1.60 (16_000 bps >= 10_000 bps)
    assert!(!engine.is_liquidatable(&user));
    assert_eq!(vault.get_health_factor(&user), 16_000);

    // Liquidation must be rejected with NotLiquidatable error
    let res = engine.try_liquidate(&liquidator, &user, &100_000_000);
    assert_eq!(res, Err(Ok(EngineError::NotLiquidatable)));

    // User position and pool debt remain completely untouched
    assert_eq!(pool.get_user_debt(&user), BORROW_AMOUNT);
    assert_eq!(
        vault.get_position_balance(&user, &collateral_token),
        COLLATERAL_DEPOSIT
    );
}

#[test]
fn stale_price_blocks_new_risk_until_refreshed() {
    let t = setup();
    t.collateral_admin.mint(&t.user, &COLLATERAL_DEPOSIT);
    t.vault
        .deposit(&t.user, &t.collateral_token, &COLLATERAL_DEPOSIT);
    t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
    t.env.ledger().set_timestamp(1061);
    assert!(t.engine.try_is_liquidatable(&t.user).is_err());
    assert!(t.pool.try_is_liquidatable(&t.user).is_err());
    assert!(t.pool.try_borrow(&t.user, &t.borrow_token, &1).is_err());
    assert!(t
        .vault
        .try_withdraw(&t.user, &t.collateral_token, &1)
        .is_err());
    assert!(t
        .engine
        .try_liquidate(&t.liquidator, &t.user, &i128::MAX)
        .is_err());
    assert_eq!(
        t.collateral_client.balance(&t.vault.address),
        COLLATERAL_DEPOSIT
    );
    assert_eq!(t.borrow_client.balance(&t.liquidator), LIQUIDATOR_FUNDS);
    t.oracle.set_price(
        &t.admin,
        &t.collateral_token,
        &INITIAL_COLLATERAL_PRICE,
        &1061,
    );
    t.vault.withdraw(&t.user, &t.collateral_token, &1);
}

#[test]
fn failed_final_payment_rolls_back_collateral_movements() {
    let t = setup();
    t.collateral_admin.mint(&t.user, &COLLATERAL_DEPOSIT);
    t.vault
        .deposit(&t.user, &t.collateral_token, &COLLATERAL_DEPOSIT);
    t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &6_000_000, &1000);
    let unfunded = Address::generate(&t.env);
    assert!(t
        .engine
        .try_liquidate(&unfunded, &t.user, &i128::MAX)
        .is_err());
    assert_eq!(t.collateral_client.balance(&unfunded), 0);
    assert_eq!(
        t.collateral_client.balance(&t.vault.address),
        COLLATERAL_DEPOSIT
    );
    assert_eq!(
        t.vault.get_position_balance(&t.user, &t.collateral_token),
        COLLATERAL_DEPOSIT
    );
    assert_eq!(t.pool.get_user_debt(&t.user), BORROW_AMOUNT);
}

#[test]
fn failed_collateral_delivery_rolls_back_entire_fill() {
    let t = setup();
    let blocked_token = t.env.register(BlockedTokenContract, ());
    let blocked_client = BlockedTokenClient::new(&t.env, &blocked_token);
    blocked_client.set_blocked(&t.liquidator);
    blocked_client.mint(&t.user, &COLLATERAL_DEPOSIT);
    t.vault
        .add_supported_asset(&blocked_token, &shared::AssetConfig::default());
    t.oracle
        .set_price(&t.admin, &blocked_token, &INITIAL_COLLATERAL_PRICE, &997);
    t.vault
        .deposit(&t.user, &blocked_token, &COLLATERAL_DEPOSIT);
    t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
    t.oracle
        .set_price(&t.admin, &blocked_token, &6_000_000, &1000);

    assert!(t
        .engine
        .try_liquidate(&t.liquidator, &t.user, &i128::MAX)
        .is_err());
    assert_eq!(blocked_client.balance(&t.liquidator), 0);
    assert_eq!(blocked_client.balance(&t.vault.address), COLLATERAL_DEPOSIT);
    assert_eq!(
        t.vault.get_position_balance(&t.user, &blocked_token),
        COLLATERAL_DEPOSIT
    );
    assert_eq!(t.pool.get_user_debt(&t.user), BORROW_AMOUNT);
    assert_eq!(t.borrow_client.balance(&t.liquidator), LIQUIDATOR_FUNDS);
}

#[test]
fn interest_is_redeemable_pro_rata_by_current_suppliers() {
    let t = setup();
    let second = Address::generate(&t.env);
    t.borrow_admin.mint(&second, &LIQUIDITY_SUPPLY);
    t.pool.supply(&second, &LIQUIDITY_SUPPLY);
    t.collateral_admin.mint(&t.user, &COLLATERAL_DEPOSIT);
    t.vault
        .deposit(&t.user, &t.collateral_token, &COLLATERAL_DEPOSIT);
    t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
    t.env
        .ledger()
        .set_timestamp(1000 + shared::SECONDS_PER_YEAR);
    let interest = BORROW_AMOUNT * 8 / 100;
    t.borrow_admin.mint(&t.user, &interest);
    t.pool.repay(&t.user, &t.borrow_token, &i128::MAX);
    let claim = LIQUIDITY_SUPPLY + interest / 2;
    assert_eq!(t.pool.get_user_supply(&t.lp), claim);
    assert_eq!(t.pool.get_user_supply(&second), claim);

    let late = Address::generate(&t.env);
    t.borrow_admin.mint(&late, &claim);
    t.pool.supply(&late, &claim);
    for supplier in [&t.lp, &second, &late] {
        assert_eq!(t.pool.get_user_supply(supplier), claim);
        t.pool.withdraw_liquidity(supplier, &claim);
        assert_eq!(t.borrow_client.balance(supplier), claim);
    }
    assert_eq!(t.pool.get_total_supply(), 0);
    assert_eq!(t.borrow_client.balance(&t.pool.address), 0);
}

#[test]
fn collateral_shortfall_leaves_collectible_borrower_debt() {
    let t = setup();
    t.collateral_admin.mint(&t.user, &COLLATERAL_DEPOSIT);
    t.vault
        .deposit(&t.user, &t.collateral_token, &COLLATERAL_DEPOSIT);
    t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
    // Exactly 270 quote units cover a payment of 250 plus its 8% bonus.
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &2_700_000, &1000);
    let covered = 250 * shared::PROTOCOL_QUOTE_PRECISION;
    assert_eq!(t.engine.calculate_partial_repayment(&t.user), covered);
    let result = t.engine.liquidate(&t.liquidator, &t.user, &i128::MAX);
    assert_eq!(result.repaid, covered);
    assert_eq!(
        t.collateral_client.balance(&t.liquidator),
        COLLATERAL_DEPOSIT
    );
    assert_eq!(t.pool.get_user_debt(&t.user), BORROW_AMOUNT - covered);
    assert_eq!(t.pool.get_user_supply(&t.lp), LIQUIDITY_SUPPLY);
    t.pool.repay(&t.user, &t.borrow_token, &i128::MAX);
    assert_eq!(t.pool.get_available_liquidity(), LIQUIDITY_SUPPLY);
}

#[test]
fn coarse_collateral_cannot_overpay_a_rounded_seizure() {
    let t = setup();
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &100_000_000, &998);
    t.collateral_admin.mint(&t.user, &(COLLATERAL_DEPOSIT / 10));
    t.vault
        .deposit(&t.user, &t.collateral_token, &(COLLATERAL_DEPOSIT / 10));
    t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &60_000_000, &1000);
    assert!(t.engine.is_liquidatable(&t.user));
    assert_eq!(
        t.engine.try_liquidate(&t.liquidator, &t.user, &1),
        Err(Ok(EngineError::InvalidAmount))
    );
    assert_eq!(t.pool.get_user_debt(&t.user), BORROW_AMOUNT);
    assert_eq!(t.collateral_client.balance(&t.liquidator), 0);
    // A repayment with an exactly representable seizure still settles.
    assert_eq!(
        t.engine
            .liquidate(&t.liquidator, &t.user, &1_500_000_000)
            .repaid,
        1_500_000_000
    );
}

#[test]
fn batch_seizure_uses_the_initial_mixed_position_threshold() {
    let t = setup();
    let low = t
        .env
        .register_stellar_asset_contract_v2(Address::generate(&t.env))
        .address();
    let config = shared::AssetConfig {
        max_ltv_bps: 4900,
        liquidation_threshold_bps: 5000,
        ..Default::default()
    };
    t.vault.add_supported_asset(&low, &config);
    t.oracle
        .set_price(&t.admin, &low, &INITIAL_COLLATERAL_PRICE, &997);
    let unit = shared::PROTOCOL_QUOTE_PRECISION;
    token::StellarAssetClient::new(&t.env, &low).mint(&t.user, &(2000 * unit));
    t.vault.deposit(&t.user, &low, &(2000 * unit));
    t.collateral_admin.mint(&t.user, &(1000 * unit));
    t.vault
        .deposit(&t.user, &t.collateral_token, &(1000 * unit));
    t.pool.borrow(&t.user, &t.borrow_token, &(650 * unit));
    t.oracle.set_price(&t.admin, &low, &(unit / 10), &1000);
    let result = t.engine.liquidate(&t.liquidator, &t.user, &i128::MAX);
    assert_eq!(t.vault.get_position_balance(&t.user, &low), 0);
    assert!(t.collateral_client.balance(&t.liquidator) > 0);
    assert_eq!(t.pool.get_user_debt(&t.user), 650 * unit - result.repaid);
}

#[test]
fn live_debt_blocks_rotation_and_vault_pause_blocks_origination() {
    let t = setup();
    t.collateral_admin.mint(&t.user, &COLLATERAL_DEPOSIT);
    t.vault
        .deposit(&t.user, &t.collateral_token, &COLLATERAL_DEPOSIT);
    t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
    assert!(t
        .vault
        .try_set_lending_pool(&Address::generate(&t.env))
        .is_err());
    assert!(t.pool.try_set_vault(&Address::generate(&t.env)).is_err());
    t.vault.pause_operation(
        &collateral_vault::PauseFlag::Borrow,
        &soroban_sdk::Symbol::new(&t.env, "test"),
    );
    assert!(t.pool.try_borrow(&t.user, &t.borrow_token, &1).is_err());
    t.pool.repay(&t.user, &t.borrow_token, &BORROW_AMOUNT);
    t.vault.set_lending_pool(&Address::generate(&t.env));
    t.vault
        .unpause_operation(&collateral_vault::PauseFlag::Borrow);
    assert!(t.pool.try_borrow(&t.user, &t.borrow_token, &1).is_err());
}

#[test]
fn position_writes_have_bounded_ledger_footprints() {
    fn measure(background: usize) -> [(u32, u32, u32); 2] {
        let t = setup();
        let deposit = |owner: &Address| {
            t.collateral_admin.mint(owner, &1);
            t.vault.deposit(owner, &t.collateral_token, &1);
        };
        for _ in 0..background {
            deposit(&Address::generate(&t.env));
        }
        let footprint = || {
            let cost = t.env.cost_estimate().resources();
            (
                cost.memory_read_entries,
                cost.write_entries,
                cost.write_bytes,
            )
        };
        deposit(&t.user);
        let insertion = footprint();
        deposit(&Address::generate(&t.env));
        t.vault.withdraw(&t.user, &t.collateral_token, &1);
        [insertion, footprint()]
    }
    assert_eq!(measure(3), measure(96));
}

fn sale_position(t: &TestSetup) {
    t.collateral_admin.mint(&t.user, &COLLATERAL_DEPOSIT);
    t.vault
        .deposit(&t.user, &t.collateral_token, &COLLATERAL_DEPOSIT);
    t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &5_500_000, &1000);
}

fn bid_terms(t: &TestSetup, lot: &AuctionLot, amount: i128) -> AuctionBid {
    AuctionBid {
        expected_version: lot.version,
        max_payment: amount,
        min_collateral_out: soroban_sdk::Vec::new(&t.env),
        deadline: lot.expires_at,
    }
}

#[test]
fn auction_partial_then_full_settles_once_and_matches_events() {
    use soroban_sdk::{events::Event, testutils::Events};
    let t = setup();
    sale_position(&t);
    let lot = t.engine.open_auction(&t.user);
    let cash = t.borrow_client.balance(&t.pool.address);
    let debt = t.pool.get_user_debt(&t.user);
    let terms = bid_terms(&t, &lot, 1_000_000_000);
    let first = t.engine.bid_auction(&t.liquidator, &lot.lot_id, &terms);
    let event = t.env.events().all().last().unwrap();
    assert_eq!(t.pool.get_user_debt(&t.user), debt - first.repay_amount);
    assert_eq!(
        t.borrow_client.balance(&t.pool.address),
        cash + first.repay_amount
    );
    assert_eq!(
        t.collateral_client.balance(&t.liquidator),
        first.collateral_out.get(0).unwrap().amount
    );
    let expected = crate::events::SaleSettled {
        borrower: t.user.clone(),
        payer: t.liquidator.clone(),
        route: SaleRoute::Auction,
        lot_id: Some(lot.lot_id),
        collateral: first.collateral_out.clone(),
        repaid: first.repay_amount,
    };
    assert_eq!(event.0, t.engine.address);
    assert_eq!(event.1, expected.topics(&t.env));
    assert_eq!(
        soroban_sdk::vec![&t.env, event.2],
        soroban_sdk::vec![&t.env, expected.data(&t.env)]
    );
    let updated = t.engine.get_auction_lot(&lot.lot_id).unwrap();
    assert_eq!(updated.status, AuctionStatus::Open);
    assert!(updated.version > lot.version);
    assert_eq!(
        updated.basket.get(0).unwrap().amount,
        COLLATERAL_DEPOSIT - first.collateral_out.get(0).unwrap().amount
    );
    assert_eq!(
        t.engine.try_bid_auction(&t.liquidator, &lot.lot_id, &terms),
        Err(Ok(EngineError::StaleLot))
    );
    let second = t.engine.bid_auction(
        &t.liquidator,
        &lot.lot_id,
        &bid_terms(&t, &updated, i128::MAX),
    );
    assert_eq!(
        t.engine.get_sale_status(&lot.lot_id).lot.status,
        AuctionStatus::Filled
    );
    assert_eq!(
        t.pool.get_user_debt(&t.user),
        debt - first.repay_amount - second.repay_amount
    );
    assert_eq!(t.collateral_client.balance(&t.engine.address), 0);
    assert_eq!(t.borrow_client.balance(&t.engine.address), 0);
}

#[test]
fn auction_preview_is_revalidated_after_cure_and_competing_direct_fill() {
    let t = setup();
    sale_position(&t);
    let lot = t.engine.open_auction(&t.user);
    let old = bid_terms(&t, &lot, 100_000_000);
    t.engine.preview_auction_fill(&lot.lot_id, &old.max_payment);
    t.engine.liquidate(&t.liquidator, &t.user, &100_000_000);
    let live = t.engine.get_sale_status(&lot.lot_id).lot;
    assert!(live.version > lot.version);
    assert_eq!(
        live.basket.get(0).unwrap().amount,
        t.vault.get_position_balance(&t.user, &t.collateral_token)
    );
    assert_eq!(
        t.engine.try_bid_auction(&t.liquidator, &lot.lot_id, &old),
        Err(Ok(EngineError::StaleLot))
    );
    t.pool.repay(&t.user, &t.borrow_token, &i128::MAX);
    assert!(t
        .engine
        .try_bid_auction(
            &t.liquidator,
            &lot.lot_id,
            &bid_terms(&t, &live, 100_000_000)
        )
        .is_err());
    // Withdrawing does not depend on an operator closing the stale lot.
    let remaining = t.vault.get_position_balance(&t.user, &t.collateral_token);
    t.vault.withdraw(&t.user, &t.collateral_token, &remaining);
    assert_eq!(t.engine.close_lot(&lot.lot_id).status, AuctionStatus::Cured);
    let closed = t.engine.close_lot(&lot.lot_id);
    assert_eq!(closed, t.engine.close_lot(&lot.lot_id));
}

#[test]
fn expired_zero_bid_lot_preserves_debt_and_direct_purchase_and_retry() {
    let t = setup();
    sale_position(&t);
    let lot = t.engine.open_auction(&t.user);
    t.env.ledger().set_timestamp(lot.expires_at);
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &5_500_000, &lot.expires_at);
    let debt = t.pool.get_user_debt(&t.user);
    let cash = t.borrow_client.balance(&t.pool.address);
    assert_eq!(
        t.engine.get_sale_status(&lot.lot_id).lot.status,
        AuctionStatus::Expired
    );
    assert_eq!(
        t.engine.close_lot(&lot.lot_id).status,
        AuctionStatus::Expired
    );
    assert_eq!(t.pool.get_user_debt(&t.user), debt);
    assert_eq!(t.borrow_client.balance(&t.pool.address), cash);
    t.engine.liquidate(&t.liquidator, &t.user, &100_000_000);
    let fresh = t.engine.open_auction(&t.user);
    assert!(fresh.lot_id > lot.lot_id);
    assert_eq!(
        t.engine.get_sale_status(&lot.lot_id).lot.status,
        AuctionStatus::Expired
    );
    assert!(t.engine.get_sale_status(&lot.lot_id).outstanding_debt > 0);
}

/// Full accounting snapshot used for all rejected sale paths.
fn sale_snapshot(
    t: &TestSetup,
    lot_id: u64,
) -> (
    i128,
    i128,
    i128,
    shared::Position,
    AuctionLot,
    std::vec::Vec<i128>,
) {
    let balances = [
        &t.user,
        &t.liquidator,
        &t.vault.address,
        &t.engine.address,
        &t.pool.address,
        &t.lp,
    ]
    .iter()
    .flat_map(|account| {
        [
            t.collateral_client.balance(account),
            t.borrow_client.balance(account),
        ]
    })
    .collect();
    (
        t.pool.get_user_debt(&t.user),
        t.pool.get_total_supply(),
        t.pool.get_total_borrowed(),
        t.vault.get_position(&t.user),
        t.engine.get_auction_lot(&lot_id).unwrap(),
        balances,
    )
}

#[test]
fn auction_failed_limits_auth_and_funding_leave_all_accounting_unchanged() {
    let t = setup();
    sale_position(&t);
    let lot = t.engine.open_auction(&t.user);
    let before = sale_snapshot(&t, lot.lot_id);
    let mut terms = bid_terms(&t, &lot, 100_000_000);
    terms.deadline = 999;
    assert_eq!(
        t.engine.try_bid_auction(&t.liquidator, &lot.lot_id, &terms),
        Err(Ok(EngineError::TermsExpired))
    );
    terms.deadline = lot.expires_at;
    terms.min_collateral_out.push_back(shared::CollateralAsset {
        asset: t.collateral_token.clone(),
        amount: COLLATERAL_DEPOSIT,
    });
    assert_eq!(
        t.engine.try_bid_auction(&t.liquidator, &lot.lot_id, &terms),
        Err(Ok(EngineError::CollateralLimit))
    );
    terms.min_collateral_out = soroban_sdk::Vec::new(&t.env);
    let unfunded = Address::generate(&t.env);
    assert!(t
        .engine
        .try_bid_auction(&unfunded, &lot.lot_id, &terms)
        .is_err());
    assert_eq!(before, sale_snapshot(&t, lot.lot_id));
    t.env.mock_auths(&[]);
    assert!(t
        .engine
        .try_bid_auction(&t.liquidator, &lot.lot_id, &terms)
        .is_err());
    assert_eq!(before, sale_snapshot(&t, lot.lot_id));
}

#[test]
fn issuer_restrictions_roll_back_direct_and_auction_sales() {
    use soroban_sdk::testutils::IssuerFlags;
    // Exercise missing recipient approval and revoked/frozen custody at each
    // supported transfer destination, with the real Stellar Asset Contract.
    for auction in [false, true] {
        for destination in 0..4 {
            let t = setup();
            let restricted = t
                .env
                .register_stellar_asset_contract_v2(Address::generate(&t.env));
            restricted.issuer().set_flag(IssuerFlags::RequiredFlag);
            restricted.issuer().set_flag(IssuerFlags::RevocableFlag);
            let asset = restricted.address();
            let admin = token::StellarAssetClient::new(&t.env, &asset);
            let client = token::Client::new(&t.env, &asset);
            for account in [&t.user, &t.vault.address, &t.engine.address, &t.liquidator] {
                admin.set_authorized(account, &true);
            }
            t.vault
                .add_supported_asset(&asset, &shared::AssetConfig::default());
            t.oracle
                .set_price(&t.admin, &asset, &INITIAL_COLLATERAL_PRICE, &997);
            admin.mint(&t.user, &COLLATERAL_DEPOSIT);
            t.vault.deposit(&t.user, &asset, &COLLATERAL_DEPOSIT);
            t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
            t.oracle.set_price(&t.admin, &asset, &5_500_000, &1000);
            let lot = t.engine.open_auction(&t.user);
            let terms = bid_terms(&t, &lot, 100_000_000);
            let rejected = match destination {
                0 => t.engine.address.clone(),
                1 => t.liquidator.clone(),
                2 => t.vault.address.clone(),
                _ => Address::generate(&t.env),
            };
            if destination < 3 {
                admin.set_authorized(&rejected, &false);
            }
            let buyer = if destination == 3 {
                t.borrow_admin.mint(&rejected, &LIQUIDATOR_FUNDS);
                rejected.clone()
            } else {
                t.liquidator.clone()
            };
            let before = sale_snapshot(&t, lot.lot_id);
            let collateral = [
                client.balance(&t.vault.address),
                client.balance(&t.engine.address),
                client.balance(&buyer),
            ];
            if auction {
                assert!(t
                    .engine
                    .try_bid_auction(&buyer, &lot.lot_id, &terms)
                    .is_err());
            } else {
                assert!(t
                    .engine
                    .try_liquidate(&buyer, &t.user, &100_000_000)
                    .is_err());
            }
            assert_eq!(before, sale_snapshot(&t, lot.lot_id));
            assert_eq!(
                collateral,
                [
                    client.balance(&t.vault.address),
                    client.balance(&t.engine.address),
                    client.balance(&buyer)
                ]
            );
            admin.set_authorized(&rejected, &true);
            let cash = t.borrow_client.balance(&t.pool.address);
            let paid = if auction {
                t.engine
                    .bid_auction(&buyer, &lot.lot_id, &terms)
                    .repay_amount
            } else {
                t.engine.liquidate(&buyer, &t.user, &100_000_000).repaid
            };
            assert_eq!(t.borrow_client.balance(&t.pool.address), cash + paid);
            assert_eq!(t.pool.get_user_debt(&t.user), BORROW_AMOUNT - paid);
            assert!(client.balance(&buyer) > 0);
            assert_eq!(client.balance(&t.engine.address), 0);
        }
    }
}

#[test]
fn mixed_basket_last_delivery_and_final_payment_rejections_are_atomic() {
    use soroban_sdk::testutils::{Events, IssuerFlags};
    for auction in [false, true] {
        for reject_payment in [false, true] {
            let t = setup();
            let restricted = t
                .env
                .register_stellar_asset_contract_v2(Address::generate(&t.env));
            restricted.issuer().set_flag(IssuerFlags::RevocableFlag);
            let second = restricted.address();
            let admin = token::StellarAssetClient::new(&t.env, &second);
            let client = token::Client::new(&t.env, &second);
            t.vault
                .add_supported_asset(&second, &shared::AssetConfig::default());
            t.oracle
                .set_price(&t.admin, &second, &INITIAL_COLLATERAL_PRICE, &997);
            // Largest balance is first; filling $200 necessarily reaches the second leg.
            t.collateral_admin.mint(&t.user, &6_000_000_000);
            admin.mint(&t.user, &4_000_000_000);
            t.vault
                .deposit(&t.user, &t.collateral_token, &6_000_000_000);
            t.vault.deposit(&t.user, &second, &4_000_000_000);
            t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
            t.oracle
                .set_price(&t.admin, &t.collateral_token, &2_000_000, &1000);
            t.oracle.set_price(&t.admin, &second, &8_000_000, &1000);
            let lot = t.engine.open_auction(&t.user);
            let terms = bid_terms(&t, &lot, 2_000_000_000);
            let quote = t
                .engine
                .preview_auction_fill(&lot.lot_id, &terms.max_payment);
            assert_eq!(quote.collateral_out.len(), 2);
            assert_eq!(quote.collateral_out.get(1).unwrap().asset, second);
            if reject_payment {
                // Freeze the funded payer's USDC after quoting; both collateral
                // deliveries execute before repayment rejects the transfer.
                t.borrow_admin.set_authorized(&t.liquidator, &false);
            } else {
                admin.set_authorized(&t.liquidator, &false);
            }
            let before = sale_snapshot(&t, lot.lot_id);
            let balances = [
                client.balance(&t.vault.address),
                client.balance(&t.engine.address),
                client.balance(&t.liquidator),
            ];
            if auction {
                assert!(t
                    .engine
                    .try_bid_auction(&t.liquidator, &lot.lot_id, &terms)
                    .is_err());
            } else {
                assert!(t
                    .engine
                    .try_liquidate(&t.liquidator, &t.user, &terms.max_payment)
                    .is_err());
            }
            // Successful contract events from earlier nested legs are rolled back too.
            assert!(t.env.events().all().is_empty());
            assert_eq!(before, sale_snapshot(&t, lot.lot_id));
            assert_eq!(
                balances,
                [
                    client.balance(&t.vault.address),
                    client.balance(&t.engine.address),
                    client.balance(&t.liquidator)
                ]
            );
            if reject_payment {
                t.borrow_admin.set_authorized(&t.liquidator, &true);
            } else {
                admin.set_authorized(&t.liquidator, &true);
            }
            if auction {
                t.engine.bid_auction(&t.liquidator, &lot.lot_id, &terms);
            } else {
                t.engine
                    .liquidate(&t.liquidator, &t.user, &terms.max_payment);
            }
            assert!(client.balance(&t.liquidator) > 0);
            assert!(t.collateral_client.balance(&t.liquidator) > 0);
            assert_eq!(client.balance(&t.engine.address), 0);
        }
    }
}

#[test]
fn auction_live_price_and_debt_changes_honor_buyer_limits_and_dust() {
    let t = setup();
    sale_position(&t);
    let lot = t.engine.open_auction(&t.user);
    let mut terms = bid_terms(&t, &lot, 100_000_000);
    terms.min_collateral_out = t
        .engine
        .preview_auction_fill(&lot.lot_id, &terms.max_payment)
        .collateral_out;
    t.env.ledger().set_timestamp(1001);
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &5_600_000, &1001);
    let before = sale_snapshot(&t, lot.lot_id);
    assert_eq!(
        t.engine.try_bid_auction(&t.liquidator, &lot.lot_id, &terms),
        Err(Ok(EngineError::CollateralLimit))
    );
    assert_eq!(before, sale_snapshot(&t, lot.lot_id));
    let debt = t.pool.get_user_debt(&t.user);
    terms.max_payment = debt - 1;
    terms.min_collateral_out = soroban_sdk::Vec::new(&t.env);
    assert!(t
        .engine
        .try_bid_auction(&t.liquidator, &lot.lot_id, &terms)
        .is_err());
    assert_eq!(before, sale_snapshot(&t, lot.lot_id));
}

#[test]
fn exhausted_lot_keeps_unpaid_debt_visible() {
    let t = setup();
    sale_position(&t);
    let lot = t.engine.open_auction(&t.user);
    // Price collapse makes the offered collateral insufficient for its target.
    t.env.ledger().set_timestamp(2800);
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &1_000_000, &2800);
    let filled = t
        .engine
        .bid_auction(&t.liquidator, &lot.lot_id, &bid_terms(&t, &lot, i128::MAX));
    assert!(filled.repay_amount < BORROW_AMOUNT);
    let state = t.engine.get_sale_status(&lot.lot_id);
    assert_eq!(state.lot.status, AuctionStatus::Exhausted);
    assert!(state.outstanding_debt > 0);
    assert_eq!(
        t.vault.get_position_balance(&t.user, &t.collateral_token),
        0
    );
    assert_eq!(
        t.engine.close_lot(&lot.lot_id).status,
        AuctionStatus::Exhausted
    );
}

// ---------------------------------------------------------------------------
// Swap settlement tests (issue #899)
// ---------------------------------------------------------------------------

/// A minimal mock Soroswap router for testing.
///
/// Accepts `amount_in` of `path[0]` from the invoking contract (via
/// `transfer_from` using the allowance set by `swap.rs`) and delivers
/// `amount_in * rate` of `path[1]` from its own pre-funded balance to `to`.
///
/// Panics when paused — used to trigger a mid-basket failure.
#[contracttype]
enum RouterKey {
    Rate(Address),
    Paused,
}

#[contract]
struct MockRouterContract;

#[contractimpl]
impl MockRouterContract {
    /// Set the exchange rate: 1 base unit of `asset_in` → `rate` base units of output.
    pub fn set_rate(env: Env, asset_in: Address, rate: i128) {
        env.storage()
            .persistent()
            .set(&RouterKey::Rate(asset_in), &rate);
    }

    /// Block all swaps to simulate a router failure.
    pub fn set_paused(env: Env, paused: bool) {
        env.storage().persistent().set(&RouterKey::Paused, &paused);
    }

    /// Minimal `swap_exact_tokens_for_tokens` with Soroswap v2 signature.
    ///
    /// Pulls `amount_in` of `path[0]` from the calling contract (the engine)
    /// via its pre-set token allowance, then transfers `amount_in * rate` of
    /// `path[1]` to `to` from the router's own balance.
    pub fn swap_exact_tokens_for_tokens(
        env: Env,
        amount_in: i128,
        amount_out_min: i128,
        path: soroban_sdk::Vec<Address>,
        to: Address,
        _deadline: u64,
    ) -> soroban_sdk::Vec<i128> {
        let paused: bool = env
            .storage()
            .persistent()
            .get(&RouterKey::Paused)
            .unwrap_or(false);
        if paused {
            panic!("router paused");
        }

        let asset_in = path.get(0).expect("path[0] missing");
        let asset_out = path.get(1).expect("path[1] missing");

        let rate: i128 = env
            .storage()
            .persistent()
            .get(&RouterKey::Rate(asset_in.clone()))
            .expect("no rate configured for asset");

        let amount_out = amount_in * rate;
        assert!(amount_out >= amount_out_min, "slippage exceeded");

        let router = env.current_contract_address();

        // Pull collateral from `to` (the engine, which is also the caller) using
        // its pre-set allowance.  In `swap.rs`, `to = engine`, and the engine
        // approved `router` for `item.amount` of collateral before the call.
        token::Client::new(&env, &asset_in).transfer_from(&router, &to, &router, &amount_in);

        // Pay out borrow-asset from the router's own balance.
        token::Client::new(&env, &asset_out).transfer(&router, &to, &amount_out);

        let mut amounts = soroban_sdk::Vec::new(&env);
        amounts.push_back(amount_in);
        amounts.push_back(amount_out);
        amounts
    }
}

#[soroban_sdk::contractclient(name = "MockRouterClient")]
#[allow(dead_code)]
trait MockRouter {
    fn set_rate(env: Env, asset_in: Address, rate: i128);
    fn set_paused(env: Env, paused: bool);
    fn swap_exact_tokens_for_tokens(
        env: Env,
        amount_in: i128,
        amount_out_min: i128,
        path: soroban_sdk::Vec<Address>,
        to: Address,
        deadline: u64,
    ) -> soroban_sdk::Vec<i128>;
}

/// Build a liquidatable position, deploy and wire the mock router.
///
/// Exchange rate: 1:1 (1 collateral base unit → 1 borrow-asset base unit).
/// The router is funded with enough borrow-asset to satisfy any fill amount.
fn setup_swap_scenario(t: &TestSetup, crashed_price: i128) -> MockRouterClient<'static> {
    t.collateral_admin.mint(&t.user, &COLLATERAL_DEPOSIT);
    t.vault
        .deposit(&t.user, &t.collateral_token, &COLLATERAL_DEPOSIT);
    t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &crashed_price, &1000);

    let router_id = t.env.register(MockRouterContract, ());
    let router = MockRouterClient::new(&t.env, &router_id);

    // 1:1 rate — each seized collateral base unit yields one borrow-asset base unit.
    router.set_rate(&t.collateral_token, &1_i128);
    t.borrow_admin.mint(&router_id, &LIQUIDITY_SUPPLY);
    t.engine.set_swap_router(&router_id);
    assert_eq!(t.engine.get_swap_router(), Some(router_id.clone()));

    router
}

/// A successful swap-based fill must:
///  - reduce the borrower's debt by exactly `result.repaid`,
///  - increase the pool's balance by exactly `result.repaid`,
///  - forward the surplus (`net_usdc − repay`) to the liquidator,
///  - leave no raw collateral with the liquidator,
///  - leave the engine with zero residual balance,
///  - report an 8% bonus on the repaid amount.
#[test]
fn swap_settlement_reconciles_repay_and_surplus() {
    let t = setup();
    let _router = setup_swap_scenario(&t, 6_000_000);

    let debt_before = t.pool.get_user_debt(&t.user);
    let liquidator_borrow_before = t.borrow_client.balance(&t.liquidator);
    let pool_before = t.borrow_client.balance(&t.pool.address);

    let deadline = t.env.ledger().timestamp() + 3600;
    let result = t
        .engine
        .liquidate_via_swap(&t.liquidator, &t.user, &i128::MAX, &deadline);

    // Debt delta.
    let debt_after = t.pool.get_user_debt(&t.user);
    assert_eq!(debt_before - debt_after, result.repaid, "debt delta");

    // Pool received exactly repaid.
    assert_eq!(
        t.borrow_client.balance(&t.pool.address) - pool_before,
        result.repaid,
        "pool USDC delta"
    );

    // Liquidator received the surplus and no raw collateral.
    assert_eq!(
        t.borrow_client.balance(&t.liquidator) - liquidator_borrow_before,
        result.swap_surplus,
        "liquidator surplus"
    );
    assert_eq!(
        t.collateral_client.balance(&t.liquidator),
        0,
        "no raw collateral to liquidator"
    );

    // Engine holds no residual.
    assert_eq!(t.borrow_client.balance(&t.engine.address), 0);
    assert_eq!(t.collateral_client.balance(&t.engine.address), 0);

    // 8% bonus.
    let expected_bonus = shared::ceil_div(
        result.repaid * shared::LIQUIDATION_BONUS_BPS as i128,
        10_000,
    )
    .unwrap();
    assert_eq!(result.bonus, expected_bonus);
}

/// A router failure on a later basket leg must roll back all earlier
/// collateral transfers.  After the failed swap, the direct fill path must
/// still work and settle the same debt.
#[test]
fn swap_later_leg_failure_rolls_back_and_preserves_direct_fill() {
    use soroban_sdk::testutils::Events;

    let t = setup();

    // Build a two-asset position.
    let second_contract = t
        .env
        .register_stellar_asset_contract_v2(Address::generate(&t.env));
    let second = second_contract.address();
    let second_admin = token::StellarAssetClient::new(&t.env, &second);
    let second_client = token::Client::new(&t.env, &second);
    t.vault
        .add_supported_asset(&second, &shared::AssetConfig::default());
    t.oracle
        .set_price(&t.admin, &second, &INITIAL_COLLATERAL_PRICE, &997);

    // `second` is the largest balance → first basket leg.
    t.collateral_admin.mint(&t.user, &4_000_000_000);
    second_admin.mint(&t.user, &6_000_000_000);
    t.vault
        .deposit(&t.user, &t.collateral_token, &4_000_000_000);
    t.vault.deposit(&t.user, &second, &6_000_000_000);
    t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);

    let crashed_price: i128 = 5_500_000;
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &crashed_price, &1000);
    t.oracle.set_price(&t.admin, &second, &crashed_price, &1000);

    // Deploy router with a rate for `second` only; no rate for `collateral_token`
    // → second leg panics and the whole call reverts.
    let router_id = t.env.register(MockRouterContract, ());
    let router = MockRouterClient::new(&t.env, &router_id);
    router.set_rate(&second, &1_i128);
    t.borrow_admin.mint(&router_id, &LIQUIDITY_SUPPLY);
    t.engine.set_swap_router(&router_id);

    let user_col = t.vault.get_position_balance(&t.user, &t.collateral_token);
    let user_sec = t.vault.get_position_balance(&t.user, &second);
    let debt_before = t.pool.get_user_debt(&t.user);
    let pool_before = t.borrow_client.balance(&t.pool.address);

    let deadline = t.env.ledger().timestamp() + 3600;
    assert!(
        t.engine
            .try_liquidate_via_swap(&t.liquidator, &t.user, &i128::MAX, &deadline)
            .is_err(),
        "swap with unsupported leg must fail"
    );

    // No events on a failed transaction.
    assert!(t.env.events().all().is_empty(), "no events on failed swap");

    // All accounting unchanged.
    assert_eq!(
        t.vault.get_position_balance(&t.user, &t.collateral_token),
        user_col
    );
    assert_eq!(t.vault.get_position_balance(&t.user, &second), user_sec);
    assert_eq!(t.pool.get_user_debt(&t.user), debt_before);
    assert_eq!(t.borrow_client.balance(&t.pool.address), pool_before);
    assert_eq!(t.collateral_client.balance(&t.engine.address), 0);
    assert_eq!(second_client.balance(&t.engine.address), 0);
    assert_eq!(t.borrow_client.balance(&t.engine.address), 0);

    // Direct fill succeeds.
    let direct = t.engine.liquidate(&t.liquidator, &t.user, &i128::MAX);
    assert!(direct.repaid > 0);
    assert_eq!(t.pool.get_user_debt(&t.user), debt_before - direct.repaid);
}

/// `liquidate_via_swap` must return `Err(NotInitialized)` when no router is
/// configured.  The direct fill path must remain available.
#[test]
fn swap_settlement_requires_configured_router() {
    let t = setup();
    t.collateral_admin.mint(&t.user, &COLLATERAL_DEPOSIT);
    t.vault
        .deposit(&t.user, &t.collateral_token, &COLLATERAL_DEPOSIT);
    t.pool.borrow(&t.user, &t.borrow_token, &BORROW_AMOUNT);
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &6_000_000, &1000);

    assert_eq!(t.engine.get_swap_router(), None);

    let deadline = t.env.ledger().timestamp() + 3600;
    assert_eq!(
        t.engine
            .try_liquidate_via_swap(&t.liquidator, &t.user, &i128::MAX, &deadline),
        Err(Ok(EngineError::NotInitialized)),
        "must reject when no router configured"
    );

    assert_eq!(t.pool.get_user_debt(&t.user), BORROW_AMOUNT);
    assert_eq!(
        t.vault.get_position_balance(&t.user, &t.collateral_token),
        COLLATERAL_DEPOSIT
    );

    let direct = t.engine.liquidate(&t.liquidator, &t.user, &i128::MAX);
    assert!(direct.repaid > 0);
}

/// An open auction lot must be reconciled when a swap fill clears the debt.
#[test]
fn swap_settlement_reconciles_open_auction_lot() {
    let t = setup();
    let _router = setup_swap_scenario(&t, 5_500_000);

    let lot = t.engine.open_auction(&t.user);
    assert_eq!(lot.status, AuctionStatus::Open);

    let debt_before = t.pool.get_user_debt(&t.user);
    let deadline = t.env.ledger().timestamp() + 3600;
    let result = t
        .engine
        .liquidate_via_swap(&t.liquidator, &t.user, &i128::MAX, &deadline);

    assert!(result.repaid > 0);

    if result.repaid == debt_before {
        let updated = t.engine.get_auction_lot(&lot.lot_id).unwrap();
        assert_ne!(
            updated.status,
            AuctionStatus::Open,
            "lot reconciled after full swap fill"
        );
    }

    assert_eq!(t.borrow_client.balance(&t.engine.address), 0);
    assert_eq!(t.collateral_client.balance(&t.engine.address), 0);
}

// Each route starts with 5,000 supplied and 500 principal borrowed. A one-year
// accrual adds 40 interest to the borrower's debt, but no lender claim until paid.
fn accrue_lender_recovery_interest(t: &TestSetup, price: i128) {
    let now = 1_000 + shared::SECONDS_PER_YEAR;
    t.env.ledger().set_timestamp(now);
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &price, &now);
    let debt = t.pool.get_debt(&t.user);
    assert_eq!(debt.principal, BORROW_AMOUNT);
    assert_eq!(debt.accrued_interest, BORROW_AMOUNT * 8 / 100);
    assert_eq!(t.pool.get_user_supply(&t.lp), LIQUIDITY_SUPPLY);
    assert_eq!(
        t.pool.get_available_liquidity(),
        LIQUIDITY_SUPPLY - BORROW_AMOUNT
    );
}

fn assert_lender_recovery_and_withdraw(t: &TestSetup, payment: i128) {
    let accrued = BORROW_AMOUNT * 8 / 100;
    let interest_paid = payment.min(accrued);
    let principal_paid = payment - interest_paid;
    let remaining_principal = BORROW_AMOUNT - principal_paid;
    let expected_claim = LIQUIDITY_SUPPLY + interest_paid;
    let expected_cash = LIQUIDITY_SUPPLY - BORROW_AMOUNT + payment;

    assert_eq!(t.borrow_client.balance(&t.pool.address), expected_cash);
    assert_eq!(t.pool.get_available_liquidity(), expected_cash);
    assert_eq!(t.pool.get_total_borrowed(), remaining_principal);
    assert_eq!(t.pool.get_user_supply(&t.lp), expected_claim);
    let total_interest = shared::accrue_linear_interest(
        BORROW_AMOUNT,
        shared::V1_BORROW_APR_BPS,
        t.env.ledger().timestamp() - 1_000,
    )
    .unwrap();
    assert_eq!(
        t.pool.get_user_debt(&t.user),
        BORROW_AMOUNT + total_interest - payment
    );
    assert!(t
        .pool
        .try_withdraw_liquidity(&t.lp, &(expected_cash + 1))
        .is_err());

    t.pool.withdraw_liquidity(&t.lp, &expected_cash);
    assert_eq!(t.borrow_client.balance(&t.lp), expected_cash);
    assert_eq!(t.borrow_client.balance(&t.pool.address), 0);
    assert_eq!(t.pool.get_available_liquidity(), 0);
    assert_eq!(t.pool.get_user_supply(&t.lp), remaining_principal);
    assert_eq!(t.pool.get_total_borrowed(), remaining_principal);
    assert!(t.pool.try_withdraw_liquidity(&t.lp, &1).is_err());
}

#[test]
fn direct_sale_reconciles_partial_recovery_and_lender_withdrawal() {
    let t = setup();
    sale_position(&t);
    accrue_lender_recovery_interest(&t, 3_000_000);
    let result = t.engine.liquidate(&t.liquidator, &t.user, &i128::MAX);
    assert!(result.repaid > 0 && result.repaid < BORROW_AMOUNT);
    assert_lender_recovery_and_withdraw(&t, result.repaid);
}

#[test]
fn auction_sale_reconciles_partial_recovery_and_lender_withdrawal() {
    let t = setup();
    sale_position(&t);
    accrue_lender_recovery_interest(&t, 5_500_000);
    let lot = t.engine.open_auction(&t.user);
    let quote = t.engine.bid_auction(
        &t.liquidator,
        &lot.lot_id,
        &bid_terms(&t, &lot, 1_000_000_000),
    );
    assert!(quote.repay_amount > 0 && quote.repay_amount < BORROW_AMOUNT);
    assert_lender_recovery_and_withdraw(&t, quote.repay_amount);
}

#[test]
fn swap_sale_reconciles_partial_recovery_and_lender_withdrawal() {
    let t = setup();
    let _router = setup_swap_scenario(&t, 6_000_000);
    accrue_lender_recovery_interest(&t, 6_000_000);
    let result = t.engine.liquidate_via_swap(
        &t.liquidator,
        &t.user,
        &200_000_000,
        &(t.env.ledger().timestamp() + 3_600),
    );
    assert!(result.repaid > 0 && result.repaid < BORROW_AMOUNT);
    assert_lender_recovery_and_withdraw(&t, result.repaid);
}

#[test]
fn expired_unfilled_auction_adds_no_withdrawable_usdc() {
    let t = setup();
    sale_position(&t);
    accrue_lender_recovery_interest(&t, 5_500_000);
    let lot = t.engine.open_auction(&t.user);
    t.env.ledger().set_timestamp(lot.expires_at);
    t.oracle
        .set_price(&t.admin, &t.collateral_token, &5_500_000, &lot.expires_at);
    assert_eq!(
        t.engine.close_lot(&lot.lot_id).status,
        AuctionStatus::Expired
    );
    assert_lender_recovery_and_withdraw(&t, 0);
}
