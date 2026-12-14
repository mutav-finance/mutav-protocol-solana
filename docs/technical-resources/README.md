# Technical resources

Reference material for integrators, auditors and the people who run the MUTAV reserve program on Solana. These pages describe the **devnet binary** of the `mutav` program, layout v1, as on `main`. Features planned for later upgrades are marked as such: they are not in the binary.

> **Since the layout pass (merged 2026-12-10):** this page describes the deployed devnet binary (`v1.0.0-devnet`, layout v1). The program on `main` replaces `VaultConfig` with a `ProtocolConfig` and one `ReserveConfig` per reserve, and adds products, agency books, closable records and delayed config changes ([ADRs 0033–0036 and 0038](../meta/decisions.md#architecture-decision-records)). Until this page is rewritten, the [specification](../spec.md) is the reference for that program.

> Unaudited software. The program is live on devnet as [`GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV`](https://explorer.solana.com/address/GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV?cluster=devnet), the pilot demo reserve (test activity is visible); see [Configuration and reference](configuration-and-reference.md). Where a value is chosen at deploy time or is still open, these pages say so instead of guessing.

## Pages

Read them in this order.

| Page | What it covers |
|---|---|
| [Configuration and reference](configuration-and-reference.md) | Program ID, mints, token programs, every PDA with its seeds and devnet address, authorities, devnet parameters, program constants and account sizes. |
| [Program reference](program-reference.md) | Every instruction of the devnet binary, grouped by signer: arguments, key rules, errors, effects and events, plus the planned instructions of later upgrades, marked as such. The signer and pause matrix, the event list and the error list. |
| [Math reference](math-reference.md) | Coverage quantities (stable assets, required coverage, surplus, free capital), the underwater rule, NAV and share pricing, fee and income splits, the NAV-move guard, fill bounds and the sliding claim window, each with its rounding direction. |
| [Client SDK](client-sdk.md) | `@mutav-finance/mutav-protocol-solana`: PDAs, reads, the math mirror, previews and instruction composers. It composes unsigned transactions only. |
| [Deployment and operations](deployment-and-operations.md) | The guarded devnet deploy flow, post-deploy verification, upgrades, the `refresh` crank, monitoring and the runbooks. |
| [Compute units](compute-units.md) | What each instruction costs at `opt-level = "z"` and `3`, directly and through Squads, and the `SetComputeUnitLimit` each composed transaction carries. |
| [FAQ](faq.md) | Short answers to the questions integrators and reviewers ask most. |

## The system in one picture

```mermaid
flowchart LR
  subgraph Signers
    A[Reserve admin<br/>Squads multisig]
    O[Operator<br/>hot key]
    P[Pauser and guardians]
    I[Capital provider<br/>own wallet]
    X[Anyone]
  end
  subgraph Program["mutav program"]
    C[VaultConfig / VaultState]
    G[Guarantee and<br/>ClaimFiling records]
    Q[Deposit and redeem<br/>requests]
  end
  subgraph Accounts["Token accounts owned by the vault authority PDA"]
    R[reserve]
    PD[pending_deposits]
    PR[pending_redemptions]
    CL[claims]
    U[unsolicited]
    IN[income inbox]
  end
  A -->|caps, roles, fills, cancels| C
  O -->|guarantees, fees, income, claims| G
  P -->|pause| C
  I -->|requests, cancels, claims| Q
  X -->|refresh, advance_queue_head| C
  R -->|pay_claim| PAY[MUTAV payments account]
```

The operator runs the guarantee and claim cycle. The reserve admin sets ceilings and fills the capital queues. The pauser and the guardians can stop capital flows and new guarantees at once. Anyone can run the cranks that need no judgment.

## Conventions used on these pages

| Convention | Meaning |
|---|---|
| Amounts | BRS base units. BRS has 6 decimals and is valued 1 BRS = R$1, so `1_000_000` base units = R$1. |
| bps | Basis points. `10_000` bps = 100%. |
| NAV scale | NAV per share and prices are fixed point with scale `10^9`. |
| `c` | The coverage ratio, `coverage_ratio_bps / 10_000`. |
| Rounding | Always in the reserve's favour: down for what the reserve pays or mints, up for what it requires or is owed. |
| "Later upgrade" | An instruction or rule decided in an ADR but not in the devnet binary. The code and the generated client are the reference for what is built. |
| "Set at deploy" | An address or value chosen during the devnet deploy. |
| Open items | Undecided values and deferred features are collected in [Open questions and possible improvements](../meta/open-questions.md). |

## What these pages do not cover

- Business rules, the guarantee product and the agency workflow. See the [litepaper](../litepaper.md) and the [specification](../spec.md).
- The rationale of each rule. See the [architecture decisions](../decisions/).
- The pilot app's pages. See [`app/docs/spec.md`](../../app/docs/spec.md).

## Related sections

- [Architecture](../architecture/README.md)
- [Reserve framework](../reserve-framework/README.md)
- [Security and verification](../security/README.md)
- [Glossary](../introduction/glossary.md)
- [Decisions](../meta/decisions.md)
- [Sources](../meta/sources.md)

## Sources

- [Specification](../spec.md)
- [Architecture decisions](../decisions/)
- [Litepaper](../litepaper.md)
- [Repository README](../../README.md)
- Program source: [`programs/mutav/src/`](../../programs/mutav/src/)
- Client: [`clients/js/README.md`](../../clients/js/README.md)

## Decisions

- [ADR 0001: Record architecture decisions](../decisions/0001-record-architecture-decisions.md)
- [ADR 0002: Core program and capped adapters](../decisions/0002-core-program-and-capped-adapters.md)
- [ADR 0018: BRS-only pilot reserve](../decisions/0018-brs-only-pilot-reserve.md)
- [ADR 0019: v1 layout for the devnet release](../decisions/0019-v1-layout-for-the-devnet-release.md)
- [ADR 0020: Operator/admin separation and operator-compromise recovery](../decisions/0020-operator-admin-separation-and-recovery.md)
- [ADR 0026: Program simplification for the freeze](../decisions/0026-program-simplification-for-the-freeze.md)
- [ADR 0027: Multi-asset adapters, liquidity floor and rebalancing](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) (Proposed)
- [ADR 0028: Pilot parameters](../decisions/0028-pilot-parameters.md)
- [ADR 0029: Claims and capital rules in the program](../decisions/0029-claims-and-capital-rules-in-the-program.md)
