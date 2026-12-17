# Technical resources

This is the entry page for integrators: people who build on the MUTAV reserve program on Solana with the TypeScript client or the pilot app. It says what to read, in which order. Auditors start at the [audit package](../security/audit-package/README.md) and use the reference pages below.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

The program is unaudited. The client matches the program on `main` and cannot read a program other than the one on `main`; see [client versions](../status.md#client-versions).

## Read in this order

| # | Page | What you get from it |
|---:|---|---|
| 1 | [Status](../status.md) | Which program runs where, the program IDs and which client version matches which program. Read it before you point anything at a cluster. |
| 2 | [Client README](../../clients/js/README.md) | How to install the client, its modules and a first read of a reserve. |
| 3 | [Client SDK](client-sdk.md) | How to derive addresses, read accounts, preview a fill, compose an instruction and read events. |
| 4 | [Program reference](program-reference.md) | Every instruction with its arguments, signer, checks, effects, errors and events. The signer matrix, the event list and the error list. |
| 5 | [Accounts](../architecture/accounts.md) | Every account with its seeds, size and fields, and who creates and closes it. |
| 6 | [Configuration and reference](configuration-and-reference.md) | Program constants, status and selector values, and every settable parameter with its bounds. |
| 7 | [Math reference](math-reference.md) | Every formula with its rounding direction: coverage, NAV and share pricing, the fee take, the NAV-move guard and the claim window. |
| 8 | [App README](../../app/README.md) and [app specification](../../app/docs/spec.md) | The pilot web app: its routes, setup and behaviour. |
| 9 | [Deployment and operations](deployment-and-operations.md) | How the program is deployed, verified, upgraded and run. |
| 10 | [Compute units](compute-units.md) | What each instruction costs and the compute limits the composers set. |
| 11 | [Simulation](simulation.md) | How to run every instruction of the program, its refusals and its limits on a local validator or on devnet. |

## What an integration looks like

- **The client composes and reads. It never signs.** It builds unsigned instructions and decodes accounts and events. The caller signs with its own wallet or key.
- **Every number comes from the chain.** Read the accounts through the client and compute derived figures with its math mirror. Previews are labelled as previews.
- **Who may call what** is in the [signer matrix](program-reference.md#signer-matrix). The roles, the delays and the vetoes are explained in [Governance and keys](../security/governance-and-keys.md).
- **What is not built** is listed in [Known limitations](../security/known-limitations.md#deferred-features).

## Conventions used on these pages

| Convention | Meaning |
|---|---|
| Amounts | Base units of the settlement asset. The pilot's settlement asset is BRS, which has 6 decimals and is valued 1 BRS = R$1, so `1_000_000` base units are R$1. |
| bps | Basis points. `10_000` bps is 100%. |
| NAV scale | NAV per share is fixed point with scale `10^9`. |
| `c` | The coverage ratio, `coverage_ratio_bps / 10_000`. |
| Rounding | Always in the reserve's favour: down for what the reserve pays or mints, up for what it requires or is owed. |
| "Checked against `main` at …" | The commit a reference table was last checked against, by hand. |

Other terms are defined in the [glossary](../introduction/glossary.md). Undecided values are collected in [Open questions](../meta/open-questions.md).

## What these pages do not cover

- The rules themselves and why they exist: the [specification](../spec.md) and the [decision records](../meta/decisions.md).
- The guarantee as a product and the agency workflow: [For rental agencies](../for-agencies/README.md).
- Share value, deposits and redemptions for a capital provider: [For capital providers](../for-capital-providers/README.md).

## Sources

- [Specification](../spec.md)
- Program source: [`programs/mutav/src/`](../../programs/mutav/src/)
- Client source: [`clients/js/src/`](../../clients/js/src/)
