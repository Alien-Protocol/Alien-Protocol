# Oracle Adapter

The oracle is the pricing layer. It resolves a fresh price per asset from configured feeds (up to four providers in registration order), normalizes decimals, and fails closed: no fresh price, no valuation.

## How it works

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#0B1020", "fontFamily": "Inter, ui-sans-serif, system-ui", "lineColor": "#A78BFA", "textColor": "#F8FAFC"}}}%%
flowchart LR
    Caller([Caller]) o1@-->|get_price_or_fail| OA[Oracle Adapter]
    OA o2@-->|1st| RS[First provider]
    OA o3@-->|2nd fallback| RF[Next provider]
    RS o4@-->|"price + timestamp"| OA
    RF o5@-->|"price + timestamp"| OA
    OA o6@-->|scaled price| Caller
    OA o7@-->|stale / missing| X[Fail closed]

    classDef caller fill:#0891B2,stroke:#67E8F9,stroke-width:2px,color:#FFFFFF
    classDef oracle fill:#D97706,stroke:#FDE68A,stroke-width:2px,color:#FFFFFF
    classDef feed fill:#0EA5E9,stroke:#BAE6FD,stroke-width:2px,color:#FFFFFF
    classDef fail fill:#DC2626,stroke:#FCA5A5,stroke-width:2px,color:#FFFFFF
    classDef flow stroke-dasharray: 8\,5,stroke-dashoffset: 600,animation: dash 30s linear infinite

    class Caller caller
    class OA oracle
    class RS,RF feed
    class X fail
    class o1,o2,o3,o4,o5,o6,o7 flow
```

## Core flows

### Price resolution

`get_price_or_fail` tries configured asset feeds in provider registration order, returning the first valid fresh price. All sources use the global staleness window; if all sources fail, the read fails. Manual (unmapped) assets enforce the global staleness threshold directly. A display quote (`get_display_price`) may show an older observation with its timestamp, but borrowing and liquidation always use the strict read.

### Publication

Two write paths, never mixed:

- **Mapped assets** accept signed RedStone pushes via `write_prices`. The payload is verified against configured signers and quorum, rejects observations ahead of ledger time, and propagates to every asset mapped to the feed.
- **Unmapped assets** accept manual `set_price` from the admin or an authorized feeder. Timestamps must be strictly newer than the stored one and not in the future.

### Freshness

The staleness threshold (default 3,600 seconds) bounds every risk-relevant read. RedStone signs in milliseconds, manual feeds in seconds; freshness checks convert accordingly. Any read that cannot prove freshness returns an error rather than a price.

## Feed configuration

Providers and asset feed identifiers are configured by the admin. An oracle feed provides a valuation; enabling an asset as collateral additionally requires a vault risk configuration. See [oracle sources](../oracle-sources.md).

## Key entry points

| Function | Access | Purpose |
| --- | --- | --- |
| `get_price_or_fail` | read | Fresh price or revert (fail closed) |
| `get_display_price` | read | Display quote with timestamp |
| `get_price_sources` | read | Feed mappings per asset |
| `set_price` | admin / feeder | Manual write, unmapped assets only |
| `write_prices` | admin / feeder | Signed RedStone push, mapped assets |
| `set_price_sources` | admin | Per-asset provider/feed mappings |
| `set_provider` / `remove_provider` | admin | Add, replace, or remove a provider (maximum four) |
| `get_provider_order` | read | Provider registration priority |
| `upgrade` | admin | Replace uploaded WASM while preserving address and storage |
| `set_redstone_config` | admin | Signers and quorum threshold |
| `add_authorized_feeder` / `remove_authorized_feeder` | admin | Feeder allowlist |

Source: [contracts/oracle-adapter](../../contracts/oracle-adapter)
