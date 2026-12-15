# Guarantee fees

The guarantee fee (*taxa da fiança*) is what the tenant pays for the guarantee. This page covers the fee rule, who pays whom, and where each real goes once it reaches the chain. It is the one page that states the fee rule. It is for agencies, and for capital providers who want to see how fees reach the reserve.

> This page describes the program on `main`. Devnet still runs an older program. See [Status](../status.md).

## The fee rule

```text
monthly fee = band rate × monthly rent
```

- **The band rate is 9%, 12% or 15%**, set by the tenant's score band. A tenant with a score below 400 is refused.
- **The rate is fixed at signing** for that lease.
- **The rate varies by tenant, so no single figure describes it.** MUTAV's business plan models 10%. The pilot plan uses 12% ([ADR 0028](../decisions/0028-pilot-parameters.md)).

The bands, the refusal below 400 and the 10% figure come from the [Brazil pilot paper](../pilot/brazil-pilot.md#31-registering-a-guarantee), sections 3.1 and 5, a dated paper. They are working parameters: final pricing is not decided (see the [open questions](../meta/open-questions.md#open-questions)).

The program does not price anything. It records the amount of each paid bill and splits it. A pricing change needs no program change.

## Who pays whom

| Step | Who | How |
|---|---|---|
| 1 | Tenant to agency | The tenant pays the guarantee fee with the rent, in the agency's own rent flow |
| 2 | Agency to MUTAV | One consolidated bill a month for all the agency's guarantees |
| 3 | MUTAV to the chain | Once the money is in BRS, the operator records the paid bill with `contribute_fees` |

## The monthly agency bill

The bill is issued and collected in MUTAV's platform, which lives in a separate repository (mutav-app). The rules below are restated from the [Brazil pilot paper, section 3.2](../pilot/brazil-pilot.md#32-monthly-billing), a dated paper. This repository does not check them.

| Item | Rule |
|---|---|
| Issued | On the 1st of each month, one per agency |
| Lines | One line per guarantee in force, guarantees in arrears included, plus a one-time activation line in a guarantee's first month (working parameter) |
| Due | On a fixed day set in the partnership agreement |
| Third-party charges | Any third-party charge on the same bill is passed to its owner at settlement. It never enters MUTAV's accounts, the reserve or its share value |

## Where the money goes on chain

Once a bill is paid and converted to BRS, the operator calls `contribute_fees(invoice_ref_hash, amount)` once for that bill, for its guarantee-fee lines only. One instruction splits it in two:

```mermaid
flowchart LR
  B[Paid agency bill, in BRS] -- "contribute_fees(invoice_ref_hash, amount)" --> P[[mutav program]]
  P -- "take = floor(amount x fee_take_bps / 10,000)" --> T[(MUTAV treasury account)]
  P -- "net = amount - take" --> R[(Reserve)]
  P -. "income receipt, kind FEE (counts once)" .-> FR[IncomeReceipt account]
```

| Part | Destination | Effect |
|---|---|---|
| MUTAV's take (`fee_take_bps`) | MUTAV's treasury account, directly | MUTAV's operating revenue. Never part of the reserve |
| Net fee | The reserve | Strengthens the reserve that backs every guarantee. Raises the value of every reserve share. Never mints shares |

The take is one protocol-wide value, `ProtocolConfig.fee_take_bps`:

- **Pilot value:** 2,000 basis points (20%), set by [ADR 0028](../decisions/0028-pilot-parameters.md).
- **Program maximum:** 3,000 (30%).
- **Changing it.** Raising the take is a loosening: the protocol admin proposes it, it waits the config delay, and the pauser or a guardian can veto it during the wait. Lowering it applies at once.

## Rules the program enforces

- **Each bill counts once.** `contribute_fees` creates an `IncomeReceipt` account of kind `FEE`, at an address derived from the reserve and the bill's `invoice_ref_hash`. A second call for the same bill fails, even if a payment notice arrives twice. Fee receipts use their own address prefix, so a bill can never collide with an issuer statement.
- **Fees are never paused or gated.** Recording a fee is never paused and never coverage-gated, because fees only strengthen the reserve.
- **Fees wait for shares beyond the locked minimum.** Every reserve is created with a small locked amount of shares that can never redeem. While only those locked shares exist, `contribute_fees` is refused with `NoSharesOutstanding`, so a fee is never booked behind shares nobody can redeem. The operator records the bill once a deposit has been filled.
- **Fees never mint shares and never count as MUTAV capital.** MUTAV's own capital enters the reserve only through the ordinary deposit queue, like any other capital.
- **Three separate MUTAV accounts.** The treasury account (fee take), the payments account (claim payments) and MUTAV's capital wallet are distinct accounts.

| Income receipt field (kind `FEE`) | Meaning |
|---|---|
| `kind` | `FEE` (1) |
| `reserve_config` | The reserve the fee was booked to |
| `ref_hash` | The bill's `invoice_ref_hash`, a commitment to the bill |
| `period` | 0 for a fee (the statement month for issuer income) |
| `gross` | Amount recorded |
| `take` | MUTAV's take, sent to the treasury account |
| `net` | Amount sent to the reserve |
| `slot` | When it was recorded |

Checked against `main` at `c02bc72` ([`state/income.rs`](../../programs/mutav/src/state/income.rs)).

The event `FeesContributed` carries the reserve, its event number and time, then `invoice_ref_hash`, `gross`, `take` and `net`, and the running totals after the booking (`fees_in_total`, `fee_take_total`, `brs_balance`). Anyone can check the split against `fee_take_bps`.

## Privacy of the bill

Only the bill's amount and a commitment to it go on chain. The program treats `invoice_ref_hash` as an opaque 32-byte value. How MUTAV's platform derives it, and how each agency can find its own receipt, is a platform design outside this repository.

## If a bill is paid late

The guarantee stays in force. No claim, cover or payment rule in the program depends on the bill being paid. An unpaid fee is MUTAV's own claim against the agency, never a defence against the landlord (CC 837, as stated in the pilot paper), and claim payments are never reduced by it.

On chain, the guarantee's cover still counts in the reserve's coverage requirement, and no fee receipt exists for that bill until it is paid. Unpaid bills are never counted as reserve assets.

The grace period, late charges, when MUTAV stops accepting an agency's new registrations, and who bears a defaulting tenant's fee belong in the partnership agreement. They are not decided (see the [open questions](../meta/open-questions.md#open-questions)).

## Not a guarantee fee

The reserve also receives issuer income: the BRS issuer's monthly partnership revenue, booked with `sweep_income`. It is a separate, labelled flow. It never counts as a guarantee fee, never enters the fee totals and never enters the coverage math. See [Assets and income](../reserve-framework/assets-and-income.md).

## Sources

- [Specification](../spec.md): [2.1 Three separate MUTAV money flows](../spec.md#21-three-separate-mutav-money-flows-adr-0009-and-issuer-income-adr-0017), [3.14 `IncomeReceipt`](../spec.md#314-incomereceipt), [5.3 Guarantee fees](../spec.md#53-guarantee-fees-operator), [8 Caps](../spec.md#8-caps)
- Code: [`contribute_fees.rs`](../../programs/mutav/src/instructions/operator/contribute_fees.rs), [`state/income.rs`](../../programs/mutav/src/state/income.rs), [`events.rs`](../../programs/mutav/src/events.rs) (`FeesContributed`), [`constants.rs`](../../programs/mutav/src/constants.rs) (`MAX_FEE_TAKE_BPS`)
- [ADR 0007](../decisions/0007-fee-take-direct-to-treasury.md) (the take goes straight to the treasury account) and [ADR 0009](../decisions/0009-separate-mutav-money-flows.md) (separate MUTAV money flows)
