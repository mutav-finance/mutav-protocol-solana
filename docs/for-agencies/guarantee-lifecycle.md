# Guarantee lifecycle

Each lease MUTAV guarantees becomes one `Guarantee` account on Solana. This page follows that account from registration to the close of its record, including the yearly rent adjustment, and lists what is public on chain and what stays in the MUTAV platform. It is for agencies and for anyone who wants to read a guarantee record.

> This page describes the program on `main`. Devnet still runs an older program. See [Status](../status.md).

Rule tables on this page were checked against `main` at `c02bc72`.

## The guarantee in brief

Each guarantee is the on-chain record of one **limited fiança** (CC 823): a guarantee with a fixed R$ ceiling, the *valor afiançado*.

- **Product.** Every guarantee is registered under a product: an on-chain account that defines a guarantee type. The product sets the legs, the claim categories each leg may pay, the adjustment timings, the claims tail and the reasons a guarantee can end. A product version never changes. A guarantee keeps the version it was registered under.
- **Legs.** The cover is split into up to four legs, each a sub-limit. The rental product (product 1, version 1) uses two:

| Leg | Covers |
|---|---|
| 1, the default leg | Rent and charges in arrears while the lease runs |
| 2, the exit leg | The tenant's debts at the end of occupation |

- **Cover.** Each leg's cover is an absolute amount set at registration. The ceiling of the guarantee is the sum of its legs. The rent and the rent multipliers behind the covers stay in the MUTAV platform.

## The agency book and the guarantee's address

Before an agency's first guarantee, the operator opens the agency's book with `open_agency_book`. The book is one account per agency per reserve.

- The agency is named on chain by its `agency_key`: 16 bytes derived off chain from the platform's random agency id. It is never a name or a CNPJ.
- Each guarantee takes the book's next number, its `agency_seq`: 0, 1, 2 and so on. A number is never reused.
- A guarantee's address is derived from the reserve, the `agency_key` and the `agency_seq`. The guarantee account stores no agency reference; the address binds it.

Because numbers are dense and never reused, the agency can check that its list of guarantees is complete. See [Transparency](../introduction/transparency.md#check-an-agency-book).

## From lease to registration

1. **Off chain.** The agency activates the lease in the MUTAV platform. MUTAV assesses it. The landlord signs the guarantee instrument with MUTAV, or the agency signs under a special power from the landlord. The tenant's fee contract is separate.
2. **On chain.** The operator calls `register_guarantee` with the agency key and number, the product and version, the cover per leg, and `refs_root`, a hash that commits to the lease documents. Two more arguments appear only in the event: the platform's own id for the guarantee, and a risk-band index (an index of the tenant's score band, never the score).

The program accepts the registration only if all of these hold:

| Check | Refused with |
|---|---|
| The number is the book's next one | `AgencySeqMismatch` |
| The protocol is not paused | `Paused` |
| The reserve is out of its sandbox | `ReserveSandboxed` |
| The reserve is not below its coverage target | `UnderCovered` |
| The reserve's BRS account is not frozen by the issuer | `ReserveFrozen` |
| The product is active | `ProductNotActive` |
| The reserve accepts this product and this risk band | `NotEligible` |
| A leg the product does not use has no cover, and the total cover is above 0 | `InvalidParameter` |
| The total cover is within the per-guarantee cap | `GuaranteeCapExceeded` |
| The reserve can back the new cover: the coverage it needs after the registration fits in the assets it holds | `InsufficientFreeCapital` |
| The agency stays within its exposure limit, if the protocol admin has set one | `AgencyExposureLimitExceeded` |
| The reserve stays within its new-cover budget over the last 31 days, if one is set | `NewCoverBudgetExceeded` |

Four of these are worth knowing by name:

- The **sandbox** is a new reserve's first state. It takes no new cover until the protocol admin promotes it.
- The **coverage gate** is the capital check. When it refuses, the reserve cannot back more cover yet. New guarantees wait until capital comes in or existing guarantees close. Guarantees already registered are not affected.
- The **new-cover budget** limits how much new cover a reserve takes on in any 31 days.
- The **exposure limit** is an optional ceiling on one agency's remaining cover. The protocol admin sets it per agency with `set_agency_exposure_limit`. It stops new cover for that agency above the limit and touches nothing that exists.

The values of the caps are in [Parameters](../reserve-framework/parameters.md).

