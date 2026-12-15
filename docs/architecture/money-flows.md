# Money flows

This page lists every path by which money enters and leaves a reserve, who signs it, and what it does to the reserve's numbers. It is for auditors and integrators.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`. "Protocol admin" is the key in `ProtocolConfig.admin`; "operator" is the key in `ReserveConfig.operator`. BRS is the pilot reserve's settlement asset ([Assets and income](../reserve-framework/assets-and-income.md)).

## Principles

- **Internal accounting.** The program tracks the amounts it moved, not raw token balances. Money that arrives outside a booking path changes nothing until an authorised instruction books it. A direct transfer cannot move NAV.
- **Separate flows never mix.** Guarantee fees, MUTAV's take, MUTAV's own capital and issuer income each have their own instruction, account and counter.
- **Fixed exits.** BRS leaves the reserve's accounts only to: the reserve's payments account, the `claims` escrow and on to its owner, or the owner of a cancelled pending deposit. On a reserve with an external slot it may also leave to that slot's one pinned custody account (built, inert until its parameters are set; the pilot reserve has no slot). `return_unsolicited` sends money from `unsolicited` to MUTAV's compliance account only; refunds to the sender happen off chain. The guarantee-fee take goes from the operator's account straight to the treasury account and never enters the reserve.
- **A locked minimum of shares.** `init_reserve` mints 10 BRS of shares that can never be redeemed, paid at par by the instruction's payer. `contribute_fees`, `sweep_income` and a `book_unsolicited` of kind `UNSOLICITED` are refused with `NoSharesOutstanding` until someone holds or can claim shares beyond that minimum. Fees wait with the operator and income waits in the inbox until the first deposit is filled. A `BACKSTOP` booking is the one inflow accepted when only the locked minimum is left ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 1).

## Overview

```mermaid
flowchart LR
  CAP["Capital provider BRS account"]
  OPA["Operator BRS account"]
  ISS["BRS issuer"]
  SND["Any sender"]
  MB["MUTAV backstop BRS"]

  subgraph vault["Token accounts owned by the vault authority"]
    PD["pending_deposits"]
    R["reserve (tracked)"]
    CL["claims"]
    IN["income inbox (untracked)"]
    UN["unsolicited (untracked)"]
  end

  TR["MUTAV treasury account"]
  PAY["MUTAV payments account"]
  AGY["Agency, then landlord (Pix, off chain)"]

  CAP -->|"request_deposit"| PD
  PD -->|"fulfil_deposits (protocol admin)"| R
  PD -->|"cancel_deposit (owner)"| CAP
  R -->|"fulfil_redeems (protocol admin)"| CL
  CL -->|"claim_assets (owner)"| CAP
  OPA -->|"contribute_fees: net"| R
  OPA -->|"contribute_fees: take"| TR
  ISS -->|"revenue share"| IN
  IN -->|"sweep_income (operator)"| R
  IN -->|"classify_unsolicited (protocol admin)"| UN
  R -->|"pay_claim (operator)"| PAY
  PAY -->|"Pix"| AGY
  SND -.->|"direct transfer"| R
  R -->|"skim (anyone), untracked surplus"| UN
  MB -->|"sent in"| UN
  CU["Pinned custody account<br/>(external slot only, inert)"]
  R -->|"move_to_custody (protocol admin)"| CU
  CU -->|"return_from_custody (custody authority)"| R
  UN -->|"book_unsolicited, UNSOLICITED or BACKSTOP (protocol admin)"| R
  CA["MUTAV compliance account"]
  UN -->|"return_unsolicited (protocol admin)"| CA
  CA -.->|"refund after screening (off chain)"| SND
```

Shares move separately: `claim_shares` mints shares to the owner, `request_redeem` escrows them in `pending_redemptions`, a redemption fill burns them, and `cancel_redeem` returns unfilled shares.

## Inflows

