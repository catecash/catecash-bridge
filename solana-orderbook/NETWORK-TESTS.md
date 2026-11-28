> Fixed-rate rule: exactly 100 Catecoin per 1 Catecash. The active Devnet program rejects mismatched base-unit amounts; there is no price book. A wrong-rate Devnet post was rejected in RPC simulation on 2026-11-28, followed by a funded exact-rate claim.

> Active funded Devnet profile: `devnet-catecoin-twin`. Older USDC and multi-asset profiles are historical and disabled for new funded cases. Mainnet accepts no funded cases.

# Solana USDC network test cases

The Devnet profile uses Circle test USDC; the Mainnet profile names live USDC but disables funded tests. The separate Solana Testnet profile uses a dedicated six-decimal **mock token with no value**, because Circle's Solana test USDC is on Devnet, not Solana Testnet. Never display the Testnet token as Circle USDC. The nonsecret profiles are in [profiles](profiles/); funded wallet keys and order recovery records remain in owner-only local files outside the repository.

## Solana Testnet deployment

The Testnet genesis was checked against `https://api.testnet.solana.com`. The dedicated fee payer is `CZncppRrqiQnYjkKYzvpmJsHnJwy8B78buVFDEThjdrX`; the reserved program ID is `CiouR2E4fTiWvFcTAeCyLke8VQYapFU3VjUWbiEFTAuB`, and the mock mint address is `DiLK5ez8H7dRXVmeb3gXnmHVmVJZBAxvvWuEvPibuffS`. Their keypairs are owner-only under `~/.catecash/solana/testnet/`, outside this repository. **As of 2026-11-27, the fee payer has zero Testnet SOL, so neither mint nor program has been deployed.** The SBF program was built locally against that exact mock mint.

