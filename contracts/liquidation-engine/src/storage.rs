use soroban_sdk::{Address, Env};

use crate::errors::EngineError;
use crate::types::{AuctionLot, DataKey, LotMarket, SalePolicy};

/// Minimum remaining TTL (~1 day at 5 s/ledger) before bumping auction storage.
pub const AUCTION_TTL_THRESHOLD_LEDGERS: u32 = 17_280;
/// Target TTL (~7 days at 5 s/ledger), well beyond the 86 400 s max lot duration.
pub const AUCTION_TTL_EXTEND_LEDGERS: u32 = 120_960;

pub fn has_admin(env: &Env) -> bool {
    env.storage().persistent().has(&DataKey::Admin)
}

pub fn get_admin(env: &Env) -> Option<Address> {
    env.storage().persistent().get(&DataKey::Admin)
}

pub fn set_admin(env: &Env, admin: &Address) {
    env.storage().persistent().set(&DataKey::Admin, admin);
}

pub fn get_vault(env: &Env) -> Option<Address> {
    env.storage().persistent().get(&DataKey::Vault)
}

pub fn set_vault(env: &Env, vault: &Address) {
    env.storage().persistent().set(&DataKey::Vault, vault);
}

pub fn get_pool(env: &Env) -> Option<Address> {
    env.storage().persistent().get(&DataKey::Pool)
}

pub fn set_pool(env: &Env, pool: &Address) {
    env.storage().persistent().set(&DataKey::Pool, pool);
}

pub fn get_oracle(env: &Env) -> Option<Address> {
    env.storage().persistent().get(&DataKey::Oracle)
}

pub fn set_oracle(env: &Env, oracle: &Address) {
    env.storage().persistent().set(&DataKey::Oracle, oracle);
}

pub fn get_sale_policy(env: &Env, asset: &Address) -> SalePolicy {
    env.storage()
        .persistent()
        .get(&DataKey::SalePolicy(asset.clone()))
        .unwrap_or_else(|| SalePolicy {
            direct_enabled: true,
            auction_enabled: true,
            auction: crate::auction::default_auction_params(),
            soroswap_router: None,
        })
}

pub fn set_sale_policy(env: &Env, asset: &Address, policy: &SalePolicy) {
    let key = DataKey::SalePolicy(asset.clone());
    env.storage().persistent().set(&key, policy);
    bump_persistent(env, &key);
}

fn bump_persistent(env: &Env, key: &DataKey) {
    env.storage().persistent().extend_ttl(
        key,
        AUCTION_TTL_THRESHOLD_LEDGERS,
        AUCTION_TTL_EXTEND_LEDGERS,
    );
}

/// Allocates the next monotonic stable lot identifier (starts at 1).
pub fn next_lot_id(env: &Env) -> Result<u64, EngineError> {
    let key = DataKey::NextLotId;
    let current: u64 = env.storage().persistent().get(&key).unwrap_or(0);
    let next = current.checked_add(1).ok_or(EngineError::Overflow)?;
    env.storage().persistent().set(&key, &next);
    bump_persistent(env, &key);
    Ok(next)
}

/// Increments and returns the borrower's monotonic `lot_version` (starts at 1, never resets).
pub fn next_lot_version(env: &Env, borrower: &Address) -> Result<u64, EngineError> {
    let key = DataKey::LotVersion(borrower.clone());
    let current: u64 = env.storage().persistent().get(&key).unwrap_or(0);
    let next = current.checked_add(1).ok_or(EngineError::Overflow)?;
    env.storage().persistent().set(&key, &next);
    bump_persistent(env, &key);
    Ok(next)
}

pub fn set_lot(env: &Env, lot: &AuctionLot) {
    let key = DataKey::Lot(lot.lot_id);
    env.storage().persistent().set(&key, lot);
    bump_persistent(env, &key);
}

pub fn get_lot(env: &Env, lot_id: u64) -> Option<AuctionLot> {
    env.storage().persistent().get(&DataKey::Lot(lot_id))
}

pub fn set_lot_market(env: &Env, lot_id: u64, market: &LotMarket) {
    let key = DataKey::LotMarket(lot_id);
    env.storage().persistent().set(&key, market);
    bump_persistent(env, &key);
}

pub fn get_lot_market(env: &Env, lot_id: u64) -> Option<LotMarket> {
    env.storage().persistent().get(&DataKey::LotMarket(lot_id))
}

pub fn set_active_lot(env: &Env, borrower: &Address, lot_id: u64) {
    let key = DataKey::ActiveLot(borrower.clone());
    env.storage().persistent().set(&key, &lot_id);
    bump_persistent(env, &key);
}

pub fn get_active_lot_id(env: &Env, borrower: &Address) -> Option<u64> {
    env.storage()
        .persistent()
        .get(&DataKey::ActiveLot(borrower.clone()))
}

pub fn remove_active_lot(env: &Env, borrower: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::ActiveLot(borrower.clone()));
}

/// Extends persistent TTL for a lot record, its market binding, borrower pointers,
/// and the shared lot ID allocator if present.
pub fn extend_lot_ttl(env: &Env, lot_id: u64, borrower: &Address) {
    let lot_key = DataKey::Lot(lot_id);
    if env.storage().persistent().has(&lot_key) {
        bump_persistent(env, &lot_key);
    }
    let market_key = DataKey::LotMarket(lot_id);
    if env.storage().persistent().has(&market_key) {
        bump_persistent(env, &market_key);
    }
    let active_key = DataKey::ActiveLot(borrower.clone());
    if env.storage().persistent().has(&active_key) {
        bump_persistent(env, &active_key);
    }
    let version_key = DataKey::LotVersion(borrower.clone());
    if env.storage().persistent().has(&version_key) {
        bump_persistent(env, &version_key);
    }
    let next_id_key = DataKey::NextLotId;
    if env.storage().persistent().has(&next_id_key) {
        bump_persistent(env, &next_id_key);
    }
}
