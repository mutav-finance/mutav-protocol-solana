# Audit scope

This page sets what the external audit covers, how big it is, how to build and test it, and where we want the auditor to look hardest. It is for the external auditor.

> This page describes the program on `main`. What is deployed may differ. See [Status](../../status.md).

**Target: the tag `audit-2026-12`.** The counts on this page were taken again for it on 2026-12-17, with the commands under [Size](#size). The [threat model](threat-model.md) and the [known issues](known-issues.md) quote lines at [`9a2282f`](https://github.com/mutav-finance/mutav-protocol-solana/commit/9a2282f8408eb106e038dcd4a09594d19f62e291) (2026-12-15). Since then only comments in the program changed, with no line moved, so the same lines hold at the tag.

## Since internal audit #5

Internal audit #5 (2026-12-09 and 2026-12-10) is the last internal audit with a published report. It covered the layout pass ([#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187), `d30b1e8`). From `d30b1e8` to the tag the program source changed by 2,704 added and 256 removed lines in 41 files. Every merge from #202 on:

| PR | What changed | Program code |
|---|---|---|
| [#202](https://github.com/mutav-finance/mutav-protocol-solana/pull/202) | Approved claim payments skip the automatic-claim cap, with a delay and a veto ([ADR 0039](../../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)); a new operator waits the config delay ([ADR 0040](../../decisions/0040-accept-operator-waits-the-config-delay.md)); embedded `security.txt` | Yes |
| [#203](https://github.com/mutav-finance/mutav-protocol-solana/pull/203) | Fixes of a whole-repo audit: only a guardian vetoes an operator handover; a product needs a claims tail and an end reason | Yes |
| [#204](https://github.com/mutav-finance/mutav-protocol-solana/pull/204) | Pilot app: income by source, authorities, reviews, incident state | No |
| [#205](https://github.com/mutav-finance/mutav-protocol-solana/pull/205) | A settlement asset plus asset slots, with only the settlement asset live ([ADR 0041](../../decisions/0041-multi-asset-reserves-by-default.md)) | Yes |
| [#206](https://github.com/mutav-finance/mutav-protocol-solana/pull/206) | The `short-delays` test build also shortens the destination and protocol-admin handover delays | Test build only |
| [#207](https://github.com/mutav-finance/mutav-protocol-solana/pull/207) | A `short-delays` binary embeds a marker, and the tooling refuses it outside localnet and devnet | Test build only |
| [#208](https://github.com/mutav-finance/mutav-protocol-solana/pull/208) | Pilot app cleanup | No |
| [#209](https://github.com/mutav-finance/mutav-protocol-solana/pull/209) | Governance watch: one scan, and an error on a transaction the RPC does not return | No |
| [#210](https://github.com/mutav-finance/mutav-protocol-solana/pull/210) | Documentation restructured | No |
| [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) | The valuation seam and the external holdings slot, inert ([ADR 0041](../../decisions/0041-multi-asset-reserves-by-default.md), [ADR 0043](../../decisions/0043-external-holdings-slot.md)) | Yes |
| [#212](https://github.com/mutav-finance/mutav-protocol-solana/pull/212) | Documentation: the floor's second term confirmed, two findings accepted | No |
| [#213](https://github.com/mutav-finance/mutav-protocol-solana/pull/213) | Guardians may revoke the operator ([ADR 0044](../../decisions/0044-guardians-may-revoke-the-operator.md)) | Yes |
| [#214](https://github.com/mutav-finance/mutav-protocol-solana/pull/214) | Program and test cleanup, meant to change no behaviour | Yes |
| [#215](https://github.com/mutav-finance/mutav-protocol-solana/pull/215) | The settlement floor is checked after each redemption fill ([ADR 0045](../../decisions/0045-settlement-floor-after-each-fill.md)); `withdraw_excess_rent` takes two more account types | Yes |
| [#216](https://github.com/mutav-finance/mutav-protocol-solana/pull/216) | Documentation: this package checked again at `9a2282f` | No |
| [#217](https://github.com/mutav-finance/mutav-protocol-solana/pull/217) | `verify-proposal` and the governance watch check that a proposed protocol admin is a time-locked Squads vault; a runbook for a protocol-admin handover | Comments only |
| [#218](https://github.com/mutav-finance/mutav-protocol-solana/pull/218) | Security updates of JavaScript packages, lock files only | No |
| [#219](https://github.com/mutav-finance/mutav-protocol-solana/pull/219) | The release builds and verifies sBPF v3, which the tests use | No |
| [#220](https://github.com/mutav-finance/mutav-protocol-solana/pull/220) | The release compiles with platform-tools v1.57, which the tests use | No |

ADR 0042 (BRL stablecoins held directly) is accepted and not built. It is not in this audit.

**After the freeze.** The tag does not move. What we find while the audit runs goes to the auditor and is fixed together with the audit findings; a serious one is reported at once. No layout question is open: a hash chain per agency book was considered and is not built (founder decision, 2026-12-15). The compiler setting stays `opt-level = "z"` for the audit; it may be revisited after it.

## In scope

| Component | Path | What it is |
|---|---|---|
| The `mutav` program | [`programs/mutav/src/`](../../../programs/mutav/src/) | The Anchor program that holds the reserve, records guarantees in per-agency books, pays claims and runs the capital queues. The main target. |
| The TypeScript SDK | [`clients/js/`](../../../clients/js/) | `@mutav-finance/mutav-protocol-solana` 0.4.0: the Codama-generated client plus hand-written PDA, math, read, preview, record-hash, event-decode and agency-book verifier helpers. It composes instructions; it holds no keys. |
| Proposal check | [`scripts/release/verify-proposal.ts`](../../../scripts/release/verify-proposal.ts) and [`scripts/release/lib/`](../../../scripts/release/lib/) | The member-side check a Squads member runs before approving a proposal ([Verify a proposal](../verify-proposal.md)). |
| Upgrade and veto tooling | [`scripts/release/upgrade-proposal.ts`](../../../scripts/release/upgrade-proposal.ts), [`cancel-cover-adjustment.ts`](../../../scripts/release/cancel-cover-adjustment.ts), [`guard-rpc.ts`](../../../scripts/release/guard-rpc.ts) | Builds the upgrade proposal from a verified buffer; composes the pauser or guardian veto of a pending cover adjustment. |
| Governance watch | [`scripts/governance/`](../../../scripts/governance/) and [`governance/expected-state.devnet.json`](../../../governance/expected-state.devnet.json) | The scheduled read-only watcher that compares multisigs, program, configs, pending changes and reserve outflows against the repository ([Governance watch](../governance-watch.md)). |
| Release and watch workflows | [`.github/workflows/release.yml`](../../../.github/workflows/release.yml), [`governance-watch.yml`](../../../.github/workflows/governance-watch.yml) | The verified build, buffer write and Squads upgrade proposal; the watch run. |
| CI gates, lower priority | [`scripts/idl-compat.ts`](../../../scripts/idl-compat.ts), [`scripts/check-no-keys.sh`](../../../scripts/check-no-keys.sh), [`.github/workflows/ci.yml`](../../../.github/workflows/ci.yml) | The IDL compatibility rule and the no-keys scan. The findings of #149 on both are fixed (#180). |

Undecided: whether [`sdk-release.yml`](../../../.github/workflows/sdk-release.yml), which packs the client for a GitHub release, is in scope.

## Out of scope

| Component | Why |
|---|---|
| The pilot web app, [`app/`](../../../app/) | A demo and transparency app for the hackathon. It holds no keys and no on-chain authority; the production surfaces move to mutav-app. Its findings are tracked ([known issues](known-issues.md)) but are not audit targets. |
| `mutav-adapter-mock` | Test-only. Its `forward` instruction exists to test the durable-nonce refusal and is never deployed to mainnet. |
| mutav-app (`mutav-finance/mutav-app`) | A separate repository: the operator runtime, the back office and the phase 1 registry. It consumes the SDK; nothing here imports from it. |
| Devnet deploy scripts, [`scripts/devnet/`](../../../scripts/devnet/) | Operator-run tooling that refuses mainnet. Read them for context on the init sequence; they are not a target. |
| Third-party programs | Squads v4, SPL Token and Token-2022, the Associated Token Account program, the System program, BPF Loader Upgradeable, and the BRS issuer's mint and freeze authority. Their behaviour is a trust assumption ([threat model](threat-model.md#trust-assumptions)). Our use of them (CPI targets, account checks, the mint guard) is in scope. |

## Size

How we counted, on a checkout of the target:

| What | Command |
|---|---|
| Files and non-blank lines of a path (comments included) | `find <path> -type f \| wc -l`, then `find <path> -type f -print0 \| xargs -0 cat \| grep -cvE '^\s*$'` |
| Comment-only lines | the same, with `grep -cE '^\s*//'` |
| Instructions: the `pub fn` items after `#[program]` in [`lib.rs`](../../../programs/mutav/src/lib.rs) | `awk '/#\[program\]/{p=1} p&&/^    pub fn /{c++} END{print c}' programs/mutav/src/lib.rs` |
| Events | `grep -c '^#\[event\]' programs/mutav/src/events.rs` |
| Error variants | `grep -c '#\[msg' programs/mutav/src/errors.rs` |
| Account types | `grep -rc '^#\[account\]' programs/mutav/src/state`, summed; sizes from the `*_SIZE` constants in `constants.rs` |

The generated client has one instruction builder per instruction (`ls clients/js/src/generated/instructions`, 70 besides the index).

| Item | Count |
|---|---|
| `programs/mutav/src` | 70 Rust files, 17,839 non-blank lines, of which 3,140 are comment-only, so 14,699 lines of code. 22 files also carry in-file `#[cfg(test)]` modules, counted in that total. |
| Instructions | 70 |
| Program-owned account types | 14: `ProtocolConfig` (624 B), `ReserveConfig` (1,256 B), `VaultState` (1,184 B), `Product` (353 B), `AgencyBook` (256 B), `Guarantee` (192 B), `ClaimFiling` (160 B), `PendingAdjustment` (142 B), `PendingConfigChange` (622 B, transient), `IncomeReceipt` (143 B), `DepositRequest` and `RedeemRequest` (187 B), `OperatorKey` (70 B, the permanent operator-key marker), `ExternalSlot` (384 B) |
| Events | 81 |
| Error variants | 106 (codes 6000 to 6105) |
| SDK, hand-written (`clients/js/src/*.ts`) | 13 files, 2,142 non-blank lines |
| SDK, generated (`clients/js/src/generated/`) | 207 files, 64,815 non-blank lines (Codama output; CI fails if it differs from a fresh generation) |
| `scripts/release/` | 8 files, 2,158 non-blank lines |
| `scripts/governance/` | 5 files, 1,819 non-blank lines |
| `.github/workflows/` | 5 files, 758 non-blank lines |

The request accounts use the 187-byte layout, which stores `reserve_config` ([#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187)).

The 70 instructions by group:

| Group | Instructions |
|---|---|
| Protocol and reserve set-up (protocol admin, upgrade authority for the first) | `initialize_protocol`, `init_reserve`, `promote_reserve`, `create_product`, `activate_product`, `retire_product`, `set_protocol_config`, `set_reserve_config`, `set_allowlist_root`, `set_agency_exposure_limit`, `clear_fulfil_halt`, `approve_claim`, `withdraw_filing` |
| Veto of a claim approval (pauser or a guardian, ADR 0039) | `veto_approval` |
| Loosening config changes under the config delay (ADR 0038 decision 7) | `propose_config_change` (protocol admin), `activate_config_change` (anyone, after the delay), `cancel_config_change` (protocol admin, pauser or a guardian; anyone once expired) |
| Unsolicited money (ADR 0024) | `skim` (anyone), `classify_unsolicited`, `book_unsolicited`, `return_unsolicited` (protocol admin) |
| External holdings slot (ADR 0043) | `add_external_slot`, `set_external_bounds`, `post_external_value`, `move_to_custody` (protocol admin), `mark_down_external` (protocol admin, pauser or a guardian), `return_from_custody` (the custody account's token authority) |
| Roles and destinations | `propose_operator`, `accept_operator`, `cancel_pending_operator`, `propose_role`, `accept_role`, `propose_admin`, `accept_admin`, `cancel_pending`, `set_guardians`, `revoke_pauser`, `revoke_operator`, `pause`, `unpause`, `propose_destination`, `activate_pending_destination`, `cancel_pending_destination` |
| Operator: registry and claims (`finalize_cover_adjustment` is open to anyone; `cancel_cover_adjustment` also to the pauser and guardians) | `open_agency_book`, `register_guarantee`, `adjust_cover`, `finalize_cover_adjustment`, `cancel_cover_adjustment`, `record_liability_end`, `amend_refs`, `close_guarantee`, `file_claim`, `pay_claim`, `settle_payout`, `record_late_settlement` |
| Operator: money in | `contribute_fees`, `sweep_income` |
| Capital providers and fills | `request_deposit`, `cancel_deposit`, `fulfil_deposits`, `claim_shares`, `request_redeem`, `cancel_redeem`, `fulfil_redeems`, `claim_assets` |
| Anyone | `advance_queue_head`, `refresh`, `close_claim_filing`, `close_guarantee_account`, `withdraw_excess_rent` |

The [program reference](../../technical-resources/program-reference.md) lists all 70 with their signer, accounts, events and errors. The [specification](../../spec.md) is the source of truth for rules. Who may sign what, in one table, is in [Governance and keys](../governance-and-keys.md#roles).

## Build and test

You need no key and no secret to build and test. Toolchain: Anchor 1.2.2 and Agave 4.1.2 (`Anchor.toml`, and the versions `ci.yml` installs), Rust 1.95.0 (pinned in `rust-toolchain.toml`), Surfpool for fork tests, Bun. Set-up steps are in the [README](../../../README.md).

```sh
bun install --frozen-lockfile
anchor build --ignore-keys                                # program; tests load target/deploy
RUST_TEST_THREADS=4 CARGO_BUILD_JOBS=4 cargo test -p mutav-tests   # LiteSVM integration, property and layout tests
cargo test -p mutav --lib                                 # in-file unit tests
cargo test -p mutav --lib --features short-delays short_delays_   # the test build's own unit tests
bun run generate:client && git diff --exit-code clients/js   # Codama client is current
bun run typecheck && bun run test:client                  # SDK
bun run typecheck:scripts && bun run test:scripts         # release, governance and devnet scripts
bun run check:no-keys && bun run idl-compat               # CI gates
```

`--ignore-keys` is what CI uses: the keypair of the declared program ID is not in the repository, and without the flag Anchor compares it with the declared ID. For the same reason the Surfpool fork test (`bun tests-fork/happy-path.ts --program-keypair <path>`) runs only where that keypair is. Two compute-unit tests are ignored by default: they need the Squads v4 binary (`SQUADS_V4_SO`, see [`compute.rs`](../../../tests/tests/compute.rs)).

Release builds keep overflow checks on and optimise for size (`opt-level = "z"`, [`Cargo.toml`](../../../Cargo.toml)); the off-chain composers set explicit compute-unit limits for it ([Compute units](../../technical-resources/compute-units.md)). The verified build runs in [`release.yml`](../../../.github/workflows/release.yml) with `solana-verify`.

### Test results

Our own runs, not an audit.

| Suite | Result, recorded 2026-12-16 |
|---|---|
| LiteSVM (`mutav-tests`), on the verified Docker build | 738 passed, 0 failed, 2 ignored |
| Program unit tests | 108 passed |
| Client | 1,289 passed |
| Scripts | 551 passed |
| Pilot app (out of scope) | 568 passed |

**Verified build.** Two clean Docker builds of the program as it is at the tag, from different folders, were identical: executable hash `dbb3b7bc838f802a2924416e4a2e78abdacc92a3903cdeb69950fcce28f9cda8`, sBPF v3, platform-tools v1.57. The command is in [Verify a proposal](../verify-proposal.md#run-the-check). The LiteSVM suite above ran against that file. The suites are described in [Reviews and audits](../reviews-and-audits.md#test-suites).

**Rehearsal on a local validator.** On 2026-12-15, a rehearsal of the full operation passed every phase. It ran the same program source as a `short-delays` build. 67 of the 70 instructions succeeded at least once in it. The other three were not reached, because they need 24 hours or 30 days to pass.

**Devnet simulation.** On 2026-12-15 and 2026-12-16 the same operation ran on devnet, on the same test build, under a throwaway program ID: 1,435 checks, of which 688 are refusals of a wrong call, and no unexpected result from the program. 66 of the 70 instructions succeeded at least once, some through Squads multisigs, and the program was upgraded once through its upgrade multisig with its accounts still readable. Not shown on devnet yet: `finalize_cover_adjustment`, which needs 24 hours, the expiry of a proposal after 72 hours, and `close_claim_filing`, `close_guarantee_account` and `withdraw_excess_rent`, which belong to the 30-day wait and the wind-down. The LiteSVM suite covers all of them by moving the clock. The run goes on during the audit.

## Deployment model

The audit target is the current program at the frozen commit. What each network runs, and whether the target is deployed, is in [Status](../../status.md#what-runs-where).

The plan for mainnet is in two steps ([ADR 0036 §11](../../decisions/0036-lean-generic-guarantee-record-and-lifecycle.md#11-phased-path-and-what-to-freeze-now)): first a Squads vault holding BRS without this program, then the audited program under its declared ID at level L1 of the [baseline](../baseline.md#l1-capped-pilot-on-mainnet).

## What we want the auditor to focus on

Items 2, 3, 4 and 6 hold code that no published internal audit report covers: approved claim payments and their veto ([#202](https://github.com/mutav-finance/mutav-protocol-solana/pull/202)), the settlement floor after each fill ([#215](https://github.com/mutav-finance/mutav-protocol-solana/pull/215)), guardians revoking the operator ([#213](https://github.com/mutav-finance/mutav-protocol-solana/pull/213)), and the external slot with the valuation seam ([#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211)). We would look there first.

1. **Coverage gate arithmetic.** `coverage_required`, the stress term, `c_eff` and `cap_eff` across protocol and reserve bounds, free capital, and the gate on `register_guarantee`, `adjust_cover`, both fills and the request paths ([`coverage.rs`](../../../programs/mutav/src/coverage.rs), [`math.rs`](../../../programs/mutav/src/math.rs), [`pricing.rs`](../../../programs/mutav/src/pricing.rs)). Also the ADR 0038 limits on the same paths: the 31-day new-cover budget, the per-agency `exposure_limit` and `max_open_provisions`. Rounding must favour the reserve; `u128` intermediates must not truncate silently. #140, #141 and #142 are fixed in #187.
2. **The claim path is never gated.** Within the caps, `pay_claim` must succeed whatever the coverage, mode, pause or NAV guard; the agency-book sums are written saturating with an `AgencyBookDrift` event, never as an error ([`pay_claim.rs`](../../../programs/mutav/src/instructions/operator/pay_claim.rs)). We want an independent attempt to make it fail, and to pay more than the caps allow (per call, the 31-day window, the post-adjustment approval rule 4b). #107 is fixed by ADR 0039 and #143 in #187 (registration starts the cooldown). ADR 0039 was built in #202, after internal audit #5: an approved payment skips the 31-day cap, and one that would not fit the window pays only after the config delay from `approved_at`, unless the pauser or a guardian clears the approval with `veto_approval` ([`veto_approval.rs`](../../../programs/mutav/src/instructions/admin/veto_approval.rs)). We want an attempt to pay over the cap without an approval, before the delay, or after a veto, and to make an approval outlive a change of the filing.
3. **Queue fills.** FIFO order, the 8-fill batches, `nav_bounds`, the NAV-move guard, the underwater refusal, parked requests, `advance_queue_head`, the TVL cap, the 10 BRS of locked shares and the inflow refusal at or below them (`share_mint.supply + unclaimed_shares`, `BACKSTOP` exempt, [`state/state.rs`](../../../programs/mutav/src/state/state.rs)) ([`instructions/capital/`](../../../programs/mutav/src/instructions/capital/)). #150 is fixed in #168 and #139 in #187. **New in #215 (ADR 0045):** while the external slot holds value, each redemption fill must leave the settlement floor, measured after the fill on the slot's booked value ([`fulfil_redeems.rs`](../../../programs/mutav/src/instructions/capital/fulfil_redeems.rs), `settlement_floor_holds` in [`coverage.rs`](../../../programs/mutav/src/coverage.rs)). We want an attempt to leave less than the floor, in one fill, a batch, or a fill mixed with a move to custody.
4. **Role handovers.** Two-step handovers with 72 h expiry, the 24 h delay before `accept_admin`, the config delay before `accept_operator` and its cancel by the protocol admin or a guardian (`cancel_pending_operator`, ADR 0040, built in #202, after internal audit #5), role distinctness (`validate_role_key` and the permanent operator-key marker PDA `["operator_key", key]`, `refuse_operator_keys`), guardians, revocation, the destination delay with veto and expiry (including the protocol-level `DEST_COMPLIANCE` account, the only place `return_unsolicited` pays), the config delay with veto on loosening changes and on product activation, and vetoer removal (guardian or pauser) under that delay, where the removed key cannot veto (`CannotVetoOwnRemoval`) and the change stands alone (`VetoerChangeMustStandAlone`) ([`roles.rs`](../../../programs/mutav/src/instructions/admin/roles.rs), [`destinations.rs`](../../../programs/mutav/src/instructions/admin/destinations.rs), [`config_change.rs`](../../../programs/mutav/src/instructions/admin/config_change.rs), [`instructions/admin/mod.rs`](../../../programs/mutav/src/instructions/admin/mod.rs)). The delays and vetoes are in one table in [Governance and keys](../governance-and-keys.md#delayed-changes-and-who-can-veto-them). See also the [threat model](threat-model.md#open-questions-on-authority). The delays asked for in #108 are built (#187, #202); the off-chain check that a proposed protocol admin is a time-locked Squads vault is not ([known issues](known-issues.md), A2-NEW-R1-3). **New in #213 (ADR 0044):** a guardian may sign `revoke_operator`. One rogue vetoer can stop on-chain claim payments for at least two config delays, and two rogue vetoers until a program upgrade. Both are accepted; we want to know of any wider reach, such as moving money or stopping payments from outside these roles.
5. **Layout and upgrade safety.** Fixed sizes, zeroed `_reserved` tails, version guards, carve rules R1 to R9, the event sequence and hash on `VaultState`, record reclaim (off by default), and the `idl-compat` rule ([Upgrades and layout](../../architecture/upgrades-and-layout.md), [`tests/tests/layout/`](../../../tests/tests/layout/)). After this freeze, any shape change needs a migration.
6. **The external slot and the valuation seam (ADR 0041, ADR 0043).** A reserve has one settlement asset and at most one external slot, whose value the protocol admin posts. The slot is inert while its bounds are 0. We want an attempt to make a slot count without its delays, to sell shares or fill redemptions at a wrong value through a post, a markdown, an expiry or a move, to send the settlement asset anywhere but the pinned custody account, and to make any slot state refuse `pay_claim`. Also check that a reserve with no slot behaves as before, and that a count above 1 is refused by `refresh` and both fills (`FeatureNotSupported`) ([`state/external.rs`](../../../programs/mutav/src/state/external.rs), [`custody.rs`](../../../programs/mutav/src/instructions/admin/custody.rs), [`coverage.rs`](../../../programs/mutav/src/coverage.rs)). Two internal reviews ran before the merge of #211; their findings are in [known issues](known-issues.md) (`EH`), with no separate report. The known limits are in [Known limitations](../known-limitations.md#the-external-holdings-slot).
7. **`verify-proposal`.** Can a Squads proposal pass the member-side check and still do something other than its intent: another program ID, a loader `Write` beside an `Upgrade`, an instruction the decoder misreads? #145 and #146 are fixed in #170: the program ID and time-lock floor come from `governance/expected-state.<cluster>.json`, and an upgrade transaction is an allowlist.

Also in scope but lower priority: the durable-nonce refusal on protocol-admin instructions (`refuse_advance_nonce`), the Token-2022 mint guard ([`token_guard.rs`](../../../programs/mutav/src/token_guard.rs)), the allowlist proofs, `decodeMutavEvents` and `verifyAgencyBook` in the SDK, and the governance watch's blind spots (#147 items 2 and 3; item 1 fixed in #169).

## Not asked of the auditor

Economic design choices recorded as accepted ADRs (the coverage ratio below 1.0 with a 0.10 floor, the BRS-only pilot reserve, the claim caps) and the features deferred in [Known limitations](../known-limitations.md#deferred-features). Three instructions are deferred, with none planned: `amend_claim`, `refile_claim` and `reinstate_guarantee`. A filing is corrected by the protocol admin's `withdraw_filing` and a new filing under a new notice reference, and a close is final. Findings against these choices are welcome, but they are known.
