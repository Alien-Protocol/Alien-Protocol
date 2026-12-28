<p align="center">
  <img width="1000" height="350" alt="Alien Protocol banner" src="https://github.com/user-attachments/assets/bc7ea0ff-7278-4b15-9f3e-f204861116cf" />
</p>


<p align="center">
  <strong>Open-source RWA lending infrastructure built on Stellar and Soroban.</strong>
</p>

<p align="center">
  Deposit tokenized real-world assets, access on-chain liquidity, and manage risk through a modular smart-contract architecture.
</p>

<p align="center">
  <a href="https://github.com/Alien-Protocol/Alien-Protocol/actions/workflows/contract.yml">
    <img alt="Contract CI" src="https://img.shields.io/github/actions/workflow/status/Alien-Protocol/Alien-Protocol/contract.yml?branch=main&style=for-the-badge&label=Contract%20CI" />
  </a>
  <a href="https://github.com/Alien-Protocol/Alien-Protocol/commits/main">
    <img alt="Last commit" src="https://img.shields.io/github/last-commit/Alien-Protocol/Alien-Protocol?branch=main&style=for-the-badge" />
  </a>
  <a href="https://github.com/Alien-Protocol/Alien-Protocol/issues">
    <img alt="Open issues" src="https://img.shields.io/github/issues/Alien-Protocol/Alien-Protocol?style=for-the-badge" />
  </a>
  <a href=".github/LICENSE">
    <img alt="MIT License" src="https://img.shields.io/badge/License-MIT-8B5CF6?style=for-the-badge" />
  </a>
</p>

<p align="center">
  <img alt="Rust 2021" src="https://img.shields.io/badge/Rust-2021-000000?style=flat-square&logo=rust&logoColor=white" />
  <img alt="Soroban SDK 23" src="https://img.shields.io/badge/Soroban%20SDK-23-7C3AED?style=flat-square&logo=stellar&logoColor=white" />
  <a href="caatinga/README.md"><img alt="Caatinga 3.14.0 deployment orchestration" src="https://img.shields.io/badge/Caatinga-3.14.0-28734F?style=flat-square" /></a>
  <img alt="Testnet development status: Completed" src="https://img.shields.io/badge/Status-Completed-22C55E?style=flat-square" />
  <img alt="Contributions welcome" src="https://img.shields.io/badge/Contributions-Welcome-22C55E?style=flat-square" />
</p>

<p align="center">
  <a href="#-about">About</a> •
  <a href="#-architecture">Architecture</a> •
  <a href="docs/contract.md">Contract walkthrough</a> •
  <a href="#-getting-started">Getting started</a> •
  <a href="#test-coverage">Test coverage</a> •
  <a href="#-contributing">Contributing</a> •
  <a href="#-license">License</a>
</p>

> [!WARNING]
> These Testnet contracts have not been audited. Do not use these contracts with production funds.

## 👽 About

Alien Protocol is a modular credit layer for tokenized real-world assets on Stellar. It is designed to make RWA-backed borrowing transparent, programmable, and easier for applications to integrate.

The protocol separates collateral custody, liquidity, pricing, and liquidation into focused Soroban contracts. This keeps responsibilities clear and allows each part of the lending lifecycle to evolve independently.

### Why Alien Protocol?

- **RWA-focused** — lending primitives designed around tokenized real-world collateral.
- **Built on Stellar** — fast settlement and Soroban-native smart contracts.
- **Modular by design** — isolated contracts for collateral, liquidity, prices, and liquidations.
- **Transparent risk controls** — on-chain positions, price freshness checks, pause controls, and liquidation paths.
- **Open source** — public development with community issues and pull requests welcome.

## 🛸 Architecture

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#0B1020", "fontFamily": "Inter, ui-sans-serif, system-ui", "lineColor": "#A78BFA", "textColor": "#F8FAFC"}}}%%
flowchart LR
    User([Users]) e1@-->|deposit / withdraw| Vault[Collateral Vault]
    User e2@-->|borrow / repay| Pool[Lending Pool]
    Oracle[Oracle Adapter] e3@-->|asset prices| Vault
    Oracle e4@-->|health data| Engine[Liquidation Engine]
    Pool e5@-->|liquidity| Vault
    Vault e6@-->|debt| Pool
    Engine e7@-->|seize unhealthy collateral| Vault

    classDef user fill:#0891B2,stroke:#67E8F9,stroke-width:2px,color:#FFFFFF
    classDef vault fill:#7C3AED,stroke:#C4B5FD,stroke-width:2px,color:#FFFFFF
    classDef pool fill:#2563EB,stroke:#93C5FD,stroke-width:2px,color:#FFFFFF
    classDef oracle fill:#D97706,stroke:#FDE68A,stroke-width:2px,color:#FFFFFF
    classDef engine fill:#DC2626,stroke:#FCA5A5,stroke-width:2px,color:#FFFFFF

    class User user
    class Vault vault
    class Pool pool
    class Oracle oracle
    class Engine engine
    linkStyle default stroke:#A78BFA,stroke-width:2px

    classDef flow stroke-dasharray: 8\,5,stroke-dashoffset: 600,animation: dash 30s linear infinite
    class e1,e2,e3,e4,e5,e6,e7 flow
