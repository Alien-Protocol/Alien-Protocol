use crate::types::{
    PriceData, PriceSource, RedStoneFeed, RedStonePriceData, Sep40Asset, SourceConfig,
};
use crate::{oracle, storage, DataKey, OracleError};
use soroban_sdk::{vec, Address, Env, IntoVal, Map, Symbol, Vec};

const MAX_DECIMALS: u32 = 18;

pub fn get_providers(env: &Env) -> Map<Symbol, Address> {
    env.storage()
        .instance()
        .get(&DataKey::Providers)
        .unwrap_or(Map::new(env))
}

pub fn store_providers(env: &Env, providers: &Map<Symbol, Address>) -> Result<(), OracleError> {
    let redstone = Symbol::new(env, "redstone");
    let reflector = Symbol::new(env, "reflector");
    if providers.iter().any(|(name, address)| {
        (name != redstone && name != reflector) || address == env.current_contract_address()
    }) {
        return Err(OracleError::InvalidSourceConfig);
    }
    env.storage().instance().set(&DataKey::Providers, providers);
    Ok(())
}

fn provider_name(env: &Env, source: &PriceSource) -> Symbol {
    Symbol::new(
        env,
        match source {
            PriceSource::RedStone(_) => "redstone",
            PriceSource::Reflector(_) => "reflector",
        },
    )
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
    if sources.is_empty() || sources.len() > 2 || target_decimals > MAX_DECIMALS {
        return Err(OracleError::InvalidSourceConfig);
    }
    let providers = get_providers(env);
    let mut seen = Vec::new(env);
    for source in sources.iter() {
        let name = provider_name(env, &source);
        if !providers.contains_key(name.clone()) || seen.contains(&name) {
            return Err(OracleError::InvalidSourceConfig);
        }
        if let PriceSource::RedStone(RedStoneFeed::MultiFeed(_, decimals)) = source {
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
    let contract = get_providers(env).get(provider_name(env, &source))?;
    let feed = match source {
        PriceSource::RedStone(RedStoneFeed::MultiFeed(feed, decimals)) => {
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
        PriceSource::RedStone(RedStoneFeed::Sep40(feed)) | PriceSource::Reflector(feed) => feed,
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
    config
        .sources
        .iter()
        .filter_map(|source| observation(env, source, config.target_decimals))
        .max_by_key(|data| data.timestamp)
}

pub fn resolve(env: &Env, config: &SourceConfig) -> Option<PriceData> {
    let threshold = storage::get_staleness_threshold(env)?;
    config.sources.iter().find_map(|source| {
        let data = observation(env, source, config.target_decimals)?;
        (env.ledger().timestamp() - data.timestamp <= threshold).then_some(data)
    })
}
