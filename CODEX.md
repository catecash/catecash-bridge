# Codex quick start: bridge prototype

## Start with Codex

Open this repository as the Codex workspace and ask Codex to read `AGENTS.md` (if present), `README.md`, and this guide. Tell it your operating system, target network, and whether you want a local preview or a hosted instance. Let it inspect the current branch, available tools, and configuration before it changes anything. Ask it to report the commands it ran and the observed result.

## Credentials

Give Codex **paths and variable names**, never secret values in a prompt. Put API keys, RPC cookies, OAuth credentials, wallet material, and SSH keys in ignored local files or restricted host secret storage. If a service needs a secret, mount a read-only file from outside the Docker build context. Keep server-side secrets out of Git, image layers, build arguments, and container environment variables. Client API keys embedded in browser or mobile builds can be extracted by users; use only keys intended for public clients. Public payout and receiving addresses are configuration, not private keys. Have Codex check tracked and staged files for secrets before any commit or push.

## Install and verify

Install Node.js 22 or 24 LTS, then run `npm ci`, `npm run compile`, and `npm test`.

## Configuration for this repository

The local Hardhat tests need no API key or external RPC. Never add signer keys or live RPC credentials to this repository.

## Launch and monitor

The prior committee-minted route is rejected for public liquidity pools. Its contracts are restricted to local Hardhat chain ID 31337. Read `docs/solana-swap-system-design.md` and `docs/solana-swap-implementation-steps.md` for the replacement design; there is no supported public instance to launch.

## Prompt to give Codex

> Install dependencies, run the local Hardhat checks, summarize the current Solana swap implementation step, and list what blocks a live devnet round trip.

Ask Codex to state the target repository, branch, network, and proposed changes before any push or hosted deployment. For production, have it follow the repository’s release runbook and verify the running instance after the change.
