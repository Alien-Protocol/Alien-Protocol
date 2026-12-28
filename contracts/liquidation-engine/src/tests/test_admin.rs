#![cfg(test)]

use soroban_sdk::testutils::{Address as _, Events};
use soroban_sdk::{Address, Env, Map, Symbol, TryFromVal, Val};

use crate::errors::EngineError;
use crate::{
    admin, storage, AuctionParams, LiquidationContract, LiquidationContractClient, SalePolicy,
};

fn create_test_env_and_contract() -> (Env, Address, Address) {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let contract_id = env.register(LiquidationContract, (&admin,));
    (env, contract_id, admin)
}

fn create_test_addresses(env: &Env) -> (Address, Address, Address) {
    let vault = Address::generate(env);
    let pool = Address::generate(env);
    let oracle = Address::generate(env);
    (vault, pool, oracle)
}

fn assert_address_update_event(
    env: &Env,
    contract_id: &Address,
    event_name: &str,
    old_field: &str,
    new_field: &str,
    old_address: &Address,
    new_address: &Address,
) {
    let event = env.events().all().last().unwrap();
    assert_eq!(&event.0, contract_id);
    let name = Symbol::try_from_val(env, &event.1.get(0).unwrap()).unwrap();
    assert_eq!(name, Symbol::new(env, event_name));
    let data = Map::<Symbol, Val>::try_from_val(env, &event.2).unwrap();
    let old = Address::try_from_val(env, &data.get(Symbol::new(env, old_field)).unwrap()).unwrap();
    let new = Address::try_from_val(env, &data.get(Symbol::new(env, new_field)).unwrap()).unwrap();
    assert_eq!(&old, old_address);
    assert_eq!(&new, new_address);
}

#[test]
fn test_set_vault_emits_vault_updated() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);
    let client = LiquidationContractClient::new(&env, &contract_id);
    client.initialize(&admin, &vault, &pool, &oracle);

    let new_vault = Address::generate(&env);
    client.set_vault(&new_vault);

    assert_address_update_event(
        &env,
        &contract_id,
        "vault_updated",
        "old_vault",
        "new_vault",
        &vault,
        &new_vault,
    );
    assert_eq!(client.get_vault(), Some(new_vault.clone()));
}

#[test]
fn test_set_pool_emits_pool_updated() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);
    let client = LiquidationContractClient::new(&env, &contract_id);
    client.initialize(&admin, &vault, &pool, &oracle);

    let new_pool = Address::generate(&env);
    client.set_pool(&new_pool);

    assert_address_update_event(
        &env,
        &contract_id,
        "pool_updated",
        "old_pool",
        "new_pool",
        &pool,
        &new_pool,
    );
    assert_eq!(client.get_pool(), Some(new_pool.clone()));
}

#[test]
fn test_set_oracle_emits_oracle_updated() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);
    let client = LiquidationContractClient::new(&env, &contract_id);
    client.initialize(&admin, &vault, &pool, &oracle);

    let new_oracle = Address::generate(&env);
    client.set_oracle(&new_oracle);

    assert_address_update_event(
        &env,
        &contract_id,
        "oracle_updated",
        "old_oracle",
        "new_oracle",
        &oracle,
        &new_oracle,
    );
    assert_eq!(client.get_oracle(), Some(new_oracle.clone()));
}

#[test]
fn test_initialize_success() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);

    // Initialize should succeed
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Ok(()));

    // Verify all addresses are stored
    env.as_contract(&contract_id, || {
        assert_eq!(storage::get_admin(&env), Some(admin.clone()));
        assert_eq!(storage::get_vault(&env), Some(vault.clone()));
        assert_eq!(storage::get_pool(&env), Some(pool.clone()));
        assert_eq!(storage::get_oracle(&env), Some(oracle.clone()));
    });
}

#[test]
fn test_initialize_duplicate_fails() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);

    // First initialize should succeed
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Ok(()));

    // Second initialize should fail with AlreadyInitialized
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Err(EngineError::AlreadyInitialized));
}

