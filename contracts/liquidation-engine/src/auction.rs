use shared::{CollateralAsset, BPS_DENOMINATOR};
use soroban_sdk::{Address, Env, Vec, I256};

use crate::errors::EngineError;
use crate::events;
use crate::liquidate::{
    self, OracleClient, PoolClient, PoolPauseFlag, VaultClient, VaultPauseFlag,
};
use crate::storage;
use crate::types::{AuctionFillQuote, AuctionLot, AuctionParams, AuctionStatus, LotMarket};

/// Default Dutch auction duration (1 hour), matching the default oracle freshness window.
pub const DEFAULT_AUCTION_DURATION_SECS: u64 = 3_600;
/// Minimum allowed auction duration (5 minutes).
pub const MIN_AUCTION_DURATION_SECS: u64 = 300;
/// Maximum allowed auction duration (24 hours).
pub const MAX_AUCTION_DURATION_SECS: u64 = 86_400;

/// Default starting price in BPS of oracle value (100% = oracle parity).
pub const DEFAULT_START_PRICE_BPS: u32 = 10_000;
pub const MIN_START_PRICE_BPS: u32 = 10_000;
pub const MAX_START_PRICE_BPS: u32 = 11_000;

/// Default maximum discount off oracle value (20%).
pub const DEFAULT_MAX_DISCOUNT_BPS: u32 = 2_000;
pub const MAX_ALLOWED_DISCOUNT_BPS: u32 = 5_000;

/// Default minimum recovery price floor in BPS of oracle value (80%).
pub const DEFAULT_PRICE_FLOOR_BPS: u32 = 8_000;

/// Default executor reward in BPS of surplus (0% in v1 defaults).
pub const DEFAULT_EXECUTOR_REWARD_BPS: u32 = 0;
pub const MAX_EXECUTOR_REWARD_BPS: u32 = 500;

/// Hard upper bound on collateral assets snapshotted into a single lot basket.
pub const MAX_LOT_BASKET_ASSETS: u32 = 16;

/// Returns the default v1 Dutch auction pricing parameters from `docs/liquidations.md`.
pub fn default_auction_params() -> AuctionParams {
    AuctionParams {
        duration_secs: DEFAULT_AUCTION_DURATION_SECS,
        start_price_bps: DEFAULT_START_PRICE_BPS,
        price_floor_bps: DEFAULT_PRICE_FLOOR_BPS,
        max_discount_bps: DEFAULT_MAX_DISCOUNT_BPS,
        executor_reward_bps: DEFAULT_EXECUTOR_REWARD_BPS,
    }
}

/// Validates that auction pricing parameters respect protocol policy bounds.
pub fn validate_auction_params(params: &AuctionParams) -> Result<(), EngineError> {
    if params.duration_secs < MIN_AUCTION_DURATION_SECS
        || params.duration_secs > MAX_AUCTION_DURATION_SECS
    {
        return Err(EngineError::InvalidAuctionParams);
    }
    if params.start_price_bps < MIN_START_PRICE_BPS || params.start_price_bps > MAX_START_PRICE_BPS
    {
        return Err(EngineError::InvalidAuctionParams);
    }
    if params.max_discount_bps > MAX_ALLOWED_DISCOUNT_BPS {
        return Err(EngineError::InvalidAuctionParams);
    }
    let expected_floor = (BPS_DENOMINATOR as u32)
        .checked_sub(params.max_discount_bps)
        .ok_or(EngineError::InvalidAuctionParams)?;
    if params.price_floor_bps != expected_floor || params.price_floor_bps > params.start_price_bps {
        return Err(EngineError::InvalidAuctionParams);
    }
    if params.executor_reward_bps > MAX_EXECUTOR_REWARD_BPS {
        return Err(EngineError::InvalidAuctionParams);
    }
    Ok(())
}

/// Computes the effective lot status at ledger timestamp `now`.
pub fn effective_lot_status(lot: &AuctionLot, now: u64) -> AuctionStatus {
    if lot.status == AuctionStatus::Open && now >= lot.expires_at {
        AuctionStatus::Expired
    } else {
        lot.status
    }
}

