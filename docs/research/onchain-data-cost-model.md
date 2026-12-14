# On-chain data cost: pre-layout-pass vs the shipped layout

> **Research date:** 2026-11-30. Updated the same day with B and B + AgencyBook. **Refreshed 2026-12-11** against `main` after the layout pass ([#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187), `d30b1e8`, merged 2026-12-10), which shipped B + AgencyBook: every size below is a pinned size from [`constants.rs`](../../programs/mutav/src/constants.rs) (discriminator included). "Pre-layout-pass" is the layout on `main` up to `5ed7769`, retired by that one-time reset. A living comparison: edit the versions or the assumptions in [`scripts/cost/rent-model.ts`](../../scripts/cost/rent-model.ts), then re-run `bun run cost-model` (add `-- --lpb 696` to test a different rent rate). Inputs to ADR 0035 (products) and ADR 0036 (lean generic guarantee record and lifecycle), both Accepted 2026-12-10.

Every account on Solana holds a **rent-exempt deposit**, proportional to its size: `(128 + bytes) × lamports_per_byte`. The deposit is returned when the account is closed or shrunk, so it is capital tied up, not an expense. The question for MUTAV is how much of it the guarantee book ties up, and whether that grows with the live book or with all history.

## The versions

| | Pre-layout-pass (to 2026-12-10) | Lean + tombstone (ADR 0036 first draft) | B closable | **Shipped: B + AgencyBook (ADR 0036, #187, 2026-12-10)** |
|---|---|---|---|---|
| `Guarantee` | 377 B, never closed | 512 B, then a 50 B tombstone | 192 B, fully closed after the claims tail | 192 B, fully closed after the claims tail |
| `ClaimFiling` | 380 B, never closed | 224 B, closed | 160 B, closed | 160 B, closed |
| Per-agency account | none | none | none | `AgencyBook`, 256 B per agency, never closed |
| Address | opaque id | opaque id (the tombstone keeps it taken) | sequential index, never reused | `(agency_key, agency_seq)`, never reused |
| Agency can prove its list is complete | no | no | no | **yes**, with `getMultipleAccounts` against its book |
| Other guarantee types | no | yes (products) | yes | yes |

The comparison of every design, including compressed, slab and off-chain registries, is in the workspace study "Guarantee registry design options" (2026-11-30). This page keeps the four layouts the protocol chose between; the last one shipped.

## Results (5,080 lamports/byte, SOL = R$390.29)

**Per guarantee**

| Version | Deposit at signing | Per claim filing | Kept after it ends | Deposit as % of a R$150 activation fee |
|---|---|---|---|---|
| Pre-layout-pass | R$1.00 | R$1.01 | R$1.00 plus its filings | 0.67% |
| Lean + tombstone | R$1.27 | R$0.70 | R$0.35 | 0.85% |
| B closable | R$0.63 | R$0.57 | R$0 | 0.42% |
| Shipped (B + AgencyBook) | R$0.63, plus R$0.76 once per agency | R$0.57 | R$0 (books stay) | 0.42% |

**Locked across the book**

| Book | Year | Pre-layout-pass | Lean + tombstone | B closable | Shipped (B + AgencyBook) | Guarantee fees that year |
|---|---|---|---|---|---|---|
| 10k active | 5 | R$13k | R$16k | R$8k | R$8k | R$22.6M |
| 10k active | 10 | R$36k | R$25k | R$10k | R$10k | R$24.0M |
| 100k active | 5 | R$134k | R$156k | R$79k | R$80k | R$225.7M |
| 100k active | 10 | R$359k | R$250k | R$95k | R$97k | R$240.0M |

**How to read it**
- **Pre-layout-pass:** grew with every guarantee ever signed. With the active book steady, it would still have grown about 13% a year.
- **Lean + tombstone:** levels off, but keeps 50 bytes per guarantee forever, about 3% a year.
- **B closable (shipped):** fully refunds closed guarantees, so once the book is steady its locked deposit stops growing.
- **AgencyBook:** adds one never-closed account per agency, about R$1.5k for 2,000 agencies. It buys the agencies' coverage proof.
- **The rent cut:** if Solana's planned cut to 696 lamports/byte lands, every figure falls about 7×.
- **Transaction fees:** negligible, about R$0.01–0.03 over a guarantee's life.

## Every account of the shipped layout

Pinned sizes from [`constants.rs`](../../programs/mutav/src/constants.rs) on `main` after #187 (discriminator included), with the rent-exempt deposit at 5,080 lamports/byte and SOL = R$390.29. The spec's "Pinned sizes" line (§14) lists the same sizes except `ProtocolConfig`, which it gives as 544 B; `constants.rs` (624 B, asserted against `8 + INIT_SPACE`) is used here.

| Account | Bytes | Deposit (lamports) | R$ | Lifetime |
|---|---|---|---|---|
| `ProtocolConfig` | 624 | 3,820,160 | 1.49 | one, never closed |
| `ReserveConfig` | 1,256 | 7,030,720 | 2.74 | one per reserve, never closed |
| `VaultState` | 1,184 | 6,664,960 | 2.60 | one per reserve, never closed |
| `Product` | 353 | 2,443,480 | 0.95 | one per product version |
| `AgencyBook` | 256 | 1,950,720 | 0.76 | one per agency, never closed |
| `Guarantee` | 192 | 1,625,600 | 0.63 | closed by the permissionless `reclaim` after the claims tail |
| `ClaimFiling` | 160 | 1,463,040 | 0.57 | closed by the permissionless `reclaim` after the claims tail |
| `PendingAdjustment` | 142 | 1,371,600 | 0.54 | transient, closed when applied or cancelled |
| `IncomeReceipt` | 143 | 1,376,680 | 0.54 | one per fee invoice, never closed |
| `DepositRequest`, `RedeemRequest` | 187 each | 1,600,200 | 0.62 | closed once the request is settled |
| `PendingConfig` | 622 | 3,810,000 | 1.49 | transient |
| `OperatorKey` | 70 | 1,005,840 | 0.39 | one marker per key ever appointed operator |

**Income receipts.** `IncomeReceipt` is not in the book model above. At 143 B (audit #4 L-1, fixed in #187: at most 32 bytes reserved, down from 367 B on the layout-pass branch) and one invoice per agency per month, 2,000 agencies add about 33 SOL (about R$12.9k) of never-refunded deposit a year. The pre-layout-pass layout had the same 143 B receipt, so the comparison does not change.

## Assumptions

- **Rent:** 5,080 lamports/byte. Measured on mainnet 2026-11-30, after SIMD-0437 step 2; further steps are planned.
- **Book:** active guarantees follow a logistic curve to the target (10k or 100k) around year 5, then hold steady.
- **Leases:** 30 months. An ended lease is replaced by a new guarantee.
- **Closing (every layout except pre-layout-pass):** claims tail of 12 months (spec Q35, at most 36), then a `close_delay` of 1 month (at least `max_reinstate_age`).
- **Claims:** 0.05 claim filings per guarantee-year.
- **Fees:** 10% of a R$2,000 rent. The pilot plan uses 10–12%.
- **AgencyBooks:** one per 50 active guarantees, sized by the peak active book (illustrative).
- **Activation fee:** R$150, a default in mutav-app (`convex/guarantees/pricing.ts`), overridable per product.
- These are illustrations to compare layouts, not a forecast.

## Sources

- Rent rate and SIMD-0437: measured over RPC on 2026-11-30, recorded in the workspace report "Guarantee account space" (2026-11-30).
- Field-by-field audit and lean layouts: workspace report "Onchain data cost benchmarks" (2026-11-30). It also covers OnRe, Squads, Drift, compression and LGPD.
- [ADR 0019](../decisions/0019-v1-layout-for-the-devnet-release.md) (data minimization), spec §3.5 and §14.
