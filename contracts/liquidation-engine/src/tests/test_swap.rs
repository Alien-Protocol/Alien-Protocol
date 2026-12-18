#![cfg(test)]

//! Deterministic Soroswap router fixture exercising valid output, too little
//! output, wrong output asset and expiry. Rejected calls leave token balances
//! and allowances unchanged.

use soroban_sdk::testutils::{Address as _, Events};
use soroban_sdk::{contract, contractimpl, contracttype, token, Address, Env, Vec};

use super::super::*;
use crate::errors::EngineError;
use crate::swap::{swap, MAX_PATH_LENGTH, SoroswapRouter};

use shared::PROTOCOL_QUOTE_PRECISION;

// ---------------------------------------------------------------------------
// Mock Soroswap router fixture
// ---------------------------------------------------------------------------

#[contracttype]
#[derive(Clone)]
enum RouterKey {
    OutputAmount,
    OutputToken,
}

#[contract]
struct MockRouterContract;

#[contractimpl]
impl MockRouterContract {
    /// Configure the deterministic output the router will deliver on `swap`.
    pub fn set_output(env: Env, amount: i128, token: Address) {
        env.storage().persistent().set(&RouterKey::OutputAmount, &amount);
        env.storage().persistent().set(&RouterKey::OutputToken, &token);
    }

    /// Deterministic swap: pull `amount_in` of `path[0]` from the caller
    /// (engine) and deliver `output_amount` of `output_token` to `to`.
    pub fn swap(
        env: Env,
        amount_in: i128,
        _amount_out_min: i128,
        path: Vec<Address>,
        to: Address,
        _deadline: u64,
    ) {
        let router = env.current_contract_address();
        let caller = env.invoker();

        let input_token = path.front().expect("path must be non-empty");
        // spender = router (has allowance from engine), from = engine (caller), to = router
        token::Client::new(&env, &input_token)
            .transfer_from(&router, &caller, &router, &amount_in);

        let output_token = env
            .storage()
            .persistent()
            .get::<_, Address>(&RouterKey::OutputToken)
            .unwrap_or_else(|| path.last().expect("path must be non-empty").clone());
        let amount_out = env
            .storage()
            .persistent()
            .get::<_, i128>(&RouterKey::OutputAmount)
            .unwrap_or(0);
        token::Client::new(&env, &output_token).transfer(&router, &to, &amount_out);
    }
}

// ---------------------------------------------------------------------------
// Mock pool contract reporting the borrow asset
// ---------------------------------------------------------------------------

#[contracttype]
#[derive(Clone)]
enum PoolKey {
    BorrowAsset,
}

#[contract]
struct MockPoolContract;

#[contractimpl]
impl MockPoolContract {
    pub fn set_borrow_asset(env: Env, asset: Address) {
        env.storage().persistent().set(&PoolKey::BorrowAsset, &asset);
    }

    pub fn get_borrow_asset(env: Env) -> Option<Address> {
        env.storage().persistent().get(&PoolKey::BorrowAsset)
    }
}

// ---------------------------------------------------------------------------
// Test harness
// ---------------------------------------------------------------------------

const INPUT_AMOUNT: i128 = 43_200_000_000; // 43.2 input units at 7 decimals
const MIN_OUT: i128 = 40_000_000_000;     // 40.0 borrow units at 7 decimals
const VALID_OUTPUT: i128 = 40_000_000_000;
const TOO_LITTLE_OUTPUT: i128 = 39_000_000_000;

struct SwapCtx {
    env: Env,
    engine: LiquidationContractClient<'static>,
    engine_addr: Address,
    router: MockRouterContractClient<'static>,
    router_addr: Address,
    pool: MockPoolContractClient<'static>,
    pool_addr: Address,
    admin: Address,
    borrow_asset: Address,
    borrow_token: token::Client<'static>,
    input_token: Address,
    input_token_client: token::Client<'static>,
    wrong_asset: Address,
    wrong_asset_client: token::Client<'static>,
    path: Vec<Address>,
}

