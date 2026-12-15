# Incident response

This page describes the tools the program gives MUTAV in an incident and the runbooks that use them. The aim is that no money gets stuck and that claims keep being paid. Instructions marked *later* are decided but not in the devnet binary.

## Pause

`pause` is the emergency stop. The pauser or any guardian can call it with no time lock; the admin can also call it, through its multisig's time lock. Only the admin unpauses, through the admin multisig's time lock.

| Stopped by pause | Always open |
|---|---|
| `request_deposit`, `request_redeem` (including holders who left the allowlist) | Every claim instruction: `file_claim`, `approve_claim`, `pay_claim`, `settle_payout` (and, *later*, `amend_claim`, `refile_claim`) |
| `fulfil_deposits`, `fulfil_redeems` | `close_guarantee` (and, *later*, `reinstate_guarantee`) |
| `register_guarantee` | `contribute_fees`, `sweep_income` |
| | `cancel_deposit` and `cancel_redeem` (the owner collects; the admin parks, [ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)), `claim_shares`, `claim_assets` |
| | `skim`, `classify_unsolicited`, `book_unsolicited` (both kinds, backstop included), `return_unsolicited` (every source) |
| | `refresh`, `advance_queue_head` |
| | Admin configuration, `propose_role` / `accept_role`, `propose_admin` / `accept_admin`, `cancel_pending`, `set_guardians`, `revoke_operator`, `revoke_pauser`, `clear_fulfil_halt` |

Pause never traps holders' money and never blocks a claim. After the first adapter upgrade, the same keys that can pause also have the risk-reducing adapter actions described in [Adapter emergency](#adapter-emergency).

### Deposit stop for one reserve

