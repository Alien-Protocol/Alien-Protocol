#![cfg(test)]

use collateral_vault::{VaultContract, VaultContractClient};
use lending_pool::{PoolContract, PoolContractClient};
use oracle_adapter::{OracleContract, OracleContractClient};
use soroban_sdk::testutils::storage::Persistent as _;
use soroban_sdk::testutils::{Address as _, Ledger};
use soroban_sdk::{token, Address, Env};

use crate::auction::{
    DEFAULT_AUCTION_DURATION_SECS, DEFAULT_EXECUTOR_REWARD_BPS, DEFAULT_MAX_DISCOUNT_BPS,
    DEFAULT_PRICE_FLOOR_BPS, DEFAULT_START_PRICE_BPS,
};
use crate::errors::EngineError;
use crate::storage::{AUCTION_TTL_EXTEND_LEDGERS, AUCTION_TTL_THRESHOLD_LEDGERS};
use crate::types::{AuctionStatus, DataKey};
use crate::{AuctionBid, AuctionParams, LiquidationContract, LiquidationContractClient};

const INTEREST_RATE_BPS: u32 = 800;
const INITIAL_COLLATERAL_PRICE: i128 = 10_000_000; // $1.00
const CRASHED_COLLATERAL_PRICE: i128 = 6_000_000; // $0.60
const COLLATERAL_DEPOSIT: i128 = 10_000_000_000; // 1,000 tokens
const LIQUIDITY_SUPPLY: i128 = 50_000_000_000; // $5,000
const BORROW_AMOUNT: i128 = 5_000_000_000; // $500

struct AuctionTestSetup {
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
}

fn setup_position(liquidatable: bool) -> AuctionTestSetup {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000);
    env.ledger().set_sequence_number(100);

    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let lp = Address::generate(&env);

    let oracle_id = env.register(OracleContract, (&admin,));
    let oracle = OracleContractClient::new(&env, &oracle_id);
    oracle.initialize(&admin, &3_600, &soroban_sdk::Map::new(&env));

    let vault_id = env.register(VaultContract, (&admin,));
    let vault = VaultContractClient::new(&env, &vault_id);

    let pool_id = env.register(PoolContract, (&admin,));
    let pool = PoolContractClient::new(&env, &pool_id);

    let engine_id = env.register(LiquidationContract, (&admin,));
    let engine = LiquidationContractClient::new(&env, &engine_id);

    let collateral_token = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();
    let collateral_admin = token::StellarAssetClient::new(&env, &collateral_token);
    let collateral_client = token::Client::new(&env, &collateral_token);

    let borrow_token = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();
    let borrow_admin = token::StellarAssetClient::new(&env, &borrow_token);
    let borrow_client = token::Client::new(&env, &borrow_token);

    vault.initialize(&admin, &pool_id, &oracle_id, &engine_id);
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

    borrow_admin.mint(&lp, &LIQUIDITY_SUPPLY);
    pool.supply(&lp, &LIQUIDITY_SUPPLY);

    collateral_admin.mint(&user, &COLLATERAL_DEPOSIT);
    vault.deposit(&user, &collateral_token, &COLLATERAL_DEPOSIT);
    pool.borrow(&user, &borrow_token, &BORROW_AMOUNT);

    if liquidatable {
        oracle.set_price(&admin, &collateral_token, &CRASHED_COLLATERAL_PRICE, &1_000);
        assert!(engine.is_liquidatable(&user));
    } else {
        assert!(!engine.is_liquidatable(&user));
    }

    AuctionTestSetup {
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
    }
}

fn add_second_collateral(s: &AuctionTestSetup) -> Address {
    let asset = s
        .env
        .register_stellar_asset_contract_v2(Address::generate(&s.env))
        .address();
    s.vault
        .add_supported_asset(&asset, &shared::AssetConfig::default());
    s.oracle
        .set_price(&s.admin, &asset, &CRASHED_COLLATERAL_PRICE, &1_000);
    let amount = 100_000_000; // 10 tokens at $0.60
    token::StellarAssetClient::new(&s.env, &asset).mint(&s.user, &amount);
    s.vault.deposit(&s.user, &asset, &amount);
    asset
}

