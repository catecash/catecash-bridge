#!/usr/bin/env bash
set -euo pipefail

orderbook_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
scratch=$(mktemp -d "${TMPDIR:-/tmp}/cate-orderbook.XXXXXXXX")
chmod 700 "$scratch"
validator_pid=

cleanup() {
  result=$?
  if [[ -n "$validator_pid" ]]; then
    kill "$validator_pid" 2>/dev/null || true
    wait "$validator_pid" 2>/dev/null || true
  fi
  if [[ $result -ne 0 && -f "$scratch/validator.log" ]]; then
    tail -40 "$scratch/validator.log" >&2
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT

umask 077
solana-keygen new --silent --no-bip39-passphrase --outfile "$scratch/mint.json" >/dev/null
solana-keygen new --silent --no-bip39-passphrase --outfile "$scratch/program.json" >/dev/null
mint=$(solana-keygen pubkey "$scratch/mint.json")
program=$(solana-keygen pubkey "$scratch/program.json")
rpc_port=${CATE_LOCAL_RPC_PORT:-18899}
rpc_url="http://127.0.0.1:$rpc_port"
token_kind=${CATE_LOCAL_TOKEN_PROGRAM:-legacy}
if [[ "$token_kind" != legacy && "$token_kind" != token2022 ]]; then
  printf 'CATE_LOCAL_TOKEN_PROGRAM must be legacy or token2022\n' >&2
  exit 1
fi
allowed_mints="$mint@$token_kind"
if [[ -n "${CATE_LOCAL_EXTRA_MINT:-}" ]]; then
  allowed_mints+=",$CATE_LOCAL_EXTRA_MINT"
fi
build_env=("CATE_ALLOWED_MINTS=$allowed_mints")
run_env=("CATE_ALLOWED_MINTS=$allowed_mints" "CATE_LOCAL_TOKEN_PROGRAM=$token_kind")
if [[ "${CATE_LOCAL_ADMIN_MODE:-0}" == 1 ]]; then
  solana-keygen new --silent --no-bip39-passphrase --outfile "$scratch/admin.json" >/dev/null
  admin=$(solana-keygen pubkey "$scratch/admin.json")
  build_env+=("CATE_ADMIN_PUBKEY=$admin" "CATE_ONLY_MINT=$mint")
  run_env+=("CATE_ADMIN_PUBKEY=$admin" "CATE_LOCAL_ADMIN_KEY=$scratch/admin.json")
fi
if [[ -n "${CATE_LOCAL_NFT_MODE:-}" ]]; then
  run_env+=("CATE_LOCAL_NFT_MODE=$CATE_LOCAL_NFT_MODE")
fi

printf 'Building isolated SBF program for %s mock mint %s\n' "$token_kind" "$mint"
env "${build_env[@]}" cargo build-sbf \
  --manifest-path "$orderbook_dir/Cargo.toml" \
  --features local-validator \
  --sbf-out-dir "$scratch/deploy" -q

solana-test-validator \
  --ledger "$scratch/ledger" \
  --rpc-port "$rpc_port" \
  --faucet-port "$((rpc_port + 101))" \
  --gossip-port "$((rpc_port + 102))" \
  --dynamic-port-range "$((rpc_port + 103))-$((rpc_port + 203))" \
  --bpf-program "$program" "$scratch/deploy/catecash_solana_orderbook.so" \
  --quiet >"$scratch/validator.log" 2>&1 &
validator_pid=$!

ready=0
for _ in {1..60}; do
  if solana -u "$rpc_url" cluster-version >/dev/null 2>&1; then
    ready=1
    break
  fi
  sleep 1
done
if [[ $ready -ne 1 ]]; then
  printf 'Local validator did not start on %s\n' "$rpc_url" >&2
  exit 1
fi

printf 'Running RPC client against %s\n' "$rpc_url"
env "${run_env[@]}" cargo +1.99.0 run \
  --manifest-path "$orderbook_dir/Cargo.toml" \
  --example local_validator \
  --features local-validator \
  --locked --quiet -- \
  "$rpc_url" "$scratch/mint.json" "$program"
