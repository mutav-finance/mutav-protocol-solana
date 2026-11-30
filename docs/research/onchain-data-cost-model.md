# On-chain data cost: current layout vs lean generic layout

> **Research date:** 2026-11-30. A living comparison: edit the versions or the assumptions in [`scripts/cost/rent-model.ts`](../../scripts/cost/rent-model.ts), then re-run `bun run cost-model` (add `-- --lpb 696` to test a different rent rate). Inputs to ADR 0035 (products) and ADR 0036 (lean generic guarantee record and lifecycle), both Proposed.

Every account on Solana holds a **rent-exempt deposit**, proportional to its size: `(128 + bytes) × lamports_per_byte`. The deposit is returned when the account is closed or shrunk, so it is capital tied up, not an expense. The question for MUTAV is how much of it the guarantee book ties up, and whether that grows with the live book or with all history.

## The two versions

| | Current | Lean generic (ADR 0036, proposed) |
|---|---|---|
| `Guarantee` | 377 B, never closed | 512 B. After liability ends, the claims tail runs out and `close_delay` passes, it shrinks to a ~50 B tombstone; the PDA stays taken |
| `ClaimFiling` | 380 B, never closed | 224 B, closed once its guarantee is closed |
| Legs | 2, rental-specific (default, exit) | Up to 4, meaning and claim categories defined by the product (ADR 0035) |
| Other guarantee types | Not supported | Supported through products |
| History | In account state | Events and indexers, plus a `closed_history_root` commitment |

## Results (5,080 lamports/byte, SOL = R$390.29)

**Per guarantee**

| Version | Deposit at signing | Per claim filing | Kept after it ends |
|---|---|---|---|
| Current | R$1.00 | R$1.01 | R$1.00 plus its filings |
| Lean generic | R$1.27 | R$0.70 | R$0.35; filings fully refunded |

**Locked across the book**

| Book | Year | Current | Lean generic | Guarantee fees that year |
|---|---|---|---|---|
| 10k active | 5 | R$13k | R$16k | R$22.6M |
| 10k active | 10 | R$36k | R$25k | R$24.0M |
| 100k active | 3 | R$52k | R$64k | R$112.8M |
| 100k active | 5 | R$134k | R$156k | R$225.7M |
| 100k active | 10 | R$359k | R$250k | R$240.0M |

**How to read it**
- The lean version costs slightly more in the first years, because its account is bigger: four legs, product, reserve link and padding.
- The two cross around years 6–7, when tombstones start returning deposits.
- With the active book steady from year 9 to year 10, the current version still grows about 13% a year, because it keeps every guarantee ever signed: about 324k accounts by year 10 in the 100k book. The lean version grows about 3%, only from the 50 B tombstones.
- If Solana's planned rent cut to 696 lamports/byte lands, every figure falls about 7×.
- Transaction fees are negligible: about 8 transactions over a guarantee's life, around R$0.03 in total.

## Assumptions

- **Rent:** 5,080 lamports/byte. Measured on mainnet 2026-11-30, after SIMD-0437 step 2; further steps are planned.
- **Book:** active guarantees follow a logistic curve to the target (10k or 100k) around year 5, then hold steady.
- **Leases:** 30 months. An ended lease is replaced by a new guarantee.
- **Closing (lean version):** claims tail of 12 months (spec Q35, at most 36), then a `close_delay` of 1 month (at least `max_reinstate_age`).
- **Claims:** 0.05 claim filings per guarantee-year.
- **Fees:** 10% of a R$2,000 rent. The pilot plan uses 10–12%.
- These are illustrations to compare layouts, not a forecast.

## Sources

- Rent rate and SIMD-0437: measured over RPC on 2026-11-30, recorded in the workspace report "Guarantee account space" (2026-11-30).
- Field-by-field audit and lean layouts: workspace report "Onchain data cost benchmarks" (2026-11-30). It also covers OnRe, Squads, Drift, compression and LGPD.
- [ADR 0019](../decisions/0019-v1-layout-for-the-devnet-release.md) (data minimization), spec §3.5 and §14.
