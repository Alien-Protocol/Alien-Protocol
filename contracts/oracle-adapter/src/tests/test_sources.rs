use crate::types::{RedStonePriceData, Sep40PriceData};
use crate::{OracleContract, OracleContractClient, PriceSource, RedStoneFeed, Sep40Asset};
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::{contract, contractimpl, map, vec, Address, Env, String, Symbol, Vec, U256};

#[contract]
struct Sep40Provider;

#[contractimpl]
impl Sep40Provider {
    pub fn put(env: Env, asset: Sep40Asset, data: Option<Sep40PriceData>) {
        env.storage().instance().set(&asset, &data);
    }
    pub fn set_base(env: Env, base: Sep40Asset) {
        env.storage().instance().set(&0u32, &base);
    }
    pub fn base(env: Env) -> Sep40Asset {
        env.storage()
            .instance()
            .get(&0u32)
            .unwrap_or(Sep40Asset::Other(Symbol::new(&env, "USD")))
    }
    pub fn decimals(_env: Env) -> u32 {
        8
    }
    pub fn lastprice(env: Env, asset: Sep40Asset) -> Option<Sep40PriceData> {
        env.storage().instance().get(&asset).flatten()
    }
}

#[contract]
struct MultiFeedProvider;

#[contractimpl]
impl MultiFeedProvider {
    pub fn put(env: Env, data: RedStonePriceData) {
        env.storage().instance().set(&0u32, &data);
    }
    pub fn read_price_data(env: Env, feeds: Vec<String>) -> Vec<RedStonePriceData> {
        assert_eq!(feeds, vec![&env, String::from_str(&env, "BTC")]);
        vec![&env, env.storage().instance().get(&0u32).unwrap()]
    }
}

/// A deliberately configurable provider used to exercise malformed adapter
/// responses.  Production RedStone adapters must return exactly one value.
#[contract]
struct VariableMultiFeedProvider;

#[contractimpl]
impl VariableMultiFeedProvider {
    pub fn set(env: Env, values: Vec<RedStonePriceData>) {
        env.storage().instance().set(&0u32, &values);
    }

    pub fn read_price_data(env: Env, _feeds: Vec<String>) -> Vec<RedStonePriceData> {
        env.storage()
            .instance()
            .get(&0u32)
            .unwrap_or_else(|| Vec::new(&env))
    }
}

fn setup() -> (
    Env,
    OracleContractClient<'static>,
    Address,
    Address,
    Address,
    Address,
) {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1000);
    let admin = Address::generate(&env);
    let asset = Address::generate(&env);
    let redstone = env.register(Sep40Provider, ());
    let reflector = env.register(Sep40Provider, ());
    for (address, price) in [(&redstone, 150_000_000), (&reflector, 250_000_000)] {
        Sep40ProviderClient::new(&env, address).put(
            &Sep40Asset::Stellar(asset.clone()),
            &Some(Sep40PriceData {
                price,
                timestamp: 950,
            }),
        );
    }
    let id = env.register(OracleContract, (&admin,));
    let oracle = OracleContractClient::new(&env, &id);
    oracle.initialize(
        &admin,
        &300,
        &map![
            &env,
            (Symbol::new(&env, "redstone"), redstone.clone()),
            (Symbol::new(&env, "reflector"), reflector.clone())
        ],
    );
    oracle.set_rwa_feed(
        &asset,
        &7,
        &RedStoneFeed::Sep40(Sep40Asset::Stellar(asset.clone())),
        &Sep40Asset::Stellar(asset.clone()),
    );
    (env, oracle, admin, asset, redstone, reflector)
}

#[test]
fn default_order_is_redstone_then_reflector_and_all_stale_fails_closed() {
    let (env, oracle, admin, asset, redstone, _) = setup();
    assert_eq!(oracle.get_price_or_fail(&asset).price, 15_000_000);
    Sep40ProviderClient::new(&env, &redstone).put(
        &Sep40Asset::Stellar(asset.clone()),
        &Some(Sep40PriceData {
            price: 150_000_000,
            timestamp: 699,
        }),
    );
    assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
    oracle.set_price(&admin, &asset, &99_000_000, &1000);
    env.ledger().set_timestamp(1251);
    let display = oracle.get_display_price(&asset).unwrap();
    assert_eq!((display.price, display.timestamp), (25_000_000, 950));
    assert!(oracle.get_price(&asset).is_none());
    assert!(oracle.try_get_price_or_fail(&asset).is_err());
}

