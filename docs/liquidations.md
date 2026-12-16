# RWA liquidation contributor guide

The lending pool recovers a loan when it receives the configured borrow asset (USDC in these examples). Today a funded liquidator calls `liquidate(liquidator, user, max_repay_amount)`. The engine checks eligibility, seizes the collateral basket, transfers it to the liquidator and calls the pool’s `repay_for`. The pool pulls the payment from the liquidator. A failed settlement rolls back the transfers. The buyer can subsequently hold or resell the RWA. [Engine implementation](../contracts/liquidation-engine/src/liquidate.rs) · [Pool repayment](../contracts/lending-pool/src/repay.rs)

## What to build

Preserve the existing direct purchase. Add a protected direct-buy entry point, a Soroswap route for baskets with executable liquidity and a Dutch auction for baskets that need a buyer. Each route must settle against the same live debt and collateral. Issue #891 owns the final economic specification. The diagrams below describe the proposed flows.

```mermaid
flowchart TD
    P[Liquidatable position] --> Q[Preview live debt and collateral basket]
    Q --> D[Eligible direct buyer with USDC]
    Q --> S[Executable Soroswap quote for the basket]
    Q --> A[Open Dutch auction]
    A --> B[Eligible bidder accepts current price]
    A --> X[Expiry without a fill]
    X --> Q
    D --> V[Recheck eligibility and settle once]
    S --> V
    B --> V
    V --> R[Pool receives USDC and credits actual repayment]
```

| Route | Who supplies USDC | Terms to enforce on chain |
| --- | --- | --- |
| Direct buy | Buyer authorizes the pool to pull payment. Buyer receives the specified basket. | Maximum payment, minimum collateral quantities, deadline and issuer transfer restrictions. Keep this route available after an auction expires. |
| Soroswap | The approved venue exchanges the seized basket for USDC. The proposed engine receives the proceeds and authorizes the pool to pull the repayment once. | Pin the router and output asset, bind the path and recipient, cap input, require minimum actual output and enforce expiry. Roll back every leg if any leg fails. |
| Dutch auction | The bidder pays USDC when accepting the current price and receives the purchased lot or fraction. | Enforce price floor, buyer limit, remaining lot, current debt and health. Opening or expiring a lot moves no funds. |

Soroswap’s SDK can discover quotes and build transactions. For issue #897, demonstrate that the selected path is callable within one Soroban transaction on the intended network. Record the router version, asset IDs, ledger and simulated balance changes. Blend provides a reference for descending-price auctions and partial fills. Its liability-transfer model differs from this project’s requirement to receive USDC at settlement. [Soroswap SDK](https://github.com/soroswap/sdk) · [Blend auction mechanics](https://docs.blend.capital/users/auctions)

## Follow one fill through the contracts

```mermaid
sequenceDiagram
    participant B as Direct buyer or auction bidder
    participant E as Engine
    participant V as Vault
    participant P as Pool
    B->>E: Authorize fill with bounded terms
    E->>P: Read accrued debt
    E->>V: Check health and seize eligible basket
    E->>B: Deliver purchased collateral
    E->>P: Apply repayment for borrower
    P->>B: Pull authorized USDC payment
    P-->>E: Credit interest and principal
    E-->>B: Confirm fill and emit settlement event
```

For example, start with 100 USDC of debt comprising 95 principal and 5 interest. Assume the live risk checks permit a 40 USDC fill. The pool receives 40, credits 5 interest and reduces principal by 35, leaving 60 principal. A direct purchase at the existing 8% bonus delivers approximately 43.20 USDC of oracle-valued collateral, subject to token rounding. An auction buyer paying 40 gets the quantity at the current auction price. A swap returning exactly 40 can settle the same debt amount. A swap returning 39 against a minimum of 40 must roll back. If it returns 42, the specification must identify who receives the extra 2 and the test must account for that transfer. A lender can then withdraw up to their redeemable supply and the pool’s available liquidity. [Liquidation math](../contracts/liquidation-engine/src/liquidate.rs) · [Pool liquidity](../contracts/lending-pool/src/liquidity.rs)

## Decisions and tests before enabling a route

- **Economics (#891–#893).** Specify the auction clock, duration, rounding, price floor, maximum discount, surplus recipient and any executor reward. Define what happens to existing lots after a configuration change. Publish worked examples before encoding defaults.
- **Concurrent fills (#894–#904).** Recheck live debt, health, available collateral and lot version on each fill. A borrower can repay while a lot is open. A competing fill can consume part of the basket. Reject stale terms and close or resize the lot according to the approved specification. Expiry without a buyer leaves outstanding debt visible.
- **Evidence (#905–#909).** For each route record before/after balances for borrower, buyer, vault, engine, venue and pool as applicable. Check token conservation, repayment, lender withdrawal, issuer restrictions, expired quotes and rollback. Exercise a partial auction fill followed by a direct fill. Run deterministic native and release-WASM scenarios in CI.
- **Handoff (#910).** Publish reproducible setup and fill examples, event decoding and the procedure for diagnosing an unsold lot. Document which networks and route shapes were actually exercised.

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
