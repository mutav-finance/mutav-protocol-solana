# Audit package

What an external auditor needs to start on the MUTAV reserve program: the scope, the threat model, every known issue, and the reviews done so far.

> **Target: `<freeze commit, TBD>`**, the program after the layout pass (ADRs 0033 to 0036, with ADR 0038 and the full ADR 0024 set), merged to `main` as `d30b1e8` ([#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187), 2026-12-10) and not yet tagged. These pages were written against `aec39e0`, brought up to `d30b1e8`, and are refreshed at the freeze.

## Files

| File | What it is |
|---|---|
| [Scope](scope.md) | What is in and out of scope, sizes and how they were counted, build and test commands, the deployment model, and where we want the auditor to look hardest. |
| [Threat model](threat-model.md) | Actors, assets and trust assumptions; per actor what it can and cannot do, mapped to program constraints (`file:line`); the off-chain trust boundary. |
| [Known issues](known-issues.md) | One table of every known finding, with source, severity, status and link. |

## Reading order

1. [Scope](scope.md), for the size and the focus areas.
2. [Specification](../../spec.md), the source of truth for accounts, instructions, invariants and caps, and [Known limitations](../known-limitations.md), for what is deliberately not built and the accepted deviations of the layout pass.
3. [Authority model and security baseline](../baseline.md), then the [Threat model](threat-model.md).
4. [Invariants](../invariants.md) and [Upgrades and layout](../../architecture/upgrades-and-layout.md).
5. [Known issues](known-issues.md), so known findings are not reported twice.
6. The [glossary](../../introduction/glossary.md) whenever a term is unclear, and the [decisions](../../meta/decisions.md) behind any rule.

Supporting pages: [Governance and keys](../governance-and-keys.md), [Verify a proposal](../verify-proposal.md), [Signing ceremony](../signing-ceremony.md), [Governance watch](../governance-watch.md), [Incident response](../incident-response.md), [Compute units](../../technical-resources/compute-units.md).

## Reviews index

The review cycle and the status of each step are in [Reviews and audits](../reviews-and-audits.md); the reports are indexed in [`docs/reviews/`](../../reviews/README.md). None is an independent audit.

| Date | Review | Commit | Report |
|---|---|---|---|
| 2026-10-09 to 2026-10-10 | Pre-devnet adversarial review (55 findings) | `f30664a` | [Report](https://github.com/mutav-finance/mutav-protocol-solana/blob/ab843408f4c2341f2cfd83acc5f2be2b1e109abf/docs/reviews/2026-10-pre-devnet-review.md), unmerged ([#94](https://github.com/mutav-finance/mutav-protocol-solana/pull/94)) |
| 2026-10-11 | Internal security audit #1 (Wave 1) | `46ca747` | No standalone report; fixes in #51, #52, #54, #58 |
| 2026-10-29 | Internal security audit #2 (30 findings) | see report | [Report](https://github.com/mutav-finance/mutav-protocol-solana/blob/81682c6df41846c716f8f265f2019154cde35b6a/docs/reviews/2026-10-internal-audit-2.md), unmerged ([#105](https://github.com/mutav-finance/mutav-protocol-solana/pull/105)) |
| 2026-11-28 | Design review of `adjust_cover` | `8b418e4` | [Report](../../reviews/2026-11-28-adjust-cover-design-review.md) |
| 2026-12-01 | Internal security audit #3 (17 findings) | `23d9ce4` | [Report](../../reviews/2026-12-internal-audit-3.md) |
| 2026-12-03 | Outside security review of `d196e12` (17 issues, triaged 2026-12-05) | `d196e12` | Issues [#139 to #155](https://github.com/mutav-finance/mutav-protocol-solana/issues/156), recorded in [#167](https://github.com/mutav-finance/mutav-protocol-solana/pull/167) |
| 2026-12-06 | Internal audit #4, scale to 200,000 contracts (38 findings) | see report | [Report](https://github.com/mutav-finance/mutav-protocol-solana/blob/99eac8ae3c13537b4683d4432f0bdf1ae18001d2/docs/reviews/2026-12-internal-audit-4-scale.md), draft ([#175](https://github.com/mutav-finance/mutav-protocol-solana/pull/175)) |
| 2026-12-09 | Internal audit #5, the layout pass at `869d401` (30 findings: 4 Medium, 15 Low, 11 Info) | `869d401` | [Report](../../reviews/2026-12-internal-audit-5.md), with its follow-up review and delta re-review; merged with the fixes in [#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187) |
