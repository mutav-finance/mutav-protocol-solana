# Table of contents

* [MUTAV documentation](README.md)
* [Status](status.md)

## Introduction

* [What is MUTAV](introduction/what-is-mutav.md)
* [How it works](introduction/how-it-works.md)
* [Transparency](introduction/transparency.md)
* [Glossary](introduction/glossary.md)

## For rental agencies

* [For rental agencies](for-agencies/README.md)
* [Guarantee lifecycle](for-agencies/guarantee-lifecycle.md)
* [Claims](for-agencies/claims.md)
* [Guarantee fees](for-agencies/fees.md)

## For capital providers

* [For capital providers](for-capital-providers/README.md)
* [Deposits and redemptions](for-capital-providers/deposits-and-redemptions.md)
* [Share value](for-capital-providers/share-value.md)
* [Risks](for-capital-providers/risks.md)

## Reserve framework

* [Reserve framework](reserve-framework/README.md)
* [Coverage model](reserve-framework/coverage-model.md)
* [Assets and income](reserve-framework/assets-and-income.md)
* [Unsolicited money](reserve-framework/unsolicited-money.md)
* [Parameters](reserve-framework/parameters.md)

## Architecture

* [Architecture](architecture/README.md)
* [Components](architecture/components.md)
* [Accounts](architecture/accounts.md)
* [Money flows](architecture/money-flows.md)
* [State machines](architecture/state-machines.md)
* [Roles and trust](architecture/roles-and-trust.md)
* [Upgrades and layout](architecture/upgrades-and-layout.md)

## Technical resources

* [Technical resources](technical-resources/README.md)
* [Program reference](technical-resources/program-reference.md)
* [Configuration and reference](technical-resources/configuration-and-reference.md)
* [Math reference](technical-resources/math-reference.md)
* [Compute units](technical-resources/compute-units.md)
* [Client SDK](technical-resources/client-sdk.md)
* [Deployment and operations](technical-resources/deployment-and-operations.md)
* [Simulation](technical-resources/simulation.md)

## Security

* [Security and verification](security/README.md)
* [Governance and keys](security/governance-and-keys.md)
* [Authority model and security baseline](security/baseline.md)
* [Invariants](security/invariants.md)
* [Verify a proposal](security/verify-proposal.md)
* [Signing ceremony](security/signing-ceremony.md)
* [Governance watch](security/governance-watch.md)
* [Incident response](security/incident-response.md)
* [Reviews and audits](security/reviews-and-audits.md)
* [Known limitations](security/known-limitations.md)
* [Prior-audit checklist](security/prior-audit-checklist.md)
* [Audit package](security/audit-package/README.md)
  * [Scope](security/audit-package/scope.md)
  * [Threat model](security/audit-package/threat-model.md)
  * [Known issues](security/audit-package/known-issues.md)

## Reviews

