# Coverage model

This page explains how much the reserve must hold and what the program refuses when it holds less. It is for capital providers, partners and auditors.

The reserve does not hold the full cover of every lease. It holds a share of it, set by the coverage ratio `c`, or enough to pay every filed claim plus the claims that could be filed next, whichever is larger. The program computes this target on chain and uses it to gate new cover and redemptions. It never uses it to refuse a claim payment.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

## The formula

```text
remaining_cover(g)    = Σ (cover − paid) over the guarantee's legs (up to 4)
remaining_cover_total = Σ remaining_cover(g) over guarantees not CLOSED
unprovisioned_cover   = max(0, remaining_cover_total − provisions)

coverage_required = max( ceil(c × remaining_cover_total / 10_000),
                         provisions + min(stress_buffer, unprovisioned_cover) )
```

| Term | Meaning | Set by |
|---|---|---|
| `remaining_cover_total` | Cover not yet paid across every guarantee that is not closed | Operator actions (register, adjust cover, close, pay) |
| `c` (`coverage_ratio_bps`) | Share of remaining cover the reserve must hold. Program floor 0.10 (`MIN_COVERAGE_RATIO_BPS = 1_000`), upper cap 1.0 (10,000 bps). The program uses the reserve's own ratio or the protocol-wide floor `min_coverage_ratio_bps`, whichever is higher | Protocol admin. Raising it applies at once with `set_reserve_config`. Lowering it is a loosening: it goes through `propose_config_change` and waits the config delay |
| `provisions` | Sum of open claim provisions | The operator's `file_claim` and `pay_claim`, and the protocol admin's `withdraw_filing` |
| `stress_buffer` | A R$ amount for the claims that could be filed next. At most `max_tvl`; 0 turns the term off | Protocol admin. Raising it applies at once. Lowering it is a loosening and waits the config delay |
| `unprovisioned_cover` | Cover not yet paid and not already provisioned | Derived |

The two terms answer different questions.

- **The ratio term** is the long-run backing of the whole book. At `c = 0.25` (the pilot value, [ADR 0028](../decisions/0028-pilot-parameters.md)), R$1 of reserve backs R$4 of cover.
- **The claims term** makes sure filed claims are always held in full, plus a buffer for the next claims. It binds when the book is small or when many claims are open.

`coverage_required` is never below `provisions`. The `min` keeps the buffer from asking for more than the cover that could still be claimed.

### Worked examples

Values in R$, with `c = 0.25` and `stress_buffer = 19,000`, the pilot values of [ADR 0028](../decisions/0028-pilot-parameters.md).

| Book | Remaining cover | Provisions | Ratio term | Claims term | `coverage_required` |
|---|---|---|---|---|---|
| Small book | 60,000 | 4,000 | 15,000 | 4,000 + min(19,000, 56,000) = 23,000 | 23,000 (claims term binds) |
| Larger book | 1,000,000 | 5,000 | 250,000 | 5,000 + 19,000 = 24,000 | 250,000 (ratio term binds) |
| Book nearly claimed out | 10,000 | 6,000 | 2,500 | 6,000 + min(19,000, 4,000) = 10,000 | 10,000 (capped at remaining cover) |

## Why claims are per event

A claim is one event, not a full cover. In the rental product, a claim on the default leg is about one month's rent in arrears, and a claim on the exit leg is one payment for end-of-occupation debts. The risk the reserve faces next is the claims that could be filed next, not every full cover at once. That is what the stress buffer sizes.

## Sizing the stress buffer

The protocol admin sizes `stress_buffer` from the live book and resizes it as the book changes.

