//! Run the local oracle adapter against two Reflector Testnet feeds.
use kanatoko::soroban_sdk::{
    self, contracttype, map,
    testutils::{Address as _, Ledger},
    vec, Address, Symbol, Vec,
};
use kanatoko::{testnet, AutoRunner};

mod adapter {
    use kanatoko::soroban_sdk;

    soroban_sdk::contractimport!(file = "../../target/wasm32v1-none/release/oracle_adapter.wasm");
}

use adapter::{PriceSource, ProviderFeed, Sep40Asset};

const SNAPSHOT: &str = "target/reflector.json";
const MAX_AGE: u64 = 3_600;

#[contracttype]
#[derive(Clone)]
struct Quote {
    price: i128,
    timestamp: u64,
}

#[test]
#[ignore = "reads the two configured Testnet providers and writes the local snapshot"]
fn capture_reflector() {
    check_prices(testnet().cache(SNAPSHOT).refresh());
}

#[test]
fn only_fresh_usd_quotes_are_usable_for_pricing() {
    check_prices(testnet().cache(SNAPSHOT).offline());
}

fn check_prices(runner: AutoRunner) {
    let cex = std::env::var("REFLECTOR_CEX").expect("set REFLECTOR_CEX to the Testnet USD feed");
    let dex = std::env::var("REFLECTOR_DEX").expect("set REFLECTOR_DEX to the Testnet DEX feed");
    let result = runner
        .run(|fork| {
            fork.mock_all_auths();
            let env = fork.env();
            let admin = fork.local_account("oracle-admin");
            let id = fork.deploy(adapter::WASM, (admin.clone(),));
            let oracle = adapter::Client::new(env, &id);
            let cex = fork.contract(&cex);
            let dex = fork.contract(&dex);
            let reflector = Symbol::new(env, "reflector");
            let market = Symbol::new(env, "dex");
            oracle.initialize(
                &admin,
                &MAX_AGE,
                &map![
                    env,
                    (reflector.clone(), cex.clone()),
                    (market.clone(), dex.clone())
                ],
            );
            let configure = |asset: &Address, provider, key| {
                let source = PriceSource {
                    provider,
                    feed: ProviderFeed::Sep40(key),
                };
                oracle.set_price_sources(&admin, asset, &7, &vec![env, source]);
            };

            // Prove the DEX quote is fresh and positive before checking its base.
            let now = env.ledger().timestamp();
            let assets = fork.invoke::<Vec<Sep40Asset>>(&dex, "assets", ());
            let token = assets
                .iter()
                .find_map(|key| {
                    let Sep40Asset::Stellar(token) = &key else {
                        return None;
                    };
                    let quote = fork.invoke::<Option<Quote>>(&dex, "lastprice", (key.clone(),))?;
                    (quote.price > 0 && quote.timestamp <= now && now - quote.timestamp <= MAX_AGE)
                        .then(|| token.clone())
                })
                .expect("no fresh DEX quote in this ledger");
            assert!(matches!(
                fork.invoke::<Sep40Asset>(&dex, "base", ()),
                Sep40Asset::Stellar(_)
            ));
            configure(&token, market, Sep40Asset::Stellar(token.clone()));
            assert!(oracle.get_price(&token).is_none());
            assert!(oracle.get_display_price(&token).is_none());

            // USDC is keyed by symbol. Its local mapping needs no token deployment.
            let usdc = Address::generate(env);
            let key = Sep40Asset::Other(Symbol::new(env, "USDC"));
            assert_eq!(
                fork.invoke::<Sep40Asset>(&cex, "base", ()),
                Sep40Asset::Other(Symbol::new(env, "USD"))
            );
            assert_eq!(fork.invoke::<u32>(&cex, "decimals", ()), 14);
            let raw = fork
                .invoke::<Option<Quote>>(&cex, "lastprice", (key.clone(),))
                .expect("missing USDC observation");
            assert!(raw.price > 0 && raw.timestamp <= now && now - raw.timestamp <= MAX_AGE);
            configure(&usdc, reflector, key);

            let price = oracle.get_price_or_fail(&usdc);
            assert_eq!(price.price, raw.price / 10_000_000);
            assert_eq!(price.timestamp, raw.timestamp);

            // Age starts at observation time, which can precede the snapshot.
            env.ledger().set_timestamp(raw.timestamp + MAX_AGE);
            assert_eq!(oracle.get_price_or_fail(&usdc).price, price.price);
            env.ledger().set_timestamp(raw.timestamp + MAX_AGE + 1);
            assert!(oracle.get_price(&usdc).is_none());
            let display = oracle.get_display_price(&usdc).unwrap();
            assert_eq!(
                (display.price, display.timestamp),
                (price.price, price.timestamp)
            );
        })
        .expect("check Testnet provider IDs and run capture_reflector before replay");
    eprintln!(
        "Reflector Testnet ledger {}",
        result.fixture().provenance().ledger_sequence()
    );
}
