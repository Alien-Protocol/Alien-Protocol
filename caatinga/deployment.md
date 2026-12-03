# Testnet deployment

- Network: Stellar testnet (`Test SDF Network ; September 2015`)
- Administrator: `GCJGOM2HPJGHEAGVFGIFN7SVTGWOZIH27E7JL7Q4D4VVIC4NZ7UK2VRK`
- Deployment source: [Caatinga artifacts](caatinga.artifacts.json)

| Contract | Address | WASM SHA-256 | Deployed at (UTC) |
| --- | --- | --- | --- |
| deployment-factory | `CBPT6ZGCIXA2L2H6VWVFELVWJOAAKSQ7S6Q5JL2QOUNUZQEADPPPEG33` | `641a4af2f6d367c8018c06bc12703892040d7233296443117a3afdeeb1eb9dca` | 2026-11-28T09:34:25.679Z |
| oracle-adapter | `CBTU75D5CP5QMUNEFNWMELOSK5XEFAG7JQT3OUTUTCBQCDIPJPCCYWMS` | `31a24f4b3903009e5aa4122e6355461484992778bfb5058cd71c6d48f39a6aae` | 2026-12-03T07:10:29.104Z |
| lending-pool | `CB7QKTIZLPENLBHHHBGDNPSWRQYZ4TJ2CNCCX3LZVDZGW4FZSWZZQERN` | `8dd3cfde4e13160edf51e3983a6e3a5e1263bf8ac4cac443d36f24abbb9903ce` | 2026-11-28T09:34:50.148Z |
| collateral-vault | `CAS6NDY4D5QTCRWLT3AUJIIEJTTJKXQU4WZ7OYQ6N2WQPJZPR3RVOLOY` | `bca0b33cd16eab333255a7294035645676b8929ef6da545d5f80ecfba3c9e321` | 2026-11-28T09:35:06.225Z |
| liquidation-engine | `CC2FQTPDJLZS3SWS73EHPXVCPJOHRANT24GRYH4MZDH727MT6YXXXL6A` | `cd8783fdfb8b34e872cd5525e4ab04a3398a45b77809f8eac90b961ba2de5e74` | 2026-11-28T09:35:21.583Z |

The oracle was initialized with RedStone, Reflector, and a 3,600-second freshness limit.
CETES and USTRY feed configuration and migration of existing consumers are pending.

The private key is never stored in this repository. The deployment script
checks the supplied Stellar CLI identity against the administrator address.
