use crate::types::{RedStonePriceData, Sep40PriceData};
use crate::{OracleContract, OracleContractClient, PriceSource, ProviderFeed, Sep40Asset};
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
    oracle.set_test_feeds(
        &env,
        &asset,
        &7,
        &ProviderFeed::Sep40(Sep40Asset::Stellar(asset.clone())),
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
fn provider_updates_require_admin_and_registry_is_bounded() {
    let (env, oracle, admin, asset, _, reflector) = setup();
    let name = Symbol::new(&env, "redstone");
    env.set_auths(&[]);
    assert!(oracle.try_set_provider(&name, &reflector).is_err());
    assert!(oracle
        .try_set_test_feeds(
            &env,
            &asset,
            &7,
            &ProviderFeed::Sep40(Sep40Asset::Stellar(asset.clone())),
            &Sep40Asset::Stellar(asset.clone())
        )
        .is_err());
    env.mock_all_auths();
    oracle.set_provider(&name, &reflector);
    assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
    oracle.set_provider(&Symbol::new(&env, "custom"), &reflector);
    oracle.set_provider(&Symbol::new(&env, "fourth"), &reflector);
    assert!(oracle
        .try_set_provider(&Symbol::new(&env, "fifth"), &reflector)
        .is_err());
    assert!(oracle.try_set_provider(&name, &oracle.address).is_err());
    let id = env.register(OracleContract, (&admin,));
    let other = OracleContractClient::new(&env, &id);
    other.initialize(
        &admin,
        &300,
        &map![&env, (Symbol::new(&env, "other"), reflector)],
    );
}

#[test]
fn missing_provider_and_duplicate_sources_are_rejected() {
    let (env, oracle, admin, asset, _, _) = setup();
    let source = secondary(&env, Sep40Asset::Stellar(asset.clone()));
    assert!(oracle
        .try_set_price_sources(&admin, &asset, &7, &vec![&env, source.clone(), source])
        .is_err());
    let id = env.register(OracleContract, (&admin,));
    let other = OracleContractClient::new(&env, &id);
    other.initialize(&admin, &300, &map![&env]);
    assert!(other
        .try_set_test_feeds(
            &env,
            &asset,
            &7,
            &ProviderFeed::Sep40(Sep40Asset::Stellar(asset.clone())),
            &Sep40Asset::Stellar(asset.clone())
        )
        .is_err());
}

#[test]
fn unknown_feed_and_failed_contract_fall_back() {
    let (env, oracle, _, asset, _, _) = setup();
    oracle.set_test_feeds(
        &env,
        &asset,
        &7,
        &ProviderFeed::Sep40(Sep40Asset::Other(Symbol::new(&env, "MISSING"))),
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
    oracle.set_test_feeds(
        &env,
        &asset,
        &7,
        &ProviderFeed::MultiFeed(String::from_str(&env, "BTC"), 8),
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
    let redstone = primary(
        &env,
        ProviderFeed::Sep40(Sep40Asset::Stellar(asset.clone())),
    );
    let reflector = secondary(&env, Sep40Asset::Stellar(asset.clone()));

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
                primary(
                    &env,
                    ProviderFeed::MultiFeed(String::from_str(&env, "BTC"), 19,)
                ),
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
            primary(
                &env,
                ProviderFeed::Sep40(Sep40Asset::Stellar(asset.clone())),
            ),
            secondary(&env, Sep40Asset::Stellar(asset.clone())),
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
    oracle.set_test_feeds(
        &env,
        &asset,
        &7,
        &ProviderFeed::MultiFeed(String::from_str(&env, "BTC"), 8),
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
    oracle.set_test_feeds(
        &env,
        &asset,
        &7,
        &ProviderFeed::MultiFeed(String::from_str(&env, "BTC"), 8),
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

fn primary(env: &Env, feed: ProviderFeed) -> PriceSource {
    PriceSource {
        provider: Symbol::new(env, "redstone"),
        feed,
    }
}
fn secondary(env: &Env, feed: Sep40Asset) -> PriceSource {
    PriceSource {
        provider: Symbol::new(env, "reflector"),
        feed: ProviderFeed::Sep40(feed),
    }
}

trait TestFeeds {
    fn try_set_test_feeds(
        &self,
        env: &Env,
        asset: &Address,
        decimals: &u32,
        first: &ProviderFeed,
        second: &Sep40Asset,
    ) -> Result<(), ()>;
    fn set_test_feeds(
        &self,
        env: &Env,
        asset: &Address,
        decimals: &u32,
        first: &ProviderFeed,
        second: &Sep40Asset,
    ) {
        self.try_set_test_feeds(env, asset, decimals, first, second)
            .unwrap();
    }
}
impl TestFeeds for OracleContractClient<'_> {
    fn try_set_test_feeds(
        &self,
        env: &Env,
        asset: &Address,
        decimals: &u32,
        first: &ProviderFeed,
        second: &Sep40Asset,
    ) -> Result<(), ()> {
        self.try_set_price_sources(
            &self.get_admin().unwrap(),
            asset,
            decimals,
            &vec![
                env,
                primary(env, first.clone()),
                secondary(env, second.clone()),
            ],
        )
        .map_err(|_| ())?
        .map_err(|_| ())
    }
}

#[test]
fn registry_order_removal_and_third_provider_fallback() {
    let (env, oracle, admin, asset, first, second) = setup();
    let name = Symbol::new(&env, "aaa_custom");
    let third = env.register(Sep40Provider, ());
    Sep40ProviderClient::new(&env, &third).put(
        &Sep40Asset::Stellar(asset.clone()),
        &Some(Sep40PriceData {
            price: 350_000_000,
            timestamp: 950,
        }),
    );
    oracle.set_provider(&name, &third);
    let custom = PriceSource {
        provider: name.clone(),
        feed: ProviderFeed::Sep40(Sep40Asset::Stellar(asset.clone())),
    };
    // Deliberately reverse asset config: registry insertion order wins.
    oracle.set_price_sources(
        &admin,
        &asset,
        &7,
        &vec![
            &env,
            custom,
            secondary(&env, Sep40Asset::Stellar(asset.clone())),
            primary(
                &env,
                ProviderFeed::Sep40(Sep40Asset::Stellar(asset.clone())),
            ),
        ],
    );
    assert_eq!(
        oracle.get_provider_order(),
        vec![
            &env,
            Symbol::new(&env, "redstone"),
            Symbol::new(&env, "reflector"),
            name.clone()
        ]
    );
    assert_eq!(oracle.get_price_or_fail(&asset).price, 15_000_000);
    for provider in [first, second] {
        Sep40ProviderClient::new(&env, &provider).put(&Sep40Asset::Stellar(asset.clone()), &None);
    }
    assert_eq!(oracle.get_price_or_fail(&asset).price, 35_000_000);
    env.set_auths(&[]);
    assert!(oracle.try_remove_provider(&name).is_err());
    env.mock_all_auths();
    oracle.remove_provider(&name);
    assert!(oracle.get_price(&asset).is_none());
    assert!(oracle.get_display_price(&asset).is_none());
    assert!(oracle.try_remove_provider(&name).is_err());
    oracle.set_provider(&name, &third);
    assert_eq!(oracle.get_provider_order().last(), Some(name));
    assert_eq!(oracle.get_price_or_fail(&asset).price, 35_000_000);
}

#[test]
fn upgrade_requires_admin_and_uploaded_wasm() {
    let (env, oracle, _, _, _, _) = setup();
    let hash = soroban_sdk::BytesN::from_array(&env, &[0; 32]);
    env.set_auths(&[]);
    assert!(oracle.try_upgrade(&hash).is_err());
    env.mock_all_auths();
    assert!(oracle.try_upgrade(&hash).is_err());
    assert_eq!(oracle.get_providers().len(), 2);
}

// Build the release WASM before running tests; CI builds both upgrade fixtures.
const ORACLE_WASM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../target/wasm32v1-none/release/oracle_adapter.wasm"
));

#[test]
fn upgrade_preserves_address_admin_and_provider_configuration() {
    let (env, oracle, admin, asset, _, _) = setup();
    let address = oracle.address.clone();
    let providers = oracle.get_providers();
    let order = oracle.get_provider_order();
    let config = oracle.get_price_sources(&asset);
    let hash = env.deployer().upload_contract_wasm(ORACLE_WASM);
    // Reject an unauthorized upgrade even when the uploaded hash is valid.
    env.set_auths(&[]);
    assert!(oracle.try_upgrade(&hash).is_err());
    env.mock_all_auths();
    oracle.upgrade(&hash);
    let upgraded = OracleContractClient::new(&env, &address);
    assert_eq!(upgraded.get_admin(), Some(admin));
    assert_eq!(upgraded.get_staleness_threshold(), 300);
    assert_eq!(upgraded.get_providers(), providers);
    assert_eq!(upgraded.get_provider_order(), order);
    assert_eq!(upgraded.get_price_sources(&asset), config);
    assert_eq!(upgraded.get_price_or_fail(&asset).price, 15_000_000);
    assert!(upgraded
        .try_initialize(&Address::generate(&env), &300, &map![&env])
        .is_err());
    upgraded.remove_provider(&Symbol::new(&env, "redstone"));
    assert_eq!(upgraded.get_price_or_fail(&asset).price, 25_000_000);
}

#[test]
fn removal_and_readdition_moves_primary_to_end() {
    let (env, oracle, _, asset, first, _) = setup();
    let name = Symbol::new(&env, "redstone");
    let original = oracle.get_provider_order();
    oracle.set_provider(&name, &first);
    assert_eq!(oracle.get_provider_order(), original);
    oracle.remove_provider(&name);
    assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
    oracle.set_provider(&name, &first);
    assert_eq!(
        oracle.get_provider_order(),
        vec![&env, Symbol::new(&env, "reflector"), name]
    );
    assert_eq!(oracle.get_price_or_fail(&asset).price, 25_000_000);
    oracle.remove_provider(&Symbol::new(&env, "reflector"));
    oracle.remove_provider(&Symbol::new(&env, "redstone"));
    assert!(oracle.get_price(&asset).is_none());
    assert!(oracle.try_get_price_or_fail(&asset).is_err());
}

#[test]
fn initialize_rejects_five_providers_and_self_reference() {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let id = env.register(OracleContract, (&admin,));
    let oracle = OracleContractClient::new(&env, &id);
    let mut providers = soroban_sdk::Map::new(&env);
    for name in ["one", "two", "three", "four", "five"] {
        providers.set(Symbol::new(&env, name), Address::generate(&env));
    }
    assert!(oracle.try_initialize(&admin, &300, &providers).is_err());
    assert!(oracle
        .try_initialize(&admin, &300, &map![&env, (Symbol::new(&env, "self"), id)])
        .is_err());
    oracle.initialize(&admin, &300, &map![&env]);
    assert!(oracle.get_providers().is_empty());
    assert!(oracle.get_provider_order().is_empty());
}

#[test]
fn four_providers_and_asset_sources_are_supported() {
    let (env, oracle, admin, asset, first, _) = setup();
    let third = Symbol::new(&env, "third");
    let fourth = Symbol::new(&env, "fourth");
    oracle.set_provider(&third, &first);
    oracle.set_provider(&fourth, &first);
    let feed = ProviderFeed::Sep40(Sep40Asset::Stellar(asset.clone()));
    let mut sources = vec![
        &env,
        primary(&env, feed.clone()),
        secondary(&env, Sep40Asset::Stellar(asset.clone())),
        PriceSource {
            provider: third.clone(),
            feed: feed.clone(),
        },
        PriceSource {
            provider: fourth.clone(),
            feed,
        },
    ];
    oracle.set_price_sources(&admin, &asset, &7, &sources);
    assert_eq!(oracle.get_providers().len(), 4);
    assert_eq!(oracle.get_price_sources(&asset).unwrap().sources.len(), 4);
    sources.push_back(sources.get(0).unwrap());
    assert!(oracle
        .try_set_price_sources(&admin, &asset, &7, &sources)
        .is_err());
    for name in [
        Symbol::new(&env, "redstone"),
        Symbol::new(&env, "reflector"),
        third,
    ] {
        oracle.remove_provider(&name);
    }
    assert_eq!(oracle.get_provider_order(), vec![&env, fourth]);
    assert_eq!(oracle.get_price_or_fail(&asset).price, 15_000_000);
}
