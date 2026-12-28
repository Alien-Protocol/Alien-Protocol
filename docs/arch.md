# Contract architecture

Five contracts, one shared library. Each contract owns a single responsibility — no contract holds state it doesn't govern.

## Contract interaction map

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#0B1020", "lineColor": "#A78BFA", "textColor": "#F8FAFC"}}}%%
flowchart TD
    U([User])
    V[Collateral Vault]
    P[Lending Pool]
    O[Oracle Adapter]
    E[Liquidation Engine]
    F[Deployment Factory]

    U -->|deposit / withdraw| V
    U -->|borrow / repay / supply| P
    V -->|price request| O
    E -->|price request| O
    E -->|seize collateral| V
    E -->|repay debt| P
    P -->|check health| V
    F -->|"deploy + init"| V & P & O & E

    classDef user    fill:#0891B2,stroke:#67E8F9,color:#fff
    classDef vault   fill:#7C3AED,stroke:#C4B5FD,color:#fff
    classDef pool    fill:#2563EB,stroke:#93C5FD,color:#fff
    classDef oracle  fill:#D97706,stroke:#FDE68A,color:#fff
    classDef engine  fill:#DC2626,stroke:#FCA5A5,color:#fff
    classDef factory fill:#374151,stroke:#9CA3AF,color:#fff
    class U user
    class V vault
    class P pool
    class O oracle
    class E engine
    class F factory
```

## Collateral Vault

Holds collateral tokens, enforces risk parameters, and gates withdrawals by health.

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#0B1020", "lineColor": "#A78BFA", "textColor": "#F8FAFC"}}}%%
sequenceDiagram
    actor User
    participant Vault
    participant Oracle

    User->>Vault: deposit(asset, amount)
    Vault-->>User: position updated

    User->>Vault: withdraw(asset, amount)
    Vault->>Oracle: get_price_or_fail(asset)
    Oracle-->>Vault: price
    Vault-->>User: tokens (if health factor ≥ 10 000 bps)
```

**Key entry points:** `deposit` · `withdraw` · `get_position` · `health_factor_for_debt` · `seize_collateral`

Risk metadata (`max_ltv`, `liquidation_threshold`) is locked while any user holds that asset as collateral.

---

## Lending Pool

Manages USDC liquidity, lender shares, and borrower debt.

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#0B1020", "lineColor": "#A78BFA", "textColor": "#F8FAFC"}}}%%
sequenceDiagram
    actor Lender
    actor Borrower
    participant Pool
    participant Vault

    Lender->>Pool: supply(amount)
    Pool-->>Lender: shares minted

    Borrower->>Pool: borrow(amount)
    Pool->>Vault: health_factor_for_debt(user, debt)
    Vault-->>Pool: health factor
    Pool-->>Borrower: USDC (if position supports it)

    Borrower->>Pool: repay(amount)
    Pool-->>Borrower: debt reduced (interest first)
```

**Key entry points:** `supply` · `withdraw_liquidity` · `borrow` · `repay` · `get_user_debt` · `calculate_limit`

Fixed linear APR. Each accrual carries fractional base units forward. Paid interest increases lender share value pro rata.

---

## Oracle Adapter

Resolves a fresh price for each asset from RedStone (pull/push) or Reflector, with staleness validation.

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#0B1020", "lineColor": "#A78BFA", "textColor": "#F8FAFC"}}}%%
flowchart LR
    A[Caller] -->|get_price_or_fail| OA[Oracle Adapter]
    OA --> RS[RedStone Feed]
    OA --> RF[Reflector Feed]
    RS & RF -->|"raw price + timestamp"| OA
    OA -->|scaled price| A
    OA -->|fail-closed on stale| ERR[Error]
```

**Key entry points:** `get_price_or_fail` · `get_display_price` · `get_price_sources` · `publish_price`

Prices are scaled to vault precision. A read fails closed if the timestamp exceeds the configured staleness window (default 3 600 s).

---

## Liquidation Engine