#[test]
fn test_open_auction_combines_asset_bounds_and_snapshots_terms() {
    let s = setup_position(true);
    let second = add_second_collateral(&s);
    let mut first_policy = s.engine.get_sale_policy(&s.collateral_token);
    first_policy.auction = AuctionParams {
        duration_secs: 7_200,
        start_price_bps: 10_200,
        price_floor_bps: 7_000,
        max_discount_bps: 3_000,
        executor_reward_bps: 200,
    };
    s.engine.set_sale_policy(&s.collateral_token, &first_policy);
    let mut second_policy = s.engine.get_sale_policy(&second);
    second_policy.auction = AuctionParams {
        duration_secs: 1_800,
        start_price_bps: 10_500,
        price_floor_bps: 9_000,
        max_discount_bps: 1_000,
        executor_reward_bps: 100,
    };
    s.engine.set_sale_policy(&second, &second_policy);

    let lot = s.engine.open_auction(&s.user);
    assert_eq!(lot.basket.len(), 2);
    assert_eq!(
        lot.params,
        AuctionParams {
            duration_secs: 7_200,
            start_price_bps: 10_500,
            price_floor_bps: 9_000,
            max_discount_bps: 1_000,
            executor_reward_bps: 100,
        }
    );
    assert_eq!(lot.expires_at, lot.started_at + 7_200);

    second_policy.auction.price_floor_bps = 9_500;
    second_policy.auction.max_discount_bps = 500;
    s.engine.set_sale_policy(&second, &second_policy);
    assert_eq!(s.engine.get_auction_lot(&lot.lot_id), Some(lot.clone()));
    assert_eq!(s.engine.get_auction_price_bps(&lot.lot_id), 10_500);

    s.env.ledger().set_timestamp(lot.expires_at);
    for asset in [&s.collateral_token, &second] {
        s.oracle
            .set_price(&s.admin, asset, &CRASHED_COLLATERAL_PRICE, &lot.expires_at);
    }
    let next = s.engine.open_auction(&s.user);
    assert_eq!(next.params.price_floor_bps, 9_500);
    assert_eq!(next.params.max_discount_bps, 500);
}

#[test]
fn test_live_auction_policy_rejects_old_basket_minimum_and_can_reenable() {
    let s = setup_position(true);
    let second = add_second_collateral(&s);
    let max_payment = 10_000_000;
    let lot = s.engine.open_auction(&s.user);
    let quote = s.engine.preview_auction_fill(&lot.lot_id, &max_payment);
    assert_eq!(
        quote.collateral_out.get(0).unwrap().asset,
        s.collateral_token
    );
    let buyer = Address::generate(&s.env);
    s.borrow_admin.mint(&buyer, &max_payment);
    let terms = AuctionBid {
        expected_version: lot.version,
        max_payment,
        min_collateral_out: quote.collateral_out.clone(),
        deadline: lot.expires_at - 1,
    };

    let first_policy = s.engine.get_sale_policy(&s.collateral_token);
    let disabled = crate::SalePolicy {
        auction_enabled: false,
        ..first_policy.clone()
    };
    s.engine.set_sale_policy(&s.collateral_token, &disabled);
    let updated_quote = s.engine.preview_auction_fill(&lot.lot_id, &max_payment);
    assert_eq!(updated_quote.collateral_out.get(0).unwrap().asset, second);
    assert_eq!(
        s.engine.try_bid_auction(&buyer, &lot.lot_id, &terms),
        Err(Ok(EngineError::CollateralLimit)),
    );
    s.engine.set_sale_policy(&second, &disabled);
    assert_eq!(
        s.engine.try_preview_auction_fill(&lot.lot_id, &max_payment),
        Err(Ok(EngineError::SaleRouteDisabled)),
    );
    assert_eq!(
        s.engine.try_bid_auction(&buyer, &lot.lot_id, &terms),
        Err(Ok(EngineError::SaleRouteDisabled)),
    );
    assert_eq!(s.engine.get_auction_lot(&lot.lot_id), Some(lot.clone()));
    assert_eq!(s.borrow_client.balance(&buyer), max_payment);
    assert_eq!(s.pool.get_user_debt(&s.user), BORROW_AMOUNT);

    s.engine.set_sale_policy(&s.collateral_token, &first_policy);
    assert_eq!(s.engine.bid_auction(&buyer, &lot.lot_id, &terms), quote);
}