On success the guarantee is `ACTIVE`, and its cover counts in the reserve's coverage requirement at once. The events `GuaranteeRegistered` and `GuaranteeState` record it. Registration also starts a 60-day period in which any claim on the guarantee needs the protocol admin's approval (see [Claims](claims.md#3-approval)).

## The yearly rent adjustment

Brazilian residential leases are readjusted once a year by the index the lease names. The cover can follow, so that it stays in line with the rent ([ADR 0032](../decisions/0032-yearly-rent-adjustment-raises-cover.md)). A cover only ever rises. No instruction lowers one.

**The feature is off while the reserve's `max_cover_adjust_bps` is 0.** That is the value a reserve is created with.

| Step | Who | What happens |
|---|---|---|
| Propose | The operator, after the agency reports the adjustment | `adjust_cover` with the new cover per leg and a new `refs_root`. The covers do not move yet. |
| Wait | Nobody | The proposal waits the product's delay: 48 hours for the rental product, and never less than 24 hours. |
| Veto | The pauser or a guardian | `cancel_cover_adjustment` drops the proposal. The operator can also cancel its own proposal to correct it. |
| Apply | Anyone | `finalize_cover_adjustment`, after the delay. The program checks every rule again against the state at that moment. |

The rules, checked at the proposal and again when it is applied:

- **Increase only, within a cap.** Each leg may rise by at most `max_cover_adjust_bps`. The protocol admin sets that cap from the published inflation indexes, with a date after which it can no longer be used.
- **A guarantee in good standing.** It is `ACTIVE`, has no open claim, and nothing was ever paid on it. A claim filed during the delay blocks the adjustment.
- **The same gates as a registration.** Not paused, not in the sandbox, not below target, not frozen, within the per-guarantee cap, and through the coverage gate. The increase also counts against the agency's exposure limit and the new-cover budget.
- **The anniversary window.** The first adjustment can come at any time after registration and sets the anniversary. Each later one is accepted only inside the product's window after an anniversary, once per window: for the rental product, 30 days after each 365-day anniversary. A missed window is lost.
- **Expiry.** A proposal that is not applied within the product's proposal lifetime (30 days for the rental product) expires and can only be cancelled.

After an adjustment is applied, any claim on the guarantee filed within 60 days of the proposal needs the protocol admin's approval.

## States

```mermaid
stateDiagram-v2
  [*] --> ACTIVE: register_guarantee
  ACTIVE --> ENDING: record_liability_end (end in the future)
  ACTIVE --> ENDED: record_liability_end (end reached)
  ENDING --> ENDED: record_liability_end (an earlier end)
  ACTIVE --> EXHAUSTED: pay_claim pays the last of the cover
  ENDING --> EXHAUSTED: pay_claim pays the last of the cover
  ENDED --> EXHAUSTED: pay_claim pays the last of the cover
  ACTIVE --> CLOSED: close_guarantee(VOID), nothing paid
  ENDING --> CLOSED: close_guarantee(RELEASED), after the claims tail
  ENDED --> CLOSED: close_guarantee(RELEASED), after the claims tail
  EXHAUSTED --> CLOSED: close_guarantee(RELEASED)
  CLOSED --> [*]: close_guarantee_account, after the close delay
```

| State | Meaning | New claims | Cover counted in the reserve's requirement |
|---|---|---|---|
| `ACTIVE` (0) | The lease is running and the guarantee is live | Yes | All remaining cover |
| `ENDING` (2) | An end is recorded for a future date, for example after a guarantor notice | Yes, until the claims tail runs out | All remaining cover |
| `ENDED` (3) | The liability has ended, for example the keys were returned | Yes, until the claims tail runs out | All remaining cover |
| `EXHAUSTED` (4) | Every leg is paid in full: nothing is left to claim | No | None is left |
| `CLOSED` (1) | Final | No | None |

A filed claim always stays payable. No state and no tail expiry stops the payment of a claim filed in time.

## The end of the lease

A guarantee does not close the day the lease ends. Four steps follow.

### 1. The end is recorded

The operator calls `record_liability_end(agency_key, agency_seq, reason, ts)`. The reason must be one the product defines. The rental product defines two:

| Reason | When | The liability ends |
|---|---|---|
| 1, asset returned | The keys were returned or the unit was repossessed | On the date given, which cannot be in the future |
| 2, guarantor notice | MUTAV's written exoneration notice reached the landlord | After the product's notice period from the recording (120 days for the rental product) |

The recorded end can only move earlier. Recording an end does not change the cover. It is never paused.

### 2. The claims tail runs

The **claims tail** is a period after the liability ends in which claims for debts from before the end can still be filed. It exists because some debts are only known late, such as inspection results and cost bills.

- The tail is a product value (`claims_tail_secs`). It runs from the recorded end, or from the day after the end was recorded if that is later, so a backdated end cannot close a guarantee at once.
- During the tail the cover still counts in the reserve's requirement.
- The tail length for the rental product is not decided ([specification, section 12](../spec.md#12-open-questions), question 35). Until it is, a product can be created only on devnet and in the demo, which use 365 days.

### 3. The guarantee is closed

The operator calls `close_guarantee(agency_key, agency_seq, reason)`:

| Reason | When it is accepted | Refused with |
|---|---|---|
| `RELEASED` (1) | The guarantee is `EXHAUSTED`, or it is `ENDING` or `ENDED` and the claims tail has run out | `ClaimsTailOpen` before the tail ends |
| `VOID` (2) | The guarantee is `ACTIVE` and nothing was ever paid on any leg. For a lease that never took effect or a registration made in error | `GuaranteeHasPayments` if anything was paid |

Both need the guarantee to have no open claim (`OpenClaims`). Any other combination is refused with `InvalidGuaranteeStatus`. An `ACTIVE` guarantee cannot be released directly: the end is recorded first.

Closing releases the remaining cover from the reserve's requirement. It is never coverage-gated, because it reduces liability, and it runs during a pause. The event `GuaranteeClosed` records the reason, the status the guarantee came from, the cover released and the reserve's totals after the close.

### 4. The record is closed

A `CLOSED` guarantee keeps its account for a while. After the reserve's close delay, anyone can close its claim filings with `close_claim_filing` and then the guarantee account with `close_guarantee_account`. The account's rent goes to MUTAV's rent collector, never to the caller.

The record is not lost. `GuaranteeFinalized` carries the full record at the close, and the close is folded into a running history hash on the reserve. See [Transparency](../introduction/transparency.md#events-and-closed-records).

Record close is off when a reserve is created (`close_delay_secs` is 0). When it is on, the delay is between 30 and 365 days.

## A close is final

`amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final. See [Known limitations](../security/known-limitations.md#deferred-features).

In practice:

- A registration made in error is closed as `VOID`, as long as nothing was paid on it.
- A guarantee closed by mistake cannot be reopened. The fix is a new registration, which goes through every gate again.

## A guarantee and the monthly fee

The guarantee does not depend on the agency's bill being paid. If a bill is late, the guarantee stays in force, its cover still counts, and claims are not reduced. An unpaid fee is MUTAV's own claim against the agency, never a defence against the landlord. See [Guarantee fees](fees.md).

## What is on chain and what stays private

Only amounts, times and commitments (hashes) cross from the platform to the chain. No names, documents or addresses go on chain. Hashes are salted wherever the original could identify a person.

**Public, on the `Guarantee` account:**

| Field | What it is |
|---|---|
| `product_id`, `product_version` | The product the guarantee was registered under |
| `agency_seq` | The guarantee's number in its agency's book |
| `legs` | For each of the four legs: `cover`, `paid` and `provision` (open claims) |
| `refs_root` | A commitment to the lease documents |
| `status`, `prev_status`, `close_reason` | The state, the state before the close, and why it closed |
| `end_reason`, `liability_end_ts`, `end_recorded_day` | Why and when the liability ends, and the day that was recorded |
| `flags` | Whether the asset was returned, and whether a cover adjustment is pending |
| `open_claims`, `live_filings` | Filed claims not yet paid or withdrawn, and claim accounts not yet closed |
| `cover_adjusted_at`, `cover_anniversary_at` | When the cover was last set, and the anniversary anchor |
| `closed_at` | When the guarantee was closed |

**Public, in events only:** the platform's opaque id for the guarantee, the agency key, the risk-band index and the registration time (`GuaranteeRegistered`).

**Private, in the MUTAV platform:**

- the tenant's and the landlord's identity, and the property address;
- the lease and the signed instrument (only their commitment is on chain), the rent and the rent multipliers;
- tenant assessment and pricing of the guarantee fee;
- the agency's monthly bills and payment records;
- payment-request evidence and the review record.

Because the commitment is public, MUTAV can prove which document an on-chain record refers to without publishing the document. When a document changes without a cover change (an addendum, a correction, a new mandate), the operator replaces the commitment with `amend_refs`, and the event `RefsAmended` records the old and new values.

## Sources

- [Specification](../spec.md): [3.4 `AgencyBook`](../spec.md#34-agencybook), [3.5 `Guarantee`](../spec.md#35-guarantee), [3.5.1 Lifecycle](../spec.md#351-lifecycle), [3.15 `Product`](../spec.md#315-product), [5.2 Guarantees](../spec.md#52-guarantees-operator), [5.9 Record reclaim](../spec.md#59-record-reclaim-permissionless)
- Code: [`state/guarantee.rs`](../../programs/mutav/src/state/guarantee.rs), [`register_guarantee.rs`](../../programs/mutav/src/instructions/operator/register_guarantee.rs), [`adjust_cover.rs`](../../programs/mutav/src/instructions/operator/adjust_cover.rs), [`record_liability_end.rs`](../../programs/mutav/src/instructions/operator/record_liability_end.rs), [`close_guarantee.rs`](../../programs/mutav/src/instructions/operator/close_guarantee.rs), [`public/reclaim.rs`](../../programs/mutav/src/instructions/public/reclaim.rs)
- [State machines](../architecture/state-machines.md) for every lifecycle the program enforces
