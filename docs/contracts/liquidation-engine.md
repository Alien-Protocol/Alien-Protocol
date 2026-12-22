# Liquidation Engine

The engine is the settlement layer. It monitors position health, solves how much debt a liquidator may repay, and coordinates repayment and collateral seizure in a single atomic transaction.

## How it works

For tested operator instructions, quote discovery, issuer eligibility, sample events, and the multi-route specification, see the [RWA liquidation operator guide and specification](../liquidations.md).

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

`is_liquidatable` reads the user's debt from the pool and the health factor from the vault. A position is liquidatable when debt is positive and the health factor is below 10,000 bps. The engine also verifies it is the vault's registered engine, that vault Liquidation is not paused, and that pool Repay is not paused.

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

## Key entry points

| Function | Access | Purpose |
| --- | --- | --- |
| `liquidate` | liquidator | Direct atomic settlement (8% bonus) |
| `is_liquidatable` | read | Debt > 0 and health factor < 10,000 bps |
| `calculate_partial_repayment` | read | Solver: max repay under target HF and close factor |
| `calculate_bonus` | read | 8% bonus, rounded up |
| `open_auction` | permissionless | Open a bounded Dutch auction lot (0 funds moved) |
| `preview_auction_fill` | read | Non-reserving quote for a lot at current price |
| `bid_auction` | buyer | Bounded atomic auction fill (`expected_version`, limits, deadline) |
| `close_lot` | permissionless | Persist terminal lot outcome (`Expired`, `Cured`, `Superseded`, `Exhausted`, `Filled`) |
| `get_sale_status` | read | Live lot status + `outstanding_debt` without writing storage |
| `get_auction_lot` | read | Stored `AuctionLot` record with effective expiry |
| `get_active_auction` | read | Active `AuctionLot` for a borrower, if any |
| `get_auction_price_bps` | read | Current descending auction price in bps |
| `bump_auction_ttl` | permissionless | Extend persistent storage TTL for a lot |

Source: [contracts/liquidation-engine](../../contracts/liquidation-engine) · [Operator and integration guide](../liquidations.md#operator-and-integration-guide-released-abi)

## Auction settlement and status

`bid_auction(buyer, lot_id, AuctionBid)` authenticates the buyer and binds
`expected_version`, `max_payment`, per-asset `min_collateral_out`, and `deadline`.
Use `preview_auction_fill` to obtain current quantities; previews are not reservations.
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
| `Filled` | Auction target reached or its fill restored health/cleared debt. Inspect outstanding debt; this is not necessarily full loan repayment. |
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
- Legacy `Liquidated` is still emitted by direct liquidation. It describes the
  same settlement: do **not** sum it with `SaleSettled`.
- `AuctionOpened`, `AuctionExpired`, and `AuctionUpdated` describe lifecycle,
  never repayment. `AuctionUpdated` includes version, status and remaining target.
  A query may show effective expiry before a caller persists a closure event.
- Failed calls have no successful settlement event; reverted diagnostic events
  are not settlement records.

This branch includes prerequisite lots/pricing/shared-settlement work from PRs
#915, #916 and #918. Soroswap settlement (#899) and protected direct buy (#896)
are not implemented here. Future swap settlement must invoke
`reconcile_after_sale` only after verified repayment and publish the same accounting
schema with an explicit swap route; no swap success or issuer coverage is claimed.
