# Solana Mainnet token-only swap staged test

**Status (2026-11-29 UTC): deployed on Solana Mainnet for an isolated, bounded test; the only registered mint is now disabled for new posts and accepts.** The program is publicly callable, but the registry currently blocks new orders. When enabled, it accepts only the exact Token-2022 mint `4kShvfhLCUbNHbiG1PoYyi5e318jrUBtj3HSxqtRpump` and enforces exactly 100 Catecoin per 1 Catecash at post and acceptance. Equal base-unit amounts are required; no price book or variable quote exists. There is no USDC listing or fallback in this build. A real cross-chain CATE lock, claim, and refund has **not** passed on Mainnet.

The [pre-deployment candidate snapshot](MAINNET-CANDIDATE-SNAPSHOT.md) records source and binary hashes, chain identities, custody checks, and rent at that time. The same binary was deployed after those checks. The snapshot is not an independent security review.

| Item | Candidate value |
| --- | --- |
| Cluster genesis | `5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d` |
| Only trading mint | `4kShvfhLCUbNHbiG1PoYyi5e318jrUBtj3HSxqtRpump` |
| Token program | `TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb` |
| Deployed program ID | `6AgT9VcmLgLESMxqAGXyt82U8FMf68YmgBLSf5azsbZH` |
| ProgramData | `xHfJ8xHwb1PSQt13ytUrp1EMBCjCu6CKX9Xn8e7MzxB` |
| Upgrade authority | `2UxeCco8B2DxhQDYEG3EG3b38MVZ4RYZNv4HMSjr2oEA` (still active) |
| Deployed binary | 191,288 bytes, SHA-256 `15c7744ca6cdd2ebb88148109d98aa7d7af4ec327f911a4b216fcd1e2b9e8479`; byte-for-byte match with `target/mainnet-catecoin-fixed/catecash_solana_orderbook.so` |

