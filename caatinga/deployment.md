# Testnet deployment

- Network: Stellar testnet (`Test SDF Network ; September 2015`)
- Administrator: `GCJGOM2HPJGHEAGVFGIFN7SVTGWOZIH27E7JL7Q4D4VVIC4NZ7UK2VRK`
- Deployment source: [Caatinga artifacts](caatinga.artifacts.json)

| Contract | Address | WASM SHA-256 | Deployed at (UTC) |
| --- | --- | --- | --- |
| deployment-factory | `CBIZZJCCZKYIZX5IDGYNTETVKWYSKRO4JFLGCLPSO2EZVNQHZFFRINHU` | `641a4af2f6d367c8018c06bc12703892040d7233296443117a3afdeeb1eb9dca` | 2026-11-29T04:05:01.408Z |
| oracle-adapter | `CBTU75D5CP5QMUNEFNWMELOSK5XEFAG7JQT3OUTUTCBQCDIPJPCCYWMS` | `31a24f4b3903009e5aa4122e6355461484992778bfb5058cd71c6d48f39a6aae` | 2026-12-03T07:10:29.104Z |
| lending-pool | `CAIGCOPKADGVBJISTVQRXSTKY74LLUIFPID5CHDHOT4QHUCL3NWM4R35` | `8dd3cfde4e13160edf51e3983a6e3a5e1263bf8ac4cac443d36f24abbb9903ce` | 2026-11-29T04:05:32.641Z |
| collateral-vault | `CC4JKWPOQSNMYPQMUS5YERHLMQNFNAYLR6GMYHQVD5KEOJ3WOPXJGBT5` | `bca0b33cd16eab333255a7294035645676b8929ef6da545d5f80ecfba3c9e321` | 2026-11-29T04:05:22.655Z |
| liquidation-engine | `CAROBYX72CRA2SYRKEL6TQANOJ5VYGJTWK7C6PESCEKVY3M5NLTUSAZG` | `cd8783fdfb8b34e872cd5525e4ab04a3398a45b77809f8eac90b961ba2de5e74` | 2026-11-29T04:05:43.187Z |

These addresses identify the instances recorded by Caatinga. On a fresh full
deployment, the configured post-deploy hooks initialize and wire the protocol
contracts. Price feeds and collateral risk settings require separate configuration.
Check the current on-chain configuration before using a deployment. See the
[Caatinga workflow](README.md) for the initialization order and verification steps.

The private key is never stored in this repository. The deployment script
checks the supplied Stellar CLI identity against the administrator address.
