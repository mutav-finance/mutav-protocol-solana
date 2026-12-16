# Incident response

This page describes the tools the program gives MUTAV in an incident and the runbooks that use them. It is for the people who hold a role key and for an auditor reviewing the response paths. The aim is that no money gets stuck and that claims keep being paid.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Which veto applies to which pending change, with its delay and expiry, is one table: [Delayed changes and who can veto them](governance-and-keys.md#delayed-changes-and-who-can-veto-them).

## Pause

`pause` is the emergency stop. It is one flag on `ProtocolConfig` and applies to every reserve. The pauser or any guardian can call it with no time lock; the protocol admin can also call it, through its multisig's time lock. Only the protocol admin unpauses, through that time lock.

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb` (the seven `Paused` checks in the handlers; `adjust_cover` and `finalize_cover_adjustment` share one).

| Stopped by pause | Always open |
|---|---|
| `request_deposit`, `request_redeem` (including holders who left the allowlist) | Every claim instruction: `file_claim`, `approve_claim`, `veto_approval`, `withdraw_filing`, `pay_claim`, `settle_payout`, `record_late_settlement` |
| `fulfil_deposits`, `fulfil_redeems` | `record_liability_end`, `amend_refs`, `close_guarantee`, `cancel_cover_adjustment`, `open_agency_book` |
| `register_guarantee` | `contribute_fees`, `sweep_income` |
| `adjust_cover`, `finalize_cover_adjustment` (raised cover) | `cancel_deposit` and `cancel_redeem` (the owner collects; the protocol admin parks, [ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)), `claim_shares`, `claim_assets` |
| `move_to_custody` (external slot) | `return_from_custody`, `post_external_value`, `mark_down_external`, `set_external_bounds`, `add_external_slot` |
| | `skim`, `classify_unsolicited`, `book_unsolicited` (both kinds, backstop included), `return_unsolicited` (every source) |
| | `refresh`, `advance_queue_head`, `close_claim_filing`, `close_guarantee_account`, `withdraw_excess_rent` |
| | Configuration (`set_protocol_config`, `set_reserve_config`, the three config-change instructions, `set_allowlist_root`, `set_agency_exposure_limit`), the destination and product instructions, every role instruction (handovers, `set_guardians`, `revoke_operator`, `revoke_pauser`), `clear_fulfil_halt`, `init_reserve`, `promote_reserve` |

Pause never traps holders' money and never blocks a claim.

### Deposit stop for one reserve

`disabled_ops` bit 0 (`DISABLED_OP_DEPOSITS`, audit #5 AV-P2-3) stops deposits on one reserve without pausing the protocol: `request_deposit` and `fulfil_deposits` refuse (`DepositsStopped`); cancels, claims of filled requests, redemptions and every claim instruction keep running. The protocol admin sets it with `set_reserve_config` (a tightening, so immediate); clearing it is a loosening and waits the config delay with veto. Bit 1 (a redemption stop) is refused until one is designed.

### NAV halt

The NAV-move guard is a second, narrower stop. It runs in `refresh` and inline in both fill instructions. When NAV per share (net of booked inflows) moves more than `max_nav_move_bps` from the baseline, both fills refuse with `FulfilHalted`. The inline check runs at batch start and does not latch; `refresh` (anyone) latches `fulfil_halted`, and then both queues refuse fills until it is cleared. The halt is sticky. Only the protocol admin's `clear_fulfil_halt(nav_bounds)` clears it and resets the baseline to the current NAV, which must lie within `nav_bounds`; it refuses while the reserve is frozen. At a `max_nav_move_bps` of 10,000 (100%) the guard rarely trips; the [baseline](baseline.md#l1-capped-pilot-on-mainnet) requires a value below 100% before L1.

Each fill also carries `nav_bounds (min, max)` chosen by the protocol admin when the proposal is composed. A fill outside them is refused with `NavOutOfBounds`.

```mermaid
stateDiagram-v2
    [*] --> Normal
    Normal --> Paused: pause (pauser, guardian, protocol admin)
    Paused --> Normal: unpause (protocol admin, time-locked)
    Normal --> Halted: NAV-move guard trips
    Halted --> Normal: clear_fulfil_halt (protocol admin, time-locked)
    note right of Paused: capital flows, new guarantees and raised cover stop, claims continue
    note right of Halted: queue fills stop; everything else continues
```

## Operator compromise

Only the operator knows the contracts, so registry actions are operator actions. Not all of them can be undone. `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned ([Known limitations](known-limitations.md#deferred-features)). To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final. The protocol admin's role stays financial: apart from `withdraw_filing` it does not change the registry, and there is no general rollback instruction.

| Step | Who | Action |
|---|---|---|
| 1. Freeze | Pauser or a guardian (or the protocol admin, through its time lock) | `revoke_operator` at once ([ADR 0044](../decisions/0044-guardians-may-revoke-the-operator.md)). Operator instructions fail from the next slot, and the pending operator key is cleared (the pending pauser key is not). `pause` as well if capital flows or new guarantees must stop. If the pauser key is suspect, remove it first ([Pauser compromise](#pauser-compromise)): a rogue pauser can revoke every new operator. The same holds for a [guardian key](#rogue-guardian-revoking-operators). |
| 2. Appoint | Protocol admin, then the new key | `propose_operator(key)`; the new key signs `accept_operator` after the config delay and within the 72 hours that follow (ADR 0040). Only the protocol admin or a guardian can cancel it during the delay. If the pauser key or a guardian key is also suspect, propose the operator only after that key's removal has taken effect. |
| 3. Reconcile | New operator | Compare the MUTAV platform's contract registry and audit trail (kept where the operator key cannot write) with on-chain events and `refs_root` values since the compromise. |
| 4. Correct | New operator and protocol admin | Fake registrations: the operator closes each with `close_guarantee` (reason `VOID`), which needs nothing paid on it. Fake or wrong filings: the protocol admin withdraws each with `withdraw_filing`, which releases its provision, and the operator files again under a new notice reference where the claim is real. A wrongful close is final; the reconciliation records it. |
| 5. Accept the bounded loss | MUTAV | Claim payments made with the compromised key are irreversible. Without an approval they are bounded by the claim caps, and they landed in MUTAV's own payments account. |
| 6. Resume fills | Protocol admin | The protocol admin signs no redemption fill until reconciliation is done. |

```mermaid
flowchart LR
    D["Detect<br/>(operator-activity feed)"] --> F["Freeze<br/>revoke_operator, pause"]
    F --> A["Appoint<br/>propose_operator / accept_operator"]
    A --> R["Reconcile<br/>registry vs on-chain events"]
    R --> C["Correct<br/>close VOID (operator),<br/>withdraw_filing (protocol admin)"]
    C --> S["Resume<br/>unpause, fills"]
```

**Detection.** The pilot app's `/operator` page lists recent operator transactions. The [governance watch](governance-watch.md) reports pending cover adjustments, limits near their cap and bursts of beneficiary changes.

**Fills stay with the protocol admin.** Queue fills are protocol-admin actions with `nav_bounds` it sets and an inline NAV-move guard, and the protocol admin signs no fill until reconciliation is done. Registry changes made with the operator key therefore cannot move value through the queues.

## Pauser compromise

The pauser can revoke the operator, which pauses operator actions, claim payments included, until the pauser is removed and a new operator accepts. If the pauser key is ever lost to someone else, recovery follows the same path. Order matters: `revoke_operator` also clears a pending operator, so an operator proposed while the rogue pauser is still set gets revoked again.

1. Remove the pauser first: `propose_config_change` with a lone `RevokePauser` param, applied after the config delay (audit #5 NEW-P2-1). `revoke_pauser` only clears a pending pauser, and `propose_role(PAUSER, key)` is refused while a pauser is set (`LooseningNeedsDelay`).
2. Then appoint the operator: `propose_operator(key)`, and the new key signs `accept_operator` after one more config delay (ADR 0040). The outage lasts about 2 x the config delay plus the Squads time locks.
3. Propose a new pauser with `propose_role(PAUSER, key)` once the seat is empty.

A doubtful pauser cannot veto its own removal. Appoint another guardian before step 1 if the removal would leave fewer than two vetoers besides the protocol admin ([Rotating a vetoer](#rotating-a-vetoer)). Bank-first payment covers the gap: MUTAV pays the agency by Pix from its own bank account, and the reserve reimburses the payments account once `pay_claim` runs again.

### Rogue pauser revoking operators

A pauser that calls `revoke_operator` on every new operator stops on-chain claim payments; it cannot be outrun, only removed (PD-AV-5, accepted by the founder on 2026-12-15).

1. Rotate the pauser through the protocol admin: the steps above, in that order. Do not propose an operator while the pauser is set; it would be revoked again.
2. Pay bank-first meanwhile: MUTAV pays each landlord's claim by Pix from its own bank account, and the reserve reimburses the payments account once `pay_claim` runs again.
3. Expect at least 2 × the config delay (96 h at the 48 h default) plus the Squads time locks. If a guardian cancels the `RevokePauser` proposal as well, treat it as a pauser-plus-guardian compromise: only a program upgrade ends it ([Known limitations](known-limitations.md)).

### Rogue guardian revoking operators

A guardian key can do the same: `revoke_operator` on every new operator (accepted by the founder on 2026-12-15, [ADR 0044](../decisions/0044-guardians-may-revoke-the-operator.md)). `OperatorRevoked.by` names the key that signed.

1. If the revocation was a mistake and the guardian key is not in doubt, propose the operator again: `propose_operator`, then `accept_operator` after the config delay.
2. If the key is in doubt, remove it first: `propose_config_change` with a lone `Guardian` param for its slot, applied after the config delay. That guardian cannot veto it. Keep two vetoers besides the protocol admin ([Rotating a vetoer](#rotating-a-vetoer)). Then propose the operator, which waits one more config delay.
3. Pay bank-first meanwhile, as above. If another vetoer cancels the removal, treat both keys as compromised: only a program upgrade ends it ([Known limitations](known-limitations.md)).

### Rotating a vetoer

Appoint the replacement before proposing any removal (audit #5 NEW-P2-1). Filling an empty guardian slot (`set_guardians`) is instant; removing or replacing a vetoer waits the config delay, and the removed key may not veto it. Keep at least two vetoers besides the protocol admin (pauser and guardians) at every step: with one left, a compromised protocol admin could fill the vacated seat with its own key and remove the last honest vetoer after one delay. `verify-proposal` fails a removal that leaves fewer than two, and the governance watch rates it CRITICAL.

## Protocol-admin key compromise

A single member key cannot act alone: the protocol admin multisig needs the threshold and runs every action through its time lock, during which members can reject or cancel and the pauser can pause. After the time lock, the program adds its own delay to every loosening, and the pauser or a guardian can veto it during that delay. The veto for each kind of pending change is in [Delayed changes and who can veto them](governance-and-keys.md#delayed-changes-and-who-can-veto-them).

To rotate a member, run a Squads proposal while both keys are live. To move `ProtocolConfig.admin` to a new multisig, use `propose_admin`; the new key signs `accept_admin` no sooner than 24 hours later and within the 72 hours that follow. During that wait the pauser or a guardian can cancel the handover with `cancel_pending(ROLE_ADMIN)`. Every member checks the `propose_admin` proposal with `verify-proposal --new-admin-multisig <the new multisig>` ([Verify a proposal](verify-proposal.md#run-the-check)).

### After a protocol-admin handover

`accept_admin` clears only the handover itself and a pending pauser. Everything else the old protocol admin left pending survives it, and **anyone** can activate a pending config change or destination once its delay has passed. So as soon as `accept_admin` lands, list what is pending and cancel all of it. The new protocol admin proposes again what it still wants.

| Left pending | What happens if nobody acts | Cancel with | Who can sign |
|---|---|---|---|
| Pending operator, on each reserve | The proposed key takes the role with `accept_operator` | `cancel_pending_operator` | Protocol admin or a guardian |
| Config change: one on the protocol, one on each reserve | Anyone applies it with `activate_config_change` | `cancel_config_change` | Protocol admin, the pauser or a guardian, but not a key the change removes |
| Destinations: payments and treasury on each reserve, custody on its external slot, rent collector and compliance on the protocol | Anyone applies it with `activate_pending_destination` | `cancel_pending_destination`, once per kind | Protocol admin, the pauser or a guardian |
| Product drafts | Only the new protocol admin can activate one, and a draft never expires | `retire_product` | Protocol admin, the pauser or a guardian |
| Claim approvals not paid yet | The operator can pay the approved amount, above the per-call cap | `veto_approval`: the filing stays filed and can be approved again | The pauser or a guardian, not the protocol admin |

- If the old protocol admin was compromised, do not wait for the new one: the pauser and the guardians sign these cancels at once, with no time lock, and can start before `accept_admin`. Run them again after it, because the old protocol admin could propose until then.
- The new protocol admin alone can clear a claim approval only with `withdraw_filing`, which withdraws the whole filing. The claim must then be filed again under a new notice reference.
- Finish by reading the chain: no pending operator, destination or `PendingConfigChange` account, no product in draft, and no approved amount on a filed claim. The [governance watch](governance-watch.md) reports the first three for the protocol and reserve 0. It does not list product drafts, unpaid claim approvals or a pending custody account.

## Frozen reserve

The BRS issuer can freeze any BRS account, the reserve's included.

| Instruction | Behaviour with a frozen reserve |
|---|---|
| `refresh` | Emits `ReserveFrozenDetected`; counts the frozen reserve as 0 BRS. |
| `register_guarantee` | Counts it as 0 BRS; refuses with `ReserveFrozen`. |
| `fulfil_deposits`, `fulfil_redeems` | Refuse with `ReserveFrozen`. |
| `clear_fulfil_halt` | Refuses with `ReserveFrozen`. |
| `skim`, `classify_unsolicited`, `book_unsolicited`, `return_unsolicited` | Refuse with `ReserveFrozen` when the source or the destination account of the reserve is frozen. |
| `adjust_cover`, `finalize_cover_adjustment` | Refuse with `ReserveFrozen`. |
| `move_to_custody` | Refuses with `ReserveFrozen`. |
| `pay_claim` | Refuses with `ReserveFrozen`. MUTAV pays the agency by Pix from its own bank and the reserve reimburses the payments account after the freeze lifts. |

The reserve's money is split across separate token accounts, so one freeze does not trap every balance. Owners can still cancel requests and claim from accounts that are not frozen.

## Underwater reserve

The reserve is underwater when NAV per share is below the smallest published unit while shares are outstanding (`net_assets × NAV_SCALE < shares_outstanding`). Both `fulfil_deposits` and `fulfil_redeems` then refuse with `ReserveUnderwater`, so new money never pays for old losses. `cancel_deposit` and `cancel_redeem` stay open. Recovery is a MUTAV backstop ([booking a backstop](#booking-a-backstop)): the protocol admin books MUTAV's money with `book_unsolicited` and receipt kind `BACKSTOP`. No shares are minted and there is no fee take, so the money raises NAV for every holder. Claim payments continue within the caps throughout. Public copy says "reserve below target; MUTAV backstop active".

## Unsolicited money and backstops

Money that arrives outside a booking path does not move NAV. It is held apart in `unsolicited` and then returned or booked ([ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md), spec §5.3b). Unsolicited money is the protocol admin's responsibility.

| Source | First step | Who |
|---|---|---|
| Untracked BRS in `reserve`, `pending_deposits` or `claims` | `skim` moves the surplus over the tracked total into `unsolicited`. Run by a monitor. It also removes tainted BRS before it can draw an issuer freeze on the reserve. | Anyone |
| BRS in the income inbox that is not on an issuer statement | `classify_unsolicited` moves it into `unsolicited`, after the operator has swept the statements. | Protocol admin |
| Foreign classic SPL tokens | `return_unsolicited` with source `Foreign`. Never the settlement mint or the share mint; never a Token-2022 mint. Foreign tokens are never listed in the app. | Protocol admin |
| SOL above the rent-exempt minimum | `return_unsolicited` with source `Lamports`. Never takes an account below its rent-exempt minimum. | Protocol admin |
| Surplus shares in `pending_redemptions` | `return_unsolicited` with source `PendingRedemptionsSurplus`, or burned by the protocol admin. | Protocol admin |

Runbook for BRS in `unsolicited`:

1. Screen the source before any return or booking. **If it came from the external slot's custody account** (the pinned one or a former one), the slot's booked value still counts it: never book it alone. Put `post_external_value(loss = the amount)` before `book_unsolicited` in the same proposal. The loss is a NAV move for the guard, so fills may need `clear_fulfil_halt`. Money that should come back uses `return_from_custody`, which lowers the booked value by itself.
2. If the sender is identified and asks within 30 days, `return_unsolicited` (source `Unsolicited`) sends it to MUTAV's compliance account (`ProtocolConfig.compliance_account`, destination kind 4: the program accepts no other, and changing it waits 48 h with veto; audit #5 R5T-2, design B). `/admin` takes the original transfer's signature, reads the transaction and checks that it brought at least the amount in, at most 30 days ago; it sets `ref_hash = sha256(signature bytes)` (the 64 bytes the base58 signature decodes to). Every signer runs the same check with `verify-proposal --transfer-sig <signature>`, which also recomputes `ref_hash`.
   **Off-chain, from the compliance account:** identify the claimant (who proves the transfer was theirs; an exchange's hot wallet is not the customer), screen them (sanctions, AML), refund to the account they prove, within the 30-day window, and record the refund in mutav-app against the transfer reference (`ref_hash`). The money is held for a third party, not MUTAV revenue: book it so (ask the accountant).
3. Otherwise, after the 30 days, `book_unsolicited` books it into the reserve with receipt kind `UNSOLICITED`, `ref_hash = sha256("mutav:unsolicited:" ‖ base58 signature)` ([reference hashes](#reference-hashes)). It raises NAV, counts in the NAV guard's inflows and mints no shares. It is refused while only the locked minimum shares exist; the money waits in `unsolicited`.
4. Dust below R$10 is booked directly, without waiting. The threshold is a runbook and app value; there is no on-chain field.
5. Surplus shares in `pending_redemptions`: send them to the compliance account's share account (refunded as above) within the 30 days, or burn them (no `to`), which raises NAV for every holder.

A return never leaves from the income inbox or from `reserve`, so issuer income can never be "returned". The program cannot prove where a transfer came from, so it never pays a sender directly: every return goes to the compliance account, and `/admin` and `verify-proposal --transfer-sig` check the transfer that `ref_hash` names as a record. A `Lamports` return takes SOL only from this reserve's config, state or vault authority. A burn of surplus shares needs a `refresh` in the same transaction. The governance watch alerts on an untracked surplus above R$10 in a reserve token account, on any `unsolicited` balance older than 30 days (inflows below R$10 never date it; more than 100 transfers into `unsolicited` push older money out of its scan and are reported as older than the scan), and on every `classify_unsolicited` and `return_unsolicited` since its last run (HIGH): both act at once, outside the config delay, so each one is checked against this runbook.

### Reference hashes

Each receipt kind forms its `ref_hash` from a domain-separated UTF-8 input (a `mutav:<kind>:` prefix, as every app reference in `app/lib/refs.ts`), so one kind's reference can never take another's receipt (`UNSOLICITED` and `BACKSTOP` bookings have their own `"unasked"` seed since audit #5 R5P-7; the prefixes stay as a second guard):

| Use | `ref_hash` |
|---|---|
| `sweep_income` (`ISSUER_STATEMENT`) | `sha256("mutav:income:" ‖ the statement reference)` (the app's `REF.income`) |
| `book_unsolicited` (`UNSOLICITED`) | `sha256("mutav:unsolicited:" ‖ the original transfer's base58 signature)` (`REF.unsolicited`) |
| `book_unsolicited` (`BACKSTOP`) | `sha256("mutav:backstop:" ‖ hex sha256 of the signed decision record file)` (`REF.backstop`) |
| `return_unsolicited` (no receipt) | `sha256(the original transfer's signature bytes)` |

The program checks only that a receipt's reference is new; the forms are a runbook rule, checked by `/admin` for returns and by every signer. A reference formed otherwise can pre-empt a later statement's or transfer's receipt: refuse it.

### Booking a backstop

A backstop is MUTAV's own money booked into the reserve with no shares issued. The business rules (when it may and may not be used, who decides, disclosure) are in the mutav repo, `docs/operation/45-reserve-backstop.md`. The protocol steps:

1. **Written decision.** A signed decision record states the cause, the amount, the evidence (the claims or losses it repairs, by reference) and the paying entity. No record, no booking.
2. **Reference hash.** `ref_hash = sha256("mutav:backstop:" ‖ hex sha256 of the decision record file)` ([reference hashes](#reference-hashes)). The receipt at `["unasked", reserve, ref_hash]` (audit #5 R5P-7) makes the record book once; anyone holding the record can check it.
3. **Screening.** The paying account is screened like any inflow before money moves.
4. **Transfer.** MUTAV sends the BRS to `unsolicited` (or to `reserve`, then anyone runs `skim`).
5. **Proposal.** `/admin` composes `book_unsolicited(amount, ref_hash, BACKSTOP)`; `verify-proposal` shows "MUTAV money, no shares". Squads approves and executes. No fee take; the booking counts as a verified inflow, so the NAV-move guard does not halt fills.
6. **Wind-down.** A backstop is accepted even when only the locked minimum shares remain, so the last claims of a wound-down reserve can be paid; the money accrues to the locked shares. Unsolicited bookings, fees and issuer income stay refused there.
7. **Disclosure.** The booking is public on-chain (`UnsolicitedBooked`, kind `BACKSTOP`, `backstop_total`); the transparency page and agency reports show its amount, date and cause category.

## Adapter emergency

Not built. The emergency actions for an adapter are a design of [ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) (Proposed), and none of its instructions exists in the program.
No adapter slot can be created ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md)).

## External slot: changing the custody account

This applies only to a reserve with an external slot ([ADR 0043](../decisions/0043-external-holdings-slot.md)). The slot is inert until its parameters are set, and the pilot reserve has none.

**Before proposing a new custody account** (`propose_destination`, kind 5), empty the old one. Its token authority sends the settlement asset back with `return_from_custody`, or moves it to the new account. Anyone can activate the change once its 48 h delay has passed. From then on the old account cannot return money: what it sends to the reserve is unsolicited, and it is still counted in the booked value until the loss is posted ([runbook step 1](#unsolicited-money-and-backstops)).

## Veto an unrecognised claim approval

An approval whose payment would not fit the 31-day window pays only from `approved_at` plus the config delay ([ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)). Until then the pauser or a guardian can clear it with `veto_approval`, which is never paused.

1. **Detect.** `verify-proposal` lists every `approve_claim` before members sign ([`scripts/release/verify-proposal.ts:222-226`](../../scripts/release/verify-proposal.ts#L222-L226)); the [governance watch](governance-watch.md) does not flag approvals. The trigger is a member, the pauser or a guardian reading that list (or, after execution, a filing with `approved_amount` set) and finding an approval whose payment would go over `max_claim_per_period` for a claim or an amount they do not recognise.
2. **Veto.** Within the config delay from `approved_at`, a guardian or the pauser sends `veto_approval(agency_key, agency_seq, notice_ref_hash)` with its own key. There is no `/admin` button or script for this veto: build the transaction by hand from the IDL.
3. **Verify.** The `ClaimApprovalVetoed` event names the signer in `by`; the filing stays `FILED` with `approved_amount` and `approved_at` at 0. The protocol admin may approve it again, which restarts the delay.

If the vetoer itself keeps vetoing a genuine approval, pay the landlord bank-first and remove that vetoer ([Rotating a vetoer](#rotating-a-vetoer)); it cannot veto its own removal.

<a id="veto-a-cover-adjustment"></a>

## Veto a cover adjustment

`adjust_cover` only proposes a raise; anyone can finalize it from `ready_at`, which is the proposal time plus the product's `adjust_delay_secs` (at least 24 hours; [ADR 0032](../decisions/0032-yearly-rent-adjustment-raises-cover.md) decision 9). Until then the pauser or any guardian (and the operator) can drop it with `cancel_cover_adjustment`, which is never paused. A correct proposal matches the lease's own readjustment index, reported by the agency. Anything else is vetoed. Several at the full cap at once means the operator key may be compromised.

1. **Detect.** The [governance watch](governance-watch.md) reports each pending adjustment (a `PendingAdjustment` account) as HIGH with the guarantee address, `agency_seq` and agency key, the covers before and after, the step and `ready_at`. It is CRITICAL when more than three were proposed within 24 hours, or more than three at the full cap within 24 hours. The `CoverAdjustmentProposed` event carries the same data.
2. **Decode.** Check the step against the lease index on the operator platform (mutav-app) for that guarantee. If it does not match, or nobody can confirm it before `ready_at`, veto it. If many arrive at once, first run `revoke_operator` (see [Operator compromise](#operator-compromise)): a revoked operator cannot propose more, and its pending proposals stay finalizable until cancelled.
3. **Cancel.** The pauser or a guardian signs:

   ```sh
   bun run cancel-cover-adjustment -- --guarantee <address> [--agency-key <32 hex>] --signer <pauser or guardian> \
     --url <rpc> --confirm-cluster devnet [--out cancel.b64]
   ```

   The command recovers the agency key from the program's agency books (the book whose key derives the guarantee address) and prints it; the watch alert prints it too. `--agency-key` is an optional cross-check against the guarantee address (audit #5 S-R4-1). It reads the protocol, the reserve, the guarantee and its `PendingAdjustment`, refuses when nothing is pending or the signer may not cancel, prints the covers and `ready_at`, and prints an unsigned transaction (base64, fee payer the signer). Sign and send it at once: it carries a recent blockhash, valid for about a minute. In the app, the same transaction is built by the Veto card in `/admin` General, Emergency, for the connected wallet. A guardian that is a Squads vault passes `--multisig <address> [--vault-index 0] --out proposal.json` instead of `--signer`, and its members create and approve the proposal as usual; the multisig's time lock must end before `ready_at`.
4. **Verify.** The guarantee's `PendingAdjustment` account is closed (its rent back to the payer) and the next watch run no longer lists it. The `CoverAdjustmentCancelled` event names the signer in `by`. Repeat for each pending guarantee.

## Upgrade rollback

The fast response to a bad upgrade is `pause`. The slow response is a time-locked upgrade back to the previous verified build, whose artefact and hash are kept in the release notes. Before a rollback, cancel every pending cover adjustment or let it finalize. When the target build has narrower bounds for the cover-adjustment settings, its first `set_reserve_config` must write both back into those bounds. See [specification §14.6](../spec.md#146-rollback).

A rollback only works between builds that share an account layout. The current program's accounts cannot be read by the v1 devnet program or the reverse, so a rollback of the current program to it would need a migration.

## Sources

- [Specification §5.1 Protocol, reserves, products and roles](../spec.md#51-protocol-reserves-products-and-roles), [§6 Under-coverage mode](../spec.md#6-under-coverage-mode), [§7 Price safety](../spec.md#7-price-safety), [§14.6 Rollback](../spec.md#146-rollback)
- Code: [`programs/mutav/src/instructions/admin/`](../../programs/mutav/src/instructions/admin/), [`programs/mutav/src/instructions/public/`](../../programs/mutav/src/instructions/public/), [`programs/mutav/src/token_guard.rs`](../../programs/mutav/src/token_guard.rs)
- Tests: [`tests/tests/roles_pause.rs`](../../tests/tests/roles_pause.rs), [`tests/tests/freeze.rs`](../../tests/tests/freeze.rs), [`tests/tests/under_coverage.rs`](../../tests/tests/under_coverage.rs)