Checks position health and settles unhealthy positions atomically across a shared `Vault` and `Pool` boundary. The released engine supports **direct buy** (`liquidate`) and **Dutch auction** (`open_auction`, `preview_auction_fill`, `bid_auction`, `close_lot`, `get_sale_status`), while Issue #891 also specifies future **Protected Direct Buy** (#896) and **Soroswap Execution** (#899) routes—all settling against the same live debt and collateral. For tested operator instructions, quote discovery, issuer eligibility, and sample events, see the [RWA liquidation operator guide and specification](liquidations.md).

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#0B1020", "lineColor": "#A78BFA", "textColor": "#F8FAFC"}}}%%
sequenceDiagram
    actor Liquidator
    participant Engine
    participant Oracle
    participant Vault
    participant Pool

    Liquidator->>Engine: liquidate(liquidator, user, max_repay_amount)
    Engine->>Pool: get_user_debt(user)
    Engine->>Vault: get_health_factor / get_position(user)
    Engine->>Oracle: get_price_or_fail(assets)
    Oracle-->>Engine: prices
    Engine->>Vault: seize_batch(engine, user, pool, oracle, basket)
    Vault-->>Engine: seized collateral
    Engine->>Liquidator: transfer collateral (+ 8% bonus)
    Engine->>Pool: repay_for(liquidator, user, borrow_asset, repay)
    Liquidator->>Pool: transfer USDC payment (pulled by repay_for)
    Pool-->>Engine: debt reduced (interest first)
```

### Multi-route custody and funding boundaries (#891)

- **Existing `liquidate` & Protected Direct Buy:** The direct buyer fronts USDC directly to `Pool` via `repay_for`. `Engine` only takes transient custody of seized collateral between `Vault.seize_batch` and forwarding to the buyer; `Engine` never holds USDC. Direct buy remains available before an auction opens, while a lot is open, and after an auction expires.
- **Soroswap Execution:** No external buyer fronts USDC. `Engine` seizes the capped collateral basket from `Vault`, swaps it on the pinned Soroswap router (`recipient = Engine`, enforcing `actual_out >= min_out >= repay` and expiry), authorizes `Pool.repay_for(engine, user, borrow_asset, repay)` once, and transfers any `surplus = actual_out - repay` to the borrower (minus any configured executor reward, `0` bps by default). If any leg fails, the entire Soroban transaction rolls back.
- **Dutch Auction:** Opening or expiring a lot moves **no funds and no collateral**—collateral stays in `Vault` and the borrower remains free to cure via `Pool.repay` or `Vault.deposit`. When an eligible bidder accepts the live descending price (partial or full fill), the bidder fronts USDC directly to `Pool` via `repay_for` and receives the purchased collateral slice from `Vault` through `Engine`.

**Implemented entry points:** `liquidate` · `is_liquidatable` · `calculate_partial_repayment` · `calculate_bonus` · `open_auction` · `preview_auction_fill` · `bid_auction` · `close_lot` · `get_sale_status` · `get_auction_lot` · `get_active_auction` · `get_auction_price_bps` · `bump_auction_ttl`

Targets health factor of 11 000 bps after settlement. Full liquidation permitted when partial leaves dust. A failed transfer rolls back the entire sequence.

---

## Deployment Factory

Deploys and initializes all four protocol contracts atomically in one transaction.

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#0B1020", "lineColor": "#A78BFA", "textColor": "#F8FAFC"}}}%%
flowchart LR
    Admin -->|"deploy + config"| Factory
    Factory -->|"upload + init"| Vault & Pool & Oracle & Engine
```

**Key entry point:** `deploy(admin, salt, wasm_hash, config)`

The standard workflow uses Caatinga directly (see [deployment guide](deployment.md)). The factory is an alternative atomic API — not the primary rehearsal path.

---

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

## Testnet pricing

CETES uses RedStone. USDC and EURC use Reflector. An oracle feed provides a valuation; enabling an asset as collateral also requires a vault risk configuration. USTRY was demonstrated with a manual Testnet observation of $1.08. That observation expires for risk calculations under the same 3,600-second freshness limit. A display quote can show an older observation with its timestamp. Borrowing and liquidation use the strict price read. See the [feed guide](oracle-sources.md).

## Wiring a pool

The standard Caatinga workflow is in the [deployment guide](deployment.md). The factory procedure below is an alternative atomic deployment API, not the challenge rehearsal procedure.

