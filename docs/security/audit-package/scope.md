# Audit scope

This page sets what the external audit covers, how big it is, how to build and test it, how it is deployed, and where we want the auditor to look hardest.

> **Target commit: `<freeze commit, TBD>`.** The audit covers the program after the layout pass (ADRs 0033 to 0036, branch `feat/layout-pass`), frozen at a commit that is not yet tagged. Every count below was taken on `origin/feat/layout-pass` at `aec39e0` (2026-12-08), the last commit before this package was written. They are recounted at the freeze commit.

## In scope

| Component | Path | What it is |
|---|---|---|
| The `mutav` program | [`programs/mutav/src/`](../../../programs/mutav/src/) | The Anchor program that holds the reserve, records guarantees in per-agency books, pays claims and runs the capital queues. The main target. |
| The adapter interface | [`programs/mutav-adapter-interface/`](../../../programs/mutav-adapter-interface/) | The CPI interface an adapter will implement ([ADR 0027](../../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md), Proposed). Small; no adapter is live. |
| The TypeScript SDK | [`clients/js/`](../../../clients/js/) | `@mutav-finance/mutav-protocol-solana` 0.2.0: the Codama-generated client plus hand-written PDA, math, read, preview, record-hash, event-decode and agency-book verifier helpers. It composes instructions; it holds no keys. |
| Proposal check | [`scripts/release/verify-proposal.ts`](../../../scripts/release/verify-proposal.ts) and [`scripts/release/lib/`](../../../scripts/release/lib/) | The member-side check a Squads member runs before approving a proposal ([Verify a proposal](../verify-proposal.md)). |
| Upgrade and veto tooling | [`scripts/release/upgrade-proposal.ts`](../../../scripts/release/upgrade-proposal.ts), [`cancel-cover-adjustment.ts`](../../../scripts/release/cancel-cover-adjustment.ts), [`guard-rpc.ts`](../../../scripts/release/guard-rpc.ts) | Builds the upgrade proposal from a verified buffer; composes the pauser or guardian veto of a pending cover adjustment. |
| Governance watch | [`scripts/governance/`](../../../scripts/governance/) and [`governance/expected-state.devnet.json`](../../../governance/expected-state.devnet.json) | The scheduled read-only watcher that compares multisigs, program, configs, pending changes and reserve outflows against the repository ([Governance watch](../governance-watch.md)). |
| Release and watch workflows | [`.github/workflows/release.yml`](../../../.github/workflows/release.yml), [`governance-watch.yml`](../../../.github/workflows/governance-watch.yml) | The verified build, buffer write and Squads upgrade proposal; the six-hourly watch run. |
| CI gates, lower priority | [`scripts/idl-compat.ts`](../../../scripts/idl-compat.ts), [`scripts/check-no-keys.sh`](../../../scripts/check-no-keys.sh), [`.github/workflows/ci.yml`](../../../.github/workflows/ci.yml) | The IDL compatibility rule and the no-keys scan. Open findings touch both (#149). |

## Out of scope

| Component | Why |
|---|---|
| The pilot web app, [`app/`](../../../app/) | A demo and transparency app for the hackathon. It holds no keys and no on-chain authority; the production surfaces move to mutav-app. Its findings are tracked ([known issues](known-issues.md)) but are not audit targets. |
| `mutav-adapter-mock` | Test-only. Its `forward` instruction exists to test the durable-nonce refusal and is never deployed to mainnet. |
| mutav-app (`mutav-finance/mutav-app`) | A separate repository: the operator runtime (KMS-backed), the back office and the phase 1 registry. It consumes the SDK; nothing here imports from it. |
| Devnet deploy scripts, [`scripts/devnet/`](../../../scripts/devnet/) | Operator-run tooling that refuses mainnet. Read them for context on the init sequence; they are not a target. |
| Third-party programs | Squads v4, SPL Token and Token-2022, the Associated Token Account program, the System program, BPF Loader Upgradeable, and the BRS issuer's mint and freeze authority. Their behaviour is a trust assumption ([threat model](threat-model.md#trust-assumptions)). Our use of them (CPI targets, account checks, the mint guard) is in scope. |

## Size

How we counted: `git ls-tree -r --name-only origin/feat/layout-pass -- <path>`, then for each file `git show origin/feat/layout-pass:<file> | grep -cvE '^\s*$'` (non-blank lines, comments included). Instructions are the `pub fn` items of the `#[program]` module in [`lib.rs`](../../../programs/mutav/src/lib.rs). Account types are the structs under `#[account]`; events are `#[event]` items in `events.rs`; errors are the `#[msg]` variants of the single `#[error_code]` block.

| Item | Count at `aec39e0` |
|---|---|
| `programs/mutav/src` | 62 Rust files, 12,942 non-blank lines, of which 2,159 are comment-only lines. 20 files also carry in-file `#[cfg(test)]` modules, counted in that total. |
| `programs/mutav-adapter-interface/src` | 1 file, 30 lines |
| Instructions | 54 |
| Program-owned account types | 11: `ProtocolConfig` (544 B), `ReserveConfig` (1,256 B), `VaultState` (1,184 B), `Product` (353 B), `AgencyBook` (256 B), `Guarantee` (192 B), `ClaimFiling` (160 B), `PendingAdjustment` (142 B), `IncomeReceipt` (143 B), `DepositRequest` and `RedeemRequest` (155 B in use; see the note below) |
| Events | 63 |
| Error variants | 79 |
| SDK, hand-written (`clients/js/src/*.ts`) | 11 files, 1,509 lines |
| SDK, generated (`clients/js/src/generated/`) | 164 files, 49,107 lines (Codama output; CI fails if it differs from a fresh generation) |
| `scripts/release/` | 8 files, 1,760 lines |
| `scripts/governance/` | 5 files, 1,127 lines |
| `.github/workflows/` | 4 files, 514 lines |

**Note on the request accounts.** At `aec39e0` the capital instructions still create the pilot-layout `DepositRequest` and `RedeemRequest` (`LEGACY_*_REQUEST_SIZE` = 155 B, [`state/request.rs`](../../../programs/mutav/src/state/request.rs)). The 187-byte layout versions sit in `state::next` and are not wired yet. Wiring them is planned as layout pass step 2.11, after 4.6 and before the localnet e2e.

The 54 instructions by group:

| Group | Instructions |
|---|---|
| Protocol and reserve set-up (protocol admin, upgrade authority for the first) | `initialize_protocol`, `init_reserve`, `promote_reserve`, `create_product`, `activate_product`, `retire_product`, `set_protocol_config`, `set_reserve_config`, `set_allowlist_root`, `clear_fulfil_halt`, `approve_claim` |
| Roles and destinations | `propose_operator`, `accept_operator`, `cancel_pending_operator`, `propose_role`, `accept_role`, `propose_admin`, `accept_admin`, `cancel_pending`, `set_guardians`, `revoke_pauser`, `revoke_operator`, `pause`, `unpause`, `propose_destination`, `activate_pending_destination`, `cancel_pending_destination` |
| Operator: registry and claims | `open_agency_book`, `register_guarantee`, `adjust_cover`, `finalize_cover_adjustment`, `cancel_cover_adjustment`, `record_liability_end`, `amend_refs`, `close_guarantee`, `file_claim`, `pay_claim`, `settle_payout`, `record_late_settlement` |
| Operator: money in | `contribute_fees`, `sweep_income` |
| Capital providers and fills | `request_deposit`, `cancel_deposit`, `fulfil_deposits`, `claim_shares`, `request_redeem`, `cancel_redeem`, `fulfil_redeems`, `claim_assets` |
| Anyone | `advance_queue_head`, `refresh`, `close_claim_filing`, `close_guarantee_account`, `withdraw_excess_rent` |

The [program reference](../../technical-resources/program-reference.md) and the [specification](../../spec.md) describe each one; the specification is the source of truth for rules, and its layout-pass sections are being updated on `feat/layout-pass`.

## Build and test

Toolchain (from the [README](../../../README.md#toolchain)): Anchor CLI 1.2.0 through `avm` (the `anchor-lang` crate is 1.2.2, #138), Agave 4.1.2, Rust 1.94.1 (pinned in `rust-toolchain.toml`), Surfpool 1.6.0 for fork tests, Bun.

```sh
anchor build                                              # program; tests load target/deploy
RUST_TEST_THREADS=4 CARGO_BUILD_JOBS=4 cargo test -p mutav-tests   # LiteSVM integration, property and layout tests
cargo test -p mutav --lib                                 # in-file unit tests
bun run generate:client && git diff --exit-code clients/js   # Codama client is current
bun run typecheck && bun run test:client                  # SDK
bun run typecheck:scripts && bun run test:scripts         # release, governance and devnet scripts
bun run check:no-keys && bun run idl-compat               # CI gates
bun tests-fork/happy-path.ts --program-keypair <path>     # Surfpool fork test, on demand
```

Release builds keep overflow checks on and optimise for size (`opt-level = "z"`, [`Cargo.toml`](../../../Cargo.toml)); the off-chain composers set explicit compute-unit limits for it ([Compute units](../../technical-resources/compute-units.md)). The verified build runs in [`release.yml`](../../../.github/workflows/release.yml) with `solana-verify`.

Test results at `aec39e0`, as recorded by the layout-pass log and not re-run for this package: Rust 589 passed, 0 failed, 1 ignored; SDK 1,186 passed; scripts 417 passed. The suites are described in [Reviews and audits](../reviews-and-audits.md#test-suites).

## Deployment model

| Where | What runs | Status |
|---|---|---|
| Devnet (L0) | A disposable test deploy of the **pilot layout**, commit `833c114`, tag `v1.0.0-devnet`, program `GhPkq95…`, built with `anchor build` under a throwaway ID ([`deployments/devnet.json`](../../../deployments/devnet.json)). Squads 2-of-2 with test time locks (60 s and 120 s). | Live, but **not** the audit target: it predates the layout pass. |
| Devnet, layout pass | The frozen commit redeployed under a new throwaway program ID, reclaim off, followed by an indexer smoke test (layout-pass plan step 4.7). | Not done yet. |
| Declared program ID | `8scC79jk…` in `lib.rs`, kept for the verified release build ([#91](https://github.com/mutav-finance/mutav-protocol-solana/issues/91)). | Not deployed. |
| Mainnet, phase 1 | **A Squads vault holding BRS, without this program.** Guarantees, coverage and claims are recorded in mutav-app; a merkle-sum posting of the book is planned ([ADR 0036 §11](../../decisions/0036-lean-generic-guarantee-record-and-lifecycle.md#11-phased-path-and-what-to-freeze-now)). The rules of this program are enforced by the app and by the Squads members, not on-chain. | Planned for the pilot. |
| Mainnet, with the program (L1) | The audited program under the declared ID, from a verified build, with the time locks and custody of the [baseline](../baseline.md#l1-capped-pilot-on-mainnet). The phase 1 book is registered in one batch. | After this audit. Mainnet deploys stay gated. |

## What we want the auditor to focus on

1. **Coverage gate arithmetic.** `coverage_required`, the stress term, `c_eff` and `cap_eff` across protocol and reserve bounds, free capital, and the gate on `register_guarantee`, `adjust_cover`, both fills and the request paths ([`coverage.rs`](../../../programs/mutav/src/coverage.rs), [`math.rs`](../../../programs/mutav/src/math.rs), [`pricing.rs`](../../../programs/mutav/src/pricing.rs)). Rounding must favour the reserve; `u128` intermediates must not truncate silently. Known gaps: #140, #141, #142.
2. **The claim path is never gated.** Within the caps, `pay_claim` must succeed whatever the coverage, mode, pause or NAV guard; the agency-book sums are written saturating with an `AgencyBookDrift` event, never as an error ([`pay_claim.rs`](../../../programs/mutav/src/instructions/operator/pay_claim.rs)). We want an independent attempt to make it fail, and to pay more than the caps allow (per call, the 31-day window, the post-adjustment approval rule 4b). Known gaps: #107, #143.
3. **Queue fills.** FIFO order, the 8-fill batches, `nav_bounds`, the NAV-move guard, the underwater refusal, parked requests, `advance_queue_head`, and the TVL cap ([`instructions/capital/`](../../../programs/mutav/src/instructions/capital/)). Known gaps: #139, #150.
4. **Role handovers.** Two-step handovers with 72 h expiry, the 24 h delay before `accept_admin`, role distinctness (`validate_role_key`), guardians, revocation, and the destination delay with veto and expiry ([`roles.rs`](../../../programs/mutav/src/instructions/admin/roles.rs), [`destinations.rs`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/admin/destinations.rs), [`instructions/admin/mod.rs`](../../../programs/mutav/src/instructions/admin/mod.rs)). The layout pass dropped three distinctness checks; see the [threat model](threat-model.md#open-questions-on-authority). Known gap: #108.
5. **Layout and upgrade safety.** Fixed sizes, zeroed `_reserved` tails, version guards, carve rules R1 to R9, the event sequence and hash on `VaultState`, record reclaim (off by default), and the `idl-compat` rule ([Upgrades and layout](../../architecture/upgrades-and-layout.md), [`tests/tests/layout/`](../../../tests/tests/layout/)). After this freeze, any shape change needs a migration.
6. **`verify-proposal`.** Can a Squads proposal pass the member-side check and still do something other than its intent: another program ID, a loader `Write` beside an `Upgrade`, an instruction the decoder misreads? Known gaps: #145, #146 (fixes in draft PR #170).

Also in scope but lower priority: the durable-nonce refusal on protocol-admin instructions (`refuse_advance_nonce`), the Token-2022 mint guard ([`token_guard.rs`](../../../programs/mutav/src/token_guard.rs)), the allowlist proofs, `decodeMutavEvents` and `verifyAgencyBook` in the SDK, and the governance watch's blind spots (#147).

## Not asked of the auditor

Economic design choices recorded as accepted ADRs (the coverage ratio below 1.0 with a 0.10 floor, the BRS-only pilot reserve, the claim caps) and the features deferred in [Known limitations](../known-limitations.md). Findings against them are welcome, but they are known.
