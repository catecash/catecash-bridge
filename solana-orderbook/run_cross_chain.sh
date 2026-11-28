#!/usr/bin/env bash
set -euo pipefail

orderbook_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
bridge_dir=$(cd "$orderbook_dir/.." && pwd)
miner_dir=$(cd "$bridge_dir/../catecash-gpu-miner" && pwd)
scratch=$(mktemp -d "${TMPDIR:-/tmp}/cate-cross-chain.XXXXXXXX")
chmod 700 "$scratch"
validator_pid=
record=${CATE_CROSS_RECORD:-"$HOME/.catecash/devnet/htlc-proof/cross-chain-$(date +%s)-$$.json"}
cookie="$miner_dir/local-node/rpc/.cookie"
cate_key="$HOME/.catecash/devnet/miner-key.json"
maker_key="$HOME/.catecash/devnet/htlc-proof/maker-key.json"

cleanup() {
  result=$?
  if [[ -n "$validator_pid" ]]; then
    kill "$validator_pid" 2>/dev/null || true
    wait "$validator_pid" 2>/dev/null || true
  fi
  if [[ $result -ne 0 ]]; then
    printf 'Cross-chain rehearsal stopped. Check CATE recovery record if present: %s\n' "$record" >&2
    if [[ -f "$scratch/validator.log" ]]; then tail -30 "$scratch/validator.log" >&2; fi
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT

umask 077
[[ -f "$cookie" && -f "$cate_key" ]] || { printf 'Local CATE cookie or test key is missing\n' >&2; exit 1; }
[[ ! -e "$record" ]] || { printf 'Recovery record already exists: %s\n' "$record" >&2; exit 1; }
if [[ ! -f "$maker_key" ]]; then
  python3 - "$maker_key" <<'PY'
import json, os, secrets, sys
path = sys.argv[1]
fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
with os.fdopen(fd, "w") as output:
    json.dump({"network": "CatecashDevnet", "secret_hex": secrets.token_hex(32)}, output)
    output.write("\n")
    output.flush()
    os.fsync(output.fileno())
PY
fi

CARGO_TARGET_DIR="$bridge_dir/../catecash-zebra/target" cargo +1.91.0 build \
  --manifest-path "$bridge_dir/proofs/cate-htlc/Cargo.toml" --offline --bin devnet_proof -q
solana-keygen new --silent --no-bip39-passphrase --outfile "$scratch/mint.json" >/dev/null
solana-keygen new --silent --no-bip39-passphrase --outfile "$scratch/program.json" >/dev/null
mint=$(solana-keygen pubkey "$scratch/mint.json")
program=$(solana-keygen pubkey "$scratch/program.json")
rpc_port=${CATE_CROSS_RPC_PORT:-18898}
rpc_url="http://127.0.0.1:$rpc_port"

printf 'Building local-only Solana program with a fresh mock mint\n'
CATE_USDC_MINT="$mint" cargo build-sbf \
  --manifest-path "$orderbook_dir/Cargo.toml" \
  --features local-validator --sbf-out-dir "$scratch/deploy" -q

solana-test-validator \
  --ledger "$scratch/ledger" --rpc-port "$rpc_port" \
  --faucet-port "$((rpc_port + 101))" --gossip-port "$((rpc_port + 102))" \
  --dynamic-port-range "$((rpc_port + 103))-$((rpc_port + 203))" \
  --bpf-program "$program" "$scratch/deploy/catecash_solana_orderbook.so" \
  --quiet >"$scratch/validator.log" 2>&1 &
validator_pid=$!

ready=0
for _ in {1..60}; do
  if solana -u "$rpc_url" cluster-version >/dev/null 2>&1; then ready=1; break; fi
  sleep 1
done
[[ $ready -eq 1 ]] || { printf 'Local Solana validator did not start\n' >&2; exit 1; }

printf 'Running cross-chain rehearsal; owner-only CATE recovery record: %s\n' "$record"
CATE_MAKER_KEY_FILE="$maker_key" CATE_USDC_MINT="$mint" cargo +1.99.0 run \
  --manifest-path "$orderbook_dir/Cargo.toml" --example cross_chain \
  --features local-validator --locked --quiet -- \
  "$rpc_url" "$scratch/mint.json" "$program" \
  "$bridge_dir/proofs/cate-htlc/run_devnet.py" "$cookie" "$cate_key" "$record" "$miner_dir"
