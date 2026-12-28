#![no_std]
use soroban_sdk::{contract, contractimpl, Address, Env};

use errors::EngineError;
pub use types::{
    AuctionBid, AuctionFillQuote, AuctionLot, AuctionParams, AuctionStatus,
    LiquidationBasketPreview, LiquidationResult, SalePolicy, SaleRoute, SaleStatus,
};

#[contract]
pub struct LiquidationContract;

#[contractimpl]
impl LiquidationContract {
    pub fn __constructor(env: Env, admin: Address) {
        shared::bind_initializer(&env, &admin);
    }

    pub fn initialize(
        env: Env,
        admin: Address,
        vault: Address,
        pool: Address,
        oracle: Address,
    ) -> Result<(), EngineError> {
        admin::initialize(env, admin, vault, pool, oracle)
    }

    pub fn set_admin(env: Env, new_admin: Address) -> Result<(), EngineError> {
        admin::set_admin(env, new_admin)
    }

    pub fn set_vault(env: Env, vault: Address) -> Result<(), EngineError> {
        admin::set_vault(env, vault)
    }

    pub fn set_pool(env: Env, pool: Address) -> Result<(), EngineError> {
        admin::set_pool(env, pool)
    }

    pub fn set_oracle(env: Env, oracle: Address) -> Result<(), EngineError> {
        admin::set_oracle(env, oracle)
    }

    /// Admin-only: configure the Soroswap router address for swap-based settlement.
    /// Setting a router enables `liquidate_via_swap`; clearing it (calling with any
    /// address and then overwriting) or leaving it unset preserves the direct fill path.
    pub fn set_swap_router(env: Env, router: Address) -> Result<(), EngineError> {
        swap::admin_set_swap_router(env, router)
    pub fn set_sale_policy(
        env: Env,
        asset: Address,
        policy: SalePolicy,
    ) -> Result<(), EngineError> {
        admin::set_sale_policy(env, asset, policy)
    }

    pub fn get_sale_policy(env: Env, asset: Address) -> SalePolicy {
        storage::get_sale_policy(&env, &asset)
    }

    pub fn get_admin(env: Env) -> Option<Address> {
        storage::get_admin(&env)
    }

    pub fn get_vault(env: Env) -> Option<Address> {
        storage::get_vault(&env)
    }

    pub fn get_pool(env: Env) -> Option<Address> {
        storage::get_pool(&env)
    }

    pub fn get_oracle(env: Env) -> Option<Address> {
        storage::get_oracle(&env)
    }

    /// Returns the configured Soroswap router, if any.
    pub fn get_swap_router(env: Env) -> Option<Address> {
        swap::get_swap_router(&env)
    }

    pub fn liquidate(
        env: Env,
        liquidator: Address,
        user: Address,
        max_repay_amount: i128,
    ) -> Result<LiquidationResult, EngineError> {
        liquidate::liquidate(env, liquidator, user, max_repay_amount)
    }

    /// Swap-based liquidation: seize the borrower's collateral basket, convert it
    /// to the protocol borrow asset via the configured Soroswap router, and settle
    /// the borrower's debt atomically.
    ///
    /// Returns `Err(EngineError::NotInitialized)` when no router has been
    /// configured — callers should use `liquidate` (direct fill) in that case.
    pub fn liquidate_via_swap(
        env: Env,
        liquidator: Address,
        user: Address,
        max_repay_amount: i128,
        deadline: u64,
    ) -> Result<LiquidationResult, EngineError> {
        liquidate::liquidate_via_swap(env, liquidator, user, max_repay_amount, deadline)
    pub fn direct_buy(
        env: Env,
        buyer: Address,
        user: Address,
        max_repay_amount: i128,
        min_collateral_out: soroban_sdk::Vec<shared::CollateralAsset>,
        deadline: u64,
    ) -> Result<LiquidationResult, EngineError> {
        liquidate::direct_buy(
            env,
            buyer,
            user,
            max_repay_amount,
            min_collateral_out,
            deadline,
        )
    }

    pub fn is_liquidatable(env: Env, user: Address) -> bool {
        match liquidate::is_liquidatable(env.clone(), user) {
            Ok(flag) => flag,
            Err(e) => soroban_sdk::panic_with_error!(&env, e),
        }
    }

    pub fn calculate_bonus(env: Env, repaid_amount: i128) -> i128 {
        match liquidate::calculate_bonus(env.clone(), repaid_amount) {
            Ok(bonus) => bonus,
            Err(e) => soroban_sdk::panic_with_error!(&env, e),
        }
    }

    pub fn calculate_partial_repayment(env: Env, user: Address) -> i128 {
        match liquidate::calculate_partial_repayment(env.clone(), user) {
            Ok(amount) => amount,
            Err(e) => soroban_sdk::panic_with_error!(&env, e),
        }
    }

    pub fn preview_liquidation(
        env: Env,
        user: Address,
        max_repay_amount: i128,
    ) -> Result<LiquidationBasketPreview, EngineError> {
        liquidate::preview_liquidation(env, user, max_repay_amount)
    }

    pub fn bid_auction(
        env: Env,
        buyer: Address,
        lot_id: u64,
        terms: AuctionBid,
    ) -> Result<AuctionFillQuote, EngineError> {
        auction::bid_auction(env, buyer, lot_id, terms)
    }

    pub fn close_lot(env: Env, lot_id: u64) -> Result<AuctionLot, EngineError> {
        auction::close_lot(env, lot_id)
    }

    pub fn get_sale_status(env: Env, lot_id: u64) -> Result<SaleStatus, EngineError> {
        auction::get_sale_status(env, lot_id)
    }

    pub fn open_auction(env: Env, user: Address) -> Result<AuctionLot, EngineError> {
        auction::open_auction(env, user)
    }

    pub fn get_auction_lot(env: Env, lot_id: u64) -> Option<AuctionLot> {
        auction::get_auction_lot(env, lot_id)
    }

    pub fn get_active_auction(env: Env, user: Address) -> Option<AuctionLot> {
        auction::get_active_auction(env, user)
    }

    pub fn bump_auction_ttl(env: Env, lot_id: u64) -> Result<(), EngineError> {
        auction::bump_auction_ttl(env, lot_id)
    }

    pub fn get_auction_price_bps(env: Env, lot_id: u64) -> Result<u32, EngineError> {
        auction::get_auction_price_bps(env, lot_id)
    }

    pub fn preview_auction_fill(
        env: Env,
        lot_id: u64,
        max_repay_amount: i128,
    ) -> Result<AuctionFillQuote, EngineError> {
        auction::preview_auction_fill(env, lot_id, max_repay_amount)
    }
}

mod admin;
mod auction;
mod errors;
mod events;
mod liquidate;
mod storage;
mod swap;
#[cfg(test)]
mod tests;
mod types;