/// Opens a new bounded Dutch auction lot for a liquidatable borrower position.
///
/// Opening a lot is permissionless and moves **zero** collateral and **zero**
/// borrow tokens: it neither reduces borrower debt nor pays any lender, and it
/// never blocks the borrower from repaying or adding collateral.
pub fn open_auction(env: Env, user: Address) -> Result<AuctionLot, EngineError> {
    let vault_addr = storage::get_vault(&env).ok_or(EngineError::NotInitialized)?;
    let pool_addr = storage::get_pool(&env).ok_or(EngineError::NotInitialized)?;
    let _oracle_addr = storage::get_oracle(&env).ok_or(EngineError::NotInitialized)?;

    let vault = VaultClient::new(&env, &vault_addr);
    let pool = PoolClient::new(&env, &pool_addr);

    if vault.is_operation_paused(&VaultPauseFlag::Liquidation) {
        return Err(EngineError::VaultPaused);
    }
    if pool.is_operation_paused(&PoolPauseFlag::Repay) {
        return Err(EngineError::PoolPaused);
    }

    let engine_address = env.current_contract_address();
    let registered_engine = match vault.try_get_liquidation_engine() {
        Ok(Ok(Some(engine))) => engine,
        _ => return Err(EngineError::Unauthorized),
    };
    if registered_engine != engine_address {
        return Err(EngineError::Unauthorized);
    }

    if !liquidate::is_liquidatable(env.clone(), user.clone())? {
        return Err(EngineError::NotLiquidatable);
    }

    let now = env.ledger().timestamp();
    let current_market = LotMarket {
        vault: vault_addr.clone(),
        pool: pool_addr.clone(),
    };

    // Prevent duplicate active lots for the same borrower within the same
    // `(vault, pool)` market. If a previous lot has expired or belongs to a
    // former market after a Vault/Pool rebind, transition it before opening a
    // fresh lot with a new `lot_id` and incremented `lot_version`.
    if let Some(active_id) = storage::get_active_lot_id(&env, &user) {
        if let Some(mut existing) = storage::get_lot(&env, active_id) {
            if existing.status == AuctionStatus::Open {
                let same_market = storage::get_lot_market(&env, active_id)
                    .map(|m| m == current_market)
                    .unwrap_or(false);
                if same_market && now < existing.expires_at {
                    return Err(EngineError::AuctionAlreadyOpen);
                }
                if now >= existing.expires_at {
                    existing.status = AuctionStatus::Expired;
                    storage::set_lot(&env, &existing);
                    storage::remove_active_lot(&env, &user);
                    events::AuctionExpired {
                        borrower: user.clone(),
                        lot_id: existing.lot_id,
                        version: existing.version,
                    }
                    .publish(&env);
                } else {
                    existing.status = AuctionStatus::Superseded;
                    storage::set_lot(&env, &existing);
                    storage::remove_active_lot(&env, &user);
                }
            } else {
                storage::remove_active_lot(&env, &user);
            }
        } else {
            storage::remove_active_lot(&env, &user);
        }
    }

    let remaining_repay = liquidate::calculate_partial_repayment(env.clone(), user.clone())?;
    if remaining_repay <= 0 {
        return Err(EngineError::NotLiquidatable);
    }

    let position = match vault.try_get_position(&user) {
        Ok(Ok(pos)) => pos,
        _ => return Err(EngineError::NoPosition),
    };

    let mut basket: Vec<CollateralAsset> = Vec::new(&env);
    for item in position.collateral.iter() {
        if item.amount > 0 {
            if basket.len() >= MAX_LOT_BASKET_ASSETS {
                break;
            }
            basket.push_back(item);
        }
    }
    if basket.is_empty() {
        return Err(EngineError::NoPosition);
    }

    let params = default_auction_params();
    validate_auction_params(&params)?;

    let expires_at = now
        .checked_add(params.duration_secs)
        .ok_or(EngineError::Overflow)?;
    let lot_id = storage::next_lot_id(&env)?;
    let version = storage::next_lot_version(&env, &user)?;

    let lot = AuctionLot {
        lot_id,
        version,
        borrower: user.clone(),
        basket,
        remaining_repay,
        params,
        started_at: now,
        expires_at,
        status: AuctionStatus::Open,
    };

    storage::set_lot(&env, &lot);
    storage::set_lot_market(&env, lot_id, &current_market);
    storage::set_active_lot(&env, &user, lot_id);

    events::AuctionOpened {
        borrower: user,
        lot_id,
        version,
        remaining_repay,
        started_at: now,
        expires_at,
    }
    .publish(&env);

    Ok(lot)
}

/// Returns a persisted auction lot by its stable `lot_id`, with `status`
/// reflecting expiry at the current ledger timestamp.
pub fn get_auction_lot(env: Env, lot_id: u64) -> Option<AuctionLot> {
    let mut lot = storage::get_lot(&env, lot_id)?;
    lot.status = effective_lot_status(&lot, env.ledger().timestamp());
    Some(lot)
}

/// Returns the borrower's currently active (open and un-expired) auction lot
/// for the currently bound `(vault, pool)` market, if any.
pub fn get_active_auction(env: Env, user: Address) -> Option<AuctionLot> {
    let vault_addr = storage::get_vault(&env)?;
    let pool_addr = storage::get_pool(&env)?;
    let lot_id = storage::get_active_lot_id(&env, &user)?;
    let lot_market = storage::get_lot_market(&env, lot_id)?;
    if lot_market.vault != vault_addr || lot_market.pool != pool_addr {
        return None;
    }
    let lot = get_auction_lot(env, lot_id)?;
    if lot.status == AuctionStatus::Open {
        Some(lot)
    } else {
        None
    }
}

