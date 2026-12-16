# Reproduce the Testnet deployment

The main [artifacts](../caatinga.artifacts.json) identify the existing application deployment. A fresh rehearsal uses a separate directory and separate contract instances. Never run `--force` in your active checkout unless you intend to replace its deployment records.

## Prerequisites

Install Node.js 22+, npm, Stellar CLI, the pinned Rust toolchain, and `wasm32v1-none`. Use a funded Testnet Stellar CLI identity. Keys stay in the Stellar CLI key store; no secret keys belong in this repository.

```bash
npm ci
rustup target add wasm32v1-none
export STELLAR_RPC_URL=https://soroban-testnet.stellar.org
export STELLAR_NETWORK_PASSPHRASE='Test SDF Network ; September 2015'
stellar keys address admin
npm run contracts:build
```

The configuration defaults to Testnet USDC (seven decimals), a 500 bps interest rate, a 3,600-second freshness limit, and the named RedStone/Reflector Testnet providers. These external token/provider addresses are network inputs, not manually copied protocol deployment IDs. `ALIEN_BORROW_ASSET` and `ALIEN_ORACLE_PROVIDERS` can override them. The defaults are not a Mainnet deployment recipe.

## Clean clone procedure

Run in a separate clone with your funded identity substituted for `admin`:

```bash
git clone https://github.com/Alien-Protocol/Alien_Protocol.git alien-clean-demo
cd alien-clean-demo
npm ci
export STELLAR_RPC_URL=https://soroban-testnet.stellar.org
export STELLAR_NETWORK_PASSPHRASE='Test SDF Network ; September 2015'
npm run contracts:build
npx ctg deploy --network testnet --source admin --force --no-wire --no-generate
npx ctg wire --network testnet --source admin
npx ctg smoke --network testnet --source admin
npx ctg generate --network testnet
npx ctg status --network testnet
npx ctg sync-env --network testnet
npm run typecheck
```

`--force` is needed in a clone containing the tracked deployment record; it creates new instances and retains the old ones in artifact history. `--no-wire` makes the required `ctg wire` step explicit. Without that option, a full deployment runs the same hooks automatically.

Wiring is **one-time initialization**, not an idempotent migration. Do not run it against already initialized instances. If interrupted, inspect each initializer result before proceeding; completed hooks will reject a replay. Use fresh isolated instances for a new rehearsal rather than silently changing a live protocol's dependency addresses.

Deployment order is oracle → vault → pool → engine, with the independent factory also deployed. After all IDs exist, hooks resolve `${contracts.<name>.contractId}` and `${source.address}`. This keeps vault/pool references cyclic at runtime without making the deployment graph cyclic. Fifteen smoke assertions check the admin, all protocol references, borrowing token, interest rate, and freshness threshold.

`ctg sync-env` writes contract IDs to `.env`. The Next.js server adapter prefers an ID environment variable when set, then falls back to that network's entry in the root `caatinga.artifacts.json`. Keep any older `.env.local` overrides aligned or remove them, then restart/rebuild the app.

## Automated isolated rehearsal

```bash
npm run caatinga:rehearse -- admin
```

This uses the installed dependencies and freshly built WASMs, creates an isolated temporary directory with empty artifacts, and runs deploy → wire → smoke → generate → status. It verifies every deployed WASM hash through RPC and saves evidence under `docs/evidence/`. The original root artifacts, `.env`, and lending positions remain unchanged. This validates a fresh on-chain deployment, not a from-scratch operating-system installation.

To also demonstrate actual lending:

```bash
npm run caatinga:rehearse -- admin --lifecycle
```

The identity needs Testnet XLM for fees, at least 2 Testnet quote tokens, and at least 100 Testnet CETES. The script checks balances before deploying. It supplies 1 quote token, deposits 100 CETES, borrows 1 quote token, repays with an interest allowance, and withdraws all collateral and remaining supply. It verifies zero final debt, collateral, and supply.

The fresh demo oracle uses an **illustrative admin-published CETES price of 0.06**, not a live market feed. This tests pool → vault → oracle composition and token settlement independently of external feed availability. The existing application deployment's feeds are not changed. The rehearsal leaves initialized empty contracts on Testnet and retains its temporary directory/log for diagnosis if a step fails.

## Local checks

```bash
npm test
npm run contracts:test:wasm
npm run test:config
npm run test:frontend
npm run typecheck
```

Frontend tests disable automatic `.env` loading so tests do not access a configured database. Generated source from local WASMs intentionally loses its on-chain provenance marker; use `ctg generate` for fresh deployment-bound markers. See the [friction log](friction-log.md) and [submission checklist](submission.md).

## Initialization settings

| Contract | Settings after admin |
| --- | --- |
| Oracle | Freshness threshold and named providers |
| Vault | Pool, oracle, and liquidation engine |
| Pool | Vault, oracle, seven-decimal borrow token, and interest rate |
| Liquidation engine | Vault, pool, and oracle |

Per-asset feeds and collateral risk parameters are separate configuration steps; see [oracle sources](oracle-sources.md).

Root artifacts preserve the application deployment and its history. The rehearsal artifacts record fresh instances. Their oracle hashes differ because the historical application oracle is not byte-identical to the current local build. Keep each deployment's recorded hash intact.
