# Developer onboarding: catecash-bridge

## Start here

This repository contains the cross-chain swap prototype. Start with [README](README.md) for the current behavior and operating instructions. Read any local `AGENTS.md`, `CONTRIBUTING.md`, `CODEX.md`, and security guidance before changing code. This workspace contains independent Git repositories; run Git commands inside this repository.

Install dependencies with `npm ci`; read the current [system design](docs/solana-swap-system-design.md) and [implementation steps](docs/solana-swap-implementation-steps.md).

## Shared development workflow

Follow the [Catecash development workflow](https://github.com/catecash/.github/blob/main/docs/DEVELOPMENT_WORKFLOW.md) for project item selection, solution and step planning, parallel work, verification, pushes, and status updates. Apply the repository-specific checks and release instructions below.

## Local verification

`npm test` and `npm run compile`

## Naming conventions

Use `camelCase` for JavaScript functions and variables, `PascalCase` for classes and React components, and `UPPER_SNAKE_CASE` for true constants. Match the directory's filename style. Use descriptive `*.test.mjs` names where that pattern exists. Keep network and wallet terms consistent with the current specification.

## Review and release

Keep the rejected wCATE route on local Hardhat only. Review refund timing, chain IDs, rate enforcement, and replay cases before proposing deployment.