#[test]
fn invalid_primary_values_and_wrong_base_fall_back() {
    let (env, oracle, _, asset, redstone, _) = setup();
    let provider = Sep40ProviderClient::new(&env, &redstone);
    for data in [
        None,
        Some(Sep40PriceData {
            price: 150_000_000,
            timestamp: 1001,
        }),
        Some(Sep40PriceData {
            price: 150_000_000,
            timestamp: 0,
        }),
        Some(Sep40PriceData {
            price: 0,
            timestamp: 950,
        }),
        Some(Sep40PriceData {
            price: -1,
            timestamp: 950,
        }),
        Some(Sep40PriceData {
            price: 1,
            timestamp: 950,
        }),
    ] {
        provider.put(&Sep40Asset::Stellar(asset.clone()), &data);
        assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
    }
    provider.put(
        &Sep40Asset::Stellar(asset.clone()),
        &Some(Sep40PriceData {
            price: 150_000_000,
            timestamp: 950,
        }),
    );
    provider.set_base(&Sep40Asset::Other(Symbol::new(&env, "EUR")));
    assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
}

#[test]
fn provider_updates_require_admin_and_only_supported_names_are_accepted() {
    let (env, oracle, admin, asset, _, reflector) = setup();
    let name = Symbol::new(&env, "redstone");
    env.set_auths(&[]);
    assert!(oracle.try_set_provider(&name, &reflector).is_err());
    assert!(oracle
        .try_set_rwa_feed(
            &asset,
            &7,
            &RedStoneFeed::Sep40(Sep40Asset::Stellar(asset.clone())),
            &Sep40Asset::Stellar(asset.clone())
        )
        .is_err());
    env.mock_all_auths();
    oracle.set_provider(&name, &reflector);
    assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
    assert!(oracle
        .try_set_provider(&Symbol::new(&env, "band"), &reflector)
        .is_err());
    assert!(oracle.try_set_provider(&name, &oracle.address).is_err());
    let id = env.register(OracleContract, (&admin,));
    let other = OracleContractClient::new(&env, &id);
    assert!(other
        .try_initialize(
            &admin,
            &300,
            &map![&env, (Symbol::new(&env, "other"), reflector)]
        )
        .is_err());
}

#[test]
fn missing_provider_and_duplicate_sources_are_rejected() {
    let (env, oracle, admin, asset, _, _) = setup();
    let source = PriceSource::Reflector(Sep40Asset::Stellar(asset.clone()));
    assert!(oracle
        .try_set_price_sources(&admin, &asset, &7, &vec![&env, source.clone(), source])
        .is_err());
    let id = env.register(OracleContract, (&admin,));
    let other = OracleContractClient::new(&env, &id);
    other.initialize(&admin, &300, &map![&env]);
    assert!(other
        .try_set_rwa_feed(
            &asset,
            &7,
            &RedStoneFeed::Sep40(Sep40Asset::Stellar(asset.clone())),
            &Sep40Asset::Stellar(asset.clone())
        )
        .is_err());
}

#[test]
fn unknown_feed_and_failed_contract_fall_back() {
    let (env, oracle, _, asset, _, _) = setup();
    oracle.set_rwa_feed(
        &asset,
        &7,
        &RedStoneFeed::Sep40(Sep40Asset::Other(Symbol::new(&env, "MISSING"))),
        &Sep40Asset::Stellar(asset.clone()),
    );
    assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
    oracle.set_provider(&Symbol::new(&env, "redstone"), &Address::generate(&env));
    assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
}

#[test]
fn multifeed_reads_original_timestamp_and_rejects_invalid_observations() {
    let (env, oracle, _, asset, _, _) = setup();
    let address = env.register(MultiFeedProvider, ());
    let provider = MultiFeedProviderClient::new(&env, &address);
    oracle.set_provider(&Symbol::new(&env, "redstone"), &address);
    oracle.set_rwa_feed(
        &asset,
        &7,
        &RedStoneFeed::MultiFeed(String::from_str(&env, "BTC"), 8),
        &Sep40Asset::Stellar(asset.clone()),
    );
    provider.put(&RedStonePriceData {
        price: U256::from_u128(&env, 6_000_000_000_000),
        package_timestamp: 950_123,
        write_timestamp: 960_000,
    });
    let price = oracle.get_price_or_fail(&asset);
    assert_eq!(price.price, 600_000_000_000);
    assert_eq!(price.timestamp, 950);
    assert_eq!(price.write_timestamp, 960);
    for (timestamp, value) in [
        (699_000, 100),
        (1_000_001, 100),
        (0, 100),
        (950_000, 0),
        (950_000, u128::MAX),
        (950_000, 1),
    ] {
        provider.put(&RedStonePriceData {
            price: U256::from_u128(&env, value),
            package_timestamp: timestamp,
            write_timestamp: 1_000_000,
        });
        assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
    }
}

