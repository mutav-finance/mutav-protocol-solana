# Forced dependency versions

This page lists every entry in the `overrides` field of a `package.json` in this repository. An override forces a version that a parent package does not ask for, so it goes stale without warning: each row says when to remove it.

`package.json` cannot hold comments, so this page is their record. Add a row in the same PR as a new override, and delete the row with it.

Accepted advisories that no override can clear are rows in [Known issues](audit-package/known-issues.md) (for example DA-1), ignored by ID in [`deps-audit.yml`](../../.github/workflows/deps-audit.yml).

| File | Package | Forced range | Advisories it clears | Parent that pins the old version | Remove when | Check |
|---|---|---|---|---|---|---|
| `app/package.json` | `jayson` | `^5.1.0` (major jump from 4.3.0) | Through `uuid` 8.3.2: [GHSA-w5hq-g745-h8pq](https://github.com/advisories/GHSA-w5hq-g745-h8pq). Through `stream-json` 1.9.1: [GHSA-hqr4-qq8f-hg3x](https://github.com/advisories/GHSA-hqr4-qq8f-hg3x), [GHSA-mjw6-4jj6-33hc](https://github.com/advisories/GHSA-mjw6-4jj6-33hc), [GHSA-528h-pc64-c93x](https://github.com/advisories/GHSA-528h-pc64-c93x). All moderate. 5.1.0 drops both packages. | `@solana/web3.js` 1.99.0 requires `jayson` `^4.3.0`; it imports only `jayson/lib/client/browser`, whose API is unchanged in 5.x | `@solana/web3.js` 1.x requires `jayson` `^5`, or the app no longer depends on `@solana/web3.js` 1.x (today it comes in directly and through `@sqds/multisig`) | `cd app && bun pm why jayson` |

The root `package.json` has no overrides.
