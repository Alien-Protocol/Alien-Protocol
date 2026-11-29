# RedStone and Reflector price feeds

RWA prices use RedStone first and Reflector as fallback. The provider registry
accepts only the names `redstone` and `reflector`. Band and generic provider
adapters have been removed.

## Initialize provider addresses

Deploy the updated oracle and invoke `initialize(admin, staleness_threshold,
providers)`. The `providers` argument is a map of Symbol names to contract
addresses. These are the published Testnet addresses from the
[Stellar provider list](https://developers.stellar.org/docs/data/oracles/oracle-providers):

| Name | Testnet address | Interface |
| --- | --- | --- |
| `redstone` | `CBIHT4HVRIT5OMVLSXZ44J2ZAXYBDDGOSCN3LTN2DOC6SWHDS5IP6BK3` | RedStone MultiFeed |
| `reflector` | `CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63` | SEP-40 external markets |

Use `get_providers()` to inspect the addresses. Admin-only
`set_provider(name, address)` updates either registered provider; all configured
assets follow that address on their next read. Other names are rejected.
An empty map is supported for existing local price workflows, but provider
addresses must be registered before configuring RWA feeds.

## Configure each RWA token

On **our oracle**, invoke `set_rwa_feed` as the admin:

| Argument | Meaning |
| --- | --- |
| `asset` | RWA collateral token contract ID |
| `target_decimals` | Must match the vault's `oracle_price_decimals` |
| `redstone` | `Sep40(provider_asset)` or `MultiFeed(feed_string, decimals)` |
| `reflector` | SEP-40 `Stellar(address)` or `Other(symbol)` identifier |

This creates the order **RedStone → Reflector** automatically. For example, for
a verified BTC collateral token on Testnet, use `MultiFeed("BTC", 8)` for
RedStone and `Other("BTC")` for Reflector, after confirming both feeds exist.
This is a BTC example, not a tokenized-stock or other RWA configuration.

For RedStone's SEP-40 deployment, register its SEP-40 contract address and select
`Sep40(...)`. Both it and Reflector use the same typed client in
[`sep40.rs`](../contracts/oracle-adapter/src/sep40.rs), following
[SEP-0040](https://github.com/stellar/stellar-protocol/blob/master/ecosystem/sep-0040.md).
Use the provider's `assets()` method to discover the exact asset identifiers.
RedStone MultiFeed follows the official
[Stellar connector interface](https://github.com/redstone-finance/redstone-oracles-monorepo/blob/main/packages/stellar-connector/stellar/contracts/README.md).

The lower-level `set_price_sources` accepts at most one `RedStone(RedStoneFeed)`
and one `Reflector(Sep40Asset)` entry. It can configure just one supported source
or change the priority. It cannot select arbitrary provider names or contracts.

## Read and validate

Call `get_price_or_fail(asset)` on our oracle. Prices are normalized to the
configured target decimals. SEP-40 providers must use USD as their base currency;
this is the protocol's quote policy. RedStone MultiFeed must also be configured
with a USD-denominated feed and its verified precision.

Missing feeds, failed calls, nonpositive prices, conversion overflow, future
observations, and observations older than `staleness_threshold` cause fallback.
RedStone's millisecond timestamps are converted to seconds after checking that
they are not in the future. A recent write never refreshes an old observation.
If neither provider has usable data, `get_price` returns `None` and
`get_price_or_fail` rejects the valuation. Configured RWA feeds do not fall back
to manual prices.

Registering addresses does not create feeds. Both identifiers must refer to the
same asset and valuation basis; an underlying stock ticker is not automatically
the correct price for its tokenized wrapper. Verify coverage, units, freshness,
and the network before enabling an asset. Neither provider is guaranteed to
serve every RWA on Testnet. Select a freshness limit appropriate for the asset's
valuation cadence and the protocol's risk policy.

## Deployment compatibility

These configuration types replace the earlier Band/generic-source API. Deploy
a new oracle instance, initialize both addresses, configure each asset, and
verify prices. Then update the vault, pool, and liquidation engine oracle
addresses through their admin setters. Existing deployed WASM is unchanged;
regenerate client bindings from the new build before using these functions.

Tests use provider mocks. Live provider verification and deployment are separate
steps. Legacy local publishing methods remain for existing local workflows;
`set_rwa_feed` uses only RedStone and Reflector.
