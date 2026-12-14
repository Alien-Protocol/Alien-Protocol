#![allow(unused)]
use soroban_sdk::{contracttype, Address, String, Symbol, Vec, U256};

pub use shared::PriceData;

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum Sep40Asset {
    Stellar(Address),
    Other(Symbol),
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct PriceSource {
    pub provider: Symbol,
    pub feed: ProviderFeed,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum ProviderFeed {
    Sep40(Sep40Asset),
    MultiFeed(String, u32),
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SourceConfig {
    pub target_decimals: u32,
    pub sources: Vec<PriceSource>,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct Sep40PriceData {
    pub price: i128,
    pub timestamp: u64,
}

/// Wire format from RedStone's official Stellar connector. Times are milliseconds.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct RedStonePriceData {
    pub price: U256,
    pub package_timestamp: u64,
    pub write_timestamp: u64,
}

#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Providers,
    ProviderOrder,
    Price(Address),
    Admin,
    StalenessThreshold,
    AuthorizedFeeder(Address),
    AssetFeed(Address),
    FeedAssets(Symbol),
    SourceConfig(Address),
}
