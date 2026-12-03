# How a loan works in Alien Protocol

A borrower can deposit tokenized collateral such as CETES and borrow USDC supplied by another user. To follow the money, start with two questions. The vault answers “what collateral does this wallet own?” and the pool answers “how much does this wallet owe?” The oracle gives the vault a price so it can compare the two amounts.

## Which contract do I call?

| Contract | What it does | Where to start |
| --- | --- | --- |
| [Collateral vault](../contracts/collateral-vault/src/lib.rs) | Holds collateral tokens and records each wallet’s balance. Checks whether a withdrawal leaves enough collateral to cover debt. | `deposit`, `get_position`, `withdraw` |
| [Lending pool](../contracts/lending-pool/src/lib.rs) | Holds the USDC available to lend, tracks suppliers’ shares, and records borrowers’ principal and interest. | `supply`, `calculate_limit`, `borrow`, `get_user_debt`, `repay` |
| [Oracle adapter](../contracts/oracle-adapter/src/lib.rs) | Looks up the configured feed for each asset, checks its timestamp, and scales its price to the precision the vault expects. | `get_price_sources`, `get_price_or_fail`, `get_display_price` |
| [Liquidation engine](../contracts/liquidation-engine/src/lib.rs) | Checks an unhealthy position, calculates how much debt a liquidator can repay, and coordinates repayment and collateral seizure. | `is_liquidatable`, `calculate_partial_repayment`, `liquidate` |
| [Deployment factory](../contracts/deployment-factory/src/lib.rs) | Provides an alternative way to deploy and initialize an instance in one transaction. Caatinga’s configured workflow deploys the protocol instances directly. | `deploy` |

## Follow one position

1. **Supply and deposit.** A lender supplies USDC to the pool. A borrower deposits a token the vault accepts. The lender can read their redeemable balance with `get_user_supply`. The borrower can inspect their collateral with `get_position`.
2. **Value the collateral.** The pool asks the vault for the position’s value. The vault asks the oracle for a fresh price. For example, at an illustrative price of $0.06, 1,000 CETES are worth $60. With a 70% maximum loan-to-value ratio and zero debt, the collateral supports up to $42 of borrowing, subject to available USDC liquidity. These numbers illustrate the calculation. Read the asset’s actual parameters with `get_asset_config`.
3. **Borrow and repay.** The borrower authorizes the loan. The pool checks that origination is allowed and that the position supports the debt, then sends USDC. Interest accrues on principal. Repayment pays interest first. The borrower can withdraw collateral when the vault’s safety check permits it.
4. **Liquidate an unhealthy position.** If the collateral falls far enough in value, a liquidator can authorize repayment in exchange for collateral. The engine calls the pool and vault in the same transaction. The vault checks the engine’s authority, and a failed payment rolls back the collateral transfer. The [integration tests](../contracts/liquidation-engine/src/tests/test_engine_integration.rs) exercise this sequence, including a price crash and a failed settlement.

## Why a displayed price can differ from a borrowing quote

The Testnet oracle uses RedStone for CETES and Reflector for USDC and EURC. USTRY was demonstrated with a manually published Testnet price. Each observation has its own timestamp. The configured freshness window is one hour. For provider-backed assets, the app can use `get_display_price` to show an older observation with its time. Valuation uses `get_price_or_fail`, so a price visible on screen can still be too old to borrow against. Adding a feed and accepting the token as vault collateral are separate admin actions. [Feed configuration](oracle-sources.md)

## How Caatinga connects the contracts

The [Caatinga configuration](../caatinga/caatinga.config.ts) declares dependencies with `dependsOn`. Once all contract IDs are available, wiring hooks pass those IDs to the initializers. That lets the vault and pool refer to each other even though they deploy in sequence. Caatinga records instance IDs and WASM hashes in its [artifacts](../caatinga/caatinga.artifacts.json). Use the [deployment walkthrough](../caatinga/README.md#reproduce-a-clean-testnet-deployment) for the explicit `ctg deploy`, `ctg wire`, and `ctg status` commands.

From the repository root, run `make test-wasm` to exercise the lending lifecycle with compiled contracts. For the permissions required during settlement, dependency upgrades, reentrancy considerations, and recovery procedures, see the [architecture guide](arch.md#composability-and-upgrade-risks). For published instance addresses and known reproduction limits, see the [Testnet deployment record](../caatinga/deployment.md) and [Caatinga friction log](../caatinga/friction-log.md).