fn setup() -> SwapCtx {
    let env = Env::default();
    env.mock_all_auths_allowing_non_root_auth();
    env.ledger().set_timestamp(1_000);

    let admin = Address::generate(&env);

    let engine_id = env.register(LiquidationContract, (&admin,));
    let engine = LiquidationContractClient::new(&env, &engine_id);

    env.as_contract(&engine_id, || {
        crate::storage::set_admin(&env, &admin);
        crate::storage::set_vault(&env, &Address::generate(&env));
        crate::storage::set_pool(&env, &Address::generate(&env));
        crate::storage::set_oracle(&env, &Address::generate(&env));
    });

    // Bind the approved router.
    let router_id = env.register(MockRouterContract, ());
    let router = MockRouterContractClient::new(&env, &router_id);
    crate::storage::set_router(&env, &router_id);

    // Mock pool reporting the borrow asset.
    let pool_id = env.register(MockPoolContract, ());
    let pool = MockPoolContractClient::new(&env, &pool_id);
    env.as_contract(&engine_id, || {
        crate::storage::set_pool(&env, &pool_id);
    });

    let borrow_admin = Address::generate(&env);
    let borrow_asset = env
        .register_stellar_asset_contract_v2(borrow_admin.clone())
        .address();
    let borrow_token = token::Client::new(&env, &borrow_asset);
    token::StellarAssetClient::new(&env, &borrow_asset)
        .mint(&admin, &1_000_000_000_000);

    pool.set_borrow_asset(&borrow_asset);

    let input_admin = Address::generate(&env);
    let input_token = env
        .register_stellar_asset_contract_v2(input_admin.clone())
        .address();
    let input_token_client = token::Client::new(&env, &input_token);
    token::StellarAssetClient::new(&env, &input_token)
        .mint(&engine_id, &INPUT_AMOUNT * 2);

    let wrong_admin = Address::generate(&env);
    let wrong_asset = env
        .register_stellar_asset_contract_v2(wrong_admin.clone())
        .address();
    let wrong_asset_client = token::Client::new(&env, &wrong_asset);
    token::StellarAssetClient::new(&env, &wrong_asset)
        .mint(&router_id, &VALID_OUTPUT);

    // Fund the router with borrow asset so it can deliver valid output.
    token::StellarAssetClient::new(&env, &borrow_asset)
        .mint(&router_id, &VALID_OUTPUT);

    // path = [input_token, borrow_asset]
    let path = soroban_sdk::vec![&env, input_token.clone(), borrow_asset.clone()];

    SwapCtx {
        env,
        engine,
        engine_addr: engine_id,
        router,
        router_addr: router_id,
        pool,
        pool_addr: pool_id,
        admin,
        borrow_asset,
        borrow_token,
        input_token,
        input_token_client,
        wrong_asset,
        wrong_asset_client,
        path,
    }
}

mod tests {
    use super::*;

    // ------------------------------------------------------------------
    // valid output
    // ------------------------------------------------------------------

    #[test]
    fn test_swap_valid_output_returns_actual_out() {
        let ctx = setup();
        ctx.router.set_output(VALID_OUTPUT, ctx.borrow_asset.clone());

        let input_before = ctx.input_token_client.balance(&ctx.engine_addr);
        let out_before = ctx.borrow_token.balance(&ctx.engine_addr);

        let actual = swap(
            ctx.env.clone(),
            ctx.input_token.clone(),
            INPUT_AMOUNT,
            ctx.engine_addr.clone(),
            MIN_OUT,
            ctx.path.clone(),
            2_000,
        )
        .unwrap();

        assert_eq!(actual, VALID_OUTPUT);
        assert_eq!(
            ctx.input_token_client.balance(&ctx.engine_addr),
            input_before - INPUT_AMOUNT,
            "input token must be consumed"
        );
        assert_eq!(
            ctx.borrow_token.balance(&ctx.engine_addr),
            out_before + VALID_OUTPUT,
            "recipient must receive borrow asset"
        );
    }

    // ------------------------------------------------------------------
    // too little output
    // ------------------------------------------------------------------

