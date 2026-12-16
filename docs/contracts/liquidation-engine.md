# Liquidation Engine

The engine is the settlement layer. It monitors position health, solves how much debt a liquidator may repay, and coordinates repayment and collateral seizure in a single atomic transaction.

## How it works

For the proposed direct-buy, Soroswap and Dutch auction routes, see the [RWA liquidation contributor guide](../liquidations.md).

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
| `liquidate` | liquidator | Full atomic settlement |
| `is_liquidatable` | read | Debt > 0 and health factor < 10,000 bps |
| `calculate_partial_repayment` | read | Solver: max repay under target HF and close factor |
| `calculate_bonus` | read | 8% bonus, rounded up |

Source: [contracts/liquidation-engine](../../contracts/liquidation-engine)