#[test]
fn test_disabled_routes_exclude_collateral_and_legacy_direct_still_settles() {
    let s = setup_position(true);
    let buyer = Address::generate(&s.env);
    let payment = 10_000_000;
    s.borrow_admin.mint(&buyer, &(payment * 2));
    let legacy = s.engine.liquidate(&buyer, &s.user, &payment);
    assert_eq!(legacy.repaid, payment);

    let disabled = crate::SalePolicy {
        direct_enabled: false,
        auction_enabled: false,
        auction: crate::auction::default_auction_params(),
        soroswap_router: None,
    };
    s.engine.set_sale_policy(&s.collateral_token, &disabled);
    assert_eq!(
        s.engine.try_liquidate(&buyer, &s.user, &payment),
        Err(Ok(EngineError::SaleRouteDisabled)),
    );
    assert_eq!(
        s.engine.try_open_auction(&s.user),
        Err(Ok(EngineError::SaleRouteDisabled)),
    );

    let second = add_second_collateral(&s);
    let lot = s.engine.open_auction(&s.user);
    assert_eq!(lot.basket.len(), 1);
    assert_eq!(lot.basket.get(0).unwrap().asset, second);
    let first_balance = s.collateral_client.balance(&buyer);
    let settled = s.engine.liquidate(&buyer, &s.user, &payment);
    assert_eq!(settled.repaid, payment);
    assert_eq!(s.collateral_client.balance(&buyer), first_balance);
    assert_eq!(
        token::Client::new(&s.env, &second).balance(&buyer),
        18_000_000
    );
}

#[test]
fn test_open_auction_rejects_healthy_position() {
    let s = setup_position(false);
    let err = s.engine.try_open_auction(&s.user).unwrap_err().unwrap();
    assert_eq!(err, EngineError::NotLiquidatable);
    assert_eq!(s.engine.get_active_auction(&s.user), None);
    assert_eq!(s.engine.get_auction_lot(&1), None);
}