    #[test]
    fn test_swap_too_little_output_rejected_balances_unchanged() {
        let ctx = setup();
        ctx.router.set_output(TOO_LITTLE_OUTPUT, ctx.borrow_asset.clone());

        let input_before = ctx.input_token_client.balance(&ctx.engine_addr);
        let out_before = ctx.borrow_token.balance(&ctx.engine_addr);
        let allowance_before = token::Client::new(&ctx.env, &ctx.input_token)
            .allowance(&ctx.engine_addr, &ctx.router_addr);

        let res = swap(
            ctx.env.clone(),
            ctx.input_token.clone(),
            INPUT_AMOUNT,
            ctx.engine_addr.clone(),
            MIN_OUT,
            ctx.path.clone(),
            2_000,
        );

        assert_eq!(res, Err(Ok(EngineError::SwapInsufficientOutput)));
        assert_eq!(ctx.input_token_client.balance(&ctx.engine_addr), input_before);
        assert_eq!(ctx.borrow_token.balance(&ctx.engine_addr), out_before);
        assert_eq!(
            token::Client::new(&ctx.env, &ctx.input_token)
                .allowance(&ctx.engine_addr, &ctx.router_addr),
            allowance_before,
            "allowance must be unchanged on rejection"
        );
    }

    // ------------------------------------------------------------------
    // wrong output asset (path does not end in borrow asset)
    // ------------------------------------------------------------------

    #[test]
    fn test_swap_wrong_output_asset_rejected() {
        let ctx = setup();
        let wrong_path =
            soroban_sdk::vec![&ctx.env, ctx.input_token.clone(), ctx.wrong_asset.clone()];

        let res = swap(
            ctx.env.clone(),
            ctx.input_token.clone(),
            INPUT_AMOUNT,
            ctx.engine_addr.clone(),
            MIN_OUT,
            wrong_path,
            2_000,
        );

        assert_eq!(res, Err(Ok(EngineError::SwapWrongOutputAsset)));
    }

    // ------------------------------------------------------------------
    // expiry
    // ------------------------------------------------------------------

    #[test]
    fn test_swap_expired_rejected() {
        let ctx = setup();
        ctx.router.set_output(VALID_OUTPUT, ctx.borrow_asset.clone());

        let res = swap(
            ctx.env.clone(),
            ctx.input_token.clone(),
            INPUT_AMOUNT,
            ctx.engine_addr.clone(),
            MIN_OUT,
            ctx.path.clone(),
            500, // now = 1000, deadline = 500 -> expired
        );

        assert_eq!(res, Err(Ok(EngineError::SwapExpired)));
    }

    // ------------------------------------------------------------------
    // path length
    // ------------------------------------------------------------------

    #[test]
    fn test_swap_empty_path_rejected() {
        let ctx = setup();
        let res = swap(
            ctx.env.clone(),
            ctx.input_token.clone(),
            INPUT_AMOUNT,
            ctx.engine_addr.clone(),
            MIN_OUT,
            Vec::new(&ctx.env),
            2_000,
        );
        assert_eq!(res, Err(Ok(EngineError::SwapInvalidPath)));
    }

    #[test]
    fn test_swap_path_too_long_rejected() {
        let ctx = setup();
        let mut long_path = soroban_sdk::vec![&ctx.env, ctx.input_token.clone()];
        for _ in 0..MAX_PATH_LENGTH {
            long_path.push_back(ctx.borrow_asset.clone());
        }
        let res = swap(
            ctx.env.clone(),
            ctx.input_token.clone(),
            INPUT_AMOUNT,
            ctx.engine_addr.clone(),
            MIN_OUT,
            long_path,
            2_000,
        );
        assert_eq!(res, Err(Ok(EngineError::SwapInvalidPath)));
    }

    // ------------------------------------------------------------------
    // not initialized (no router bound)
    // ------------------------------------------------------------------

    #[test]
    fn test_swap_no_router_bound_rejected() {
        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();
        env.ledger().set_timestamp(1_000);

        let admin = Address::generate(&env);
        let engine_id = env.register(LiquidationContract, (&admin,));
        env.as_contract(&engine_id, || {
            crate::storage::set_admin(&env, &admin);
            crate::storage::set_vault(&env, &Address::generate(&env));
            crate::storage::set_pool(&env, &Address::generate(&env));
            crate::storage::set_oracle(&env, &Address::generate(&env));
        });

        let input_admin = Address::generate(&env);
        let input_token = env
            .register_stellar_asset_contract_v2(input_admin.clone())
            .address();
        let borrow_asset = env
            .register_stellar_asset_contract_v2(Address::generate(&env))
            .address();
        let path = soroban_sdk::vec![&env, input_token.clone(), borrow_asset.clone()];

        let res = swap(env, input_token, INPUT_AMOUNT, engine_id, MIN_OUT, path, 2_000);
        assert_eq!(res, Err(Ok(EngineError::NotInitialized)));
    }
}