```

The table lists the completed components of the Testnet lending protocol.

| Component | Responsibility | Status |
| --- | --- | :---: |
| [`collateral-vault`](contracts/collateral-vault) | Collateral deposits, withdrawals, asset support, position valuation, and seizure | 🟢 Completed |
| [`oracle-adapter`](contracts/oracle-adapter) | Asset prices, freshness checks, authorized feeders, and RedStone push/pull models | 🟢 Completed |
| [`lending-pool`](contracts/lending-pool) | Liquidity, borrowing, repayment, and debt accounting | 🟢 Completed |
| [`liquidation-engine`](contracts/liquidation-engine) | Position health monitoring and liquidation execution | 🟢 Completed |
| [`shared`](contracts/shared) | Shared protocol types, errors, constants, and math | 🟢 Completed |

### Follow a borrowing limit across three contracts

```mermaid
flowchart LR
    App[App] -->|calculate_limit| Pool[Lending pool]
    Pool -->|get_collateral_value| Vault[Collateral vault]
    Vault -->|get_price_or_fail| Oracle[Oracle adapter]
    Oracle -->|CETES quote| RedStone
    Oracle -->|USDC or EURC quote| Reflector
    Engine[Liquidation engine] -->|price collateral| Oracle
    Engine -->|repay debt| Pool
    Engine -->|seize collateral| Vault
