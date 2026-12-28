use shared::CollateralAsset;
use soroban_sdk::{contracttype, Address, Vec};

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum DataKey {
    Admin,
    Vault,
    Pool,
    Oracle,
    /// Monotonic counter for stable Dutch auction lot identifiers.
    NextLotId,
    /// Persisted Dutch auction lot record keyed by stable `lot_id`.
    Lot(u64),
    /// Active Dutch auction `lot_id` pointer keyed by borrower address.
    ActiveLot(Address),
    /// Monotonic per-borrower lot version counter (never resets).
    LotVersion(Address),
    /// Market `(vault, pool)` binding for a persisted lot keyed by `lot_id`.
    LotMarket(u64),
    SalePolicy(Address),
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotMarket {
    pub vault: Address,
    pub pool: Address,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct LiquidationResult {
    pub user: Address,
    pub repaid: i128,
    pub seized: i128,
    pub bonus: i128,
    /// Borrow-asset surplus forwarded to the payer when swap-based settlement
    /// is used.  Zero on direct liquidations.
    pub swap_surplus: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct LiquidationBasketPreview {
    pub user: Address,
    pub borrow_asset: Address,
    pub debt: i128,
    pub max_repay_amount: i128,
    pub repay_amount: i128,
    pub bonus: i128,
    pub seized_value_quote: i128,
    pub collateral_out: Vec<CollateralAsset>,
    pub direct_available: bool,
    pub active_lot_id: Option<u64>,
}

#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuctionStatus {
    Open,
    Filled,
    Expired,
    Cured,
    Superseded,
    Exhausted,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuctionParams {
    pub duration_secs: u64,
    pub start_price_bps: u32,
    pub price_floor_bps: u32,
    pub max_discount_bps: u32,
    pub executor_reward_bps: u32,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SalePolicy {
    pub direct_enabled: bool,
    pub auction_enabled: bool,
    pub auction: AuctionParams,
    /// None means no Soroswap venue is approved for this asset.
    pub soroswap_router: Option<Address>,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct AuctionLot {
    pub lot_id: u64,
    pub version: u64,
    pub borrower: Address,
    pub basket: Vec<CollateralAsset>,
    pub remaining_repay: i128,
    pub params: AuctionParams,
    pub started_at: u64,
    pub expires_at: u64,
    pub status: AuctionStatus,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct AuctionFillQuote {
    pub lot_id: u64,
    pub lot_version: u64,
    pub price_bps: u32,
    pub repay_amount: i128,
    pub seized_value_quote: i128,
    pub collateral_out: Vec<CollateralAsset>,
    pub remaining_repay_after: i128,
}

/// Buyer-signed limits; stale versions must be previewed again.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct AuctionBid {
    pub expected_version: u64,
    pub max_payment: i128,
    pub min_collateral_out: Vec<CollateralAsset>,
    pub deadline: u64,
}

#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaleRoute {
    Direct,
    Auction,
    Swap,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SaleStatus {
    pub lot: AuctionLot,
    pub outstanding_debt: i128,
}
