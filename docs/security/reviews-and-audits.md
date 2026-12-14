# Reviews and audits

This page lists the verification that exists for the mutav program, its client and the pilot app, and the reviews planned before devnet and before mainnet.

> **Status.** The program is unaudited. Its internal reviews are listed below, and their reports are in [`docs/reviews/`](../reviews/README.md). Reports written before the layout pass ([#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187)) are published as dated history; the current status of their findings is in the audit package's [known issues](audit-package/known-issues.md). An independent audit is planned before mainnet; its auditor and date are not yet chosen (see [open questions](../meta/open-questions.md#possible-improvements)).

## Test suites

| Suite | Tooling | What it covers | Where |
|---|---|---|---|
| Program integration tests | LiteSVM | Each instruction's happy path, its errors, and the gate and cap edge cases: initialize, config, roles and pause, guarantees, claims, fees, income, the capital queues, the coverage gate, under-coverage, refresh, freeze detection, mint guard, rounding, events. | [`tests/tests/`](../../tests/tests/) |
| Property tests | `proptest` inside LiteSVM | Randomised checks, among them that `pay_claim` is never refused by the coverage gate or under-coverage, and rounding in the reserve's favour. | [`tests/tests/claims.rs`](../../tests/tests/claims.rs), [`tests/tests/rounding.rs`](../../tests/tests/rounding.rs) |
| Invariant checks | LiteSVM | The specification's invariants asserted after instructions. See [Invariants](invariants.md). | [`tests/tests/claim_invariants.rs`](../../tests/tests/claim_invariants.rs) and the suites above |
| Layout tests | LiteSVM and Borsh | Golden v1 layouts, v1 to v2 carve decoding, padding preservation, padding zero at init, version guard. | [`tests/tests/layout/`](../../tests/tests/layout/), [`padding.rs`](../../tests/tests/padding.rs), [`version_guard.rs`](../../tests/tests/version_guard.rs) |
| Compute units | LiteSVM | A full fill batch fits the default compute budget. A regression guard. | [`tests/tests/compute.rs`](../../tests/tests/compute.rs) |
| Client tests | `bun test` | Math parity with the program through shared vectors, PDA derivation, instruction encoding, reads, previews, allowlist proofs, and a no-keys check. | [`clients/js/test/`](../../clients/js/test/), [`tests/fixtures/client/`](../../tests/fixtures/client/) |
| Script tests | `bun test` | Deploy and release script checks: cluster, config, Squads multisig, IDL compatibility, upgrade proposal. | [`scripts/test/`](../../scripts/test/) |
| App tests | Vitest, Playwright | Unit tests (including guards, cluster checks, simulator parity and a forbidden-words scan of UI copy). A Playwright smoke test runs locally against its own validator. | [`app/lib/__tests__/`](../../app/lib/__tests__/), [`app/e2e/`](../../app/e2e/) |
| Fork tests | Surfpool | A happy path against a local fork of devnet, with the real BRS mint. On demand only; nothing is sent to devnet. | [`tests-fork/`](../../tests-fork/) |

Each change in the pre-devnet fix waves adds its tests first, including the operator-compromise and recovery paths, which are proven in LiteSVM. Devnet is used for manual demonstration only.

## Layout fixtures and the freeze

Every program-owned account has a fixed layout with zeroed padding at the end. New fields are carved from the front of the padding and must read zero as the safe default.

- Golden fixtures live in [`tests/fixtures/layout/v1/`](../../tests/fixtures/layout/v1/). The tests check sizes, field offsets, and that v1 bytes decode under the current structs.
- The fixtures are regenerated one last time for the devnet release layout ([ADR 0019](../decisions/0019-v1-layout-for-the-devnet-release.md)). From the first devnet deploy, v1 is frozen. Every later change is a carve from padding or a new account, checked against the v1 fixtures.
- At devnet and mainnet launch, live accounts are dumped into the fixtures and decoded in CI.

See [specification §14.2](../spec.md#142-padding-and-version) and [§14.7](../spec.md#147-layout-stability-tests).

## CI gates

Every pull request to `main` runs [`ci.yml`](../../.github/workflows/ci.yml). A pull request merges only when it is green.

| Gate | Fails when |
|---|---|
| `cargo fmt --check` | Rust formatting differs. |
| `anchor build` | The program does not build. |
| `cargo test -p mutav-tests` | Any LiteSVM, property or layout test fails. |
| Codama client regeneration | The generated client in `clients/js` differs from the committed one. |
| Client typecheck and tests | Types or math parity, PDAs, encoding or reads fail. |
| No-keys check | [`scripts/check-no-keys.sh`](../../scripts/check-no-keys.sh) finds a secret-key or signing API in the client source. |
| Script tests and typecheck | A deploy or release script check fails. |
| App lint, typecheck, unit tests and build | The pilot app fails any of them. |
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
    A5 --> P["Review reports published<br/>older ones as dated history"]
```

| Step | Scope | Status |
|---|---|---|
| Adversarial review (2026-10-09) | Five read-only reviews in parallel: program account checks and roles; program economics and math; program queues, lifecycle and layout; client and scripts; pilot app. Every proposed fix was tagged as code, ADR, spec or runbook. | Done. All decisions taken. [Report](../reviews/2026-10-pre-devnet-review.md) (55 findings, at `f30664a`), published 2026-12-11 as dated history. |
| Whole-protocol review (2026-10-10) | Findings from three published audits of a comparable Solana program, mapped to MUTAV by vulnerability class, plus an area-by-area design comparison. | Done. Two-step role and admin handover, guardians, two multisigs and open owner cancels under pause were adopted from it. |
| OWASP Smart Contract Top 10 (2026) pass | The target design checked against each category. | Done. Its decisions are part of the design on these pages. |
| Simplification review (2026-10-10) | The planned v1 checked against Solana and Anchor guidance (transaction size, Borsh enum evolution, `init_if_needed`, sealevel attacks) to remove state the pilot does not use before the freeze. | Done. Recorded in [ADR 0026](../decisions/0026-program-simplification-for-the-freeze.md). |
| Fix wave | Bounded pull requests, each with tests first, an ADR and spec update for every economic change, and a regenerated client for every IDL change. | In progress. |
| Internal security audit #1 (2026-10-11) | A fresh review of the fixed code before deploy. | Done: the Wave 1 review (five finders plus verifiers). Its fixes landed in #51, #52, #54 and #58; the High finding is ADR 0030. Follow-ups #55 and #56 are open (see [known issues](audit-package/known-issues.md), `A1-`). Corrected by audit #2, which found the impact of the deferred claim reversals understated (NEW-R1-1). |
| Internal security audit #2 (2026-10-29) | The deployed program and client (`46ca747` to `833c114`, live on devnet as `v1.0.0-devnet`, unchanged at `893f3a9`) and the app, scripts and CI (`46ca747` to `893f3a9`). Four read-only finders: program logic under a compromised operator or protocol admin; refactor equivalence of #50, #60 and #61 and the fixes #53, #54 and #58; app server and signing; scripts, CI, supply chain and verifiability. Internal, not independent; no tests or builds were run. | 30 findings: 0 Critical, 0 High, 6 Medium, 15 Low, 9 Informational. [Report](../reviews/2026-10-internal-audit-2.md), published 2026-12-11 as dated history; current status in [known issues](audit-package/known-issues.md) (`A2-`). |
| Internal security audit #3 (2026-12-01) | A light review before merge of PR #129 (`feat/adjust-cover`, the yearly cover adjustment of ADR 0032) at `23d9ce4`, a PR branch and not the deployed bytes: new program logic, equivalence of touched code, app, scripts and CI. [Report](../reviews/2026-12-internal-audit-3.md). | Final; all 17 findings fixed in PR #129. |
| Outside security review (2026-12-03) | An outside reviewer (ThallesP) at `d196e12`: program, SDK, pilot app, governance, release and CI tooling. Program findings reproduced with LiteSVM. Index: [#156](https://github.com/mutav-finance/mutav-protocol-solana/issues/156). | 17 findings (6 Medium, 8 Low, 3 Info after triage), no way to take or lock reserve funds. Triaged 2026-12-05; governance-tooling and demo fixes first. The program findings #139 to #143 and part of #144 are fixed ([#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187), `d30b1e8`, ADR 0038). Fixed since: #145 and #146 (#170), #149 (#180), #150 (#168), #151 (#182, the rest in #195), #152 (#171); partly fixed: #147 (item 1, #169) and #154 (#171). 11 fixed, 3 partly fixed, 3 open. |
| Internal audit #4 (2026-12-06), scale | A scale review for 200,000 contracts signed in five years and about 100,000 active guarantees: `main` at `5ed7769` and the layout pass (ADRs 0033–0036) at `55ffbe9`, plus the pilot app, governance watch, client and the mutav-app operator path. Write contention, bounded cost, rent, fees, off-chain reads, CPI depth and operator throughput; not a logic review. [Report](../reviews/2026-12-internal-audit-4-scale.md). | 38 findings (3 Medium, 24 Low, 11 Informational). Published 2026-12-11 as dated history. All three Mediums (#172 to #174) were fixed in the layout pass (#187); current status in [known issues](audit-package/known-issues.md) (`A4-`). |
| Internal audit #5 (2026-12-09), the layout pass | The full review after the layout pass of ADRs 0033–0036 and 0038: PR #187 (`feat/layout-pass`) at `41c854d` against `main` `5ed7769`, a PR branch and not the deployed bytes. Four read-only finders: registry and claim money path; config, roles and capital; client and pilot app; scripts, governance, release and CI. Mediums verified by code trace; nothing built or run. An internal review, not an independent audit. [Report](../reviews/2026-12-internal-audit-5.md). | Final; merged with its fixes in [#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187) (`d30b1e8`, 2026-12-10). Of 30 findings (4 Medium, 15 Low, 11 Informational), 26 are fixed, including all four Mediums and S-R4-3 (closed by #170 after the merge); two are partly fixed (NEW-P2-2 and AV-P2-4, re-checked 2026-12-14); two stay open (AV-P1-1 and AV-P1-2, Informational). The follow-up review's 14 findings and the delta re-review's 4 are fixed. See [known issues](audit-package/known-issues.md). |
| Review reports | Published in [`docs/reviews/`](../reviews/README.md). Reports written before the layout pass (#187, 2026-12-10) describe the code at the commit each reviewed and are kept as dated history; the current status of their findings is in [known issues](audit-package/known-issues.md). | Published. |

These pages describe the current design. Each report describes the code at the commit it reviewed.

## OWASP Smart Contract Top 10 (2026) as a checklist

The [OWASP Smart Contract Top 10](https://scs.owasp.org/sctop10/) is used as a checklist in every review. The table shows how the design addresses each category.

| ID | Category | How the design addresses it |
|---|---|---|
| SC01 | Access Control Vulnerabilities | Distinct roles checked with `has_one` and signer constraints. Two-step handover for every role and the admin. Pending keys expire after 72 hours and can be cancelled (`cancel_pending`); `revoke_operator` and `revoke_pauser` clear the matching pending key. Guardians can never repeat each other or hold a role key; the default key marks an empty slot. `initialize` is signed by the upgrade authority. See [Governance and keys](governance-and-keys.md). |
| SC02 | Business Logic Vulnerabilities | Numbered invariants tested after instructions. Claim caps bound the operator's irreversible power. Registry actions are reversible (fully once the Wave 2 claim instructions ship). A redemption head worth 0 BRS is never filled; the owner cancels it or the admin parks it, so the queue cannot stall. Both fills stop while the reserve is underwater. See [Invariants](invariants.md). |
| SC03 | Price Oracle Manipulation | v1 reads no oracle: BRS is valued at par and NAV comes from tracked balances. Fills carry admin `nav_bounds` and an inline NAV-move guard. A later priced asset uses a price MUTAV reads itself, bounded by a rate band, an accrual corridor, staleness limits and admin floors and caps ([spec §7](../spec.md#7-price-safety), [ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md), Proposed). |
| SC04 | Flash Loan–Facilitated Attacks | NAV ignores raw balances, so a donation cannot move it. Deposits and redemptions are asynchronous and filled by the admin in FIFO order, never in the same transaction as the request. |
| SC05 | Lack of Input Validation | Seeds and canonical bumps, owners, mints and token programs checked on every account. `set_config` bounds every parameter. The mint guard refuses unsafe Token-2022 extensions and requires 6 decimals. |
| SC06 | Unchecked External Calls | CPIs only to the stored token program, with `transfer_checked`. `sweep_income` checks post-CPI balance deltas. Adapters, when added, run on a pinned program, with post-CPI reload and delta checks, and every adapter account required at every gate ([ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md)). |
| SC07 | Arithmetic Errors | u128 math with explicit rounding, always in the reserve's favour. Every deposit fill must mint more than 0 shares. No NAV-raising inflow while no shares exist (`NoSharesOutstanding`). |
| SC08 | Reentrancy Attacks | v1 makes no CPI into an untrusted program. The vault authority is never passed into an adapter CPI. |
| SC09 | Integer Overflow and Underflow | Checked math (`MathOverflow`); overflow checks on in release builds; saturating writes only on the claim path, where a failure would block a payment. |
| SC10 | Proxy & Upgradeability Vulnerabilities | Upgrade authority on a separate multisig with a long time lock; verified builds; frozen layouts with append-only rules; `idl-compat` in CI; the exit fallback lets holders leave before an upgrade takes effect, once built. |

## Independent audit

An independent security audit is planned before mainnet. The auditor, scope and date are not yet chosen. The review each security level requires (internal, independent, full external audit) is set in the [security baseline](baseline.md#security-levels) (proposed). The mainnet pilot stays capped, and caps are raised only through time-locked admin proposals.

## Sources

- [Specification §14.5 Upgrade runbook](../spec.md#145-upgrade-runbook), [§14.7 Layout-stability tests](../spec.md#147-layout-stability-tests)
- [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml), [`release.yml`](../../.github/workflows/release.yml), [`fork.yml`](../../.github/workflows/fork.yml)
- [`tests/`](../../tests/), [`tests-fork/README.md`](../../tests-fork/README.md), [`clients/js/test/`](../../clients/js/test/), [`scripts/test/`](../../scripts/test/)
- [`scripts/check-no-keys.sh`](../../scripts/check-no-keys.sh), [`scripts/idl-compat.ts`](../../scripts/idl-compat.ts)
- [`Cargo.toml`](../../Cargo.toml) (release profile)
- [`SECURITY.md`](../../SECURITY.md)
- [Open questions and possible improvements](../meta/open-questions.md)
- [OWASP Smart Contract Top 10, 2026 edition](https://scs.owasp.org/sctop10/)
- [LiteSVM](https://github.com/LiteSVM/litesvm), [Surfpool](https://surfpool.run/), [solana-verify](https://github.com/Ellipsis-Labs/solana-verifiable-build)

## Decisions

- [ADR 0001: Record architecture decisions](../decisions/0001-record-architecture-decisions.md)
- [ADR 0011: Phase-2 instant exit and upgrade readiness](../decisions/0011-phase2-instant-exit-and-upgrade-readiness.md) (layout rules, feature flags, upgrade runbook)
- [ADR 0019: v1 layout for the devnet release](../decisions/0019-v1-layout-for-the-devnet-release.md)
- [ADR 0020: Operator/admin separation and operator-compromise recovery](../decisions/0020-operator-admin-separation-and-recovery.md)
- [ADR 0025: Exit fallback: a cooldown exit after `max_queue_wait_secs`](../decisions/0025-exit-fallback-cooldown-exit.md)
- [ADR 0026: Program simplification for the freeze](../decisions/0026-program-simplification-for-the-freeze.md)
- [ADR 0027: Multi-asset adapters, liquidity floor and rebalancing](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) (Proposed)
- [ADR 0029: Claims and capital rules in the program](../decisions/0029-claims-and-capital-rules-in-the-program.md)
- [ADR 0031: Chain-neutral authority model and security levels](../decisions/0031-chain-neutral-authority-model-and-security-levels.md) (Proposed)
