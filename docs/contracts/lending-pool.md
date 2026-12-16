# Lending Pool

The pool is the liquidity layer. It holds the borrow asset (USDC), tracks suppliers' shares, and records borrowers' principal and interest. It never touches collateral; it asks the vault for that.

## How it works

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#0B1020", "fontFamily": "Inter, ui-sans-serif, system-ui", "lineColor": "#A78BFA", "textColor": "#F8FAFC"}}}%%
flowchart LR
    Lender([Lender]) p1@-->|supply| Pool[Lending Pool]
    Borrower([Borrower]) p2@-->|borrow| Pool
    Pool p3@-->|health check| Vault[Collateral Vault]
    Vault p4@-->|limit / health| Pool
    Pool p5@-->|USDC out| Borrower
    Borrower p6@-->|repay, interest first| Pool
    Lender p7@-->|withdraw_liquidity| Pool

    classDef user fill:#0891B2,stroke:#67E8F9,stroke-width:2px,color:#FFFFFF
    classDef pool fill:#2563EB,stroke:#93C5FD,stroke-width:2px,color:#FFFFFF
    classDef vault fill:#7C3AED,stroke:#C4B5FD,stroke-width:2px,color:#FFFFFF
    classDef flow stroke-dasharray: 8\,5,stroke-dashoffset: 600,animation: dash 30s linear infinite

    class Lender,Borrower user
    class Pool pool
    class Vault vault
    class p1,p2,p3,p4,p5,p6,p7 flow
```

## Core flows

### Supply

`supply` pulls the borrow asset and mints shares. A first deposit mints one share per base unit; later deposits buy shares at the current price. Deposit conversion rounds down, and a deposit that would mint zero shares fails. Paid interest increases the value of outstanding shares, so suppliers at settlement time participate pro rata. Direct token donations to the pool do not change the share price.

### Borrow

`borrow` requires pool Borrow not paused and the vault's `can_originate` (correct pool + vault Borrow not paused). The pool asks the vault for the collateral value, applies the minimum max-LTV among the user's non-zero assets, and rejects anything above that limit or above available liquidity. Interest is fixed linear APR on principal, with each accrual carrying fractional base units forward. The first borrow sets the debt's rate and accrual clock.

### Repay

`repay` (or `repay_for`, paid by any address) applies the payment to interest first, then principal. A partial repayment that would leave non-zero debt below the minimum residual is rejected, so debts never end in unrepresentable dust. Closing a debt clears its fractional remainder. Paid interest is credited to suppliers.

### Withdraw liquidity

`withdraw_liquidity` burns shares (rounded up) for the requested asset amount, subject to available cash: total supply minus outstanding principal. Unpaid principal reduces what lenders can redeem.

## Accounting invariants

- Interest is simple, never compounded on accrued interest.
- Accrued but unpaid interest does not increase a supplier's balance.
- Partial withdrawal burns shares rounded up; deposit mints rounded down.
- `get_user_supply` reports the redeemable asset balance; collect via `withdraw_liquidity`.

## Key entry points

| Function | Access | Purpose |
| --- | --- | --- |
| `supply` | user | Deposit liquidity, mint shares |
| `withdraw_liquidity` | user | Redeem shares for the borrow asset |
| `borrow` | user | Draw USDC against vault collateral |
| `repay` / `repay_for` | user / payer | Pay down debt, interest first |
| `get_user_debt` | read | Total debt (principal + accrued interest) |
| `calculate_limit` | read | Max debt from collateral and min LTV |
| `get_available_liquidity` | read | Supply minus outstanding principal |
| `get_utilization_bps` | read | Utilization, clamped to 10,000 bps |

Source: [contracts/lending-pool](../../contracts/lending-pool)