/// Permissionlessly extends persistent TTL for a persisted lot and its borrower pointers.
pub fn bump_auction_ttl(env: Env, lot_id: u64) -> Result<(), EngineError> {
    let lot = storage::get_lot(&env, lot_id).ok_or(EngineError::AuctionNotFound)?;
    storage::extend_lot_ttl(&env, lot_id, &lot.borrower);
    Ok(())
}

/// Calculates the descending Dutch auction price factor in basis points of
/// oracle value at ledger timestamp `now`.
///
/// Formula (`docs/liquidations.md`):
///   price_bps(now) = start_price_bps - floor((start_price_bps - price_floor_bps) * min(elapsed, D) / D)
///
/// Uses checked arithmetic and floor division on the price drop so the
/// resulting price rounds up and never dips below `price_floor_bps`.
/// Returns `Err(EngineError::AuctionExpired)` when `now >= expires_at`.
pub fn calculate_auction_price_bps(
    params: &AuctionParams,
    started_at: u64,
    expires_at: u64,
    now: u64,
) -> Result<u32, EngineError> {
    validate_auction_params(params)?;
    if expires_at <= started_at {
        return Err(EngineError::InvalidAuctionParams);
    }
    if now >= expires_at {
        return Err(EngineError::AuctionExpired);
    }

    let elapsed = now.saturating_sub(started_at).min(params.duration_secs);
    let spread = params
        .start_price_bps
        .checked_sub(params.price_floor_bps)
        .ok_or(EngineError::InvalidAuctionParams)?;
    let drop_u128 = (spread as u128)
        .checked_mul(elapsed as u128)
        .ok_or(EngineError::Overflow)?
        .checked_div(params.duration_secs as u128)
        .ok_or(EngineError::InvalidAuctionParams)?;
    let drop = u32::try_from(drop_u128).map_err(|_| EngineError::Overflow)?;
    let price = params
        .start_price_bps
        .checked_sub(drop)
        .ok_or(EngineError::Overflow)?;
    Ok(price.max(params.price_floor_bps))
}

/// Computes the quote value of collateral delivered for `repay` USDC at
/// `price_bps`, rounding down (`floor(repay * 10_000 / price_bps)`).
pub fn seized_quote_for_repay(repay: i128, price_bps: u32) -> Result<i128, EngineError> {
    if repay <= 0 {
        return Err(EngineError::InvalidAmount);
    }
    if price_bps == 0 {
        return Err(EngineError::InvalidAuctionParams);
    }
    repay
        .checked_mul(BPS_DENOMINATOR)
        .ok_or(EngineError::Overflow)?
        .checked_div(price_bps as i128)
        .ok_or(EngineError::Overflow)
}

/// Converts a 7-decimal quote value into whole collateral token base units,
/// rounding **down** so `quote_value(tokens) <= value` (Dutch auction rounding
/// rule from `docs/liquidations.md`).
pub fn tokens_for_quote_floor(
    env: &Env,
    value: i128,
    price: i128,
    token_decimals: u32,
    price_decimals: u32,
) -> Result<i128, EngineError> {
    if value < 0 || price <= 0 {
        return Err(EngineError::InvalidAmount);
    }
    if !(1..=18).contains(&token_decimals) || !(1..=18).contains(&price_decimals) {
        return Err(EngineError::InvalidAmount);
    }
    if value == 0 {
        return Ok(0);
    }
    let sum = token_decimals + price_decimals;
    let up = 10_i128.pow(7_u32.saturating_sub(sum));
    let down = 10_i128.pow(sum.saturating_sub(7));
    let numerator = I256::from_i128(env, value).mul(&I256::from_i128(env, down));
    let denominator = I256::from_i128(env, price).mul(&I256::from_i128(env, up));
    numerator
        .div(&denominator)
        .to_i128()
        .ok_or(EngineError::Overflow)
}

/// Returns the current descending auction price factor (in BPS) for an active lot.
pub fn get_auction_price_bps(env: Env, lot_id: u64) -> Result<u32, EngineError> {
    let lot = storage::get_lot(&env, lot_id).ok_or(EngineError::AuctionNotFound)?;
    if lot.status != AuctionStatus::Open {
        return Err(EngineError::AuctionExpired);
    }
    calculate_auction_price_bps(
        &lot.params,
        lot.started_at,
        lot.expires_at,
        env.ledger().timestamp(),
    )
}

