# Fixed-rate Catecash ↔ Catecoin swap

The former order-book and USDC proposal is superseded by the [current fixed-rate swap design](solana-swap-system-design.md). The only rate is **100 Solana Catecoin for 1 native Catecash CATE**, enforced as equal base-unit amounts because the two assets have six and eight decimals respectively. Users choose a swap size; makers do not set a price. The Solana escrow still uses a one-fill account and hash/time-lock settlement, but there is no price book or variable quote.

The approved future Mainnet mint is `4kShvfhLCUbNHbiG1PoYyi5e318jrUBtj3HSxqtRpump`. The existing Devnet program uses a valueless mock. Mainnet is not deployed, and CATE wallet funding remains disabled pending recovery integration and review.
