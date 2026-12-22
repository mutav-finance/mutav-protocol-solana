# Reviews and audits

This page lists the verification that exists for the mutav program, its client and the pilot app: the test suites, the CI gates and the reviews done so far. It is for auditors and contributors.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

The program is unaudited. Its reviews are internal, apart from one outside review, and none is an independent audit. The dated reports are in [`docs/reviews/`](../reviews/README.md). Each report describes the code at the commit it reviewed; the current status of every finding is in [known issues](audit-package/known-issues.md). An external audit is planned before the program reaches mainnet. Its scope is written ([audit package](audit-package/README.md)); the auditor and the date are not chosen.

## Test suites

| Suite | Tooling | What it covers | Where |
|---|---|---|---|
| Program integration tests | LiteSVM | Each instruction's happy path, its errors, and the gate and cap edge cases: protocol and reserve set-up, config, roles and pause, guarantees, claims, fees, income, the capital queues, the coverage gate, under-coverage, refresh, freeze detection, mint guard, rounding, events. | [`tests/tests/`](../../tests/tests/) |
| Property tests | `proptest` inside LiteSVM | Randomised checks, among them that `pay_claim` is never refused by the coverage gate or under-coverage, and rounding in the reserve's favour. | [`tests/tests/claims.rs`](../../tests/tests/claims.rs), [`tests/tests/rounding.rs`](../../tests/tests/rounding.rs) |
| Invariant checks | LiteSVM | The specification's invariants asserted after instructions. See [Invariants](invariants.md). | [`tests/tests/claim_invariants.rs`](../../tests/tests/claim_invariants.rs) and the suites above |
| Layout tests | LiteSVM and Borsh | Golden layout tables of every account type, decoding after a test carve, padding preservation, padding zero at init, version guard. | [`tests/tests/layout/`](../../tests/tests/layout/), [`padding.rs`](../../tests/tests/padding.rs), [`version_guard.rs`](../../tests/tests/version_guard.rs) |
| Compute units | LiteSVM | A full fill batch fits the default compute budget. A regression guard. | [`tests/tests/compute.rs`](../../tests/tests/compute.rs) |
| Client tests | `bun test` | Math parity with the program through shared vectors, PDA derivation, instruction encoding, reads, previews and allowlist proofs. | [`clients/js/test/`](../../clients/js/test/), [`tests/fixtures/client/`](../../tests/fixtures/client/) |
| Script tests | `bun test` | Deploy and release script checks: cluster, config, Squads multisig, IDL compatibility, upgrade proposal. | [`scripts/test/`](../../scripts/test/) |
| App tests | Vitest, Playwright | Unit tests (including guards, cluster checks, simulator parity and a forbidden-words scan of UI copy). A Playwright smoke test runs locally against its own validator. | [`app/lib/__tests__/`](../../app/lib/__tests__/), [`app/e2e/`](../../app/e2e/) |
| Fork tests | Surfpool | A happy path against a local fork of devnet, with the real BRS mint. On demand only; nothing is sent to devnet. | [`tests-fork/`](../../tests-fork/) |

