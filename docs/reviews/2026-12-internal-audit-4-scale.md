# MUTAV reserve program: internal audit #4, scale to 200,000 contracts

*Review date: 2026-12-06. Targets: `main` at [`5ed7769`](https://github.com/mutav-finance/mutav-protocol-solana/commit/5ed7769) (program code as audited in [audit #3](2026-12-internal-audit-3.md) and the outside review of `d196e12`), and the layout pass of ADRs 0033–0036 on `feat/layout-pass` at [`55ffbe9`](https://github.com/mutav-finance/mutav-protocol-solana/commit/55ffbe9). Off-chain: mutav-app `main` at `2f024e36`.*

> **Historical review, published 2026-12-11 as dated history.** This report describes the code at the commits it reviewed (`main` `5ed7769` and `feat/layout-pass` `55ffbe9`). The layout pass then merged as `d30b1e8` ([#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187), a one-time account-layout reset on a new program ID), so file paths, sizes and instructions named here may no longer match `main`, and the "draft" status below is the status on the review date. The current status of each finding is in the audit package's [known issues](../security/audit-package/known-issues.md) (IDs prefixed `A4-`).
>
> **The three Medium findings on 2026-12-11.** All three were fixed in the layout pass (#187); their issues closed on 2026-12-11.
>
> - **A-1 ([#172](https://github.com/mutav-finance/mutav-protocol-solana/issues/172)), ledger and console reads.** `readLedgerAccounts` no longer scans every guarantee and filing. It lists this reserve's agency books, then reads the newest page of each book by `agency_seq` (at most 100 per page, by `getMultipleAccounts`), with a hard cap of 500 guarantees per response and 8 filing lookups; coverage figures come from `VaultState` and the books, and the lists are reconciled with them (A-7). Step 4.4, `c96d208`. The indexer of §9.6 is still to build.
> - **S-1 ([#173](https://github.com/mutav-finance/mutav-protocol-solana/issues/173)), pending-adjustment watch.** The watch reads the transient `PendingAdjustment` accounts, which now carry `guarantee` (NEW-4), instead of every guarantee, so its read scales with pending adjustments, not with the book. CRITICAL fires when more than `alertCount` adjustments, or that many at the full effective cap, are proposed in the window; a threshold predicted from lease anniversaries is not built. One reserve is assumed until the indexer. Step 4.5, `d339075`.
> - **L-1 ([#174](https://github.com/mutav-finance/mutav-protocol-solana/issues/174)), `IncomeReceipt` size.** Option (a): a write-once record keeps at most 32 bytes reserved, so `IncomeReceipt` is 143 B (`INCOME_RECEIPT_SIZE`, layout-pass decision D11), not 367 B. Step 2.9, `1f646a8`.

**Status on the review date: draft.** Findings are open. This report merges after the fixes the founders accept have landed, each fix citing its finding ID.

This is an **internal review, not an independent audit.**

## Contents

1. [Overview](#1-overview)
2. [Severity definitions](#2-severity-definitions)
3. [Summary of findings](#3-summary-of-findings)
4. [Detailed findings](#4-detailed-findings)
5. [Design decisions taken during the review](#5-design-decisions-taken-during-the-review)
6. [Confirmed-sound properties](#6-confirmed-sound-properties)
7. [OWASP Smart Contract Top 10 (2026): changes since the last review](#7-owasp-smart-contract-top-10-2026-changes-since-the-last-review)
8. [Deferred items and residual risks](#8-deferred-items-and-residual-risks)
9. [The scale model](#9-the-scale-model)

---

## 1. Overview

### 1.1 Purpose

The protocol is designed to grow to **200,000 contracts signed in five years**, with about **100,000 active guarantees** at the peak. This audit asks whether the program, its client, the pilot app, the governance watch and the mutav-app operator hold at that size. It does not look for new security faults in the logic; audit #3 and the outside review of `d196e12` (issues #139 to #156) cover those.

ADR 0037 keeps the program on Anchor and states that the limits at this scale do not depend on the framework. This audit checks that claim. It measures layout, write contention, bounded cost, rent, fees, off-chain reads, CPI depth and operator throughput.

### 1.2 Scope

| Component | Path | Target | Notes |
|---|---|---|---|
| Program, current | `programs/mutav` | `main` `5ed7769` | 37 instructions, 7 account types. Read, not run. |
| Program, layout pass | `programs/mutav/src/state/next`, `constants.rs` | `feat/layout-pass` `55ffbe9` | ADRs 0033–0036 account structs, seeds, sizes and lifecycle constants beside the pilot ones. The layout writers, events and `register_guarantee` of ADR 0036 are not built yet; findings against them are against the ADR text. |
| Client | `clients/js` | `5ed7769` | Read paths and list helpers. |
| Pilot app | `app/` | `5ed7769` | Read routes, cache, composers. |
| Scripts | `scripts/governance` | `5ed7769` | The governance watch (#147). |
| mutav-app | `convex/`, `packages/` | `2f024e36` | Operator path, invoices, reserve readers. Read only. |
| Research | `docs/research/onchain-data-cost-model.md` (PR #131), `docs/technical-resources/compute-units.md` | | Rent and compute inputs. |

### 1.3 Method

Four read-only finders worked in parallel on code snapshots, one per scale area:

| Finder | Area |
|---|---|
| S1 | Write-hot accounts, compute units per instruction, CPI depth |
| S2 | Loops, queues, account growth and integer widths against the five-year target |
| S3 | Rent per account type, transactions and fees, the priority-fee rules, operator throughput |
| S4 | Off-chain reads: the coverage proof, the transparency page, the governance watch, the SDK, mutav-app; the indexer |

The main session re-checked every Medium against the source. ✅ means confirmed by a code trace; ◐ means plausible from the code, with the numbers from the finders' arithmetic.

### 1.4 Limitations

- **Nothing was run.** Cargo cannot run in this sandbox. Compute figures are the LiteSVM measurements in `compute-units.md` (opt-level z) and the ADR 0036 spike (`register` 43,167 CU, `close` 35,077 CU); everything else is marked as an estimate.
- **Solana parameters** are those of Agave today: 60M CU per block, 12M CU per writable account per block, 1.4M CU and 1,232 bytes per transaction, 64 account locks, invoke stack height 5. The per-block figures at 200 ms slots (SIMD-0525) are assumed to halve, which leaves the per-second capacity unchanged.
- **Rent** uses 5,080 lamports per byte (mainnet today, SIMD-0437 step 2) for an account of `(128 + size)` bytes, with the later steps (2,575 → 1,322 → 696) as sensitivity. SOL at **R$390** (the rate the repository's research uses, 30 Nov 2026); at R$810 every R$ figure doubles.
- **Load model** (section 9.1): 30-month leases, signings ramping over 12 months to 3,700 a month, 200,000 signed by month 60, about 110,000 active from month 42. Claims: the stress rate of 2.5% of active guarantees a month (about 2,750 a month at the peak). The cost model uses 0.05 filings per guarantee-year, about six times fewer; section 8.3 lists this as an open input.
- The AWS KMS and Convex limits come from the finders' knowledge, not from current documentation.
- The program map of the protocol-audit skill is mapped at `833c114` and was not refreshed; this audit is not a logic review.

### 1.5 Result in one paragraph

Inside the program, the design scales. No instruction loops over guarantees. Every loop is capped (8 fills, a 31-day ring, a 32-level proof), no account grows with the book, and the largest is 1,256 bytes. Every money sum fits a `u64` with about 6,000 times headroom. The one write-hot account, `VaultState`, takes about 150 to 285 transactions per block, about 10,000 times the average demand at the peak, and ADR 0033 reserves scale it sideways. The limits are elsewhere. The **pilot app and the governance watch read every guarantee ever made on each request**, which breaks at a few thousand records (A-1, S-1). The **layout's fee receipt never closes and keeps 256 bytes of headroom it will never use**, so its rent grows forever (L-1). Then come operations: no priority fee or compute limit on operator transactions, no automated operator in mutav-app, claim caps and approval rules sized for the pilot, and an adapter path with no spare CPI level. **3 Medium, 24 Low, 11 Informational; nothing Critical or High.** ADR 0037's claim holds: none of these limits depends on the framework.

### 1.6 Status of earlier findings

Issues #139 to #156 (the outside review) are open and owned by another session. Findings here that touch them name the issue and add only the scale aspect: Q-1 (#139), S-1 and S-2 (#147), F-2 (#143).

---

## 2. Severity definitions

| Severity | Meaning |
|---|---|
| **Critical** | Direct loss or permanent lock of reserve assets by an unprivileged party, with no precondition. None found. |
| **High** | Loss of reserve assets or an irreversible operational fault reachable through a normal path or a single compromised hot key, or a fault that would force a per-account migration after the freeze. None found. |
| **Medium** | A broken invariant, a bypass of a cap or guard, a denial of service on a core flow, or a loss that needs an unusual but realistic condition. |
| **Low** | Defence in depth, a missing bound, an edge case with limited impact, or an operational hazard with a known workaround. |
| **Informational** | Documentation, test coverage, events or code quality, with no direct security impact. |

Where finders gave a split rating, this report uses the lower one unless the finding breaks the cap-bounded-loss principle. For a scale audit, "denial of service on a core flow" means a flow that stops working at the target size without anyone attacking it.

---

## 3. Summary of findings

38 findings: **0 Critical, 0 High, 3 Medium, 24 Low, 11 Informational.**

Every finding is **Open**. Resolution is the proposed fix; Decision is Julia's.

| ID | Title | Severity | Component | Resolution | Status | Decision |
|---|---|---|---|---|---|---|
| A-1 | The transparency page and consoles read every guarantee and filing on each request | Medium ✅ | App | Serve coverage from `VaultState`; paginated per-agency lists from an indexer | Open | |
| S-1 | The pending-adjustment watch scans every guarantee; blind on a public RPC, noisy at scale | Medium ✅ | Scripts (#147) | Read pending adjustments from the indexer; rate thresholds | Open | |
| L-1 | Layout `IncomeReceipt`: 367 bytes, one per fee invoice, never closed | Medium ✅ | Program, layout (ADR 0036 R9) | Amend R9 for write-once records; or a closable or per-period receipt | Open | |
| CU-1 | `VaultState` is the single write-hot account and no operator transaction sets a priority fee | Low ✅ | App, mutav-app | Priority-fee rules, `pay_claim` first (section 9.4) | Open | |
| CU-2 | Most operator transactions set no compute-unit limit | Low ✅ | App | Limits at 1.5× measured | Open | |
| CU-3 | The adapter path through Squads uses the whole invoke stack | Low ◐ | Program, ADR 0027 | Squads approves a budget; allocation runs at top level | Open | |
| Q-1 | Fills run 8 per Squads proposal behind the time lock | Low ◐ | Program (#139) | Approve-then-crank authorization | Open | |
| F-1 | Claim caps are absolute and sized for the pilot | Low ✅ | Config, watch | Watch alert at 70% and a runbook; optional book-relative cap | Open | |
| F-2 | The 60-day post-adjustment cooldown sends about 16% of claims to a Squads approval | Low ✅ | Program (ADR 0032) | Approve only the increase; batch approvals | Open | |
| F-3 | Squads proposal accounts are never closed | Low ◐ | Operations | `rent_collector` and a close crank | Open | |
| F-4 | The rent-payer float only flows out; the payer rule misses fee and income receipts | Low ◐ | Program, layout | Payer ≠ operator on every `init`; time-locked top-up | Open | |
| L-2 | Record reclaim ships off, so the layout locks rent like `main` until it is enabled | Low ◐ | ADR 0036 | Dated gate in the mainnet checklist | Open | |
| NEW-1 | Strict `agency_seq` serializes registrations per agency, and a blind retry registers twice | Low ◐ | ADR 0036, operator | Pin the seq in the outbox; one queue per agency; pack per transaction | Open | |
| NEW-2 | No marker proves that a multi-call read saw one state | Low ◐ | ADR 0036 | `last_mutation_seq` in `AgencyBook` | Open | |
| NEW-3 | `closed_history_root` can be checked only by replaying every close | Low ◐ | ADR 0036 events | Count and root in `GuaranteeFinalized`; signed checkpoints | Open | |
| NEW-4 | A layout `PendingAdjustment` cannot be tied to its guarantee | Low ◐ | Program, layout | Add `guarantee` (110 → 142 bytes) | Open | |
| A-2 | mutav-app has no automated operator; peak volume cannot be signed by hand | Low ✅ | mutav-app | Outbox, KMS signer, resend rules (section 9.5) | Open | |
| A-3 | Anyone can force a heavy read every second with `?fresh` | Low ◐ | App | Honour `fresh` only from transaction routes; rate-limit | Open | |
| A-4 | The history read asks one block time per receipt, and its cache thrashes | Low ◐ | App | Times from events; LRU; pagination | Open | |
| A-5 | "Last operator change" pages a hot address | Low ◐ | App | `RoleAccepted` from the indexer | Open | |
| A-6 | The admin view misses proposals older than 256 indexes | Low ◐ | App | Close finished proposals, then list by multisig | Open | |
| A-7 | The page never reconciles its lists with the on-chain totals | Low ◐ | App | Reconcile; "incomplete list" banner | Open | |
| A-8 | mutav-app's state timeline reads the whole `guarantees` table | Low ◐ | mutav-app | Aggregate or paginate | Open | |
| S-2 | Proposal watching depends on manual index bumps | Low ◐ | Scripts (#147) | Track terminal status from the proposal accounts | Open | |
| S-3 | The outflow scan has twofold headroom at the peak | Low ◐ | Scripts | Page size 1,000 or compute from events | Open | |
| C-1 | The SDK list helpers scan every record | Low ✅ | Client | Deprecate; `verifyAgencyBook`, `listGuaranteesByBook` | Open | |
| E-1 | History pages for closed guarantees need archival RPC history | Low ◐ | App, terms | Name the archival provider | Open | |
| CU-4 | No transaction sets a loaded-accounts data limit | Info | App | Request 1–2 MiB | Open | |
| CU-5 | The compute guard does not cover the newest instructions | Info | Tests | Add them to `compute_unit_table` | Open | |
| Q-2 | A run of dead seqs ahead of the head blocks an 8-fill proposal | Info | App | Prepend `advance_queue_head` in the composer | Open | |
| L-3 | Filing rent in the cost model assumes six times fewer claims than the stress case | Info | Research | Rerun the model; batch filing closes | Open | |
| L-4 | `next_agency_seq` is `u64` but the seed and record hold `u32` | Info | Program, layout | Narrow to `u32` before the freeze | Open | |
| L-5 | The 64-product ceiling rests on `create_product`, not built yet | Info | Program, layout | `product_count < MAX_PRODUCTS` with a negative test | Open | |
| L-6 | ADR 0036 says the book counts `ACTIVE` guarantees; the code counts every guarantee not `CLOSED` | Info | ADR 0036 | Match the wording or the assert | Open | |
| NEW-5 | A closable lease-lock PDA as a middle option for decision D1 | Info | ADR 0036 | Input to D1 | Open | |
| NEW-6 | Layout records hold neither reserve nor `agency_key`, so every scan-based reader must be rewritten | Info | Client, app, scripts | Publish the `agency_key` list in the signed export | Open | |
| C-2 | `fetchClaimFilingsForGuarantee` is a full program scan on the RPC side | Info | Client | `live_filings` and events | Open | |
| E-2 | `eventsOf` decodes without checking `meta.err` | Info | App | Check inside the decoder | Open | |

---

## 4. Detailed findings

### 4.1 Medium

#### A-1. The transparency page and consoles read every guarantee and filing on each request

- **Severity:** Medium ✅ (code trace). Denial of service on a core flow at the target size, with no attacker.
- **Location:** `app/lib/server/chain.ts:268-283` (`readLedgerAccounts`), `chain.ts:214` (`scan`); the `/api/accounts` and `/api/ledger` routes; polled every 8–10 s by `/reserve`, `/operator` and `/admin`.
- **Description:**
  - `readLedgerAccounts` runs two `getProgramAccounts` filtered only by discriminator, one for `Guarantee` and one for `ClaimFiling`, then re-derives a PDA for every guarantee to keep this reserve's accounts.
  - On `main` nothing closes, so each scan covers every guarantee ever signed, not just the active ones.
  - The whole list is serialized to every visitor.
- **Impact:** the coverage, claims and queue panels and the operator and admin consoles stop loading long before 100,000 guarantees. The page that is meant to prove coverage to agencies goes blank.
- **Failure scenario:**
  1. At about 3,500 guarantees plus filings, the JSON response passes Vercel's 4.5 MB limit (about 1.3 KB per row).
  2. At 200,000 guarantees and about 150,000 filings, each scan reads about 75 MB plus 57 MB raw (100 MB plus 76 MB as base64), every 10 s per server instance.
  3. Public RPCs throttle `getProgramAccounts` at about 10 per 10 s, and paid ones time out on responses of this size.
- **Resolution (proposed):**
  - The coverage panel reads only `readReserve` (`VaultState`, config and the reserve token account in one `getMultipleAccounts`), which is O(1) and already exists.
  - Lists come per agency, by `agency_seq` range (ADR 0036), at most 100 records per call, from the indexer of section 9.6, never as the whole book in one response.
  - Until then: a `dataSize` filter, server-side pagination, and a hard limit on the response size.
- **Reference:** section 9.6; ADR 0036 decisions 5 and 8.

#### S-1. The pending-adjustment watch scans every guarantee; blind on a public RPC, noisy at scale

- **Severity:** Medium ✅ (code trace). The guard that audit #3 added for the 48-hour veto (NEW-R3-6) stops working at the target size. Scale aspect of #147.
- **Location:** `scripts/governance/lib/checks.ts:220-228` (`checkPendingAdjustments` calls `src.guarantees`), `scripts/governance/lib/source.ts:100` (`fetchGuaranteesForReserve`, an unfiltered `getProgramAccounts`), `governance/expected-state.devnet.json:69` (`alertCount` 3 per 24 h).
- **Description:**
  - Every six hours the watch reads every guarantee ever made to find those with `pendingAt ≠ 0`.
  - The thresholds are absolute counts sized for the pilot.
- **Impact:** either the check fails on every run, or it raises CRITICAL on every run. In both cases a real out-of-pattern adjustment is not seen during its veto window.
- **Failure scenario:**
  1. At 200,000 guarantees the scan is about 75 MB. The public-RPC fallback refuses it, so the check exits with code 2 each run.
  2. With a paid RPC it succeeds, but yearly rent adjustments on 100,000 active guarantees are about 274 proposals a day. `alertCount 3/24h` and the at-full-cap counter fire CRITICAL four times a day, and the alert becomes noise.
- **Resolution (proposed):**
  - Read `PendingAdjustment` accounts (layout) or `CoverAdjustmentProposed` events from the indexer, not every guarantee.
  - Alert on a rate against the expected volume: adjustments a day predicted from the anniversaries in the book, with an absolute ceiling per agency.
  - Needs NEW-4, so that a pending adjustment can be tied to its guarantee and agency.
- **Reference:** #147; audit #3 NEW-R3-6; ADR 0032.

#### L-1. Layout `IncomeReceipt`: 367 bytes, one per fee invoice, never closed

- **Severity:** Medium ✅ (code trace). Rent that grows without end and is never refunded, fixed into the layout at the freeze; after the freeze, shrinking it needs a new account version.
- **Location:** layout `programs/mutav/src/state/next/income.rs:11-26` (`_reserved: [u8; 256]`, "Never closed"); `constants.rs:417` (`INCOME_RECEIPT_SIZE = 367`, against 143 on `main`); ADR 0036 R9 ("a never-closed account keeps at least 256 bytes and one third"); `contribute_fees` creates one per invoice (spec §5.3, "batched per invoice").
- **Description:**
  - The receipt exists to make each invoice count once. It is written once and never changed.
  - R9 gives it 256 bytes of headroom because it never closes. That makes sense for `AgencyBook`, which is rewritten for years, but not for a write-once record: new fields can go in a new `version`.
  - The cost model and ADR 0036 §7 leave the receipt out of the rent totals.
- **Impact:** at one invoice per agency per month (mutav-app indexes invoices `by_agency_period`, `convex/schema.ts:931-978`), receipts lock about 66 SOL a year at the peak, about 221 SOL (R$86k) by year 5, and keep growing. That passes the guarantee records' rent in year 4 and breaks the "flat once steady" property of ADR 0036. If invoices were ever per guarantee per month, it would be about 1.3 million receipts and over 3,000 SOL a year.
- **Failure scenario:** 2,200 agencies × 12 invoices = 26,400 receipts a year × (128 + 367) bytes × 5,080 lamports = 66 SOL a year, forever.
- **Resolution (proposed), decided before the layout freeze:**
  - (a) Amend R9: a **write-once** never-closed record keeps at most 32 bytes reserved (367 → 143 bytes, −61%). Or
  - (b) Make receipts closable to `rent_collector` after a reconciliation delay, with a monotonic `fee_seq` (in `VaultState` or `AgencyBook`) to keep each invoice counted once. Or
  - (c) One receipt per reserve and period, holding the root of that period's invoice hashes.
  - Add receipts to `rent-model.ts` and to the ADR 0036 rent table either way.
- **Reference:** ADR 0036 R9 and §7; section 9.3.

### 4.2 Low: compute, contention and fees

#### CU-1. `VaultState` is the single write-hot account and no operator transaction sets a priority fee

- **Severity:** Low ✅. **Location:** every instruction that writes `state` (for example `pay_claim.rs:45`, `register_guarantee.rs:44`, `refresh.rs:31`); `app/lib/server/compose.ts:796-799` ("No priority fee is set").
- **Description:** every fee, claim, registration, close, finalize, deposit, refresh and queue advance in a reserve takes the write lock on its `VaultState`. Throughput is ample (section 9.2), but scheduling is a fee market: at zero priority fee, the operator's `pay_claim` loses to any bidder for that lock. Anyone may also list `VaultState` as writable in an unrelated transaction. About nine 1.4M-CU transactions per block fill its 12M-CU budget, for roughly 0.4 SOL an hour in base fees.
- **Impact:** a claim payment can miss its blockhash window again and again under congestion. The rule that a claim payment is never refused does not hold for latency.
- **Resolution (proposed):** the tiered priority-fee rules of section 9.4, with `pay_claim` first; send through a staked connection and rebroadcast until `lastValidBlockHeight`. ADR 0033 reserves are the lever for horizontal scale.

#### CU-2. Most operator transactions set no compute-unit limit

- **Severity:** Low ✅. **Location:** `app/lib/server/compose.ts:804-816` (limits only for `pay_claim`, fills, `refresh`, `set_config`).
- **Description:** `register_guarantee` (39.9k CU measured), `file_claim` (41.1k), `contribute_fees` (51.4k), `adjust_cover`, `finalize_cover_adjustment`, `settle_payout` and `close_guarantee` reserve the 200k default, four to five times what they use.
- **Impact:** free today; with any priority fee they pay four to five times more, and the scheduler packs fewer of them per block.
- **Resolution (proposed):** limits at about 1.5× measured, re-measured after the layout pass: register 65k, file 65k, contribute 80k, adjust and finalize 60k, settle 40k, close 50k.

#### CU-3. The adapter path through Squads uses the whole invoke stack

- **Severity:** Low ◐. **Location:** `docs/spec.md:959`; ADR 0027 decision 4 (Squads executes `allocate` and `deallocate`).
- **Description:** Squads (1) → mutav (2) → adapter (3) → venue (4) → token program (5). Height 5 is the limit. A venue that makes one more CPI fails, for example a vault that CPIs into a lending program, a venue that creates an associated token account, or a Token-2022 asset with a hook.
- **Impact:** those venues are ruled out for the reserve. No reserve assets are at risk and no migration is forced.
- **Resolution (proposed):** take Squads out of the chain, as ADR 0027 A3 already does for swaps. Squads approves an `AllocationBudget` (amount, venue, deadline), and a narrow executor calls `allocate` at top level: mutav (1) → adapter (2) → venue (3) → token (4). Run plan tasks 13–14 against each real venue binary and assert the stack height. SIMD-0268 (height 8) is not scheduled.

#### Q-1. Fills run 8 per Squads proposal behind the time lock

- **Severity:** Low ◐; Medium once outside capital is in. **Location:** `fulfil_deposits.rs:62`, `fulfil_redeems.rs:112` (`MAX_FULFIL_BATCH = 8`, `constants.rs:180`); spec §2 (24-hour time lock).
- **Description:** each batch is one protocol-admin proposal through Squads and its time lock. The throughput side of #139: 400 redemptions are 50 proposals, and one partial batch makes the later ones fail.
- **Resolution (proposed):** Squads approves one authorization `{to_seq, nav_bounds, max_assets, expires_at}`, stored in `VaultState`'s reserved bytes, and anyone executes it in batches of 8. This also removes #139's race on the queue head. Alternatively, enable ADR 0025's permissionless exit fallback before outside capital (redemptions only).

#### F-1. Claim caps are absolute and sized for the pilot

- **Severity:** Low ✅. **Location:** `pay_claim.rs:125-131` (`max_claim_per_call`), `pay_claim.rs:150-157` (`max_claim_per_period`); ADR 0028 (R$20k per 31 days).
- **Description:** at the peak, about 2,750 claims a month at about R$3k–5k each is R$8M–14M per 31 days. With pilot caps, `pay_claim` refuses with `ClaimPeriodCapExceeded`, and every claim above R$15k needs its own time-locked `approve_claim`.
- **Impact:** a liveness fault on the claim path if the caps are not raised as the book grows. Raising them also raises the bound on a compromised operator key.
- **Resolution (proposed):** a governance-watch alert at 70% use of the window and a runbook to raise the caps with the book. Optionally, an effective cap of `max(absolute, bps × remaining_cover_total)` under a protocol ceiling. Per-reserve caps under ADR 0033 keep each bound small.

#### F-2. The 60-day post-adjustment cooldown sends about 16% of claims to a Squads approval

- **Severity:** Low ✅. **Location:** `pay_claim.rs:143-151`; `constants.rs:131` (`COVER_ADJUST_CLAIM_COOLDOWN_SECS` = 60 days); ADR 0032. Related to #143.
- **Description:** a claim filed within 60 days of a cover adjustment needs `approve_claim` at any amount. If every lease adjusts yearly through `adjust_cover`, about 60/365 ≈ 16% of active guarantees are inside the cooldown at any time, and claims cluster after rent raises.
- **Impact:** at the stress claim rate, about 450 proposals and 900 hardware-wallet approvals a month, each behind the time lock.
- **Resolution (proposed):** inside the cooldown, require approval only for the part of the claim above the leg's cover before the adjustment; and batch approvals in one vault transaction a day (about 25–50 per message with an address lookup table). Check against the fix for #143 first.

#### F-3. Squads proposal accounts are never closed

- **Severity:** Low ◐. **Location:** `app/lib/proposal-decode.ts:402` ("rent stays in the accounts"); no call to the Squads close instructions.
- **Description:** about 0.0045 SOL per proposal (vault transaction and proposal accounts). At the F-2 volume, about 24 SOL a year.
- **Resolution (proposed):** set the multisig `rent_collector` to the treasury and close executed proposals with a crank. This also bounds A-6.

#### F-4. The rent-payer float only flows out; the payer rule misses fee and income receipts

- **Severity:** Low ◐. **Location:** ADR 0036 (refunds to `rent_collector`); layout `contribute_fees.rs:81` and `sweep_income` (a free `payer` signer).
- **Description:** refunds go to the cold `rent_collector`, so the hot rent-payer drains about 15.5 SOL a month net at the peak. The payer ≠ operator rule covers register, file, adjust and `open_book`, not the receipts, and the layout does not enforce it anywhere yet.
- **Resolution (proposed):** payer ≠ operator on every `init`; a time-locked cold-to-hot top-up; about 30 SOL hot, with an alert below 30 days of runway.

#### L-2. Record reclaim ships off, so the layout locks rent like `main` until it is enabled

- **Severity:** Low ◐. **Location:** ADR 0036 (`close_delay_secs = 0` until an event-replay test passes and the indexer is live).
- **Description:** while reclaim is off, closed guarantees and filings keep their rent: about +69 SOL and +46 SOL by year 5. When it is enabled, a backlog of 40,000+ closes needs batched cranks.
- **Resolution (proposed):** put a dated gate in the mainnet checklist; budget the rent-payer float for reclaim off; batch the backlog about 10 closes per transaction.

### 4.3 Low: layout design (ADR 0036)

#### NEW-1. Strict `agency_seq` serializes registrations per agency, and a blind retry registers twice

- **Severity:** Low ◐. **Location:** ADR 0036 decisions 2 and 11 (`register_guarantee` requires `agency_seq == next_agency_seq`), cutover "in one batch".
- **Description:**
  - Solana does not order separate transactions, so an agency can have one registration in flight per confirmation. A dropped transaction makes every pipelined successor for that agency fail with `AgencySeqMismatch`.
  - A retry that re-reads `next_agency_seq` after a landing it never saw registers the same lease a second time. The duplicate holds cover × c until someone voids it.
- **Failure scenario:** a 10,000-guarantee agency cut over one transaction per guarantee takes 1–3 hours; one drop fails the rest of the queue, and each failure costs a fee and a KMS signature.
- **Resolution (proposed):**
  - Pin the seq in the operator outbox when the job is queued; never re-derive it on retry. Before re-sending, read `(agency, seq)` and compare its `refs_root`.
  - One queue per agency; pack several in-order `register_guarantee` for one agency into one transaction (with an address lookup table), or use an ordered bundle.
  - In the program, make the seq check the first check, so a mismatch fails cheaply. The cutover runbook batches by agency.
  - See NEW-5 for lease uniqueness.

#### NEW-2. No marker proves that a multi-call read saw one state

- **Severity:** Low ◐. **Location:** ADR 0036 (the watch's Σ books = `VaultState` check "at one slot"); layout `state/next/book.rs`.
- **Description:** `getMultipleAccounts` takes at most 100 keys, so a book and its records span several calls at different slots, and `AgencyBook` has no mutation marker. At about 30,000 book writes a month, the watch's Σ check would raise a false CRITICAL about every two months, and a large agency would sometimes see "your book doesn't match".
- **Resolution (proposed):** a `last_mutation_seq: u64` in the book's reserved bytes, written by all six writers. Verifiers read the book, then the records, then the book again, and retry if it moved. The watch brackets on `VaultState.mutation_seq` and `books_opened`.

#### NEW-3. `closed_history_root` can be checked only by replaying every close

- **Severity:** Low ◐. **Location:** ADR 0036 decision 9 (`closed_history_root` as a sequential fold; `GuaranteeFinalized` carries no index or root).
- **Description:** checking the root means replaying every close since genesis (100,000+ events). One missing archived event invalidates everything after it, and the gap cannot be located.
- **Resolution (proposed):** `GuaranteeFinalized` carries `closed_history_count` and `root_after`; publish signed periodic checkpoints. Decide before the event set freezes.

#### NEW-4. A layout `PendingAdjustment` cannot be tied to its guarantee

- **Severity:** Low ◐. **Location:** layout `state/next/guarantee.rs` (`PendingAdjustment`, 110 bytes; no `guarantee`, reserve or `agency_key`).
- **Description:** the veto watch cannot attribute a pending adjustment or compute its step without an indexer.
- **Resolution (proposed):** add `guarantee: Pubkey` (110 → 142 bytes). The account is transient, so this could also change later after a drain, but it is cheapest now.

### 4.4 Low: operator, app, scripts and client

#### A-2. mutav-app has no automated operator; peak volume cannot be signed by hand

- **Severity:** Low ✅. **Location:** mutav-app: no KMS signer, outbox or Solana sender; the only Solana code reads (`convex/reserve/reader.ts:90-98`, `squadsReader.ts`). ADR 0010: the operator signs `register_guarantee` by hand from `/operator`. Pilot app `use-tx.ts:66-78` polls a signature for 90 s and never checks `lastValidBlockHeight`.
- **Description:** at the peak, about 45,000 operator transactions a month (about one a minute around the clock) and about 60,000 KMS signatures (operator and rent-payer keys). The mutav-app architecture note "Convex never signs custody or fund moves" also conflicts with the plan of KMS-backed Convex Actions; section 8.3 lists this as an open question.
- **Resolution (proposed):** the operator runtime of section 9.5. Every `main` operator instruction already has an on-chain idempotency key (section 6), so retries cannot double-pay once the outbox follows those keys.

#### A-3. Anyone can force a heavy read every second with `?fresh`

- **Severity:** Low ◐. **Location:** `app/lib/server/read-cache.ts:80, 132` (`FRESH_TTL_MS` 1 s; any query string misses the CDN).
- **Description:** one request a second becomes two full scans a second per instance (A-1), over 100 MB/s of RPC egress at scale.
- **Resolution (proposed):** honour `fresh` only from transaction routes or with a short-lived token from `/api/tx`; rate-limit per IP.

#### A-4. The history read asks one block time per receipt, and its cache thrashes

- **Severity:** Low ◐. **Location:** `chain.ts:105-106, 326-339`.
- **Description:** the cache is cleared whole at 4,096 entries. With 60,000 receipts, every 10-second read asks for at least 56,000 block times.
- **Resolution (proposed):** take times from the `FeesContributed` and `IncomeSwept` events in the indexer; use an LRU; paginate the receipts.

#### A-5. "Last operator change" pages a hot address

- **Severity:** Low ◐. **Location:** `app/lib/server/operator.ts:92-93` (last 50 signatures of `VaultConfig`).
- **Description:** `VaultConfig` is in almost every transaction, so 50 signatures are about 40–60 minutes at the peak, and the panel almost always says "no accept_role in the last 50".
- **Resolution (proposed):** `RoleAccepted` from the indexer, or an `operator_accepted_at` field in config.

#### A-6. The admin view misses proposals older than 256 indexes

- **Severity:** Low ◐. **Location:** `app/lib/server/squads.ts:239, 251` (`MAX_PROPOSAL_SCAN` 256, "a handful a week").
- **Description:** at the F-1 and F-2 volume there are hundreds of proposals a month. An approved, never-executed proposal older than 256 indexes leaves both the admin view and the forward-looking watch; executing it later shows only as config drift.
- **Resolution (proposed):** close finished proposals (F-3), then list by multisig with a `memcmp` filter, or read from the indexer.

#### A-7. The page never reconciles its lists with the on-chain totals

- **Severity:** Low ◐. **Location:** `app/components/reserve/sections/Coverage.tsx:247-248, 375-391`.
- **Description:** the page shows the `VaultState` totals and the scanned lists side by side but never checks Σ remaining = `remaining_cover_total` or count = `active_guarantees`. Providers can silently truncate `getProgramAccounts`, so a short per-agency roll-up looks real.
- **Resolution (proposed):** reconcile and show an "incomplete list" banner; on the layout, reconcile against the books.

#### A-8. mutav-app's state timeline reads the whole `guarantees` table

- **Severity:** Low ◐. **Location:** mutav-app `convex/guarantees/useCases.ts:667` (`getStateTimelineByPeriod`).
- **Description:** Convex read limits stop it at about 10,000–32,000 rows; the code comments already name the ceiling.
- **Resolution (proposed):** an aggregate per period, or pagination.

#### S-2. Proposal watching depends on manual index bumps

- **Severity:** Low ◐. **Location:** `scripts/governance/lib/checks.ts:104-122` (`lastKnownTransactionIndex`). Scale aspect of #147.
- **Description:** each execution needs a person to raise the index and commit an intent file. At `approve_claim` volume the watch sits on HIGH, which hides an unexpected proposal.
- **Resolution (proposed):** track terminal status from the proposal accounts instead of a manual high-water mark; generate intent files from the app.

#### S-3. The outflow scan has twofold headroom at the peak

- **Severity:** Low ◐. **Location:** `checks.ts:303-325` (stops at 500 transactions per 7-hour window).
- **Description:** about 250 transactions touch the reserve token account per window at the peak, about 970 if invoices were per guarantee.
- **Resolution (proposed):** page size 1,000 (the RPC maximum), or compute outflows from `ClaimPaid` and `RedeemsFulfilled` events.

#### C-1. The SDK list helpers scan every record

- **Severity:** Low ✅. **Location:** `clients/js/src/reads.ts:78-117, 252-268` (`fetchGuaranteesForReserve`, `fetchIncomeReceiptsForReserve`).
- **Description:** public API doing an unfiltered `getProgramAccounts` and a PDA match per account. They fail at the target size, and on the layout they cannot work at all (NEW-6).
- **Resolution (proposed):** deprecate; ship `verifyAgencyBook` and `listGuaranteesByBook(range)` (ADR 0036 decisions 5 and 8.9).

#### E-1. History pages for closed guarantees need archival RPC history

- **Severity:** Low ◐. **Location:** per-guarantee `getSignaturesForAddress` in the app.
- **Description:** bounded (about 10 signatures a guarantee) but years back; free and pruned RPCs return nothing. The coverage proof does not depend on it (dense seqs prove completeness).
- **Resolution (proposed):** name the archival provider in the terms (ADR 0036 decision 8.2); never page the program id or `VaultConfig` on a request path.

### 4.5 Informational

- **CU-4. No transaction sets a loaded-accounts data limit.** `compose.ts:790-830`, `scripts/devnet/lib/compute.ts`. Each transaction is charged block cost for the 64 MiB default (about 16k CU, 20–30% of a hot transaction's cost against the per-account budget). Request 1–2 MiB. Verify against the Agave version in use.
- **CU-5. The compute guard does not cover the newest instructions.** `tests/tests/compute.rs` and `compute-units.md` lack `adjust_cover`, `finalize_cover_adjustment`, `cancel_cover_adjustment` and the layout book writers. Add them to `compute_unit_table`.
- **Q-2. A run of dead seqs ahead of the head blocks an 8-fill proposal.** `advance_queue_head.rs:55-88`. More than about 12 consecutive dead seqs (without an address lookup table) leave no room for 8 fills. The fill composer should prepend `advance_queue_head` in the same transaction. Spam costs the attacker more than the crank (spec, accepted).
- **L-3. Filing rent in the cost model assumes six times fewer claims than the stress case.** The model uses 0.05 filings per guarantee-year; 2.5% a month is about 0.3. ADR 0036's "0 to 2 filings in one transaction" undercounts long defaults with 10–30 monthly filings. Rerun the model at both rates; the reclaim crank batches about 10 `close_claim_filing` per transaction.
- **L-4. `next_agency_seq` is `u64` but the seed and record hold `u32`.** Layout `state/next/book.rs:22`. Unreachable at scale; narrow it to `u32` before the freeze, or require `u32::try_from` in `register_guarantee`.
- **L-5. The 64-product ceiling rests on `create_product`, not built yet.** Layout `instructions/admin/mod.rs:149-153`: `product_mask.checked_shr(product_count)` passes for any mask once `product_count ≥ 64`. With `overflow-checks = true` the shift panics instead of aliasing, so it fails closed. `create_product` must require `product_count < MAX_PRODUCTS`, with a negative test.
- **L-6. ADR 0036 says the book counts `ACTIVE` guarantees; the code counts every guarantee not `CLOSED`.** ADR 0036 (`|ACTIVE| == guarantee_count`) against `book.rs:20`. The verification script would fail for `ENDING`, `ENDED` and `EXHAUSTED` guarantees. Match the wording or the assert.
- **NEW-5. A closable lease-lock PDA as a middle option for decision D1.** `["lease", reserve, lease_id_hash]`, no data beyond discriminator and bump, created by `register_guarantee` and closed with the record. Uniqueness while the record lives (the only window where a duplicate can be claimed), about 0.7M lamports per live guarantee, refundable, no sunk tombstones. Adds one account and about 3k CU to register and close.
- **NEW-6. Layout records hold neither reserve nor `agency_key`.** A `getProgramAccounts` result cannot be attributed, so `readLedgerAccounts`, `readLedgerHistory`, the SDK scans and the watch must be rewritten, not ported. Books can be listed with no `getProgramAccounts` if the `agency_key` list goes in the signed export: derive the book PDAs, `getMultipleAccounts`, require count = `books_opened`. LGPD exposure is that of the books themselves (D2).
- **C-2. `fetchClaimFilingsForGuarantee` is a full program scan on the RPC side.** `reads.ts:125` (`memcmp` on `guarantee`). Use `live_filings` and `ClaimFiled` events.
- **E-2. `eventsOf` decodes without checking `meta.err`.** `chain.ts:390`. Only the caller filters. Check inside the decoder, so a reused decoder cannot read a failed transaction's inner instructions.

---

## 5. Design decisions taken during the review

None. Every fix that touches an ADR is a proposal for Julia: L-1 (amend ADR 0036 R9), F-2 (ADR 0032), CU-3 (ADR 0027), Q-1 (ADR 0025), NEW-1 to NEW-4 and L-4 to L-6 (ADR 0036, before the layout freeze).

---

## 6. Confirmed-sound properties

- **No instruction iterates guarantees, agencies, books or reserves.** Coverage, NAV, mode and the gates read O(1) running sums in `VaultState`; `refresh` is independent of the book.
- **Every loop is capped:** fills at `MAX_FULFIL_BATCH` 8, `advance_queue_head` by `max: u8` and the account budget, the claim ring at 31 days (a longer gap clears in one step), `set_config`'s duplicate check at 24 parameters, the allowlist proof at 32 levels, legs at 4.
- **No account grows with the book.** No `realloc` anywhere; the largest account is `ReserveConfig` at 1,256 bytes, far from ADR 0037's 10 KB trigger.
- **Compute is O(1) per instruction.** The worst measured case is `initialize` through Squads at 210,469 CU; every operator instruction is ≤ 61k CU direct. `pay_claim` has a 120k limit (2× headroom).
- **Integer widths hold at the target.** Money sums are `u64` with checked arithmetic and `u128` products (3×10¹⁵ base units at R$3B of cover, against 1.8×10¹⁹). Counters are `u32`/`u64`; layout timestamps are `u32` written with checked casts, good until 2106.
- **The coverage proof is O(1).** `VaultState`, the config and the reserve token account in one `getMultipleAccounts` (`readReserve`, `coverageFromAccounts`).
- **The book design makes an agency's proof O(seqs ÷ 100),** and dense seqs prove that a missing seq is a reclaimed record, without events.
- **Every `main` operator instruction has an on-chain idempotency key:** the id PDA (register), the notice PDA (file), status plus `expected_amount` (pay), the invoice PDA (fees), the income PDA (sweep), status (settle, close) and `AdjustmentPending` (adjust).
- **CPI depth is within the limit** on every path in today's binary (at most 4, a protocol-admin cancel through Squads). Event self-CPIs are siblings of token CPIs, not nested. The reserve mint refuses transfer hooks.
- **Config accounts are read-only on every hot path**, in both `main` and the layout.
- **Event authenticity:** only MUTAV can sign its event-authority PDA (`events.rs:115`).
- **Base fees are negligible:** about 3.6 SOL a year at the peak (section 9.4).

---

## 7. OWASP Smart Contract Top 10 (2026): changes since the last review

No change in category. The scale findings fall under **SC10 (denial of service)**: A-1 and S-1 are availability failures of off-chain readers, CU-1 is scheduling latency on a write-hot account, and F-1 is a liveness cap. None is reachable as an on-chain DoS of the program by an unprivileged party beyond the write-lock griefing noted in CU-1, which costs the attacker more than it delays.

---

## 8. Deferred items and residual risks

### 8.1 Not reviewed in depth

- The layout writers, events and `register_guarantee` of ADR 0036 are not built; NEW-1 to NEW-4 and L-4 to L-6 are against the ADR text and the state structs.
- Venue CPI depth for Etherfuse, Nora and Meteora (CU-3 in practice).
- AWS KMS Ed25519 and Convex limits (A-2) against current documentation.

### 8.2 Proposed gates before the layout freeze

1. L-1 decided (R9 amended or receipts closable).
2. NEW-2, NEW-3 and NEW-4 decided, since they change account fields or the event set.
3. L-4, L-5 and L-6 fixed or written into ADR 0036.
4. CU-5: the compute guard covers every instruction, the layout book writers included, measured.

### 8.3 Open inputs

- **Claim rate.** The stress case here (2.5% of active guarantees a month) against the cost model's 0.05 filings per guarantee-year. ADR 0028's 2.5% is arrears as a share of annual rent, not a claim frequency. Filing rent and approval volume move sixfold between them.
- **Fee invoice granularity.** Assumed one invoice per agency per month (mutav-app invoices by agency and period). Per guarantee would multiply L-1 and S-3 by about 50.
- **Who signs operator transactions:** KMS-backed Convex Actions, against the mutav-app note "Convex never signs custody or fund moves".
- **Peak active.** 30-month leases and 200,000 signed in five years give about 110,000 active from month 42; exactly 100,000 needs about 24-month average lives.
- **Solana parameters at 200 ms slots** (SIMD-0525) and the loaded-data charge (CU-4).

### 8.4 Residual risks

- Throughput rests on one `VaultState` per reserve. Headroom is about 10⁴ over average demand, but a hostile bidder can delay `pay_claim` for the cost of the fees (CU-1).
- The coverage proof is O(1), but its completeness (Σ records = totals) is checked only by property tests until the indexer and the book verifier exist (A-7, NEW-2).
- Rent locked in never-closed accounts grows with history until L-1 and L-2 are resolved.

---

## 9. The scale model

### 9.1 Load model

| Input | Value | Source |
|---|---|---|
| Contracts signed | 200,000 in five years | Julia, 2026-12-06 |
| Lease term | 30 months | Cost model |
| Signing ramp | linear over 12 months to 3,700 a month, then flat | This audit |
| Active guarantees | about 110,000 from month 42 | Derived |
| Agencies | about 2,200 (one per 50 active) | This audit |
| Claims (stress) | 2.5% of active a month: about 2,750 a month at the peak, 110,000 in five years | Handoff; see 8.3 |
| Cover adjustments | one a year per guarantee (ADR 0032) | |
| Fee invoices | one per agency per month | mutav-app `by_agency_period` |
| Record life (layout) | 43 months: 30 + 12-month tail + 1-month close delay | ADR 0036 |

### 9.2 Write-hot accounts and throughput

`ProtocolConfig`, `ReserveConfig` and `VaultConfig` are read-only on every hot path. `VaultState` is written by every operator, capital and public writer of its reserve. `AgencyBook` adds per-agency contention only.

| Instruction | Writable shared accounts | CU (measured, `main`) | Layout |
|---|---|---|---|
| `register_guarantee` | `VaultState` | 39,906 | + `AgencyBook`; spike 43,167, about 52–55k with config reads (estimate) |
| `close_guarantee` | `VaultState` | 31,300 | + book; spike 35,077 |
| `contribute_fees` | `VaultState`, reserve token account, treasury | 51,403 | + receipt (L-1) |
| `file_claim` | `VaultState` | 41,078 | + book (+4.2k, estimate) |
| `pay_claim` | `VaultState` (claim ring), reserve, payments account | 51,707 / 60,779 worst | + book; about 66–75k (estimate) |
| `settle_payout` | none | 22,706 | |
| `approve_claim` | none | 24,140 direct, 48,194 through Squads | |
| `refresh` | `VaultState` | 37,462 / 49,753 | |
| `fulfil_*` (8) | `VaultState`, reserve, queues, share mint | 148k / 163k direct, 179k / 197k through Squads | |
| `initialize` | everything | 172,946 direct, 210,469 through Squads | split in three; not measured |

**Ceiling per block on `VaultState`** (12M CU; block cost = execution + 720 per signature + 300 per write lock + the loaded-data charge): 150–222 `pay_claim`, 169–220 `contribute_fees`, 206–285 `register_guarantee`. A mixed load is about 150–285 per block, 375–710 per second.

| Burst at the peak | Time on `VaultState` |
|---|---|
| 100,000 fee contributions (if ever per guarantee) | 455–592 blocks, 3–4 minutes |
| One month of invoices (about 2,200) | seconds |
| 100,000 registrations | 2.3–3.2 minutes |
| 10× claim day (2,750 filings and payments) | 10–13 seconds |

### 9.3 Rent

At 5,080 lamports per byte, SOL at R$390. Year 5, stress claim rate.

| Account | `main` size | `main` closes? | `main` SOL | Layout size | Layout closes? | Layout SOL |
|---|---|---|---|---|---|---|
| `Guarantee` | 377 B | never | 513 (200,000 records) | 192 B | to `rent_collector` after 43 months | 257 (325 with reclaim off, L-2) |
| `ClaimFiling` | 380 B | never | 284 (47 at the cost model's rate) | 160 B | with its guarantee | 115 (161 reclaim off) |
| `IncomeReceipt` (fees) | 143 B | never | 121 | 367 B | never (L-1) | 221, +66 a year |
| `AgencyBook` | – | – | – | 256 B | never | 4 |
| `PendingAdjustment` | – | – | – | 110 B | after finalize or cancel, to its payer | ≤ 11, revolving |
| **Total** | | | **918 SOL ≈ R$358k** | | | **≈ 601 SOL ≈ R$234k** (≈ 379 SOL with L-1 fixed) |

- At the steady state (about 110,000 active), the layout holds about 143,000 live guarantee records, 233 SOL. The handoff's first estimate (160–220 SOL for 100,000 records) is right per 100,000 records at 192 bytes (163 SOL), but understates what 100,000 *active* guarantees hold, because records live 13 months past the lease.
- After SIMD-0437's later steps: × 0.51 at 2,575, × 0.26 at 1,322, × 0.14 at 696. Accounts created at today's rate keep their excess until `withdraw_excess_rent` (ADR 0036) exists.

### 9.4 Transactions, fees and the priority-fee rules

| Event | Per lease | Peak year | Five years |
|---|---|---|---|
| `register_guarantee` (2 signatures) | 1 | 44,400 | 200,000 |
| `adjust_cover` + `finalize_cover_adjustment` | 2 pairs | 110,000 + 110,000 | 367,000 + 367,000 |
| `record_liability_end`, `close_guarantee`, reclaim | 1 each | about 40,000 each | about 45,000–90,000 each |
| `contribute_fees` | per invoice | 26,400 | 88,000 |
| `file_claim`, `pay_claim`, `settle_payout` | 0.75 (stress) | 33,000 each | 110,000 each |
| `approve_claim` through Squads (F-2) | | 21,700 tx unbatched, about 3,600 batched | 72,000 |
| **Total** | about 15 signatures, R$0.06 | **534,000 tx, 3.6 SOL ≈ R$1.4k** | **1.6M tx, 11.4 SOL ≈ R$4.4k** |

**Proposed priority-fee rules** (price from `getRecentPrioritizationFees` over the accounts each transaction writes: `VaultState`, reserve, payments account):

| Tier | Instructions | CU limit | Price (micro-lamports per CU) | Cost per transaction |
|---|---|---|---|---|
| A | `pay_claim`; `file_claim` and approval executes with a legal deadline under 24 h | 120k | p75 of recent fees, floor 20,000, cap 2,000,000; doubles on each re-send after the blockhash expires | 2,400 to 240,000 lamports |
| B | register, file, contribute, settle, close (void), Squads execute | per CU-2 | p50, floor 5,000, cap 500,000 | up to about 32,500 lamports |
| C | cranks: adjust, finalize, liability end, close (released), reclaim | 60k | p25, cap 50,000; off-peak batches; defer above cap | up to about 3,000 lamports |

- Tiering keeps MUTAV's own crank bursts from outbidding `pay_claim` on the shared `VaultState` lock.
- Send through a staked connection and rebroadcast every 2 s until `lastValidBlockHeight`; this matters more than the price.
- Expected spend about 0.3–0.5 SOL a year; about 14 SOL a year if every transaction hits its cap. Alert above 2 SOL a month.

### 9.5 Operator throughput and the runtime mutav-app needs

- **Volume at the peak:** about 45,000 transactions a month (about 25,000 permissionless cranks) and about 60,000 KMS signatures. Average about 0.025 signatures a second; bursts of about 10 a second during cutovers.
- **KMS:** AWS KMS supports Ed25519 keys; its signing quota (hundreds a second per account and region, adjustable) leaves about 10⁴ headroom. Under US$2 a month. To verify.
- **Convex:** actions run at most once with no automatic retry, so durability lives in a mutation-written outbox.
- **Runtime requirements (A-2):**
  1. An outbox row written by a mutation, unique on the natural key (lease id and `agency_seq`, `notice_ref_hash`, `invoice_ref_hash`, guarantee and anniversary).
  2. Store the signature, `lastValidBlockHeight` and the payload hash.
  3. Re-sign only when the old signature can no longer land: `getSignatureStatuses` with history returns nothing **and** the block height has passed `lastValidBlockHeight`.
  4. Confirm at `finalized`; fees per section 9.4; pack several crank instructions per transaction.
  5. Two KMS keys: operator and rent-payer.
  6. One queue per agency for registrations (NEW-1).

### 9.6 Off-chain reads and the indexer

| Proof | Reads | At 200,000 |
|---|---|---|
| Reserve ≥ required coverage | `VaultState`, config, reserve token account | 1 call, about 2 KB |
| Σ records = totals (layout) | every `AgencyBook`, Σ against `VaultState`, count = `books_opened` | about 22 calls; complete with no `getProgramAccounts` if the `agency_key` list is published (NEW-6) |
| An agency's own guarantees | its book, then seqs `0..next_agency_seq` | about 30 calls for 3,000 guarantees |
| Full audit of every record | every live record by seq | about 2,000 calls, 38 MB, about 7 minutes on a public endpoint |

**Minimum indexer:**

1. **Holds** every decoded program event from the self-CPI inner instructions, keyed by (signature, outer instruction index, inner-instruction index) and ordered by (slot, transaction index, outer, inner), accepted only when `meta.err` is null, the program is MUTAV and the event authority is MUTAV's PDA; a per-reserve `event_seq` carried by every event for gap detection (`mutation_seq` counts guarantee changes only); current state per (reserve, `agency_key`, `agency_seq`); filings by notice hash; books; `VaultState` per slot; the admin multisig's proposals.
2. **Finality:** ingest `finalized` only (with Alpenglow live, finality takes about 150 ms, so there is no provisional step). Proof outputs (exports, checkpoints, agency proofs) use finalized data only. (The app today caches confirmed decodes forever in unbounded maps, `chain.ts:378` and `operator.ts:58`.)
3. **Backfill:** 2–5 million program transactions in five years, from an archival source (a BigTable-backed provider, Old Faithful, or Geyser going forward), never a pruned RPC. Resume from the last finalized signature; reconcile each run by comparing rebuilt books and `VaultState` with on-chain values bracketed by `mutation_seq` (NEW-2).
4. **Verification of what it serves:** the coverage figure is read live from the chain; lists carry the book and `VaultState` slot so a client can spot-check them; history ships with `closed_history_count` and root checkpoints (NEW-3); the signed public export lets anyone rebuild the state.

### 9.7 CPI depth

Stack height counts the top-level instruction as 1; the maximum is 5.

| Path | Chain | Height |
|---|---|---|
| Operator (fees, pay, sweep) | mutav → token; mutav → event (siblings) | 2 |
| Investor `claim_assets`, `cancel_*` | mutav → associated token → system or token | 3 (4 if the investor is a Squads vault) |
| Protocol admin through Squads (fills, config, approvals) | Squads → mutav → token or event | 3 |
| Protocol-admin cancel through Squads | Squads → mutav → associated token → token or system | 4 |
| Swap (ADR 0027 A5), if Squads signs | Squads → mutav → DLMM → token | 4–5 |
| Adapter allocate (CU-3) | Squads → mutav → adapter → venue → token | **5, at the limit** |
