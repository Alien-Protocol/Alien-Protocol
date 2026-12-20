use soroban_sdk::{contracttype, Address};

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq])
pub enum DataKey {
    Admin,
    Vault,
    Pool,
    Oracle,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiquidationResult {
    pub user: Address,
    pub repaid: i128,
    pub seized: i128,
    pub bonus: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectBuyTerms {
    pub user: Address,
    pub max_payment: u128,
    pub min_collateral: u128,
    pub deadline: u64,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectBuyResult {
    pub user: Address,
    pub paid: u128,
    pub collateral: u128,
    pub deadline: u64,
}