#[test]
fn test_open_auction_persists_lot_and_moves_no_funds() {
    let s = setup_position(true);

    let debt_before = s.pool.get_user_debt(&s.user);
    let lp_balance_before = s.borrow_client.balance(&s.lp);
    let pool_balance_before = s.borrow_client.balance(&s.pool.address);
    let user_borrow_before = s.borrow_client.balance(&s.user);
    let vault_collat_before = s.collateral_client.balance(&s.vault.address);
    let engine_collat_before = s.collateral_client.balance(&s.engine.address);
    let engine_borrow_before = s.borrow_client.balance(&s.engine.address);
    let expected_repay = s.engine.calculate_partial_repayment(&s.user);

    let lot = s.engine.open_auction(&s.user);
    assert_eq!(lot.lot_id, 1);
    assert_eq!(lot.version, 1);
    assert_eq!(lot.borrower, s.user);
    assert_eq!(lot.basket.len(), 1);
    assert_eq!(lot.basket.get(0).unwrap().asset, s.collateral_token);
    assert_eq!(lot.basket.get(0).unwrap().amount, COLLATERAL_DEPOSIT);
    assert_eq!(lot.remaining_repay, expected_repay);
    assert_eq!(lot.started_at, 1_000);
    assert_eq!(lot.expires_at, 1_000 + DEFAULT_AUCTION_DURATION_SECS);
    assert_eq!(lot.status, AuctionStatus::Open);
    assert_eq!(lot.params.duration_secs, DEFAULT_AUCTION_DURATION_SECS);
    assert_eq!(lot.params.start_price_bps, DEFAULT_START_PRICE_BPS);
    assert_eq!(lot.params.price_floor_bps, DEFAULT_PRICE_FLOOR_BPS);
    assert_eq!(lot.params.max_discount_bps, DEFAULT_MAX_DISCOUNT_BPS);
    assert_eq!(lot.params.executor_reward_bps, DEFAULT_EXECUTOR_REWARD_BPS);

    // Lookup by stable lot_id and active borrower lookup both return the lot.
    assert_eq!(s.engine.get_auction_lot(&1), Some(lot.clone()));
    assert_eq!(s.engine.get_active_auction(&s.user), Some(lot));

    // Opening a lot alone neither reduces debt nor pays a lender nor moves collateral.
    assert_eq!(s.pool.get_user_debt(&s.user), debt_before);
    assert_eq!(s.borrow_client.balance(&s.lp), lp_balance_before);
    assert_eq!(
        s.borrow_client.balance(&s.pool.address),
        pool_balance_before
    );
    assert_eq!(s.borrow_client.balance(&s.user), user_borrow_before);
    assert_eq!(
        s.collateral_client.balance(&s.vault.address),
        vault_collat_before
    );
    assert_eq!(
        s.collateral_client.balance(&s.engine.address),
        engine_collat_before
    );
    assert_eq!(
        s.borrow_client.balance(&s.engine.address),
        engine_borrow_before
    );
}

#[test]
fn test_repeat_open_rejected_while_active_and_allowed_after_expiry() {
    let s = setup_position(true);

    let first = s.engine.open_auction(&s.user);
    assert_eq!(first.lot_id, 1);
    assert_eq!(first.version, 1);

    // Duplicate open before expiry must fail with AuctionAlreadyOpen.
    s.env.ledger().set_timestamp(first.expires_at - 1);
    let err = s.engine.try_open_auction(&s.user).unwrap_err().unwrap();
    assert_eq!(err, EngineError::AuctionAlreadyOpen);

    // At expiry, active lookup returns None and stable lot lookup reports Expired.
    s.env.ledger().set_timestamp(first.expires_at);
    assert_eq!(s.engine.get_active_auction(&s.user), None);
    let expired_view = s.engine.get_auction_lot(&first.lot_id).unwrap();
    assert_eq!(expired_view.status, AuctionStatus::Expired);

    // Refresh oracle price timestamp so eligibility check passes at the new timestamp.
    s.oracle.set_price(
        &s.admin,
        &s.collateral_token,
        &CRASHED_COLLATERAL_PRICE,
        &first.expires_at,
    );

    // Re-opening after expiry succeeds, transitions lot 1 to Expired, and increments id & version.
    let second = s.engine.open_auction(&s.user);
    assert_eq!(second.lot_id, 2);
    assert_eq!(second.version, 2);
    assert_eq!(second.status, AuctionStatus::Open);
    assert_eq!(second.started_at, first.expires_at);
    assert_eq!(
        second.expires_at,
        first.expires_at + DEFAULT_AUCTION_DURATION_SECS
    );

    assert_eq!(
        s.engine.get_auction_lot(&first.lot_id).unwrap().status,
        AuctionStatus::Expired
    );
    assert_eq!(s.engine.get_active_auction(&s.user), Some(second));
}

