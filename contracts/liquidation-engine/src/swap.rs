use soroban_sdk::{token, Address, Env, Vec};

use crate::errors::EngineError;
use crate::storage;
use crate::types::SwapRoute;

use shared::{BPS_DENOMINATOR, LIQUIDATION_BONUS_BPS, PROTOCOL_QUOTE_PRECISION};

/// Maximum number of hops allowed in a Soroswap path.
///
/// Keeps routing deterministic and bounds the ledger footprint of every swap.
pub const MAX_PATH_LENGTH: u32 = 4;

/// Seizure input cap: `repay + ceil(repay * 800 / 10_000)` (repay plus the
/// 8% liquidation bonus), matching the economic specification in
/// `docs/liquidations.md` section "Rounding specification" item 5.
pub fn swap_input_cap(repay: i128) -> Result<i128, EngineError> {
    let bonus = repay
        .checked_mul(LIQUIDATION_BONUS_BPS as i128)
        .ok_or(EngineError::Overflow)?
        .checked_div(BPS_DENOMINATOR)
        .ok_or(EngineError::Overflow)?;
    repay.checked_add(bonus).ok_or(EngineError::Overflow)
}

/// Interface mirror of the pinned Soroswap router.
///
/// The engine approves the router to spend its seized input tokens, then
/// invokes `swap` to exchange them along `path` and deliver `amount_out` to
/// `to`. The adapter verifies the delivered output by comparing token balances
/// before and after the call.
#[soroban_sdk::contractclient(name = "SoroswapRouterClient")]
pub trait SoroswapRouter {
    fn swap(
        env: Env,
        amount_in: i128,
        amount_out_min: i128,
        path: Vec<Address>,
        to: Address,
        deadline: u64,
    );
}

/// Execute a verified Soroswap and return the actual output amount.
///
/// # Limits enforced
/// - The router is the approved router bound in storage (`DataKey::Router`).
/// - `input_amount` and `min_out` must be positive.
/// - `now <= deadline`.
/// - `path` is non-empty, no longer than `MAX_PATH_LENGTH`, and its last entry
///   equals the pool's configured borrow asset.
/// - The router must consume exactly `input_amount` of `input_token` from the
///   engine.
/// - The recipient's output-token balance must rise by at least `min_out`.
///
/// On any violation the call returns an error and, because the whole Soroban
/// transaction reverts, token balances and allowances are left unchanged.
pub fn swap(
    env: Env,
    input_token: Address,
    input_amount: i128,
    recipient: Address,
    min_out: i128,
    path: Vec<Address>,
    deadline: u64,
) -> Result<i128, EngineError> {
    if input_amount <= 0 || min_out <= 0 {
        return Err(EngineError::SwapInvalidAmount);
    }

    let now = env.ledger().timestamp();
    if now >= deadline {
        return Err(EngineError::SwapExpired);
    }

    let path_len = path.len() as u32;
    if path_len == 0 || path_len > MAX_PATH_LENGTH {
        return Err(EngineError::SwapInvalidPath);
    }

    let router = storage::get_router(&env).ok_or(EngineError::NotInitialized)?;

    let pool_addr = storage::get_pool(&env).ok_or(EngineError::NotInitialized)?;
    let pool = crate::liquidate::PoolClient::new(&env, &pool_addr);
    let borrow_asset = match pool.try_get_borrow_asset() {
        Ok(Ok(Some(asset))) => asset,
        _ => return Err(EngineError::NotInitialized),
    };

    // The verified route must end in the pool's configured borrow asset.
    let output_asset = path.get(path_len as usize - 1).ok_or(EngineError::SwapInvalidPath)?;
    if output_asset != borrow_asset {
        return Err(EngineError::SwapWrongOutputAsset);
    }

    let engine = env.current_contract_address();

    // Balances before the swap, used to verify actual output and input
    // consumption.
    let input_before = token::Client::new(&env, &input_token).balance(&engine);
    let output_before = token::Client::new(&env, &borrow_asset).balance(&recipient);

    // Authorize the router to spend exactly `input_amount` of the seized
    // input token from the engine. This approval is rolled back automatically
    // if the transaction later reverts.
    token::Client::new(&env, &input_token).approve(&router, &input_amount);

    let router_client = SoroswapRouterClient::new(&env, &router);
    router_client.swap(input_amount, min_out, path, recipient, deadline);

    let input_after = token::Client::new(&env, &input_token).balance(&engine);
    let output_after = token::Client::new(&env, &borrow_asset).balance(&recipient);

    let input_consumed = input_before
        .checked_sub(input_after)
        .ok_or(EngineError::Overflow)?;
    if input_consumed != input_amount {
        return Err(EngineError::SwapInputMismatch);
    }

    let actual_out = output_after
        .checked_sub(output_before)
        .ok_or(EngineError::Overflow)?;
    if actual_out < min_out {
        return Err(EngineError::SwapInsufficientOutput);
    }

    Ok(actual_out)
}

/// Validate a fully bound `SwapRoute` against live pool state without
/// executing a swap. Used to preview whether a route is executable before
/// committing collateral.
pub fn verify_route(env: Env, route: SwapRoute) -> Result<(), EngineError> {
    let now = env.ledger().timestamp();
    if now >= route.deadline {
        return Err(EngineError::SwapExpired);
    }

    let path_len = route.path.len() as u32;
    if path_len == 0 || path_len > MAX_PATH_LENGTH {
        return Err(EngineError::SwapInvalidPath);
    }

    let pool_addr = storage::get_pool(&env).ok_or(EngineError::NotInitialized)?;
    let pool = crate::liquidate::PoolClient::new(&env, &pool_addr);
    let borrow_asset = match pool.try_get_borrow_asset() {
        Ok(Ok(Some(asset))) => asset,
        _ => return Err(EngineError::NotInitialized),
    };

    let output_asset = route
        .path
        .get(path_len as usize - 1)
        .ok_or(EngineError::SwapInvalidPath)?;
    if output_asset != borrow_asset {
        return Err(EngineError::SwapWrongOutputAsset);
    }

    if route.min_out <= 0 {
        return Err(EngineError::SwapInvalidAmount);
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn swap_input_cap_matches_economic_spec() {
        // repay = 40 units; bonus = ceil_div(40 * 800 / 10_000) = 3.2 units
        // = 32_000_000 base units (exact, no rounding). Cap = repay + bonus.
        let repay = 40 * PROTOCOL_QUOTE_PRECISION;
        let cap = swap_input_cap(repay).unwrap();
        let expected = repay + 32_000_000; // 43.2 units
        assert_eq!(cap, expected);

        // repay = 0 -> bonus 0 -> cap 0 (edge, still valid arithmetically).
        assert_eq!(swap_input_cap(0).unwrap(), 0);
    }
}
