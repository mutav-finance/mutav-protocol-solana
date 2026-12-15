# Development provenance

This page is the hackathon submission record. It separates the work done during the hackathon from prior MUTAV work and from third-party code, as the submission required. It is frozen as of 2026-10-12: work after that date is not listed here. For the program as it is today, see [Status](status.md).

## Hackathon window

- **Hackathon:** Colosseum Crypto World's Fair (Solana track and Superteam BR Brazil track).
- **Window:** 2026-09-14 → 2026-10-12 (submission due 2026-10-12, 23:59 BRT).
- **This repository** (`mutav-finance/mutav-protocol-solana`) was **created on 2026-10-01**. Every commit up to the submission on 2026-10-12 falls inside the window. Later commits are outside it and outside this record.

## Prior MUTAV work

Work that existed before this repository and that this build relies on:

| Repository | What it holds | How it is used here |
|---|---|---|
| `mutav-finance/mutav` | Business model, market research, compliance work, pitch material | Source of the business rules that [`spec.md`](spec.md) implements |
| `mutav-finance/mutav-app` | The guarantee-operations platform: agency onboarding, leases and guarantees, pricing, claim verification, invoices and PIX collection, admin console | Consumes this repo's client; the integration tasks of the [historical plan](plan.md) (Tasks 14 to 18) belong there |
| `mutav-finance/mutav-pulse` | An earlier reserve-vault prototype | Reference design for the reserve accounting, coverage gate and capital flows. Logic carried over from it is reimplemented for this program and noted here as it lands |

## Third-party code

| Source | License | Use |
|---|---|---|
| [`solana-foundation/vault`](https://github.com/solana-foundation/vault) | MIT | Design reference: account and authority structure, the async request lifecycle and the mint-extension guard. Early drafts (2026-10-06) were described as adapted; the code has since been rewritten for MUTAV and no upstream code remains (checked against commit `c359962` on 2026-10-10). The unrestricted asset withdrawal was never carried over |
| [`onre-finance/onre-sol`](https://github.com/onre-finance/onre-sol) | MIT | Patterns: Squads-held admin authority, supply caps, per-purpose token accounts. **Design reference for redemptions** (read at commit `c049083`): per-request partial fills (`RedemptionRequest.fulfilled_amount`, priced per fill) behind [ADR 0010](decisions/0010-partial-fills-at-queue-head.md); the Prop AMM sell (convex haircut kept in the vault, decayed exit-volume tracker, `minimum_out`) behind the phase-2 instant exit, and its `reserved`-byte layouts and `layout_compatibility.rs` test behind the upgrade-readiness rules ([ADR 0011](decisions/0011-phase2-instant-exit-and-upgrade-readiness.md)). MUTAV changes the design: strict FIFO head-only fills, a separate earmark so instant exits never draw on queue capacity, a split-proof integral haircut, automatic disables. No OnRe code is copied |

Both are credited in the [README acknowledgements](../README.md#acknowledgements). Code copied from a third party in the future must carry its original licence header and be listed there.

## Built during the hackathon

The names below (`VaultConfig`, `initialize`) are those of the hackathon build, the v1 devnet program. The program on `main` replaced them.

| Date | Deliverable | Link |
|---|---|---|
| 2026-10-01 | Repository created; Anchor workspace scaffold | |
| 2026-10-01 | Protocol spec, implementation plan, ADRs 0001–0006, repo docs | |
| 2026-10-02 | Redemption liquidity design: partial fills at the queue head, phase-2 instant exit, upgrade readiness (spec §5.5, §13, §14; ADRs 0010, 0011) | |
| 2026-10-06 | Task 1 of the hackathon build: core state (`VaultConfig`, `VaultState`), `initialize`, roles, pause, mint guard. The account and authority structure used `solana-foundation/vault` as a design reference; no upstream code remains (see [Third-party code](#third-party-code)) | |
| 2026-10-12 | Devnet test deploy of commit `833c114` under Squads v4 multisigs; the pilot demo reserve initialized and exercised (test activity is visible) | [`GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV`](https://explorer.solana.com/address/GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV?cluster=devnet) |