- **Sizing rule:** [ADR 0022](../decisions/0022-coverage-stress-buffer-underwater-reserve.md) gives the example of the three largest monthly rents in the book plus one exit payment.
- **Pilot value:** R$19,000 ([ADR 0028](../decisions/0028-pilot-parameters.md)).
- **Bounds:** the program validates the whole resulting configuration: `stress_buffer ≤ max_tvl` (a buffer the reserve could never hold is a typo), and `0` turns the term off.
- **A change needs a fresh reading.** A change of `c`, `stress_buffer` or `max_nav_move_bps` is refused with `RefreshRequired` unless `refresh` ran in the same slot. The change then recomputes the cached `coverage_required` at once.
- **On the claim path** (`file_claim`, `pay_claim`, `withdraw_filing`, `close_guarantee`) the stress term saturates and the cached `coverage_required` write saturates (`u64::MAX` on overflow), so it can never make those instructions fail. The gates on new cover use the checked form and fail closed.

One set of functions in [`coverage.rs`](../../programs/mutav/src/coverage.rs) computes the formula wherever `coverage_required` is used.

The buffer gates new cover and redemptions. It never gates a claim payment.

## Coverage quantities

```text
total_assets   = brs_balance + asset slots at par                   // for NAV
stable_assets  = brs_balance + asset slots at their haircut         // for this gate; a frozen reserve counts 0 BRS
surplus        = max(0, stable_assets − coverage_required)
free_capital   = surplus
liquid_budget  = max(0, brs_balance − provisions)
net_assets     = max(0, total_assets − provisions)
```