1. Upload the release WASMs. Deploy the stateless `deployment-factory` with an empty constructor. Select a signing admin and four distinct 32-byte salts. Each protocol address derives from the admin and its salt. Use those predicted addresses to wire the four instances.
2. Call the factory's `deploy(admin, salt, wasm_hash, config)` once per protocol contract. Pass the initializer arguments **after** the admin in `config`, in the order below. The factory supplies the admin to both the constructor and initializer. Both calls execute in one transaction. For direct deployment, supply the intended admin to the constructor and have that same identity authorize initialization.
3. Initialize the oracle with the administrator, a positive freshness window in seconds, and a `Map<Symbol, Address>` of provider names to contract addresses. The factory's oracle `config` is `[staleness_threshold, providers]`. Select each asset's ordered feeds as described in [oracle sources](oracle-sources.md). For local signed RedStone feeds, authorize publishers, configure signers and quorum, and map the token to its feed symbol.
4. Initialize the vault with the admin, pool, oracle and engine addresses. Initialize the pool with the admin, vault, oracle, borrow token and annual rate in basis points. The borrow token must expose seven decimals and represent one unit of the quote currency. Verify the network, issuer and asset identifier separately.
5. Initialize the engine with the admin, vault, pool and oracle. Check all four instances' configuration before supplying liquidity. Coordinate version changes across contracts. The pool uses the vault's `health_factor_for_debt` entry point.
6. Publish a fresh price and call `add_supported_asset(asset, config)` with the token decimals, oracle price decimals, maximum LTV and liquidation threshold. The vault validates the token decimals against the token contract. The operator supplies the feed precision. Risk metadata is locked while an asset backs an open position.

## Valuation and settlement

One quote unit is 10,000,000 base units. The vault and engine multiply the raw token amount by the raw price with a wide intermediate, apply their combined decimal scale, and round down once. For a mixed position, the lowest origination LTV applies to the total value when borrowing. The lowest liquidation threshold applies when computing health. Default settings are 70% and 80% respectively. A health factor of 10,000 basis points is the liquidation boundary. Debt-free users may withdraw without a current price after the pool confirms zero debt.

The pool charges fixed linear APR on principal. Each accrual carries fractional base units forward. Legacy debts default to zero carried fraction. Repayment pays interest first, caps the debit at outstanding debt and rejects a positive remainder below one quote unit. Closing a debt clears its fractional remainder. Paid interest increases the value of outstanding liquidity-provider shares. Suppliers at settlement time participate pro rata. A new deposit buys shares at the current price. Deposit conversion rounds down and partial withdrawal burns shares rounded up. A deposit that would mint zero shares fails. Call `get_user_supply` for a redeemable asset balance, then `withdraw_liquidity` to collect it subject to available cash. Accrued but unpaid interest does not increase a supplier's balance. Legacy supply balances begin at one share per base unit. Direct token donations do not change the share price.

The vault evaluates a multi-asset seizure against the position before the first transfer. The configured engine submits the basket and both dependency addresses in one call. The liquidation solver targets a health factor of 11,000 basis points, normally up to 50% of debt. It permits full settlement when the capped solution leaves dust or insufficient health. A caller may request a smaller repayment, so the target is not guaranteed. The liquidator signs the engine call, the nested pool repayment and the token transfer to the pool. Seizure uses an 8% bonus rounded up. If collateral cannot cover the entire debt plus bonus, the quote caps repayment at the amount it can cover and preserves at least the pool's minimum residual debt. The borrower still owes the remainder. A position too small for any permitted partial payment requires borrower or third-party repayment. Unpaid principal reduces the cash lenders can redeem. If rounding to an indivisible token would exceed the quoted seizure by a whole quote base unit, the engine rejects the amount. Simulate settlement to select a representable amount for that asset. A failed settlement rolls back token and position changes.

Under the Issue #891 multi-route specification ([liquidations.md](liquidations.md)), Protected Direct Buy, Soroswap execution, and Dutch auction fills share these same live `Vault` and `Pool` solvency, close-factor, minimum residual debt, and atomic-rollback rules: direct buys preserve the 8% bonus, Soroswap swaps return any surplus above settled `repay` to the borrower, and Dutch auctions descend in BPS of oracle value toward a configured price floor (`8,000` bps default) with zero fund custody until a bidder fills.

