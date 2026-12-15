# Transparency

MUTAV's promise to agencies is that they can see the two things guarantors usually hide: the reserve, and the record of claim payments. This page lists what anyone can verify on chain and on the pilot app's `/reserve` page, how to check it, and what stays off chain. It is for agencies, capital providers and anyone who wants to check the numbers for themselves.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

No wallet, account or permission is needed to read any of it.

## What anyone can verify on chain

The program keeps its state in public accounts. Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`. Seeds, sizes and every field are in [Accounts](../architecture/accounts.md).

| Account | How many | What it tells you |
|---|---|---|
| `ProtocolConfig` | One | The protocol admin, the pauser and the guardians, any pending handover with its expiry, the pause flag, MUTAV's fee take, the floor of every reserve's coverage ratio, the config delay, and the rent-collector and compliance addresses. |
| `ReserveConfig` | One per reserve | The operator and any pending operator, the coverage ratio, the caps, the payments and treasury accounts with any pending change, the allowlist root, MUTAV's capital wallet, the products the reserve accepts, and whether the reserve is still in its sandbox. |
| `VaultState` | One per reserve | The tracked BRS balance, remaining cover, provisions, coverage required, shares outstanding, NAV per share, the mode, the halt flag, the queue heads, the 31-day windows for claim payments and new cover, lifetime totals, and the event sequence and hash described below. |
| `Product` | One per product version | A guarantee type: its legs, the claim categories each leg may pay, the cover-adjustment timings, the claims tail and the end reasons. A version never changes after it is created. |
| `AgencyBook` | One per agency per reserve | The agency's guarantee count, next guarantee number, remaining cover, open provisions, claims filed and paid, and its exposure limit if one is set. |
| `Guarantee` | One per lease | The product and version, cover, amounts paid and open provisions per leg, the status and close reason, the recorded liability end, and `refs_root`, a hash that commits to the lease documents. It stores no agency reference: its address is derived from the reserve, the agency key and the guarantee's number. |
| `ClaimFiling` | One per claim | The guarantee, leg, category, the filed amount (the provision), any approved amount and when it was approved, the status (filed, paid, withdrawn, settled), when it was filed, and the settlement hash once settled. |
| `PendingAdjustment` | One per proposed cover adjustment | The proposed covers and when they were proposed. It exists only until the adjustment is applied or cancelled. |
| `PendingConfigChange` | One per config under change | A loosening the protocol admin has proposed, when it can take effect and when it expires. It exists only until the change is applied or cancelled. |
| `DepositRequest`, `RedeemRequest` | One per capital request | The owner, the amount, the queue position, the status, and the NAV of the fill. |
| `IncomeReceipt` | One per booked inflow | The kind (guarantee fee, issuer statement, unsolicited money or backstop), the gross amount, MUTAV's take and the net amount into the reserve. A receipt makes each bill or statement count once. |
| `ExternalSlot` | At most one per reserve; the pilot reserve has none | The booked value of assets in custody outside the program, when it was last posted, the hash of the attestation document, the bounds on what it counts, the markdown, the custody account with any pending change, and the lifetime amounts sent and returned. The program cannot see those assets: the value is posted by the protocol admin ([ADR 0043](../decisions/0043-external-holdings-slot.md)). |

Beside these accounts you can read:

| What | Where | What it tells you |
|---|---|---|
| Token balances | The reserve's token accounts, owned by a program address | The actual BRS and share balances, to compare with the tracked totals. |
| Governance | The Squads v4 multisig accounts | Members, threshold, time lock, and every pending and executed proposal. |
| Code authority | The program's upgrade authority | The address that can replace the program's code. |

Who holds each role, and what it may sign, is in [Governance and keys](../security/governance-and-keys.md).

## Events and closed records

Every state change emits an event. A reserve event carries the reserve's address and an `event_seq`, a counter with no gaps; most also carry a timestamp. A protocol-level event carries the protocol address and a `config_seq` instead. The list of events is in the [Program reference](../technical-resources/program-reference.md).

Some facts are in events only. The time and amount of a claim payment are in `ClaimPaid`, and the time of a settlement is in `PayoutSettled`. The `ClaimFiling` account stores the status and the settlement hash, not those times.

**Records can be closed.** After a guarantee is closed and the reserve's close delay has passed, anyone can close its claim filings (`close_claim_filing`) and then the guarantee account (`close_guarantee_account`). The accounts then no longer exist, and their history rests on events:

- `GuaranteeState` is emitted after every change to a guarantee and carries the full record.
- `ClaimFilingFinalized` and `GuaranteeFinalized` carry the full record at the moment it is closed, and each close is folded into `VaultState.closed_history_root`.

**How to prove you saw every event.** `VaultState.event_hash` is a running hash: each reserve event is hashed into it together with its `event_seq`. A reader that replays the events in order and reaches the same hash has seen all of them, with none missing and none altered ([ADR 0036](../decisions/0036-lean-generic-guarantee-record-and-lifecycle.md), decision 14).

Record close is off when a reserve is created (`close_delay_secs` is 0). The conditions for switching it on are in the [specification, section 5.9](../spec.md#59-record-reclaim-permissionless).

## Check an agency book

An agency can check that MUTAV's on-chain list of its guarantees is complete, without trusting the operator.

- The agency's `AgencyBook` gives `next_agency_seq`: how many guarantees were ever registered for it. Guarantee numbers start at 0 and are never reused.
- So the guarantee addresses for numbers 0 to `next_agency_seq − 1` are every guarantee the agency ever had. One that no longer has an account was closed, and matches a `GuaranteeFinalized` event.
- The sums over the live guarantees must equal the book: the count, the remaining cover and the open provisions.

The TypeScript client does this in one call, `verifyAgencyBook` ([Client SDK](../technical-resources/client-sdk.md)). It reads the book and every record and reports any mismatch. The agency passes its own count of signed guarantees to check that none is missing or extra. To open a document against a guarantee's `refs_root`, the agency uses the salts and proofs the MUTAV platform gives it.

The book also holds the agency's **exposure limit**, if the protocol admin has set one: a ceiling on the agency's remaining cover that stops new cover above it. It never stops a claim.

## Recompute it yourself

Anyone can call the permissionless `refresh` instruction. It recomputes stable assets, coverage required, surplus, free capital and NAV from tracked balances, plus the value of an external slot if the reserve has one, updates the mode, and emits a `StateRefreshed` event. A frozen reserve token account counts as 0 in that computation.

The published TypeScript client (`@mutav-finance/mutav-protocol-solana`) has read helpers and a mirror of the program's math. You can use it to read every account and check the numbers off chain.

### Why direct transfers don't move the numbers

The program keeps **internal accounting**. It tracks the amounts it moved, not raw token balances. If someone sends BRS straight to a reserve account, the share value does not change. Anyone can run `skim` to move that untracked surplus into a separate account for unsolicited money. The protocol admin then returns it through MUTAV's compliance account or books it into the reserve. Until it is booked, it stays outside NAV. See [Unsolicited money](../reserve-framework/unsolicited-money.md).

So two figures are always public for each token account: the tracked total and the actual balance. A gap between them is unsolicited money waiting to be handled.

## The `/reserve` page

The pilot app (source in [`app/`](../../app/)) has a public page, `/reserve`, that shows the same data in one place. It is read-only and needs no wallet. Every number is read from on-chain accounts through the client. A hosted copy can only show a cluster where the program it was built for is deployed; [Status](../status.md) says what runs where.

| Tab | What it shows |
|---|---|
| Overview | Reserve health: stable assets, coverage required, surplus, free capital, NAV per share, shares outstanding, mode, halt and pause state, last refresh. |
| Coverage | Remaining cover by guarantee and leg, the count of active guarantees, and exposure per agency. |
| Claims | Each claim by stage, with its on-chain times and the settlement hash. Which payments need the protocol admin's approval is explained in [Claims](../for-agencies/claims.md#3-approval). |
| Capital | Guarantee fees in, issuer income in, claim payments out, and the deposit and redemption queues in order. |
| Risks | The disclosures: who issues BRS and who can freeze it, that pilot capital is MUTAV's own, and which features are not built. |
| Verify | The program, its upgrade authority, each role as a public key, the mints and token accounts with explorer links, and the published reviews. |

A **Refresh** button sends the permissionless `refresh` instruction from any connected wallet. The page's full behaviour is in the [pilot app spec](../../app/docs/spec.md).

### Public wording

When stable assets fall below coverage required, the public label is "reserve below target; MUTAV backstop active". The coverage ratio is an operational metric of the reserve. It is not a statement about MUTAV's solvency. How the fiança instrument words this is under review with counsel (specification section 12, question 39).

## What is not on chain

Some things stay off chain by design. Knowing them tells you what the on-chain data proves and what it does not.

| Off chain | Why | On-chain trace |
|---|---|---|
| Personal data of tenants and landlords | Privacy. The program holds no personal data. | None |
| Lease documents and the signed fiança instrument | Privacy and size. | `refs_root` on the guarantee |
| Which agency a book belongs to | The agency key is an opaque value derived from a random id. | The `agency_key` |
| Pricing and tenant assessment | Business decisions made in the MUTAV platform. | The registered cover |
| Whether a claim is valid | Decided by MUTAV as operator from the agency's evidence. | The filed claim and its provision |
| The contractual payment deadline | Tracked by the MUTAV platform. The program records times, not deadlines. | The filing time on the account; payment and settlement times in events |
| The Pix payment to the agency | It happens in the Brazilian payment system. | The settlement hash, a salted commitment to the Pix end-to-end ID |
| BRL held by MUTAV in its bank | Counts toward nothing until it arrives on chain as BRS. | None until booked |
| BRS backing | BRS is issued by Nora. The trust in the issuer is disclosed, not removed. | The mint and its authorities |

## Sources

- [Specification](../spec.md): [3 Accounts](../spec.md#3-accounts), [3.4 `AgencyBook`](../spec.md#34-agencybook), [5.8 Public](../spec.md#58-public), [5.9 Record reclaim](../spec.md#59-record-reclaim-permissionless), [9 Events](../spec.md#9-events)
- Program code: [`events.rs`](../../programs/mutav/src/events.rs), [`hashing.rs`](../../programs/mutav/src/hashing.rs), [`state/`](../../programs/mutav/src/state/), [`instructions/public/`](../../programs/mutav/src/instructions/public/)
- Client: [`clients/js/src/reads.ts`](../../clients/js/src/reads.ts) (`verifyAgencyBook`)
- [Pilot app spec](../../app/docs/spec.md)
