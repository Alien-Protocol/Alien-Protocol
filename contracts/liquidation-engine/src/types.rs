use soroban_sdk::{contracttype, Address, Vec};

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum DataKey {
    Admin,
    Vault,
    Pool,
    Oracle,
    /// Approved Soroswap router address bound to this engine.
    Router,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwapRoute {
    /// Input (seized collateral) token address.
    pub input_token: Address,
    /// Swap path, where the last entry must equal the pool's borrow asset.
    pub path: Vec<Address>,
    /// Recipient of the swap output (typically the engine itself).
    pub recipient: Address,
    /// Minimum acceptable output amount.
    pub min_out: i128,
    /// Latest ledger timestamp at which the swap may execute.
    pub deadline: u64,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct LiquidationResult {
    pub user: Address,
    pub repaid: i128,
    pub seized: i128,
    pub bonus: i128,
}
