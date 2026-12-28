# RWA liquidation specification and operator guide

The lending pool recovers a loan when it receives the configured borrow asset (USDC in these examples). In the released ABI ([LiquidationContract](../contracts/liquidation-engine/src/lib.rs)), liquidations settle via **direct buy** (`liquidate`) or **Dutch auction** (`open_auction` / `preview_auction_fill` / `bid_auction` / `close_lot`). In both routes, `Engine` checks eligibility, seizes the collateral basket from `Vault`, forwards the collateral to the buyer/bidder, and calls `Pool.repay_for` to pull USDC directly from the buyer/bidder into `Pool`. Any failed check or transfer rolls back the entire transaction atomically. The buyer can subsequently hold, redeem, or resell the RWA collateral outside the pool. [Engine implementation](../contracts/liquidation-engine/src/liquidate.rs) · [Auction implementation](../contracts/liquidation-engine/src/auction.rs) · [Pool repayment](../contracts/lending-pool/src/repay.rs) · [Pool liquidity](../contracts/lending-pool/src/liquidity.rs) · [Protocol architecture](arch.md) · [Engine contract reference](contracts/liquidation-engine.md)

> [!NOTE]
> **Released ABI vs. Target Roadmap:** `liquidate` and the Dutch auction suite (`open_auction`, `bid_auction`, `close_lot`, `get_sale_status`, `get_auction_lot`, `get_active_auction`, `get_auction_price_bps`, `preview_auction_fill`, `bump_auction_ttl`) are **implemented** in the released ABI. Protected `direct_buy` (#896) and `liquidate_via_soroswap` (#899) remain target roadmap routes and are not yet exposed by `LiquidationContract`.

## Operator and integration guide (released ABI)

### 1. Configuration and wiring

Deploy the four core contracts first so their addresses are known, then initialize **Oracle → Vault → Pool → Engine** (see [deployment guide](deployment.md) and [Caatinga workflow](../caatinga/README.md)).

1. **Initialize contracts:**
   - `Oracle.initialize(admin, staleness_threshold, providers)` (default staleness `3_600` s).
   - `Vault.initialize(admin, pool, oracle, engine)` and confirm `Vault.set_liquidation_engine(engine)` matches `Engine.address` (required by both `liquidate` and `open_auction` / `bid_auction`).
   - `Pool.initialize(admin, vault, oracle, borrow_token, interest_rate_bps)` (`borrow_token` must have 7 decimals, e.g. Testnet USDC; default `V1_BORROW_APR_BPS = 800`).
   - `Engine.initialize(admin, vault, pool, oracle)`.
2. **Configure assets and prices:**
   - Publish a fresh price (`Oracle.set_price` or configured RedStone/Reflector feed) before adding collateral.
   - Register each RWA collateral token on `Vault.add_supported_asset(asset, AssetConfig)` with `token_decimals` (`7`), `oracle_price_decimals` (`7`), `max_ltv_bps` (`7_000` default), and `liquidation_threshold_bps` (`8_000` default).
3. **Released economic constants and auction policy defaults:**
   - Read `Engine.get_sale_policy(asset)` for each collateral asset. The admin can call `Engine.set_sale_policy(asset, SalePolicy)` to configure `direct_enabled`, `auction_enabled`, auction parameters and an optional `soroswap_router`. Defaults apply only when no policy is stored; router approval does not itself enable the planned swap entry point.
   - `HEALTHY_HF_BPS = 10_000` (1.00×), `TARGET_HF_BPS = 11_000` (1.10×), `CLOSE_FACTOR_BPS = 5_000` (50%), `LIQUIDATION_BONUS_BPS = 800` (8%), `MIN_REMAINING_DEBT = 10_000_000` (`1.0000000` USDC).
   - Dutch auction defaults (`default_auction_params()`): `duration_secs = 3_600` (allowed `300..=86_400`), `start_price_bps = 10_000` (allowed `10_000..=11_000`), `price_floor_bps = 8_000`, `max_discount_bps = 2_000` (allowed `0..=5_000`), `executor_reward_bps = 0` (allowed `0..=500`), `MAX_LOT_BASKET_ASSETS = 16`.
4. **Pause controls and TTL maintenance:**
   - `VaultPauseFlag::Liquidation` or `PoolPauseFlag::Repay` blocks `liquidate`, `open_auction`, and `bid_auction` (`EngineError::VaultPaused` / `PoolPaused`). `close_lot` and read queries remain available.
   - Operators must keep persistent auction entries alive by calling `Engine.bump_auction_ttl(lot_id)` before Soroban storage archival.

### 2. Collateral resale vs. Pool USDC receipt

The protocol strictly separates **how the lending pool recovers USDC** from **how a liquidator monetizes seized RWA collateral**:

- **How the Pool receives USDC:** Every implemented settlement (`liquidate` and `bid_auction`) pulls the borrow asset (**USDC**) directly from the buyer/bidder into `Pool` via `Pool.repay_for(payer, borrower, borrow_asset, repay)`. `Pool` credits accrued interest first (increasing lender share value pro rata) and reduces principal second, immediately increasing `Pool.get_available_liquidity()` (`total_supply - total_borrowed`) so lenders can redeem via `Pool.withdraw_liquidity`. `Pool` never receives, holds, or sells RWA collateral.
- **How a liquidator resells collateral:** `Vault.seize_batch` transfers the seized RWA tokens `Vault -> Engine -> Buyer` in the same atomic transaction. `Engine` retains none of the tokens moved by a successful direct or auction settlement; any pre-existing balance is outside that settlement. After settlement, the buyer owns the RWA tokens outright and can hold them to maturity, redeem them with the RWA issuer, or resell them on an external DEX/OTC venue (such as Soroswap) independently of the lending pool. *(An atomic on-chain `liquidate_via_soroswap` route is specified for #899 below, but is not yet in the released ABI.)*

### 3. Issuer eligibility (regulated RWA / SAC tokens)

For Stellar Asset Contracts (SACs) with `AUTH_REQUIRED` and `AUTH_REVOCABLE` flags:

- **Every custody hop must be authorized and unfrozen:** Both `Vault -> Engine -> Buyer` (collateral) and `Buyer -> Pool` (USDC) must succeed at settlement time.
- **Fail-closed atomic rollback:** Missing buyer trustline/approval, revoked `Engine` or `Buyer` authorization, frozen `Vault` collateral balance, or a frozen funded `Buyer` USDC balance reverts the entire transaction with zero balance, debt, lot, or event changes—including multi-asset mixed baskets where the final asset transfer fails.
- **Authoritative check:** Issuers can revoke authorization between quote preview and submission, so transaction simulation/execution is authoritative.

### 4. Quote discovery and auction timing

1. **Check eligibility and live debt:**
   - `Engine.is_liquidatable(user)` → `true` when `Pool.get_user_debt(user) > 0` and `Vault.get_health_factor(user) < 10_000`.
   - `Engine.calculate_partial_repayment(user)` → maximum permitted repayment under the `50%` close factor and `11_000` bps target HF (or full/capped close when partial leaves dust or insufficient health).
   - `Engine.calculate_bonus(repay)` → 8% direct-buy bonus (`ceil_div(repay * 800, 10_000)`).
2. **Open or inspect an auction lot:**
   - `Engine.get_active_auction(user)` → returns `Option<AuctionLot>` if an active lot exists; otherwise anyone can call `Engine.open_auction(user)` (moves `0` USDC and `0` RWA).
   - `Engine.get_sale_status(lot_id)` → returns `SaleStatus { lot, outstanding_debt }` reflecting live cure, expiry, market rebind, and available collateral without mutating storage.
   - `Engine.get_auction_price_bps(lot_id)` → current descending price in bps (`10_000` at `started_at`, descending linearly to `8_000` at `expires_at = started_at + 3_600`). Crossover with the 8% direct-buy bonus (`10_000 / 1.08 ≈ 9_259` bps) occurs at ~37% elapsed (`t ≈ 1_333` s for a `3_600` s lot).
3. **Preview and submit a bounded bid:**
   - `Engine.preview_auction_fill(lot_id, max_repay_amount)` → returns `AuctionFillQuote { lot_id, lot_version, price_bps, repay_amount, seized_value_quote, collateral_out, remaining_repay_after }`. Previews are **not reservations**.
   - Construct `AuctionBid { expected_version, max_payment, min_collateral_out, deadline }` from the preview and call `Engine.bid_auction(buyer, lot_id, terms)`.
   - If the lot version changed (due to a competing fill or direct buy), `bid_auction` fails with `EngineError::StaleLot` (`#17`); re-preview before retrying.

### 5. Direct buys, expiry, and unsold debt

- **Direct buys (`liquidate`):** A funded eligible buyer distinct from the borrower can call `Engine.liquidate(liquidator, user, max_repay_amount)` when the position is liquidatable, enough collateral permits direct sales to cover the requested basket, and the dependencies are unpaused—before an auction opens, while an auction is open (which reconciles the active lot's basket and bumps `lot.version`), or after an auction expires. Returns `LiquidationResult { user, repaid, seized, bonus }`.
- **Expiry (`now >= expires_at`):** `get_sale_status(lot_id)` immediately reports `AuctionStatus::Expired` once `now >= expires_at`. Calling `Engine.close_lot(lot_id)` persists the terminal status (`Expired`, `Cured`, `Superseded`, `Exhausted`, or `Filled`) with **zero fund movement** and is idempotent.
- **Unsold debt and shortfall:** If an auction expires with zero bids or finishes `Exhausted` (collateral depleted below debt), `SaleStatus.outstanding_debt` and `Pool.get_user_debt(user)` keep the unpaid principal and interest live. Unpaid principal reduces `Pool.get_available_liquidity()` (`total_supply - total_borrowed`) until repaid or recovered. Operators can immediately fall back to `liquidate` or call `open_auction(user)` to open a fresh `lot_id` against the live position.

### 6. Reproducible local fixture and Stellar CLI commands

#### Run the local native and release-WASM fixtures

Build the `collateral-vault` and `oracle-adapter` WASM fixtures first (required by upgrade tests), then run the `liquidation-engine` suite, or build all release WASMs and run the integration suite against compiled WASM artifacts:

```bash
# 1. Native test suite (includes all liquidation-engine unit + integration tests)
cargo build --locked -p collateral-vault -p oracle-adapter --target wasm32v1-none --release
cargo test --locked -p liquidation-engine

# 2. Release-WASM integration suite (exercises real compiled .wasm contracts)
make test-wasm
```

#### Stellar CLI examples (released ABI)

Set `ENGINE`, `VAULT`, `POOL`, `USER`, `BUYER`, and `LOT_ID` from your deployment (`caatinga/caatinga.artifacts.json` on Testnet). Use account addresses for contract arguments and a configured signing identity as the CLI source. Verify the deployed ABI before invoking these commands. Set `BID_TERMS_JSON` from a fresh preview: copy its `lot_version` into `expected_version`, set your `max_payment` and per-asset `min_collateral_out`, and use a future ledger timestamp as `deadline` before the lot expires. Re-preview after any competing fill; never reuse the historical sample values below.

```bash
# Quote discovery
stellar contract invoke --id "$ENGINE" --network testnet -- is_liquidatable --user "$USER"
stellar contract invoke --id "$ENGINE" --network testnet -- calculate_partial_repayment --user "$USER"
stellar contract invoke --id "$ENGINE" --network testnet -- get_active_auction --user "$USER"

# Open a Dutch auction (permissionless, 0 funds moved)
stellar contract invoke --id "$ENGINE" --source "$BUYER" --network testnet -- open_auction --user "$USER"

# Preview and bid on an open lot
stellar contract invoke --id "$ENGINE" --network testnet -- preview_auction_fill --lot_id "$LOT_ID" --max_repay_amount 1000000000
stellar contract invoke --id "$ENGINE" --source "$BUYER" --network testnet -- bid_auction \
  --buyer "$BUYER" --lot_id "$LOT_ID" \
  --terms "$BID_TERMS_JSON"

# Direct buy (available before, during, or after auction expiry)
stellar contract invoke --id "$ENGINE" --source "$BUYER" --network testnet -- liquidate \
  --liquidator "$BUYER" --user "$USER" --max_repay_amount 1000000000

# Inspect live status, close expired/cured lot, and maintain TTL
stellar contract invoke --id "$ENGINE" --network testnet -- get_sale_status --lot_id "$LOT_ID"
stellar contract invoke --id "$ENGINE" --source "$BUYER" --network testnet -- close_lot --lot_id "$LOT_ID"
stellar contract invoke --id "$ENGINE" --source "$BUYER" --network testnet -- bump_auction_ttl --lot_id "$LOT_ID"
```

### 7. Verified sample events and balance checks (local fixture)

The assertions below are verified in [test_engine_integration.rs](../contracts/liquidation-engine/src/tests/test_engine_integration.rs) against both native and release-WASM contracts:

#### Sample A — Successful Dutch auction partial fill then full fill (`auction_partial_then_full_settles_once_and_matches_events`)

- **Setup:** Borrower deposits `1,000.0000000` RWA (`10_000_000_000` base units) at `$1.00`, borrows `500.0000000` USDC (`5_000_000_000`), and oracle price drops to `$0.55` (`5_500_000`). `open_auction(user)` creates lot `lot_id = 1`, `version = 1`, `status = Open`.
- **Partial fill (`bid_auction` with `max_payment = 1_000_000_000` = `100.0000000` USDC):**
  - **Emitted `SaleSettled` event** (from `Engine`):
    - Topic: `[borrower]`
    - Data: `{ payer: buyer, route: SaleRoute::Auction, lot_id: Some(1), collateral: [{ asset: RWA, amount: first.collateral_out[0].amount }], repaid: first.repay_amount }`
  - **Lifecycle events:** `AuctionOpened` on open; `AuctionUpdated { borrower, lot_id: 1, version: 2, status: AuctionStatus::Open, remaining_repay }` on partial fill.
  - **Balance & state checks after partial fill:**
    - `Pool` USDC balance: `cash_before + first.repay_amount`
    - `Pool.get_user_debt(user)`: `debt_before - first.repay_amount`
    - `Buyer` RWA balance: `first.collateral_out[0].amount`
    - `lot.basket[0].amount`: `10_000_000_000 - first.collateral_out[0].amount`
    - Re-submitting the old `AuctionBid` (`expected_version = 1`) fails with `EngineError::StaleLot` (`#17`).
- **Second fill (`bid_auction` with updated `expected_version = 2`, `max_payment = i128::MAX`):**
  - `get_sale_status(lot_id).lot.status == AuctionStatus::Filled`
  - `Pool.get_user_debt(user) == debt_before - first.repay_amount - second.repay_amount`
  - `Engine` RWA balance `== 0` and `Engine` USDC balance `== 0`.

#### Sample B — Failed route followed by direct purchase (`auction_failed_limits_auth_and_funding_leave_all_accounting_unchanged` & `expired_zero_bid_lot_preserves_debt_and_direct_purchase_and_retry`)

1. **Failed auction bid rolls back cleanly:**
   - Submitting `bid_auction` with `deadline < now` returns `Err(Ok(EngineError::TermsExpired))` (`#18`); with `min_collateral_out` above available fill returns `Err(Ok(EngineError::CollateralLimit))` (`#19`); with an unfunded buyer or missing auth fails.
   - **Balance & event check:** `sale_snapshot` confirms **zero change** to `Pool.get_user_debt(user)`, `Pool.get_total_supply()`, `Pool.get_total_borrowed()`, `Vault.get_position(user)`, `AuctionLot`, and all participant RWA/USDC balances (`user`, `buyer`, `vault`, `engine`, `pool`, `lp`), and **zero** `SaleSettled` events are persisted.
2. **Expired zero-bid lot followed by direct purchase (`liquidate`):**
   - Advance ledger timestamp to `lot.expires_at` with zero bids.
   - `get_sale_status(lot_id).lot.status == AuctionStatus::Expired`; `close_lot(lot_id)` persists `AuctionStatus::Expired` and emits `AuctionExpired { borrower, lot_id, version }` with **`0` USDC and `0` RWA moved** (`Pool.get_user_debt(user)` and `Pool` USDC balance unchanged).
   - **Follow-up direct purchase:** Calling `liquidate(liquidator, user, 100_000_000)` settles atomically at the 8% bonus, emits **one** `SaleSettled { borrower, payer: liquidator, route: SaleRoute::Direct, lot_id: None, collateral, repaid }` (plus legacy `Liquidated` — do **not** sum both), reduces `Pool.get_user_debt(user)` by `repaid`, credits `Pool` USDC `+repaid`, and delivers `collateral` to `liquidator`.
   - Calling `open_auction(user)` afterward opens a fresh `lot_id` (`fresh.lot_id > lot.lot_id`) against any remaining liquidatable debt.

---

## Overview and routes

Issue #891 defines the multi-route liquidation design and economic specification. The engine supports the legacy direct purchase and Dutch auction. The protected direct buy and Soroswap interfaces are specified for follow-up implementation. All routes settle against the same live `Pool` debt and `Vault` collateral while preserving borrower cure. See the [entry points, units, authorization and typed errors](contracts/liquidation-engine.md#units-identifiers-and-deadlines).

```mermaid
flowchart TD
    P["Liquidatable position (debt > 0 and HF < 10 000 bps)"] --> Q["Preview live debt and collateral basket"]
    Q --> D["Protected direct buy (buyer fronts USDC)"]
    Q --> S["Soroswap route (venue swaps basket to USDC)"]
    Q --> A["Open Dutch auction (no funds or collateral moved)"]
    A --> B["Eligible bidder accepts current descending price"]
    A --> C["Borrower cures via repay or deposit"]
    A --> X["Expiry without full fill (moves no funds)"]
    X --> Q
    D --> V["Recheck live debt, health, basket and limits; settle once"]
    S --> V
    B --> V
    V --> R["Pool receives USDC, credits interest first, reduces principal"]
```

| Route | Status | Who fronts USDC | Terms enforced on chain |
| --- | --- | --- | --- |
| Legacy direct buy (`liquidate`) | Implemented | Liquidator authorizes `Pool.repay_for` to pull `repay`. Liquidator receives seized basket (+ 8% bonus). | Live eligibility, close factor / target HF solver, 8% bonus rounded up, indivisible-token guard, atomic rollback. |
| Protected direct buy (`direct_buy`) | Target (#896) | Buyer authorizes `Pool.repay_for` to pull `repay`. Buyer receives seized basket (+ 8% bonus). | `max_repay_amount`, per-asset `min_collateral_out`, `deadline`, and issuer transfer restrictions. The auction lifecycle permits competing direct fills. |
| Soroswap (`liquidate_via_soroswap`) | Target (#897–#899) | **No external buyer fronts USDC.** Approved Soroswap venue swaps the seized basket for USDC; `Engine` transiently receives proceeds and authorizes `Pool.repay_for` once. | Pinned router and `borrow_asset` (USDC), bound path and `recipient = Engine`, `max_input` cap, `actual_out >= min_out >= repay`, and `deadline`. Surplus returns to borrower; roll back every leg on failure. |
| Dutch auction (`open_auction`, `bid_auction`, `close_lot`) | Implemented | **Open / expire move no funds.** On fill, eligible bidder fronts USDC via `Pool.repay_for` and receives the purchased collateral slice. | `lot_version`, `price_floor_bps`, `max_payment`, `min_collateral_out`, `deadline`, `remaining_repay`, live debt, and live health. |

SoroSwap’s SDK can discover quotes and build transactions. For issue #897, demonstrate that the selected path is callable within one Soroban transaction on the intended network and record the router version, asset IDs, ledger, and simulated balance changes. Blend provides a reference for descending-price auctions and partial fills; its liability-transfer model differs from this project’s requirement to receive USDC at settlement. [Soroswap SDK](https://github.com/soroswap/sdk) · [Blend auction mechanics](https://docs.blend.capital/users/auctions)

### Soroswap route verification (#897)

- **Callable router ABI (primary source — `soroswap/core` `SoroswapRouter`):**
  ```rust
  fn swap_exact_tokens_for_tokens(
      env: Env,
      amount_in: i128,
      amount_out_min: i128,
      path: Vec<Address>,
      to: Address,
      deadline: u64,
  ) -> Vec<i128>;
  ```
- **Network deployment:** Official Testnet contract IDs are published in [`soroswap/core/public/testnet.contracts.json`](https://github.com/soroswap/core/blob/main/public/testnet.contracts.json) (e.g., `router`: `CCJUD55AG6W5HAI5LRVNKAE5WDP5XGZBUDS5WNTIVDU7O264UZZE7BRD`; always re-verify after Testnet resets). Because CI and offline sandboxes have no public Testnet RPC or quote API, [test_soroswap_route.rs](../contracts/liquidation-engine/src/tests/test_soroswap_route.rs) reproduces the exact `SoroswapRouter` ABI against a pinned local router and real SAC tokens.
- **Off-chain discovery vs. on-chain execution:** `@soroswap/sdk` / aggregator quotes are **off-chain and advisory** (they may propose split routes or stale prices). On-chain execution in #899 must call **only** a governance-pinned router with `path[0] == seized_collateral`, `path[last] == borrow_asset` (USDC), `to == Engine`, `amount_in <= max_input`, `actual_out >= amount_out_min >= repay`, and `env.ledger().timestamp() <= deadline`.
- **Transfer authorization and deadline semantics:** The caller/recipient (`to`) authorizes the `path[0]` transfer into the router/pair; `deadline` is a `u64` ledger timestamp in seconds, and any execution with `now > deadline` reverts atomically.
- **Reproducible local router simulation (`cargo test --locked -p liquidation-engine tests::test_soroswap_route`):**
  - Ledger timestamp: `1_000`, `deadline = 1_600`, `amount_in = 432_000_000` (`43.2000000` RWA), `amount_out_min = 400_000_000` (`40.0000000` USDC):
    - **1-hop (`RWA -> USDC`, 0.3% fee):** `amounts = [432_000_000, 430_704_000]` (`43.0704000` USDC delivered).
    - **2-hop (`RWA -> XLM -> USDC`, 0.3% fee/hop):** `amounts = [432_000_000, 430_704_000, 429_411_888]` (`42.9411888` USDC delivered).
- **Unsupported route shapes (rejected atomically with zero balance change):**
  1. Expired deadline (`now > deadline`)
  2. Slippage breach (`actual_out < amount_out_min`)
  3. Empty or single-asset path (`path.len() < 2`)
  4. Cyclic or duplicate-asset path (e.g., `RWA -> USDC -> RWA`)
  5. Unconfigured or missing intermediate pool hop
  6. Split / multi-path aggregator routes (not representable as a single `swap_exact_tokens_for_tokens` call)
  7. Wrong output asset (`path.last() != borrow_asset`) or wrong recipient (`to != Engine`)
  8. Issuer-restricted (`AUTH_REQUIRED`) or fee-on-transfer tokens where the router/pair lacks authorization or cannot deliver exact `actual_out`

---

## Custody and funding architecture

Each route separates **USDC custody**, **collateral custody**, and **who fronts USDC**. At the end of every atomic transaction (whether settled or rolled back), `Engine` must hold **zero USDC** and **zero collateral tokens**.

### Custody and funding per route

```mermaid
sequenceDiagram
    participant B as Direct buyer or auction bidder
    participant E as Engine
    participant V as Vault
    participant P as Pool

    Note over B,P: Routes 1 & 3B — Direct Buy (liquidate / direct_buy) and Dutch Auction Fill (bid_auction)
    B->>E: Authorize fill with bounded terms and lot_version (if auction)
    E->>P: Read accrued debt (get_user_debt)
    E->>V: Check health, oracle prices, and seize_batch(basket)
    V-->>E: Transfer seized collateral tokens
    E->>B: Transfer purchased collateral tokens
    E->>P: Call repay_for(B, borrower, USDC, repay)
    P->>B: Pull authorized USDC payment directly from B to Pool
    P-->>E: Credit interest first, then reduce principal
    E-->>B: Confirm fill, update lot (if auction), emit settlement event
```

```mermaid
sequenceDiagram
    participant K as Permissionless executor
    participant E as Engine
    participant V as Vault
    participant X as Pinned Soroswap router
    participant W as Borrower (surplus recipient)
    participant P as Pool

    Note over K,P: Route 2 — Soroswap Execution (no external USDC buyer)
    K->>E: Submit liquidate_via_soroswap(borrower, terms)
    E->>P: Read accrued debt (get_user_debt)
    E->>V: Check health, oracle prices, and seize_batch(capped_basket)
    V-->>E: Transfer seized collateral tokens to Engine
    E->>X: Swap capped_basket for USDC (recipient = Engine, min_out >= repay)
    X-->>E: Transfer actual_out USDC to Engine
    E->>P: Authorize repay_for(Engine, borrower, USDC, repay) once
    P->>E: Pull exact repay USDC from Engine to Pool
    E->>W: Transfer surplus (actual_out - repay - executor_reward) to Borrower
    Note over E: Engine ends tx with 0 USDC and 0 collateral; any failure rolls back all legs
```

```mermaid
sequenceDiagram
    participant K as Any caller or borrower
    participant E as Engine
    participant V as Vault
    participant P as Pool

    Note over K,P: Route 3A & 3C — Dutch Auction Open, Cure, and Expiry (zero custody movement)
    K->>E: open_auction(borrower)
    E->>P: Read live debt
    E->>V: Verify is_liquidatable and snapshot policy terms into AuctionLot
    Note over V,E: Collateral stays in Vault; 0 USDC and 0 collateral move

    opt Borrower cures before a fill
        K->>P: repay(...) or Vault.deposit(...)
        K->>E: close_lot(lot_id) -> Cured (0 funds moved)
    end

    opt Expiry without full fill (now >= expires_at)
        K->>E: close_lot(lot_id) -> Expired (0 funds moved)
        Note over P,V: Debt & collateral stay live; Direct Buy, Soroswap, or new auction remain available
    end
```

### Step-by-step custody and USDC funding matrix

| Route & phase | Actor | Who fronts USDC | USDC custody path | Collateral custody path | Failure / rollback behavior |
| --- | --- | --- | --- | --- | --- |
| `liquidate` / `direct_buy` | Buyer / Liquidator | **Buyer** | `Buyer -> Pool` (pulled once via `repay_for`) | `Vault -> Engine -> Buyer` | Full atomic rollback; collateral stays in `Vault`, USDC stays with `Buyer`. |
| `liquidate_via_soroswap` | Permissionless executor | **Soroswap venue** (executor fronts 0 USDC) | `Soroswap -> Engine` (`actual_out`); then `Engine -> Pool` (`repay`) and `Engine -> Borrower` (`surplus`) | `Vault -> Engine -> Soroswap` | Any failed check (`actual_out < min_out`, `< repay`, expired, issuer freeze, failed transfer) rolls back all legs. |
| `open_auction` | Permissionless caller | **None** (`0` USDC) | None | Collateral remains in `Vault` under borrower | Reverts cleanly if not liquidatable or an active open lot already exists. |
| `bid_auction` (partial or full) | Eligible bidder | **Bidder** | `Bidder -> Pool` (pulled once via `repay_for`) | `Vault -> Engine -> Bidder` | Stale `lot_version`, expired lot, below-floor / limit breach, or failed transfer rolls back atomically. |
| `close_lot` (expired / cured / superseded) | Permissionless caller | **None** (`0` USDC) | None | Collateral remains in `Vault` | Reverts if lot is still open, un-expired, and position remains liquidatable. |

---

## Route selection, direct-buy availability, borrower cure, and no-buyer outcome

### Route selection

The routes settle against the same live `Pool` debt and `Vault` position. Any eligible buyer or executor can submit a fill for a route enabled on the deployment.

1. **Preview live state (`Q`)**: Read `Pool.get_user_debt(user)`, `Engine.is_liquidatable(user)`, `Engine.calculate_partial_repayment(user)`, `Vault.get_position(user)`, `Vault.get_asset_config(asset)`, and `Oracle.get_price_or_fail(asset)`.
2. **Select Soroswap when executable DEX depth exists**. On a deployment with the swap interface and an approved router for the basket, an executable quote with `min_out >= repay_target` within each `max_input` cap permits settlement without the executor fronting USDC.
3. **Select direct buy for fixed 8% bonus execution**. A funded eligible buyer can call `liquidate` with a repayment cap. Where the protected interface is deployed, `direct_buy` also accepts `min_collateral_out` and `deadline`.
4. **Open a Dutch auction for price discovery**. Anyone can call `open_auction(user)` for a position with eligible collateral. By default the price descends from oracle parity toward `8_000` bps (up to a 20% discount). The borrower can still repay or add collateral and eligible competing routes can still fill.

### Direct-buy availability

- **Legacy preservation:** `liquidate(liquidator, user, max_repay_amount)` retains its ABI and its settlement behavior under default policy.
- **Protected entry point (#896):** `direct_buy(buyer, user, max_repay_amount, min_collateral_out, deadline)` adds slippage, payment, expiry, and issuer-restriction checks (including validating that `buyer` and `Engine` can hold/transfer the RWA when issuer transfer rules or allowlists apply).
- **Alongside auctions:** Direct buy remains available under the live eligibility and policy checks whether an auction is open or expired. A competing direct fill settles against live debt and collateral and updates or supersedes the open lot.

### Borrower cure

Because opening a Dutch auction moves **no collateral** out of `Vault` and creates **no escrow**, the borrower retains full ability to cure the position at any moment before a fill settles:

- **Partial or full repayment:** Calling `Pool.repay` (or third-party `Pool.repay_for`) reduces debt (paying interest first, respecting `MIN_REMAINING_DEBT`) and raises the health factor.
- **Collateral top-up:** Calling `Vault.deposit` adds supported collateral and raises the health factor.
- **Effect on open lots and pending fills:** Every fill path re-verifies `debt > 0` and `HF < 10_000 bps` inside both `Engine` and `Vault.seize_batch`. Once `HF >= 10_000 bps` or `debt == 0`, any subsequent `direct_buy`, `liquidate`, `liquidate_via_soroswap`, or `bid_auction` fails closed, and any caller can invoke `close_lot(lot_id)` to record `Cured` with zero token transfers if the lot is still unexpired.

### No-buyer outcome

If a Dutch auction reaches `expires_at` (`now >= expires_at`) without a fill—or after partial fills that leave remaining debt—and no direct buyer or Soroswap route steps in:

1. **Lot closure moves zero funds:** Calling `close_lot(lot_id)` marks the lot `Expired` without moving collateral or USDC.
2. **Debt remains live:** Remaining principal and interest stay recorded in `Pool` and continue accruing fixed linear APR (`V1_BORROW_APR_BPS`). Remaining collateral stays in `Vault`.
3. **Fallback routes stay open:** `liquidate` remains available for eligible collateral. Protected direct buy and Soroswap can fill where deployed and permitted by policy. A fresh auction gets a new `lot_id` and a higher version if the position remains eligible.
4. **Shortfall and lender liquidity impact:** If collateral cannot cover the full debt plus bonus (`covered < debt`) or no buyer appears at the floor, unpaid principal stays on the borrower’s debt record (`total_borrowed` in `Pool`). Because `Pool.get_available_liquidity() = total_supply - total_borrowed`, unpaid principal directly reduces the USDC cash lenders can withdraw via `withdraw_liquidity` until the debt is repaid or recovered; the protocol provides no automatic shortfall bailout.

---

## Economic specification (#891–#893)

All protocol quote values use 7-decimal precision (`PROTOCOL_QUOTE_PRECISION = 10_000_000` base units per `1.0000000` USDC) and `BPS_DENOMINATOR = 10_000` from [constant.rs](../contracts/shared/src/constant.rs). Issue #891 locks the economic rules and default parameters below for encoding in #893.

### Summary of default economic parameters

| Parameter | Default value | Allowed policy bounds | Scope & rationale |
| --- | --- | --- | --- |
| Auction clock | `env.ledger().timestamp()` (`u64` seconds) | Monotonic ledger timestamp | Matches `Pool` APR accrual and `Oracle` staleness clock. Active while `started_at <= now < expires_at`. |
| Auction duration (`duration_secs`) | `3_600` s (1 hour) | `300` s – `86_400` s | Matches default `3_600` s oracle staleness window while allowing multi-block bidding. |
| Start price (`start_price_bps`) | `10_000` bps (100% of oracle) | `10_000` – `11_000` bps | Starts at oracle parity (`start_premium_bps = 0` default) and descends linearly toward the floor. |
| Maximum discount (`max_discount_bps`) | `2_000` bps (20% off oracle) | `0` – `5_000` bps | Caps maximum discount vs. fresh oracle price so collateral cannot be cleared for arbitrary dust. |
| Price floor (`price_floor_bps`) | `8_000` bps (80% of oracle) | `10_000 - max_discount_bps` | Equals `DEFAULT_LIQUIDATION_THRESHOLD_BPS` (`8_000` bps), corresponding to up to a 25% bonus (`10_000 / 8_000 - 1`) at expiry. |
| Direct-buy bonus | `800` bps (8%) | Fixed constant `LIQUIDATION_BONUS_BPS` | Preserved for both `liquidate` and `direct_buy`. |
| Surplus recipient | **Borrower** (`user`) | Borrower (default) | Any positive swap proceeds above `repay` (and any `executor_reward`) belong to the collateral owner (`user`). |
| Executor reward (`executor_reward_bps`) | **`0` bps** | `0` – `500` bps of surplus only | Zero fee in v1 defaults; if configured later, deducted strictly from swap surplus, never from `Pool` `repay`. |
| Minimum residual debt | `10_000_000` (`1.0000000` USDC) | Fixed constant `MIN_REMAINING_DEBT` | Enforced by `Pool.repay_for`; any partial fill must leave either `0` debt or `>= 1.0000000` USDC. |

### Auction price curve and collateral math

At ledger timestamp `now` (`started_at <= now < expires_at`), let `elapsed = now.saturating_sub(started_at)` and `D = duration_secs`. The descending auction price factor `price_bps(now)` (expressed in basis points of oracle value per unit of collateral) is:

$$\text{price\_bps}(now) = \text{start\_price\_bps} - \left\lfloor \frac{(\text{start\_price\_bps} - \text{price\_floor\_bps}) \cdot \min(\text{elapsed}, D)}{D} \right\rfloor$$

- At `elapsed = 0`: `price_bps = 10_000` bps (`100%` of oracle value).
- Crossover with Direct Buy (`8%` bonus $\equiv 10\,000 / 1.08 \approx 9\,259.26$ bps): occurs at $\approx 37\%$ of duration (`t ≈ 1_333 s` for a `3_600 s` lot). Before crossover, Direct Buy gives more collateral per USDC; after crossover, the auction offers a deeper discount down to `price_floor_bps = 8_000`.
- For a bidder paying `repay` USDC at `price_bps(now)`:
  $$\text{seized\_value\_quote} = \left\lfloor \frac{\text{repay} \cdot 10\,000}{\text{price\_bps}(now)} \right\rfloor$$
   If the basket cannot cover the target even before token rounding, the auction caps payment at `ceil(actual_collateral_value * price_bps(now) / 10_000)`. Downward token rounding alone keeps the full payment. A fill must leave either `0` or at least `MIN_REMAINING_DEBT` (`1.0000000` USDC).

### Rounding specification

Every rounding direction is chosen to protect `Pool` solvency and prevent zero-payment dust extraction:

1. **Oracle valuation (`shared/src/valuation.rs`):** `quote_value` rounds **down**; `tokens_for_quote` rounds **up**.
2. **Direct buy (`liquidate` / `direct_buy`):** `bonus = ceil_div(repay * 800, 10_000)` (favors liquidator by at most 1 quote base unit, matching existing `liquidate.rs`), and the indivisible-token guard rejects if ceiling token conversion exceeds `repay + bonus` by `>= 1` whole quote base unit.
3. **Dutch auction price curve:** The price drop `(start_price_bps - price_floor_bps) * elapsed / D` uses **floor** division, so `price_bps(now)` effectively rounds **up** and never dips below `price_floor_bps`.
4. **Dutch auction collateral seizure:** `seized_value_quote` uses **floor** division (`floor(repay * 10_000 / price_bps)`), and token quantities converted from `seized_value_quote` round **down** (`actual_quote_value <= seized_value_quote`) so a bidder can never pay rounded-down USDC or extract an extra whole token unit above their payment.
5. **Soroswap route:** Seizure input cap uses `repay + ceil_div(repay * 800, 10_000)` (or configured asset swap-input cap); `actual_out` must satisfy `actual_out >= min_out >= repay`; `surplus = actual_out - repay` uses exact integer subtraction.

### Surplus recipient and executor reward

- **Direct buy and Dutch auction:** The buyer/bidder authorizes `Pool.repay_for` for the exact settled `repay` amount. Surplus is always `0`.
- **Soroswap execution:** `Pool` pulls **only `repay`** (capped by live solver / debt limits). Any positive remainder `surplus = actual_out - repay` is distributed in the same atomic transaction:
  - `executor_reward = floor(surplus * executor_reward_bps / 10_000)` (with `executor_reward_bps = 0` in v1 defaults, so `executor_reward = 0`).
  - `borrower_surplus = surplus - executor_reward` is transferred directly from `Engine` to `user` (`Borrower`).
  - If transferring `borrower_surplus` fails (for example, due to an issuer freeze on `user`), the entire atomic transaction rolls back fail-closed so funds are never stranded in `Engine`.

### Effect of configuration changes on existing lots

The #893 policy design adds per-asset `get_sale_policy(asset)` and an administrator-authorized `set_sale_policy(asset, policy)`. `SalePolicy` contains `direct_enabled: bool`, `auction_enabled: bool`, `auction: AuctionParams` and `soroswap_router: Option<Address>`. A missing policy enables legacy direct settlement and auctions with the default parameters, with no approved Soroswap router. Stored auction parameters must satisfy the documented bounds even when auctions are disabled. Direct liquidation considers enabled assets in its existing largest-balance order. If disabled assets prevent assembling the computed basket, the call rejects with `SaleRouteDisabled`.

- **Snapshotted at `open_auction`:** `duration_secs`, `start_price_bps`, `price_floor_bps`, `max_discount_bps`, and `executor_reward_bps` are copied into the lot for its full lifetime. Mixed-asset lots use the highest start and floor prices, the longest duration and the lowest reward. Updated economics apply to newly opened lots.
- **Evaluated live on each fill:** Pause gates, route permissions, pinned Soroswap router, oracle prices, current vault balances and current pool debt apply immediately. A disabled auction asset becomes ineligible for fills and can rejoin an open lot if re-enabled before expiry and it was in the original basket. Disabling every otherwise available auction asset produces `SaleRouteDisabled` on open, preview or bid as applicable. The stored lot and price curve are preserved.

---

## Concurrency, lot versioning, and atomic settlement (#894–#904)

To allow borrower cure, competing direct buys, Soroswap fills, and partial auction fills to coexist safely without locking collateral:

- **Monotonic `lot_version: u64`:** Every position tracks a `lot_version` counter (starting at `1` on first open, incrementing on every partial fill, lot resize, or close, and never resetting).
- **Optimistic concurrency on `bid_auction`:** A bidder supplies `AuctionBid { expected_version, max_payment, min_collateral_out, deadline }`. A changed version rejects with `StaleLot`. A terminal lot with a matching version rejects with `AuctionExpired`. Even an unchanged version can produce a different fill because time and oracle prices advance. Bidder limits bound that execution.
- **Live recheck and resizing on every fill:**
  1. `Engine` and `Vault` recheck `debt > 0` and `HF < 10_000 bps`. If cured, any fill reverts and `close_lot` transitions the lot to `Cured`.
  2. `Engine` recomputes `live_max_repay = calculate_partial_repayment(user)` and inspects live `Vault.get_position(user)`.
   3. For an auction bid, payment is bounded by `min(max_payment, lot.remaining_repay, live_max_repay, live_debt)` and the remaining eligible basket. If a borrower partial repayment or competing fill reduced the live repayment limit or collateral:
     - If `effective_repay > 0`, `remaining_debt` obeys `MIN_REMAINING_DEBT`, and the seized collateral still meets the bidder's `min_collateral_out`, the bid settles for `effective_repay`, reduces `lot.remaining_repay` by the settled amount, reconciles it against live debt, and increments `lot.version`.
     - If `effective_repay == 0` or `min_collateral_out` / `MIN_REMAINING_DEBT` is violated, the bid rolls back atomically.
  4. A competing direct fill into a still-live lot reconciles it in the same transaction and records `Superseded` when it completes the lot's target or cures the loan. If a borrower cures through repayment or deposit, anyone can call `close_lot(lot_id)` to persist the terminal state without moving funds.

## Sample sale calls

The examples use pseudocode with symbolic contract and account addresses. All amounts are integers in base units. `Rwa` and `Usdc` each use seven decimals in these examples. The basket preview, protected direct buy and Soroswap calls illustrate the interface design. See the [engine reference](contracts/liquidation-engine.md#protected-direct-buy-and-soroswap-interface-design).

The proposed basket preview for the baseline in Examples 1–2 returns a repayment estimate and collateral at live prices. This example assumes the router is approved. The executor still needs an executable swap quote.

```text
preview_liquidation(Borrower, 400_000_000)
=> { borrow_asset: Usdc, outstanding_debt: 1_000_000_000, repay_amount: 400_000_000,
     collateral_out: [{ asset: Rwa, amount: 432_000_000 }],
     available_routes: [Direct, Auction, Swap] }
```

### Direct settlement

Use the baseline from Examples 1–2 below. Both successful calls pay 40 USDC, deliver 43.2 RWA and leave 60 USDC debt. The protected call adds per-token minimums and a ledger deadline.

```text
liquidate(Buyer, Borrower, 400_000_000)
=> { user: Borrower, repaid: 400_000_000, seized: 432_000_000, bonus: 32_000_000 }

direct_buy(Buyer, Borrower, 400_000_000, [{ asset: Rwa, amount: 432_000_000 }], 1_200)
=> { user: Borrower, repaid: 400_000_000, seized: 432_000_000, bonus: 32_000_000 }
```

Each result describes a separate fill against the same initial state. `SaleSettled` reports `route = Direct`, `lot_id = None` and the exact `Rwa` amount. The protected call at timestamp `1_201` returns `TermsExpired (18)` under the proposed interface. A live basket that delivers less than `432_000_000` RWA base units returns `CollateralLimit (19)`.

### Soroswap settlement

The approved router swaps the bound RWA input for USDC and returns the output to the engine. This example uses the baseline from Examples 1–2 and an executor reward of zero.

```text
liquidate_via_soroswap(Borrower, {
  repay_target: 400_000_000, router: ApprovedRouter, recipient: Engine,
  legs: [{ path: [Rwa, Usdc], max_input: { asset: Rwa, amount: 432_000_000 } }],
  min_out: 400_000_000, executor: Executor, deadline: 1_200
})
=> { user: Borrower, repaid: 400_000_000,
     collateral_in: [{ asset: Rwa, amount: 432_000_000 }], actual_out: 420_000_000,
     executor_reward: 0, borrower_surplus: 20_000_000 }
```

If the measured output is `390_000_000`, `InsufficientSwapOutput` rejects the call. The borrower keeps the original collateral and debt and the pool receives no payment.

### Dutch auction quote, fill and status

This example uses the 110 RWA position from Example 3. At timestamp `1_000`, the first lot opens at oracle parity and the buyer bids in the same ledger. The lot initially targets 100 USDC. The following output shows just the relevant lot and status fields.

```text
open_auction(Borrower)
=> { lot_id: 1, version: 1, status: Open, started_at: 1_000, expires_at: 4_600,
     remaining_repay: 1_000_000_000, ... }

preview_auction_fill(1, 400_000_000)
=> { lot_id: 1, lot_version: 1, price_bps: 10_000, repay_amount: 400_000_000,
     seized_value_quote: 400_000_000, collateral_out: [{ asset: Rwa, amount: 400_000_000 }],
     remaining_repay_after: 600_000_000 }

bid_auction(Bidder, 1, { expected_version: 1, max_payment: 400_000_000,
  min_collateral_out: [{ asset: Rwa, amount: 400_000_000 }], deadline: 1_200 })
=> same quote fields as the preview in this ledger

get_sale_status(1)
=> { lot: { lot_id: 1, version: 2, status: Open, remaining_repay: 600_000_000, ... },
     outstanding_debt: 600_000_000 }
```

- **Stale quote:** A second buyer submits the same `expected_version: 1` at timestamp `1_010`. `bid_auction` returns `StaleLot (17)` because the stored version is `2`. No second repayment or collateral transfer occurs. Read `get_sale_status(1)` and preview again if the lot is open.
- **Already filled:** In a separate race, another bidder fills lot `7`, which advances from version `3` to `4` and reaches `Filled`. A signed bid submitted before its deadline with `expected_version: 3` returns `StaleLot (17)`. A bid with `expected_version: 4` returns `AuctionExpired (15)`. `get_sale_status(7)` reports `Filled` and the remaining loan debt; `close_lot(7)` returns the terminal record without moving funds.

---

## Worked examples and balance reconciliations

All examples below use 7-decimal token precision (`1.0000000` unit = `10_000_000` base units). The listed debt amounts are scenario snapshots that omit additional interest accrual between the shown timestamps.

### Common baseline state (Examples 1 & 2)

- **Collateral:** Borrower holds `120.0000000 RWA` in `Vault` at oracle price `$1.0000000` (`LT = 8_000` bps, `max_ltv = 7_000` bps).
- **Debt:** `100.0000000 USDC` comprising `95.0000000` principal and `5.0000000` accrued interest (`HF = 120 * 8_000 / 100 = 9_600 bps < 10_000 bps`, liquidatable; `calculate_partial_repayment = 50.0000000` USDC under the `50%` close factor).
- **Pool & Lender:** Lender holds `200.0000000` shares (`total_supply = 200.0000000`, `total_borrowed = 95.0000000`, `available_liquidity = 105.0000000` USDC in `Pool`).
- **Requested live fill:** `40.0000000 USDC` (`<= 50.0000000` allowed).

---

### Example 1 — Protected Direct Buy (`40 USDC` fill at `8%` bonus)

Buyer authorizes `direct_buy` with `max_repay_amount = 40.0000000 USDC`, a `min_collateral_out` of `43.2000000 RWA`, and a deadline.

- `repay = 40.0000000`, `bonus = ceil(40.0000000 * 800 / 10_000) = 3.2000000`, `seized = 43.2000000 RWA`.
- `Pool.repay_for` credits `5.0000000` interest first and reduces principal by `35.0000000`, leaving `60.0000000` unpaid principal (`0` interest).
- Post-fill `HF = 76.8000000 * 8_000 / 60.0000000 = 10_240 bps` (healthy). Surplus = `0`.

| Account / Contract | RWA Before | RWA After | USDC Before | USDC After | Debt / Supply State After |
| --- | ---: | ---: | ---: | ---: | --- |
| **Borrower** (position in Vault) | `120.0000000` | `76.8000000` | `0.0000000` | `0.0000000` | Debt: `60.0000000` P + `0` I (`60.0000000` unpaid) |
| **Direct Buyer** | `0.0000000` | `43.2000000` | `100.0000000` | `60.0000000` | Paid `40.0000000` USDC, received `43.2000000` RWA |
| **Vault** (custody) | `120.0000000` | `76.8000000` | `0.0000000` | `0.0000000` | Position updated; `43.2000000` RWA seized |
| **Engine** | `0.0000000` | `0.0000000` | `0.0000000` | `0.0000000` | Zero residual custody |
| **Pool** (custody) | `0.0000000` | `0.0000000` | `105.0000000` | `145.0000000` | `total_supply = 205.0000000`, `total_borrowed = 60.0000000` |
| **Lender** (redeemable) | `—` | `—` | `—` | `—` | Supply `205.0000000` (`+5` I); withdrawable `145.0000000` |
| **Conservation Check** | **`120.0000000`** | **`120.0000000`** | **`205.0000000`** | **`205.0000000`** | Exact RWA and USDC conservation |

---

### Example 2 — Soroswap Route (Exact `40`, Rollback `39`, Surplus `42`)

Executor calls `liquidate_via_soroswap` with `repay_target = 40.0000000`, a leg capped at `43.2000000 RWA`, `min_out = 40.0000000 USDC`, and `recipient = Engine`. The policy sets the reward to zero and the surplus goes to the borrower.

#### Case 2A — Exact swap return (`actual_out = 40.0000000` against `min_out = 40.0000000`)

- `actual_out == repay == 40.0000000`. `Pool` receives `40.0000000` (`5.0000000` interest + `35.0000000` principal), leaving `60.0000000` unpaid principal. Surplus = `0`.

#### Case 2B — Insufficient swap return (`actual_out = 39.0000000` against `min_out = 40.0000000`)

- `39.0000000 < min_out (40.0000000)` fails the on-chain minimum output check.
- **Full atomic rollback:** `Vault.seize_batch`, collateral transfer to Soroswap, and swap are all reverted. Borrower retains `120.0000000 RWA` and `100.0000000 USDC` debt (`95` P + `5` I); `Pool` retains `105.0000000 USDC`; Venue and Engine balances are unchanged.

#### Case 2C — Surplus swap return (`actual_out = 42.0000000` against `min_out = 40.0000000`)

- `Engine` receives `42.0000000 USDC` from Soroswap.
- `Engine` authorizes `Pool.repay_for(Engine, borrower, USDC, 40.0000000)` once: `Pool` pulls **exact `40.0000000`** (`5.0000000` interest + `35.0000000` principal, leaving `60.0000000` unpaid debt).
- `surplus = 42.0000000 - 40.0000000 = 2.0000000 USDC` (`executor_reward = 0`) is transferred **`Engine -> Borrower`**, leaving `Engine` with `0` USDC and `0` RWA.

| Account / Contract | Case 2A (`out = 40`) After (RWA / USDC) | Case 2B (`out = 39`, Rollback) After (RWA / USDC) | Case 2C (`out = 42`, Surplus) After (RWA / USDC) |
| --- | --- | --- | --- |
| **Borrower** (Vault RWA / Wallet USDC) | `76.8000000` / `0.0000000` (Debt `60.0000000` P, `0` I) | `120.0000000` / `0.0000000` (Debt `95.0000000` P, `5.0000000` I) | `76.8000000` / **`2.0000000` surplus** (Debt `60.0000000` P, `0` I) |
| **Vault** (custody) | `76.8000000` / `0.0000000` | `120.0000000` / `0.0000000` | `76.8000000` / `0.0000000` |
| **Engine** | `0.0000000` / `0.0000000` | `0.0000000` / `0.0000000` | `0.0000000` / `0.0000000` |
| **Soroswap Venue** (from `100` USDC pool) | `43.2000000` / `60.0000000` (`+43.2` / `-40`) | `0.0000000` / `100.0000000` (`0` / `0`) | `43.2000000` / `58.0000000` (`+43.2` / `-42`) |
| **Pool** (custody) | `0.0000000` / `145.0000000` (`total_supply = 205`) | `0.0000000` / `105.0000000` (`total_supply = 200`) | `0.0000000` / `145.0000000` (`total_supply = 205`) |
| **Lender** (withdrawable / supply) | `145.0000000` / `205.0000000` | `105.0000000` / `200.0000000` | `145.0000000` / `205.0000000` |
| **Conservation Check** (`120` RWA / `205` USDC) | `120.0000000` / `205.0000000` | `120.0000000` / `205.0000000` | `120.0000000` / `205.0000000` |

---

### Example 3 — Partial Dutch Auction Fill Followed by Direct Buy Follow-Up

- **Initial state:** Borrower holds `110.0000000 RWA` (`$1.0000000` oracle, `LT = 8_000` bps) and `100.0000000 USDC` debt (`95.0000000` P + `5.0000000` I), so `HF = 8_800 bps`. Because a 50% close-factor partial liquidation would leave `HF = 8_960 bps < 10_000` and `covered = 101.8518518 > 100`, `calculate_partial_repayment` allows up to `100.0000000 USDC`. `Pool` starts with `105.0000000 USDC` cash (`total_supply = 200.0000000`). Bidder A holds `100.0000000 USDC`; Buyer B holds `100.0000000 USDC`.
- **Step 1 (`t = 1_000` — `open_auction`):** Snapshot `start_price_bps = 10_000`, `price_floor_bps = 8_000`, `duration = 3_600` (`expires_at = 4_600`), `remaining_repay = 100.0000000`, `lot_version = 1`. **`0` RWA and `0` USDC move.**
- **Step 2 (`t = 2_800` — Partial `bid_auction` by Bidder A):**
  - `elapsed = 1_800` s -> `price_bps = 10_000 - floor((10_000 - 8_000) * 1_800 / 3_600) = 9_000 bps` (10% discount).
  - Bidder A bids with `max_payment = 40.0000000 USDC`, `expected_version = 1`, and a `min_collateral_out` of `44.4444444 RWA`.
  - Collateral delivered: `floor(40.0000000 * 10_000 / 9_000) = 44.4444444 RWA` (`444_444_444` base units) `Vault -> Engine -> Bidder A`.
  - `Pool.repay_for(Bidder A, borrower, USDC, 40.0000000)`: credits `5.0000000` interest, reduces principal by `35.0000000`, leaving `60.0000000` principal (`0` interest).
  - Remaining collateral = `110.0000000 - 44.4444444 = 65.5555556 RWA`; post-fill `HF = 65.5555556 * 8_000 / 60.0000000 = 8_740 bps < 10_000 bps` (still liquidatable).
  - Lot updates to `remaining_repay = 60.0000000`, `lot_version = 2`, status `Open`.
- **Step 3 (`t = 2_900` — Follow-up `liquidate` by Buyer B):**
  - Buyer B pays `60.0000000 USDC` (`max_repay_amount = 60.0000000`).
  - `bonus = ceil(60.0000000 * 800 / 10_000) = 4.8000000`, `seized = 64.8000000 RWA` (`<= 65.5555556` available).
  - `Pool.repay_for(Buyer B, borrower, USDC, 60.0000000)` reduces principal by `60.0000000` -> **`0` debt remaining** (cumulative: `5.0000000` interest paid, `95.0000000` principal paid, `0` surplus, `0` unpaid debt).
  - Borrower keeps `65.5555556 - 64.8000000 = 0.7555556 RWA` debt-free in `Vault`.
  - The direct fill transitions the lot to `Superseded` at version `3`. A subsequent `close_lot` returns that terminal record with zero funds moved. `Pool` now holds `205.0000000 USDC` cash (`total_borrowed = 0`), allowing Lender to withdraw all `205.0000000 USDC`.

| Account / Contract | Initial (RWA / USDC) | After Step 2 Auction Fill (RWA / USDC) | After Step 3 Direct Buy + Close (RWA / USDC) |
| --- | --- | --- | --- |
| **Borrower** (Vault RWA / Debt) | `110.0000000` / Debt `100.0000000` | `65.5555556` / Debt `60.0000000` | `0.7555556` / Debt **`0.0000000`** |
| **Bidder A** | `0.0000000` / `100.0000000` | `44.4444444` / `60.0000000` | `44.4444444` / `60.0000000` |
| **Direct Buyer B** | `0.0000000` / `100.0000000` | `0.0000000` / `100.0000000` | `64.8000000` / `40.0000000` |
| **Engine** | `0.0000000` / `0.0000000` | `0.0000000` / `0.0000000` | `0.0000000` / `0.0000000` |
| **Pool** (cash / `total_supply`) | `0` / `105.0000000` (`200.0000000`) | `0` / `145.0000000` (`205.0000000`) | `0` / `205.0000000` (`205.0000000`) |
| **Lender** (withdrawable cash) | `105.0000000` | `145.0000000` | **`205.0000000`** (full principal + `5` interest) |
| **Conservation Check** | `110.0000000` RWA / `305.0000000` USDC | `110.0000000` RWA / `305.0000000` USDC | `110.0000000` RWA / `305.0000000` USDC |

---

### Example 4 — Auction Expiry Without Fill & Undercollateralized Shortfall

- **Initial state:** Borrower holds `80.0000000 RWA` (`$1.0000000` oracle, `LT = 8_000` bps) and `100.0000000 USDC` debt (`95.0000000` P + `5.0000000` I), `HF = 6_400 bps`. `Pool` has `total_supply = 200.0000000`, `total_borrowed = 95.0000000`, `available_liquidity = 105.0000000`.
- **Expiry (`t = 4_600`):** Lot opened at `t = 1_000` receives zero bids before `expires_at = 4_600`. Calling `close_lot` transitions lot to `Expired`. **`0` RWA and `0` USDC move**; `100.0000000` debt continues accruing APR, and `available_liquidity` stays `105.0000000`.
- **Post-expiry `direct_buy` at shortfall cap:** Collateral covers `covered = floor(80.0000000 * 10_000 / 10_800) = 74.0740740 USDC` (`740_740_740` base units), with `bonus = ceil_div(740_740_740 * 800, 10_000) = 5.9259260` (`59_259_260` base units), seizing all `80.0000000 RWA`.
- **Reconciliation:** `Pool` receives `74.0740740 USDC`, credits `5.0000000` interest (`total_supply = 205.0000000`), and reduces principal by `69.0740740`, leaving **`25.9259260 USDC` unpaid principal** (`>= MIN_REMAINING_DEBT`). `available_liquidity = 205.0000000 - 25.9259260 = 179.0740740 USDC`; the `25.9259260` unpaid principal limits lender withdrawal to `179.0740740` until repaid or recovered. Surplus = `0`.

---

## State and transition table

Every state transition below applies per borrower position and active `AuctionLot` (where applicable). Any transition whose preconditions fail rolls back atomically with zero balance changes.

| From State | Transition / Entry Point | Authorized Actor | Preconditions & On-Chain Guards | Custody & Fund Movement | To State | Terminal Outcome |
| --- | --- | --- | --- | --- | --- | --- |
| `Healthy` | Oracle price drop or APR accrual (`is_liquidatable`) | Permissionless (read check) | `Pool.get_user_debt(user) > 0` and `Vault.get_health_factor(user) < 10_000 bps` | None | `Liquidatable` | Position eligible for Direct Buy, Soroswap, or Auction open |
| `Liquidatable` (or `AuctionOpen`) | `liquidate` (legacy) or `direct_buy` (protected) | Eligible Direct Buyer / Liquidator (`buyer.require_auth()`, `buyer != user`) | Live health, pause, repayment cap, issuer and rounding checks pass. Protected direct buy also requires `now <= deadline` and meets each `min_collateral_out`. Residual debt is zero or at least `MIN_REMAINING_DEBT`. | `Vault -> Engine -> Buyer` (collateral + 8% bonus); `Buyer -> Pool` (`repay` USDC) | `Healthy` / `Closed` (if `HF >= 10_000` or `debt == 0`) or stays `Liquidatable` (`AuctionOpen` lot bumped/resized or superseded) | **DirectFilled** (partial or full settlement; zero Engine residual) |
| `Liquidatable` (or `AuctionOpen`) | `liquidate_via_soroswap` | Permissionless Executor | Not paused; pinned Soroswap router & path to `borrow_asset`; `recipient == Engine`; `now <= deadline`; `input <= max_input`; `actual_out >= min_out >= repay`; issuer & rounding checks pass | `Vault -> Engine -> Soroswap` (basket); `Soroswap -> Engine` (`actual_out`); `Engine -> Pool` (`repay`); `Engine -> Borrower` (`surplus`, less `executor_reward`) | `Healthy` / `Closed` or stays `Liquidatable` (`AuctionOpen` lot bumped/resized or superseded) | **Swapped** (debt reduced by `repay`; surplus delivered to Borrower; zero Engine residual) |
| `Liquidatable` | `open_auction` | Permissionless Caller | Not paused; `is_liquidatable(user) == true`; no active `Open` lot for `user`; `calculate_partial_repayment > 0` | None (`0` RWA, `0` USDC moved) | `AuctionOpen` (`lot_version += 1`) | Non-terminal (`AuctionOpen`; policy parameters snapshotted) |
| `AuctionOpen` | `bid_auction` (partial fill) | Eligible Bidder (`bidder.require_auth()`, `bidder != user`) | Live health and pause checks pass. `lot.status == Open`, `now < lot.expires_at`, `now <= deadline` and `expected_version == lot.version`. Payment and delivered collateral satisfy the buyer's limits and residual debt is zero or at least `MIN_REMAINING_DEBT`. A partial fill leaves a live offer. | `Vault -> Engine -> Bidder` (collateral at `price_bps(now)`); `Bidder -> Pool` (`effective_repay` USDC) | `AuctionOpen` (`lot_version += 1`, `remaining_repay` updated) | Non-terminal partial fill; lot remains open at bumped version |
| `AuctionOpen` | `bid_auction` (final fill) | Eligible Bidder (`bidder.require_auth()`, `bidder != user`) | Same bid guards. The fill reaches the target, clears the debt, restores health or consumes the remaining basket. | `Vault -> Engine -> Bidder` (collateral at `price_bps(now)`); `Bidder -> Pool` (`effective_repay` USDC) | `Healthy`, `Closed` or still `Liquidatable` | **Filled** or **Exhausted** (see [status meanings](contracts/liquidation-engine.md#auction-settlement-and-status)) |
| `AuctionOpen` | `Pool.repay` or `Vault.deposit`, then `close_lot` | Borrower cures (`user.require_auth()`); anyone calls `close_lot` | Cure restores `debt == 0` or `HF >= 10_000 bps`; `close_lot` verifies `!is_liquidatable(user)` | Cure moves Borrower USDC/collateral to Pool/Vault; `close_lot` moves `0` funds | `Healthy` / `Closed` | **Cured** (terminal lot outcome; no collateral seized) |
| `AuctionOpen` | Competing `direct_buy` / `liquidate` / `liquidate_via_soroswap` | Competing Buyer/Executor fills | Competing fill clears debt, restores `HF >= 10_000`, or exhausts `remaining_repay` | Competing fill settles and reconciles the lot atomically | `Healthy` / `Closed` or `Liquidatable` | **Superseded** when the fill cures the position or completes the lot target, or **Exhausted** when it leaves an empty basket and unpaid debt |
| `AuctionOpen` | `close_lot` (after expiry) | Permissionless Caller | `lot.status == Open` and `now >= lot.expires_at` | None (`0` RWA, `0` USDC moved) | Debt and collateral remain live | **Expired** (eligible positions can use the available routes) |
| `AuctionOpen` / `Liquidatable` | `Vault.pause(Liquidation)` or `Pool.pause(Repay)` | Protocol Admin (`admin.require_auth()`) | Admin sets pause flag | None (`0` RWA, `0` USDC moved) | `Paused` (fills blocked; `Pool.repay` may stay open) | Non-terminal hold until admin unpauses |

---

## Decisions, evidence, and verification before enabling routes

- **Economics (#891–#893):** Issue #891 locks the auction clock, duration (`3_600` s default), price floor (`8_000` bps), maximum discount (`2_000` bps), rounding rules, surplus recipient (Borrower), executor reward (`0` bps default), and snapshot-on-open policy semantics before #893 encodes defaults.
- **Concurrent fills (#894–#904):** Every fill rechecks live debt, health, available collateral, and `lot_version`, rejecting stale terms and resizing or closing lots cleanly on borrower cure or competing fills.
- **Evidence (#905–#909):** For each route, record before/after balances for borrower, buyer/bidder, vault, engine, Soroswap venue, pool, and lender. Verify token conservation, repayment, lender withdrawal, issuer restrictions, expired quotes, atomic rollback, and a partial auction fill followed by a direct fill in both native and release-WASM CI runs.
- **Handoff (#910):** Publish reproducible setup and fill examples, event decoding, and unsold-lot diagnosis procedures alongside the exercised networks and route shapes.

Start with the existing workspace suite. Build both upgrade fixtures before compiling native tests.

```bash
cargo build --locked -p collateral-vault -p oracle-adapter --target wasm32v1-none --release
cargo test --locked --workspace --all-features
```

## Issue and branch index

Use the suggested branch for your issue. Follow the prerequisites in the issue body when choosing work. [Contribution conventions](../.github/CONTRIBUTING.md)

| Issue | Deliverable | Suggested branch |
| --- | --- | --- |
| [#891](https://github.com/Alien-Protocol/Alien-Protocol/issues/891) | specify RWA sale routes and settlement ownership | `docs/891-sale-design` |
| [#892](https://github.com/Alien-Protocol/Alien-Protocol/issues/892) | define sale interfaces and compatibility guarantees | `docs/892-sale-interfaces` |
| [#893](https://github.com/Alien-Protocol/Alien-Protocol/issues/893) | configure collateral sale policies and approved venues | `feat/893-sale-policies` |
| [#894](https://github.com/Alien-Protocol/Alien-Protocol/issues/894) | preview repayment and the full collateral basket | `feat/894-basket-preview` |
| [#895](https://github.com/Alien-Protocol/Alien-Protocol/issues/895) | share atomic seizure and repayment across routes | `refactor/895-atomic-settlement` |
| [#896](https://github.com/Alien-Protocol/Alien-Protocol/issues/896) | bound price and collateral for direct purchases | `feat/896-direct-buy-limits` |
| [#897](https://github.com/Alien-Protocol/Alien-Protocol/issues/897) | verify executable Soroswap routes for RWA sales | `test/897-soroswap-simulation` |
| [#898](https://github.com/Alien-Protocol/Alien-Protocol/issues/898) | enforce swap limits in the Soroswap adapter | `feat/898-soroswap-adapter` |
| [#899](https://github.com/Alien-Protocol/Alien-Protocol/issues/899) | settle swap proceeds against borrower debt | `feat/899-swap-settlement` |
| [#900](https://github.com/Alien-Protocol/Alien-Protocol/issues/900) | persist Dutch auction lots and expiry | `feat/900-auction-lots` |
| [#901](https://github.com/Alien-Protocol/Alien-Protocol/issues/901) | calculate Dutch auction prices and preview fills | `feat/901-auction-pricing` |
| [#902](https://github.com/Alien-Protocol/Alien-Protocol/issues/902) | settle partial and full auction purchases | `feat/902-auction-fills` |
| [#903](https://github.com/Alien-Protocol/Alien-Protocol/issues/903) | close stale auctions and preserve direct purchases | `feat/903-auction-closure` |
| [#904](https://github.com/Alien-Protocol/Alien-Protocol/issues/904) | expose sale status and settlement events | `feat/904-sale-events` |
| [#905](https://github.com/Alien-Protocol/Alien-Protocol/issues/905) | cover issuer restrictions across sale routes | `test/905-issuer-restrictions` |
| [#906](https://github.com/Alien-Protocol/Alien-Protocol/issues/906) | verify conservation and rounding across fills | `test/906-sale-invariants` |
| [#907](https://github.com/Alien-Protocol/Alien-Protocol/issues/907) | verify fill authorization and atomic rollback | `test/907-fill-authorization` |
| [#908](https://github.com/Alien-Protocol/Alien-Protocol/issues/908) | reconcile lender withdrawals after RWA sales | `test/908-lender-recovery` |
| [#909](https://github.com/Alien-Protocol/Alien-Protocol/issues/909) | exercise liquidation routes against release WASM | `ci/909-liquidation-wasm` |
| [#910](https://github.com/Alien-Protocol/Alien-Protocol/issues/910) | publish tested integration and operator instructions | `docs/910-operator-guide` |

## Implemented issuer restriction coverage (#905)

The native and release-WASM engine integration fixtures use real Stellar Asset
Contracts with `AUTH_REQUIRED` and `AUTH_REVOCABLE`, exercising legacy direct
purchases and auction bids. Permitted holders settle; missing buyer approval,
revoked engine/buyer authorization, frozen vault balances, and a frozen funded
USDC payer reject atomically. Mixed baskets deliberately reject the final
collateral delivery after the first asset has moved. Tests compare borrower debt,
position, pool supply/borrowed totals, participant token balances and lot records,
then authorize the recipient and retry successfully. A rejected final repayment
also rolls back both collateral deliveries and successful settlement events.

An issuer must permit every actual custody hop (`Vault -> Engine -> Buyer`) and
USDC payment (`Buyer -> Pool`). The engine cannot override trustlines, freezes,
allowlists, or clawback policy. Configurations that forbid transient engine custody,
forbid the funded buyer, require off-chain approval not represented on-chain, or
apply transfer fees incompatible with exact pool receipt are unsupported. Issuers
can revoke eligibility after preview, so transaction success is authoritative.

Soroswap router/DEX recipient restrictions remain blocked on executable swap
settlement (#899); the adapter alone is not an end-to-end sale route. These tests
must be extended to router, DEX, engine proceeds and borrower surplus recipients
when that route lands. Protected-direct-buy-specific limits likewise remain owned
by #896. See [implemented auction APIs and event accounting](contracts/liquidation-engine.md#auction-settlement-and-status).
