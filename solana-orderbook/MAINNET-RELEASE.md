# Solana Mainnet token-only swap preparation

**Status (2026-11-28): fixed-rate candidate build prepared. No Mainnet deployment or funded swap has occurred.** The Mainnet candidate accepts only the exact Token-2022 mint `4kShvfhLCUbNHbiG1PoYyi5e318jrUBtj3HSxqtRpump` for new orders. The program enforces exactly 100 Catecoin per 1 Catecash at post and acceptance. Equal base-unit amounts are required; no price book or variable quote exists. There is no USDC listing or fallback in this build. The program keeps its legacy order data layout so previously created Devnet orders can still settle.

Step 2 of the deployment plan has a [reproducible local candidate snapshot](MAINNET-CANDIDATE-SNAPSHOT.md). It records source and binary hashes, chain identities, custody checks, current rent, and the still-unused program ID. It does not establish that an independent review was performed.

| Item | Candidate value |
| --- | --- |
| Cluster genesis | `5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d` |
| Only trading mint | `4kShvfhLCUbNHbiG1PoYyi5e318jrUBtj3HSxqtRpump` |
| Token program | `TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb` |
| Reserved program ID | `6AgT9VcmLgLESMxqAGXyt82U8FMf68YmgBLSf5azsbZH` (not deployed) |
| Candidate authority | `2UxeCco8B2DxhQDYEG3EG3b38MVZ4RYZNv4HMSjr2oEA` |
| Candidate binary | `target/mainnet-catecoin-fixed/catecash_solana_orderbook.so`, 191,288 bytes, SHA-256 `15c7744ca6cdd2ebb88148109d98aa7d7af4ec327f911a4b216fcd1e2b9e8479` |

The candidate was rebuilt after the fixed-rate rule with `CATE_ADMIN_PUBKEY` equal to the authority above and `CATE_ONLY_MINT` equal to the exact trading mint. The onchain mint has six decimals, no mint or freeze authority, and only metadata pointer and token metadata extensions. An immutable Devnet mock with the same supply, decimals, Token-2022 owner, and extension types passed funded claim and cancellation cases on program `Ezb8BCcJm2daque4ZvJbfqzKeFT8V4br7YYSRooToG4k`. Early refund, wrong secret, duplicate accept, recipient diversion and unauthorized recipient were rejected. A full timed refund on this new Devnet deployment remains pending its six-hour onchain deadline.

The candidate keypairs remain in owner-only local storage outside Git. The authority has no verified offline backup or final governance arrangement. The CATE lock, signing, refund recovery, chain outage, and cross-chain timing paths still need end-to-end validation and independent security review before using live funds. The browser wallet currently verifies accepted Devnet orders but does not fund CATE locks. The old USDC-only Devnet program may still contain historical escrow and must remain available for its existing claims/refunds; it is not the new token-only deployment.

Before any Mainnet deployment, verify custody and backups, complete the CATE ↔ Solana recovery flow, review the program and wallet independently, rebuild and compare the candidate hash, recalculate rent and fees, and recheck the exact Mainnet mint and genesis from finalized RPC. After deployment, independently verify loader, authority, data hash, and mint-bound behavior before enabling any funded Mainnet case. To make "never changing" a verifiable guarantee, revoke the Mainnet program's upgrade authority **after** the final audit and deployment checks, before enabling public swaps. Until that irreversible step, an upgrade authority can change program logic even though this build has no rate-setting instruction. `node scripts/network-suite.mjs preflight mainnet` performs read-only checks and will report the program as pending.

The fixed-rate Devnet upgrade finalized with loader-padded SHA-256 `0e79c84c5ada2d643b84b0ca4ecc2c8235c1b51a8d4ffa49434cf87e930b356a`. A funded claim at equal base-unit amounts passed on program `Ezb8BCcJm2daque4ZvJbfqzKeFT8V4br7YYSRooToG4k`; local-validator and Devnet simulations with mismatched amounts failed before escrow creation.

## Mainnet deployment plan (not executed)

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