Fund only the Testnet fee payer with Testnet SOL from the [Solana Faucet](https://faucet.solana.com/). The Solana RPC `requestAirdrop` method is unavailable on Testnet. After funding, run from `solana-orderbook/`:

    ./scripts/deploy-testnet.sh

The script pins Testnet genesis and all three public keys, rebuilds with the mock mint, creates a six-decimal legacy SPL mint and a small source balance, deploys or resumes the program with an owner-only buffer, then checks the on-chain program hash and authority before enabling funded Testnet cases in `profiles/testnet.json`. It does not use Mainnet SOL or real USDC. A restart after a partial deployment uses the same keypairs and buffer. Run `node scripts/network-suite.mjs preflight testnet --wallet CZncppRrqiQnYjkKYzvpmJsHnJwy8B78buVFDEThjdrX` afterward; use a fresh owner-only record path for each funded case.

## Executable cases

| ID | Case | Expected result | Runner |
| --- | --- | --- | --- |
| N1 | Cluster identity | RPC genesis equals the pinned profile genesis | preflight |
| N2 | USDC mint | Exact mint exists, uses legacy SPL Token, and has six decimals | preflight |
| N3 | Program identity | Executable, loader, ProgramData address, upgrade authority, and deployed bytecode hash match the profile | preflight when configured |
| N4 | Funding account | Maker's source token account has the pinned mint and maker owner; report SOL and USDC balances | preflight with wallet and source |
| F1 | Funded post | Exact profile amount leaves maker and enters the order vault; order identity and deadlines are saved | claim, refund, cancel |
| F2 | Signed acceptance | Distinct taker signs and fixes its token account; a token account owned by the maker is rejected | claim/refund for acceptance; all modes for rejection |
| F3 | Matched-order failures | Duplicate accept, matched cancellation, wrong preimage, recipient diversion, and early refund fail without moving escrow | claim, refund |
| F4 | Secret claim | Exact amount reaches the recorded taker account, order becomes Claimed, vault closes | claim |
| F5 | Restart and cancel | First process stops after post; second process rejects unauthorized caller, diverted cancel, and claim before accept, then returns exact amount to maker; reused ID fails | cancel, run twice |
| F6 | Timed refund | Before deadline refund fails; after deadline exact amount returns to maker, order becomes Refunded, vault closes | refund, rerun after deadline |

The rejection cases use Solana RPC transaction simulation, which verifies the program error without charging fees or broadcasting deliberately failing transactions. Positive post, accept, claim, cancel, and eventual refund cases are real transactions that must be checked for finality.

The matched refund case currently on Devnet is order 8WN3PTRV9LeoEjuy249y1m2N9dfEQtEAxQPe92JPpSLC. Its earliest on-chain refund time is Unix 1795889033, or 2026-11-28 18:03:53 UTC. Its owner-only recovery record is ~/.catecash/solana/devnet/order-refund-1.json. The historical refund completed in transaction `3QChNY5gxEV4ekJjb6mLQPMmuBruwMEHCFCR7LoE91Zwgy1q5eH6PxLMtNDPoiLVVnkyFtcP7qSrT837SuPYBxCH`.

On 2026-11-27, a fresh Devnet claim check posted [order ByxrSW7NfCCutGCCnTA5iYBG56E4rdWX612hnSdQvcGn](https://explorer.solana.com/address/ByxrSW7NfCCutGCCnTA5iYBG56E4rdWX612hnSdQvcGn?cluster=devnet), [accepted](https://explorer.solana.com/tx/3vwQCZQf56wn6x57GgNkyP5jEXK62FJrrE13skb1Njo6JEiwYZcuVb6ZSdLB79seWDi3MWTNQgLKzfuddcqeh7Su?cluster=devnet) it with a second wallet, and [claimed](https://explorer.solana.com/tx/48bgsjEATRTDqpVsPhSn2mDS415KqQfM36rEJKfdt2mr9acrPz3Lv6fUYGwnhS6MsMVLGHy9i1C85G42RYcobqZu?cluster=devnet) exact 0.1 Circle test USDC to its fixed recipient. [Post](https://explorer.solana.com/tx/5FX18zk7fDyBvDXTmURtcDCeKrHKof8SUgs2xx4p7oSDVD3j3i9tZ7okqudQWmi4DQDFGELEW3pD2v34Rkv95kE5?cluster=devnet), accept, and claim were independently checked at finalized commitment. The runner rejected foreign-owned recipient, early refund, duplicate accept, matched cancel, wrong secret, and recipient diversion. The owner-only recovery record is `~/.catecash/solana/devnet/order-claim-20261127-recheck.json`.

## Running the suite

List cases and run read-only checks:

    node scripts/network-suite.mjs cases devnet-catecoin-twin
    node scripts/network-suite.mjs preflight devnet-catecoin-twin --wallet 3d6Ji4d27Nq8JQSFd3iH8TXKwe3zUcBPaQLhfNaRGkD5 --source 3ujQXjSZyJ9LfZXVXoeU8AYvVm5rkU4imsE8dxHX58dG
    node scripts/network-suite.mjs preflight mainnet

Run a funded Devnet case only with a new owner-only record path. Reuse that same path to resume after interruption. Cancel mode intentionally stops after posting on its first run; call it a second time to exercise restart and cancellation. Refund mode stops while the deadline is in the future, and a later run settles it.

    node scripts/network-suite.mjs funded devnet-catecoin-twin cancel --maker ~/.catecash/solana/devnet/cate-usdc-swap.json --source 3ujQXjSZyJ9LfZXVXoeU8AYvVm5rkU4imsE8dxHX58dG --record ~/.catecash/solana/devnet/catecoin-twin-cancel-next.json

To resume the existing refund after the deadline:

    node scripts/network-suite.mjs funded devnet refund --maker ~/.catecash/solana/devnet/cate-usdc-swap.json --source F7VCeAQFDhfUxM8jw6Xx5rStXpqSVbLmkHTawSbyRdPS --record ~/.catecash/solana/devnet/order-refund-1.json

The Mainnet preflight currently verifies cluster and mint but reports the program as pending. [mainnet.json](profiles/mainnet.json) records a reserved program ID and candidate authority, but has no deployed ProgramData or bytecode hash, and funded cases are disabled. Before a Mainnet funded run, the program build needs independent review, a separately compiled Mainnet mint, a verified deployment and profile, explicit authorization of the live test amount and addresses, and the runner's matching Mainnet program acknowledgement. Any future funded amount must be set and reviewed against the six-decimal Catecoin token.

## Cases still to add

| ID | Case | Reason pending |
| --- | --- | --- |
| F7 | Third-party surplus deposit and post-settlement recovery | Local program test exists; network client still needs a separate surplus mode |
| F8 | RPC outage after broadcast, restart, and reconciliation | Restart case and recoverable deployment buffer were exercised; a deliberate network fault test remains |
| F9 | CATE lock verification and cross-chain timing | Only local mock-USDC integration is complete |
| F10 | Chain reorganization and finality margins | Requires measured network observations and independent review |
