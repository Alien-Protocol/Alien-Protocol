#![cfg(test)]

//! Reproducible local Soroswap router simulation tests (#897).
//!
//! Models the primary-source `SoroswapRouter` ABI:
//! `swap_exact_tokens_for_tokens(amount_in, amount_out_min, path, to, deadline) -> Vec<i128>`
//! against real Stellar Asset Contracts (SACs) and verifies valid 1-hop / 2-hop
//! routes as well as unsupported route shapes.

use soroban_sdk::testutils::{Address as _, IssuerFlags, Ledger};
use soroban_sdk::{contract, contracterror, contractimpl, contracttype, token, Address, Env, Vec};

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum RouterError {
    DeadlineExpired = 1,
    InvalidPath = 2,
    DuplicatePathAsset = 3,
    InsufficientOutput = 4,
    InvalidAmount = 5,
    PoolNotConfigured = 6,
}

#[contracttype]
enum RouterKey {
    /// Pair rate in basis points (e.g. 9_970 = 0.997 output per 1.0 input after 0.3% fee).
    PairRateBps(Address, Address),
}

#[contract]
pub struct MockSoroswapRouter;

#[contractimpl]
impl MockSoroswapRouter {
    pub fn set_pair_rate(env: Env, token_in: Address, token_out: Address, rate_bps: i128) {
        env.storage()
            .instance()
            .set(&RouterKey::PairRateBps(token_in, token_out), &rate_bps);
    }

    /// Matches `SoroswapRouter::swap_exact_tokens_for_tokens`:
    /// `path[0]` is pulled from `to` (with `to`'s auth) and `path[last]` is delivered to `to`.
    pub fn swap_exact_tokens_for_tokens(
        env: Env,
        amount_in: i128,
        amount_out_min: i128,
        path: Vec<Address>,
        to: Address,
        deadline: u64,
    ) -> Result<Vec<i128>, RouterError> {
        if env.ledger().timestamp() > deadline {
            return Err(RouterError::DeadlineExpired);
        }
        if amount_in <= 0 || amount_out_min < 0 {
            return Err(RouterError::InvalidAmount);
        }
        if path.len() < 2 {
            return Err(RouterError::InvalidPath);
        }

        // Reject cyclic or duplicate-asset paths.
        for i in 0..path.len() {
            let a = path.get(i).unwrap();
            for j in (i + 1)..path.len() {
                if a == path.get(j).unwrap() {
                    return Err(RouterError::DuplicatePathAsset);
                }
            }
        }

        to.require_auth();

        let mut amounts = Vec::new(&env);
        amounts.push_back(amount_in);

        let mut current = amount_in;
        for i in 0..(path.len() - 1) {
            let hop_in = path.get(i).unwrap();
            let hop_out = path.get(i + 1).unwrap();
            let rate_bps: i128 = env
                .storage()
                .instance()
                .get(&RouterKey::PairRateBps(hop_in, hop_out))
                .ok_or(RouterError::PoolNotConfigured)?;
            current = current
                .checked_mul(rate_bps)
                .ok_or(RouterError::InvalidAmount)?
                / 10_000;
            amounts.push_back(current);
        }

        let actual_out = amounts.get(amounts.len() - 1).unwrap();
        if actual_out < amount_out_min {
            return Err(RouterError::InsufficientOutput);
        }

        let token_in = path.get(0).unwrap();
        let token_out = path.get(path.len() - 1).unwrap();
        let router = env.current_contract_address();

        token::Client::new(&env, &token_in).transfer(&to, &router, &amount_in);
        token::Client::new(&env, &token_out).transfer(&router, &to, &actual_out);

        Ok(amounts)
    }
}

struct RouterFixture {
    env: Env,
    router: MockSoroswapRouterClient<'static>,
    rwa: Address,
    xlm: Address,
    usdc: Address,
    executor: Address,
}

fn setup_router_fixture() -> RouterFixture {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000);

    let router_id = env.register(MockSoroswapRouter, ());
    let router = MockSoroswapRouterClient::new(&env, &router_id);

    let rwa_sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let xlm_sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let usdc_sac = env.register_stellar_asset_contract_v2(Address::generate(&env));

    let rwa = rwa_sac.address();
    let xlm = xlm_sac.address();
    let usdc = usdc_sac.address();

    let executor = Address::generate(&env);

    // Fund router liquidity and executor RWA input.
    token::StellarAssetClient::new(&env, &rwa).mint(&executor, &1_000_000_000); // 100.0000000 RWA
    token::StellarAssetClient::new(&env, &usdc).mint(&router_id, &5_000_000_000); // 500.0000000 USDC

    // 1-hop RWA -> USDC (0.3% fee => 9_970 bps), 2-hop RWA -> XLM -> USDC (9_970 bps each).
    router.set_pair_rate(&rwa, &usdc, &9_970);
    router.set_pair_rate(&rwa, &xlm, &9_970);
    router.set_pair_rate(&xlm, &usdc, &9_970);

    RouterFixture {
        env,
        router,
        rwa,
        xlm,
        usdc,
        executor,
    }
}

