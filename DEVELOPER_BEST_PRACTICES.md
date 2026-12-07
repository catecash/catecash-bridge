# Developer best practices: catecash-bridge

Read [Catecash developer best practices](https://github.com/catecash/.github/blob/main/docs/DEVELOPER_BEST_PRACTICES.md) first. Ask the coding agent for the full task list, review and split vague tasks into atomic leaves, and execute the approved dependency tree. For any build or test, instruct the agent to start it without active monitoring. The developer will prompt a result check; that check reports only passed, failed, or still running and triggers no follow-up action.

## Project checks

`npm test` and `npm run compile`

## Review and release

Keep the rejected wCATE route on local Hardhat only. Review refund timing, chain IDs, rate enforcement, and replay cases before proposing deployment.

## Naming

Use `camelCase` for JavaScript functions and variables, `PascalCase` for classes and React components, and `UPPER_SNAKE_CASE` for true constants. Match the directory's filename style. Use descriptive `*.test.mjs` names where that pattern exists. Keep network and wallet terms consistent with the current specification.

Use the shared [repository naming conventions](https://github.com/catecash/.github/blob/main/docs/REPOSITORY_NAMING.md). The shared naming document will be expanded as new conventions are defined. Read local `AGENTS.md` and `CONTRIBUTING.md` when present before editing.
