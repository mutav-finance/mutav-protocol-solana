# Changelog

All notable changes to `@mutav-finance/mutav-protocol-solana` are recorded here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the package uses [Semantic Versioning](https://semver.org/): a minor version for appended instructions, accounts, events or errors, or fields carved from `_reserved` (spec §14.4).

## [Unreleased]

## [0.1.0]

First release, shipped as a GitHub Release asset (not on npm). A TypeScript client for the MUTAV reserve program, for `@solana/kit` 8. It composes instructions and reads accounts; it holds no keys and never signs.

### Added

- Codama-generated instruction builders, account decoders, events, errors and IDL-seeded PDAs.
- PDA helpers the IDL cannot describe: `findReserveAddresses`, `findDepositRequestPda`, `findRedeemRequestPda`, `findIncomeInboxAddress`.
- `capsInputFromConfig` to build `initialize` / `set_config` caps from a read config.
- A `bigint` mirror of the program's math and coverage (`mulDiv`, `sharesFor`, `assetsFor`, `navPerShare`, `computeCoverage`, `takeSplit`, `claimWindowPaid` and others), with the program's rounding.
- Previews: `coverageFromAccounts`, `previewDepositFulfil`, `previewRedeemFulfil`.
- Reads: `fetchReserve`, `fetchGuaranteesForReserve`, `fetchClaimFilingsForGuarantee`, queue positions, `fetchIncomeInbox`, `fetchIncomeReceiptsForReserve`.
- Allowlist Merkle builder, verified against the program.

[Unreleased]: https://github.com/mutav-finance/mutav-protocol-solana/compare/sdk-v0.1.0...HEAD
[0.1.0]: https://github.com/mutav-finance/mutav-protocol-solana/releases/tag/sdk-v0.1.0
