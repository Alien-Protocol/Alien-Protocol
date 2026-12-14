#![no_std]

extern crate alloc;

use soroban_sdk::{contract, contractimpl, Address, Bytes, BytesN, Env, Map, Symbol, Vec};

mod errors;
pub use errors::OracleError;
pub mod sep40;
mod sources;

pub(crate) mod events;
pub mod oracle;
pub(crate) mod storage;
mod types;

pub use types::{DataKey, PriceData, PriceSource, ProviderFeed, Sep40Asset, SourceConfig};

#[contract]
pub struct OracleContract;

fn admin_or_panic(env: &Env) -> Address {
    match storage::get_admin(env) {
        Some(addr) => addr,
        None => soroban_sdk::panic_with_error!(env, OracleError::NotInitialized),
    }
}

#[contractimpl]
impl OracleContract {
    pub fn __constructor(env: Env, admin: Address) {
        shared::bind_initializer(&env, &admin);
    }

    pub fn initialize(
        env: Env,
        admin: Address,
        staleness_threshold: u64,
        providers: Map<Symbol, Address>,
    ) {
        if storage::is_initialized(&env) {
            soroban_sdk::panic_with_error!(&env, OracleError::AlreadyInitialized);
        }
        admin.require_auth();
        if !shared::take_initializer(&env, &admin) {
            soroban_sdk::panic_with_error!(&env, OracleError::Unauthorized);
        }
        if staleness_threshold == 0 {
            soroban_sdk::panic_with_error!(&env, OracleError::InvalidThreshold);
        }
        sources::store_providers(&env, &providers)
            .unwrap_or_else(|err| soroban_sdk::panic_with_error!(&env, err));
        storage::set_admin(&env, &admin);
        storage::set_staleness_threshold(&env, staleness_threshold);
        events::Initialized {
            admin,
            staleness_threshold,
        }
        .publish(&env);
    }

    pub fn get_providers(env: Env) -> Map<Symbol, Address> {
        sources::get_providers(&env)
    }

    /// Add or replace a named provider; named asset sources follow the update.
    pub fn set_provider(env: Env, name: Symbol, address: Address) -> Result<(), OracleError> {
        admin_or_panic(&env).require_auth();
        let mut providers = sources::get_providers(&env);
        providers.set(name.clone(), address.clone());
        sources::store_providers(&env, &providers)?;
        events::ProviderUpdated { name, address }.publish(&env);
        Ok(())
    }

    /// Active providers in insertion order. Replacing an address preserves priority.
    pub fn get_provider_order(env: Env) -> Vec<Symbol> {
        sources::provider_order(&env)
    }

    pub fn remove_provider(env: Env, name: Symbol) -> Result<(), OracleError> {
        admin_or_panic(&env).require_auth();
        let mut providers = sources::get_providers(&env);
        if !providers.contains_key(name.clone()) {
            return Err(OracleError::ProviderNotFound);
        }
        providers.remove(name.clone());
        sources::store_providers(&env, &providers)?;
        events::ProviderRemoved { name }.publish(&env);
        Ok(())
    }

    /// Replace this instance's executable with an already uploaded WASM.
    /// Future implementations must preserve storage compatibility or migrate it.
    pub fn upgrade(env: Env, wasm_hash: BytesN<32>) {
        admin_or_panic(&env).require_auth();
        env.deployer()
            .update_current_contract_wasm(wasm_hash.clone());
        events::Upgraded { wasm_hash }.publish(&env);
    }

    pub fn set_asset_feed(
        env: Env,
        caller: Address,
        asset: Address,
        feed_id: Symbol,
    ) -> Result<(), OracleError> {
        let admin = match storage::get_admin(&env) {
            Some(addr) => addr,
            None => return Err(OracleError::NotInitialized),
        };
        if caller != admin {
            return Err(OracleError::Unauthorized);
        }
        caller.require_auth();

        oracle::processor::feed_id_from_symbol(&env, &feed_id)?;
        storage::set_asset_feed(&env, &asset, &feed_id);

        if let Some(feed_price) = oracle::storage::get_feed_price(&env, &feed_id) {
            storage::set_price(&env, &asset, &feed_price);
        }

        Ok(())
    }

    pub fn get_asset_feed(env: Env, asset: Address) -> Option<Symbol> {
        storage::get_asset_feed(&env, &asset)
    }