| Flow | Instruction | Signer | From | To | Shares minted |
|---|---|---|---|---|---|
| Locked minimum | `init_reserve` | Protocol admin; a payer pays for it | The payer's BRS account, 10 BRS | `reserve` | 10 BRS of shares, into `locked_shares`, never redeemable |
| Capital deposit | `request_deposit`, then `fulfil_deposits` | Capital provider, then protocol admin | The provider's BRS account | `pending_deposits`, then `reserve` | Yes, at the fill's NAV |
| Guarantee fee | `contribute_fees` | Operator | The operator's BRS account | Net to `reserve`, take to the treasury account | Never |
| Issuer income | `sweep_income` | Operator | Income inbox | The whole amount to `reserve`; no take | Never |
| Unsolicited money | `skim` or `classify_unsolicited`, then `book_unsolicited` with kind `UNSOLICITED` | Anyone or protocol admin, then protocol admin | `reserve`, `pending_deposits`, `claims` or the inbox | `unsolicited`, then `reserve` | Never |
| Backstop | MUTAV sends BRS to `unsolicited`, then `book_unsolicited` with kind `BACKSTOP` | Protocol admin | MUTAV's BRS | `unsolicited`, then `reserve`; no take | Never |
| Return from custody (external slot) | `return_from_custody` | The custody account's token authority | The slot's pinned custody account | `reserve`; the slot's booked value falls by the amount | Never |

## Outflows