#[test]
fn test_auction_ttl_extension_and_missing_lot_error() {
    let s = setup_position(true);

    // Missing lot returns AuctionNotFound.
    let err = s.engine.try_bump_auction_ttl(&999).unwrap_err().unwrap();
    assert_eq!(err, EngineError::AuctionNotFound);

    let lot = s.engine.open_auction(&s.user);

    // Advance ledger sequence well past default threshold and bump TTL.
    let next_seq = 100 + AUCTION_TTL_EXTEND_LEDGERS - AUCTION_TTL_THRESHOLD_LEDGERS + 10;
    s.env.ledger().set_sequence_number(next_seq);

    let (lot_before, market_before, active_before, version_before, next_id_before) =
        s.env.as_contract(&s.engine.address, || {
            let p = s.env.storage().persistent();
            (
                p.get_ttl(&DataKey::Lot(lot.lot_id)),
                p.get_ttl(&DataKey::LotMarket(lot.lot_id)),
                p.get_ttl(&DataKey::ActiveLot(s.user.clone())),
                p.get_ttl(&DataKey::LotVersion(s.user.clone())),
                p.get_ttl(&DataKey::NextLotId),
            )
        });
    assert!(lot_before < AUCTION_TTL_THRESHOLD_LEDGERS);
    assert!(market_before < AUCTION_TTL_THRESHOLD_LEDGERS);
    assert!(active_before < AUCTION_TTL_THRESHOLD_LEDGERS);
    assert!(version_before < AUCTION_TTL_THRESHOLD_LEDGERS);
    assert!(next_id_before < AUCTION_TTL_THRESHOLD_LEDGERS);

    s.engine.bump_auction_ttl(&lot.lot_id);

    let (lot_after, market_after, active_after, version_after, next_id_after) =
        s.env.as_contract(&s.engine.address, || {
            let p = s.env.storage().persistent();
            (
                p.get_ttl(&DataKey::Lot(lot.lot_id)),
                p.get_ttl(&DataKey::LotMarket(lot.lot_id)),
                p.get_ttl(&DataKey::ActiveLot(s.user.clone())),
                p.get_ttl(&DataKey::LotVersion(s.user.clone())),
                p.get_ttl(&DataKey::NextLotId),
            )
        });
    assert_eq!(lot_after, AUCTION_TTL_EXTEND_LEDGERS);
    assert_eq!(market_after, AUCTION_TTL_EXTEND_LEDGERS);
    assert_eq!(active_after, AUCTION_TTL_EXTEND_LEDGERS);
    assert_eq!(version_after, AUCTION_TTL_EXTEND_LEDGERS);
    assert_eq!(next_id_after, AUCTION_TTL_EXTEND_LEDGERS);

    // Lot remains readable after TTL extension.
    let loaded = s.engine.get_auction_lot(&lot.lot_id).unwrap();
    assert_eq!(loaded.lot_id, lot.lot_id);
    assert_eq!(loaded.borrower, s.user);
}

#[test]
fn test_vault_rebind_hides_stale_active_lot_and_allows_opening_in_new_market() {
    let s = setup_position(true);

    // Open an active lot in the original (vault, pool) market.
    let first = s.engine.open_auction(&s.user);
    assert_eq!(s.engine.get_active_auction(&s.user), Some(first.clone()));

    // Deploy and wire a second Vault for the same borrower, then rebind the engine.
    let new_vault_id = s.env.register(VaultContract, (&s.admin,));
    let new_vault = VaultContractClient::new(&s.env, &new_vault_id);
    new_vault.initialize(
        &s.admin,
        &s.pool.address,
        &s.oracle.address,
        &s.engine.address,
    );
    new_vault.add_supported_asset(&s.collateral_token, &shared::AssetConfig::default());
    s.collateral_admin.mint(&s.user, &COLLATERAL_DEPOSIT);
    new_vault.deposit(&s.user, &s.collateral_token, &COLLATERAL_DEPOSIT);

    s.engine.set_vault(&new_vault_id);

    // Active lookup must NOT return the former market's unexpired lot.
    assert_eq!(s.engine.get_active_auction(&s.user), None);

    // Opening in the newly bound market succeeds and marks the former lot Superseded.
    let second = s.engine.open_auction(&s.user);
    assert_eq!(second.lot_id, 2);
    assert_eq!(second.version, 2);
    assert_eq!(second.status, AuctionStatus::Open);
    assert_eq!(s.engine.get_active_auction(&s.user), Some(second));
    assert_eq!(
        s.engine.get_auction_lot(&first.lot_id).unwrap().status,
        AuctionStatus::Superseded
    );
}