The [deployment transaction](https://explorer.solana.com/tx/24PEhbpZCMmpJK392o2bw12zCvU8xEUhDWydUZEaquL412XB7sjjsbydbFA2FYoF22SA95yvs27rQBwYxMTJXm6u) finalized. Two direct public-RPC upload attempts had failed at data writes; the CLI's normal transaction path completed with the same recoverable buffer. The buffer was consumed and its rent returned. The registry was [initialized](https://explorer.solana.com/tx/KNYcMEvpPiWPNxKF9zAVBUYZ4NNheKUr4bVX3zwk2kLRF2y7sjQNc8HRqUcxkeUwPbTNPnX9rfdHXHSPxWNTjDo), and [only the target mint was registered](https://explorer.solana.com/tx/5qmRd6Do618MmSffUJqk46zp3N3B2vqwLowCTXVeZv5syx8rSLciipnv1um81PeCDK1F6hZTsMbyyoSKB1rEd99D) as enabled fungible Token-2022. The independent program dump matched the candidate binary byte for byte.

The bounded Mainnet Solana escrow claim [posted](https://explorer.solana.com/tx/5pbAkktFzt2z296GnLwmWFtrxa9QgM8dVyVdQ5xbfuCjG9dVPLXJxP3QK4cB5o5Pczo2AaizzAYQGv5imv4bJwC6), was [accepted](https://explorer.solana.com/tx/4HSkaUyPhjDZ8YUroCu9CCv9VuMHaP6RKNnxm8XWmMJ1AwHT1MmP4qWcYfPw5ybvVc92iPo77GQrBBEhi6JUzQkW), and [claimed](https://explorer.solana.com/tx/2ZaCbv1wyEVHfMTmgvpz9bn4eo6bVe4uM3VbjUBvXkv8SEWwtPEH7zBn1sivaqYRj3q9FL1iRiUaH5LNVkZSKDnA) for exactly 1,000 token base units (0.001 Catecoin) to a token account owned by the separate taker. The open-order cancellation [posted](https://explorer.solana.com/tx/2L9mKQuxyM4nfqunywFeGRnntYvqVe9Caov3aVHS96axAxo6Gc1qD5ZdWcuUx9j1jCBUSHLxPCbkk4vYMwv9KjdA) and [returned the same 1,000 units](https://explorer.solana.com/tx/gyfFPzZYWB7octdr1Gn4dMpbFPTpV4z5wGkFWL2GwpD96tp5bDHtTzkB93pidCfzcyg1KeWTCFC5DwCJtSmJbTK). Wrong rate, foreign recipient, duplicate acceptance, matched cancellation, wrong secret, diversion, and early refund were rejected in RPC simulations. The public RPC twice returned `BlockhashNotFound` during the test; rerunning the saved records completed without duplicate orders. The maker account ended at 104.999 Catecoin, the taker token account at 0.001 Catecoin, and the separately funded taker SOL account at 0.035 SOL. No timed Mainnet refund or CATE-side swap was exercised.

After the smoke tests, the admin [disabled the only asset](https://explorer.solana.com/tx/vok1QBi9uhiGEHzv3WwGeaErCgr4uxLM5F2gq2xbBTKwS99t3GF9XgiNWWiZW5R2gpDAGAm67pEe5BZjEGkm61d). A finalized read confirmed `enabled=false`. This blocks new posts and accepts but does not block settlement of any preexisting order. The local Mainnet profile also has `funded_tests_enabled: false`.

The separate Catecash taker address `CaCsY2udJBZ9AxRmypDmQeRNvP5uFgBRRxC` received an ordinary confirmed 2 CATE UTXO; the maker address is `CaYMq1mqeeAFgnbvCR6oUvDWXUk7FM4niu5`. The Mainnet gateway reported the expected genesis and recognized both addresses. The browser wallet engine signed a normal 1 CATE transfer from the taker key **offline only**, with a 10,000-catemoto fee and change back to the taker. A new [offline Mainnet HTLC proof](../proofs/cate-htlc/src/bin/mainnet_proof.rs) produced and signature-validated a 0.01 CATE lock, maker claim, and taker refund transaction against that UTXO without broadcasting. This does not establish safe CATE transaction broadcast, lock confirmation, crash recovery, or a completed cross-chain swap. The 2 CATE remain in the taker wallet; do not fund a live HTLC from this proof alone.

The candidate was rebuilt after the fixed-rate rule with `CATE_ADMIN_PUBKEY` equal to the authority above and `CATE_ONLY_MINT` equal to the exact trading mint. The onchain mint has six decimals, no mint or freeze authority, and only metadata pointer and token metadata extensions. An immutable Devnet mock with the same supply, decimals, Token-2022 owner, and extension types passed funded claim and cancellation cases on program `Ezb8BCcJm2daque4ZvJbfqzKeFT8V4br7YYSRooToG4k`. Early refund, wrong secret, duplicate accept, recipient diversion and unauthorized recipient were rejected. A full timed refund on this new Devnet deployment remains pending its six-hour onchain deadline.

The keypairs and test recovery records remain in owner-only local storage outside Git. The user reports manually copying the original program and authority keys to two USB drives; their contents were not independently verified. The new demo account keys have no offline backup. The CATE lock, signing, refund recovery, chain outage, and cross-chain timing paths still need end-to-end validation and independent security review before a 1 CATE swap or public use. The browser wallet currently verifies accepted Devnet orders but does not fund CATE locks. The old USDC-only Devnet program may still contain historical escrow and must remain available for its existing claims/refunds.

The isolated Mainnet deployment and bounded Solana-only test proceeded at the user's direction before the CATE recovery flow and independent review were complete. To make "never changing" a verifiable guarantee, revoke the Mainnet program's upgrade authority **after** the final review and end-to-end checks, before enabling public swaps. Until that irreversible step, an upgrade authority can change program logic even though this build has no rate-setting instruction. `node scripts/network-suite.mjs preflight mainnet` now verifies the finalized loader, authority, and bytecode hash.

The fixed-rate Devnet upgrade finalized with loader-padded SHA-256 `0e79c84c5ada2d643b84b0ca4ecc2c8235c1b51a8d4ffa49434cf87e930b356a`. A funded claim at equal base-unit amounts passed on program `Ezb8BCcJm2daque4ZvJbfqzKeFT8V4br7YYSRooToG4k`; local-validator and Devnet simulations with mismatched amounts failed before escrow creation.

## Mainnet deployment plan and remaining release gates

### 1. Finish the release gates

- Complete Catecash wallet signing for the lock, claim, and refund, with recovery data saved before broadcast. Exercise browser restart, delayed confirmations, gateway/indexer outage, and both refund outcomes with measured deadline margins. The current extension only verifies accepted Devnet swaps and cannot fund a CATE lock.
- Obtain an independent review of the Solana program, CATE HTLC transaction builder, wallet recovery, and fixed-rate/deadline rules. Resolve findings and freeze a source revision. The existing candidate hash is provisional until that review.
- Verify the final Catecash Mainnet genesis and address parameters, custody of the reserved program and authority keys, and an offline backup of the authority. Keep key material in owner-only storage outside Git and all container build contexts.

### 2. Freeze the candidate and funding

- Rebuild from the reviewed revision with `CATE_ADMIN_PUBKEY=2UxeCco8B2DxhQDYEG3EG3b38MVZ4RYZNv4HMSjr2oEA` and `CATE_ONLY_MINT=4kShvfhLCUbNHbiG1PoYyi5e318jrUBtj3HSxqtRpump`; compare the binary hash with the reviewed artifact. Confirm the SBF build has no `local-validator` feature.
- Read finalized Mainnet RPC state immediately before deployment: genesis, exact mint owner/decimals/extensions/authorities, unused reserved program ID, authority balance, rent, and recent fee conditions. Stop if any differ from the reviewed record.
- At the 2026-11-28 Mainnet RPC rent quote, 191,333 bytes of ProgramData need `0.97262188 SOL` and a roughly 191,325-byte upload buffer needs `0.97258124 SOL`. With the small Program, Registry, and Asset accounts, the estimated peak is about `1.948 SOL` plus fees. The launch authority had `3 SOL` at this check. Recalculate for the final binary and keep headroom; reconcile and close any recoverable upload buffer after deployment.

### 3. Deploy the program, then verify it

- Use the reserved program keypair and launch authority from restricted local storage; set an explicit Mainnet URL, fee payer, program ID, and recoverable buffer. Record transaction signatures and buffer address in owner-only deployment records. No hosted service receives these keys.
- At finalized commitment, independently verify Program/ProgramData ownership, program ID, upgrade authority, bytecode (including any loader padding), and the exact mint-bound fixed-rate behavior. Initialize the registry and register **only** the target Token-2022 mint as fungible. Confirm all other mints and unequal amount pairs fail in simulation.
- Run a tightly bounded Mainnet escrow smoke test only after review, using a controlled source token account and separate recipient. Check post, acceptance, exact claim, cancellation, and the timed refund/recovery path. Do not advertise or enable public swaps during this stage.

### 4. Make the rate permanent, then open access

- After all deployment and smoke checks pass, remove the program upgrade authority with Solana's `set-upgrade-authority --final` operation. Verify finalized `Authority: none` and bytecode hash from RPC. This is irreversible: an immutable program cannot be upgraded or closed. Do not execute this step until the reviewed build and recovery behavior are final.
- Pin the finalized program ID, hash, mint, and fixed rate in the wallet and public documentation. Enable the Mainnet swap UI only after its CATE signing/recovery flow and monitoring work, with a small initial exposure limit and a rollback plan for the UI. Contract immutability means any later contract correction requires a **new program ID** and a new user migration.

Solana's [deployment guide](https://solana.com/docs/programs/deploying) documents program deployment and the irreversible `--final` authority removal. The [program deployment reference](https://solana.com/docs/core/programs/program-deployment) describes upgradeable ProgramData and temporary buffers.