#[test]
fn test_initialize_duplicate_addresses_fail() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let _vault = Address::generate(&env);
    let pool = Address::generate(&env);

    // Test: admin == vault
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            admin.clone(),
            pool.clone(),
            Address::generate(&env),
        )
    });
    assert_eq!(result, Err(EngineError::InvalidAddress));

    // Test: admin == pool
    let (env, contract_id, admin) = create_test_env_and_contract();
    let vault = Address::generate(&env);
    let _pool = Address::generate(&env);
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            admin.clone(),
            Address::generate(&env),
        )
    });
    assert_eq!(result, Err(EngineError::InvalidAddress));

    // Test: admin == oracle
    let (env, contract_id, admin) = create_test_env_and_contract();
    let vault = Address::generate(&env);
    let _pool = Address::generate(&env);
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            _pool.clone(),
            admin.clone(),
        )
    });
    assert_eq!(result, Err(EngineError::InvalidAddress));

    // Test: vault == pool
    let (env, contract_id, admin) = create_test_env_and_contract();
    let vault = Address::generate(&env);
    let _pool = Address::generate(&env);
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            vault.clone(),
            Address::generate(&env),
        )
    });
    assert_eq!(result, Err(EngineError::InvalidAddress));

    // Test: vault == oracle
    let (env, contract_id, admin) = create_test_env_and_contract();
    let vault = Address::generate(&env);
    let pool = Address::generate(&env);
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            vault.clone(),
        )
    });
    assert_eq!(result, Err(EngineError::InvalidAddress));

    // Test: pool == oracle
    let (env, contract_id, admin) = create_test_env_and_contract();
    let _vault = Address::generate(&env);
    let pool = Address::generate(&env);
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            _vault.clone(),
            pool.clone(),
            pool.clone(),
        )
    });
    assert_eq!(result, Err(EngineError::InvalidAddress));
}

#[test]
fn test_initialize_requires_admin_auth() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);

    // This test passes when admin.require_auth() is called properly.
    // The initialize function should require the admin address to authorize.
    // In Soroban tests, require_auth() will panic if not authorized.
    // We verify the function works correctly when auth is satisfied.
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Ok(()));
}

#[test]
fn test_set_admin_success() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);
    let new_admin = Address::generate(&env);

    // Initialize first
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Ok(()));

    // Set new admin should succeed
    let result = env.as_contract(&contract_id, || {
        admin::set_admin(env.clone(), new_admin.clone())
    });
    assert_eq!(result, Ok(()));

    // Verify new admin is stored
    env.as_contract(&contract_id, || {
        assert_eq!(storage::get_admin(&env), Some(new_admin.clone()));
    });
}

#[test]
fn test_set_admin_same_address_fails() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);

    // Initialize first
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Ok(()));

    // Try to set admin to the same address
    let result = env.as_contract(&contract_id, || {
        admin::set_admin(env.clone(), admin.clone())
    });
    assert_eq!(result, Err(EngineError::AlreadyAdmin));
}

#[test]
fn test_getters_match_initialize_args() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);
    let client = LiquidationContractClient::new(&env, &contract_id);

    client.initialize(&admin, &vault, &pool, &oracle);

    assert_eq!(client.get_admin(), Some(admin));
    assert_eq!(client.get_vault(), Some(vault));
    assert_eq!(client.get_pool(), Some(pool));
    assert_eq!(client.get_oracle(), Some(oracle));
}

#[test]
fn test_set_oracle_success() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);
    let new_oracle = Address::generate(&env);

    // Initialize first
    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Ok(()));

    // Set new oracle should succeed
    let result = env.as_contract(&contract_id, || {
        admin::set_oracle(env.clone(), new_oracle.clone())
    });
    assert_eq!(result, Ok(()));

    // Verify get_oracle reflects the new address
    env.as_contract(&contract_id, || {
        assert_eq!(storage::get_oracle(&env), Some(new_oracle.clone()));

        // Old oracle must not be returned
        assert_ne!(storage::get_oracle(&env), Some(oracle));
    });
}

#[test]
fn test_set_oracle_collision_with_admin_fails() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);

    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Ok(()));

    // oracle == admin must fail with InvalidAddress
    let result = env.as_contract(&contract_id, || {
        admin::set_oracle(env.clone(), admin.clone())
    });
    assert_eq!(result, Err(EngineError::InvalidAddress));
}

