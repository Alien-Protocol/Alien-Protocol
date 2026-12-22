//! Soroswap adapter for swap-based liquidation settlement.
//!
//! # Overview
//!
//! When a basket of seized collateral contains non-USDC tokens, a liquidator may
//! route the settlement through the Soroswap router instead of keeping the raw
//! collateral.  The adapter:
//!
//! 1. Receives the seized basket already held by the engine contract (after
//!    `seize_batch` is called by the caller).
//! 2. For each non-borrow-asset token in the basket, calls
//!    `swap_exact_tokens_for_tokens` on the configured Soroswap router to convert
//!    it to the protocol borrow asset (USDC).
//! 3. Accumulates the total USDC received — both swapped proceeds and any
//!    borrow-asset already present in the basket — and verifies the aggregate
//!    covers `repay_amount`.
//! 4. Applies the surplus policy: any USDC above `repay_amount` is transferred
//!    to the payer.
//! 5. If any swap leg fails, or the aggregate falls short of `repay_amount`,
//!    the entire call reverts — Soroban's atomic transaction semantics guarantee
//!    no partial state.
//!
//! # Balance accounting
//!
//! The caller passes `usdc_before_seize`, the engine's borrow-asset balance
//! *before* `seize_batch` was called.  After all swaps the engine's balance is
//! `usdc_after_swaps`.  Net proceeds are:
//!
//!   net_usdc = usdc_after_swaps - usdc_before_seize
//!
//! This correctly counts both USDC transferred in by `seize_batch` and USDC
//! received from swap legs, without double-counting.
//!
//! # Surplus policy
//!
//! `net_usdc >= repay_amount` is a hard invariant.  Surplus (`net_usdc - repay_amount`)
//! is forwarded to the payer so the protocol never retains residual value.
//!
//! # Direct-purchase fallback
//!
//! When no router address is stored (`get_swap_router` returns `None`), callers
//! must use the direct settlement path in `liquidate::settle`.  This module's
//! entry point (`swap_and_settle`) returns `Err(EngineError::NotInitialized)` in
//! that case so the caller can fall through to direct fill.