    pub fn get_price(env: Env, asset: Address) -> Option<PriceData> {
        if let Some(config) = sources::get_sources(&env, &asset) {
            return sources::resolve(&env, &config);
        }
        if let Some(feed_id) = storage::get_asset_feed(&env, &asset) {
            oracle::storage::get_feed_price(&env, &feed_id)
        } else {
            storage::get_price(&env, &asset)
        }
    }

    /// Latest valid provider observation in seconds, including stale quotes for display.
    pub fn get_display_price(env: Env, asset: Address) -> Option<PriceData> {
        let config = sources::get_sources(&env, &asset)?;
        sources::latest_observation(&env, &config)
    }

    pub fn is_price_fresh(env: Env, asset: Address) -> bool {
        if sources::get_sources(&env, &asset).is_some() {
            return Self::get_price(env, asset).is_some();
        }
        let mapped = storage::get_asset_feed(&env, &asset).is_some();
        let price_data = match Self::get_price(env.clone(), asset) {
            Some(data) => data,
            None => return false,
        };
        let threshold = match storage::get_staleness_threshold(&env) {
            Some(t) => t,
            None => return false,
        };
        let ledger_time = env.ledger().timestamp();
        // RedStone signs milliseconds, while manual publishers submit seconds.
        let reference_time = if mapped {
            let Some(now_ms) = ledger_time.checked_mul(1000) else {
                return false;
            };
            if price_data.timestamp > now_ms {
                return false;
            }
            price_data.timestamp / 1000
        } else {
            price_data.timestamp
        };
        match ledger_time.checked_sub(reference_time) {
            Some(delta) => delta <= threshold,
            None => false,
        }
    }

    pub fn get_price_or_fail(env: Env, asset: Address) -> PriceData {
        let configured_sources = sources::get_sources(&env, &asset).is_some();
        let price = match Self::get_price(env.clone(), asset.clone()) {
            Some(price) => price,
            None => soroban_sdk::panic_with_error!(&env, OracleError::PriceNotFound),
        };
        if !configured_sources && !Self::is_price_fresh(env.clone(), asset) {
            soroban_sdk::panic_with_error!(&env, OracleError::StalePrice);
        }
        price
    }

    /// Configure per-asset feeds, read in provider insertion order. `target_decimals` must
    /// equal the vault's `oracle_price_decimals` for this asset.
    pub fn set_price_sources(
        env: Env,
        caller: Address,
        asset: Address,
        target_decimals: u32,
        sources: Vec<PriceSource>,
    ) -> Result<(), OracleError> {
        sources::set_sources(&env, &caller, &asset, target_decimals, &sources)
    }

    pub fn get_price_sources(env: Env, asset: Address) -> Option<SourceConfig> {
        sources::get_sources(&env, &asset)
    }

    pub fn set_price(env: Env, caller: Address, asset: Address, price: i128, timestamp: u64) {
        let admin = admin_or_panic(&env);
        let is_admin = caller == admin;
        let is_authorized_feeder = storage::is_authorized_feeder(&env, &caller);

        if is_admin || is_authorized_feeder {
            caller.require_auth();
        } else {
            soroban_sdk::panic_with_error!(&env, OracleError::Unauthorized);
        }

        if storage::get_asset_feed(&env, &asset).is_some() {
            soroban_sdk::panic_with_error!(&env, OracleError::MappedAsset);
        }
        if price <= 0 {
            soroban_sdk::panic_with_error!(&env, OracleError::InvalidPrice);
        }
        if timestamp == 0 {
            soroban_sdk::panic_with_error!(&env, OracleError::InvalidTimestamp);
        }

        if let Some(existing) = storage::get_price(&env, &asset) {
            if timestamp <= existing.timestamp {
                soroban_sdk::panic_with_error!(&env, OracleError::InvalidTimestamp);
            }
        }

        if timestamp > env.ledger().timestamp() {
            soroban_sdk::panic_with_error!(&env, OracleError::InvalidTimestamp);
        }

        let data = PriceData {
            price,
            timestamp,
            write_timestamp: env.ledger().timestamp(),
        };
        storage::set_price(&env, &asset, &data);

        events::PriceUpdated {
            asset,
            price,
            timestamp,
        }
        .publish(&env);
    }

