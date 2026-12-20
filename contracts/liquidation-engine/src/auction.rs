use shared::{CollateralAsset, BPS_DENOMINATOR};
use soroban_sdk::{Address, Env, Vec};

use crate::errors::EngineError;
use crate::events;
use crate::liquidate::{self, PoolClient, PoolPauseFlag, VaultClient, VaultPauseFlag};
use crate::storage;
use crate::types::{AuctionLot, AuctionParams, AuctionStatus, LotMarket};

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