#[test]
fn test_legacy_position_can_open_auction_and_borrower_can_still_repay() {
    let s = setup_position(true);

    // Legacy position (created before any auction metadata existed) opens cleanly.
    let lot = s.engine.open_auction(&s.user);
    assert_eq!(lot.lot_id, 1);
    assert_eq!(lot.status, AuctionStatus::Open);

    // Borrower repayment is NOT blocked while an auction lot is open.
    let repay_to_cure: i128 = 2_000_000_000; // $200 reduces debt from $500 to $300 -> HF = 16_000 bps
    s.borrow_admin.mint(&s.user, &repay_to_cure);
    s.pool.repay(&s.user, &s.borrow_token, &repay_to_cure);

    assert_eq!(s.pool.get_user_debt(&s.user), BORROW_AMOUNT - repay_to_cure);
    assert!(!s.engine.is_liquidatable(&s.user));

    // Also verify collateral top-up works seamlessly while a lot is open.
    s.collateral_admin.mint(&s.user, &1_000_000_000);
    s.vault
        .deposit(&s.user, &s.collateral_token, &1_000_000_000);
    assert_eq!(
        s.vault.get_position_balance(&s.user, &s.collateral_token),
        COLLATERAL_DEPOSIT + 1_000_000_000
    );
}

#[test]
fn test_preview_auction_fill_tracks_descending_price_and_bounds_to_lot() {
    let s = setup_position(true);
    let lot = s.engine.open_auction(&s.user);

    // At start (t = 1_000): price_bps = 10_000 (100% of oracle $0.60).
    assert_eq!(s.engine.get_auction_price_bps(&lot.lot_id), 10_000);

    let partial_repay = 1_000_000_000i128; // $100
    let quote_start = s.engine.preview_auction_fill(&lot.lot_id, &partial_repay);
    assert_eq!(quote_start.lot_id, lot.lot_id);
    assert_eq!(quote_start.lot_version, lot.version);
    assert_eq!(quote_start.price_bps, 10_000);
    // Floor rounding on $100 / $0.60 yields 1_666_666_666 tokens worth 999_999_999 quote units,
    // the payment stays fixed while collateral rounds down by one quote unit.
    assert_eq!(quote_start.repay_amount, 1_000_000_000);
    assert_eq!(quote_start.seized_value_quote, 999_999_999);
    assert_eq!(
        quote_start.remaining_repay_after,
        lot.remaining_repay - quote_start.repay_amount
    );
    let tokens_at_start = quote_start.collateral_out.get(0).unwrap().amount;
    // $100 / $0.60 = 166.6666666 tokens -> floor = 1_666_666_666
    assert_eq!(tokens_at_start, 1_666_666_666);

    // At midpoint (t = 2_800): price_bps = 9_000 (10% discount) -> more collateral per USDC.
    let mid_ts = lot.started_at + DEFAULT_AUCTION_DURATION_SECS / 2;
    s.env.ledger().set_timestamp(mid_ts);
    s.oracle.set_price(
        &s.admin,
        &s.collateral_token,
        &CRASHED_COLLATERAL_PRICE,
        &mid_ts,
    );
    assert_eq!(s.engine.get_auction_price_bps(&lot.lot_id), 9_000);

    let quote_mid = s.engine.preview_auction_fill(&lot.lot_id, &partial_repay);
    assert_eq!(quote_mid.price_bps, 9_000);
    let tokens_at_mid = quote_mid.collateral_out.get(0).unwrap().amount;
    assert!(tokens_at_mid > tokens_at_start);

    // Oversized purchase request is bounded to `lot.remaining_repay`.
    let debt_before_preview = s.pool.get_user_debt(&s.user);
    let oversized = s
        .engine
        .preview_auction_fill(&lot.lot_id, &(lot.remaining_repay + 999_999_999));
    assert!(oversized.repay_amount <= lot.remaining_repay);
    assert!(oversized.repay_amount > 0);
    assert_eq!(
        oversized.remaining_repay_after,
        lot.remaining_repay - oversized.repay_amount
    );

    // Preview is strictly read-only: lot state and borrower debt are unchanged.
    assert_eq!(
        s.engine
            .get_auction_lot(&lot.lot_id)
            .unwrap()
            .remaining_repay,
        lot.remaining_repay
    );
    assert_eq!(s.pool.get_user_debt(&s.user), debt_before_preview);

    // At expiry, both price query and preview reject with AuctionExpired.
    s.env.ledger().set_timestamp(lot.expires_at);
    assert_eq!(
        s.engine
            .try_get_auction_price_bps(&lot.lot_id)
            .unwrap_err()
            .unwrap(),
        EngineError::AuctionExpired
    );
    assert_eq!(
        s.engine
            .try_preview_auction_fill(&lot.lot_id, &partial_repay)
            .unwrap_err()
            .unwrap(),
        EngineError::AuctionExpired
    );
}

