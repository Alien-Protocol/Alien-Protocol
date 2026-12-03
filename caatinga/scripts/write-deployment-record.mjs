import { readFileSync, writeFileSync } from "node:fs";

const admin = process.argv[2];
if (!/^G[A-Z2-7]{55}$/.test(admin ?? "")) {
  throw new Error("Expected a Stellar public address");
}

const artifacts = JSON.parse(readFileSync(new URL("../caatinga.artifacts.json", import.meta.url), "utf8"));
const names = [
  "deployment-factory",
  "oracle-adapter",
  "lending-pool",
  "collateral-vault",
  "liquidation-engine",
];
const contracts = artifacts.networks?.testnet?.contracts;
if (artifacts.project !== "alien-protocol" || !contracts) {
  throw new Error("Missing Alien Protocol testnet artifacts");
}

const rows = names.map((name) => {
  const artifact = contracts[name];
  if (!artifact?.contractId || !artifact?.wasmHash || !artifact?.deployedAt) {
    throw new Error(`Missing deployment data for ${name}`);
  }
  return `| ${name} | \`${artifact.contractId}\` | \`${artifact.wasmHash}\` | ${artifact.deployedAt} |`;
});

const markdown = `# Testnet deployment

- Network: Stellar testnet (\`Test SDF Network ; September 2015\`)
- Administrator: \`${admin}\`
- Deployment source: [Caatinga artifacts](caatinga.artifacts.json)

| Contract | Address | WASM SHA-256 | Deployed at (UTC) |
| --- | --- | --- | --- |
${rows.join("\n")}

These addresses identify the instances recorded by Caatinga. On a fresh full
deployment, the configured post-deploy hooks initialize and wire the protocol
contracts. Price feeds and collateral risk settings require separate configuration.
Check the current on-chain configuration before using a deployment. See the
[Caatinga workflow](README.md) for the initialization order and verification steps.

The private key is never stored in this repository. The deployment script
checks the supplied Stellar CLI identity against the administrator address.
`;

writeFileSync(new URL("../deployment.md", import.meta.url), markdown);
