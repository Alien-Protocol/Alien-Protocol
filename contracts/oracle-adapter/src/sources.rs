use crate::types::{
    PriceData, PriceSource, ProviderFeed, RedStonePriceData, Sep40Asset, SourceConfig,
};
use crate::{oracle, storage, DataKey, OracleError};
use soroban_sdk::{vec, Address, Env, IntoVal, Map, Symbol, Vec};

const MAX_DECIMALS: u32 = 18;
const MAX_PROVIDERS: u32 = 4;

pub fn get_providers(env: &Env) -> Map<Symbol, Address> {
    env.storage()
        .instance()
        .get(&DataKey::Providers)
        .unwrap_or(Map::new(env))
}

pub fn store_providers(env: &Env, providers: &Map<Symbol, Address>) -> Result<(), OracleError> {
    if providers.len() > MAX_PROVIDERS
        || providers
            .iter()
            .any(|(_, address)| address == env.current_contract_address())
    {
        return Err(OracleError::InvalidSourceConfig);
    }
    let mut order = Vec::new(env);
    for name in provider_order(env).iter() {
        if providers.contains_key(name.clone()) {
            order.push_back(name);
        }
    }
    for (name, _) in providers.iter() {
        if !order.contains(&name) {
            order.push_back(name);
        }
    }
    env.storage().instance().set(&DataKey::Providers, providers);
    env.storage()
        .instance()
        .set(&DataKey::ProviderOrder, &order);
    Ok(())
}

pub fn provider_order(env: &Env) -> Vec<Symbol> {
    env.storage()
        .instance()
        .get(&DataKey::ProviderOrder)
        .unwrap_or(Vec::new(env))
}

fn ordered_sources(env: &Env, config: &SourceConfig) -> Vec<PriceSource> {
    let mut result = Vec::new(env);
    for name in provider_order(env).iter() {
        if let Some(source) = config.sources.iter().find(|source| source.provider == name) {
            result.push_back(source);
        }
    }
    result
}

pub fn set_sources(
    env: &Env,
    caller: &Address,
    asset: &Address,
    target_decimals: u32,
    sources: &Vec<PriceSource>,
) -> Result<(), OracleError> {
    if storage::get_admin(env) != Some(caller.clone()) {
        return Err(OracleError::Unauthorized);
    }
    caller.require_auth();
    if sources.is_empty() || sources.len() > MAX_PROVIDERS || target_decimals > MAX_DECIMALS {
        return Err(OracleError::InvalidSourceConfig);
    }
    let providers = get_providers(env);
    let mut seen = Vec::new(env);
    for source in sources.iter() {
        let name = source.provider.clone();
        if !providers.contains_key(name.clone()) || seen.contains(&name) {
            return Err(OracleError::InvalidSourceConfig);
        }
        if let ProviderFeed::MultiFeed(_, decimals) = source.feed {
            if decimals > MAX_DECIMALS {
                return Err(OracleError::InvalidSourceConfig);
            }
        }
        seen.push_back(name);
    }
    env.storage().persistent().set(
        &DataKey::SourceConfig(asset.clone()),
        &SourceConfig {
            target_decimals,
            sources: sources.clone(),
        },
    );
    Ok(())
}

pub fn get_sources(env: &Env, asset: &Address) -> Option<SourceConfig> {
    env.storage()
        .persistent()
        .get(&DataKey::SourceConfig(asset.clone()))
}

fn normalize(price: i128, from: u32, to: u32) -> Option<i128> {
    if price <= 0 || from > MAX_DECIMALS || to > MAX_DECIMALS {
        return None;
    }
    let scaled = if from < to {
        price.checked_mul(10_i128.checked_pow(to - from)?)?
    } else {
        price.checked_div(10_i128.checked_pow(from - to)?)?
    };
    (scaled > 0).then_some(scaled)
}

/// Reject future milliseconds before truncating to seconds.
fn seconds(env: &Env, milliseconds: u64) -> Option<u64> {
    (milliseconds > 0 && milliseconds <= env.ledger().timestamp().checked_mul(1000)?)
        .then_some(milliseconds / 1000)
}

fn read(env: &Env, source: PriceSource) -> Option<(PriceData, u32)> {
    let contract = get_providers(env).get(source.provider)?;
    let feed = match source.feed {
        ProviderFeed::MultiFeed(feed, decimals) => {
            let feeds = vec![env, feed];
            let result = env
                .try_invoke_contract::<Vec<RedStonePriceData>, soroban_sdk::Error>(
                    &contract,
                    &Symbol::new(env, "read_price_data"),
                    vec![env, feeds.into_val(env)],
                )
                .ok()?
                .ok()?;
            if result.len() != 1 {
                return None;
            }
            let data = result.get(0)?;
            return Some((
                PriceData {
                    price: oracle::processor::parse_price_be256(&data.price.to_be_bytes()).ok()?,
                    timestamp: seconds(env, data.package_timestamp)?,
                    write_timestamp: seconds(env, data.write_timestamp)?,
                },
                decimals,
            ));
        }
        ProviderFeed::Sep40(feed) => feed,
    };
    let provider = crate::sep40::PriceFeedClient::new(env, &contract);
    if provider.try_base().ok()?.ok()? != Sep40Asset::Other(Symbol::new(env, "USD")) {
        return None;
    }
    let decimals = provider.try_decimals().ok()?.ok()?;
    let data = provider.try_lastprice(&feed).ok()?.ok()??;
    Some((
        PriceData {
            price: data.price,
            timestamp: data.timestamp,
            write_timestamp: env.ledger().timestamp(),
        },
        decimals,
    ))
}

fn observation(env: &Env, source: PriceSource, target_decimals: u32) -> Option<PriceData> {
    let (mut data, decimals) = read(env, source)?;
    if data.timestamp == 0 || data.timestamp > env.ledger().timestamp() {
        return None;
    }
    data.price = normalize(data.price, decimals, target_decimals)?;
    Some(data)
}

pub fn latest_observation(env: &Env, config: &SourceConfig) -> Option<PriceData> {
    ordered_sources(env, config)
        .iter()
        .filter_map(|source| observation(env, source, config.target_decimals))
        .max_by_key(|data| data.timestamp)
}

pub fn resolve(env: &Env, config: &SourceConfig) -> Option<PriceData> {
    let threshold = storage::get_staleness_threshold(env)?;
    ordered_sources(env, config).iter().find_map(|source| {
        let data = observation(env, source, config.target_decimals)?;
        (env.ledger().timestamp() - data.timestamp <= threshold).then_some(data)
    })
}
