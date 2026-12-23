# Liquidation Engine

The engine is the settlement layer. It monitors position health, solves how much debt a liquidator may repay, and coordinates repayment and collateral seizure in a single atomic transaction.

## How it works

See the [operator and integration guide](../liquidations.md#operator-and-integration-guide-released-abi) for configuration, issuer eligibility and tested settlement examples, and [sample sale calls](../liquidations.md#sample-sale-calls) for request, response and balance details.

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#0B1020", "fontFamily": "Inter, ui-sans-serif, system-ui", "lineColor": "#A78BFA", "textColor": "#F8FAFC"}}}%%
flowchart LR
    Liquidator([Liquidator]) l1@-->|liquidate| Engine[Liquidation Engine]
    Engine l2@-->|is position unhealthy?| Vault[Collateral Vault]
    Vault l3@-->|"health factor < 1.0"| Engine
    Engine l4@-->|repay borrower debt| Pool[Lending Pool]
    Engine l5@-->|"seize collateral, up to repay + 8% bonus"| Vault
    Vault l6@-->|collateral tokens| Liquidator

    classDef liquidator fill:#0891B2,stroke:#67E8F9,stroke-width:2px,color:#FFFFFF
    classDef engine fill:#DC2626,stroke:#FCA5A5,stroke-width:2px,color:#FFFFFF
    classDef vault fill:#7C3AED,stroke:#C4B5FD,stroke-width:2px,color:#FFFFFF
    classDef pool fill:#2563EB,stroke:#93C5FD,stroke-width:2px,color:#FFFFFF
    classDef flow stroke-dasharray: 8\,5,stroke-dashoffset: 600,animation: dash 30s linear infinite

    class Liquidator liquidator
    class Engine engine
    class Vault vault
    class Pool pool
    class l1,l2,l3,l4,l5,l6 flow
```

## Core flows

### Eligibility

`is_liquidatable` reads the user's debt from the pool and the health factor from the vault. A position is liquidatable when debt is positive and the health factor is below 10,000 bps. Execution also requires the engine to be registered with the vault and the vault's `Liquidation` and pool's `Repay` operations to be enabled.

### Partial repayment solver

`calculate_partial_repayment` solves for the payment whose seizure (repay plus bonus) restores a target health factor of 11,000 bps, normally capped at a 50% close factor of debt. Full settlement is permitted when the capped solution would leave dust or insufficient health. When collateral cannot cover the debt plus bonus, the quote caps repayment at what the collateral covers and preserves at least the pool's minimum residual debt; the borrower still owes the remainder.

### Settlement

`liquidate` builds a seizure basket from the position's largest balances first, valued with fresh oracle prices, then:

1. `seize_batch` on the vault — the vault independently re-checks engine authority and liquidatability before debiting and transferring.
2. Collateral tokens are forwarded to the liquidator.
3. `repay_for` on the pool settles the debt with the liquidator's payment.

The 8% liquidation bonus is rounded up in the liquidator's favor by at most one unit. Any failure in the sequence rolls back the whole transaction: a failed repayment returns the collateral, and a failed seizure never happens without repayment. The liquidator signs the engine call, the nested repayment, and the token transfer.

## Rounding on indivisible tokens

Seizure amounts are converted with a ceiling; if the ceiling would exceed the quoted seizure by a whole quote base unit, the engine rejects the amount rather than over-seizing. Simulate settlement to select a representable amount for a given asset.

## Units, identifiers and deadlines

| Fields | ABI type and unit |
| --- | --- |
| `max_repay_amount`, `max_payment`, `repaid`, `repay_amount`, `remaining_repay`, `remaining_repay_after`, `outstanding_debt`, swap `repay_target`, `min_out`, `actual_out`, `executor_reward`, `borrower_surplus` | `i128` in base units of the pool's configured borrow token. The protocol uses seven decimals for borrow amounts. `400_000_000` is 40 USDC for the configured USDC token. |
| `seized`, `bonus`, `seized_value_quote` | `i128` in protocol quote units (`10_000_000` per oracle quote unit). `LiquidationResult.seized` is the quoted target (`repaid + bonus`). `AuctionFillQuote.seized_value_quote` is the oracle value of the resulting basket. |
| `CollateralAsset { asset, amount }` in `basket`, `collateral_out`, `min_collateral_out`, swap `max_input`, or event `collateral` | `asset: Address` identifies the token contract. `amount: i128` is in that token's base units, with scale from its vault configuration. Exposing an oracle quote value alone cannot identify what tokens moved. |
| `price_bps`, `start_price_bps`, `price_floor_bps`, `max_discount_bps`, `executor_reward_bps` | `u32` in basis points. `10_000` bps is 100%. Auction price is relative to oracle value. |
| `started_at`, `expires_at`, `deadline`, `duration_secs` | `u64` in seconds. Timestamps use Soroban ledger Unix time. A caller deadline accepts `now == deadline`; an auction stops accepting fills at `now == expires_at`. An auction bid must satisfy both `now <= deadline` and `now < expires_at`. |
| `lot_id` | Engine-local `u64` allocated on open, starting at `1`. Reopening creates a new ID. Index by network, engine address and `lot_id`. |
| `version`, `lot_version`, `expected_version` | `u64` monotonic per borrower, starting at `1` on first open. Fills and persisted reconciliation advance the version. A bid supplies the quoted `lot_version` as `expected_version`. The version in a successful bid response identifies the terms consumed. Read `get_sale_status` for the next version. |

### Existing ABI and compatibility

| Entry point | Access and preserved behavior |
| --- | --- |
| `liquidate(liquidator: Address, user: Address, max_repay_amount: i128) -> Result<LiquidationResult, EngineError>` | The funded liquidator authorizes the invocation and payment. `liquidator != user`. Settles under the live repayment cap with the existing 8% bonus and emits `Liquidated`. `LiquidationResult { user, repaid, seized, bonus }` keeps its field types and meanings. No caller deadline, minimum collateral or lot ID is required. |
| `is_liquidatable(user: Address) -> bool` | Public risk read. A missing risk input can raise a contract error. |
| `calculate_partial_repayment(user: Address) -> i128` | Public live repayment cap. The scalar return is an amount, and failures are raised as contract errors. |
| `calculate_bonus(repaid_amount: i128) -> i128` | Public 8% bonus calculation rounded up, with contract errors on invalid input or overflow. |
| `get_admin()`, `get_vault()`, `get_pool()`, `get_oracle()` | Public `Option<Address>` reads of the existing configuration. |
| `__constructor(admin)`, `initialize(admin, vault, pool, oracle)`, `set_admin(new_admin)`, `set_vault(vault)`, `set_pool(pool)`, `set_oracle(oracle)` | The constructor binds the initializer. `initialize` can succeed once with that initializer's authorization. The current admin authorizes subsequent setters. |

### Dutch auction ABI

| Entry point | Access and result |
| --- | --- |
| `open_auction(user: Address) -> Result<AuctionLot, EngineError>` | Anyone can open an eligible position. Returns a lot with its market-bound ID, borrower, basket (up to 16 assets), version, repayment target, snapshot parameters, timestamps and `Open` status. Moves no collateral or payment. |
| `get_active_auction(user: Address) -> Option<AuctionLot>` | Public lookup of the borrower's stored open, unexpired lot for the configured vault and pool. Use `get_sale_status` to account for a later cure or collateral reduction. |
| `get_auction_lot(lot_id: u64) -> Option<AuctionLot>` | Public lookup of the stored record with effective expiry. |
| `get_auction_price_bps(lot_id: u64) -> Result<u32, EngineError>` | Public clock-based price multiplier for a stored open, unexpired lot. Use the preview for the executable basket and repayment estimate. |
| `preview_auction_fill(lot_id: u64, max_repay_amount: i128) -> Result<AuctionFillQuote, EngineError>` | Public estimate. Returns `lot_id`, `lot_version`, `price_bps`, `repay_amount`, `seized_value_quote`, `collateral_out` and `remaining_repay_after` (the target after subtracting this payment, before post-fill reconciliation). |
| `bid_auction(buyer: Address, lot_id: u64, terms: AuctionBid) -> Result<AuctionFillQuote, EngineError>` | The funded buyer authorizes the invocation and payment. `buyer != borrower`. Returns the executed quote after successful settlement. |
| `get_sale_status(lot_id: u64) -> Result<SaleStatus, EngineError>` | Public read of `{ lot: AuctionLot, outstanding_debt: i128 }` against current conditions. |
| `close_lot(lot_id: u64) -> Result<AuctionLot, EngineError>` | Anyone can persist a terminal lot outcome. A repeated close returns the terminal record. |
| `bump_auction_ttl(lot_id: u64) -> Result<(), EngineError>` | Anyone can extend the persistent storage lifetime of an existing lot and its associated records. |

Existing deployments keep their admin, market addresses and loan positions. An asset without a sale policy can use legacy direct settlement and the [default auction parameters](../liquidations.md#summary-of-default-economic-parameters); Soroswap execution requires explicit venue approval. A borrower without an open auction gets `None` from `get_active_auction`. For an unknown lot ID, `get_auction_lot` returns `None` and auction entry points returning `Result` report `AuctionNotFound` for a well-formed call. Direct settlement needs no lot record and emits `SaleSettled` with `lot_id = None`. No upgrade backfill or repeat initialization is required.

### Protected direct buy and Soroswap interface design

These signatures specify the interfaces for #894, #896 and #898–#899. Check the deployed contract spec for their availability. The current ABI exposes legacy direct settlement and the auction entry points above.

| Planned entry point | Access and contract |
| --- | --- |
| `preview_liquidation(user: Address, max_repay_amount: i128) -> Result<LiquidationQuote, EngineError>` | Public read. Quote includes `borrow_asset: Address`, `outstanding_debt: i128`, `repay_amount: i128`, `collateral_out: Vec<CollateralAsset>` and `available_routes: Vec<SaleRoute>`. `repay_amount` respects the live solver and requested cap. Route availability is indicative; a swap still needs an executable venue quote. |
| `direct_buy(buyer: Address, user: Address, max_repay_amount: i128, min_collateral_out: Vec<CollateralAsset>, deadline: u64) -> Result<LiquidationResult, EngineError>` | The funded buyer authorizes the call and nested repayment. The borrower cannot be the buyer. The engine rechecks live debt and collateral, applies the legacy bonus, and enforces positive maximum payment, per-asset minimums and the deadline. Actual token amounts are available in `SaleSettled`. |
| `liquidate_via_soroswap(user: Address, terms: SwapTerms) -> Result<SwapFill, EngineError>` | Permissionless executor submits checked swap terms. The engine authorizes its own router inputs and repayment invocations. Any executor reward is paid from surplus to the authenticated executor. |

`SwapTerms` binds `repay_target: i128`, `router: Address`, `recipient: Address`, `legs: Vec<SwapLeg>`, `min_out: i128`, `executor: Address` and `deadline: u64`. Each `SwapLeg` binds `path: Vec<Address>` and `max_input: CollateralAsset`. The engine validates each leg's input token, approved bounded path and configured borrow-token output. It pins the router to the approved policy and the recipient to the engine. `min_out >= repay_target > 0`, with the target subject to live debt and repayment limits. Actual output is measured by token balance changes. Any invalid leg, deadline, insufficient output or failed downstream transfer reverts the complete call. `SwapFill` returns `user: Address`, `repaid: i128`, `collateral_in: Vec<CollateralAsset>`, `actual_out: i128`, `executor_reward: i128` and `borrower_surplus: i128`. Direct buys and swaps settle without allocating a lot ID; a successful competing fill reconciles any existing lot.

### Typed errors

Match Soroban contract error codes. Asserting authorization and calling downstream token or contract APIs can also surface Soroban host or downstream errors.

| Error | Meaning |
| --- | --- |
| `AlreadyInitialized (1)`, `NotInitialized (2)`, `AlreadyAdmin (4)`, `InvalidAddress (5)` | Invalid initialization, missing required configuration, unchanged admin or conflicting configured addresses. |
| `Unauthorized (3)` | An explicit protocol authorization check failed, such as self-liquidation or an unregistered engine. A missing Soroban signature can surface as a host authorization error. |
| `InvalidAmount (6)`, `NotLiquidatable (7)`, `NoPosition (8)`, `Overflow (9)`, `RiskUnavailable (12)` | Invalid or unrepresentable amount, ineligible position, unavailable position data, checked arithmetic failure or unavailable risk data. A stale oracle reading may also surface as `InvalidAmount` when pricing a basket. |
| `VaultPaused (10)`, `PoolPaused (11)` | The corresponding operation is paused. |
| `AuctionAlreadyOpen (13)`, `AuctionNotFound (14)`, `InvalidAuctionParams (16)`, `AuctionStillOpen (20)` | A duplicate open, unknown lot ID, invalid auction parameters or premature closure. |
| `AuctionExpired (15)` | The auction cannot accept the fill because it has reached expiry or is terminal. Query `get_sale_status` for the specific status, including `Filled`. |
| `StaleLot (17)` | The submitted version differs from the stored version or the lot's market record is missing. Fetch current status and preview again if the lot is open. |
| `TermsExpired (18)`, `CollateralLimit (19)` | The buyer's deadline passed, or a collateral minimum is malformed or cannot be met. The direct-buy design reuses these errors for its buyer terms. |

The policy interface in #893 adds `SaleRouteDisabled` when a configured route cannot supply the basket. The swap design uses this error for missing route or venue approval, `InvalidSwapRoute` for an invalid router, recipient, path or input binding, and `InsufficientSwapOutput` for output below the minimum. The implementing ABI will assign codes to the new swap errors. For an elapsed deadline it uses `TermsExpired`.

## Auction settlement and status

`bid_auction(buyer, lot_id, AuctionBid)` authenticates the buyer and binds
`expected_version`, positive `max_payment`, per-asset `min_collateral_out`, and `deadline`.
Supply up to 16 distinct asset minima with positive amounts. An empty vector
sets no collateral floor. Use `preview_auction_fill` to estimate current quantities.
Each bid rechecks the original market, live debt, health, available snapshotted
collateral, pause gates, oracle prices, and repayment limits. A changed position
can reduce the fill or reject the buyer's limits. Partial debt must leave at least
`MIN_REMAINING_DEBT`; an invalid dust residual rejects rather than exceeding the
buyer's payment limit. Collateral quantities round down. A genuinely insufficient
basket caps payment with ceiling rounding to preserve minimum recovery; token
rounding alone does not reduce payment and create a dust debt on a full close.

Settlement uses the shared seizure/delivery/repayment path. Actual pool receipt
and debt reduction must both equal repayment. The lot loses only sold quantities,
its repayment target decreases, and its version advances. Failed authorization,
funding, issuer transfers, or repayment rolls back all balances, events, and lot
writes. Reusing an old version fails; preview again before retrying.

`get_sale_status(lot_id)` reads one bounded lot (at most 16 assets) and its original
pool's `outstanding_debt`. The returned lot reflects current cure, expiry, market
replacement, and available collateral without writing storage. Historical
`get_auction_lot` remains the stored record with effective expiry; use the sale
status query for live reconciliation. `close_lot(lot_id)` persists a terminal
outcome without moving funds and is idempotent. Closing a still-live offer rejects.

| State | Meaning and next action |
| --- | --- |
| `Open` | Remaining offer; obtain a fresh quote/version before bidding. |
| `Filled` | Auction target reached or its fill restored health or cleared debt. Inspect outstanding debt for any unpaid balance. |
| `Cured` | Borrower repaid or restored health before settlement. Collateral withdrawal never requires lot closure. |
| `Superseded` | A competing direct fill completed the target/cured the loan, or the configured vault/pool changed. |
| `Exhausted` | No offered collateral remains; unpaid debt remains in the pool. |
| `Expired` | Timestamp reached expiry; no repayment is implied. Direct liquidation remains available. |

Expiry takes precedence over a later cure and remains distinguishable in history.
Direct fills reconcile active lots against current vault balances and advance the
version, preventing an old auction quote from consuming already-sold collateral.
After expiry, close/reopen against the live position to obtain a new lot ID. No
retry silently renews a lot or erases unpaid principal/interest. Keep auction
records restored and call `bump_auction_ttl` before storage archival.

### Settlement event accounting

`SaleSettled` is the canonical accounting event for the implemented routes:

- Topic: borrower; data: payer, `route` (`Direct` or `Auction`), optional `lot_id`,
  exact collateral asset/amount vector, and actual `repaid`.
- Exactly one event is published per successful fill, after repayment verification.
- Legacy `Liquidated` describes the same direct settlement. Use `SaleSettled`
  for accounting when both events appear.
- `AuctionOpened`, `AuctionExpired`, and `AuctionUpdated` describe lifecycle,
  never repayment. `AuctionUpdated` includes version, status and remaining target.
  A query may show effective expiry before a caller persists a closure event.
- Failed calls have no successful settlement event; reverted diagnostic events
  are not settlement records.

The Soroswap design extends `SaleRoute` with `Swap`. It uses the same
payment and collateral fields with `lot_id = None`, publishes `SaleSettled`
after verified repayment, and reconciles any active auction in the same transaction.
