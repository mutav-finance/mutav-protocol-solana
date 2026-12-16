# Math reference

This page gives every formula the MUTAV reserve program computes, with its rounding direction. It is for integrators and auditors who need to reproduce a number. The rule behind each formula is in [specification section 4](../spec.md#4-invariants-and-formulas). The [client SDK](client-sdk.md) mirrors these formulas exactly in `bigint`.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`: [`math.rs`](../../programs/mutav/src/math.rs), [`coverage.rs`](../../programs/mutav/src/coverage.rs), [`pricing.rs`](../../programs/mutav/src/pricing.rs), [`state/state.rs`](../../programs/mutav/src/state/state.rs) and the handlers named in each section.

## Conventions

| Item | Rule |
|---|---|
| Units | Base units of the settlement asset. The pilot's settlement asset is BRS, with 6 decimals, valued at par: 1 BRS = R$1. |
| Integers | Amounts are `u64`. Products are computed in `u128` and narrowed back to `u64`, failing with `MathOverflow` instead of truncating. |
| Scale | `NAV_SCALE = 10^9`. `BPS_DENOMINATOR = 10_000`. |
| Rounding | Always in the reserve's favour. **Down** for what the reserve pays or mints. **Up** for what it requires or is owed. |
| Inputs | Tracked balances, never raw token balances, plus the posted value of an external slot if the reserve has one. A token transfer straight into a reserve account never moves NAV. |

The core primitive is `mul_div(a, b, d, rounding)`: `a × b / d` in `u128`, rounded down (floor) or up (ceiling). It fails on `d = 0` and on overflow.

## Rounding summary

| Quantity | Formula | Rounding | Why |
|---|---|---|---|
| Ratio term of `coverage_required` | `c_eff × remaining_cover_total / 10_000` | Up | The reserve requires it. |
| `shares_for` (deposit) | `assets × (S + V) / (N + 1)` | Down | The reserve mints it. |
| `assets_for` (redemption) | `shares × (N + 1) / (S + V)` | Down | The reserve pays it. |
| `conversion_nav` | `(N + 1) × 10^9 / (S + V)` | Down | Recorded price of a fill. |
| `published_nav` | `N × 10^9 / S` | Down, floored at 1, capped at the largest `u64` | Display and guard baseline. |
| Fee take | `amount × fee_take_bps / 10_000` | Down | The reserve keeps the remainder. |
| `inflow_nav` increment | `net × 10^9 / S` | Up | The guard nets out at least the real inflow. |
| Counted value of a slot | `value × (10_000 − markdown) / 10_000`, within the cap, then the haircut | Down | The reserve counts it. |
| Share term of the settlement floor | `min_settlement_bps × (brs_balance + slot.value) / 10_000` | Up | The reserve keeps it. |
| Claim window | Exact sum of 31 daily buckets | None | No estimate: the sum is exact. |

`S` is `shares_outstanding`, `N` is `net_assets`, `V = VIRTUAL_OFFSET = 1`.

## Coverage quantities

```text
total_assets          = brs_balance + held_par        // NAV, max_tvl
stable_assets         = brs_balance + held_haircut    // the coverage gate
                        // held_par and held_haircut are 0 on a reserve with no asset slot
                        // brs_balance is the tracked balance; a frozen `reserve` account counts as 0
                        // excludes pending_deposits_total and claimable_assets_total
                        // both sums are computed at every gate; only the slot totals are cached

remaining_cover(g)    = Σ over the guarantee's legs (up to 4) of (cover − paid)
remaining_cover_total = Σ remaining_cover(g) over guarantees not CLOSED
unprovisioned_cover   = max(0, remaining_cover_total − provisions)

c_eff                 = max(reserve coverage_ratio_bps, protocol min_coverage_ratio_bps)
coverage_required     = max( ceil(c_eff × remaining_cover_total / 10_000),
                             provisions + min(stress_buffer, unprovisioned_cover) )

surplus               = max(0, stable_assets − coverage_required)
free_capital          = surplus
liquid_budget         = max(0, brs_balance − provisions)
                        // fulfil_redeems also checks the settlement floor after each fill
                        // while the external slot's booked value is above 0
net_assets            = max(0, total_assets − provisions)
mode                  = UNDER_COVERED if stable_assets < coverage_required, else NORMAL
underwater            = net_assets × 10^9 < shares_outstanding
                        // NAV per share below the smallest published unit
                        // shares_outstanding is never 0 (see the locked minimum shares)
```

Notes:

- `coverage_required ≥ provisions` always. Filed claims are held in full.
- A provision lowers NAV (through `net_assets`), never `stable_assets`.
- The stress term saturates. On the claim path (`file_claim`, `pay_claim`, `close_guarantee`) the cached `coverage_required` write saturates too, so those instructions never fail on it. `register_guarantee`, the cover adjustment and the config setters compute it checked and fail closed.
- `stress_buffer ≤ max_tvl`; `0` turns the stress term off.
- The gates use `c_eff`, the reserve's own ratio and never below the protocol floor ([spec section 4](../spec.md#4-invariants-and-formulas), [ADR 0033](../decisions/0033-segmented-reserves.md)). Both lie in [1,000, 10,000] bps.
- The program has no buffer earmark, so `free_capital = surplus`. The earmark belongs to the instant exit, which is designed and not built ([spec section 13](../spec.md#13-phase-2--instant-exit-designed-disabled-in-the-pilot)).

### Asset slots

What the external slot counts ([ADR 0043](../decisions/0043-external-holdings-slot.md), [spec section 4](../spec.md#4-invariants-and-formulas)):

```text
marked        = floor(value × (10_000 − markdown_bps) / 10_000)
counted_par   = 0                                                        if the post is stale
              = min(marked, floor(brs_balance × cap_bps / (10_000 − cap_bps)))
              = marked                                                   if cap_bps = 10_000
held_par      = counted_par
held_haircut  = floor(counted_par × (10_000 − haircut_bps) / 10_000)

stale         = max_age_secs = 0  or  now − posted_at > max_age_secs
```

- The cap is a share of total assets that include the counted value, so the limit is the largest `x` with `x ≤ cap × (brs_balance + x)`.
- `refresh`, both fills and every instruction that changes the slot's value, bounds or markdown compute these totals and cache them on `VaultState`. The other gates read the cache. A cached total older than `max_value_age_secs` counts 0, and so does any total while that setting is 0.
- The pilot reserve has no slot, so both totals are 0 and every formula on this page is the settlement-only one.

### Stress buffer

Claims arrive per event: one month's rent per default claim, one exit payment at the end of the occupation. The stress buffer is the R$ amount of the claims that could be filed next, not the full cover of every lease. The protocol admin sizes it from the portfolio (for example the three largest rents plus one exit payment). Raising it applies at once with `set_reserve_config`; lowering it is a loosening and goes through `propose_config_change`. The pilot value is in [Parameters](../reserve-framework/parameters.md).

It raises `coverage_required`, so it gates new guarantees and redemption fills. It never gates a claim payment.

### Illustrative example

These are made-up inputs, not data from any deployment. With `c_eff = 0.25` and `stress_buffer` = R$19,000 (the pilot values):

| Input | Value |
|---|---|
| `remaining_cover_total` | R$200,000 |
| `provisions` | R$5,000 |
| `brs_balance` = `stable_assets` = `total_assets` (no asset slot) | R$100,000 |

| Output | Computation | Value |
|---|---|---|
| Ratio term | 0.25 × 200,000 | R$50,000 |
| Stress term | 5,000 + min(19,000, 195,000) | R$24,000 |
| `coverage_required` | max(50,000, 24,000) | R$50,000 |
| `surplus` = `free_capital` | 100,000 − 50,000 | R$50,000 |
| `liquid_budget` | 100,000 − 5,000 | R$95,000 |
| `net_assets` | 100,000 − 5,000 | R$95,000 |

A new guarantee of R$39,600 cover (12× + 6× a R$2,200 rent) would raise the ratio term to R$59,900. It fits, because R$59,900 ≤ R$100,000.

## The coverage gate

| Instruction | Gate |
|---|---|
| `register_guarantee` | Mode normal, `stable_assets ≥ coverage_required` before, and `coverage_required` computed with the new cover `≤ stable_assets`. A frozen `reserve` account is refused. |
| `adjust_cover`, `finalize_cover_adjustment` | The same gate as `register_guarantee`, with the increase in cover. Checked when the adjustment is proposed and again when it is finalized. |
| `fulfil_redeems` | Mode normal, `stable_assets ≥ coverage_required` at batch start, not underwater, and each fill `≤ min(max_assets − paid, free_capital, liquid_budget)`, recomputed before every fill. While the external slot has a booked value, `brs_balance ≥ settlement_floor` after each fill. |
| `move_to_custody` | After the move: `stable_assets ≥ coverage_required`, the whole booked value counts at par, and `brs_balance ≥ settlement_floor`. |
| Every other instruction | Not gated. In particular `file_claim`, `approve_claim`, `pay_claim`, `settle_payout`, `contribute_fees`, `sweep_income`, `record_liability_end`, `close_guarantee`, cancels and claims, and the permissionless instructions. |

`fulfil_deposits` is not gated by coverage, because it brings capital in. It is refused while the reserve is underwater (`ReserveUnderwater`), so new money never buys the holders' losses at a near-zero price, and by `total_assets + Σ assets ≤ max_tvl`. On a reserve with an external slot it is also refused while a change that can raise the counted value is pending, or while part of the booked value does not count.

## NAV and share pricing

```text
V                  = 1                                              // virtual offset 10^0
shares_for(assets) = floor(assets × (shares_outstanding + V) / (net_assets + 1))
assets_for(shares) = floor(shares × (net_assets + 1) / (shares_outstanding + V))
conversion_nav     = floor((net_assets + 1) × 10^9 / (shares_outstanding + V))
published_nav      = max(1, floor(net_assets × 10^9 / shares_outstanding))
                     // shares_outstanding is never 0; the program fails with NoSharesOutstanding if it were
```

- With `V = 1` and a 6-decimal share mint, one share is worth 1 BRS at launch.
- `net_assets` excludes pending deposits and claimable assets. Escrowed redeem shares stay in `shares_outstanding` until a fill burns them.
- `shares_outstanding` counts the locked minimum shares, the shares holders hold, the shares escrowed for redemption and the shares owed on fulfilled, unclaimed deposits. It is at least the share mint's supply plus `unclaimed_shares`; the difference is shares a holder burned with the token program.
- Every fill is priced at the NAV of that fill and rounds in the reserve's favour, so a fill never lowers NAV per share.
- A deposit that would mint 0 shares is not filled: the batch stops at it (`RequestTooSmall` when nothing was filled).
- A redemption head worth 0 at fill time is never filled: `fulfil_redeems` stops with the head untouched (`RequestTooSmall` when nothing was filled), and the owner cancels it, or the protocol admin parks it.
- A head whose price limit is not met (`shares < min_shares_out`, `assets < min_assets_out`) stops the batch with `PriceLimitNotMet` and stays pending.

### Locked minimum shares and inflows

`init_reserve` mints `LOCKED_MIN_SHARES` (10,000,000 base units, 10 shares) into a `locked_shares` token account that no instruction can move, burn or redeem, and books the same amount of the settlement asset at par ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 1). So `shares_outstanding` never falls below the locked minimum and is never 0.

Inflows that raise NAV without minting shares are `contribute_fees`, `sweep_income` and `book_unsolicited`. They are refused with `NoSharesOutstanding` until shares exist beyond the locked minimum:

```text
require   share_mint.supply + unclaimed_shares > LOCKED_MIN_SHARES
```

A `book_unsolicited` of kind `BACKSTOP` is exempt and is accepted at the locked minimum, so MUTAV can pay the last claims of a wound-down reserve. Otherwise the money waits, in the operator's account or the income inbox, until a deposit is filled.

### Underwater reserve

The reserve is underwater when `net_assets × 10^9 < shares_outstanding`: NAV per share is below the smallest published unit. Both fills refuse with `ReserveUnderwater`; cancels stay open. Recovery is a MUTAV backstop booked with `book_unsolicited(kind = BACKSTOP)`: no shares are minted and there is no fee take, so MUTAV sends exactly the amount needed ([ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md)).

## Fee take and income intake

```text
guarantee fee:  take = floor(amount × fee_take_bps / 10_000)      → treasury_account
                net  = amount − take                              → reserve   (NAV rises, no shares)

issuer income:  amount                                            → reserve   (receipt kind ISSUER_STATEMENT)

unsolicited or backstop booking:  net = amount                    → reserve   (receipt kind UNSOLICITED or BACKSTOP)
```

`fee_take_bps` is a protocol-wide value, at most 3,000 bps; the pilot value is in [Parameters](../reserve-framework/parameters.md). There is no take on issuer income and no field for one ([spec section 12, Q47](../spec.md#12-open-questions)).

Issuer income is the issuer's partnership revenue, paid into the income inbox at an off-chain contractual rate. BRS itself bears no yield. Income is never a guarantee fee and never enters `fees_in_total`.

## NAV-move guard

The guard halts capital fills when NAV per share moves more than `max_nav_move_bps` and the move is not explained by verified inflows.

```text
at each inflow (contribute_fees, sweep_income, book_unsolicited):
    inflow_nav += ceil(net × 10^9 / shares_outstanding)              // saturating

guard_nav   = max(1, published_nav − inflow_nav)
halt if       |guard_nav − baseline| × 10_000 > max_nav_move_bps × baseline
```

- It is measured per share, so fills in the same window do not distort it.
- It is evaluated in `refresh` and inline at the start of both `fulfil_deposits` and `fulfil_redeems`. The inline check refuses with `FulfilHalted` but does not latch the halt; the next `refresh` (anyone) latches `fulfil_halted`.
- The halt is sticky. Only the protocol admin's `clear_fulfil_halt` clears it.
- The baseline (`VaultState.nav_guard_baseline`) is set to a NAV of 1.0 at `init_reserve`. It is re-anchored, with `inflow_nav` reset to 0, only by a fill of the protocol admin inside its `nav_bounds` and by `clear_fulfil_halt`. `refresh` reads the baseline and never moves it, so a series of small moves adds up against the same baseline ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 4).
- A burn of surplus shares by `return_unsolicited` also credits `inflow_nav`, with the rise in NAV per share it causes.
- At 10,000 bps (100%) no fall in NAV can trip the guard; only a rise to more than double the baseline, net of booked inflows, does. The pilot value is in [Parameters](../reserve-framework/parameters.md).

### Fill bounds

`fulfil_deposits`, `fulfil_redeems` and `clear_fulfil_halt` take `nav_bounds: NavBounds { min, max }` (`min ≤ max`, else `InvalidParameter`), composed when the proposal is created. A fill is refused with `NavOutOfBounds` if its `conversion_nav` at execution is outside the range; `clear_fulfil_halt` checks the published NAV it would set as the baseline. This ties every fill to the NAV the multisig members saw, whatever happens between approval and execution.

## Claim bounds

Per guarantee and per leg. A guarantee has up to 4 legs, with ids 1 to 4; the product says what each one means.

```text
unprovisioned(leg) = leg_cover − leg_paid − leg_provision

file_claim:   0 < amount ≤ unprovisioned(leg)
              provisions + amount ≤ max_open_provisions            // only when the cap is not 0
pay_claim:    expected_amount == filing.provision      // pays exactly the provision
              provision ≤ (leg_cover − leg_paid) − (leg_provision − provision)   // ADR 0014
              provision ≤ max_claim_per_call  or  approved_amount == provision
              approved_amount == provision  if  filed_at < cover_adjusted_at + 60 days
              the sliding-window rule below
              provision ≤ brs_balance, `reserve` not frozen
withdraw_filing: amount == filing.provision; the whole provision is released, nothing is paid
```

Invariants: `leg_paid ≤ leg_cover` and `leg_provision ≤ leg_cover − leg_paid` on every leg, with any number of open filings. A leg's cover changes after registration only through a finalized cover adjustment, which never lowers it.

`amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final. See [Known limitations](../security/known-limitations.md#deferred-features).

## Sliding claim window

The window is a ring of 31 daily buckets in `VaultState` (`claim_day_buckets`), indexed by day number, plus the day of the last write (`claim_day_anchor`). A bucket older than 31 days is cleared before it is reused.

```text
day      = max(floor(now / 86_400), claim_day_anchor)    // a clock step back keeps the anchor
// clear every bucket whose day is more than 30 days before `day`
window   = Σ claim_day_buckets over the last 31 days, today included
if         window + amount > max_claim_per_period:
               require approved_amount == amount                    // else ClaimPeriodCapExceeded
               require now ≥ approved_at + config delay             // else ApprovalNotReady
then       claim_day_buckets[day mod 31] += amount
```

Every payment is added to the window, approved or not. Only a payment with no approval is checked against `max_claim_per_period`, which is the operator's budget for automatic claims. An approved payment is not refused by the budget: if it would not fit, it waits the config delay from `approved_at`, and the pauser or a guardian can cancel the approval with `veto_approval` ([ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)). After an approved payment takes the window above the budget, payments with no approval are refused until the window slides. Nobody raises the cap for a large claim.

Because every 30-day span lies inside some 31-day window of whole days, the payments with no approval in any 30-day span stay within the budget. The window length is fixed by the bucket count; there is no period parameter.

A payment above `max_claim_per_call` needs the protocol admin's `approve_claim` for the exact amount. So does any claim filed within 60 days of the guarantee's registration or of the proposal of its last cover adjustment (`COVER_ADJUST_CLAIM_COOLDOWN_SECS`, `ClaimNeedsApproval`). The pilot values of the two caps are in [Parameters](../reserve-framework/parameters.md).

## Caps

| Cap | Enforced in | Rule |
|---|---|---|
| `max_tvl` | `fulfil_deposits` | `total_assets + Σ assets ≤ max_tvl` |
| `max_cover_per_guarantee` | `register_guarantee`, `adjust_cover`, `finalize_cover_adjustment` | `Σ cover over the legs ≤ cap` |
| `max_claim_per_call` | `pay_claim` | `> 0`. Exceeded only with an exact `approved_amount`, written by `approve_claim` |
| `max_claim_per_period` | `pay_claim` | Sliding 31-day window. Checked for a payment with no approval only; every payment counts in it. `≥ max_claim_per_call`. |
| `min_request`, `max_request` | `request_deposit`, `request_redeem` | `min ≤ value ≤ max`. A redemption below `min_request` is accepted only as an exit of the balance from the owner's canonical share account, leaving a remainder worth less than `min_request`, and worth at least `max(1, min_request / 10)` ([ADR 0029](../decisions/0029-claims-and-capital-rules-in-the-program.md)). A value of 0 is always refused. |
| `stress_buffer` | `register_guarantee`, `fulfil_redeems`, through `coverage_required` | `≤ max_tvl`; see above |
| `max_nav_move_bps` | `refresh`, `fulfil_deposits`, `fulfil_redeems` | See the NAV-move guard |
| `max_new_cover_per_period` | `register_guarantee`, `finalize_cover_adjustment` | New cover of the last 31 UTC days, this addition included, `≤ cap`. 0 is off. |
| `max_open_provisions` | `file_claim` | `provisions + amount ≤ cap`. 0 is off. Never read by `pay_claim`. |
| `AgencyBook.exposure_limit` | `register_guarantee`, `finalize_cover_adjustment` | The agency's `remaining_cover_sum + added ≤ limit`. 0 is off. |

## Rules with no formula of their own here

Each of these is stated in the specification; this page adds no formula.

- **Effective coverage ratio.** `c_eff = max(reserve ratio, protocol minimum ratio)` ([spec section 4](../spec.md#4-invariants-and-formulas)).
- **New-cover window.** New cover is recorded per UTC day in a ring of 31 buckets, in whole units rounded up, and checked against `max_new_cover_per_period`. A close never refunds it ([spec section 8](../spec.md#8-caps)).
- **Open provisions.** `file_claim` refuses a filing that would take total provisions above `max_open_provisions` ([spec section 8](../spec.md#8-caps)).
- **Cover adjustment.** Each leg may rise to at most `floor(cover × (10,000 + cap) / 10,000)`, where the cap is the lower of the reserve's `max_cover_adjust_bps` and the protocol ceiling. A claim filed within 60 days of the adjustment's proposal needs an approval to be paid ([spec section 5.2](../spec.md#52-guarantees-operator), [section 5.4](../spec.md#54-claims-and-payouts-operator)).
- **Event hash.** `VaultState.event_hash` is folded for every reserve event: `sha256("mutav:events:v1" ‖ previous hash ‖ event_seq ‖ sha256(event bytes))` ([spec section 4](../spec.md#4-invariants-and-formulas), invariant 34; [`hashing.rs`](../../programs/mutav/src/hashing.rs)).

## Settlement floor

The settlement floor is the least settlement asset a reserve keeps while the external slot holds value ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md), [spec section 8](../spec.md#8-caps)).

```text
min_settlement_bps = 10_000 − max_held_bps
settlement_floor   = max( ceil(min_settlement_bps × (brs_balance + slot.value) / 10_000),
                          provisions + max_claim_per_period )            // the sum saturates
```

- **On the balance that is left.** `brs_balance ≥ settlement_floor` is checked after each fill of `fulfil_redeems` and after a `move_to_custody`, with the `brs_balance` of that moment on both sides ([ADR 0045](../decisions/0045-settlement-floor-after-each-fill.md)).
- **On the booked value.** `slot.value` is what was booked, not what counts in NAV. `fulfil_redeems` applies the floor while it is above 0, even when the value counts 0.
- **Example.** 901.98 in the settlement asset, 112 booked in the slot, `max_held_bps` at 3,000 and a small claim term: a fill of 640.64 leaves 261.34, and the floor is then 70% of 373.34, which rounds up to 261.338. A fill of 640.65 leaves 261.33, below the floor of 261.331.
- `pay_claim` never reads it.
- `max_held_bps` starts at 0, a floor of 100%. No value is decided. The second term is confirmed as built (founder decision, 2026-12-15; [Assets and income](../reserve-framework/assets-and-income.md#settlement-floor)).

## Accounting invariants

Asserted in tests after every instruction.

- `stable_assets` and `total_assets` use tracked balances and the valued slot totals, never raw token balances.
- Token balances are at least the tracked totals: `reserve ≥ brs_balance`, `pending_deposits ≥ pending_deposits_total`, `claims ≥ claimable_assets_total`, `pending_redemptions ≥ pending_redeem_shares`.
- With no outside transfers, `reserve.amount == brs_balance` after any instruction sequence.
- `remaining_cover_total` = Σ remaining cover of non-closed guarantees. `provisions` = Σ provision of `FILED` filings.
- Share mint supply + `unclaimed_shares` ≤ `shares_outstanding`, and `shares_outstanding ≥ LOCKED_MIN_SHARES`.
- Σ `shares` over pending redeem requests = `pending_redeem_shares`. Σ `assets_out` over filled, unclaimed redeem requests = `claimable_assets_total`.
- No inflow other than a backstop raises NAV while only the locked minimum shares exist. No fill while the reserve is underwater.
- `inflow_nav` = Σ `ceil(net × 10^9 / shares_outstanding)` over inflows since the guard was last re-anchored (a fill of the protocol admin or `clear_fulfil_halt`), saturating.

## Sources

- [Specification §4 Invariants and formulas](../spec.md#4-invariants-and-formulas), [§6 Under-coverage mode](../spec.md#6-under-coverage-mode), [§7 Price safety](../spec.md#7-price-safety), [§8 Caps](../spec.md#8-caps)
- Program: [`programs/mutav/src/math.rs`](../../programs/mutav/src/math.rs), [`coverage.rs`](../../programs/mutav/src/coverage.rs), [`pricing.rs`](../../programs/mutav/src/pricing.rs), [`constants.rs`](../../programs/mutav/src/constants.rs)
- Client mirror: [`clients/js/src/math.ts`](../../clients/js/src/math.ts)
- Shared test vectors: [`tests/fixtures/client/vectors.json`](../../tests/fixtures/client/vectors.json)
