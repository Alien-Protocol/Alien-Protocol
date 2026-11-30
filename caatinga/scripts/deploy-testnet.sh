#!/usr/bin/env bash
set -euo pipefail

identity="${1:?Usage: caatinga/scripts/deploy-testnet.sh <stellar-identity> <expected-public-address>}"
expected_address="${2:?Usage: caatinga/scripts/deploy-testnet.sh <stellar-identity> <expected-public-address>}"
root_dir="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root_dir"

if [[ ! "$expected_address" =~ ^G[A-Z2-7]{55}$ ]]; then
  echo "Expected address must be a Stellar G address" >&2
  exit 1
fi

actual_address="$(stellar keys address "$identity")"
if [[ "$actual_address" != "$expected_address" ]]; then
  echo "The identity does not match the expected admin address" >&2
  exit 1
fi

npm ci --prefix "$root_dir/caatinga" --ignore-scripts --no-audit --no-fund
npm run --prefix "$root_dir/caatinga" contracts:doctor -- --source "$identity"
npm run --prefix "$root_dir/caatinga" contracts:build
npm run --prefix "$root_dir/caatinga" contracts:deploy -- --source "$identity" --if-changed --no-generate
npm run --prefix "$root_dir/caatinga" contracts:smoke -- --source "$identity"
npm run --prefix "$root_dir/caatinga" contracts:generate
npm run --prefix "$root_dir/caatinga" contracts:status
node caatinga/scripts/write-deployment-record.mjs "$expected_address"