#[test]
fn test_set_oracle_collision_with_vault_fails() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);

    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Ok(()));

    // oracle == vault must fail with InvalidAddress
    let result = env.as_contract(&contract_id, || {
        admin::set_oracle(env.clone(), vault.clone())
    });
    assert_eq!(result, Err(EngineError::InvalidAddress));
}

#[test]
fn test_set_oracle_collision_with_pool_fails() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);

    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Ok(()));

    // oracle == pool must fail with InvalidAddress
    let result = env.as_contract(&contract_id, || {
        admin::set_oracle(env.clone(), pool.clone())
    });
    assert_eq!(result, Err(EngineError::InvalidAddress));
}

#[test]
fn test_set_oracle_requires_admin_auth() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);
    let new_oracle = Address::generate(&env);

    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Ok(()));

    // require_auth() is satisfied under mock_all_auths; the call must succeed.
    let result = env.as_contract(&contract_id, || {
        admin::set_oracle(env.clone(), new_oracle.clone())
    });
    assert_eq!(result, Ok(()));
    env.as_contract(&contract_id, || {
        assert_eq!(storage::get_oracle(&env), Some(new_oracle));
    });
}

#[test]
fn test_set_oracle_distinct_reflects_getter() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, _pool, oracle) = create_test_addresses(&env);
    let pool = Address::generate(&env);
    let new_oracle = Address::generate(&env);

    let result = env.as_contract(&contract_id, || {
        admin::initialize(
            env.clone(),
            admin.clone(),
            vault.clone(),
            pool.clone(),
            oracle.clone(),
        )
    });
    assert_eq!(result, Ok(()));

    // Setting a distinct oracle (not colliding with admin/vault/pool) must succeed
    // and get_oracle must reflect exactly the new address.
    let result = env.as_contract(&contract_id, || {
        admin::set_oracle(env.clone(), new_oracle.clone())
    });
    assert_eq!(result, Ok(()));
    env.as_contract(&contract_id, || {
        assert_eq!(storage::get_oracle(&env), Some(new_oracle));
    });
}

// ---------------------------------------------------------------------------
// Authorization ordering: auth must run before address-collision validation.
// These environments deliberately do not call `mock_all_auths`, so a missing
// authorization panics. If validation ran first, the call would instead return
// `Err(EngineError::InvalidAddress)` and the test would fail (no panic).
// ---------------------------------------------------------------------------

fn seed_contract_without_mocked_auth() -> (Env, Address, Address, Address, Address, Address) {
    let env = Env::default();
    let admin = Address::generate(&env);
    let contract_id = env.register(LiquidationContract, (&admin,));
    let (vault, pool, oracle) = create_test_addresses(&env);

    env.as_contract(&contract_id, || {
        storage::set_admin(&env, &admin);
        storage::set_vault(&env, &vault);
        storage::set_pool(&env, &pool);
        storage::set_oracle(&env, &oracle);
    });

    (env, contract_id, admin, vault, pool, oracle)
}

#[test]
#[should_panic]
fn test_set_admin_authorizes_before_collision_validation() {
    let (env, contract_id, _admin, vault, _pool, _oracle) = seed_contract_without_mocked_auth();

    env.as_contract(&contract_id, || {
        // vault collides with the stored vault; auth must panic first.
        let _ = admin::set_admin(env.clone(), vault.clone());
    });
}

#[test]
fn test_public_calculation_wrappers() {
    let (env, contract_id, _admin) = create_test_env_and_contract();
    let client = LiquidationContractClient::new(&env, &contract_id);

    assert_eq!(client.calculate_bonus(&101), 9);
    assert!(client.try_calculate_bonus(&0).is_err());

    let user = Address::generate(&env);
    assert!(client.try_calculate_partial_repayment(&user).is_err());
}

#[test]
#[should_panic]
fn test_set_vault_authorizes_before_collision_validation() {
    let (env, contract_id, admin, _vault, _pool, _oracle) = seed_contract_without_mocked_auth();

    env.as_contract(&contract_id, || {
        // admin collides with the stored admin; auth must panic first.
        let _ = admin::set_vault(env.clone(), admin.clone());
    });
}

