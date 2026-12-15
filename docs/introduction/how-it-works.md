# How it works

This page walks through the MUTAV reserve program from end to end: an agency is set up, a guarantee is registered, fees come in, a claim is paid, the lease ends, and capital enters and leaves. It is for agencies, capital providers, partners and anyone who wants the whole picture before reading the detail pages. It names who signs each step.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

## Who does what

The tenant, the landlord and the agency never sign a Solana transaction. They work with MUTAV as they would with any guarantor. Five kinds of signer act on chain:

- **Upgrade authority.** A Squads multisig (a wallet that needs several approvals). It can replace the program's code.
- **Protocol admin.** A second Squads multisig. It creates reserves and products, sets limits, appoints roles, approves large claim payments and fills the capital queues. It does not judge contracts or claims.
- **Operator.** One key per reserve, held by MUTAV. It registers guarantees, books fees and income, and files and pays claims, inside the limits the protocol admin sets.
- **Pauser and guardians.** One pauser and up to three guardians. They can pause, revoke the operator and veto pending changes. They cannot move money or unpause.
- **Anyone.** Any wallet can run the steps that need no judgment, such as `refresh`, which recomputes the reserve's figures.

The operator and the protocol admin are separate keys with separate powers. That split is the core security rule. The full list of what each role may sign, with the delays and vetoes, is in [Governance and keys](../security/governance-and-keys.md).

## The big picture

```mermaid
flowchart LR
  subgraph OFF["Off chain: MUTAV platform and Pix"]
    T["Tenant and landlord"]
    A["Agency"]
    OP["MUTAV as operator"]
  end
  subgraph ON["On chain: mutav program on Solana"]
    REG["Guarantee records<br/>cover, claims, provisions"]
    RES["Reserve<br/>BRS, tracked internally"]
    GATE{"Coverage gate"}
    PAY["MUTAV payments account"]
    TRE["MUTAV treasury account"]
  end
  CP["Capital providers<br/>allowlisted wallets"]
  ADM["Protocol admin<br/>Squads multisig, time-locked"]
  PZ["Pauser and guardians"]

  T -- "guarantee fee with the rent" --> A
  A -- "one bill a month" --> OP
  OP -- "register, file claim, pay claim" --> REG
  OP -- "guarantee fees, net" --> RES
  OP -- "fee take" --> TRE
  REG --- GATE
  GATE --- RES
  RES -- "claim payment, within caps" --> PAY
  PAY -- "Pix" --> A
  A -- "pays the landlord" --> T
  CP -- "deposit request" --> RES
  RES -- "redemption, from surplus only" --> CP
  ADM -. "limits, approvals, queue fills" .-> RES
  PZ -. "pause, revoke the operator, veto" .-> RES
```

A **reserve** is the pool of BRS (a BRL stablecoin issued by Nora) that backs the guarantees. The program can hold several reserves, each with its own configuration, operator and caps. A new reserve starts in a **sandbox**: it takes no new cover until the protocol admin promotes it with `promote_reserve`.

## 1. The agency gets a book

Before an agency's first guarantee, the operator opens its **agency book** with `open_agency_book`. The book is one account per agency per reserve. It holds the agency's totals: how many guarantees it has, their remaining cover, the open provisions, and the claims filed and paid.

The agency is named on chain by an `agency_key`: 16 bytes derived off chain from the platform's random agency id. It is never a name or a tax number. Each guarantee of the agency gets the next number in the book, its `agency_seq`. Numbers are never reused, so the book lets an agency check that its list of guarantees is complete. See [Transparency](transparency.md#check-an-agency-book).

## 2. A guarantee is registered

When a lease is signed, the operator calls `register_guarantee`. Every guarantee is registered under a **product**: an on-chain account that defines a guarantee type. A product names up to four **legs** (sub-limits of the cover), the claim categories each leg may pay, and the timings of the guarantee. The rental product uses two legs: a default leg for rent and charges in arrears, and an exit leg for the tenant's debts at the end of the lease.

The guarantee record holds:

- its **cover** per leg, as fixed BRS amounts;
- the product and product version it was registered under;
- `refs_root`, a hash that commits to the lease documents.

It stores no agency reference and no personal data. Its address is derived from the reserve, the `agency_key` and the `agency_seq`.

Registration is refused unless all of these hold:

- the protocol is not paused, and the reserve is out of its sandbox, at or above its coverage target and not frozen by the BRS issuer;
- the product is active and the reserve accepts it;
- the total cover is within the per-guarantee cap;
- the **coverage gate** passes: the reserve can back the new cover;
- the cover fits the reserve's **new-cover budget** over 31 days, and the agency's **exposure limit** if the protocol admin has set one.

The coverage gate compares the reserve's assets with what it must hold:

