# Changelog

All notable changes to `@mutav-finance/mutav-protocol-solana` are recorded here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the package uses [Semantic Versioning](https://semver.org/): a minor version for appended instructions, accounts, events or errors, or fields carved from `_reserved` (spec §14.4).

## [Unreleased]

### Added

- The valuation seam and the external holdings slot (ADR 0041, ADR 0043; built inert, every parameter 0): the `ExternalSlot` account, the instructions `add_external_slot`, `set_external_bounds`, `post_external_value`, `mark_down_external`, `move_to_custody` and `return_from_custody`, five events, nine errors, the `PendingParam` variants `ExternalGain`, `ExternalBounds` and `ExternalMarkdown`, and the `ReserveParam` variants `MaxHeldBps` and `MaxValueAgeSecs`.
- `ReserveConfig.maxHeldBps` and `maxValueAgeSecs`, and `VaultState.heldValueTotal`, `heldParTotal` and `heldValuedAt`, carved from `_reserved` (sizes unchanged).
- `afterCut`, `countedPar`, `settlementFloor`, `heldTotals` and `externalCounted` (the slot valued now); `Coverage.totalAssets`; the optional `heldPar` and `heldHaircut` of `CoverageInputs`.
- `settlementFloorHolds` and `redeemLeavesFloor`: whether the balance left by a redemption fill holds the settlement floor, on the slot's booked value (ADR 0045, #PRNUM).

- `externalDepositStop`, why the external slot stops deposit fills, with the type `ExternalDepositStop` and the constant `EXTERNAL_RAISE_PENDING`. `DepositStop` gains its four values: `ExternalRaisePending`, `ExternalValueStale`, `ExternalMarkedDown` and `ExternalCapExceeded`.
- `HANDOVER_WINDOW_SECS`, `operatorReadyAt` (when a proposed operator may accept) and `programDataUpgradeAuthority` (the upgrade authority of a `ProgramData` account).
- `externalSlotPda`, `withExternalSlot` (the slot for `refresh` and the two fills) and `withPendingExternalSlot` (the slot for a config change with an external-slot param).

### Changed

- `coverageFromAccounts` adds the cached slot totals to the settlement balance: at par in `netAssets` and `totalAssets`, at their haircut in `stableAssets`. It takes `now` (the local clock by default) and `external`, the decoded `ExternalSlot`: then the slot is valued now, as a gate that takes it does. `liquidBudget` is always the balance less the provisions; the settlement floor is checked per fill. With no slot every figure is unchanged.
- `previewDepositFulfil` takes a fourth argument, `opts` (`now`, `external`), and stops where the slot stops the program. `previewRedeemFulfil`'s `opts` gains `now` and `external`: while the slot holds value, a fill that would leave less than the settlement floor stops the batch with `InsufficientLiquidBalance`, as in the program (ADR 0045, #PRNUM).
- `refresh`, `fulfil_deposits` and `fulfil_redeems` take the reserve's external slot as their first remaining account once it has one. `propose_config_change`, `activate_config_change`, `cancel_config_change` (with an external-slot param) and the three destination instructions (kind 5) take it as their one remaining account.
- **Breaking:** `SettableConfig` has `maxHeldBps` and `maxValueAgeSecs`; `MAX_CONFIG_PARAMS` is 26.

- **Breaking:** `publishedNav` throws with no shares outstanding, as the program refuses (`NoSharesOutstanding`); it returned `0n`.

### Removed

- **Breaking:** the deprecated solvency aliases `SolvencyInputs`, `Solvency`, `computeSolvency`, `solvencyFromAccounts` and `ReserveSnapshot.solvency`. Use `CoverageInputs`, `Coverage`, `computeCoverage`, `coverageFromAccounts` and `ReserveSnapshot.coverage`.

## [0.4.0] - 2026-12-11

The first version shipped as a GitHub Release asset (`sdk-v0.4.0`); 0.1.0 to 0.3.0 were never tagged. The rest of #151, in [#195](https://github.com/mutav-finance/mutav-protocol-solana/pull/195).

### Changed

- **Breaking:** every hand-written PDA, read, event-decode and `initialize_protocol` helper requires `{ programAddress }`. A call without it throws `programAddress is required` instead of silently deriving under the declared program id. The generated builders still default to `MUTAV_PROGRAM_ADDRESS`; pass `{ programAddress }` to them too.

### Added

- `expectBytes32`. 32-byte seeds and hashes are length-checked before any PDA or instruction is built (`<name> must be 32 bytes`): the filing `noticeRefHash`, the unsolicited receipt `refHash`, allowlist roots and nodes. The generated encoders would zero-pad or truncate them.

## [0.3.0] - 2026-12-10

Part of #151, in [#182](https://github.com/mutav-finance/mutav-protocol-solana/pull/182). Not released.

### Changed

- **Breaking:** `stressBuffer` is required in the coverage math (`coverageRequired`, `CoverageInputs` and the preview config). It defaulted to `0n`, so a caller that omitted it previewed fills the program refuses with `UnderCovered`.

### Added

- `findProgramDataAddress` and `getInitializeProtocolInstructionForProgramAsync`, which derive `programData` from the target program and refuse a mismatched one. The generated builder defaults it to the declared id's ProgramData even when `programAddress` points at another deployment.

### Fixed

- `configParamsDiff` checks each field of both configs against its on-chain type and range, and throws naming the field. The u16 encoder wrote `NaN` and `undefined` as 0 and truncated fractions, and a `bigint`/`number` mix produced a redundant parameter.
- Queue position reads batch `getMultipleAccounts` at 100 addresses (`MULTIPLE_ACCOUNTS_CHUNK`), the RPC limit; a queue scan sent up to 512.

## [0.2.0] - 2026-12-10

The client for the layout pass ([#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187): ADRs 0033 to 0036 and 0038), a one-time account-layout reset on a new program ID. Not released. **Breaking** for every 0.1.0 caller: regenerate against the new IDL.

### Changed

- Generated code follows the new program: `initialize_protocol` and `init_reserve` replace `initialize`; reserves are addressed by index (`findReserveAddresses(reserveIndex)`, `fetchReserve(rpc, reserveIndex)`), not by reserve mint; guarantees and filings are keyed by agency book and `agency_seq`; config changes go through `propose_config_change` / `activate_config_change` with a delay.
- `configParamsDiff` returns `ReserveParam[]`; `MAX_CONFIG_PARAMS` is 24.

### Added

- PDA helpers for the new accounts: `protocolPda`, `reservePda`, `productPda`, `bookPda`, `guaranteePda`, `filingPda`, `adjustmentPda`, `unsolicitedReceiptPda`, `pendingConfigPda`, `operatorKeyPda` (with `withOperatorKeyMarkers`) and `eventAuthorityPda`.
- Book reads: `listGuaranteesByBook` and `verifyAgencyBook`, so an agency can check its list is complete.
- Events: `decodeMutavEvents`. History: `stateHash`, `filingHash`, `foldEvent`, `foldHistory`.
- Document references: `docHash`, `refLeaf`, `refsRoot`, `refProof`, `verifyRefProof`, and the contract-signature envelope (`encodeContractSignatureV1`, `decodeContractSignatureV1`).
- Unsolicited returns: `returnRefHash`, `returnTransferProblems`.
- Config-change checks: `reserveParamLoosens`, `protocolParamLoosens`.

### Removed

- `fetchGuaranteesForReserve` and `fetchIncomeReceiptsForReserve` (scans of every account of a kind); use the book reads.

## [0.1.0]

The first client, never released as an asset. A TypeScript client for the MUTAV reserve program, for `@solana/kit` 8. It composes instructions and reads accounts; it holds no keys and never signs.

### Added

- Codama-generated instruction builders, account decoders, events, errors and IDL-seeded PDAs.
- PDA helpers the IDL cannot describe: `findReserveAddresses`, `findDepositRequestPda`, `findRedeemRequestPda`, `findIncomeInboxAddress`.
- `capsInputFromConfig` to build `initialize` / `set_config` caps from a read config.
- A `bigint` mirror of the program's math and coverage (`mulDiv`, `sharesFor`, `assetsFor`, `navPerShare`, `computeCoverage`, `takeSplit`, `claimWindowPaid` and others), with the program's rounding.
- Previews: `coverageFromAccounts`, `previewDepositFulfil`, `previewRedeemFulfil`.
- Reads: `fetchReserve`, `fetchGuaranteesForReserve`, `fetchClaimFilingsForGuarantee`, queue positions, `fetchIncomeInbox`, `fetchIncomeReceiptsForReserve`.
- Allowlist Merkle builder, verified against the program.

[Unreleased]: https://github.com/mutav-finance/mutav-protocol-solana/compare/sdk-v0.4.0...HEAD
[0.4.0]: https://github.com/mutav-finance/mutav-protocol-solana/releases/tag/sdk-v0.4.0
[0.3.0]: https://github.com/mutav-finance/mutav-protocol-solana/pull/182
[0.2.0]: https://github.com/mutav-finance/mutav-protocol-solana/pull/187
[0.1.0]: https://github.com/mutav-finance/mutav-protocol-solana/commit/9d76355
