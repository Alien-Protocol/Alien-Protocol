use soroban_sdk::contracterror;

#[contracterror]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum EngineError {
    AlreadyInitialized = 1,
    NotInitialized = 2,
    Unauthorized = 3,
    AlreadyAdmin = 4,
    InvalidAddress = 5,
    InvalidAmount = 6,
    NotLiquidatable = 7,
    NoPosition = 8,
    Overflow = 9,
    /// The collateral vault has `PauseFlag::Liquidation` set.
    VaultPaused = 10,
    /// The lending pool has `PauseFlag::Repay` set.
    PoolPaused = 11,
    RiskUnavailable = 12,
    /// An active, un-expired Dutch auction lot already exists for this borrower.
    AuctionAlreadyOpen = 13,
    /// No Dutch auction lot was found for the given identifier.
    AuctionNotFound = 14,
    /// The Dutch auction lot has reached or passed its expiry timestamp.
    AuctionExpired = 15,
    /// The supplied or snapshotted auction pricing parameters are out of bounds.
    InvalidAuctionParams = 16,
    StaleLot = 17,
    TermsExpired = 18,
    CollateralLimit = 19,
    AuctionStillOpen = 20,
    /// The collateral policy disables this sale route.
    SaleRouteDisabled = 21,
}