* [Security reviews](reviews/README.md)
  * [Internal security audit #2 (2026-10)](reviews/2026-10-internal-audit-2.md)
  * [Pre-devnet security review (2026-10)](reviews/2026-10-pre-devnet-review.md)
  * [Design review: `adjust_cover` (2026-11-28)](reviews/2026-11-28-adjust-cover-design-review.md)
  * [Internal security audit #3 (2026-12)](reviews/2026-12-internal-audit-3.md)
  * [Internal audit #4, scale to 200,000 contracts (2026-12)](reviews/2026-12-internal-audit-4-scale.md)
  * [Internal audit #5, the layout pass (2026-12)](reviews/2026-12-internal-audit-5.md)

## Reference

* [Specification](spec.md)
* [Decisions index](meta/decisions.md)
* [Open questions](meta/open-questions.md)
* [Sources](meta/sources.md)
* [Writing these docs](meta/writing-docs.md)

## Decisions

* [ADR 0001: Record architecture decisions](decisions/0001-record-architecture-decisions.md)
* [ADR 0002: One core program plus adapter programs with capped sub-authorities](decisions/0002-core-program-and-capped-adapters.md)
* [ADR 0003: Claim payments operated by MUTAV through a whitelisted payments account](decisions/0003-payments-operated-by-mutav.md)
* [ADR 0004: NAV computed on-chain with internal accounting, provisions at filing and bounded prices](decisions/0004-onchain-nav-internal-accounting.md)
* [ADR 0005: Solvency gate scope: capital flows and new guarantees, never claim payments](decisions/0005-solvency-gate-scope.md)
* [ADR 0006: Per-lease coverage stored as absolute amounts](decisions/0006-per-lease-absolute-coverage.md)
* [ADR 0007: MUTAV's fee take goes directly to the treasury](decisions/0007-fee-take-direct-to-treasury.md)
* [ADR 0008: One capital flow for everyone; FIFO deposits; pause never blocks claims](decisions/0008-uniform-capital-flow-and-pause-scope.md)
* [ADR 0009: Guarantee fees, MUTAV operation and MUTAV's reserve share are separate flows](decisions/0009-separate-mutav-money-flows.md)
* [ADR 0010: Partial fills at the head of the redemption queue](decisions/0010-partial-fills-at-queue-head.md)
* [ADR 0011: Phase-2 instant exit, earmark-aware solvency and upgrade readiness](decisions/0011-phase2-instant-exit-and-upgrade-readiness.md)
* [ADR 0012: Guarantees aligned with a limited fiança onerosa](decisions/0012-fianca-aligned-guarantee-lifecycle.md)
* [ADR 0014: `pay_claim` bound with concurrent filings on one leg](decisions/0014-pay-claim-bound-with-concurrent-filings.md)
* [ADR 0015: Admin clear for the NAV-move halt](decisions/0015-admin-clear-fulfil-halt.md)
* [ADR 0016: Coverage ratio below 1.0, with a 0.10 floor and a provisions term](decisions/0016-coverage-ratio-below-one.md)
* [ADR 0017: BRS income intake: an income inbox and `sweep_income`](decisions/0017-brs-income-intake.md)
* [ADR 0018: BRS-only pilot reserve; assets expand through adapters](decisions/0018-brs-only-pilot-reserve.md)
* [ADR 0019: v1 layout for the devnet release](decisions/0019-v1-layout-for-the-devnet-release.md)
* [ADR 0020: Operator/admin separation and operator-compromise recovery](decisions/0020-operator-admin-separation-and-recovery.md)
* [ADR 0021: Claims: approval, amendment and exact payment](decisions/0021-claims-approval-amendment-exact-payment.md)
* [ADR 0022: Coverage: stress buffer and underwater reserve](decisions/0022-coverage-stress-buffer-underwater-reserve.md)
* [ADR 0023: Capital flows and exit rights](decisions/0023-capital-flows-and-exit-rights.md)
* [ADR 0024: Unsolicited money and backstop contributions](decisions/0024-unsolicited-money-and-backstop.md)
* [ADR 0025: Exit fallback: a cooldown exit after `max_queue_wait_secs`](decisions/0025-exit-fallback-cooldown-exit.md)
* [ADR 0026: Program simplification for the freeze](decisions/0026-program-simplification-for-the-freeze.md)
* [ADR 0027: Multi-asset adapters, liquidity floor and rebalancing](decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md)
* [ADR 0028: Pilot parameters](decisions/0028-pilot-parameters.md)
* [ADR 0029: Claims and capital rules in the program](decisions/0029-claims-and-capital-rules-in-the-program.md)
* [ADR 0030: The admin's cancel parks the request](decisions/0030-admin-cancel-parks-the-request.md)
* [ADR 0031: Chain-neutral authority model and security levels](decisions/0031-chain-neutral-authority-model-and-security-levels.md)
* [ADR 0032: The yearly rent adjustment raises a guarantee's cover](decisions/0032-yearly-rent-adjustment-raises-cover.md)
* [ADR 0033: Segmented reserves](decisions/0033-segmented-reserves.md)
* [ADR 0034: Role split hardening](decisions/0034-role-split-hardening.md)
* [ADR 0035: Products: guarantee types on-chain](decisions/0035-products-guarantee-types-on-chain.md)
* [ADR 0036: Lean generic guarantee registry: closable records and agency books](decisions/0036-lean-generic-guarantee-record-and-lifecycle.md)
* [ADR 0037: The program stays on Anchor through the layout reset and the external audit](decisions/0037-program-framework-stays-on-anchor.md)
* [ADR 0038: Pre-audit gate hardening in the layout pass](decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md)
* [ADR 0039: Approved claim payments count in the 31-day window but skip the automatic-claim cap](decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)
* [ADR 0040: `accept_operator` waits the config delay, with a veto](decisions/0040-accept-operator-waits-the-config-delay.md)
* [ADR 0041: Multi-asset reserves by default](decisions/0041-multi-asset-reserves-by-default.md)
* [ADR 0042: BRL stablecoins held directly](decisions/0042-brl-stablecoins-held-directly.md)
* [ADR 0043: External holdings slot](decisions/0043-external-holdings-slot.md)
* [ADR 0044: Guardians may revoke the operator](decisions/0044-guardians-may-revoke-the-operator.md)
* [ADR 0045: The settlement floor is checked after each redemption fill](decisions/0045-settlement-floor-after-each-fill.md)

## Research

* [Research](research/README.md)
  * [Eviction and exit costs in South Brazil](research/brazil-eviction-and-exit-costs.md)
  * [BRL currencies on Solana](research/brl-currencies-on-solana.md)
  * [Coverage-gated reserves: Ensuro already gates issuance; MUTAV adds proof](research/coverage-gate-benchmarks.md)
  * [Guarantee account space](research/guarantee-account-space.md)
  * [Keep claims liquid, price TESOURO at source](research/multi-asset-vaults-on-solana.md)
  * [MUTAV on Pinocchio: what the reserve program would look like](research/mutav-on-pinocchio-architecture.md)
  * [Map every official Solana standard to MUTAV](research/official-solana-standards-catalogue.md)
  * [On-chain data cost: pre-layout-pass vs the shipped layout](research/onchain-data-cost-model.md)
  * [Copy the ledgers, not the governance mistakes](research/onchain-exposure-and-claims-registries.md)
  * [OnRe (ONyc) as a comparable](research/onre-comparable.md)
  * [Redemption economics: partial head fills and phase-2 instant exit](research/redemption-economics.md)
  * [Rent adjustment and guarantee cover](research/rent-adjustment-and-cover.md)
  * [Self-burned shares and the locked minimum](research/self-burned-shares-and-the-locked-minimum.md)
  * [Solana audit stack for MUTAV (late 2026)](research/solana-audit-stack.md)
  * [Solana landscape and stack](research/solana-landscape-and-stack.md)
  * [Anchor holds the vaults, Pinocchio the hot paths](research/solana-tvl-and-volume-by-pattern.md)
  * [Solana vault swap paths: bound the swap outcome, never the route](research/solana-vault-swap-paths.md)
  * [Upgrade readiness: adding partial fills and instant exit to a live reserve](research/upgrade-readiness.md)
  * [Function-by-function comparison: OnRe, Kamino kVault, Solana Foundation vault standard, SVS and Voltr vs MUTAV](research/vault-function-comparison.md)

## Dated documents

* [Litepaper](litepaper.md)
* [Brazil pilot paper](pilot/brazil-pilot.md)
* [Plan (historical)](plan.md)
* [Provenance](provenance.md)
* [Demo](demo/README.md)
