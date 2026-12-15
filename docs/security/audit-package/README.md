# Audit package

This is the entry page for an external auditor of the MUTAV reserve program. It says what the audit target is, which pages to read and in which order.

> This page describes the program on `main`. What is deployed may differ. See [Status](../../status.md).

## Target

The target is the program on `main`, at a freeze commit that is not chosen yet. The scope page was recounted on the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb` (2026-12-15). The known-issues page was checked at `c02bc72`; the threat model's line references are still those of `d30b1e8`. All three are refreshed at the freeze.

What `main` holds:

- The layout pass ([#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187), merged 2026-12-10): ADRs 0033 to 0036, with ADR 0038 and the full ADR 0024 set. Internal audit #5 reviewed it.
- Built after internal audit #5: [ADR 0039](../../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md) (approved claim payments and `veto_approval`), [ADR 0040](../../decisions/0040-accept-operator-waits-the-config-delay.md) (a new operator waits the config delay), [ADR 0041](../../decisions/0041-multi-asset-reserves-by-default.md) (a settlement asset plus asset slots) and [ADR 0043](../../decisions/0043-external-holdings-slot.md) (the external holdings slot, built and inert until its parameters are set). ADR 0039 and ADR 0040 merged in #202. ADR 0041 merged in #205, after the fixes of the last internal audit (#203); its valuation rules and ADR 0043 are #211. [ADR 0044](../../decisions/0044-guardians-may-revoke-the-operator.md) (guardians may revoke the operator) is #PRNUM.
- Accepted and not built: [ADR 0042](../../decisions/0042-brl-stablecoins-held-directly.md) (BRL stablecoins held directly).

Every pull request that changed the program since the v1 devnet program, including those after internal audit #5, is listed in [Status: what changed since v1](../../status.md#what-changed-since-v1).

## Files

| File | What it is |
|---|---|
| [Scope](scope.md) | What is in and out of scope, sizes and how they were counted, build and test commands, and where we want the auditor to look hardest. |
| [Threat model](threat-model.md) | Actors, assets and trust assumptions; per actor what it can and cannot do, mapped to program constraints (`file:line`); the off-chain trust boundary. |
| [Known issues](known-issues.md) | One table of every known finding, with source, severity, status and link. |

## Reading order

1. [Status](../../status.md), for which program runs where and the two program names these docs use.
2. [Scope](scope.md), for the size and the focus areas.
3. [Specification](../../spec.md), the source of truth for accounts, instructions, invariants and caps.
4. [Program reference](../../technical-resources/program-reference.md) and [Accounts](../../architecture/accounts.md), for every instruction with its signer, and every account with its seeds and size.
5. [Known limitations](../known-limitations.md), for what is deliberately not built and the accepted deviations.
6. [Authority model and security baseline](../baseline.md), then [Governance and keys](../governance-and-keys.md) and the [Threat model](threat-model.md). The baseline is still Proposed ([ADR 0031](../../decisions/0031-chain-neutral-authority-model-and-security-levels.md)); its first lines say which parts this package relies on.
7. [Invariants](../invariants.md) and [Upgrades and layout](../../architecture/upgrades-and-layout.md).
8. [Known issues](known-issues.md), so known findings are not reported twice.
9. [Prior-audit checklist](../prior-audit-checklist.md), a dated input: findings from other protocols' audits mapped to MUTAV code paths.
10. The [glossary](../../introduction/glossary.md) whenever a term is unclear, and the [decisions](../../meta/decisions.md) behind any rule.

Supporting pages: [Verify a proposal](../verify-proposal.md), [Signing ceremony](../signing-ceremony.md), [Governance watch](../governance-watch.md), [Incident response](../incident-response.md), [Compute units](../../technical-resources/compute-units.md).

## Reviews so far

None is an independent audit. The dated reports, with the commit each covered, are indexed in [`docs/reviews/`](../../reviews/README.md). The review cycle, and the steps that index does not list (an outside review, the pre-audit triage and a whole-repo audit), are in [Reviews and audits](../reviews-and-audits.md).
