# @mutav-finance/mutav-protocol-solana

TypeScript client for the MUTAV reserve program on Solana, for `@solana/kit` 8.

It **composes** instructions and **reads** accounts. It holds no keys and never signs: the caller signs (mutav-app's KMS-backed operator actions, admins' wallets through Squads proposals, investors' wallets). CI fails on any secret-key or signing API in `src/` (`scripts/check-no-keys.sh`).

## Contents

| Module | What |
|---|---|
| `generated/` | Codama output from the Anchor IDL: instruction builders, account decoders, events, errors, PDAs with IDL seeds. Do not edit; run `bun run generate:client` at the repo root after `anchor build`. |
| `pdas.ts` | `findReserveAddresses(reserveIndex)` (config, state, vault authority, share mint, the four token accounts, event authority, protocol); short `Address` forms for the layout records: `protocolPda`, `reservePda(index)`, `productPda(id, version)`, `bookPda(reserve, agencyKey)`, `guaranteePda(reserve, agencyKey, agencySeq)`, `filingPda({…})`, `adjustmentPda(guarantee)`, `eventAuthorityPda`; the queue PDAs `findDepositRequestPda`, `findRedeemRequestPda`; `findIncomeInboxAddress` (the vault authority's associated token account for BRS, ADR 0017; the token program is required, pass `config.reserveTokenProgram`). |
| `initialize.ts` | `getInitializeProtocolInstructionForProgramAsync(input, { programAddress })`: use it instead of the generated `getInitializeProtocolInstructionAsync`. It derives `programData` from the program it targets (the generated default is always the declared id's) and refuses a `programData` that doesn't match. `findProgramDataAddress` (in `pdas.ts`) gives the same account. |
| `config.ts` | `capsInputFromConfig(caps, overrides)` builds the `CapsInput` that `init_reserve` takes from a read config; `configParamsDiff` gives the sparse `set_reserve_config` params between two `SettableConfig`s, in variant order, and throws naming the field when a value is not its on-chain type and range (#151); `configParamsNeedRefresh`; `navBoundsAround`. |
| `math.ts` | Mirror of the program's `math.rs` and `coverage.rs` (spec §4) in `bigint`: `mulDiv`, `sharesFor`, `assetsFor`, `conversionNav`, `liquidBudget`, `netAssets`, `navPerShare`, `computeCoverage` (the settlement asset plus the asset slots' totals, at par for NAV and at their haircut for the coverage gate, ADR 0041), `afterCut`, `countedPar`, `settlementFloor` (ADR 0043); the 31-day claim window (`claimWindowPaid`); the fee take split of `contribute_fees` (`takeSplit`) and `isValidIncomePeriod`. Same rounding; throws `MathOverflowError` where the program fails with `MathOverflow`. |
| `preview.ts` | `coverageFromAccounts` (reads the cached slot totals of `VaultState`, which count 0 once older than `maxValueAgeSecs`), `heldTotals`, `previewDepositFulfil`, `previewRedeemFulfil` (whole fills, as the pilot program; the settlement floor when the external slot holds value). |
| `reads.ts` | `fetchReserve(rpc, reserveIndex)`; the agency verifier `verifyAgencyBook` (ADR 0036 §5: book and records by seq in `getMultipleAccounts` chunks of 100, bracketed on the book's bytes with `minContextSlot` on every read after the first, `{ commitment, minContextSlot }` on every read helper (audit #5 C-R3-1, C-R3-2), the count and Σ assertions) and `listGuaranteesByBook(range)`; `fetchClaimFilingsForGuarantee`; `getRedeemQueuePosition`, `getDepositQueuePosition`; `fetchLiveDepositRequests` and `fetchLiveRedeemRequests` (request PDAs by address; a closed one, even if someone sent it lamports, reads `exists: false`; use these, not the generated `fetchAllMaybe*Request`, #150); `fetchIncomeInbox` (the untracked inbox balance, never in NAV). No helper scans every account of a type (audit #4 C-1): `fetchGuaranteesForReserve` and `fetchIncomeReceiptsForReserve` are removed; lists at scale come from an indexer checked with `decodeMutavEvents` and `foldEvent`. |
| `records.ts` | Mirror of `hashing.rs`: `agencyKey(agencyId)`, `stateHash`, `filingHash`, `foldHistory`, `foldEvent` (decision 14b). |
| `events.ts` | `decodeMutavEvents(tx)`: the MUTAV events of a `getTransaction` result (`json`, `maxSupportedTransactionVersion: 1`), keyed `(signature, outerIndex, innerIndex)`; none for a failed transaction; only self-CPIs to MUTAV signed by the event authority; lookup-table keys resolved. |

Partial fills at the queue head (ADR 0010) are not built in the pilot program, so their sizing is not mirrored yet.

## Parity with the program

`tests/tests/client_vectors.rs` (Rust) computes math, coverage, PDA, allowlist, record-hash, event-fold and instruction-encoding vectors from the program crate into `tests/fixtures/client/vectors.json` and fails if the committed file is stale. `test/*.test.ts` (Bun) checks this package against the same file.

```sh
bun test                       # in clients/js
# after a deliberate program change:
MUTAV_WRITE_VECTORS=1 RUST_TEST_THREADS=4 cargo test -p mutav-tests --test client_vectors
```

## Example

```ts
import { address, createSolanaRpc } from '@solana/kit';
import { fetchReserve, previewDepositFulfil } from '@mutav-finance/mutav-protocol-solana';

const rpc = createSolanaRpc('https://api.devnet.solana.com');
// programAddress is required on every hand-written helper (0.4.0, #151): there is no default deployment.
const r = await fetchReserve(rpc, 0, { programAddress: address('<the deployment\'s program id>') }); // reserve_index 0
console.log(r.coverage.freeCapital, r.state.data.navPerShare);
const [fill] = previewDepositFulfil(r.config.data, r.state.data, [1_000_000_000n]);
```

## Compatibility notes

- **0.4.0: `{ programAddress }` is required** on every hand-written PDA, read, event-decode and `initialize_protocol` helper (#151). A call without it throws `programAddress is required` instead of silently deriving under the declared id. The generated builders still default to `MUTAV_PROGRAM_ADDRESS`: pass `{ programAddress }` to them too. 32-byte hashes, roots and seeds are length-checked by the hand-written helpers (`<name> must be 32 bytes`); `expectBytes32` applies the check to an argument you pass straight to a generated builder.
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