## Operations and recovery

- Borrowing requires both an active pool and permission from its configured vault. Switching the vault to another pool requires the old pool to confirm zero outstanding principal. A pool with outstanding principal also rejects a vault change. A failure to read debt or health propagates to liquidation eligibility callers.
- Manual price writes apply to unmapped assets. Mapped assets accept signed feed writes and reject observations ahead of ledger time.
- For suspect prices, pause pool borrowing and vault withdrawals and liquidations. Revoke the affected publisher’s authorization while rotating its key. Repayment may stay available independently.
- To resume, check feed identity, units and freshness through `get_price_or_fail`, verify vault and pool addresses, and simulate a valuation and settlement. Unpause the affected operations individually.
- Track expiry ledgers for contract code, instances and persistent entries, including positions, indexes, debt, fractional interest, supplies, prices and config. Budget extensions before expiry and restore archived entries before resuming operations. TTL maintenance is an operator responsibility.
- Read positions with `get_positions_page(offset, limit)`. The maximum page size is 64. Offset pagination reflects the current active index. Use a consistent ledger snapshot or reconcile changes when scanning across ledgers. Each user has a separate slot and reverse lookup. Closing a position moves the final user into the vacated slot. The older full-list getters assemble the whole index and can exceed the read budget on large deployments.
- Token issuer freezes and clawbacks can impair custody. Confirm issuer policy and reconcile vault token balances against recorded collateral before resuming a restricted asset. The protocol has no automatic shortfall compensation.

## Composability and upgrade risks

The vault, pool, oracle, liquidation engine, and token contracts are separate
trust boundaries (and when the Soroswap liquidation route in
[liquidations.md](liquidations.md) is enabled, the pinned Soroswap router and
execution pools form an additional external trust boundary). Every configured
dependency address must be verified before initialization and after an upgrade;
a malicious or incompatible replacement can return false health data, reject
settlement, or redirect token transfers. Dependency rotation is admin-controlled
and should be simulated with zero-debt and active-position cases before
submission.

Cross-contract calls are external call boundaries. Soroban rolls back the whole
transaction when a nested call fails, but callers must still validate returned
values and authorization context. Keep state changes and authorization checks
around nested calls deliberate, and do not add callbacks that can reenter
mutating paths without a clear invariant. Token transfers, oracle reads, pool
permission checks, and liquidation settlement should remain fail-closed.
The native integration suites exercise these boundaries with real contract
instances, including vault/pool borrowing and repayment, engine settlement, and
rejection of an unauthorized liquidation engine (`test_pool_integration` and
`test_engine_integration`).

Upgrading one contract without coordinating its clients can break generated
bindings, method signatures, decimal conventions, storage schemas, or dependency
guards. Upgrade the vault, pool, engine, and oracle as a tested compatibility
set; verify executable and storage versions; and complete any migration before
resuming deposits, borrowing, or liquidation. Provider and token contracts are
external dependencies and can change behavior independently, so monitor their
precision, availability, issuer policy, and freshness assumptions.

Run `npm test`, `npm run contracts:fmt`, and `npm run contracts:lint` locally. For settlement against compiled release artifacts, run `npm run contracts:test:wasm`.

## Vault upgrades and index migration

Version 3 changes the listing and upgrade interfaces. Regenerate clients from the release WASMs and coordinate the vault, pool and engine versions. Legacy pools without the outstanding-principal query cannot satisfy the vault's rotation guard. A live deployment with such a pool needs a separately verified migration plan.

For upgrades initiated by version 3, authorize `upgrade(wasm_hash, expected_version)` and then call `finalize_upgrade()`. Finalization verifies the installed executable hash and the running code's version before publishing the upgrade event. If the expected version is wrong, finalization fails and the admin can submit a corrected upgrade. `get_contract_version()` reports the running binary. When upgrading from version 2, use that version's hash-only upgrade interface, then check the installed code hash and running version directly.

For a vault with the legacy position vector, call `migrate_position_index(32)` repeatedly until it returns zero. Each call indexes up to 32 users and records its cursor in the same transaction. Custody balance changes wait for completion. Paged reads continue to include the remaining legacy users. The admin can then call `migrate(3)` on a vault with an earlier schema. Fresh vaults start at schema 3.
