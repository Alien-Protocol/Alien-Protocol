# USDC at the Reflector freshness cutoff

[The test](tests/price.rs) runs the local oracle adapter Wasm with two
[Testnet price feeds](https://reflector.network/docs/interface). It compares
the provider response with the adapter at the [USD and freshness boundaries](../../docs/oracle-sources.md).
The price changes across captures. The assertions use the observed price
and timestamp from the same ledger.

| Provider observation | Pricing | Display |
| --- | --- | --- |
| USDC in USD, age 3,600 s | Price truncated from 14 to 7 decimals | Outside this check |
| Same observation, age 3,601 s | No price | Original price and timestamp |
| Fresh positive quote in units of another token | No price | No price |

## Run locally

From the repository root, build the adapter with the pinned Rust toolchain.
The test package has its own workspace and lockfile so the Protocol 30
host runs independently of the contracts' SDK 23 dependencies.

```sh
cargo build --locked -p oracle-adapter --target wasm32v1-none --release
cd tests/reflector-replay
cargo fetch --locked
```

Set `REFLECTOR_CEX` to the Testnet USD feed used by
[the adapter initialization](../../caatinga/caatinga.config.ts) and
`REFLECTOR_DEX` to the Testnet Stellar DEX feed from
[Reflector](https://reflector.network/docs/interface). Keep both variables
set for the replay. Only the ignored capture test reads Testnet.

```sh
cargo test --locked --test price capture_reflector -- --ignored --nocapture
cargo test --locked --offline -- --nocapture
```

[Kanatoko](https://crates.io/crates/kanatoko) saves the provider state in
`target/reflector.json`. Run the first command again to refresh it. The
second command uses the local snapshot with network discovery disabled.
The adapter, asset mappings and clock changes are local. Admin authorization
is mocked. No wallet or transaction submission is needed.