/// Read-only preview of a Dutch auction fill bounded to the current lot,
/// live oracle prices, and requested `max_repay_amount`.
pub fn preview_auction_fill(
    env: Env,
    lot_id: u64,
    max_repay_amount: i128,
) -> Result<AuctionFillQuote, EngineError> {
    if max_repay_amount <= 0 {
        return Err(EngineError::InvalidAmount);
    }

    let vault_addr = storage::get_vault(&env).ok_or(EngineError::NotInitialized)?;
    let oracle_addr = storage::get_oracle(&env).ok_or(EngineError::NotInitialized)?;
    let vault = VaultClient::new(&env, &vault_addr);
    let oracle = OracleClient::new(&env, &oracle_addr);

    let lot = storage::get_lot(&env, lot_id).ok_or(EngineError::AuctionNotFound)?;
    if lot.status != AuctionStatus::Open {
        return Err(EngineError::AuctionExpired);
    }

    let now = env.ledger().timestamp();
    let price_bps = calculate_auction_price_bps(&lot.params, lot.started_at, lot.expires_at, now)?;

    let mut repay_amount = max_repay_amount.min(lot.remaining_repay);
    if repay_amount <= 0 {
        return Err(EngineError::InvalidAmount);
    }

    let target_seized_quote = seized_quote_for_repay(repay_amount, price_bps)?;
    let mut remaining_quote = target_seized_quote;
    let mut covered_quote: i128 = 0;

    let mut collateral = lot.basket.clone();
    let len = collateral.len();
    let mut collateral_out: Vec<CollateralAsset> = Vec::new(&env);

    for _ in 0..len {
        if remaining_quote <= 0 {
            break;
        }

        let mut best_idx: Option<u32> = None;
        let mut best_amount: i128 = 0;
        for i in 0..len {
            let candidate = collateral.get_unchecked(i);
            if candidate.amount > best_amount {
                best_amount = candidate.amount;
                best_idx = Some(i);
            }
        }

        let Some(idx) = best_idx else {
            break;
        };
        let candidate = collateral.get_unchecked(idx);
        let asset = candidate.asset.clone();
        let balance = candidate.amount;

        let asset_config = match vault.try_get_asset_config(&asset) {
            Ok(Ok(cfg)) => cfg,
            _ => return Err(EngineError::NoPosition),
        };
        let price_data = match oracle.try_get_price_or_fail(&asset) {
            Ok(Ok(pd)) => pd,
            _ => return Err(EngineError::InvalidAmount),
        };

        let balance_value = shared::valuation::quote_value(
            &env,
            balance,
            price_data.price,
            asset_config.token_decimals,
            asset_config.oracle_price_decimals,
        )
        .map_err(|_| EngineError::Overflow)?;

        let (take_tokens, take_quote) = if balance_value >= remaining_quote {
            let tokens = tokens_for_quote_floor(
                &env,
                remaining_quote,
                price_data.price,
                asset_config.token_decimals,
                asset_config.oracle_price_decimals,
            )?;
            let actual_quote = shared::valuation::quote_value(
                &env,
                tokens,
                price_data.price,
                asset_config.token_decimals,
                asset_config.oracle_price_decimals,
            )
            .map_err(|_| EngineError::Overflow)?;
            remaining_quote = remaining_quote
                .checked_sub(actual_quote)
                .ok_or(EngineError::Overflow)?;
            (tokens, actual_quote)
        } else {
            remaining_quote = remaining_quote
                .checked_sub(balance_value)
                .ok_or(EngineError::Overflow)?;
            (balance, balance_value)
        };

        collateral.set(
            idx,
            CollateralAsset {
                asset: asset.clone(),
                amount: 0,
            },
        );

        if take_tokens > 0 && take_quote > 0 {
            covered_quote = covered_quote
                .checked_add(take_quote)
                .ok_or(EngineError::Overflow)?;
            collateral_out.push_back(CollateralAsset {
                asset,
                amount: take_tokens,
            });
        }
    }

    // If the lot basket could not cover the full requested quote (shortfall),
    // cap the fillable repayment to floor(covered_quote * price_bps / 10_000).
    if remaining_quote > 0 {
        repay_amount = covered_quote
            .checked_mul(price_bps as i128)
            .ok_or(EngineError::Overflow)?
            .checked_div(BPS_DENOMINATOR)
            .ok_or(EngineError::Overflow)?;
    }

    if repay_amount <= 0 || collateral_out.is_empty() {
        return Err(EngineError::InvalidAmount);
    }

    let remaining_repay_after = lot
        .remaining_repay
        .checked_sub(repay_amount)
        .ok_or(EngineError::Overflow)?;

    Ok(AuctionFillQuote {
        lot_id: lot.lot_id,
        lot_version: lot.version,
        price_bps,
        repay_amount,
        seized_value_quote: covered_quote,
        collateral_out,
        remaining_repay_after,
    })
}