use shared::CollateralAsset;
use soroban_sdk::{
    auth::{ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    token, Address, Env, IntoVal, Vec,
};

use crate::errors::EngineError;
use crate::liquidate::{PoolClient, SettlementContext};
use crate::storage;

// ---------------------------------------------------------------------------
// Soroswap router contract client
// ---------------------------------------------------------------------------

/// Minimal interface of the Soroswap router contract required by this adapter.
///
/// The function signature matches the Soroswap v2 router:
///   `swap_exact_tokens_for_tokens(amount_in, amount_out_min, path, to, deadline) -> Vec<i128>`
///
/// `path` is a 2-element `Vec<Address>` for a direct single-hop swap.
#[soroban_sdk::contractclient(name = "SoroswapRouterClient")]
#[allow(dead_code)]
pub trait SoroswapRouter {
    /// Swap an exact amount of `path[0]` for as many `path[last]` as possible,
    /// delivering the output to `to` and reverting if fewer than `amount_out_min`
    /// tokens are received.  Returns the input/output amounts for each hop.
    fn swap_exact_tokens_for_tokens(
        env: Env,
        amount_in: i128,
        amount_out_min: i128,
        path: Vec<Address>,
        to: Address,
        deadline: u64,
    ) -> Vec<i128>;
}

// ---------------------------------------------------------------------------
// Storage helpers (router address)
// ---------------------------------------------------------------------------

fn router_key() -> soroban_sdk::Symbol {
    soroban_sdk::symbol_short!("SwapRtr")
}

/// Returns the configured Soroswap router address, if any.
pub fn get_swap_router(env: &Env) -> Option<Address> {
    env.storage().persistent().get(&router_key())
}

/// Persists the Soroswap router address.
pub fn set_swap_router(env: &Env, router: &Address) {
    env.storage().persistent().set(&router_key(), router);
}

// ---------------------------------------------------------------------------
// Swap-based settlement
// ---------------------------------------------------------------------------

/// Result of a successful swap-based settlement.
pub struct SwapSettlementResult {
    /// Net borrow-asset tokens made available by the entire seize+swap operation
    /// (`usdc_after_swaps - usdc_before_seize`).
    pub net_usdc: i128,
    /// Borrow-asset surplus forwarded to the payer (`net_usdc - repay_amount`).
    pub surplus: i128,
}

/// Convert the seized basket to borrow-asset via Soroswap and settle borrower debt.
///
/// # Parameters
///
/// - `ctx` — settlement context (payer, borrower, repay amount, …).
/// - `basket` — collateral assets already held by the engine contract (seized
///   from the vault by the caller before this function is invoked).
/// - `usdc_before_seize` — the engine's borrow-asset balance *before* the
///   caller invoked `seize_batch`.  Used to compute net proceeds correctly.
/// - `deadline` — ledger timestamp passed to the router as the swap deadline.
///
/// Returns `Err(EngineError::NotInitialized)` when no router is configured,
/// allowing callers to fall back to `liquidate::settle` (direct collateral
/// delivery to the payer).
pub fn swap_and_settle(
    env: &Env,
    ctx: &SettlementContext<'_>,
    basket: &Vec<CollateralAsset>,
    usdc_before_seize: i128,
    deadline: u64,
) -> Result<SwapSettlementResult, EngineError> {
    if !ctx.payer_already_authorized {
        ctx.payer.require_auth();
    }

    if ctx.repay <= 0 {
        return Err(EngineError::InvalidAmount);
    }
    if ctx.repay > ctx.debt_before {
        return Err(EngineError::InvalidAmount);
    }

    // Require a configured router; callers fall back to direct fill when None.
    let router_addr = get_swap_router(env).ok_or(EngineError::NotInitialized)?;
    let router = SoroswapRouterClient::new(env, &router_addr);

    let engine = env.current_contract_address();
    let borrow_asset = ctx.borrow_asset;
    let borrow_token = token::Client::new(env, borrow_asset);

    for item in basket.iter() {
        if item.amount <= 0 {
            return Err(EngineError::InvalidAmount);
        }

        // Borrow-asset already in the basket requires no swap; it was already
        // deposited into the engine by seize_batch.
        if &item.asset == borrow_asset {
            continue;
        }

        // Build a direct 2-hop path: collateral_asset -> borrow_asset.
        let mut path: Vec<Address> = Vec::new(env);
        path.push_back(item.asset.clone());
        path.push_back(borrow_asset.clone());

        // Approve the router to pull `item.amount` of `item.asset` from the engine.
        // Approval expires after the next ledger so there is no residual allowance.
        let collateral_token = token::Client::new(env, &item.asset);
        collateral_token.approve(
            &engine,
            &router_addr,
            &item.amount,
            &(env.ledger().sequence() + 1),
        );

        // Execute the swap.  `amount_out_min = 0`: the aggregate coverage check
        // below is the binding constraint; per-asset minimums are not enforced.
        if !matches!(
            router.try_swap_exact_tokens_for_tokens(
                &item.amount,
                &0_i128,
                &path,
                &engine,
                &deadline,
            ),
            Ok(Ok(_))
        ) {
            return Err(EngineError::InvalidAmount);
        }
    }

    // After all swap legs, the engine holds:
    //   - Any borrow-asset that was in the basket (transferred by seize_batch)
    //   - USDC received from each swap leg
    //   - Any pre-existing engine balance (baseline)
    //
    // Net proceeds attributable to this operation:
    //   net_usdc = balance_now - usdc_before_seize
    let usdc_after = borrow_token.balance(&engine);
    let net_usdc = usdc_after
        .checked_sub(usdc_before_seize)
        .ok_or(EngineError::Overflow)?;

    // Hard invariant: net proceeds must cover the repayment obligation.
    if net_usdc < ctx.repay {
        return Err(EngineError::InvalidAmount);
    }

    // Surplus policy: forward any excess borrow-asset to the payer.
    let surplus = net_usdc
        .checked_sub(ctx.repay)
        .ok_or(EngineError::Overflow)?;
    if surplus > 0 {
        if !matches!(
            borrow_token.try_transfer(&engine, ctx.payer, &surplus),
            Ok(Ok(()))
        ) {
            return Err(EngineError::InvalidAmount);
        }
    }

    // The engine now holds exactly `ctx.repay` of borrow-asset (above baseline).
    // The pool pulls repayment through a nested token transfer, so authorize
    // that transfer on behalf of the engine for this pool call.
    let pool = PoolClient::new(env, ctx.pool_addr);
    let pool_before = borrow_token.balance(ctx.pool_addr);
    env.authorize_as_current_contract(soroban_sdk::vec![
        env,
        InvokerContractAuthEntry::Contract(SubContractInvocation {
            context: ContractContext {
                contract: borrow_asset.clone(),
                fn_name: soroban_sdk::symbol_short!("transfer"),
                args: (engine.clone(), ctx.pool_addr.clone(), ctx.repay).into_val(env),
            },
            sub_invocations: Vec::new(env),
        })
    ]);

    if !matches!(
        pool.try_repay_for(&engine, ctx.user, borrow_asset, &ctx.repay,),
        Ok(Ok(()))
    ) {
        return Err(EngineError::InvalidAmount);
    }

    // Verify the pool's balance rose by exactly `repay`.
    let pool_after = borrow_token.balance(ctx.pool_addr);
    let pool_delta = pool_after
        .checked_sub(pool_before)
        .ok_or(EngineError::Overflow)?;
    if pool_delta != ctx.repay {
        return Err(EngineError::InvalidAmount);
    }

    // Verify the borrower's debt fell by exactly `repay`.
    let debt_after = match pool.try_get_user_debt(ctx.user) {
        Ok(Ok(d)) => d,
        _ => return Err(EngineError::RiskUnavailable),
    };
    let debt_delta = ctx
        .debt_before
        .checked_sub(debt_after)
        .ok_or(EngineError::Overflow)?;
    if debt_delta != ctx.repay {
        return Err(EngineError::InvalidAmount);
    }

    Ok(SwapSettlementResult { net_usdc, surplus })
}

// ---------------------------------------------------------------------------
// Admin entry-point
// ---------------------------------------------------------------------------

/// Admin-gated setter: store a new Soroswap router address.
pub fn admin_set_swap_router(env: Env, router: Address) -> Result<(), EngineError> {
    let admin = storage::get_admin(&env).ok_or(EngineError::NotInitialized)?;
    admin.require_auth();
    set_swap_router(&env, &router);
    Ok(())
}
