# @mutav-finance/mutav-protocol-solana

TypeScript client for the MUTAV reserve program on Solana, for `@solana/kit` 8.

It **composes** instructions and **reads** accounts. It holds no keys and never signs: the caller signs (mutav-app's KMS-backed operator actions, admins' wallets through Squads proposals, investors' wallets). CI fails on any secret-key or signing API in `src/` (`scripts/check-no-keys.sh`).

## Contents

| Module | What |
|---|---|
| `generated/` | Codama output from the Anchor IDL: instruction builders, account decoders, events, errors, PDAs with IDL seeds. Do not edit; run `bun run generate:client` at the repo root after `anchor build`. |
| `pdas.ts` | `findReserveAddresses(reserveMint)` (config, state, vault authority, share mint, the four token accounts, event authority), the PDAs the IDL cannot describe: `findDepositRequestPda`, `findRedeemRequestPda` (seeded by queue `seq`), and `findIncomeInboxAddress` (the vault authority's associated token account for BRS, where Nora pays issuer income; ADR 0017; the token program is required, pass `config.reserveTokenProgram`). |
| `config.ts` | `capsInputFromConfig(caps, overrides)` builds the `CapsInput` that `initialize` / `set_config` take from a read config, leaving out the padding and the fields carved for later instructions (ADR 0019). |
| `math.ts` | Mirror of the program's `math.rs` and `coverage.rs` (spec §4) in `bigint`: `mulDiv`, `sharesFor`, `assetsFor`, `conversionNav`, `liquidBudget`, `netAssets`, `navPerShare`, `computeCoverage` (BRS only, ADR 0019); the 31-day claim window (`claimWindowPaid`); the fee take split of `contribute_fees` (`takeSplit`) and `isValidIncomePeriod`. Same rounding; throws `MathOverflowError` where the program fails with `MathOverflow`. |
| `preview.ts` | `coverageFromAccounts`, `previewDepositFulfil`, `previewRedeemFulfil` (whole fills, as the pilot program). |
| `reads.ts` | `fetchReserve`, `fetchGuaranteesForReserve`, `fetchClaimFilingsForGuarantee` (each filing carries its payment and settlement), `getRedeemQueuePosition`, `getDepositQueuePosition`, `fetchIncomeInbox` (the untracked inbox balance, never in NAV; mint and token program from the reserve's `VaultConfig`) and `fetchIncomeReceiptsForReserve` (one per swept statement or guarantee fee, told apart by `kind`). |

Partial fills at the queue head (ADR 0010) are not built in the pilot program, so their sizing is not mirrored yet.

## Parity with the program

`tests/tests/client_vectors.rs` (Rust) computes math, coverage, PDA, allowlist and instruction-encoding vectors from the program crate into `tests/fixtures/client/vectors.json` and fails if the committed file is stale. `test/*.test.ts` (Bun) checks this package against the same file.

```sh
bun test                       # in clients/js
# after a deliberate program change:
MUTAV_WRITE_VECTORS=1 RUST_TEST_THREADS=4 cargo test -p mutav-tests --test client_vectors
```

## Example

```ts
import { createSolanaRpc, address } from '@solana/kit';
import { fetchReserve, previewDepositFulfil } from '@mutav-finance/mutav-protocol-solana';

const rpc = createSolanaRpc('https://api.devnet.solana.com');
const r = await fetchReserve(rpc, address('BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4'));
console.log(r.coverage.freeCapital, r.state.data.navPerShare);
const [fill] = previewDepositFulfil(r.config.data, r.state.data, [1_000_000_000n]);
```

## Compatibility notes

- **Generated enums are renumbered by new names.** Codama orders `MutavEvent`, `MutavInstruction` and `MutavAccount` alphabetically, so a newly appended event or instruction is inserted in the middle and every later member's numeric value shifts. #53 inserted `ApproveClaim` into `MutavInstruction`; #54 inserted `DepositParked` and `RedeemParked` into `MutavEvent`. On-chain discriminators never change. Compare these enums by member name, never by number; anyone who persisted the numbers (a database, an indexer cursor) must remap them.
- **Request statuses** (ADR 0030): `DEPOSIT_CANCELLED` / `REDEEM_CANCELLED` (`2`) mark a request the admin parked. Only `isQueued` requests wait in the queue; `isParked` ones are collected by their owner with `cancel_deposit` / `cancel_redeem`.

## Installing

The package is not on npm yet. Each release is a GitHub Release asset; depend on its URL:

```json
"@mutav-finance/mutav-protocol-solana": "https://github.com/mutav-finance/mutav-protocol-solana/releases/download/sdk-vX.Y.Z/mutav-finance-mutav-protocol-solana-X.Y.Z.tgz"
```

The release also carries `mutav-finance-mutav-protocol-solana-X.Y.Z.tgz.sha256`.

## Releasing

`.github/workflows/sdk-release.yml` runs `npm pack` and creates a GitHub Release for the tag with the tarball and its `.sha256` attached. Publishing to npm can be added to the same workflow later. `bun run build` writes `dist/` (an ESM bundle with `@solana/kit` external, plus `.d.ts`); `prepack` runs it, so `npm pack --dry-run` shows the tarball.

1. In a PR: bump `version` in `package.json` (a minor version for appended instructions, accounts, events or errors, or fields carved from `_reserved`; spec §14.4) and move the `Unreleased` notes in [`CHANGELOG.md`](CHANGELOG.md) under the new version.
2. Merge it to `main`.
3. Tag the merge commit `sdk-vX.Y.Z` and push the tag. The workflow fails unless the tag is `sdk-v` + the package version.
4. Approve the `sdk-release` environment deployment in the workflow run. It typechecks, tests and runs the no-keys check, then packs and creates the release.
