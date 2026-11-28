#!/usr/bin/env bash
# Deploy the isolated Solana Testnet mock-token escrow after funding the fee payer.
set -euo pipefail
umask 077

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
profile="$root/profiles/testnet.json"
keydir=${CATE_TESTNET_KEY_DIR:-"$HOME/.catecash/solana/testnet"}
payer="$keydir/payer.json"
program_key="$keydir/program.json"
mint_key="$keydir/mint.json"
buffer="$keydir/deploy-buffer.json"
rpc=https://api.testnet.solana.com
binary="$root/target/testnet-deploy/catecash_solana_orderbook.so"

for key in "$payer" "$program_key" "$mint_key"; do
  test -f "$key" || { echo "Missing owner-only keypair: $key" >&2; exit 1; }
done
profile_field() { node -e 'const p=require(process.argv[1]); console.log(p[process.argv[2]])' "$profile" "$1"; }
payer_pub=$(solana-keygen pubkey "$payer")
program_pub=$(solana-keygen pubkey "$program_key")
mint_pub=$(solana-keygen pubkey "$mint_key")
test "$payer_pub" = "$(profile_field upgrade_authority)"
test "$program_pub" = "$(profile_field program)"
test "$mint_pub" = "$(profile_field mint)"
test "$(solana genesis-hash --url "$rpc")" = "$(profile_field solana_genesis)"

echo "Building Testnet-only escrow against mock mint $mint_pub"
CATE_USDC_MINT="$mint_pub" cargo build-sbf --manifest-path "$root/Cargo.toml" \
  --sbf-out-dir "$root/target/testnet-deploy" -q
echo "Build SHA-256: $(shasum -a 256 "$binary" | awk '{print $1}')"
echo "Testnet fee payer: $payer_pub"
lamports=$(solana balance "$payer_pub" --lamports --url "$rpc" | awk '{print $1}')
echo "Testnet SOL balance: $lamports lamports"
if [[ "$lamports" == "0" ]]; then
  echo "Fund the Testnet fee payer with faucet SOL before deployment: $payer_pub" >&2
  exit 1
fi

if ! solana account "$mint_pub" --url "$rpc" >/dev/null 2>&1; then
  echo "Creating six-decimal mock token mint on Testnet"
  spl-token create-token --url "$rpc" --fee-payer "$payer" \
    --mint-authority "$payer_pub" --decimals 6 "$mint_key"
fi
source=$(spl-token address --url "$rpc" --owner "$payer_pub" --token "$mint_pub")
if ! solana account "$source" --url "$rpc" >/dev/null 2>&1; then
  spl-token create-account --url "$rpc" --fee-payer "$payer" --owner "$payer_pub" "$mint_pub"
fi
balance=$(spl-token balance --url "$rpc" --owner "$payer_pub" "$mint_pub")
if [[ "$balance" == "0" || "$balance" == "0.0" ]]; then
  spl-token mint --url "$rpc" --fee-payer "$payer" --mint-authority "$payer" "$mint_pub" 1 "$source"
fi

if ! solana account "$program_pub" --url "$rpc" >/dev/null 2>&1; then
  if [[ ! -f "$buffer" ]]; then
    solana-keygen new --silent --no-bip39-passphrase --outfile "$buffer" >/dev/null
    chmod 600 "$buffer"
  fi
  solana program deploy --url "$rpc" --use-rpc --commitment finalized \
    --fee-payer "$payer" --keypair "$payer" --upgrade-authority "$payer" \
    --program-id "$program_key" --buffer "$buffer" "$binary"
fi

node "$root/scripts/network-suite.mjs" record-testnet testnet --binary "$binary"
node "$root/scripts/network-suite.mjs" preflight testnet --wallet "$payer_pub" --source "$source"
echo "Testnet mock-token source account: $source"
echo "Deployment verified. Funded test cases can now use a new owner-only record per case."