#[test]
fn source_configuration_rejects_empty_duplicate_and_out_of_range_values() {
    let (env, oracle, admin, asset, _, _) = setup();
    let redstone = PriceSource::RedStone(RedStoneFeed::Sep40(Sep40Asset::Stellar(asset.clone())));
    let reflector = PriceSource::Reflector(Sep40Asset::Stellar(asset.clone()));

    assert!(oracle
        .try_set_price_sources(&admin, &asset, &7, &vec![&env])
        .is_err());
    assert!(oracle
        .try_set_price_sources(
            &admin,
            &asset,
            &7,
            &vec![&env, redstone.clone(), redstone.clone()]
        )
        .is_err());
    assert!(oracle
        .try_set_price_sources(&admin, &asset, &19, &vec![&env, reflector.clone()])
        .is_err());
    assert!(oracle
        .try_set_price_sources(
            &admin,
            &asset,
            &7,
            &vec![
                &env,
                PriceSource::RedStone(RedStoneFeed::MultiFeed(String::from_str(&env, "BTC"), 19,)),
            ]
        )
        .is_err());
}

#[test]
fn source_configuration_persists_order_and_precision() {
    let (env, oracle, admin, asset, _, _) = setup();
    oracle.set_price_sources(
        &admin,
        &asset,
        &7,
        &vec![
            &env,
            PriceSource::RedStone(RedStoneFeed::Sep40(Sep40Asset::Stellar(asset.clone()))),
            PriceSource::Reflector(Sep40Asset::Stellar(asset.clone())),
        ],
    );
    let config = oracle.get_price_sources(&asset).unwrap();
    assert_eq!(config.target_decimals, 7);
    assert_eq!(config.sources.len(), 2);
}

#[test]
fn multifeed_rejects_empty_and_multiple_values_instead_of_selecting_one() {
    let (env, oracle, _, asset, _, reflector) = setup();
    let provider_id = env.register(VariableMultiFeedProvider, ());
    let provider = VariableMultiFeedProviderClient::new(&env, &provider_id);
    oracle.set_provider(&Symbol::new(&env, "redstone"), &provider_id);
    oracle.set_rwa_feed(
        &asset,
        &7,
        &RedStoneFeed::MultiFeed(String::from_str(&env, "BTC"), 8),
        &Sep40Asset::Stellar(asset.clone()),
    );

    provider.set(&Vec::new(&env));
    assert!(oracle.get_price(&asset).is_some()); // Reflector fallback is used.

    provider.set(&vec![
        &env,
        RedStonePriceData {
            price: U256::from_u128(&env, 100_000_000),
            package_timestamp: 950_000,
            write_timestamp: 950_000,
        },
        RedStonePriceData {
            price: U256::from_u128(&env, 200_000_000),
            package_timestamp: 950_000,
            write_timestamp: 950_000,
        },
    ]);
    assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
    assert_eq!(
        reflector,
        oracle
            .get_providers()
            .get(Symbol::new(&env, "reflector"))
            .unwrap()
    );
}

#[test]
fn multifeed_rejects_future_write_timestamp_and_uses_fallback() {
    let (env, oracle, _, asset, _, _) = setup();
    let provider_id = env.register(VariableMultiFeedProvider, ());
    let provider = VariableMultiFeedProviderClient::new(&env, &provider_id);
    oracle.set_provider(&Symbol::new(&env, "redstone"), &provider_id);
    oracle.set_rwa_feed(
        &asset,
        &7,
        &RedStoneFeed::MultiFeed(String::from_str(&env, "BTC"), 8),
        &Sep40Asset::Stellar(asset.clone()),
    );
    provider.set(&vec![
        &env,
        RedStonePriceData {
            price: U256::from_u128(&env, 100_000_000),
            package_timestamp: 950_000,
            write_timestamp: 1_000_001,
        },
    ]);
    assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
}
