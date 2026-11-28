# Mainnet candidate snapshot

Captured 2026-11-28 22:06 UTC. This is a **local candidate freeze for deployment preparation**, not an audit finding, deployment authorization, or evidence that the Chrome wallet can recover a live swap.

## Build identity

- Program: `catecash-solana-orderbook` 0.1.0, default features (the `local-validator` feature was not selected).
- Build inputs: `CATE_ADMIN_PUBKEY=2UxeCco8B2DxhQDYEG3EG3b38MVZ4RYZNv4HMSjr2oEA`; `CATE_ONLY_MINT=4kShvfhLCUbNHbiG1PoYyi5e318jrUBtj3HSxqtRpump`; no `CATE_ALLOWED_MINTS` or `CATE_USDC_MINT`.
- Tools: `solana-cli 4.0.1`, `cargo-build-sbf 4.0.0`, `platform-tools v1.53`, Rust 1.99.0 for host checks.
- Candidate binary: 191,288 bytes; SHA-256 `15c7744ca6cdd2ebb88148109d98aa7d7af4ec327f911a4b216fcd1e2b9e8479`. A fresh build with an isolated Cargo target directory produced identical bytes.

| Source input | SHA-256 |
| --- | --- |
| `Cargo.toml` | `f6136e6f622bce415a9f6ea867a13f65299e2bde2bbd2365851ec339adf1c9ed` |
| `Cargo.lock` | `1cd5a246dfb8800fd9527c13ab966a0af4925a2bcb2fc1e682165fdb77045ea9` |
| `src/lib.rs` | `44dd05ef1dfdb192dd7b84bcb60a78cbc2b497824a6c4c5a063114668c02554c` |
| `tests/fixtures/mainnet-4ksh-mint.bin` (public onchain mint data) | `228ace8ece5e360b1afb725531c1ea6a8152dad438792f2784307c347727237a` |

## Read-only chain and custody checks

- Solana Mainnet genesis: `5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d`.
- Catecash Mainnet gateway reported chain `catecash-mainnet`, genesis `050bf7476db81684aeb38337fc931bd8bc4480fde43fb0a14fef172f85c5c323`, height 15,413. This verifies the gateway response, not independently the entire Catecash chain.
- Exact target mint: Token-2022 owner, six decimals, supply `1000000000000000` base units, no mint or freeze authority; only metadata pointer and token metadata extensions with no update authority.
- Reserved program ID `6AgT9VcmLgLESMxqAGXyt82U8FMf68YmgBLSf5azsbZH` was absent on Mainnet.
- Local owner-only `0600` key files outside Git resolve to the reserved program ID and launch authority `2UxeCco8B2DxhQDYEG3EG3b38MVZ4RYZNv4HMSjr2oEA`. This does not establish an offline backup.
- Finalized balance of that authority: `3 SOL`.
- Current rent quote: 191,333-byte ProgramData `0.97262188 SOL`; approximate 191,325-byte upload buffer `0.97258124 SOL`. Together `1.94520312 SOL`, before the small Program/Registry/Asset accounts and transaction fees. Recheck immediately before sending anything.

The Mainnet profile remains `funded_tests_enabled: false` and has no deployed ProgramData address or deployed bytecode hash. No Mainnet transaction was sent for this snapshot.
