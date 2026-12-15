# For rental agencies

This is the entry page for a real-estate agency (*imobiliária*) that works with MUTAV. It says what the agency does, what the Solana program records about its guarantees, and which pages to read next.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).
>
> The first mainnet phase of the pilot is planned without this program: until the audited program is deployed, its rules are enforced by MUTAV's app and the multisig members, not on chain. See [Status: path to mainnet](../status.md#path-to-mainnet).

## Read in this order

1. [Guarantee lifecycle](guarantee-lifecycle.md): one guarantee from registration to the close of its record, including the yearly rent adjustment.
2. [Claims](claims.md): how a payment request becomes a claim payment, and what can delay one.
3. [Guarantee fees](fees.md): who pays the fee, the monthly agency bill, and where the money goes on chain.
4. [Transparency](../introduction/transparency.md#check-an-agency-book): how to check that your book of guarantees is complete.

Terms are defined in the [Glossary](../introduction/glossary.md).

## MUTAV in one paragraph

MUTAV is an institutional *fiador* (guarantor). It gives tenants a paid rental guarantee (*fiança onerosa*, Lei 8.245/91 art. 37 II) through the agencies that already run their leases. The tenant needs no personal guarantor and no cash deposit. Every guarantee is backed by a BRL reserve held by the `mutav` program on Solana. The program records the cover of every guarantee, refuses any capital movement that would leave that cover under-backed, and never refuses a claim payment because the reserve is below its coverage target. The reserve is operational infrastructure that keeps the guarantees healthy. It is not a yield product.

The guarantee fee is a band rate (9, 12 or 15% by the tenant's score; a score below 400 is refused) times the monthly rent, fixed at signing. See [Guarantee fees](fees.md).

## Agencies never sign on chain

An agency works in the MUTAV platform, as it does with any guarantor. It needs no wallet, no key and no SOL. MUTAV runs every chain step as the **operator**, the protocol key that records guarantees and claims.

| What the agency does (off chain, in the platform) | What MUTAV records on chain (operator) |
|---|---|
| Joins MUTAV as a partner agency | `open_agency_book`: one `AgencyBook` account for the agency, opened once before its first guarantee |
| Activates a lease and sends the signed guarantee instrument | `register_guarantee`: one `Guarantee` account per lease, with its cover |
| Reports the lease's yearly rent adjustment | `adjust_cover`: a proposal to raise the cover, applied after a delay (when the feature is on) |
| Collects the guarantee fee with the rent, and pays MUTAV one consolidated bill a month | `contribute_fees`: one income receipt of kind `FEE` per paid bill, split between the reserve and MUTAV's treasury account |
| Sends a payment request (*pedido de pagamento*) with evidence when the tenant defaults | `file_claim`: a `ClaimFiling` that sets the amount aside as a provision at once |
| Receives the claim payment by Pix and pays the landlord under the landlord's mandate | `pay_claim` (reserve to MUTAV's payments account), then `settle_payout` (a hash of the Pix settlement on the same `ClaimFiling`) |
| Reports the end of the lease | `record_liability_end` first, which starts the claims tail. After the tail, `close_guarantee(agency_key, agency_seq, reason)` with reason `RELEASED` releases the cover |

## Who does what

| Party | Role | Signs on chain |
|---|---|---|
| Tenant (*locatário*) | Owes the guarantee fee (*taxa da fiança*) and pays it to the agency with the rent | No |
| Landlord (*locador*) | The creditor of the fiança. Signs the instrument, and gives the agency a mandate to receive payments and give *quitação* (the receipt) | No |
| Agency (*imobiliária*) | Distributes the guarantee, registers leases in the platform, collects the fee, pays MUTAV's monthly bill, sends payment requests | No |
| Operator (MUTAV) | Runs agency books, guarantees and the claim cycle | Yes, the operator key of the reserve |
| Protocol admin | Looks after the reserve's financial health through limits (caps, coverage ratio, roles) and approves large claim payments. It does not judge contracts | Yes, a Squads multisig with a time lock |
| Pauser and guardians | Emergency stop, revoking the operator key, and vetoes of pending changes: a loosened limit, a new payments account, a claim approval, a cover adjustment | Yes, separate keys |

The operator and the protocol admin are separate keys. The operator decides which leases and which claims go on chain. The protocol admin decides how much the reserve may pay out and how much cover it may carry. The full authority map is in [Governance and keys](../security/governance-and-keys.md).

```mermaid
flowchart LR
  T[Tenant] -- "guarantee fee, with the rent" --> A[Agency]
  A -- "one bill a month (boleto or Pix)" --> M[MUTAV platform]
  A -- "payment request + evidence" --> M
  M -- "operator instructions" --> P[[mutav program]]
  P -- "net fee" --> R[(Reserve)]
  P -- "MUTAV's take" --> TR[(Treasury account)]
  R -- "claim payment (BRS)" --> PA[(MUTAV payments account)]
  PA -- "Pix (BRL)" --> A
  A -- "under the landlord's mandate" --> L[Landlord]
  AD[Protocol admin] -. "limits, claim approvals" .-> P
```

## What the program promises an agency

- **Claim payments are never blocked by the coverage gate.** The gate protects the reserve from capital moving out. It never refuses a claim payment, and a pause does not stop claims either. Only the filed claim, the claim caps, liquid BRS or a frozen reserve can stop one.
- **Every claim is set aside the moment it is filed.** The filed amount becomes a provision. Filed claims are always held in full in the reserve's coverage requirement.
- **A claim filed in time stays payable.** After the lease ends, claims for earlier debts can be filed during the product's claims tail. No later state of the guarantee stops the payment of a claim filed in time.
- **The record is public.** Every filing, approval, payment and settlement is an on-chain account or event. The filing time is on the claim's account; the payment and settlement times are in events.
- **MUTAV can pay first.** MUTAV may pay the agency by Pix from its own bank account first, and the reserve then reimburses MUTAV's payments account. Agencies can be paid on time even while a large claim waits for approval.
- **A compromised operator key has a hard ceiling.** The most a misused operator key can pay out is bounded by the claim caps, and those payments can only reach MUTAV's own payments account. A false filing is withdrawn by the protocol admin with `withdraw_filing`.

Two rules an agency should know before it files:

- **The 60-day rule.** A claim filed within 60 days of the guarantee's registration, or of a cover adjustment, is paid only with the protocol admin's approval, whatever its amount. A cover that was just set or raised is never paid out on the operator key alone.
- **Corrections.** `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final. See [Known limitations](../security/known-limitations.md#deferred-features).

## What the agency can check

Anyone, with no wallet, can read the public `/reserve` page of the pilot app: reserve health, coverage, each claim's stage (needs approval, approved, paid, settled), money flows and every account on a Solana explorer.

An agency can also check its own book: the `AgencyBook` account says how many guarantees were ever registered for it and what their totals are, and the client's `verifyAgencyBook` compares the book with the guarantee accounts. See [Transparency](../introduction/transparency.md#check-an-agency-book).

## Status

- **The program.** Which program runs where, and the path to mainnet, are on the [Status](../status.md) page.
- **Pilot capital.** MUTAV's own. The reserve is not open to public investment during the pilot.
- **The agency platform.** Onboarding, lease registration and monthly bills are built in MUTAV's platform, in a separate repository (mutav-app). This repository does not track its status.

## Related sections

- [Documentation home](../README.md)
- [What is MUTAV](../introduction/what-is-mutav.md) and [How it works](../introduction/how-it-works.md)
- [Reserve framework](../reserve-framework/README.md)
- [Parameters](../reserve-framework/parameters.md) for the pilot's caps
- [Decisions](../meta/decisions.md)

## Sources

- [Specification](../spec.md): [1 Principles](../spec.md#1-principles), [2 Roles and keys](../spec.md#2-roles-and-keys), [2.2 MUTAV as fiador: off-chain duties](../spec.md#22-mutav-as-fiador-off-chain-duties-adr-0012), [5.2 Guarantees](../spec.md#52-guarantees-operator), [5.4 Claims and payouts](../spec.md#54-claims-and-payouts-operator)
- Operator instructions: [`programs/mutav/src/instructions/operator/`](../../programs/mutav/src/instructions/operator/)
