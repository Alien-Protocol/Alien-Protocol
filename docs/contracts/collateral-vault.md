# Collateral Vault

The vault is the custody layer. It holds collateral tokens, tracks each wallet's position, enforces risk parameters, and is the only contract authorized to release seized collateral to the liquidation engine.

## How it works

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#0B1020", "fontFamily": "Inter, ui-sans-serif, system-ui", "lineColor": "#A78BFA", "textColor": "#F8FAFC"}}}%%
flowchart LR
    User([User]) v1@-->|deposit| Vault[Collateral Vault]
    Vault v2@-->|get_price_or_fail| Oracle[Oracle Adapter]
    Oracle v3@-->|fresh price| Vault
    Vault v4@-->|withdraw, only if position stays healthy| User
    Engine[Liquidation Engine] v5@-->|seize_batch| Vault
    Vault v6@-->|seized collateral| Engine

    classDef user fill:#0891B2,stroke:#67E8F9,stroke-width:2px,color:#FFFFFF
    classDef vault fill:#7C3AED,stroke:#C4B5FD,stroke-width:2px,color:#FFFFFF
    classDef oracle fill:#D97706,stroke:#FDE68A,stroke-width:2px,color:#FFFFFF
    classDef engine fill:#DC2626,stroke:#FCA5A5,stroke-width:2px,color:#FFFFFF
    classDef flow stroke-dasharray: 8\,5,stroke-dashoffset: 600,animation: dash 30s linear infinite

    class User user
    class Vault vault
    class Oracle oracle
    class Engine engine
    class v1,v2,v3,v4,v5,v6 flow
```

## Core flows

### Deposit

`deposit` requires user authorization, checks that deposits are not paused and the asset is supported, credits the position, then pulls the tokens from the user. Assets are allowlisted by the admin with per-asset risk parameters.

### Withdraw

`withdraw` re-values the position against current debt. The vault asks the lending pool for the user's debt, fetches a fresh price from the oracle for every non-zero collateral asset, and simulates the post-withdrawal health factor. The withdrawal proceeds only if the remaining position keeps a health factor of at least 10,000 basis points. Debt-free users may withdraw without a current price once the pool confirms zero debt.

### Seizure

`seize_batch` is callable only by the registered liquidation engine, and only while liquidations are not paused. The vault re-checks that the position is liquidatable (debt above zero, health factor below 10,000 bps) before debiting and transferring the basket. The engine must also pass the vault's registered pool and oracle addresses, and both must match.

## Risk parameters

Per asset: token decimals, oracle price decimals, maximum LTV, and liquidation threshold. The liquidation threshold must be strictly greater than the maximum LTV. A multi-asset position uses the most conservative value: the minimum liquidation threshold among its non-zero assets for health, and the minimum LTV for origination limits. Risk metadata is locked while any user holds the asset as open collateral.

## Valuation

One quote unit is 10,000,000 base units. Collateral value is computed with a wide intermediate and rounded down, so valuation never overstates. Health factor is normalized collateral times the liquidation threshold, divided by debt; 10,000 bps is the liquidation boundary.

## Key entry points

| Function | Access | Purpose |
| --- | --- | --- |
| `deposit` | user | Deposit a supported asset |
| `withdraw` | user | Withdraw, subject to post-withdrawal health |
| `get_position` | read | User's collateral basket |
| `get_positions_page` | read | Paged index, max 64 per page |
| `get_collateral_value` | read | Normalized collateral value |
| `get_health_factor` | read | Health factor in bps |
| `can_originate` | pool | Pool permission + Borrow not paused |
| `seize_batch` | engine | Seize collateral for settlement |
| `add_supported_asset` / `remove_supported_asset` | admin | Asset allowlist |
| `pause` / `unpause` | admin | Per-operation pause flags |

Source: [contracts/collateral-vault](../../contracts/collateral-vault)
