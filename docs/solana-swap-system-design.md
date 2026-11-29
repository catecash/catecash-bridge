# Fixed-rate Catecash ↔ Catecoin swap

**Current design (2026-11-28): 1 native Catecash CATE swaps for exactly 100 units of Solana Catecoin.** The Solana Mainnet mint is `4kShvfhLCUbNHbiG1PoYyi5e318jrUBtj3HSxqtRpump`. No USDC, price book, maker-set price, auction, AMM, or variable quote is part of this swap. The Devnet mint `2HRmb6QN45SNNG3uxfqSSZS9cHQNu9iLyUUvTMpazm3t` is a valueless mock. Mainnet is not deployed.

Catecash has eight decimals and the approved Catecoin mint has six. The fixed 100:1 display ratio is therefore **equal integer base-unit amounts** on both chains. For example, 1 CATE (100,000,000 atoms) matches 100 Catecoin (100,000,000 token base units). The Solana program rejects new deposits with unequal amounts or a different mint. Its acceptance path also rejects older open deposits with unequal amounts. Existing matched or canceled deposits retain their claim/refund/recovery paths. There is no price field to edit and no admin instruction to change the ratio. A different ratio would require a new reviewed program release and explicit user approval.

## Components and custody

| Component | Responsibility |
| --- | --- |
| Catecash Zebra nodes | Validate transparent P2SH hash/time-lock transactions; they have no Solana or swap authority. |
| Catecash Chrome wallet | Hold the user's CATE key, verify finalized Solana escrow and exact fixed amount, sign the CATE lock and recovery transactions locally, and persist recovery data before broadcast. CATE funding is currently disabled while signing and recovery integration is unfinished. |
| User's Solana wallet | Sign Catecoin escrow posting or acceptance. Its seed is never imported into the Catecash extension. |
| Solana swap program | Hold the exact Catecoin amount in a PDA vault and enforce mint, fixed ratio, one taker, secret claim, cancellation, and later refund. It has no admin payout instruction. |
| Optional indexer/UI | Display available funded swaps and chain status. It cannot set a price, choose a recipient, claim escrow, or replace direct chain verification. Run it as a container. |

## One whole swap

1. A maker funds a Solana escrow with the exact approved Catecoin mint and the fixed amount. The maker commits to a fresh secret hash, CATE claim key, chain identity, and deadlines. The amount is the swap size, not a price offer.
2. A taker accepts one entire escrow with a Solana signature, fixing its Catecoin recipient and CATE refund key. The wallet independently verifies finalized escrow, mint, equal base-unit amounts, recipient, hash, genesis, and remaining deadlines.
3. The taker locally signs a transparent CATE P2SH lock for the same number of base units. It stores the script, outpoint, refund transaction data, and deadlines before broadcast. The maker checks the confirmed lock before claiming CATE.
4. The maker claims CATE using the secret. The taker observes that public secret and claims the Catecoin escrow to the recipient fixed on Solana.
5. If the maker does not claim CATE, the taker refunds CATE after its lock time. The maker can refund unclaimed Catecoin only after the later Solana deadline. Both paths are single use.

The Solana deadline must leave a measured margin after the CATE deadline for confirmation, finality, observation, and retries. A party must be able to recover after browser restart or an indexer outage. The fee for each chain is separate from the fixed swap amount and must be shown before signing. No party should rely on a server's statement that the other chain has settled.

## Release gates

Complete the CATE wallet signing and recovery path, test exact amount and both refund outcomes end to end, test outages and delayed confirmation, and obtain independent review of the program, CATE script builder, and deadline policy. Verify the exact Mainnet mint, program hash, custody, and upgrade authority before any Mainnet deployment. The current Devnet program proves the Solana escrow path; it is not a public live cross-chain swap.
