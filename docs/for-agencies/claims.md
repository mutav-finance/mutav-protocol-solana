# Claims

When a tenant defaults, the agency asks MUTAV to pay. This page follows that request from the agency to the payment and its settlement record, and shows what the program checks at each step. It is the one page that describes the claim flow. It is for agencies, and for anyone who wants to know what can and cannot stop a claim payment.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

A **claim** is a payment request from the agency on the landlord's behalf. A **claim payment** is the money MUTAV pays from the reserve for it. Each claim is one event: for example one month's rent on the default leg, or one payment of end-of-occupation debts on the exit leg.

Rule tables on this page were checked against `main` at `c02bc72`.

## The flow at a glance

```mermaid
sequenceDiagram
  participant Ag as Agency
  participant Pl as MUTAV platform
  participant Op as Operator key
  participant Ad as Protocol admin (multisig)
  participant Pr as mutav program
  participant PA as MUTAV payments account
  Ag->>Pl: Payment request + evidence
  Pl->>Pl: Review, information requests, decision
  Op->>Pr: file_claim
  Note over Pr: Provision booked at once
  opt The payment needs approval
    Ad->>Pr: approve_claim (the exact amount)
  end
  Op->>Pr: pay_claim (exactly the provision)
  Pr->>PA: BRS
  PA-->>Ag: Pix (BRL)
  Note over Ag: Agency pays the landlord under the mandate
  Op->>Pr: settle_payout (settlement hash)
```

## 1. The agency sends a payment request (off chain)

The agency sends the payment request (*pedido de pagamento*) with its evidence in the MUTAV platform. MUTAV reviews it, asks for more information if needed, and accepts or rejects it. This review is a platform duty. The program decides no claim.

The service levels for this work (review, information requests, execution and the contractual deadline) live in the MUTAV platform, not in the program. The contractual payment term and the agency's filing window are not decided; both are listed in the [open questions](../meta/open-questions.md#open-questions).

## 2. The operator files the claim

Once MUTAV accepts the request, the operator calls `file_claim` with these arguments:

| Argument | Meaning |
|---|---|
| `agency_key`, `agency_seq` | Which guarantee: the agency and the guarantee's number in its book |
| `leg` | The leg of the cover that pays, 1 to 4. The rental product uses leg 1 (default) and leg 2 (exit) |
| `category` | The kind of debt, such as rent, charges or damage. The product says which categories each leg may pay |
| `amount` | The amount claimed |
| `notice_ref_hash` | A commitment to the agency's payment request. It links the filing, the payment and the settlement of that request |
| `accrued_until_ts` | The last day the claimed debt accrues to |
| `request_complete_ts` | When the payment request was complete. Recorded in the event only |
| `debt_calc_hash` | A commitment to the debt calculation. Recorded in the event only |

| Rule | Refused with |
|---|---|
| The guarantee is `ACTIVE`, `ENDING` or `ENDED` | `GuaranteeNotActive` |
| After the lease end, the claims tail has not run out | `ClaimsTailEnded` |
| The leg is 1 to 4 | `InvalidParameter` |
| The product allows this category on this leg | `CategoryNotAllowed` |
| The amount is above 0, and the debt calculation and accrual date are given | `InvalidParameter` |
| For a debt that accrues only while the guarantee is liable (rent, charges): the accrual date is not after the recorded end of the liability | `AccruedAfterLiabilityEnd` |
| For a debt that needs the property back first (damage, repossession costs): the return of the asset is recorded | `AssetNotReturned` |
| The amount fits in the leg's cover that is not yet paid or set aside for another claim | `ExceedsRemainingCover` |
| The reserve's open provisions stay within `max_open_provisions`, if that cap is set | `OpenProvisionsCapExceeded` |
| The notice reference was not filed before on this guarantee | The account already exists |

