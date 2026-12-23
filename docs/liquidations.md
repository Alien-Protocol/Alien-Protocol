# RWA liquidation specification and contributor guide

The lending pool recovers a loan when it receives the configured borrow asset (USDC in these examples). Today a funded liquidator calls `liquidate(liquidator, user, max_repay_amount)`. The engine checks eligibility, seizes the collateral basket, transfers it to the liquidator and calls the pool’s `repay_for`. The pool pulls the payment from the liquidator. A failed settlement rolls back the transfers. The buyer can subsequently hold or resell the RWA. [Engine implementation](../contracts/liquidation-engine/src/liquidate.rs) · [Pool repayment](../contracts/lending-pool/src/repay.rs) · [Pool liquidity](../contracts/lending-pool/src/liquidity.rs) · [Protocol architecture](arch.md)

## Overview and routes

Issue #891 defines the multi-route liquidation design and economic specification. Preserve the existing direct purchase (`liquidate`). Add a **protected direct-buy** entry point (`direct_buy`), a **Soroswap route** (`liquidate_via_soroswap`) for baskets with executable DEX liquidity, and a **Dutch auction** (`open_auction` / `bid_auction` / `close_lot`) for illiquid baskets that need price discovery. All routes settle against the same live `Pool` debt and `Vault` collateral without locking the borrower out of curing.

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
| Protected direct buy (`direct_buy`) | Target (#896) | Buyer authorizes `Pool.repay_for` to pull `repay`. Buyer receives seized basket (+ 8% bonus). | `max_payment`, per-asset `min_collateral_out`, `deadline`, and issuer transfer restrictions. Available before, during, and after an auction expires. |
| Soroswap (`liquidate_via_soroswap`) | Target (#897–#899) | **No external buyer fronts USDC.** Approved Soroswap venue swaps the seized basket for USDC; `Engine` transiently receives proceeds and authorizes `Pool.repay_for` once. | Pinned router and `borrow_asset` (USDC), bound path and `recipient = Engine`, `max_input` cap, `actual_out >= min_out >= repay`, and `deadline`. Surplus returns to borrower; roll back every leg on failure. |
| Dutch auction (`open_auction`, `bid_auction`, `close_lot`) | Target (#900–#904) | **Open / expire move no funds.** On fill, eligible bidder fronts USDC via `Pool.repay_for` and receives the purchased collateral slice. | `lot_version`, `price_floor_bps`, `max_payment`, `min_collateral_out`, `deadline`, `remaining_repay`, live debt, and live health. |

SoroSwap’s SDK can discover quotes and build transactions. For issue #897, demonstrate that the selected path is callable within one Soroban transaction on the intended network and record the router version, asset IDs, ledger, and simulated balance changes. Blend provides a reference for descending-price auctions and partial fills; its liability-transfer model differs from this project’s requirement to receive USDC at settlement. [Soroswap SDK](https://github.com/soroswap/sdk) · [Blend auction mechanics](https://docs.blend.capital/users/auctions)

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
    K->>E: Submit liquidate_via_soroswap(borrower, path, max_input, min_out, deadline)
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
        K->>E: close_lot(borrower) -> Cured (0 funds moved)
    end

    opt Expiry without full fill (now >= expires_at)
        K->>E: close_lot(borrower) -> Expired (0 funds moved)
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

The three routes are **permissionless and non-exclusive**. They all read from and settle against the same live `Pool` debt and `Vault` position rather than placing an exclusive lock on collateral:

1. **Preview live state (`Q`)**: Read `Pool.get_user_debt(user)`, `Engine.is_liquidatable(user)`, `Engine.calculate_partial_repayment(user)`, `Vault.get_position(user)`, `Vault.get_asset_config(asset)`, and `Oracle.get_price_or_fail(asset)`.
2. **Select Soroswap when executable DEX depth exists**: If the collateral asset has an approved Soroswap route and an executable quote yields `min_out >= repay` within the `max_input` cap (at most `repay + 8%` oracle value unless policy overrides), an executor can settle immediately with zero USDC capital outlay.
3. **Select Direct Buy when a funded buyer wants fixed 8% bonus execution**: If DEX depth is absent, illiquid, or off-quote and an eligible buyer holds USDC, the buyer can call `direct_buy` (or legacy `liquidate`) at the fixed 8% bonus (`LIQUIDATION_BONUS_BPS = 800`) with bounded `max_payment`, `min_collateral_out`, and `deadline`.
4. **Open a Dutch auction when neither DEX depth nor an 8%-bonus buyer is present**: Anyone can call `open_auction(user)` to start a descending-price curve from oracle value toward `price_floor_bps` (`8_000` bps default = up to 20% discount), enabling price discovery for less-liquid RWAs while keeping Direct Buy, Soroswap, and borrower cure active.

### Direct-buy availability

- **Legacy preservation:** `liquidate(liquidator, user, max_repay_amount)` remains unchanged for existing integrations.
- **Protected entry point (#896):** `direct_buy(buyer, user, max_repay_amount, min_collateral_out, deadline)` adds slippage, payment, expiry, and issuer-restriction checks (including validating that `buyer` and `Engine` can hold/transfer the RWA when issuer transfer rules or allowlists apply).
- **Always open when liquidatable:** Direct buy is never blocked by an open or expired Dutch auction. If a direct buyer fills while an auction lot is open, the direct fill settles against live debt/collateral first and updates or supersedes the open lot; after an auction expires, direct buy remains immediately available against the live position.

### Borrower cure

Because opening a Dutch auction moves **no collateral** out of `Vault` and creates **no escrow**, the borrower retains full ability to cure the position at any moment before a fill settles:

- **Partial or full repayment:** Calling `Pool.repay` (or third-party `Pool.repay_for`) reduces debt (paying interest first, respecting `MIN_REMAINING_DEBT`) and raises the health factor.
- **Collateral top-up:** Calling `Vault.deposit` adds supported collateral and raises the health factor.
- **Effect on open lots and pending fills:** Every fill path re-verifies `debt > 0` and `HF < 10_000 bps` inside both `Engine` and `Vault.seize_batch`. Once `HF >= 10_000 bps` or `debt == 0`, any subsequent `direct_buy`, `liquidate`, `liquidate_via_soroswap`, or `bid_auction` fails closed, and any caller can invoke `close_lot(user)` to transition the open lot to terminal state `Cured` with zero token transfers.

### No-buyer outcome

If a Dutch auction reaches `expires_at` (`now >= expires_at`) without a fill—or after partial fills that leave remaining debt—and no direct buyer or Soroswap route steps in:

1. **Lot closure moves zero funds:** Calling `close_lot(user)` marks the lot `Expired` without moving collateral or USDC.
2. **Debt remains live:** Remaining principal and interest stay recorded in `Pool` and continue accruing fixed linear APR (`V1_BORROW_APR_BPS`). Remaining collateral stays in `Vault`.
3. **Fallback routes stay open:** Protected Direct Buy and Soroswap remain immediately callable on the live position, and a new auction lot (`lot_version + 1`) can be opened if the position is still liquidatable (`HF < 10_000 bps`).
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
  and when `collateral_value` cannot cover `repay` at `price_bps(now)` (undercollateralized shortfall), the fillable repayment is capped by `floor(collateral_value * price_bps(now) / 10_000)` while preserving `0` or `>= MIN_REMAINING_DEBT` (`1.0000000` USDC), mirroring `calculate_partial_repayment`.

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

When governance updates sale policies (`set_sale_policy`, router address, or risk/oracle parameters):

- **Snapshotted at `open_auction` (unaffected mid-lot):** `duration_secs`, `start_price_bps`, `price_floor_bps`, `max_discount_bps`, and `executor_reward_bps` are copied into the `AuctionLot` struct when opened. Updating these defaults applies **only to newly opened lots** so active bidders see a deterministic curve until expiry.
- **Evaluated live on every fill (effective immediately):** `VaultPauseFlag::Liquidation`, `PoolPauseFlag::Repay`, route/venue enable flags, pinned Soroswap router allowlist, oracle prices/staleness, vault `AssetConfig` (already locked while collateral is held), live `Pool` debt, and live `Vault` collateral balances are always read fresh on every fill.

---

## Concurrency, lot versioning, and atomic settlement (#894–#904)

To allow borrower cure, competing direct buys, Soroswap fills, and partial auction fills to coexist safely without locking collateral:

- **Monotonic `lot_version: u64`:** Every position tracks a `lot_version` counter (starting at `1` on first open, incrementing on every partial fill, lot resize, or close, and never resetting).
- **Optimistic concurrency on `bid_auction`:** A bidder supplies `(expected_lot_version, max_repay, min_collateral_out, deadline)`. If `lot.version != expected_lot_version`, `lot.status != Open`, or `now >= lot.expires_at`, the bid reverts immediately—rejecting stale off-chain simulations.
- **Live recheck and resizing on every fill:**
  1. `Engine` and `Vault` recheck `debt > 0` and `HF < 10_000 bps`. If cured, any fill reverts and `close_lot` transitions the lot to `Cured`.
  2. `Engine` recomputes `live_max_repay = calculate_partial_repayment(user)` and inspects live `Vault.get_position(user)`.
  3. For an auction bid, `effective_repay = min(bid_max_repay, lot.remaining_repay, live_max_repay)`. If a competing fill (e.g., a borrower partial repay or partial direct buy) reduced `live_max_repay` or collateral:
     - If `effective_repay > 0`, `remaining_debt` obeys `MIN_REMAINING_DEBT`, and the seized collateral still meets the bidder's `min_collateral_out`, the bid settles for `effective_repay`, decrements `lot.remaining_repay` (clamped to live `calculate_partial_repayment` after fill), and increments `lot.version`.
     - If `effective_repay == 0` or `min_collateral_out` / `MIN_REMAINING_DEBT` is violated, the bid rolls back atomically.
  4. If a competing fill leaves the position healthy (`HF >= 10_000 bps`) or `debt == 0`, any caller can invoke `close_lot(user)` to mark the open lot `Superseded` / `Cured` without moving funds.

---

## Worked examples and balance reconciliations

All examples below use 7-decimal token precision (`1.0000000` unit = `10_000_000` base units) and verify exact conservation across **Borrower**, **Buyer / Bidder**, **Vault**, **Engine**, **Soroswap Venue**, **Pool**, and **Lender**.

### Common baseline state (Examples 1 & 2)

- **Collateral:** Borrower holds `120.0000000 RWA` in `Vault` at oracle price `$1.0000000` (`LT = 8_000` bps, `max_ltv = 7_000` bps).
- **Debt:** `100.0000000 USDC` comprising `95.0000000` principal and `5.0000000` accrued interest (`HF = 120 * 8_000 / 100 = 9_600 bps < 10_000 bps`, liquidatable; `calculate_partial_repayment = 50.0000000` USDC under the `50%` close factor).
- **Pool & Lender:** Lender holds `200.0000000` shares (`total_supply = 200.0000000`, `total_borrowed = 95.0000000`, `available_liquidity = 105.0000000` USDC in `Pool`).
- **Requested live fill:** `40.0000000 USDC` (`<= 50.0000000` allowed).

---

### Example 1 — Protected Direct Buy (`40 USDC` fill at `8%` bonus)

Buyer authorizes `direct_buy(buyer, borrower, max_repay=40.0000000, min_collateral=43.2000000, deadline)`:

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

Executor calls `liquidate_via_soroswap` with `repay_target = 40.0000000`, `max_input = 43.2000000 RWA`, `min_out = 40.0000000 USDC`, `recipient = Engine`, `executor_reward_bps = 0`, `surplus_recipient = Borrower`.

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
  - Bidder A bids `repay = 40.0000000 USDC` (`expected_lot_version = 1`, `min_collateral_out = 44.4444444`).
  - Collateral delivered: `floor(40.0000000 * 10_000 / 9_000) = 44.4444444 RWA` (`444_444_444` base units) `Vault -> Engine -> Bidder A`.
  - `Pool.repay_for(Bidder A, borrower, USDC, 40.0000000)`: credits `5.0000000` interest, reduces principal by `35.0000000`, leaving `60.0000000` principal (`0` interest).
  - Remaining collateral = `110.0000000 - 44.4444444 = 65.5555556 RWA`; post-fill `HF = 65.5555556 * 8_000 / 60.0000000 = 8_740 bps < 10_000 bps` (still liquidatable).
  - Lot updates to `remaining_repay = 60.0000000`, `lot_version = 2`, status `Open`.
- **Step 3 (`t = 2_900` — Follow-up `direct_buy` by Buyer B):**
  - Buyer B pays `60.0000000 USDC` (`max_repay = 60.0000000`, `min_collateral = 64.8000000`).
  - `bonus = ceil(60.0000000 * 800 / 10_000) = 4.8000000`, `seized = 64.8000000 RWA` (`<= 65.5555556` available).
  - `Pool.repay_for(Buyer B, borrower, USDC, 60.0000000)` reduces principal by `60.0000000` -> **`0` debt remaining** (cumulative: `5.0000000` interest paid, `95.0000000` principal paid, `0` surplus, `0` unpaid debt).
  - Borrower keeps `65.5555556 - 64.8000000 = 0.7555556 RWA` debt-free in `Vault`.
  - `close_lot` transitions lot `v2` to terminal `Cured` / `Superseded` with `0` funds moved. `Pool` now holds full `205.0000000 USDC` cash (`total_borrowed = 0`), allowing Lender to withdraw all `205.0000000 USDC`.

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
| `Liquidatable` (or `AuctionOpen`) | `liquidate` (legacy) or `direct_buy` (protected) | Eligible Direct Buyer / Liquidator (`buyer.require_auth()`, `buyer != user`) | Not paused (`Vault::Liquidation`, `Pool::Repay`); `debt > 0`; `HF < 10_000`; `now <= deadline`; `repay <= max_payment`; `seized >= min_collateral_out`; issuer restrictions & rounding guard pass; `remaining_debt == 0 \|\| >= MIN_REMAINING_DEBT` | `Vault -> Engine -> Buyer` (collateral + 8% bonus); `Buyer -> Pool` (`repay` USDC) | `Healthy` / `Closed` (if `HF >= 10_000` or `debt == 0`) or stays `Liquidatable` (`AuctionOpen` lot bumped/resized or superseded) | **DirectFilled** (partial or full settlement; zero Engine residual) |
| `Liquidatable` (or `AuctionOpen`) | `liquidate_via_soroswap` | Permissionless Executor | Not paused; pinned Soroswap router & path to `borrow_asset`; `recipient == Engine`; `now <= deadline`; `input <= max_input`; `actual_out >= min_out >= repay`; issuer & rounding checks pass | `Vault -> Engine -> Soroswap` (basket); `Soroswap -> Engine` (`actual_out`); `Engine -> Pool` (`repay`); `Engine -> Borrower` (`surplus`, less `executor_reward`) | `Healthy` / `Closed` or stays `Liquidatable` (`AuctionOpen` lot bumped/resized or superseded) | **Swapped** (debt reduced by `repay`; surplus delivered to Borrower; zero Engine residual) |
| `Liquidatable` | `open_auction` | Permissionless Caller | Not paused; `is_liquidatable(user) == true`; no active `Open` lot for `user`; `calculate_partial_repayment > 0` | None (`0` RWA, `0` USDC moved) | `AuctionOpen` (`lot_version += 1`) | Non-terminal (`AuctionOpen`; policy parameters snapshotted) |
| `AuctionOpen` | `bid_auction` (partial fill) | Eligible Bidder (`bidder.require_auth()`, `bidder != user`) | Not paused; `lot.status == Open`; `now < lot.expires_at`; `expected_version == lot.version`; live `HF < 10_000`; `effective_repay <= max_payment`; `seized >= min_collateral_out`; `remaining_debt >= MIN_REMAINING_DEBT` and remaining lot > 0 and post-fill `HF < 10_000` | `Vault -> Engine -> Bidder` (collateral at `price_bps(now)`); `Bidder -> Pool` (`effective_repay` USDC) | `AuctionOpen` (`lot_version += 1`, `remaining_repay` updated) | Non-terminal partial fill; lot remains open at bumped version |
| `AuctionOpen` | `bid_auction` (final / full fill) | Eligible Bidder (`bidder.require_auth()`, `bidder != user`) | Same guards as partial fill, and post-fill `lot.remaining_repay == 0` or `debt == 0` or `HF >= 10_000 bps` | `Vault -> Engine -> Bidder` (collateral at `price_bps(now)`); `Bidder -> Pool` (`effective_repay` USDC) | `Healthy` / `Closed` (if full) or `Liquidatable` (if lot target reached while still `< 10_000`) | **Filled** (terminal lot outcome) |
| `AuctionOpen` | `Pool.repay` or `Vault.deposit`, then `close_lot` | Borrower cures (`user.require_auth()`); anyone calls `close_lot` | Cure restores `debt == 0` or `HF >= 10_000 bps`; `close_lot` verifies `!is_liquidatable(user)` | Cure moves Borrower USDC/collateral to Pool/Vault; `close_lot` moves `0` funds | `Healthy` / `Closed` | **Cured** (terminal lot outcome; no collateral seized) |
| `AuctionOpen` | Competing `direct_buy` / `liquidate` / `liquidate_via_soroswap`, then `close_lot` | Competing Buyer/Executor fills; anyone calls `close_lot` | Competing fill reduces `debt == 0`, restores `HF >= 10_000`, or exhausts `remaining_repay` | Competing fill settles as above; `close_lot` moves `0` funds | `Healthy` / `Closed` or `Liquidatable` | **Superseded** (terminal lot outcome) |
| `AuctionOpen` | `close_lot` (after expiry) | Permissionless Caller | `lot.status == Open` and `now >= lot.expires_at` | None (`0` RWA, `0` USDC moved) | `Liquidatable` (debt & collateral remain live) | **Expired** (terminal lot outcome; Direct Buy, Soroswap, and re-auction remain available) |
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
