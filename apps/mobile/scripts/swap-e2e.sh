#!/usr/bin/env bash
# The Android app's swap wiring end to end, on the host (docs/ANDROID.md, "Swaps"): the app's own wallet
# service and page bridge (src-tauri/tests/swap_e2e.rs, feature `swap-e2e`) sell LTR for BTC with the demo
# maker, against a real bitcoind -regtest behind two Esplora shims and two regtest latarisd serving filters.
#
#   apps/mobile/scripts/swap-e2e.sh
#
# Needs the official Bitcoin Core release, verified and kept outside the repository, as scripts/swap-e2e.sh
# does: LTR_BITCOIND=<path to bitcoind> (default ~/Downloads/lataris-plans/tools/bitcoind). Both builds and the
# test run through scripts/heavy.sh, one at a time.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
cd "$ROOT"

: "${LTR_BITCOIND:=$HOME/Downloads/lataris-plans/tools/bitcoind}"
if [ ! -x "$LTR_BITCOIND" ]; then
  echo "swap-e2e: no bitcoind at $LTR_BITCOIND (set LTR_BITCOIND to a verified Bitcoin Core release)" >&2
  exit 2
fi
"$LTR_BITCOIND" --version | head -1
export LTR_BITCOIND
export LTR_LATARISD="$ROOT/target/debug/latarisd"

HEAVY_LABEL=mobile-swap-e2e-build scripts/heavy.sh cargo build --locked -p latarisd
cd apps/mobile/src-tauri
HEAVY_LABEL=mobile-swap-e2e "$ROOT/scripts/heavy.sh" cargo test --locked --features swap-e2e --test swap_e2e -- --ignored --test-threads=1 "$@"