    pub fn get_admin(env: Env) -> Option<Address> {
        storage::get_admin(&env)
    }

    pub fn get_staleness_threshold(env: Env) -> u64 {
        match storage::get_staleness_threshold(&env) {
            Some(t) => t,
            None => soroban_sdk::panic_with_error!(&env, OracleError::NotInitialized),
        }
    }

    pub fn set_staleness_threshold(env: Env, threshold: u64) {
        let admin = admin_or_panic(&env);
        admin.require_auth();

        if threshold == 0 {
            soroban_sdk::panic_with_error!(&env, OracleError::InvalidThreshold);
        }

        storage::set_staleness_threshold(&env, threshold);

        events::StalenessThresholdUpdated { threshold }.publish(&env);
    }

    pub fn set_admin(env: Env, new_admin: Address) {
        let current_admin = admin_or_panic(&env);
        current_admin.require_auth();

        if current_admin == new_admin {
            soroban_sdk::panic_with_error!(&env, OracleError::AlreadyAdmin);
        }

        storage::set_admin(&env, &new_admin);

        events::AdminChanged {
            old_admin: current_admin,
            new_admin,
        }
        .publish(&env);
    }

    pub fn add_authorized_feeder(env: Env, feeder: Address) {
        let admin = admin_or_panic(&env);
        admin.require_auth();

        if storage::is_authorized_feeder(&env, &feeder) {
            soroban_sdk::panic_with_error!(&env, OracleError::AlreadyAuthorized);
        }

        storage::set_authorized_feeder(&env, &feeder);

        events::FeederAdded { feeder }.publish(&env);
    }

    pub fn remove_authorized_feeder(env: Env, feeder: Address) {
        let admin = admin_or_panic(&env);
        admin.require_auth();

        if !storage::has_authorized_feeder(&env, &feeder) {
            soroban_sdk::panic_with_error!(&env, OracleError::FeederNotFound);
        }

        storage::remove_authorized_feeder(&env, &feeder);

        events::FeederRemoved { feeder }.publish(&env);
    }

    pub fn is_authorized_feeder(env: Env, feeder: Address) -> bool {
        storage::is_authorized_feeder(&env, &feeder)
    }

    pub fn get_prices(
        env: Env,
        feed_ids: Vec<Symbol>,
        payload: Bytes,
    ) -> Result<(u64, Vec<i128>), OracleError> {
        oracle::pull::get_prices(env, feed_ids, payload)
    }

    pub fn write_prices(
        env: Env,
        caller: Address,
        feed_ids: Vec<Symbol>,
        payload: Bytes,
    ) -> Result<(), OracleError> {
        oracle::push::write_prices(env, caller, feed_ids, payload)
    }

    pub fn read_prices(env: Env, feed_ids: Vec<Symbol>) -> Result<Vec<PriceData>, OracleError> {
        oracle::push::read_prices(env, feed_ids)
    }

    pub fn set_redstone_config(
        env: Env,
        caller: Address,
        signers: Vec<Bytes>,
        threshold: u32,
    ) -> Result<(), OracleError> {
        let admin = match storage::get_admin(&env) {
            Some(addr) => addr,
            None => return Err(OracleError::NotInitialized),
        };
        if caller != admin {
            return Err(OracleError::Unauthorized);
        }
        caller.require_auth();

        if threshold == 0 || threshold > signers.len() || threshold > (u8::MAX as u32) {
            return Err(OracleError::InvalidThreshold);
        }

        let mut seen = soroban_sdk::Map::new(&env);
        for signer in signers.iter() {
            if signer.len() != 20 || seen.contains_key(signer.clone()) {
                return Err(OracleError::InvalidSigner);
            }
            seen.set(signer, ());
        }

        oracle::storage::set_redstone_signers(&env, &signers);
        oracle::storage::set_redstone_threshold(&env, threshold);
        Ok(())
    }

    pub fn get_redstone_config(env: Env) -> Result<(Vec<Bytes>, u32), OracleError> {
        if !oracle::storage::is_redstone_initialized(&env) {
            return Err(OracleError::NotInitialized);
        }
        let signers = oracle::storage::get_redstone_signers(&env).unwrap_or(Vec::new(&env));
        let threshold = oracle::storage::get_redstone_threshold(&env).unwrap_or(0);
        Ok((signers, threshold))
    }
}

#[cfg(test)]
mod tests;
