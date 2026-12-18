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
    /// The swap deadline has passed.
    SwapExpired = 13,
    /// The swap path is empty or exceeds the maximum allowed length.
    SwapInvalidPath = 14,
    /// The swap path does not end in the pool's configured borrow asset.
    SwapWrongOutputAsset = 15,
    /// The actual swap output is below `min_out`.
    SwapInsufficientOutput = 16,
    /// The swap consumed a different input amount than requested.
    SwapInputMismatch = 17,
    /// The swap input amount or minimum output is not positive.
    SwapInvalidAmount = 18,
}
