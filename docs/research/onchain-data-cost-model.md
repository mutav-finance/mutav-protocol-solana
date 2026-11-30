# On-chain data cost: current layout vs lean generic layout

> **Research date:** 2026-11-30. Updated the same day with B and B + AgencyBook. A living comparison: edit the versions or the assumptions in [`scripts/cost/rent-model.ts`](../../scripts/cost/rent-model.ts), then re-run `bun run cost-model` (add `-- --lpb 696` to test a different rent rate). Inputs to ADR 0035 (products) and ADR 0036 (lean generic guarantee record and lifecycle), both Proposed.

Every account on Solana holds a **rent-exempt deposit**, proportional to its size: `(128 + bytes) × lamports_per_byte`. The deposit is returned when the account is closed or shrunk, so it is capital tied up, not an expense. The question for MUTAV is how much of it the guarantee book ties up, and whether that grows with the live book or with all history.

## The versions

| | Current | Lean + tombstone (ADR 0036 first draft) | B closable | **B + AgencyBook (ADR 0036, chosen)** |
|---|---|---|---|---|
| `Guarantee` | 377 B, never closed | 512 B, then a 50 B tombstone | 192 B, fully closed after the claims tail | 192 B, fully closed after the claims tail |
| `ClaimFiling` | 380 B, never closed | 224 B, closed | 160 B, closed | 160 B, closed |
| Per-agency account | none | none | none | `AgencyBook`, 256 B per agency, never closed |
| Address | opaque id | opaque id (the tombstone keeps it taken) | sequential index, never reused | `(agency_key, agency_seq)`, never reused |
| Agency can prove its list is complete | no | no | no | **yes**, with `getMultipleAccounts` against its book |
| Other guarantee types | no | yes (products) | yes | yes |

The comparison of every design, including compressed, slab and off-chain registries, is in the workspace study "Guarantee registry design options" (2026-11-30). This page keeps the four layouts the protocol is choosing between.

## Results (5,080 lamports/byte, SOL = R$390.29)

**Per guarantee**

| Version | Deposit at signing | Per claim filing | Kept after it ends | Deposit as % of a R$150 activation fee |
|---|---|---|---|---|
| Current | R$1.00 | R$1.01 | R$1.00 plus its filings | 0.67% |
| Lean + tombstone | R$1.27 | R$0.70 | R$0.35 | 0.85% |
| B closable | R$0.63 | R$0.57 | R$0 | 0.42% |
| B + AgencyBook | R$0.63, plus R$0.76 once per agency | R$0.57 | R$0 (books stay) | 0.42% |

**Locked across the book**

| Book | Year | Current | Lean + tombstone | B closable | B + AgencyBook | Guarantee fees that year |
|---|---|---|---|---|---|---|
| 10k active | 5 | R$13k | R$16k | R$8k | R$8k | R$22.6M |
| 10k active | 10 | R$36k | R$25k | R$10k | R$10k | R$24.0M |
| 100k active | 5 | R$134k | R$156k | R$79k | R$80k | R$225.7M |
| 100k active | 10 | R$359k | R$250k | R$95k | R$97k | R$240.0M |

**How to read it**
- **Current:** grows with every guarantee ever signed. With the active book steady, it still grows about 13% a year.
- **Lean + tombstone:** levels off, but keeps 50 bytes per guarantee forever, about 3% a year.
- **B closable:** fully refunds closed guarantees, so once the book is steady its locked deposit stops growing.
- **AgencyBook:** adds one never-closed account per agency, about R$1.5k for 2,000 agencies. It buys the agencies' coverage proof.
- **The rent cut:** if Solana's planned cut to 696 lamports/byte lands, every figure falls about 7×.
- **Transaction fees:** negligible, about R$0.01–0.03 over a guarantee's life.

## Assumptions

- **Rent:** 5,080 lamports/byte. Measured on mainnet 2026-11-30, after SIMD-0437 step 2; further steps are planned.
- **Book:** active guarantees follow a logistic curve to the target (10k or 100k) around year 5, then hold steady.
- **Leases:** 30 months. An ended lease is replaced by a new guarantee.
- **Closing (every layout except current):** claims tail of 12 months (spec Q35, at most 36), then a `close_delay` of 1 month (at least `max_reinstate_age`).
- **Claims:** 0.05 claim filings per guarantee-year.
- **Fees:** 10% of a R$2,000 rent. The pilot plan uses 10–12%.
- **AgencyBooks:** one per 50 active guarantees, sized by the peak active book (illustrative).
- **Activation fee:** R$150, a default in mutav-app (`convex/guarantees/pricing.ts`), overridable per product.
- These are illustrations to compare layouts, not a forecast.

## Sources

- Rent rate and SIMD-0437: measured over RPC on 2026-11-30, recorded in the workspace report "Guarantee account space" (2026-11-30).
- Field-by-field audit and lean layouts: workspace report "Onchain data cost benchmarks" (2026-11-30). It also covers OnRe, Squads, Drift, compression and LGPD.
- [ADR 0019](../decisions/0019-v1-layout-for-the-devnet-release.md) (data minimization), spec §3.5 and §14.
