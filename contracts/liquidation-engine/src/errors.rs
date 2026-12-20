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
    /// The deadline of a direct purchase has passed.
    Expired = 13,
    /// The settled basket fell short of the buyer's minimum.
    BasketChanged = 14,
}