#[test]
fn soroswap_single_and_two_hop_routes_succeed_within_deadline() {
    let f = setup_router_fixture();
    let amount_in: i128 = 432_000_000; // 43.2000000 RWA
    let min_out: i128 = 400_000_000; // 40.0000000 USDC

    // 1-hop: RWA -> USDC
    let path_1hop = soroban_sdk::vec![&f.env, f.rwa.clone(), f.usdc.clone()];
    let amounts_1hop = f.router.swap_exact_tokens_for_tokens(
        &amount_in,
        &min_out,
        &path_1hop,
        &f.executor,
        &1_600,
    );
    assert_eq!(amounts_1hop.get(0).unwrap(), 432_000_000);
    assert_eq!(amounts_1hop.get(1).unwrap(), 430_704_000); // 43.0704000 USDC
    assert_eq!(
        token::Client::new(&f.env, &f.usdc).balance(&f.executor),
        430_704_000
    );

    // 2-hop: RWA -> XLM -> USDC
    let path_2hop = soroban_sdk::vec![&f.env, f.rwa.clone(), f.xlm.clone(), f.usdc.clone()];
    let amounts_2hop = f.router.swap_exact_tokens_for_tokens(
        &amount_in,
        &min_out,
        &path_2hop,
        &f.executor,
        &1_600,
    );
    assert_eq!(amounts_2hop.get(0).unwrap(), 432_000_000);
    assert_eq!(amounts_2hop.get(1).unwrap(), 430_704_000);
    assert_eq!(amounts_2hop.get(2).unwrap(), 429_411_888); // 42.9411888 USDC
    assert_eq!(
        token::Client::new(&f.env, &f.usdc).balance(&f.executor),
        430_704_000 + 429_411_888
    );
}

#[test]
fn soroswap_rejects_unsupported_route_shapes_atomically() {
    let f = setup_router_fixture();
    let amount_in: i128 = 432_000_000;
    let rwa_client = token::Client::new(&f.env, &f.rwa);
    let usdc_client = token::Client::new(&f.env, &f.usdc);
    let before_rwa = rwa_client.balance(&f.executor);
    let before_usdc = usdc_client.balance(&f.executor);

    // 1. Expired deadline (now = 1_601 > deadline = 1_600)
    f.env.ledger().set_timestamp(1_601);
    let valid_path = soroban_sdk::vec![&f.env, f.rwa.clone(), f.usdc.clone()];
    assert_eq!(
        f.router.try_swap_exact_tokens_for_tokens(
            &amount_in,
            &400_000_000,
            &valid_path,
            &f.executor,
            &1_600,
        ),
        Err(Ok(RouterError::DeadlineExpired))
    );
    f.env.ledger().set_timestamp(1_000);

    // 2. Slippage breach (actual_out 430_704_000 < min_out 440_000_000)
    assert_eq!(
        f.router.try_swap_exact_tokens_for_tokens(
            &amount_in,
            &440_000_000,
            &valid_path,
            &f.executor,
            &1_600,
        ),
        Err(Ok(RouterError::InsufficientOutput))
    );

    // 3. Single-asset path (len < 2)
    let short_path = soroban_sdk::vec![&f.env, f.rwa.clone()];
    assert_eq!(
        f.router.try_swap_exact_tokens_for_tokens(
            &amount_in,
            &400_000_000,
            &short_path,
            &f.executor,
            &1_600,
        ),
        Err(Ok(RouterError::InvalidPath))
    );

    // 4. Cyclic / duplicate-token path (RWA -> USDC -> RWA)
    let cyclic_path = soroban_sdk::vec![&f.env, f.rwa.clone(), f.usdc.clone(), f.rwa.clone()];
    assert_eq!(
        f.router.try_swap_exact_tokens_for_tokens(
            &amount_in,
            &400_000_000,
            &cyclic_path,
            &f.executor,
            &1_600,
        ),
        Err(Ok(RouterError::DuplicatePathAsset))
    );

    // 5. Unconfigured / missing pool path
    let unconfigured = Address::generate(&f.env);
    let missing_pool_path = soroban_sdk::vec![&f.env, f.rwa.clone(), unconfigured];
    assert_eq!(
        f.router.try_swap_exact_tokens_for_tokens(
            &amount_in,
            &400_000_000,
            &missing_pool_path,
            &f.executor,
            &1_600,
        ),
        Err(Ok(RouterError::PoolNotConfigured))
    );

    // 6. Issuer-restricted token where router lacks authorization
    let restricted_sac = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env));
    restricted_sac.issuer().set_flag(IssuerFlags::RequiredFlag);
    let restricted = restricted_sac.address();
    let restricted_admin = token::StellarAssetClient::new(&f.env, &restricted);
    restricted_admin.set_authorized(&f.executor, &true);
    restricted_admin.mint(&f.executor, &amount_in);
    f.router.set_pair_rate(&restricted, &f.usdc, &9_970);
    let restricted_path = soroban_sdk::vec![&f.env, restricted.clone(), f.usdc.clone()];
    assert!(f
        .router
        .try_swap_exact_tokens_for_tokens(
            &amount_in,
            &400_000_000,
            &restricted_path,
            &f.executor,
            &1_600,
        )
        .is_err());

    // All rejected routes preserve balances identically.
    assert_eq!(rwa_client.balance(&f.executor), before_rwa);
    assert_eq!(usdc_client.balance(&f.executor), before_usdc);
}