| Flow | Instruction | Signer | From | To | Bound |
|---|---|---|---|---|---|
| Claim payment | `pay_claim` | Operator | `reserve` | The reserve's payments account | Exactly the filing's provision. The claim caps and approvals [below](#claim-payments). Liquid BRS. Never coverage-gated |
| Redemption | `fulfil_redeems`, then `claim_assets` | Protocol admin, then owner | `reserve` | `claims`, then the owner | Free capital and liquid budget. Strict order. Inside the fill's `nav_bounds` |
| Fee take | `contribute_fees` | Operator | The operator's BRS account | Treasury account | `fee_take_bps` (at most 30%) |
| Deposit cancel | `cancel_deposit` | Owner (the protocol admin's cancel parks the request and moves nothing) | `pending_deposits` | The owner's own BRS associated token account | The escrowed amount |
| Redemption cancel (shares) | `cancel_redeem` | Owner (the protocol admin's cancel parks the request and moves nothing) | `pending_redemptions` | The owner's share account | The escrowed shares |
| Unsolicited return | `return_unsolicited(source, amount, ref_hash)` | Protocol admin | `unsolicited` (BRS), surplus in `pending_redemptions` (shares), a foreign token account, or lamports above rent-exempt | `ProtocolConfig.compliance_account`. The instruction has no destination argument | Never from the income inbox or `reserve`. Foreign tokens: classic SPL Token mints only, never the settlement mint, the share mint or the mint of an asset slot |
| Surplus shares burned | `return_unsolicited` with source `PendingRedemptionsSurplus` and no destination account | Protocol admin | Surplus in `pending_redemptions` | Burned | Only shares above escrowed requests. Never below the locked minimum |
| Move to custody (external slot) | `move_to_custody` | Protocol admin | `reserve` | The slot's one pinned custody account, which changes only after 48 h with a veto | Not paused. After the move: the slot's cap, the settlement floor and required coverage all hold. Takes nothing until the slot's parameters are set ([ADR 0043](../decisions/0043-external-holdings-slot.md)) |

## Capital: deposits and redemptions

```mermaid
sequenceDiagram
  participant Owner
  participant Program as mutav
  participant Admin as Protocol admin
  Owner->>Program: request_deposit(assets, min_shares_out, eligibility)
  Note over Program: BRS escrowed in pending_deposits at a new seq
  Admin->>Program: fulfil_deposits(count, nav_bounds)
  Note over Program: BRS to reserve, shares owed at the fill's NAV
  Owner->>Program: claim_shares()
  Note over Program: shares minted, request closed
  Owner->>Program: request_redeem(shares, min_assets_out, eligibility)
  Note over Program: shares escrowed in pending_redemptions
  Admin->>Program: fulfil_redeems(count, max_assets, nav_bounds)
  Note over Program: shares burned, BRS to claims
  Owner->>Program: claim_assets()
  Note over Program: BRS to the owner, request closed
```

- **Entry is allowlisted, exit is open.** A wallet that holds shares can redeem without a proof: the allowlist is checked only when the debited share account is empty ([ADR 0029](../decisions/0029-claims-and-capital-rules-in-the-program.md)).
- **Strict order, whole fills.** The protocol admin fills up to 8 requests per call from the queue head. A head that does not fit the budget stops the batch. Partial fills ([ADR 0010](../decisions/0010-partial-fills-at-queue-head.md)) are not built.
- **Pricing.** Each fill is priced at the NAV of that fill and rounds in the reserve's favour. Every deposit fill must mint more than 0 shares.
- **Gates.** Redemption fills need normal mode and fit within free capital and liquid BRS, which keeps the settlement floor back while an external slot holds value. Deposit fills are allowed in under-coverage (they restore the backing) and stop at `max_tvl`. They are refused while part of an external slot's booked value does not count, or while a change that can raise it is pending. Both fills are refused with `ReserveUnderwater` while NAV per share is below the smallest published unit (`net_assets × NAV_SCALE < shares_outstanding`). New money never pays for old losses.
- **Fills carry `nav_bounds`**, a NAV range set when the proposal is built. A fill outside it is refused with `NavOutOfBounds`. The NAV-move guard also runs at the start of both fills and refuses with `FulfilHalted`. That refusal writes nothing; the next `refresh` (anyone) records the halt.
- **The guard's baseline.** It is set to NAV 1.0 at `init_reserve`. A fill by the protocol admin inside its `nav_bounds`, and `clear_fulfil_halt`, set it to the NAV of that moment. `refresh` never moves it.
- **Small exits.** A redemption worth from `min_request` to `max_request` at the current NAV is normal; 0 or above `max_request` is refused. Below `min_request` only an exit of the balance is accepted: it debits the owner's canonical share associated token account, leaves a remainder worth less than `min_request`, and is worth at least `max(1, min_request / 10)`.
- **Zero-value heads.** A head redemption worth 0 BRS at fill time is never filled. `fulfil_redeems` stops with the head untouched (`RequestTooSmall` if nothing was filled); the owner cancels it, or the protocol admin parks it.
- **The protocol admin parks, the owner collects.** The protocol admin can take a pending request out of the queue with `cancel_deposit` or `cancel_redeem`: for a wallet removed from the allowlist, an unreachable owner or a stuck head. That cancel parks the request (`CANCELLED`) and moves nothing. The escrow stays in place and in the tracked totals, the queue moves past it, and only the owner collects it later with the same instruction ([ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)).

MUTAV's own capital uses the same queues and gets no special treatment.

## Guarantee fees

The tenant pays the guarantee fee with the rent. The agency pays MUTAV one consolidated bill a month. MUTAV converts the BRL it receives 1:1 into BRS, and the operator calls `contribute_fees` once per paid bill.

```text
take = floor(amount × fee_take_bps / 10,000)   → treasury account
net  = amount − take                           → reserve   (NAV rises, no shares minted)
```

- An `IncomeReceipt` of kind `FEE`, keyed by `invoice_ref_hash` under its own `fee` seed prefix, makes each bill count once.
- The treasury account is MUTAV's operating revenue. It is never part of the reserve or NAV.
- Fees are never paused and never coverage-gated. They wait for shares beyond the locked minimum.
- `fee_take_bps` is one protocol-wide value on `ProtocolConfig`, at most 3,000 (30%). The pilot value is in [Parameters](../reserve-framework/parameters.md).

## Issuer income

The BRS issuer shares revenue with its partners. MUTAV gives the issuer the reserve's **income inbox** address (the vault authority's associated token account for BRS). Money in the inbox counts toward nothing.

The operator sweeps exactly the amount on the issuer's statement with `sweep_income`:

- the whole amount goes to `reserve`; the program has no take on issuer income;
- an `IncomeReceipt` of kind `ISSUER_STATEMENT` makes each statement count once;
- the balances are checked after the transfer; a frozen inbox or reserve is refused;
- it waits for shares beyond the locked minimum.

Issuer income is shown as issuer partnership revenue, apart from guarantee fees. It never enters `fees_in_total` or the coverage math. Income is never returned to a sender.

## Claim payments

```mermaid
sequenceDiagram
  participant Agency
  participant Platform as MUTAV platform
  participant Op as Operator
  participant Program as mutav
  participant Admin as Protocol admin
  Agency->>Platform: payment request
  Platform->>Op: approved after review
  Op->>Program: file_claim (leg, category, amount, notice reference)
  Note over Program: provision booked, NAV falls at once
  opt an approval is needed
    Admin->>Program: approve_claim (the exact amount)
  end
  Op->>Program: pay_claim (expected_amount)
  Note over Program: exactly the provision to the payments account, filing PAID
  Platform->>Agency: Pix
  Op->>Program: settle_payout (settlement_hash)
  Note over Program: filing SETTLED
```

- **Destination.** Claim payments go only to the reserve's payments account. MUTAV pays the agency by Pix, and the agency pays the landlord.
- **Exact payment.** `pay_claim` pays exactly the filing's provision and refuses unless `expected_amount` equals it.
- **Corrections.** `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final ([Known limitations](../security/known-limitations.md#deferred-features)).
- **Caps and approvals** ([ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)). A payment with no approval must fit `max_claim_per_call` and the automatic-claim budget, `max_claim_per_period` over a sliding 31 UTC days. A payment above the per-call cap needs the protocol admin's `approve_claim` for the exact amount. So does any claim filed within 60 days of the guarantee's registration or of a cover adjustment. An approved payment is not refused by the period cap: if it would not fit, it waits `config_delay_secs` (48 h by default) from the approval, and the pauser or a guardian can cancel the approval with `veto_approval` during the wait. Every payment counts in the window. Values are in [Parameters](../reserve-framework/parameters.md); the states are in [State machines](state-machines.md#claim-filing).
- **Never coverage-gated.** Only the filing checks, the cover bound, the caps, liquid BRS or a frozen reserve can stop a payment. Pause does not.
- **Bank-first.** MUTAV may pay the agency from its own bank account first. The reserve then reimburses the payments account through `pay_claim`. This keeps payments on time while an approval waits, or while a frozen reserve blocks the payment.
- **No service level in the program.** Payment deadlines live in the MUTAV platform. `settle_payout` records `settlement_hash`, a commitment to the off-chain settlement, on the filing.

## Unsolicited money and backstop

Money can arrive outside a booking path: BRS sent straight into a tracked account, or BRS in the income inbox that is not on an issuer statement. Such money does not move NAV until it is booked. Unsolicited money is the protocol admin's responsibility. The full rules are in [Unsolicited money](../reserve-framework/unsolicited-money.md).

| Step | Instruction | Signer | Effect |
|---|---|---|---|
| Sweep aside | `skim(account)` on `reserve`, `pending_deposits` or `claims` | Anyone | Moves the balance above the tracked total into `unsolicited`. Books nothing. Refuses frozen accounts |
| Classify | `classify_unsolicited(amount)` | Protocol admin | Moves money from the income inbox into `unsolicited`. By the runbook, only after every issuer statement of the period is swept |
| Book | `book_unsolicited(amount, ref_hash, kind)` | Protocol admin | Moves BRS from `unsolicited` into `reserve` as an inflow. `kind` is `UNSOLICITED` or `BACKSTOP`, written on an `IncomeReceipt` at `["unasked", reserve_config, ref_hash]`. NAV rises; no shares minted; no fee take |
| Return | `return_unsolicited(source, amount, ref_hash)` | Protocol admin | Sends BRS, surplus shares, foreign classic SPL tokens or spare lamports to `ProtocolConfig.compliance_account`, the only destination. That account is set through `propose_destination`, with a 48 h wait and a veto |
| Burn surplus shares | `return_unsolicited` with source `PendingRedemptionsSurplus` and no destination account | Protocol admin | Burns shares in `pending_redemptions` above escrowed requests. NAV per share rises for every holder |

None of these instructions is pause-gated.

**Backstop.** When the reserve is underwater, both fills stop; `cancel_deposit` and `cancel_redeem` stay open. MUTAV recapitalizes by sending its own BRS to `unsolicited`; the protocol admin then books it with `book_unsolicited`, kind `BACKSTOP`. No shares are minted, so the money raises NAV for every holder. There is no fee take, so MUTAV sends exactly the amount needed. The booking counts as a verified inflow for the NAV-move guard, and it is accepted when only the locked minimum shares are left, where `contribute_fees` is refused. Runbook: [Incident response](../security/incident-response.md#unsolicited-money-and-backstops).

## SOL rent

Accounts cost SOL rent. It is not reserve money and never counts in NAV.

| Account | Who pays the rent | Where it goes when the account closes |
|---|---|---|
| `Guarantee`, `ClaimFiling` | The `payer` of `register_guarantee` or `file_claim`. In `register_guarantee` it must not be the operator key | The **rent collector**, `ProtocolConfig.rent_collector`, through `close_guarantee_account` and `close_claim_filing` (anyone) |
| `PendingAdjustment`, `PendingConfigChange` | The payer of the proposal | Back to that payer when the proposal is applied or dropped |
| `DepositRequest`, `RedeemRequest` | The owner | Back to the owner on claim or cancel |
| Config, state, product, agency book, receipt and external slot accounts | The payer of the instruction that creates them | Never closed. Lamports above the rent-exempt minimum can be swept to the rent collector with `withdraw_excess_rent` (anyone), except from an external slot, which that instruction does not take |

When records can be closed is in [State machines](state-machines.md#closing-the-record).

## What moves the numbers

| Event | `brs_balance` | Provisions | NAV per share | Shares |
|---|---|---|---|---|
| `init_reserve` (locked minimum) | Starts at 10 BRS | | Starts at 1.0 | Start at 10 BRS of shares |
| Deposit fill | Rises by the assets | | Unchanged (priced at NAV) | Rise |
| Redemption fill | Falls by the assets | | Unchanged (priced at NAV) | Fall (burned) |
| Guarantee fee | Rises by the net | | Rises | |
| Issuer income | Rises by the amount | | Rises | |
| Booked unsolicited or backstop | Rises | | Rises | |
| `file_claim` | | Rise | Falls | |
| `withdraw_filing` | | Fall | Rises back | |
| `pay_claim` | Falls by the payment | Fall by the same amount | Unchanged | |
| Burn of surplus shares | | | Rises | Fall |
| `move_to_custody` | Falls by the amount | | Unchanged (booked as external value at once) | |
| `return_from_custody` | Rises by the amount | | Unchanged while the booked value counts in full; a return above it raises NAV | |
| External post, markdown or expiry | | | Moves with the counted value | |
| Direct transfer, `skim` | | | Unchanged | |

Every fee, income and booking inflow is also counted in `inflow_nav`, so the NAV-move guard does not mistake a verified inflow for a price shock.

Cover is not money, but it sets how much the reserve must hold:

| Event | `remaining_cover_total` |
|---|---|
| `register_guarantee` | Rises by the new cover |
| `finalize_cover_adjustment` (the cover proposed by `adjust_cover`) | Rises by the increase |
| `pay_claim` | Falls by the payment |
| `close_guarantee` | Falls by the guarantee's remaining cover |

`coverage_required` is recomputed each time ([Coverage model](../reserve-framework/coverage-model.md)).

## Sources

- [Specification](../spec.md): [section 2.1](../spec.md#21-three-separate-mutav-money-flows-adr-0009-and-issuer-income-adr-0017), [section 4](../spec.md#4-invariants-and-formulas), [section 5.4](../spec.md#54-claims-and-payouts-operator), [section 5.5](../spec.md#55-investor-capital-async).
- Inflows: [`contribute_fees.rs`](../../programs/mutav/src/instructions/operator/contribute_fees.rs), [`sweep_income.rs`](../../programs/mutav/src/instructions/operator/sweep_income.rs), [`unsolicited.rs`](../../programs/mutav/src/instructions/admin/unsolicited.rs), the locked minimum in [`init.rs`](../../programs/mutav/src/instructions/admin/init.rs).
- Outflows: [`pay_claim.rs`](../../programs/mutav/src/instructions/operator/pay_claim.rs), [`fulfil_redeems.rs`](../../programs/mutav/src/instructions/capital/fulfil_redeems.rs).
- Rent: [`instructions/public/reclaim.rs`](../../programs/mutav/src/instructions/public/reclaim.rs).