```text
coverage_required = max( c × remaining cover,
                         provisions + min(stress buffer, unprovisioned cover) )
```

`c` is the coverage ratio, a share of all remaining cover. **Provisions** are filed, unpaid claims; they are always held in full. The **stress buffer** is an amount set aside for the claims that could be filed next. The formula is explained in [Coverage model](../reserve-framework/coverage-model.md). The full walk-through of one guarantee is in [Guarantee lifecycle](../for-agencies/guarantee-lifecycle.md).

## 3. Guarantee fees come in

The tenant pays the guarantee fee to the agency with the rent. Each agency pays MUTAV one bill a month. Once the money is in BRS, the operator books the bill with `contribute_fees`:

- MUTAV's take goes straight to the treasury account.
- The rest goes into the reserve and raises the value of every share.
- Fees never mint shares.

MUTAV also receives issuer income from its partnership with Nora, the issuer of BRS. The operator books each monthly statement into the reserve with `sweep_income`. It is reported apart from guarantee fees and never enters the coverage math.

Fees and income are refused while only the reserve's locked minimum shares exist (see step 7), so they cannot be lost to share rounding. The fee rule is in [Guarantee fees](../for-agencies/fees.md).

## 4. A claim is filed and paid

```mermaid
sequenceDiagram
  participant Ag as Agency
  participant Op as Operator (MUTAV)
  participant Pr as mutav program
  participant Ad as Protocol admin
  participant Pa as MUTAV payments account
  Ag->>Op: Payment request (tenant missed rent)
  Op->>Op: Review off chain
  Op->>Pr: file_claim (amount booked as a provision)
  Note over Pr: NAV drops at once. Coverage required includes the provision.
  opt The payment needs approval
    Ad->>Pr: approve_claim (binds the exact amount)
  end
  Op->>Pr: pay_claim (pays exactly the provision)
  Pr->>Pa: BRS
  Pa->>Ag: Pix in BRL
  Ag->>Ag: Pays the landlord under the mandate
  Op->>Pr: settle_payout (records a hash of the Pix settlement)
```

- **File.** The operator files a claim with `file_claim`. The program sets the amount aside as a provision at once. Each claim is one event, such as one month's rent.
- **Approve, when needed.** A payment above the per-call cap needs the protocol admin's `approve_claim` for the exact amount. So does a claim filed within 60 days of the guarantee's registration or of a cover adjustment. The protocol admin approves the amount leaving the reserve, not the validity of the claim.
- **Pay.** `pay_claim` pays exactly the filed provision to MUTAV's payments account. Payments with no approval must also fit a budget over a sliding 31 days.
- **Settle.** After MUTAV pays the agency by Pix, the operator records the payment with `settle_payout`.

The coverage gate never stops a claim payment, and neither does a pause. MUTAV may also pay the agency from its own bank account first and have the reserve reimburse it. The whole flow, the caps and the correction path are in [Claims](../for-agencies/claims.md).

## 5. The cover follows the yearly rent adjustment

Brazilian leases are readjusted once a year by an index. The cover can follow ([ADR 0032](../decisions/0032-yearly-rent-adjustment-raises-cover.md)):

1. The operator proposes new covers with `adjust_cover`. Covers can only rise, within a cap the protocol admin sets.
2. The proposal waits the product's delay. During the wait the pauser or a guardian can veto it with `cancel_cover_adjustment`.
3. After the delay, anyone can apply it with `finalize_cover_adjustment`. The program checks every rule again, including the coverage gate.

The feature is off while the reserve's `max_cover_adjust_bps` is 0, which is the value a reserve is created with. Details are in [Guarantee lifecycle](../for-agencies/guarantee-lifecycle.md#the-yearly-rent-adjustment).

## 6. The lease ends

A guarantee does not close the day the lease ends. It goes through four steps:

1. **The end is recorded.** The operator calls `record_liability_end` with a reason the product defines, such as the keys being returned or a guarantor notice. The guarantee becomes `ENDING` (the end is in the future) or `ENDED`.
2. **The claims tail runs.** For a period the product sets, claims for debts from before the end can still be filed. The cover still counts in the reserve's requirement.
3. **The guarantee is closed.** After the tail, with no open claim, the operator calls `close_guarantee` with reason `RELEASED`. The remaining cover leaves the coverage math. A guarantee whose cover is fully paid becomes `EXHAUSTED` and can be released at once. A registration made in error, with nothing paid, is closed with reason `VOID`.
4. **The record is closed.** After the reserve's close delay, anyone can close the account with `close_guarantee_account`. Its rent goes to MUTAV's rent collector. The record stays readable in the program's events and in a running history hash. Record close is off when a reserve is created (`close_delay_secs` is 0).

