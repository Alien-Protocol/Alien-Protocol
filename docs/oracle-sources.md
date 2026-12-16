# Configurable oracle providers

The adapter has no provider-name allowlist or built-in provider addresses. Admins
register up to **four active providers** and configure a feed for each collateral
asset. Supported interfaces are `ProviderFeed::Sep40(Sep40Asset)` and
`ProviderFeed::MultiFeed(String, u32)` (the RedStone MultiFeed wire format).
A provider using a different ABI, including native Pyth, needs a compatible wrapper
or an additional reader; registering its address alone does not translate its ABI.

## Register and remove providers

Initialize with an empty `providers` map, then call `set_provider(name, address)`
once per provider in the desired priority order. Names are arbitrary Symbols.
`get_providers()` returns the name/address map; `get_provider_order()` returns the
actual read priority. Maps do not preserve insertion order: if initialization
supplies a nonempty map, its canonical map iteration order sets the initial priority.
Use an empty map and sequential additions when priority matters.

`set_provider` adds a name at the end or replaces its address without changing its
position. A fifth active name and the adapter's own address are rejected.
`remove_provider(name)` removes it from the registry and priority list, freeing a
slot. Removing an unknown name returns `ProviderNotFound`. All mutations require
the stored admin's authorization and emit events.

Existing asset mappings for removed names remain stored but are skipped, including
for display prices. Re-adding the same name puts it last and reactivates those
mappings against its new address. Replace affected asset configurations if the
new contract uses different feed identifiers or units.

## Configure asset feeds

Call `set_price_sources(caller, asset, target_decimals, sources)`, with one to four
entries of this shape:

```rust
PriceSource {
    provider: Symbol::new(&env, "myoracle"),
    feed: ProviderFeed::Sep40(Sep40Asset::Other(Symbol::new(&env, "USDY"))),
}
```

Each name must already be registered and may appear only once per asset.
`target_decimals` must match the vault's `oracle_price_decimals` (maximum 18).
Use `Sep40Asset::Stellar(address)` or `Other(symbol)` as required by the provider.
For MultiFeed, supply the feed string and its verified precision.

Feeds are tried in **provider registration order**, regardless of the ordering of
the asset's source vector. The first usable fresh quote wins. Unconfigured feeds
are skipped; missing feeds, failed calls, nonpositive prices, scaling overflow,
future timestamps, and stale observations fall through to the next provider.
All providers use the global `staleness_threshold`.

SEP-40 providers must report `Other("USD")` from `base()`. Their `decimals()` is
read automatically and prices are normalized. MultiFeed quotes must also be USD
and use their configured decimals; millisecond timestamps are validated and
converted to seconds. A recent write does not refresh an old observation.

If all sources fail, `get_price` returns `None` and `get_price_or_fail` rejects the
valuation. Configured assets never fall back to manual prices, even after all
providers are removed. `get_display_price` returns the latest valid observation
among active configured providers, including stale observations, for display only.
Registering a provider does not create feeds or establish collateral eligibility.

## Upgrades and deployment compatibility

The admin can call `upgrade(wasm_hash)` after uploading the new WASM to the same
network. It uses Soroban's `update_current_contract_wasm`, preserving the contract
address and storage. The upgrade emits `Upgraded`. The new implementation must
preserve storage layouts or implement explicit migration; the constructor and
`initialize` are not rerun. Test state compatibility before upgrading.

This revision replaces the old provider-specific `PriceSource` enum with a struct,
renames `RedStoneFeed` to `ProviderFeed`, and removes `set_rwa_feed`. It is an ABI
and source-configuration storage change. Regenerate client bindings for this build.
The previous oracle implementation had no upgrade method: deploy this revision
as a new instance, configure it, and repoint protocol consumers through their
admin setters. Subsequent compatible upgrades can retain this new address.

Build and test (the upgrade test uses the built WASM):

```sh
cargo build --manifest-path contracts/Cargo.toml -p oracle-adapter --target wasm32v1-none --release
cargo test --manifest-path contracts/Cargo.toml -p oracle-adapter
```