```

A missing or expired price prevents the contract from approving new borrowing against that collateral. During liquidation, repayment and collateral seizure occur in one transaction. If the final payment fails, the collateral movements roll back. The integration suite exercises both outcomes. [Architecture and trust boundaries](docs/arch.md) · [Liquidation operator guide](docs/liquidations.md) · [Liquidation engine reference](docs/contracts/liquidation-engine.md) · [Settlement tests](contracts/liquidation-engine/src/tests/test_engine_integration.rs)

## Verify the Testnet deployment

Caatinga deploys five contracts, including a deployment factory. Its configuration declares the deployment order and resolves the vault, pool, oracle, and engine addresses from the generated artifacts when wiring the contracts. To inspect the recorded deployment from the repository root with Node.js 22 or later:

```bash
npm ci --prefix caatinga
npm run --prefix caatinga contracts:status
```

| What to inspect | Where to find it |
| --- | --- |
| Dependencies and initialization calls | [Caatinga configuration](caatinga/caatinga.config.ts) |
| Instance addresses, WASM hashes, and deployment history | [Generated artifacts](caatinga/caatinga.artifacts.json) |
| Clean Testnet deployment with explicit `ctg wire` and live smoke checks | [Deployment instructions](caatinga/README.md#reproduce-a-clean-testnet-deployment) |
| Deployment issues, build hash discrepancy, and verification limits | [Caatinga friction log](caatinga/friction-log.md) |
| Authorization boundary for collateral seizure | [Vault authorization tests](contracts/collateral-vault/src/tests/test_liquidation.rs) |

## ✨ Current capabilities

- Soroban-native Rust workspace with optimized WASM release settings.
- Collateral asset allowlisting and per-user position tracking.
- Deposit, withdrawal, valuation, and collateral-seizure flows.
- Liquidity supply, borrowing, repayment, and debt accrual in the lending pool.
- Position health checks, `liquidate`/`is_liquidatable`, and a partial liquidation solver in the liquidation engine.
- Real cross-contract composition across the vault, lending pool, oracle adapter, liquidation engine, and token contracts.
- Administrative pause and role-transfer controls.
- Oracle price publication with staleness validation and fail-closed reads.
- RedStone pull- and push-model integrations with per-asset RedStone → Reflector fallback.
- SEP-0040-compatible Reflector and RedStone feed clients.
- Per-asset decimal normalization, timestamp validation, and provider response validation.
- Adversarial oracle tests covering stale/future data, malformed responses, fallback ordering, authorization, and invalid configurations.
- Native contract tests and automated formatting, linting, build, and test checks.

## 🚀 Getting started

### Prerequisites

- [Rust](https://www.rust-lang.org/tools/install) with `rustup`
- [Stellar CLI](https://developers.stellar.org/docs/tools/developer-tools/cli/stellar-cli)
- Git
- The `wasm32v1-none` Rust target

### 1. Clone the repository

```bash
git clone https://github.com/Alien-Protocol/Alien-Protocol.git
cd Alien-Protocol
```

### 2. Prepare the toolchain

```bash
rustup target add wasm32v1-none
stellar --version
```

### 3. Build the test fixture

The collateral-vault upgrade tests load their release WASM at compile time, so build that artifact before running native tests:

```bash
cargo build -p collateral-vault --target wasm32v1-none --release
```

### 4. Run the test suite

```bash
cargo test --workspace --all-features
```

### 5. Build the contracts

```bash
stellar contract build --locked
```

The Stellar CLI builds every contract crate in the workspace, uses the release profile, and optimizes the generated WASM by default. Compiled contracts are written to `target/wasm32v1-none/release/`.

## 🧪 Quality checks

Run `make check` to check formatting, lint the workspace, run native tests, build the deployment factory and all four protocol WASMs and exercise their settlement flow in the local Soroban host. The Caatinga configuration declares deployment dependencies and post-deploy wiring hooks; use `ctg wire` to replay wiring on a fresh deployment. Run `make test-wasm` for the compiled-contract suite alone.

The operations guide covers initialization order, quote units, authorization, risk parameters, pause controls and storage lifetime. [Contract operations and composability risks](docs/arch.md)

To build, deploy, and track contract addresses with Caatinga, follow the [Caatinga testnet workflow](caatinga/README.md). The [testnet deployment record](caatinga/deployment.md) lists the current contract addresses and WASM hashes.

The oracle adapter's per-asset provider fallback and migration procedure are described in [oracle source fallback](docs/oracle-sources.md).

Detailed provider addresses, initialization, per-asset feed mapping, fallback
rules, and Stellar Lab examples are maintained in [oracle source fallback](docs/oracle-sources.md).

### Test coverage

Historical coverage from before the oracle pause controls were removed is shown below. Coverage was measured with `cargo llvm-cov --workspace --all-features
--summary-only`. The native workspace suite passed all 424 tests and covered
94.89% of executable lines overall (3,117 of 3,285 lines):

| Crate | Tests passed | Lines covered | Lines missed | Line coverage |
|:------|-------------:|-------------:|------------:|--------------:|
| `oracle-adapter` | 89 | 733 / 763 | 30 | 96.07% |
| `collateral-vault` | 174 | 1,042 / 1,107 | 65 | 94.13% |
| `lending-pool` | 72 | 705 / 738 | 33 | 95.53% |
| `liquidation-engine` | 61 | 427 / 459 | 32 | 93.03% |
| `deployment-factory` | 1 | 40 / 40 | 0 | 100.00% |
| `shared` | 27 | 170 / 178 | 8 | 95.51% |
| **Workspace total** | **424** | **3,117 / 3,285** | **168** | **94.89%** |

Install [`cargo-llvm-cov`](https://github.com/taiki-e/cargo-llvm-cov) and the
Rust `llvm-tools-preview` component, then run the command above to regenerate
the coverage report.

## 📁 Repository structure

```text
Alien-Protocol/
├── .github/
│   ├── CONTRIBUTING.md       # Contribution workflow and conventions
│   ├── ISSUE_TEMPLATE/       # Contribution templates
│   └── workflows/            # Contract CI
├── contracts/
│   ├── deployment-factory/   # Atomic deployment helper
│   ├── collateral-vault/     # Collateral custody and positions
│   ├── lending-pool/         # Borrowing and liquidity
│   ├── liquidation-engine/   # Unhealthy-position liquidation
│   ├── oracle-adapter/       # RedStone/Reflector feeds and fallback logic
│   └── shared/               # Shared protocol primitives
├── docs/
│   ├── arch.md               # Architecture documentation
│   ├── liquidations.md       # Liquidation operator guide and specification
│   ├── contracts/            # Per-contract entry-point references
│   └── oracle-sources.md     # Feed configuration and freshness rules
├── Cargo.toml                # Rust workspace configuration
├── caatinga/                 # Caatinga config, dependencies, artifacts, scripts, and docs
└── README.md
```

## 🤝 Contributing

Contributions of all sizes are welcome. Read the [contribution guide](.github/CONTRIBUTING.md) for the complete setup, branch naming, commit-message format, quality checks, and pull-request checklist.

A good first step is to browse the [open issues](https://github.com/Alien-Protocol/Alien-Protocol/issues). For larger features or protocol changes, open an issue before implementation so the approach can be discussed with the maintainers.

## 🔐 Security

If you discover a security vulnerability, do not open a public issue that
exposes it. Follow the private reporting instructions in our
[Security Policy](SECURITY.md).

## 📄 License

Alien Protocol is open-source software licensed under the [MIT License](.github/LICENSE).

---

<p align="center">
  <strong>Building the credit layer for tokenized assets on Stellar.</strong>
</p>

<p align="center">
  If this project interests you, consider giving it a ⭐ and joining the conversation.
</p>