Each change adds its tests first, including the operator-compromise and recovery paths, which run in LiteSVM. Devnet is used for manual demonstration only. Test counts are not restated here; the last recorded run is in the [audit scope](audit-package/scope.md#build-and-test).

## Layout fixtures and the freeze

Every program-owned account has a fixed layout with zeroed reserved bytes. New fields are carved from the reserved bytes and must read zero as the safe default.

- The golden layout tables of the current program are in [`tests/tests/layout/`](../../tests/tests/layout/): the size, the field offsets and the discriminator of every account type.
- The current layout is not frozen yet. The specification names the tag `v2.0.0-devnet` as the point from which events and errors are append-only ([spec §9](../spec.md#9-events), [§10](../spec.md#10-errors)). After the freeze, every change is a carve from reserved bytes or a new account.
- The binary fixtures in [`tests/fixtures/layout/v1/`](../../tests/fixtures/layout/v1/) are accounts of the v1 devnet program, not of the current one. At the devnet redeploy, live accounts of the current program are dumped next to the tests and decoded in CI, and the old fixtures are removed ([spec §14.7](../spec.md#147-layout-stability-tests), item 4).

See [specification §14.2](../spec.md#142-padding-and-version) and [§14.7](../spec.md#147-layout-stability-tests).

## CI gates

Every pull request to `main` runs [`ci.yml`](../../.github/workflows/ci.yml). A pull request merges only when it is green.

| Gate | Fails when |
|---|---|
| `gitleaks` | The git history holds a secret that matches the repository's rules (`.gitleaks.toml`). |
| `cargo fmt --check` | Rust formatting differs. |
| `cargo test -p mutav --lib`, default build and `short-delays` build | An in-file unit test fails in either build. |
| `anchor build` | The program does not build. |
| `cargo test -p mutav-tests` | Any LiteSVM, property or layout test fails. |
| `cargo test -p mutav-tests --test adjust_cover_props` | The `adjust_cover` model fails on a second fixed seed. |
| Codama client regeneration | The generated client in `clients/js` differs from the committed one. |
| Client typecheck and tests | Types or math parity, PDAs, encoding or reads fail. |
| No-keys check | [`scripts/check-no-keys.sh`](../../scripts/check-no-keys.sh) finds a secret-key or signing API in `clients/js/src`, `app` or `scripts`, outside its allowlist. |
| Script tests and typecheck | A deploy or release script check fails. |
| App lint, typecheck, unit tests and build | The pilot app fails any of them. |
| `bun audit` (both `bun.lock` files, [`deps-audit.yml`](../../.github/workflows/deps-audit.yml), also weekly) | A lockfile is out of date, or a package has a known advisory that is not accepted in [Known issues](audit-package/known-issues.md). Forced versions are in [Forced dependency versions](overrides.md). |
| `cargo deny check advisories bans sources` ([`deny.toml`](../../deny.toml), also weekly) | A crate has a RustSec advisory, is yanked, or comes from anywhere but crates.io. |
| `idl-compat` | From the first release tag, the IDL changes in a way that is not allowed (reordered, retyped or removed fields; changed instruction arguments or accounts; changed events). |

Release builds keep overflow checks on ([`Cargo.toml`](../../Cargo.toml)). Releases use a verified build: the [`release.yml`](../../.github/workflows/release.yml) workflow builds with `solana-verify`, records the executable hash, writes a buffer and prepares a Squads upgrade proposal. It never executes an upgrade. Squads members review, reproduce the hash, decode every instruction in the proposal, and execute after the time lock. See [specification §14.5](../spec.md#145-upgrade-runbook).

## The review cycle

```mermaid
flowchart LR
    R1["Adversarial review<br/>5 parallel read-only reviews"] --> R2["Whole-protocol review<br/>against published audits<br/>of a comparable program"]
    R2 --> R3["OWASP Smart Contract<br/>Top 10 (2026) pass"]
    R3 --> S["Simplification review"]
    S --> D["Decisions and ADRs 0020 to 0029"]
    D --> W["Fix wave<br/>bounded PRs, tests first"]
    W --> A["Internal security audit #1<br/>(fresh session)"]
    A --> DP["Devnet deploy"]
    DP --> A2["Internal security audit #2<br/>deployed program, app, scripts, CI"]
    A2 --> F2["Audit #2 fixes<br/>separate PRs"]
    F2 --> A3["Internal security audit #3<br/>adjust_cover, PR #129"]
    A3 --> O["Outside security review<br/>of d196e12"]
    O --> A4["Internal audit #4<br/>scale"]
    A4 --> A5["Layout pass, PR #187<br/>with internal audit #5"]
    A5 --> T["Pre-audit triage<br/>2026-12-14"]
    T --> P0["PR #202<br/>ADR 0039, ADR 0040"]
    P0 --> WR["Whole-repo audit<br/>fixed in PR #203"]
    WR --> MA["PR #205 (ADR 0041)<br/>PR #206 (short-delays)"]
    MA --> EH["PR #211, external slot<br/>PRs #213 to #215"]
    EH --> SIM["Simulation<br/>local, then devnet"]
    SIM --> X["External audit<br/>planned"]
```

The dated reports, with the commit each covered, are indexed in [`docs/reviews/README.md`](../reviews/README.md): the pre-devnet review, internal audits #1 to #5 and the `adjust_cover` design review. Finding counts and the status of each finding are in [known issues](audit-package/known-issues.md). The table below keeps only the steps that index does not list.

| Step | Scope | Status |
|---|---|---|
| Whole-protocol review (2026-10-10) | Findings from three published audits of a comparable Solana program, mapped to MUTAV by vulnerability class, plus an area-by-area design comparison. | Done. Two-step role and protocol-admin handover, guardians, two multisigs and open owner cancels under pause were adopted from it. |
| OWASP Smart Contract Top 10 (2026) pass | The target design checked against each category. | Done. Its decisions are part of the design on these pages. |
| Simplification review (2026-10-10) | The planned program checked against Solana and Anchor guidance (transaction size, Borsh enum evolution, `init_if_needed`, sealevel attacks) to remove state the pilot does not use. | Done. Recorded in [ADR 0026](../decisions/0026-program-simplification-for-the-freeze.md). |
| Fix waves (2026-10) | Bounded pull requests, each with tests first, an ADR and spec update for every economic change, and a regenerated client for every IDL change. | Done. Internal audit #1 reviewed the result before the first devnet deploy. |
| Outside security review (2026-12-03) | An outside reviewer, at `d196e12`: program, SDK, pilot app, governance, release and CI tooling. Program findings were reproduced with LiteSVM. Index: [#156](https://github.com/mutav-finance/mutav-protocol-solana/issues/156). | Triaged 2026-12-05. It found no way to take or lock the reserve's assets. Status of its 17 findings: [known issues](audit-package/known-issues.md) (`OR-`). |
| Pre-audit triage (2026-12-14) | Thirteen rows of the known-issues table re-checked against the code. | Done. Their status was corrected in [known issues](audit-package/known-issues.md). |
| PR [#202](https://github.com/mutav-finance/mutav-protocol-solana/pull/202) | [ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md) (approved claim payments, `veto_approval`), [ADR 0040](../decisions/0040-accept-operator-waits-the-config-delay.md) (a new operator waits the config delay) and the program's `security.txt`. | Merged. |
| Whole-repo audit (2026-12) | An internal audit of the program, the client, the pilot app and the governance tooling. No standalone report is published. | Its fixes merged in [#203](https://github.com/mutav-finance/mutav-protocol-solana/pull/203). |
| PRs [#205](https://github.com/mutav-finance/mutav-protocol-solana/pull/205) and [#206](https://github.com/mutav-finance/mutav-protocol-solana/pull/206) | [ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md): a settlement asset plus asset slots, with only the settlement asset live. The `short-delays` test build also shortens the destination and protocol-admin handover delays. | Merged after the fixes of the whole-repo audit (#203). In scope for the external audit. |
| PR [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) | [ADR 0043](../decisions/0043-external-holdings-slot.md): the external holdings slot, built and inert, and the valuation rules of ADR 0041. | Merged 2026-12-15. Two internal reviews ran before the merge, with no separate report; their findings are in [known issues](audit-package/known-issues.md) (`EH`). In scope for the external audit, which must pass before the slot's cap leaves 0. |
| PRs [#213](https://github.com/mutav-finance/mutav-protocol-solana/pull/213) and [#214](https://github.com/mutav-finance/mutav-protocol-solana/pull/214) | [ADR 0044](../decisions/0044-guardians-may-revoke-the-operator.md): a guardian may revoke the operator. A cleanup of the program and its tests. | Merged 2026-12-15. No review report. In scope for the external audit. |
| Local simulation (2026-12-15) | A rehearsal of the full operation on a local validator, on a `short-delays` build. | Our own run, not a review. What it found is in [known issues](audit-package/known-issues.md) (`SF`); the last rehearsal, after the fixes, passed every phase ([results](audit-package/scope.md#test-results)). The same operation then ran on devnet with no unexpected result; its checks that need days of real time go on ([results](audit-package/scope.md#test-results)). |
| PR [#215](https://github.com/mutav-finance/mutav-protocol-solana/pull/215) | [ADR 0045](../decisions/0045-settlement-floor-after-each-fill.md): the settlement floor is checked after each redemption fill. The other fixes of the simulation. | Merged 2026-12-15 after one internal review, with no separate report. In scope for the external audit. |
| Audit package refresh (2026-12-15) | The threat model's code references, every open row of the known issues and 34 fixed ones, re-read against `9a2282f`. | Done. Five statuses were corrected in [known issues](audit-package/known-issues.md). |

What changed in the program after internal audit #5 is listed in [Status](../status.md#what-changed-since-v1).

## OWASP Smart Contract Top 10 (2026) as a checklist

The [OWASP Smart Contract Top 10](https://scs.owasp.org/sctop10/) is used as a checklist in every review. The table shows how the design addresses each category.

| ID | Category | How the design addresses it |
|---|---|---|
| SC01 | Access Control Vulnerabilities | Distinct roles checked with `has_one` and signer constraints. Two-step handover for every role, the protocol admin included. Pending keys expire 72 hours after they may accept and can be cancelled (`cancel_pending`, `cancel_pending_operator`); `revoke_operator` and `revoke_pauser` clear the matching pending key. Guardians can never repeat each other or hold a role key; the default key marks an empty slot. `initialize_protocol` is signed by the upgrade authority. See [Governance and keys](governance-and-keys.md). |
| SC02 | Business Logic Vulnerabilities | Numbered invariants tested after instructions. Claim caps bound what the operator can pay without an approval. A fake registration is voided by the operator and a fake filing is withdrawn by the protocol admin; a close is final ([Known limitations](known-limitations.md#deferred-features)). A redemption head worth 0 BRS is never filled; the owner cancels it or the protocol admin parks it, so the queue cannot stall. Both fills stop while the reserve is underwater. See [Invariants](invariants.md). |
| SC03 | Price Oracle Manipulation | The program reads no oracle: the settlement asset is valued at par and NAV comes from tracked balances. No other asset is priced. An external slot, inert until its parameters are set, counts at a value the protocol admin posts within bounds ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md), [ADR 0043](../decisions/0043-external-holdings-slot.md)). Fills carry the protocol admin's `nav_bounds` and an inline NAV-move guard. A priced asset, if one is ever built, is designed to use a price MUTAV reads itself, bounded by a rate band, an accrual corridor, staleness limits and floors and caps ([spec §7](../spec.md#7-price-safety), [ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md), Proposed). |
| SC04 | Flash Loan–Facilitated Attacks | NAV ignores raw balances, so a donation cannot move it. Deposits and redemptions are asynchronous and filled by the protocol admin in FIFO order, never in the same transaction as the request. |
| SC05 | Lack of Input Validation | Seeds and canonical bumps, owners, mints and token programs checked on every account. `set_protocol_config` and `set_reserve_config` bound every parameter. The mint guard refuses unsafe Token-2022 extensions and requires 6 decimals. |
| SC06 | Unchecked External Calls | CPIs only to the stored token program, with `transfer_checked`. `sweep_income` checks post-CPI balance deltas. Adapters are not built; their design runs them on a pinned program, with post-CPI reload and delta checks, and every adapter account required at every gate ([ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md)). |
| SC07 | Arithmetic Errors | u128 math with explicit rounding, always in the reserve's favour. Every deposit fill must mint more than 0 shares. No NAV-raising inflow while only the locked minimum shares exist (`NoSharesOutstanding`). |
| SC08 | Reentrancy Attacks | The program makes no CPI into an untrusted program. |
| SC09 | Integer Overflow and Underflow | Checked math (`MathOverflow`); overflow checks on in release builds; saturating writes only on the claim path, where a failure would block a payment. |
| SC10 | Proxy & Upgradeability Vulnerabilities | Upgrade authority on a separate multisig with a long time lock; verified builds; fixed layouts with append-only rules from the freeze; `idl-compat` in CI from the first release tag. The exit fallback, which would let holders leave before an upgrade takes effect, is not built. |

## Independent audit

An independent security audit is planned before the program reaches mainnet. Its scope is written in the [audit package](audit-package/scope.md); the auditor and the date are not chosen. The review each security level requires (internal, independent, full external audit) is set in the [security baseline](baseline.md#security-levels) (proposed). A loosening of a cap goes through the protocol admin multisig's time lock and then the program's config delay.

## Sources

- [Specification §14.5 Upgrade runbook](../spec.md#145-upgrade-runbook), [§14.7 Layout-stability tests](../spec.md#147-layout-stability-tests)
- [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml), [`release.yml`](../../.github/workflows/release.yml), [`fork.yml`](../../.github/workflows/fork.yml)
- [`tests/`](../../tests/), [`tests-fork/README.md`](../../tests-fork/README.md), [`clients/js/test/`](../../clients/js/test/), [`scripts/test/`](../../scripts/test/)
- [`scripts/check-no-keys.sh`](../../scripts/check-no-keys.sh), [`scripts/idl-compat.ts`](../../scripts/idl-compat.ts)
- [`Cargo.toml`](../../Cargo.toml) (release profile)
- [OWASP Smart Contract Top 10, 2026 edition](https://scs.owasp.org/sctop10/)
