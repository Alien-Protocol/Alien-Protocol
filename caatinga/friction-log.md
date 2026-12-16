# Caatinga friction log

This log records issues encountered while preparing the Alien Protocol Testnet
deployment. It distinguishes Caatinga behavior from network and project setup.

| Step | What happened | Resolution or improvement |
| --- | --- | --- |
| Deploy changed oracle WASM | The first `ctg deploy oracle-adapter --if-changed` attempt failed while the Stellar CLI connected to Testnet RPC. | Retrying with network access succeeded. This was an environment connection issue, not a contract build failure. |
| Deploy one contract | A targeted `ctg deploy oracle-adapter` produced a new contract ID but did not run the full deployment's post-deploy wiring hooks. | Initialized that instance explicitly. The clean-deployment procedure uses a full deployment followed by an explicit `ctg wire`. |
| Generate bindings | `ctg generate oracle-adapter` initially failed while its underlying Stellar SDK command fetched the deployed contract. | Retrying with network access succeeded. The generated bindings were checked against the deployed oracle. |
| Reuse tracked artifacts | `--if-changed` can skip contracts whose local WASM hashes match the tracked artifacts. | For a separate fresh demonstration, use a fresh clone and `ctg deploy --force --no-wire`, then `ctg wire` once. |
| Keep records current | The handwritten deployment table still named older vault, pool, engine, and factory instances after the artifact IDs changed. | Regenerated `deployment.md` from `caatinga.artifacts.json` and kept that generation in the deployment script. |
| Wire live dependencies | The live application used contract IDs different from the older deployment table. | Read the live contract IDs and `get_oracle` values before changing references, then verified each consumer on-chain after switching the oracle. |
| Local build and artifact hash | On 3 December 2026, `ctg build` produced oracle WASM SHA-256 `1933cc1c…`, while the deployed Caatinga artifact records `31a24f4b…`. The source tree was clean before this log was edited. | The Testnet deployment remains readable and smoke checks pass. Reproduce and reconcile this byte difference before claiming that the current local build exactly matches the deployed oracle. Do not overwrite the recorded deployed hash with the local hash. |
| Frontend environment sync | `ctg doctor` checked `caatinga/frontend/.env.local`, but this Rust workspace has no `caatinga/frontend` directory. | Removed the stale env-sync setting while preserving `caatinga/generated/` as the bindings output. |

The recorded Testnet status from `ctg status --network testnet` lists the
deployment factory, oracle adapter, lending pool, collateral vault, and
liquidation engine as deployed, with fresh bindings and declared dependencies.
The full clean deployment and explicit `ctg wire` sequence in the README is a
reproduction procedure. It has not yet been run from a separate fresh clone.