#[test]
fn test_preview_auction_fill_rejects_dust_floor_rounding_to_zero_collateral_or_repay() {
    let s = setup_position(true);
    let lot = s.engine.open_auction(&s.user);

    // At $0.60 (6_000_000 with 7 decimals) and price_bps = 10_000, a 1-unit repay yields
    // 1 token with quote_value = 0 (floor rounding shortfall), so preview must reject instead
    // of returning a nonzero repay with zero covered value.
    assert_eq!(
        s.engine
            .try_preview_auction_fill(&lot.lot_id, &1)
            .unwrap_err()
            .unwrap(),
        EngineError::InvalidAmount
    );

    // Near expiry (price_bps = 8_001), a 2-unit repay targets floor(20_000 / 8_001) = 2 quote
    // units -> 3 tokens worth 1 quote unit (covered_quote = 1, remaining_quote = 1), which
    // floors repay_amount = floor(1 * 8_001 / 10_000) = 0; preview must reject instead of
    // returning repay_amount = 0 with collateral_out populated.
    let near_expiry = lot.expires_at - 1;
    s.env.ledger().set_timestamp(near_expiry);
    s.oracle.set_price(
        &s.admin,
        &s.collateral_token,
        &CRASHED_COLLATERAL_PRICE,
        &near_expiry,
    );
    assert_eq!(
        s.engine
            .try_preview_auction_fill(&lot.lot_id, &2)
            .unwrap_err()
            .unwrap(),
        EngineError::InvalidAmount
    );
}

#[test]
fn test_preview_auction_fill_rejects_non_positive_repay_and_unknown_lot() {
    let s = setup_position(true);
    let lot = s.engine.open_auction(&s.user);

    assert_eq!(
        s.engine
            .try_preview_auction_fill(&lot.lot_id, &0)
            .unwrap_err()
            .unwrap(),
        EngineError::InvalidAmount
    );
    assert_eq!(
        s.engine
            .try_preview_auction_fill(&lot.lot_id, &-5)
            .unwrap_err()
            .unwrap(),
        EngineError::InvalidAmount
    );
    assert_eq!(
        s.engine
            .try_preview_auction_fill(&999, &100)
            .unwrap_err()
            .unwrap(),
        EngineError::AuctionNotFound
    );
}
