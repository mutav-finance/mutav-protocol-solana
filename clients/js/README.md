# @mutav-finance/mutav-protocol-solana

TypeScript client for the MUTAV reserve program on Solana, for `@solana/kit` 8. This README is for integrators: it says which program the package matches, what each module holds and how to install it.

> This page describes the program on `main`. What is deployed may differ. See [Status](../../docs/status.md).

**Which program it matches.** Version 0.4.0 is generated from the program on `main`. It cannot read a program other than the one on `main`. The table of client versions is on the [Status](../../docs/status.md#client-versions) page. The source on `main` also holds unreleased breaking changes; see [Compatibility notes](#compatibility-notes).

The client **composes** instructions and **reads** accounts. It holds no keys and never signs. The caller signs: a capital provider with its wallet, the operator with the operator key, and the multisig members who approve a protocol-admin proposal. CI fails on any secret-key or signing API in `src/` (`scripts/check-no-keys.sh`).

A guide with examples is in [Client SDK](../../docs/technical-resources/client-sdk.md).

## Contents

This is the one list of the client's modules. `{ programAddress }` is required by every hand-written helper. Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`.

| Module | What |
|---|---|
| `generated/` | Codama output from the Anchor IDL: one builder per instruction (70), account decoders (13 of the 14 account types; `OperatorKey` has none), events, errors and the PDAs whose seeds the IDL describes. Do not edit; run `bun run generate:client` at the repo root after `anchor build`. |
| `pdas.ts` | `findReserveAddresses(reserveIndex)` returns the `ReserveConfig` (`config`), `state`, `vaultAuthority`, `shareMint`, the six token accounts (`reserve`, `pendingDeposits`, `pendingRedemptions`, `claims`, `unsolicited`, `lockedShares`), `eventAuthority` and `protocol`. Short forms for single addresses: `protocolPda`, `reservePda(index)`, `productPda(id, version)`, `bookPda(reserve, agencyKey)`, `guaranteePda(reserve, agencyKey, agencySeq)`, `filingPda({…})`, `adjustmentPda(guarantee)`, `pendingConfigPda(target)`, `operatorKeyPda(key)`, `unsolicitedReceiptPda(reserve, refHash)`, `externalSlotPda(reserve)`, `eventAuthorityPda`. Queue requests: `findDepositRequestPda`, `findRedeemRequestPda`. Token addresses: `findOwnerTokenAddress` (an owner's associated token account, the only destination of cancels and claims) and `findIncomeInboxAddress` (the vault authority's associated token account for the settlement asset; the token program is required, pass `config.reserveTokenProgram`). `findProgramDataAddress`. `withOperatorKeyMarkers(ix, keys)` appends the `OperatorKey` marker accounts that the role instructions need. `withExternalSlot(ix, reserve)` appends the reserve's external slot to `refresh` and the two fills, when the reserve has one; `withPendingExternalSlot(ix, reserve, params)` appends it, writable, to a config change that holds a param for it. `expectBytes32` checks a 32-byte argument. |
| `initialize.ts` | `getInitializeProtocolInstructionForProgramAsync(input, { programAddress })`: use it instead of the generated `getInitializeProtocolInstructionAsync`. It derives `programData` from the program it targets (the generated default is always the declared id's) and refuses a `programData` that doesn't match. |
| `config.ts` | `capsInputFromConfig(caps, overrides)` builds the `CapsInput` that `init_reserve` takes from a read config. `configParamsDiff` gives the sparse `set_reserve_config` params between two `SettableConfig`s, in variant order, and throws naming the field when a value is not its on-chain type and range. `configParamsNeedRefresh` says when a `refresh` must come first. `reserveParamLoosens` and `protocolParamLoosens` say whether a param is a loosening, which must go through `propose_config_change`. `navBoundsAround` and `ANY_NAV` build `nav_bounds`. `MAX_CONFIG_PARAMS` (26), `MAX_PENDING_PARAMS` (8). |
| `math.ts` | Mirror of the program's `math.rs` and `coverage.rs` (spec section 4) in `bigint`: `mulDiv`, `sharesFor`, `assetsFor`, `conversionNav`, `coverageRequired`, `liquidBudget`, `netAssets`, `navPerShare`, `publishedNav`, `computeCoverage` (the settlement asset plus the asset slots' totals, at par for NAV and at their haircut for the coverage gate, ADR 0041), `afterCut`, `countedPar`, `settlementFloor`, `settlementFloorHolds` (ADR 0043, ADR 0045), `isUnderwater`, `redeemSizeError`; the 31-day claim window (`claimWindowPaid`); the fee take split of `contribute_fees` (`takeSplit`) and `isValidIncomePeriod`. Same rounding; throws `MathOverflowError` where the program fails with `MathOverflow`. |
| `preview.ts` | `coverageFromAccounts` (reads the cached slot totals of `VaultState`, which count 0 once older than `maxValueAgeSecs`; pass the decoded `ExternalSlot` as `external` to value the slot as a fill does), `heldTotals`, `externalCounted`, `externalDepositStop`, `previewDepositFulfil`, `previewRedeemFulfil` (whole fills, as the program fills them, each leaving the settlement floor while the external slot holds value; `redeemLeavesFloor` is that check). Each preview returns `{ fills, stoppedBy }`. |
| `reads.ts` | `fetchReserve(rpc, reserveIndex)`. The agency verifier `verifyAgencyBook` reads a book and its guarantee records by sequence with `getMultipleAccounts` and checks the count and the sums; `listGuaranteesByBook` lists a range. `fetchClaimFilingsForGuarantee`. `getRedeemQueuePosition`, `getDepositQueuePosition`. `fetchLiveDepositRequests` and `fetchLiveRedeemRequests` read request PDAs by address; a closed one, even if someone sent it lamports, reads `exists: false` (use these, not the generated `fetchAllMaybe*Request`). `fetchIncomeInbox` reads the untracked inbox balance, which is never in NAV. `untrackedSurplus` previews what `skim` would move. Every read helper takes `{ commitment, minContextSlot }`. No helper scans every account of a type: `fetchGuaranteesForReserve` and `fetchIncomeReceiptsForReserve` were removed, and lists at scale come from an indexer checked with `decodeMutavEvents` and `foldEvent`. |
| `allowlist.ts` | The capital-provider allowlist: `buildAllowlist` (root and one proof per owner), `verifyAllowlistProof`, `allowlistLeaf`, `allowlistNode`. Leaves and nodes are domain-separated and match the program. |
| `records.ts` | Mirror of `hashing.rs`: `agencyKey(agencyId)`, `stateHash`, `filingHash`, `foldHistory`, `foldEvent`. |
| `events.ts` | `decodeMutavEvents(tx)`: the MUTAV events of a `getTransaction` result (`json`, `maxSupportedTransactionVersion: 1`), in emission order, each with its `(signature, outerIndex, innerIndex)`. None for a failed transaction. Only self-CPIs to MUTAV signed by the event authority count. Lookup-table keys are resolved. |
| `refs.ts` | The document layer behind a guarantee's `refs_root`: `docHash`, `refLeaf`, `refsRoot`, `refProof`, `verifyRefProof`, `openDocument`, and the contract-signature envelope (`encodeContractSignatureV1`, `decodeContractSignatureV1`). |
| `returns.ts` | The off-chain check of a `return_unsolicited`: `returnRefHash` (the `ref_hash` of the original transfer) and `returnTransferProblems`. |

Partial fills at the queue head (ADR 0010) are not built in the program, so their sizing is not mirrored.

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

// A localnet validator with a seeded reserve. On devnet no reserve of the program on `main` exists yet (see Status).
const rpc = createSolanaRpc('http://127.0.0.1:8899');
// programAddress is required on every hand-written helper (0.4.0, #151): there is no default deployment.
const r = await fetchReserve(rpc, 0, { programAddress: address('<the deployment\'s program id>') }); // reserve_index 0
console.log(r.coverage.freeCapital, r.state.data.navPerShare);
const { fills, stoppedBy } = previewDepositFulfil(r.config.data, r.state.data, [1_000_000_000n]);
```

## Compatibility notes

- **Unreleased breaking changes on `main`** (see [`CHANGELOG.md`](CHANGELOG.md), "Unreleased"). `publishedNav` throws with no shares outstanding, as the program refuses; in 0.4.0 it returned `0n`. The deprecated aliases `SolvencyInputs`, `Solvency`, `computeSolvency`, `solvencyFromAccounts` and `ReserveSnapshot.solvency` are removed; use `CoverageInputs`, `Coverage`, `computeCoverage`, `coverageFromAccounts` and `ReserveSnapshot.coverage`. A build from `main` is therefore not the 0.4.0 release.
- **0.4.0: `{ programAddress }` is required** on every hand-written PDA, read, event-decode and `initialize_protocol` helper (#151). A call without it throws `programAddress is required` instead of silently deriving under the declared id. The generated builders still default to `MUTAV_PROGRAM_ADDRESS`: pass `{ programAddress }` to them too. 32-byte hashes, roots and seeds are length-checked by the hand-written helpers (`<name> must be 32 bytes`); `expectBytes32` applies the check to an argument you pass straight to a generated builder.
- **0.2.0: a new program.** The client follows the program that replaced the first devnet program (PR #187): `initialize_protocol` and `init_reserve` replace `initialize`, reserves are addressed by index and not by mint, and guarantees and filings are keyed by agency book and sequence. Nothing written for 0.1.0 works unchanged.
- **Generated enums are renumbered by new names.** Codama orders `MutavEvent`, `MutavInstruction` and `MutavAccount` alphabetically, so a newly appended event or instruction is inserted in the middle and every later member's numeric value shifts. For example, `VetoApproval` and `ClaimApprovalVetoed` (PR #202) each moved the members after them. On-chain discriminators never change. Compare these enums by member name, never by number; anyone who persisted the numbers (a database, an indexer cursor) must remap them.
- **Request statuses** (ADR 0030): `DEPOSIT_CANCELLED` / `REDEEM_CANCELLED` (`2`) mark a request the protocol admin parked. Only `isQueued` requests wait in the queue; `isParked` ones are collected by their owner with `cancel_deposit` / `cancel_redeem`.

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