A close is final. `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned ([Known limitations](../security/known-limitations.md#deferred-features)).

## 7. Capital comes in and goes out

```mermaid
flowchart LR
  W["Capital provider wallet"] -- "request_deposit (BRS escrowed)" --> DQ["Deposit queue, FIFO"]
  DQ -- "fulfil_deposits by the protocol admin, at NAV" --> R["Reserve"]
  R -. "shares minted, claimed by the owner" .-> W
  W -- "request_redeem (shares escrowed)" --> RQ["Redemption queue, FIFO"]
  RQ -- "fulfil_redeems by the protocol admin, from free capital only" --> C["Claims escrow"]
  C -- "claim_assets" --> W
```

- Capital providers hold **reserve shares**. A share is a pro-rata claim on the reserve's net assets. Its value is the NAV (net asset value) per share, computed by the program.
- Deposits and redemptions are requests that wait in first-in, first-out queues. The protocol admin fills them at the NAV of the fill, inside price bounds fixed when the proposal is composed.
- **Entry is allowlisted.** Only wallets on the on-chain allowlist can request a deposit.
- **Exit is open.** Any wallet that already holds shares can ask to redeem, even after removal from the allowlist.
- **Redemptions are paid only from surplus** over what the guarantees need. This is the coverage gate again. If the head request is larger than the free capital, the queue waits.
- Owners can cancel a request, or collect what is owed to them, at any time, including during a pause.
- MUTAV's own capital uses the same queues with no special treatment.

**Locked minimum shares.** When a reserve is created, `init_reserve` mints 10 BRS worth of shares into a locked account that can never redeem ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md), decision 1). Shares outstanding never fall below that amount, so the share price is always defined. Fees and income are booked only once shares beyond the locked minimum exist.

During the pilot the only capital provider is MUTAV. The reserve is not open to public investment. See [For capital providers](../for-capital-providers/README.md).

## 8. When things go wrong

| Situation | What happens |
|---|---|
| Claims push the reserve below its coverage target | New guarantees, cover increases and redemption fills stop. Claims keep being paid. Capital comes back through deposits, guarantee fees or a MUTAV backstop. The public label is "reserve below target; MUTAV backstop active". |
| The reserve is underwater: the value of a share falls below the smallest published unit | Deposit and redemption fills are refused, so new money never pays for old losses. Holders can still cancel their requests. MUTAV recapitalises with a backstop: it sends its own BRS to the `unsolicited` account and the protocol admin books it with `book_unsolicited`, kind `BACKSTOP`. It mints no shares. |
| The share value moves sharply without a booked inflow | Capital fills are refused, and the next `refresh` records a halt that only the protocol admin clears. |
| Someone sends money straight to a reserve account | It does not change the share value. Anyone can move it aside with `skim`. The protocol admin then returns it through MUTAV's compliance account or books it into the reserve. |
| The operator key is compromised | The pauser, a guardian or the protocol admin revokes the operator with `revoke_operator`. The protocol admin proposes a new operator, which can accept only after the config delay and within 72 hours of that; the protocol admin or a guardian can cancel the proposal meanwhile ([ADR 0040](../decisions/0040-accept-operator-waits-the-config-delay.md)). The most a misused operator key can pay out is bounded by the claim caps, and only to MUTAV's payments account. |
| An emergency | The pauser, a guardian or the protocol admin pauses. The pause is one flag for the whole protocol, so it applies to every reserve at once. It stops new capital requests, queue fills, new guarantees and cover increases. It never stops claim payments, cancels or collection of filled requests. Only the protocol admin unpauses. |
| The protocol admin proposes a risky change | A change that loosens a limit waits the **config delay** before it applies, and the pauser or a guardian can veto it during the wait. A tightening applies at once. |

Each reserve can also have deposits stopped on their own, without a protocol-wide pause.

## Pilot values

The pilot's limits (coverage ratio, caps, request sizes, fee take, delays) are listed once, with their sources, in [Parameters](../reserve-framework/parameters.md). They come from [ADR 0028](../decisions/0028-pilot-parameters.md) and [ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md).

## Sources

- [Specification](../spec.md): [2 Roles and keys](../spec.md#2-roles-and-keys), [3.5.1 Lifecycle](../spec.md#351-lifecycle), [5 Instructions](../spec.md#5-instructions), [6 Under-coverage mode](../spec.md#6-under-coverage-mode)
- Program code: [`programs/mutav/src/lib.rs`](../../programs/mutav/src/lib.rs), [`instructions/operator/`](../../programs/mutav/src/instructions/operator/), [`instructions/capital/`](../../programs/mutav/src/instructions/capital/), [`instructions/admin/`](../../programs/mutav/src/instructions/admin/)
- [Program reference](../technical-resources/program-reference.md) for every instruction and who signs it
