import { defineConfig } from "@caatinga/core";

const wasmRoot = "../target/wasm32v1-none/release";

export default defineConfig({
  project: "alien-protocol",
  defaultNetwork: "testnet",
  buildRoot: "..",
  contracts: {
    "deployment-factory": {
      path: "../contracts/deployment-factory",
      wasm: `${wasmRoot}/deployment_factory.wasm`,
    },
    "oracle-adapter": {
      path: "../contracts/oracle-adapter",
      wasm: `${wasmRoot}/oracle_adapter.wasm`,
      deployArgs: { admin: "${source.address}" },
    },
    "lending-pool": {
      path: "../contracts/lending-pool",
      wasm: `${wasmRoot}/lending_pool.wasm`,
      deployArgs: { admin: "${source.address}" },
      dependsOn: ["oracle-adapter", "collateral-vault"],
    },
    "collateral-vault": {
      path: "../contracts/collateral-vault",
      wasm: `${wasmRoot}/collateral_vault.wasm`,
      deployArgs: { admin: "${source.address}" },
      dependsOn: ["oracle-adapter"],
    },
    "liquidation-engine": {
      path: "../contracts/liquidation-engine",
      wasm: `${wasmRoot}/liquidation_engine.wasm`,
      deployArgs: { admin: "${source.address}" },
      dependsOn: ["oracle-adapter", "collateral-vault", "lending-pool"],
    },
  },
  networks: {
    testnet: {
      rpcUrl: "https://soroban-testnet.stellar.org",
      networkPassphrase: "Test SDF Network ; September 2015",
    },
  },
  frontend: {
    framework: "vite-react",
    envFile: "./frontend/.env.local",
    env: {
      network: "VITE_CAATINGA_NETWORK",
      rpcUrl: "VITE_CAATINGA_RPC_URL",
      networkPassphrase: "VITE_CAATINGA_NETWORK_PASSPHRASE",
    },
    bindingsOutput: "./frontend/src/contracts/generated",
  },
  // `ctg deploy` runs these once after all contract IDs are available. The
  // same hooks can be replayed with `ctg wire` on a fresh deployment.
  postDeploy: [
    {
      contract: "oracle-adapter",
      method: "initialize",
      args: {
        admin: "${source.address}",
        staleness_threshold: 3600,
        providers:
          '{"redstone":"CBIHT4HVRIT5OMVLSXZ44J2ZAXYBDDGOSCN3LTN2DOC6SWHDS5IP6BK3","reflector":"CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63"}',
      },
    },
    {
      contract: "collateral-vault",
      method: "initialize",
      args: {
        admin: "${source.address}",
        lending_pool: "\\${contracts.lending-pool.contractId}",
        oracle: "\\${contracts.oracle-adapter.contractId}",
        liquidation_engine: "\\${contracts.liquidation-engine.contractId}",
      },
    },
    {
      contract: "lending-pool",
      method: "initialize",
      args: {
        admin: "${source.address}",
        vault: "\\${contracts.collateral-vault.contractId}",
        oracle: "\\${contracts.oracle-adapter.contractId}",
        // Replace with the verified seven-decimal quote-token contract for the
        // target network before running `ctg deploy` or `ctg wire`.
        borrow_asset: "\\CBIELTK6YBZJU5UP2WWQEUCYKLPU6AUNZ2BQ4WWFEIE3USCIHMXQDAMA",
        interest_rate_bps: 500,
      },
    },
    {
      contract: "liquidation-engine",
      method: "initialize",
      args: {
        admin: "${source.address}",
        vault: "\\${contracts.collateral-vault.contractId}",
        pool: "\\${contracts.lending-pool.contractId}",
        oracle: "\\${contracts.oracle-adapter.contractId}",
      },
    },
  ],
  smoke: {
    reads: [
      { contract: "oracle-adapter", method: "get_admin", expect: { matcher: "reachable" } },
      { contract: "lending-pool", method: "get_admin", expect: { matcher: "reachable" } },
      { contract: "collateral-vault", method: "get_contract_version", expect: { matcher: "reachable" } },
      { contract: "liquidation-engine", method: "get_admin", expect: { matcher: "reachable" } },
    ],
  },
});
