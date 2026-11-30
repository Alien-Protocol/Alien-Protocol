# Caatinga deployment workflow

The `caatinga.config.ts` in this folder registers the five deployable Soroban contracts,
declares their deployment dependencies, and uses the Rust workspace as one build
root. Its `postDeploy` hooks initialize and wire the four protocol contracts
after all contract IDs are available. Caatinga records testnet contract IDs and
WASM hashes in the tracked `caatinga.artifacts.json`. The Caatinga configuration,
artifacts, deployment scripts, and deployment records are kept together here.

The current testnet addresses and WASM hashes are in the [deployment record](deployment.md).

## Frontend preview

The React/Vite frontend in `frontend/` was scaffolded with Caatinga's
`react-vite-counter` template. The app reads the deployment artifacts and uses
Caatinga's generated contract bindings and wallet client.

Install its frontend dependencies and start Vite:

```bash
cd caatinga/frontend
npm install
npm run dev
```

After deployment, run `npm run contracts:generate` from `caatinga/` to create
the TypeScript bindings consumed by the frontend.

## Prepare

Install Node.js 22+, the Stellar CLI, and the Rust toolchain and WASM target
required by [Caatinga](https://github.com/Dione-b/caatinga/blob/main/docs/getting-started.md).
The repository pins a Rust version supported by Caatinga; install its
`wasm32v1-none` target before building.

```bash
npm ci --prefix caatinga
stellar keys generate alice --fund --network testnet
npm run --prefix caatinga contracts:doctor -- --source alice
npm run --prefix caatinga contracts:build
```

Replace `alice` with the local Stellar CLI identity that will administer the
contracts. Review the network and identity before submitting any transaction.

## Deploy

Import the administrator key into a local Stellar CLI identity using
`stellar keys add alien-testnet-deployer --secret-key`. The CLI prompts for the
secret; do not put it in a shell command or repository file. Confirm that
`stellar keys address alien-testnet-deployer` matches the expected public
address. The repeatable script verifies this match, builds, deploys changed
WASMs, performs read checks, generates bindings, and refreshes the deployment
record:

```bash
caatinga/scripts/deploy-testnet.sh alien-testnet-deployer GCJGOM2HPJGHEAGVFGIFN7SVTGWOZIH27E7JL7Q4D4VVIC4NZ7UK2VRK
```

Commit the updated `caatinga/caatinga.artifacts.json`. The deploy command creates all
five contract instances and then runs the configured post-deploy hooks. The
factory is available for the separate atomic deployment path described in
[contract operations](contracts.md); the Caatinga path deploys protocol
instances directly. Their constructors bind the admin identity before the
wiring hooks initialize the dependencies.

Obtain the four protocol IDs from `caatinga.artifacts.json`:

```bash
ORACLE=$(jq -r '.networks.testnet.contracts["oracle-adapter"].contractId' caatinga/caatinga.artifacts.json)
POOL=$(jq -r '.networks.testnet.contracts["lending-pool"].contractId' caatinga/caatinga.artifacts.json)
VAULT=$(jq -r '.networks.testnet.contracts["collateral-vault"].contractId' caatinga/caatinga.artifacts.json)
ENGINE=$(jq -r '.networks.testnet.contracts["liquidation-engine"].contractId' caatinga/caatinga.artifacts.json)
ADMIN=$(stellar keys address alice)
```

The configured wiring uses the testnet provider addresses and a seven-decimal
quote-asset example. Review the `borrow_asset` value in `caatinga/caatinga.config.ts` and
replace it with the verified quote-token contract for the target network before
submitting a deployment. Choose an oracle freshness window and interest rate for
the target deployment.

```bash
# On a fresh deployment, `ctg deploy` runs the four postDeploy hooks. To rerun
# them explicitly after reviewing the artifacts, use:
ctg wire --network testnet --source alice
```

The hooks use deployed contract IDs from `caatinga.artifacts.json`. Check
`get_admin` and each contract's dependency getters, then configure price feeds,
authorized publishers, collateral assets, and risk parameters as described in
[contract operations](contracts.md) before accepting deposits. Initialization is
one-time; do not rerun `ctg wire` against already initialized instances unless
the hooks have been adjusted for the intended migration.

```bash
npm run --prefix caatinga contracts:smoke -- --source alice
npm run --prefix caatinga contracts:generate
```

Caatinga's smoke checks are read-only reachability checks; they do not prove
the contracts are initialized or safe to fund. Run `make check` for the native
and compiled-contract tests. Generated TypeScript bindings are written to
`generated/contracts/` and are ignored by Git until an application consumes
them. No browser client is configured in this Rust-only repository.
