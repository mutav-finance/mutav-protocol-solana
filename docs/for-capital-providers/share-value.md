# Share value

This page explains how the value of a reserve share is computed, what moves it, and what guards it. It is for capital providers and for anyone who wants to check the number.

During the pilot the reserve is not open to public investment.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

The program computes the value of a reserve share on chain: the NAV (net asset value) per share. Nobody pushes a price. Anyone can call `refresh` and get the same number from public accounts.

## Locked minimum shares

When a reserve is created, `init_reserve` mints 10 BRS worth of shares (`LOCKED_MIN_SHARES`, 10,000,000 base units) into a locked token account, paid for at par ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md), decision 1). No instruction can redeem or move them.

Three things follow, and the rest of this page relies on them:

- Shares outstanding never fall below the locked minimum, so they are never 0 and the share price is always defined.
- A reserve starts at 1 BRS per share.
- Guarantee fees and issuer income are booked only once shares beyond the locked minimum exist.

## The formula

Formulas, instruction names and refusals on this page were checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`.

All amounts are BRS base units (6 decimals, 1 BRS = R$1). BRS is valued at par.

```text
total_assets  = brs_balance + asset slots at par  // tracked BRS, 0 if the reserve is frozen; the pilot reserve has no slot
net_assets    = max(0, total_assets − provisions)
published_nav = max(1, floor(net_assets × 10^9 / shares_outstanding))
```

- `brs_balance` is the BRS the program itself moved into `reserve`. It is not the token account's raw balance.
- `provisions` is the sum of every filed, unpaid claim. A claim lowers NAV as soon as it is filed, not when it is paid.
- `shares_outstanding` counts every share minted and not redeemed: the locked minimum, the shares providers hold, and shares owed on filled deposits not yet claimed. Shares escrowed in a pending redemption stay in it until a fill burns them. It is never 0.
- NAV per share is published with 9 decimals of precision (`NAV_SCALE = 10^9`), and never below the smallest unit, 1.

What NAV does not include:

| Excluded | Why |
|---|---|
| BRS in `pending_deposits` | Not yet the reserve's money; the depositor can cancel. |
| BRS in `claims` | Already owed to exiting holders. |
| MUTAV's fee take | Goes straight to the treasury account, never to the reserve. |
| BRS in the income inbox | Untracked until `sweep_income` books an issuer statement. |
| BRS in the `unsolicited` account | Untracked until the protocol admin books it. |
| Any token sent straight to a reserve account | The program counts only what it moved. |
| MUTAV's backstop commitment | It counts only once MUTAV sends BRS and the protocol admin books it. |
| Assets other than the settlement asset | They count only through an asset slot, and the pilot reserve has none. The external slot is built and inert until its parameters are set ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md), [ADR 0043](../decisions/0043-external-holdings-slot.md)). |

## Converting between BRS and shares

Every fill uses the live NAV at the moment of the fill, with a virtual offset `V = 1`:

```text
shares_for(assets) = floor(assets × (shares_outstanding + 1) / (net_assets + 1))   // deposit
assets_for(shares) = floor(shares × (net_assets + 1) / (shares_outstanding + 1))   // redemption
```

The rate each fill used is recorded on the request (`nav_at_fulfil`, `nav_at_fill`) and in its event, so every fill's price is public.

### Rounding is in the reserve's favour

Every product uses `u128` checked math. Overflow is an error, never a wrap.

| Amount | Rounded | Effect |
|---|---|---|
| Shares minted on a deposit | Down | The depositor never gets a fraction of a share more than it paid for. |
| BRS paid on a redemption | Down | The reserve never pays a fraction more than the shares are worth. |
| `coverage_required` | Up | The reserve never asks for less backing than the cover needs. |
| NAV added by each inflow, for the guard | Up | A fall in NAV is never understated. |

So a fill never lowers the NAV per share of the holders who stay. Any rounding remainder stays in the reserve.

## What moves the share value

| Event | Instruction | Effect on NAV per share |
|---|---|---|
| Net guarantee fees booked | `contribute_fees` (operator) | Up. No shares minted. |
| Issuer partnership income booked | `sweep_income` (operator) | Up. No shares minted. |
| Unsolicited money booked | `book_unsolicited` (protocol admin), kind `UNSOLICITED` | Up. No shares minted. |
| MUTAV backstop booked | `book_unsolicited` (protocol admin), kind `BACKSTOP`, from MUTAV's own BRS sent to `unsolicited` | Up by the full amount (no fee take). No shares minted. |
| Claim filed | `file_claim` (operator) | Down by the provision, at once. |
| Claim withdrawn | `withdraw_filing` (protocol admin); status `WITHDRAWN` | Up by the released provision, back to the value before the filing. |
| Claim paid | `pay_claim` (operator) | No change. The payment equals the provision exactly, so assets and provisions fall by the same amount. |
| Reserve token account frozen | `refresh` | Down. A frozen reserve counts as 0 BRS. |
| Deposit or redemption filled | `fulfil_deposits`, `fulfil_redeems` | No change, apart from rounding in the reserve's favour. |
| Guarantee registered, or cover raised | `register_guarantee`, `finalize_cover_adjustment` | No change. Cover is not part of NAV. It changes coverage required, which limits redemptions. |
| Guarantee closed, or a closed record's account closed | `close_guarantee`, `close_guarantee_account`, `close_claim_filing` | No change. |

### Guards on inflows

- **No inflow while only the locked minimum shares exist.** `contribute_fees` and `sweep_income` refuse with `NoSharesOutstanding` until shares beyond the locked minimum exist, and so does a `book_unsolicited` of kind `UNSOLICITED`. Only a `BACKSTOP` booking is accepted then. Fees wait with the operator and income waits in the inbox until a deposit is filled, so an inflow is never booked behind shares nobody can redeem.
- **Every deposit fill mints more than 0 shares.** A request that would mint 0 stops the batch and stays pending.
- **No fill in an underwater reserve.** When NAV per share is below the smallest published unit (`net_assets × 10^9 < shares_outstanding`), deposit and redemption fills are refused with `ReserveUnderwater`: new money never pays for old losses, and no exit is paid 0. Recovery is MUTAV's recapitalization, which mints no shares and so raises NAV for every holder: booked with `book_unsolicited` as kind `BACKSTOP` ([ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md)).

## Income from the BRS issuer partnership

BRS itself pays no yield. Nora, the BRS issuer, pays its partners a monthly revenue share in BRS under a commercial agreement. MUTAV routes that income into the reserve.

1. Nora pays into the reserve's income inbox: the vault authority's associated token account for BRS. Nothing there counts toward NAV.
2. Each month the operator calls `sweep_income(income_ref_hash, period, amount)` for the amount on Nora's statement. An `IncomeReceipt` makes each statement count once.
3. The whole amount moves into `reserve` and raises NAV for every holder. The `IncomeReceipt` has kind `ISSUER_STATEMENT`. MUTAV takes nothing from this income: the program has no income-take field, and adding one would need a commercial decision and a program upgrade ([specification, section 12](../spec.md#12-open-questions), question 47).

What a holder should know about this income:

- Its rate is set off-chain by the agreement. It is not on-chain and not promised.
- It depends on one contract with one issuer, which can change its rate or end.
- Public pages show it as "issuer partnership revenue", a separate line from guarantee fees. It never enters the coverage math.
- It is booked apart from guarantee fees and never counts in `fees_in_total`.

## Why donations cannot move the share value

The program keeps internal accounting. It tracks the amounts it moved itself (`brs_balance` and the escrow totals), never raw token balances. A direct transfer of BRS into `reserve`, `pending_deposits` or `claims` leaves `brs_balance` unchanged, so NAV does not move.

The extra BRS stays untracked. It is also moved out of the reserve's tracked accounts ([ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md)):

1. Anyone can call `skim(account)`. It moves the untracked surplus (balance minus the tracked total) into a separate `unsolicited` account. It books nothing and moves no tracked money.
2. The protocol admin decides what to do with it, through its time-locked multisig:
   - return it through MUTAV's compliance account, which refunds the sender off-chain after screening, if the sender is identified and asks within 30 days;
   - otherwise book it into the reserve as an inflow (kind `UNSOLICITED`), which raises NAV for every holder and mints no shares;
   - book dust below R$10 directly.
3. Foreign tokens sent to the reserve (classic SPL Token mints only, never Token-2022) and SOL above the rent-exempt minimum are returned with `return_unsolicited` (source `Foreign` or `Lamports`), to MUTAV's compliance account. They never count and are never listed in the app.

So unsolicited money can reach NAV only through a public, time-locked booking by the protocol admin, and then for every holder pro rata. The rules are in [Unsolicited money](../reserve-framework/unsolicited-money.md).

## The NAV-move guard

Fills convert at the live NAV. A sharp, unexplained move in NAV should stop fills until someone looks at it. The guard does that.

```text
inflow_nav += ceil(net × 10^9 / shares_outstanding)        // at each booked inflow
guard_nav   = max(1, published_nav − inflow_nav)           // NAV net of verified inflows
halt if |guard_nav − baseline| × 10,000 > max_nav_move_bps × baseline
```

- The guard measures NAV net of verified inflows, per share. Fees, income and bookings from the `unsolicited` account never trip it. Other moves, such as a claim filing or a freeze, do.
- It runs in `refresh` and inline at the start of both `fulfil_deposits` and `fulfil_redeems`, so a fill right after a shock is refused (`FulfilHalted`).
- A trip in `refresh` sets `fulfil_halted`. A trip inside a fill refuses the fill but does not record the halt, because a failed instruction writes nothing; the next `refresh`, which anyone can send, records it. The halt stays until it is cleared. Only the protocol admin's time-locked `clear_fulfil_halt(nav_bounds)` clears it and resets the baseline to the current published NAV, which must lie within the bounds. `clear_fulfil_halt` refuses while a reserve account is frozen.
- The baseline is set to 1 BRS per share when the reserve is created. A fill by the protocol admin, which runs inside its `nav_bounds`, re-anchors the baseline to the NAV after the fill, and so does `clear_fulfil_halt`. `refresh` never moves it, so a series of small moves cannot walk NAV past the bound unseen.
- The bound, `max_nav_move_bps`, is a per-reserve value. [ADR 0028](../decisions/0028-pilot-parameters.md) sets it to 10,000 (100%) for devnet testing, because a claim against a small test reserve is a large NAV move and would halt fills. At that value no fall in NAV trips the guard. The value for the real pilot is not set ([Parameters](../reserve-framework/parameters.md)).

The guard works together with `nav_bounds`: the protocol admin's fill proposal fixes a NAV range, and a fill outside it is refused (see [Deposits and redemptions](deposits-and-redemptions.md#nav-bounds-on-every-fill)).

## Checking it yourself

- The public `/reserve` page shows stable assets, provisions, NAV, tracked against actual balances per account, and every booked inflow, with no wallet needed.
- The TypeScript client (`@mutav-finance/mutav-protocol-solana`) has an exact `bigint` mirror of the program's math (`sharesFor`, `assetsFor`, `navPerShare`, `netAssets`, `isUnderwater`, `redeemSizeError` and the guard), kept in parity by shared test vectors.
- `refresh` is permissionless. Its `StateRefreshed` event carries the recomputed figures.

## Sources

- [Specification](../spec.md): [4 Invariants and formulas](../spec.md#4-invariants-and-formulas), [7 Price safety](../spec.md#7-price-safety), [2.1 Money flows and issuer income](../spec.md#21-three-separate-mutav-money-flows-adr-0009-and-issuer-income-adr-0017)
- Program: [`math.rs`](../../programs/mutav/src/math.rs), [`pricing.rs`](../../programs/mutav/src/pricing.rs), [`coverage.rs`](../../programs/mutav/src/coverage.rs), [`state/state.rs`](../../programs/mutav/src/state/state.rs), [`instructions/admin/init.rs`](../../programs/mutav/src/instructions/admin/init.rs), [`instructions/public/refresh.rs`](../../programs/mutav/src/instructions/public/refresh.rs)
- [Math reference](../technical-resources/math-reference.md) for every formula with its rounding
- Client: [`clients/js`](../../clients/js)