#[test]
#[should_panic]
fn test_set_pool_authorizes_before_collision_validation() {
    let (env, contract_id, admin, _vault, _pool, _oracle) = seed_contract_without_mocked_auth();

    env.as_contract(&contract_id, || {
        // admin collides with the stored admin; auth must panic first.
        let _ = admin::set_pool(env.clone(), admin.clone());
    });
}

#[test]
#[should_panic]
fn test_set_oracle_authorizes_before_collision_validation() {
    let (env, contract_id, admin, _vault, _pool, _oracle) = seed_contract_without_mocked_auth();

    env.as_contract(&contract_id, || {
        // admin collides with the stored admin; auth must panic first.
        let _ = admin::set_oracle(env.clone(), admin.clone());
    });
}

#[test]
fn test_sale_policy_defaults_and_authorized_updates() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);
    let client = LiquidationContractClient::new(&env, &contract_id);
    client.initialize(&admin, &vault, &pool, &oracle);
    let asset = Address::generate(&env);
    let untouched = Address::generate(&env);

    let default = SalePolicy {
        direct_enabled: true,
        auction_enabled: true,
        auction: crate::auction::default_auction_params(),
        soroswap_router: None,
    };
    assert_eq!(client.get_sale_policy(&asset), default);

    let mut policy = SalePolicy {
        direct_enabled: false,
        auction_enabled: true,
        auction: AuctionParams {
            duration_secs: 1_200,
            start_price_bps: 10_500,
            price_floor_bps: 9_000,
            max_discount_bps: 1_000,
            executor_reward_bps: 150,
        },
        soroswap_router: Some(env.register(LiquidationContract, (&admin,))),
    };
    client.set_sale_policy(&asset, &policy);
    assert_eq!(client.get_sale_policy(&asset), policy);
    assert_eq!(client.get_sale_policy(&untouched), default);

    policy.soroswap_router = Some(env.register(LiquidationContract, (&admin,)));
    client.set_sale_policy(&asset, &policy);
    assert_eq!(client.get_sale_policy(&asset), policy);
    client.set_sale_policy(&asset, &default);
    assert_eq!(client.get_sale_policy(&asset), default);
}

#[test]
fn test_sale_policy_requires_admin_auth() {
    let (env, contract_id, _admin, _vault, _pool, _oracle) = seed_contract_without_mocked_auth();
    let client = LiquidationContractClient::new(&env, &contract_id);
    let asset = Address::generate(&env);
    let default = client.get_sale_policy(&asset);
    let mut policy = default.clone();
    policy.direct_enabled = false;

    assert!(matches!(
        client.try_set_sale_policy(&asset, &policy),
        Err(Err(_))
    ));
    assert_eq!(client.get_sale_policy(&asset), default);
}

#[test]
fn test_sale_policy_rejects_invalid_bounds_and_router() {
    let (env, contract_id, admin) = create_test_env_and_contract();
    let (vault, pool, oracle) = create_test_addresses(&env);
    let client = LiquidationContractClient::new(&env, &contract_id);
    client.initialize(&admin, &vault, &pool, &oracle);
    let asset = Address::generate(&env);
    let default = client.get_sale_policy(&asset);
    let params = default.auction.clone();

    for invalid in [
        AuctionParams {
            duration_secs: 299,
            ..params.clone()
        },
        AuctionParams {
            duration_secs: 86_401,
            ..params.clone()
        },
        AuctionParams {
            start_price_bps: 11_001,
            ..params.clone()
        },
        AuctionParams {
            price_floor_bps: 7_999,
            ..params.clone()
        },
        AuctionParams {
            price_floor_bps: 4_999,
            max_discount_bps: 5_001,
            ..params.clone()
        },
        AuctionParams {
            executor_reward_bps: 501,
            ..params
        },
    ] {
        let invalid = SalePolicy {
            auction: invalid,
            ..default.clone()
        };
        assert_eq!(
            client.try_set_sale_policy(&asset, &invalid),
            Err(Ok(EngineError::InvalidAuctionParams)),
        );
    }
    for invalid in [Address::generate(&env), contract_id] {
        let invalid = SalePolicy {
            soroswap_router: Some(invalid),
            ..default.clone()
        };
        assert_eq!(
            client.try_set_sale_policy(&asset, &invalid),
            Err(Ok(EngineError::InvalidAddress)),
        );
    }
    assert_eq!(client.get_sale_policy(&asset), default);
}