The two debt rules come from the product. For the rental product, the return of the asset is recorded when the operator records the end of the lease with the reason "asset returned" (see [Guarantee lifecycle](guarantee-lifecycle.md#the-end-of-the-lease)). So a damage claim can be filed only after the keys are back.

The program creates a `ClaimFiling` account with status `FILED` and books the amount as a **provision**. The provision lowers the reserve's net asset value at once and is always held in full in the reserve's coverage requirement. A leg can carry several open filings, each for its own payment request.

Filing is never paused and never coverage-gated. The event `ClaimFiled` records it.

## 3. Approval

The operator key can pay small claims alone. Three rules send a payment to the protocol admin for approval ([ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)):

| Rule | When the payment needs approval | Refused without it |
|---|---|---|
| The per-call cap (`max_claim_per_call`) | The amount is above the cap | `ClaimCallCapExceeded` |
| The 60-day rule | The claim was filed within 60 days of the guarantee's registration, or of the proposal of a cover adjustment that was applied. Any amount | `ClaimNeedsApproval` |
| The automatic-claim budget (`max_claim_per_period`) | The claim payments of the last 31 days plus this one would exceed the budget | `ClaimPeriodCapExceeded` |

The pilot values are R$15,000 per call and R$20,000 per 31 days ([ADR 0028](../decisions/0028-pilot-parameters.md)); the full list is in [Parameters](../reserve-framework/parameters.md).

**How an approval works.** The protocol admin calls `approve_claim(agency_key, agency_seq, notice_ref_hash, amount, expected_revision)`. The amount must equal the filing's provision exactly. The approval is stored on the filing with the time it was given, and the event `ClaimApproved` records it. It moves no money, and it works during a pause and while the operator is revoked. The protocol admin approves how much may leave the reserve, not whether the claim is valid. That judgment stays with the operator.

**An approved payment over the budget waits.** Every payment, approved or not, counts in the 31-day window. An approved payment that fits is paid at once. One that would not fit is not refused: it can be paid once the **config delay** has passed since the approval (`ApprovalNotReady` before that). The config delay is the program's wait for risky changes. During the wait the pauser or a guardian can cancel the approval with `veto_approval`. The filing then stays `FILED` with its provision, and the protocol admin may approve it again, which restarts the wait.

So nobody raises a cap to pay a large claim. The caps bound what a misused operator key could move. They do not limit what MUTAV owes the landlord under the guarantee. A large claim is filed in full, and MUTAV's bank-first payment (below) can keep the agency paid while the approval waits.

## 4. Payment: exactly the filed amount

The operator calls `pay_claim(agency_key, agency_seq, notice_ref_hash, expected_amount)`. The program pays exactly the filing's provision, and refuses unless `expected_amount` equals it. No part of a provision is ever released without being paid or withdrawn.

| Rule | Refused with |
|---|---|
| The filing exists and is `FILED` | `ClaimNotFiled` |
| `expected_amount` equals the filing's provision | `ExpectedAmountMismatch` |
| The approval rules of step 3 | `ClaimCallCapExceeded`, `ClaimNeedsApproval`, `ClaimPeriodCapExceeded`, `ApprovalNotReady` |
| The destination is MUTAV's payments account, as set on the reserve | `InvalidPaymentsAccount` |
| The reserve holds enough liquid BRS | `InsufficientLiquidBalance` |
| The reserve's BRS account is not frozen | `ReserveFrozen` |

`pay_claim` has **no** coverage check, no under-coverage check, no pause check, no check of the guarantee's state and no share-value guard. It is never refused because the reserve is below target, and a claim filed in time stays payable in every state.

The program sends BRS from the reserve to MUTAV's payments account, marks the filing `PAID`, releases its provision and lowers the guarantee's remaining cover. If every leg is then paid in full, the guarantee becomes `EXHAUSTED`. The event `ClaimPaid` carries the amount, the time and the payments account.

BRS can leave the reserve for a claim only to that one payments account. It never goes to an arbitrary wallet. The payments account can change only through a 48-hour delay that the pauser or a guardian can veto.

## 5. Pix to the agency, then the settlement record

MUTAV converts the BRS to BRL and pays the agency by Pix. The agency pays the landlord under the landlord's mandate to receive payments and give *quitação* (the receipt).

The operator then calls `settle_payout(agency_key, agency_seq, notice_ref_hash, settlement_hash)`. It stores the `settlement_hash` on the `ClaimFiling` and moves it to `SETTLED`. The hash is a salted commitment to the Pix end-to-end ID and the landlord's receipt. The event `PayoutSettled` carries the time. The program has no payout deadline of its own. Deadlines live in the MUTAV platform.

If a settlement arrives after the filing's account was closed (see [Closing the filing](#closing-the-filing)), the operator records it with `record_late_settlement`. That instruction writes nothing; it emits the event `LateSettlementRecorded`.

### What the `ClaimFiling` account holds

| Field | Meaning |
|---|---|
| `guarantee`, `leg`, `category`, `notice_ref_hash` | Which guarantee, which leg, what kind of debt and which request |
| `provision` | The amount set aside |
| `approved_amount`, `approved_at` | The amount the protocol admin approved and when. 0 when not approved |
| `status` | `FILED` 0, `PAID` 1, `WITHDRAWN` 2, `SETTLED` 3 |
| `flags` | Whether the claim was paid with an approval |
| `revision` | Always 0. No instruction changes a filing's amount |
| `filed_at`, `accrued_until_ts` | When it was filed, and the last day the debt accrues to |
| `settlement_hash` | The settlement commitment. Zero until settled |

The account does not store when the claim was paid or settled, or how much was paid. Those are in the `ClaimPaid` and `PayoutSettled` events. The amount paid always equals the provision.

## Bank-first payment and reimbursement

MUTAV may pay the agency by Pix from its own bank account first. The reserve then reimburses MUTAV's payments account through the ordinary `pay_claim`. This keeps the agency paid on time when the reserve's payment is delayed, for example:

- while an approval waits for the protocol admin's multisig or for the config delay;
- while the issuer has frozen the reserve's BRS account;
- while the reserve is short of liquid BRS;
- while the operator key is being replaced.

The reimbursement follows every rule of `pay_claim`, so the reserve never pays more than the filed amount, and never without the approvals above.

## Correcting a claim

`amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final. See [Known limitations](../security/known-limitations.md#deferred-features).

- **Withdraw.** `withdraw_filing(agency_key, agency_seq, notice_ref_hash, amount, expected_revision)` is signed by the protocol admin. It accepts only a `FILED` claim and only its exact provision. It releases the provision, marks the filing `WITHDRAWN` and emits `ClaimWithdrawn`. The reserve's value and coverage return to what they were before the filing. It runs during a pause.
- **File again.** The withdrawn filing keeps its address, so the corrected claim needs a new notice reference.
- **To pay less than was filed,** the filing is withdrawn and filed again for the lower amount. `pay_claim` never pays part of a provision.
- **A paid claim cannot be undone on chain.**

## Closing the filing

A filing's account lives until its guarantee is closed. After the reserve's close delay, anyone can close the account with `close_claim_filing`. A `SETTLED` or `WITHDRAWN` filing can close at once; a `PAID` filing that was never settled waits a further grace period. The rent goes to MUTAV's rent collector. The event `ClaimFilingFinalized` carries the full record, so the history stays checkable. See [Transparency](../introduction/transparency.md#events-and-closed-records).

Record close is off when a reserve is created.

```mermaid
stateDiagram-v2
  [*] --> FILED: file_claim
  FILED --> FILED: approve_claim (approval stored)
  FILED --> FILED: veto_approval (approval cleared)
  FILED --> PAID: pay_claim, exactly the provision
  FILED --> WITHDRAWN: withdraw_filing
  PAID --> SETTLED: settle_payout
  SETTLED --> [*]: close_claim_filing
  WITHDRAWN --> [*]: close_claim_filing
  PAID --> [*]: close_claim_filing, after the grace period
```

## What can and cannot stop a claim payment

| Can stop or delay a payment | Cannot stop a payment |
|---|---|
| The filing checks (status, exact amount) | The coverage gate |
| A missing approval: above the per-call cap, inside the 60-day rule, or over the 31-day budget | A pause |
| The config delay on an approved payment that is over the budget, or a veto of that approval | The reserve being below target |
| Not enough liquid BRS | The share-value guard on capital fills |
| An issuer freeze of the reserve's BRS account | The state of the guarantee, or of the agency's monthly bill |

In every case in the left column, MUTAV's bank-first payment can keep the agency paid while the cause is resolved.

## If the operator key is compromised

Claim payments are the only way the operator key moves money out of the reserve. The claim caps bound them, and they can only reach MUTAV's own payments account. Two registry actions are also final: a recorded liability end can only move earlier, and a close cannot be undone; the lease is registered again.

- The pauser, a guardian or the protocol admin revokes the operator key with `revoke_operator`.
- The protocol admin withdraws any false filing with `withdraw_filing`.
- The protocol admin proposes a new operator with `propose_operator`. The new key can accept (`accept_operator`) only after the config delay, and within 72 hours of that. The protocol admin or a guardian can cancel the proposal meanwhile ([ADR 0040](../decisions/0040-accept-operator-waits-the-config-delay.md)).
- The platform's records are reconciled with on-chain events.

While the operator is being replaced, no claim can be filed or paid on chain. Bank-first payment covers that gap. The runbook is in [Incident response](../security/incident-response.md).

## Not built

A **claim notice** would let the operator flag a missed rent before the claim is filed, and hold capital fills while a known loss is not yet in the share value. It is not in the program. See [Known limitations](../security/known-limitations.md#deferred-features).

## Sources

- [Specification](../spec.md): [3.6 `ClaimFiling`](../spec.md#36-claimfiling-derived), [3.13 Claim categories](../spec.md#313-claim-categories), [5.4 Claims and payouts](../spec.md#54-claims-and-payouts-operator), [8 Caps](../spec.md#8-caps), [2.2 Off-chain duties](../spec.md#22-mutav-as-fiador-off-chain-duties-adr-0012)
- Code: [`state/claim.rs`](../../programs/mutav/src/state/claim.rs), [`file_claim.rs`](../../programs/mutav/src/instructions/operator/file_claim.rs), [`pay_claim.rs`](../../programs/mutav/src/instructions/operator/pay_claim.rs), [`approve_claim.rs`](../../programs/mutav/src/instructions/admin/approve_claim.rs), [`veto_approval.rs`](../../programs/mutav/src/instructions/admin/veto_approval.rs), [`withdraw_filing.rs`](../../programs/mutav/src/instructions/admin/withdraw_filing.rs)
- [State machines](../architecture/state-machines.md) for the filing's states as the program enforces them