`disabled_ops` bit 0 (`DISABLED_OP_DEPOSITS`, audit #5 AV-P2-3) stops deposits on one reserve without pausing the protocol: `request_deposit` and `fulfil_deposits` refuse (`DepositsStopped`); cancels, claims of filled requests, redemptions and every claim instruction keep running. The protocol admin sets it with `set_reserve_config` (a tightening, so immediate); clearing it is a loosening and waits the config delay with veto. Bit 1 (a redemption stop) is refused until one is designed.

### NAV halt

The NAV-move guard is a second, narrower stop. It runs in `refresh` and inline in both fill instructions. When NAV per share (net of booked inflows) moves more than `max_nav_move_bps` from the baseline, both fills refuse with `FulfilHalted`. The inline check runs at batch start and does not latch; `refresh` (anyone) latches `fulfil_halted`, and then both queues refuse fills until it is cleared. The halt is sticky. Only the admin's `clear_fulfil_halt(nav_bounds)` clears it and resets the baseline to the current NAV, which must lie within `nav_bounds`; it refuses while the reserve is frozen. On devnet `max_nav_move_bps` is 10,000, so the guard rarely trips there.

Each fill also carries `nav_bounds (min, max)` chosen by the admin when the proposal is composed. A fill outside them is refused with `NavOutOfBounds`.

```mermaid
stateDiagram-v2
    [*] --> Normal
    Normal --> Paused: pause (pauser, guardian, admin)
    Paused --> Normal: unpause (admin, time-locked)
    Normal --> Halted: NAV-move guard trips
    Halted --> Normal: clear_fulfil_halt (admin, time-locked)
    note right of Paused: capital flows and new guarantees stop; claims continue
    note right of Halted: queue fills stop; everything else continues
```

## Operator compromise

Only the operator knows the contracts, so every registry action is an operator action and is meant to be reversible by another operator action (fully so once the Wave 2 claim instructions and `reinstate_guarantee` ship). The admin's role stays financial: it does not roll back the registry. There is no admin rollback instruction and no time-window argument.

| Step | Who | Action |
|---|---|---|
| 1. Freeze | Pauser (or admin) | `revoke_operator` at once. Operator instructions fail from the next slot, and the pending operator key is cleared (the pending pauser key is not). `pause` as well if capital flows or new guarantees must stop. If the pauser key is suspect, remove it first ([Pauser compromise](#pauser-compromise)): a rogue pauser can revoke every new operator. |
| 2. Appoint | Admin, then the new key | `propose_operator(key)`; the new key signs `accept_operator` after the config delay and within the 72 hours that follow (ADR 0040). Only the admin or a guardian can cancel it during the delay. If the pauser key is also suspect, propose the operator only after the pauser's removal has taken effect. |
| 3. Reconcile | New operator | Compare the MUTAV platform's contract registry and audit trail (kept where the operator key cannot write) with on-chain events and `refs_hash` values since the compromise. |
| 4. Correct | New operator | Use ordinary operator actions. Fake registrations: `close_guarantee(VOID)`. Until Wave 2 ships, a fake filing stays provisioned and is never paid. *Later:* wrongful closes, `reinstate_guarantee` within `max_reinstate_age`; fake filings, `amend_claim(0)`, which sets the filing to `WITHDRAWN`; wrong amounts, `amend_claim`; a withdrawn notice that turns out to be real, `refile_claim`, which starts it from scratch with no approval. |
| 5. Accept the bounded loss | MUTAV | Claim payments made with the compromised key are irreversible. They are bounded by the claim caps and landed in MUTAV's own payments account. |
| 6. Resume fills | Admin | The admin signs no redemption fill until reconciliation is done. |

```mermaid
flowchart LR
    D["Detect<br/>(operator-activity feed)"] --> F["Freeze<br/>revoke_operator, pause"]
    F --> A["Appoint<br/>propose_operator / accept_operator"]
    A --> R["Reconcile<br/>registry vs on-chain events"]
    R --> C["Correct<br/>close VOID; later reinstate,<br/>amend (0 withdraws)"]
    C --> S["Resume<br/>unpause, fills"]
```

**Detection.** The app shows an operator-activity feed: registrations, closes, filings and payments in the last 24 hours. A monitor also alerts when the owner of the payments account changes.

**Fills stay with the admin.** Queue fills are admin actions with admin-set `nav_bounds` and an inline NAV-move guard, and the admin signs no fill until reconciliation is done. Registry changes made with the operator key therefore cannot move value through the queues.

## Pauser compromise

The pauser can revoke the operator, which pauses operator actions, claim payments included, until the pauser is removed and a new operator accepts. If the pauser key is ever lost to someone else, recovery follows the same path. Order matters: `revoke_operator` also clears a pending operator, so an operator proposed while the rogue pauser is still set gets revoked again.

1. Remove the pauser first: `propose_config_change` with a lone `RevokePauser` param, applied after the config delay (audit #5 NEW-P2-1). `revoke_pauser` only clears a pending pauser, and `propose_role(PAUSER, key)` is refused while a pauser is set (`LooseningNeedsDelay`).
2. Then appoint the operator: `propose_operator(key)`, and the new key signs `accept_operator` after one more config delay (ADR 0040). The outage lasts about 2 x the config delay plus the Squads time locks.
3. Propose a new pauser with `propose_role(PAUSER, key)` once the seat is empty.

A doubtful pauser cannot veto its own removal. Appoint another guardian before step 1 if the removal would leave fewer than two vetoers besides the admin ([Rotating a vetoer](#rotating-a-vetoer)). Bank-first payment covers the gap: MUTAV pays the agency by Pix from its own bank account, and the reserve reimburses the payments account once `pay_claim` runs again.

### Rogue pauser revoking operators

A pauser that calls `revoke_operator` on every new operator stops on-chain claim payments; it cannot be outrun, only removed (PD-AV-5, accepted by the founder on 2026-12-15).

1. Rotate the pauser through the protocol admin: the steps above, in that order. Do not propose an operator while the pauser is set; it would be revoked again.
2. Pay bank-first meanwhile: MUTAV pays each landlord's claim by Pix from its own bank account, and the reserve reimburses the payments account once `pay_claim` runs again.
3. Expect at least 2 × the config delay (96 h at the 48 h default) plus the Squads time locks. If a guardian cancels the `RevokePauser` proposal as well, treat it as a pauser-plus-guardian compromise: only a program upgrade ends it ([Known limitations](known-limitations.md)).

### Rotating a vetoer

Appoint the replacement before proposing any removal (audit #5 NEW-P2-1). Filling an empty guardian slot (`set_guardians`) is instant; removing or replacing a vetoer waits the config delay, and the removed key may not veto it. Keep at least two vetoers besides the admin (pauser and guardians) at every step: with one left, a compromised admin could fill the vacated seat with its own key and remove the last honest vetoer after one delay. `verify-proposal` fails a removal that leaves fewer than two, and the governance watch rates it CRITICAL.

## Admin key compromise

A single member key cannot act alone: the admin multisig needs the threshold and runs every action through the time lock, during which members can reject or cancel and the pauser can pause. To rotate a member, run a Squads proposal while both keys are live. To move `VaultConfig.admin` to a new multisig, use `propose_admin` then `accept_admin`.

## Frozen reserve

The BRS issuer can freeze any BRS account, the reserve's included.

| Instruction | Behaviour with a frozen reserve |
|---|---|
| `refresh` | Emits `ReserveFrozenDetected`; counts the frozen reserve as 0 BRS. |
| `register_guarantee` | Counts it as 0 BRS; refuses with `ReserveFrozen`. |
| `fulfil_deposits`, `fulfil_redeems` | Refuse with `ReserveFrozen`. |
| `clear_fulfil_halt` | Refuses with `ReserveFrozen`. |
| `skim`, `classify_unsolicited`, `book_unsolicited`, `return_unsolicited` | Refuse with `ReserveFrozen` when the source or the destination account of the reserve is frozen. |
| `pay_claim` | Cannot transfer. MUTAV pays the agency by Pix from its own bank and the reserve reimburses the payments account after the freeze lifts. |

The reserve's money is split across separate token accounts, so one freeze does not trap every balance. Owners can still cancel requests and claim from accounts that are not frozen.

## Underwater reserve

The reserve is underwater when NAV per share is below the smallest published unit while shares are outstanding (`net_assets × NAV_SCALE < shares_outstanding`). Both `fulfil_deposits` and `fulfil_redeems` then refuse with `ReserveUnderwater`, so new money never pays for old losses. An empty reserve (no shares) is not underwater. `cancel_deposit` and `cancel_redeem` stay open. Recovery is a MUTAV backstop ([booking a backstop](#booking-a-backstop)): the protocol admin books MUTAV's money with `book_unsolicited` and receipt kind `BACKSTOP`. No shares are minted and there is no fee take, so the money raises NAV for every holder. Claim payments continue within the caps throughout. Public copy says "reserve below target; MUTAV backstop active".

## Unsolicited money and backstops

Money that arrives outside a booking path does not move NAV. It is held apart in `unsolicited` and then returned or booked ([ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md), spec §5.3b; built in the layout pass, 2026-12). Unsolicited money is the reserve admin's responsibility.

| Source | First step | Who |
|---|---|---|
| Untracked BRS in `reserve`, `pending_deposits` or `claims` | `skim` moves the surplus over the tracked total into `unsolicited`. Run by a monitor. It also removes tainted BRS before it can draw an issuer freeze on the reserve. | Anyone |
| BRS in the income inbox that is not on an issuer statement | `classify_unsolicited` moves it into `unsolicited`, after the operator has swept the statements. | Admin |
| Foreign classic SPL tokens | `return_unsolicited` with source `Foreign`. Never the BRS, share or any adapter mint; never a Token-2022 mint. Foreign tokens are never listed in the app. | Admin |
| SOL above the rent-exempt minimum | `return_unsolicited` with source `Lamports`. Never takes an account below its rent-exempt minimum. | Admin |
| Surplus shares in `pending_redemptions` | `return_unsolicited` with source `PendingRedemptionsSurplus`, or burned by the admin. | Admin |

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
| `book_unsolicited` (`BACKSTOP`) | `sha256("mutav:backstop:" ‖ hex sha256 of the founders' signed decision record file)` (`REF.backstop`) |
| `return_unsolicited` (no receipt) | `sha256(the original transfer's signature bytes)` |

The program checks only that a receipt's reference is new; the forms are a runbook rule, checked by `/admin` for returns and by every signer. A reference formed otherwise can pre-empt a later statement's or transfer's receipt: refuse it.

### Booking a backstop

A backstop is MUTAV's own money booked into the reserve with no shares issued. The business rules (when it may and may not be used, who decides, disclosure) are in the mutav repo, `docs/operation/45-reserve-backstop.md`. The protocol steps:

1. **Written decision.** Both founders, the multisig signers, sign a decision record stating the cause, the amount, the evidence (the claims or losses it repairs, by reference) and the paying entity. No record, no booking.
2. **Reference hash.** `ref_hash = sha256("mutav:backstop:" ‖ hex sha256 of the decision record file)` ([reference hashes](#reference-hashes)). The receipt at `["unasked", reserve, ref_hash]` (audit #5 R5P-7) makes the record book once; anyone holding the record can check it.
3. **Screening.** The paying account is screened like any inflow before money moves.
4. **Transfer.** MUTAV sends the BRS to `unsolicited` (or to `reserve`, then anyone runs `skim`).
5. **Proposal.** `/admin` composes `book_unsolicited(amount, ref_hash, BACKSTOP)`; `verify-proposal` shows "MUTAV money, no shares". Squads approves and executes. No fee take; the booking counts as a verified inflow, so the NAV-move guard does not halt fills.
6. **Wind-down.** A backstop is accepted even when only the locked minimum shares remain, so the last claims of a wound-down reserve can be paid; the money accrues to the locked shares. Unsolicited bookings, fees and issuer income stay refused there.
7. **Disclosure.** The booking is public on-chain (`UnsolicitedBooked`, kind `BACKSTOP`, `backstop_total`); the transparency page and agency reports show its amount, date and cause category.

## Adapter emergency

The pilot reserve holds BRS only, so this path ships with the first adapter upgrade ([ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md), decision 8, decided). Guardians, the pauser and the admin may act at once, and each action can only reduce risk:

| Action | Effect |
|---|---|
| `disable_adapter` | No new allocations into the adapter; `deallocate` stays open. |
| `impair_adapter(haircut_bps)` | Raises the adapter's valuation haircut. A lower value is refused. NAV, coverage and fills use the impaired value from the next call. |
| `pause` | As above. |
| `emergency_deallocate(adapter, units, min_out)` | Impaired adapters only. Proceeds land only in `reserve`. The price is bounded by `min_out` and by `max_emergency_discount_bps` from the bounded price. |

Undoing any of these (re-enabling, lowering a haircut, raising a limit) goes through the admin time lock. Claims keep paying from BRS throughout.

## Veto an unrecognised claim approval

An approval whose payment would not fit the 31-day window pays only from `approved_at` plus the config delay ([ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)). Until then the pauser or a guardian can clear it with `veto_approval`, which is never paused.

1. **Detect.** `verify-proposal` lists every `approve_claim` before members sign ([`scripts/release/verify-proposal.ts:222-226`](../../scripts/release/verify-proposal.ts#L222-L226)); the [governance watch](governance-watch.md) does not yet flag approvals. The trigger is a member, the pauser or a guardian reading that list (or, after execution, a filing with `approved_amount` set) and finding an approval whose payment would go over `max_claim_per_period` for a claim or an amount the founders do not recognise.
2. **Veto.** Within the config delay from `approved_at`, a guardian or the pauser sends `veto_approval(agency_key, agency_seq, notice_ref_hash)` with its own key. **The tooling does not exist yet:** there is no `/admin` button or script for it; build the transaction by hand from the IDL until the follow-up (an `/admin` Veto card or a `veto-approval` script, like `cancel-cover-adjustment`) lands.
3. **Verify.** The `ClaimApprovalVetoed` event names the signer in `by`; the filing stays `FILED` with `approved_amount` and `approved_at` at 0. The protocol admin may approve it again, which restarts the delay.

If the vetoer itself keeps vetoing a genuine approval, pay the landlord bank-first and remove that vetoer ([Rotating a vetoer](#rotating-a-vetoer)); it cannot veto its own removal.

<a id="veto-a-cover-adjustment"></a>

## Veto a cover adjustment

`adjust_cover` only proposes a raise; anyone can finalize it from `ready_at`, 48 hours after the proposal ([ADR 0032](../decisions/0032-yearly-rent-adjustment-raises-cover.md) decision 9). Until then the pauser or any guardian (and the operator) can drop it with `cancel_cover_adjustment`, which is never paused. A correct proposal matches the lease's own readjustment index, reported by the agency. Anything else is vetoed. Several at the full cap at once means the operator key may be compromised.

1. **Detect.** The [governance watch](governance-watch.md) reports each pending adjustment (a `PendingAdjustment` account) as HIGH with the guarantee address, `agency_seq` and agency key, the covers before and after, the step and `ready_at`. It is CRITICAL when more than three were proposed within 24 hours, or more than three at the full cap within 24 hours. The `CoverAdjustmentProposed` event carries the same data.
2. **Decode.** Check the step against the lease index on the operator platform (mutav-app) for that guarantee. If it does not match, or nobody can confirm it before `ready_at`, veto it. If many arrive at once, first run `revoke_operator` (see [Operator compromise](#operator-compromise)): a revoked operator cannot propose more, and its pending proposals stay finalizable until cancelled.
3. **Cancel.** From the pauser's or a guardian's machine, with its Ledger:

   ```sh
   bun run cancel-cover-adjustment -- --guarantee <address> [--agency-key <32 hex>] --signer <pauser or guardian> \
     --url <rpc> --confirm-cluster devnet [--out cancel.b64]
   ```

   The command recovers the agency key from the program's agency books (the book whose key derives the guarantee address) and prints it; the watch alert prints it too. `--agency-key` is an optional cross-check against the guarantee address (audit #5 S-R4-1). It reads the protocol, the reserve, the guarantee and its `PendingAdjustment`, refuses when nothing is pending or the signer may not cancel, prints the covers and `ready_at`, and prints an unsigned transaction (base64, fee payer the signer). Sign and send it at once: it carries a recent blockhash, valid for about a minute. In the app, the same transaction is built by the Veto card in `/admin` General, Emergency, for the connected wallet. A guardian that is a Squads vault passes `--multisig <address> [--vault-index 0] --out proposal.json` instead of `--signer`, and its members create and approve the proposal as usual; the multisig's time lock must end before `ready_at`.
4. **Verify.** The guarantee's `PendingAdjustment` account is closed (its rent back to the payer) and the next watch run no longer lists it. The `CoverAdjustmentCancelled` event names the signer in `by`. Repeat for each pending guarantee.

## Upgrade rollback

The fast response to a bad upgrade is `pause`. The slow response is a time-locked upgrade back to the previous verified build, whose artefact and hash are kept in the release notes. Before a rollback that crosses the cover adjustment instructions, cancel every pending adjustment (an older binary leaves `pending_*` set on guarantees it closes); when the target binary has narrower bounds for fields 113 and 114, its first `set_config` resets both into those bounds. See [specification §14.6](../spec.md#146-rollback).

## Sources

- [Specification §5.1 Protocol, reserves, products and roles](../spec.md#51-protocol-reserves-products-and-roles), [§6 Under-coverage mode](../spec.md#6-under-coverage-mode), [§7 Price safety](../spec.md#7-price-safety), [§14.6 Rollback](../spec.md#146-rollback)
- Technical reference §5.5, §7.4 and §9, devnet release design (branch `docs/protocol-reference`, PR #32)
- Code: [`programs/mutav/src/instructions/admin/`](../../programs/mutav/src/instructions/admin/), [`programs/mutav/src/instructions/public/`](../../programs/mutav/src/instructions/public/), [`programs/mutav/src/token_guard.rs`](../../programs/mutav/src/token_guard.rs)
- Tests: [`tests/tests/roles_pause.rs`](../../tests/tests/roles_pause.rs), [`tests/tests/freeze.rs`](../../tests/tests/freeze.rs), [`tests/tests/under_coverage.rs`](../../tests/tests/under_coverage.rs)

## Decisions

- [ADR 0008: One capital flow for everyone; pause never blocks claims](../decisions/0008-uniform-capital-flow-and-pause-scope.md)
- [ADR 0015: Admin clear for the NAV-move halt](../decisions/0015-admin-clear-fulfil-halt.md)
- [ADR 0016: Coverage ratio below 1.0](../decisions/0016-coverage-ratio-below-one.md)
- [ADR 0017: BRS income intake](../decisions/0017-brs-income-intake.md)
- [ADR 0020: Operator/admin separation and operator-compromise recovery](../decisions/0020-operator-admin-separation-and-recovery.md)
- [ADR 0021: Claims: approval, amendment and exact payment](../decisions/0021-claims-approval-amendment-exact-payment.md)
- [ADR 0022: Coverage: stress buffer and underwater reserve](../decisions/0022-coverage-stress-buffer-underwater-reserve.md) (amends 0016)
- [ADR 0023: Capital flows and exit rights](../decisions/0023-capital-flows-and-exit-rights.md)
- [ADR 0024: Unsolicited money and backstop contributions](../decisions/0024-unsolicited-money-and-backstop.md)
- [ADR 0027: Multi-asset adapters, liquidity floor and rebalancing](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) (Proposed; the emergency path is decided)