- `stable_assets` excludes pending deposits and BRS owed to holders on filled redemptions. The pilot reserve has no asset slot, so only the settlement asset counts and the two totals are equal ([Assets and income](assets-and-income.md#asset-slots)).
- A provision lowers `net_assets` (and so NAV) but never `stable_assets`. The claim is already inside the remaining cover, so nothing is counted twice.
- Rounding always favours the reserve: `coverage_required` rounds up.

## The coverage gate

| Instruction | Gate |
|---|---|
| `register_guarantee` | Not paused. The reserve is out of its sandbox (`ReserveSandboxed`). Mode normal. `reserve` not frozen (`ReserveFrozen`). `coverage_required` after the new cover ≤ `stable_assets` (`InsufficientFreeCapital`). Then three limits on new cover: `max_cover_per_guarantee`, the agency's `exposure_limit` when set (`AgencyExposureLimitExceeded`), and `max_new_cover_per_period` over a sliding 31 days when set (`NewCoverBudgetExceeded`) |
| `adjust_cover`, `finalize_cover_adjustment` | The same gate as a registration, on the increase. The proposal is checked when it is made and again when it is applied. The exposure limit and the new-cover budget are charged at finalize |
| `fulfil_redeems` | Not paused. Mode normal. Not underwater (`ReserveUnderwater`, below). Each fill within `min(free_capital, liquid_budget)`. While an external slot holds value, `liquid_budget` keeps the [settlement floor](assets-and-income.md#settlement-floor) back instead of the provisions alone |
| `fulfil_deposits` | Not coverage-gated. Allowed in under-coverage, because new capital restores the backing. Refused when the reserve is underwater (below), and while part of an external slot's booked value does not count or a change that can raise it is pending |
| `move_to_custody` (external slot) | Checked after the move: the reserve still holds `coverage_required`, with the external portion at its haircut |
| `file_claim`, `approve_claim`, `veto_approval`, `pay_claim`, `withdraw_filing`, `settle_payout` | Never gated |
| `contribute_fees`, `sweep_income`, `record_liability_end`, `close_guarantee`, cancels (the owner's, and the protocol admin's park), `claim_shares`, `claim_assets`, `refresh`, `advance_queue_head` | Never gated. `contribute_fees` and `sweep_income` wait until someone holds shares beyond the locked minimum (`NoSharesOutstanding`, below); that is not a coverage check |

## Reserve modes

```mermaid
stateDiagram-v2
    [*] --> Normal
    Normal --> BelowTarget: stable_assets < coverage_required<br/>(claims paid, freeze, new provisions)
    BelowTarget --> Normal: fees, issuer income, deposits,<br/>backstop or run-off
    BelowTarget --> Underwater: NAV per share below the<br/>smallest unit
    Underwater --> BelowTarget: MUTAV recapitalizes<br/>(book_unsolicited, kind BACKSTOP)
    note right of BelowTarget
        Program constant MODE_UNDER_COVERED.
        New cover and redemption fills stop.
        Claims keep being paid.
    end note
    note right of Underwater
        Deposit and redemption fills
        refused (ReserveUnderwater).
    end note
```

### Below target (under-coverage)

The mode is `MODE_UNDER_COVERED` when `stable_assets < coverage_required`. `refresh` records it and emits `ModeChanged`, and every gated instruction checks it inline. It can happen after claim payments (at `c < 1` a payment of `a` lowers stable assets by `a` but `coverage_required` only by about `c × a`), after new provisions, or after an issuer freeze.

| Stops | Keeps working |
|---|---|
| `register_guarantee`, `adjust_cover`, `finalize_cover_adjustment`, `fulfil_redeems` | Every claim instruction, `contribute_fees`, `sweep_income`, `fulfil_deposits`, `close_guarantee`, cancels (the owner's, and the protocol admin's park), `claim_shares` and `claim_assets`, the permissionless instructions, configuration |

The reserve returns to normal on the next `refresh` once `stable_assets ≥ coverage_required` again: through guarantee fees, swept issuer income, new deposits, a MUTAV recapitalization, or the book running off.

Public surfaces label this state "reserve below target; MUTAV backstop active". Reserve health is an operational metric. The landlord's claim is against MUTAV Brasil as *fiador*, not against the reserve alone.

### Underwater

The reserve is underwater when NAV per share is below the smallest published unit: `net_assets × NAV_SCALE < shares_outstanding` ([ADR 0029](../decisions/0029-claims-and-capital-rules-in-the-program.md)). Net assets of exactly 0 are the extreme case; a reserve with BRS just above its provisions is underwater too, because it would price a deposit near zero and pay redemption heads 0 or near 0. Shares are always outstanding: `init_reserve` mints the locked minimum, 10 BRS of shares paid at par that can never be redeemed ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 1), so a new reserve starts at NAV 1.0. Underwater is a separate test from the mode: a reserve whose BRS equals its provisions can be underwater without being under-covered. Published NAV is floored at 1 unit (10⁻⁹ BRS per share).

- `fulfil_deposits` and `fulfil_redeems` both refuse with `ReserveUnderwater`. New money never pays for old losses, and no head is paid 0.
- `cancel_deposit` and `cancel_redeem` stay open, so no request is held by the refusal.
- Claims keep being paid while liquid BRS is there. A filed claim already sits inside the provisions.
- **Recovery is MUTAV's recapitalization.** MUTAV sends its own BRS to the `unsolicited` account, and the protocol admin books it with `book_unsolicited`, receipt kind `BACKSTOP` (see [Unsolicited money](unsolicited-money.md#backstop-contributions)). No shares are minted, and it counts as a verified inflow for the NAV-move guard. There is no fee take, so MUTAV sends exactly the amount needed. It is accepted even when only the locked minimum shares are left, where `contribute_fees` is refused.

### Frozen reserve

The issuer of BRS can freeze any BRS account. A frozen `reserve` counts as 0 BRS in `refresh`. Registrations, cover adjustments, fills and `clear_fulfil_halt` refuse with `ReserveFrozen`, and `refresh` emits `ReserveFrozenDetected`. A freeze also stops `pay_claim` from that account. MUTAV then pays the agency from its own bank account, and the reserve reimburses the payments account later ([Claims](../for-agencies/claims.md#bank-first-payment-and-reimbursement)).

## Inflows and the share value

Inflows that raise NAV without minting shares are guarantee fees (`contribute_fees`), issuer income (`sweep_income`) and the protocol admin's bookings of unsolicited or backstop money (`book_unsolicited`). These rules keep them safe:

- **No inflow until someone holds shares beyond the locked minimum.** `contribute_fees` and `sweep_income` refuse with `NoSharesOutstanding` until the share mint's supply plus the shares of filled, unclaimed deposits exceed the locked minimum. Fees wait with the operator and income waits in the inbox. A `book_unsolicited` of kind `UNSOLICITED` follows the same rule. A `BACKSTOP` booking does not, so MUTAV can pay the last claims of a wound-down reserve.
- **NAV-move guard, net of verified inflows.** Each inflow adds `ceil(net × 10^9 / shares_outstanding)` to `inflow_nav`. The guard compares the published NAV, net of `inflow_nav`, with its baseline `nav_guard_baseline`. It runs in `refresh`, which sets `fulfil_halted` on a trip, and at the start of both fill instructions. A trip inside a fill refuses it with `FulfilHalted` and writes nothing; the next `refresh`, which anyone can send, records the halt. A recorded halt stops fills until the protocol admin runs `clear_fulfil_halt(nav_bounds)`.
- **The baseline moves only on purpose.** It is set to NAV 1.0 at `init_reserve`. A protocol-admin fill inside its `nav_bounds`, and `clear_fulfil_halt`, set it to the NAV of that moment. `refresh` reads it and never moves it, so repeated small moves cannot walk NAV past the bound. The value of `max_nav_move_bps` is in [Parameters](parameters.md).
- **Price bounds on fills.** `fulfil_deposits` and `fulfil_redeems` take `nav_bounds: NavBounds { min, max }`, set when the protocol admin's proposal is built (`min > max` is `InvalidParameter`), and refuse with `NavOutOfBounds` if the live NAV is outside them.

## How this compares

> **The gate against other on-chain reserves** ([research, 2026-12-05](../research/coverage-gate-benchmarks.md))
>
> | | What gates new liabilities | Basis |
> |---|---|---|
> | **MUTAV** | `coverage_required` after the new cover ≤ `stable_assets` | One reserve-wide figure: `c` × remaining cover, or filed claims plus a stress buffer, whichever is larger |
> | **Ensuro** (Ethereum, Polygon) | Each new cover locks its SCR in the capital providers' pools; `lockScr` reverts if the pools lack capacity | Per cover, probabilistic (collateral ratio calibrated to a 99.5% loss quantile); fixed at issue |
> | **Nexus Mutual** (Ethereum) | Staking-pool capacity (staked NXM × 2.0, net of reductions) | Stake, a first-loss layer. MCR gates only redemptions, not new cover |
>
> **Deliberately not adopted.**
> - *Smoothing the requirement* (Nexus MCR moves at most 5% a day): on an issuance gate it would let new cover outrun the reserve.
> - *Reducing cover in force* (Sherlock): a fiança's cover is contractual; the reserve halts new business and never cuts an issued guarantee.
> - *Tranches, internal loans, rebasing share accounting* (Ensuro): they price outside capital seniority, which the pilot reserve does not have.
> - *Refusing a claim payment when capital is short* (Ensuro): breaks the rule that the gate never blocks a claim payment.
> - *Expiry buckets and stake tranches* (Nexus): a guarantee's cover stays counted until `close_guarantee` releases it.
> - *A separate haircut on the single reserve asset*: with BRS alone, a haircut `h` is the same as a higher `c` (`c / (1 − h)`); per-asset haircuts come with a second asset ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md)).
>
> **Scope.** Where this gate runs, and what the first mainnet phase does instead, is in [Status](../status.md#path-to-mainnet).

## Not built

- An on-chain tail floor per lease (bad years paid from capital alone) is a planning signal in the simulator, not a program rule.
- `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final. See [Known limitations](../security/known-limitations.md#deferred-features).

## Sources

- [Specification](../spec.md): [section 4, invariants and formulas](../spec.md#4-invariants-and-formulas), [section 6, under-coverage mode](../spec.md#6-under-coverage-mode), [section 7, price safety](../spec.md#7-price-safety).
- Coverage math: [`programs/mutav/src/coverage.rs`](../../programs/mutav/src/coverage.rs). Guard: [`pricing.rs`](../../programs/mutav/src/pricing.rs).
- Gates on new cover: [`register_guarantee.rs`](../../programs/mutav/src/instructions/operator/register_guarantee.rs), [`adjust_cover.rs`](../../programs/mutav/src/instructions/operator/adjust_cover.rs).
- Constants: [`programs/mutav/src/constants.rs`](../../programs/mutav/src/constants.rs).
