# MUTAV documentation

This page routes each reader to the pages written for them. It also says which document wins when two disagree.

MUTAV is an institutional *fiador* (guarantor) for residential leases in Brazil. Tenants get a paid rental guarantee (*fiança onerosa*) through the real-estate agencies that run their leases, with no personal guarantor and no cash deposit. Every guarantee is backed by a BRL reserve held by a Solana program, `mutav`. The program records the cover of every guarantee, refuses any capital movement that would leave that cover under-backed, and never blocks a claim payment on coverage. The reserve is operational infrastructure, not a yield product.

> The program is unaudited. These pages describe the program on `main`. Devnet still runs an older program. See [Status](status.md).
>
> Nothing here is legal advice or an offer of securities. The pilot is not open to public investment.

## Start here

| You are | Read in this order |
|---|---|
| A rental agency | [For rental agencies](for-agencies/README.md), then [Guarantee lifecycle](for-agencies/guarantee-lifecycle.md), [Claims](for-agencies/claims.md) and [Guarantee fees](for-agencies/fees.md) |
| A capital provider | [For capital providers](for-capital-providers/README.md), then [Deposits and redemptions](for-capital-providers/deposits-and-redemptions.md), [Share value](for-capital-providers/share-value.md) and [Risks](for-capital-providers/risks.md) |
| A partner or investor | [What is MUTAV](introduction/what-is-mutav.md), [How it works](introduction/how-it-works.md), [Status](status.md), [Risks](for-capital-providers/risks.md), [Security and verification](security/README.md), then the dated papers below |
| An integrator (client or app) | [Technical resources](technical-resources/README.md) |
| An auditor | [Audit package](security/audit-package/README.md) |
| A contributor | The [repository README](../README.md), then [Writing these docs](meta/writing-docs.md) |

New to MUTAV: the introduction has four pages, [What is MUTAV](introduction/what-is-mutav.md), [How it works](introduction/how-it-works.md), [Transparency](introduction/transparency.md) and the [Glossary](introduction/glossary.md). The full table of contents is in [SUMMARY.md](SUMMARY.md).

Tenants and landlords never touch the chain. Agencies work in the MUTAV platform. Capital providers act from their own wallets. Anyone can read the reserve and recompute its coverage from public accounts.

## Which document wins

When two sources disagree, the higher one in this list is right and the lower one has a mistake:

1. The program code in [`programs/mutav/src`](../programs/mutav/src/), and the generated client in [`clients/js/src/generated`](../clients/js/src/generated/), which mirrors the program's interface.
2. The [specification](spec.md).
3. The architecture decision records (ADRs) in [`decisions/`](decisions/). A later ADR supersedes an earlier one.
4. The [known issues](security/audit-package/known-issues.md) list.

Every other page explains these sources and links to them. This order is stated only here.

## Reference

| Document | What it holds |
|---|---|
| [Specification](spec.md) | The program's rules: accounts, instructions, invariants, caps, events, errors. A change to economic behaviour needs an ADR and a spec update. |
| [Decisions index](meta/decisions.md) | Every ADR with its status and what later changed it. |
| [Known limitations](security/known-limitations.md) | Deferred and not-built features, and accepted constraints. |
| [Glossary](introduction/glossary.md) | Brazilian legal terms, protocol terms and role names. |
| [Open questions](meta/open-questions.md) | The register of undecided items. |
| [Research](research/README.md) | Dated research behind the design. Not updated. |
| [Reviews](reviews/README.md) | Dated internal review reports. Not updated. |
| [Sources](meta/sources.md) | Bibliography: code paths, laws, external references. |

## Dated documents

These describe the design at their date and are corrected only for errors. Where one differs from the sources above, the sources above win.

- [Litepaper](litepaper.md) ([HTML](litepaper.html)), v0.5, 2026-10-15: a model for running guarantees on chain.
- [Brazil pilot paper](pilot/brazil-pilot.md) ([HTML](pilot/brazil-pilot.html)), v0.1: the first deployment.
- [Plan](plan.md): the historical build plan for the hackathon. Not a current plan.
- [Provenance](provenance.md): the hackathon submission record, frozen as of 2026-10-12.
- [Demo](demo/README.md): storyboard, script and research for the hackathon demo video.
