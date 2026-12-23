#![allow(dead_code)]
use soroban_sdk::{contractevent, Address};

#[contractevent]
#[derive(Clone, Debug, PartialEq)]
pub struct Initialized {
    pub admin: Address,
    pub vault: Address,
    pub pool: Address,
    pub oracle: Address,
}

#[contractevent]
#[derive(Clone, Debug, PartialEq)]
pub struct Liquidated {
    #[topic]
    pub user: Address,
    #[topic]
    pub liquidator: Address,
    pub repaid: i128,
    pub seized: i128,
    pub bonus: i128,
}

#[contractevent]
#[derive(Clone, Debug, PartialEq)]
pub struct AdminChanged {
    pub old_admin: Address,
    pub new_admin: Address,
}

#[contractevent]
#[derive(Clone, Debug, PartialEq)]
pub struct VaultUpdated {
    pub old_vault: Address,
    pub new_vault: Address,
}

#[contractevent]
#[derive(Clone, Debug, PartialEq)]
pub struct PoolUpdated {
    pub old_pool: Address,
    pub new_pool: Address,
}

#[contractevent]
#[derive(Clone, Debug, PartialEq)]
pub struct OracleUpdated {
    pub old_oracle: Address,
    pub new_oracle: Address,
}

#[contractevent]
#[derive(Clone, Debug, PartialEq)]
pub struct SalePolicyUpdated {
    #[topic]
    pub asset: Address,
    pub policy: crate::types::SalePolicy,
}

#[contractevent]
#[derive(Clone, Debug, PartialEq)]
pub struct AuctionOpened {
    #[topic]
    pub borrower: Address,
    #[topic]
    pub lot_id: u64,
    pub version: u64,
    pub remaining_repay: i128,
    pub started_at: u64,
    pub expires_at: u64,
}

#[contractevent]
#[derive(Clone, Debug, PartialEq)]
pub struct AuctionExpired {
    #[topic]
    pub borrower: Address,
    #[topic]
    pub lot_id: u64,
    pub version: u64,
}

/// Canonical accounting event. Legacy Liquidated is retained for compatibility.
#[contractevent]
#[derive(Clone, Debug, PartialEq)]
pub struct SaleSettled {
    #[topic]
    pub borrower: Address,
    pub payer: Address,
    pub route: crate::types::SaleRoute,
    pub lot_id: Option<u64>,
    pub collateral: soroban_sdk::Vec<shared::CollateralAsset>,
    pub repaid: i128,
}

#[contractevent]
#[derive(Clone, Debug, PartialEq)]
pub struct AuctionUpdated {
    #[topic]
    pub borrower: Address,
    pub lot_id: u64,
    pub version: u64,
    pub status: crate::types::AuctionStatus,
    pub remaining_repay: i128,
}
