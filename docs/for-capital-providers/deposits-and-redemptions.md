# Deposits and redemptions

This page explains how capital enters and leaves a MUTAV reserve: the two queues, how they are filled, the owner's rights to cancel and collect, and what can delay an exit. It is for capital providers.

During the pilot the reserve is not open to public investment.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Capital enters and leaves the reserve through two asynchronous, first-in first-out (FIFO) queues. A capital provider makes a request; the protocol admin fills the queue in order at the NAV (net asset value per share) of the fill; the provider then collects shares or BRS. Nobody, MUTAV included, can move capital in or out any other way.

## The two queues at a glance

Instruction names, arguments and refusals on this page were checked against `main` at `c02bc72`.

| | Deposit | Redemption |
|---|---|---|
| Request | `request_deposit(assets, min_shares_out, eligibility)` | `request_redeem(shares, min_assets_out, eligibility)` |
| What is escrowed | BRS in `pending_deposits` | Shares in `pending_redemptions` |
| Who fills | Protocol admin, `fulfil_deposits(count, nav_bounds)` | Protocol admin, `fulfil_redeems(count, max_assets, nav_bounds)` |
| Price | NAV at the fill | NAV at the fill |
| Size of a fill | Whole request | Whole request |
| Collect | `claim_shares()` | `claim_assets()` |
| Cancel before a fill | `cancel_deposit()`: the owner collects; the protocol admin parks | `cancel_redeem()`: the owner collects; the protocol admin parks |
| Entry check | Allowlist proof (`Eligibility::Merkle { proof }`) | Checked only when the debited share account is empty, so holders skip it |

Each request is its own account, at an address derived from `["deposit", reserve_config, seq]` or `["redeem", reserve_config, seq]`, where `reserve_config` is the address of the reserve's `ReserveConfig` account. The `seq` comes from a counter in `VaultState` and is never reused. Two requests sent at the same moment can race for the same `seq`; the client retries with the next one.

## Deposit flow

```mermaid
sequenceDiagram
    participant P as Capital provider
    participant Prog as mutav program
    participant A as Protocol admin (Squads)
    P->>Prog: request_deposit(assets, min_shares_out, eligibility)
    Note over Prog: BRS escrowed in pending_deposits<br/>Not counted in NAV
    A->>Prog: fulfil_deposits(count, nav_bounds)
    Note over Prog: FIFO from deposit_head<br/>shares_out = shares_for(assets) at live NAV<br/>BRS moves to reserve
    P->>Prog: claim_shares()
    Note over Prog: Shares minted to the provider<br/>Request closed, rent returned
```

1. **Request.** The provider sends BRS from its own token account. The program checks that the protocol is not paused, that deposits are not stopped on this reserve (`DepositsStopped`), that the Merkle proof is valid, and that the size is within `min_request` and `max_request`. `min_shares_out` is the provider's own price limit. The BRS waits in `pending_deposits`. It does not count in the reserve's assets or NAV.
2. **Fill.** The protocol admin fills 1 to 8 requests per call (`count`), in strict FIFO order from `deposit_head`. Each fill mints shares at the live NAV and emits `DepositFilled`; a head that moves past closed requests with no fill emits an event too. A fill is refused when:
   - the protocol is paused, deposits are stopped on this reserve, or fills are halted (`FulfilHalted`). The NAV-move guard also runs inside the fill, once at the start of the batch, with the same rule as `refresh`. An inline trip refuses the fill but does not latch the halt; the next `refresh`, which anyone can send, records it;
   - the live NAV falls outside the `nav_bounds` the protocol admin's proposal fixed (`NavOutOfBounds`);
   - a reserve token account is frozen (`ReserveFrozen`);
   - the fill would take total assets above `max_tvl` (`TvlCapExceeded`);
   - the reserve has an external slot and a change that can raise its value is pending, or part of its booked value does not count ([Known limitations](../security/known-limitations.md#limits-of-the-build)); the pilot reserve has no slot;
   - the reserve is underwater: NAV per share is below the smallest published unit (`ReserveUnderwater`).

   A request that would mint 0 shares, or would miss its `min_shares_out`, stops the batch there and stays pending; a batch that fills nothing fails (`RequestTooSmall` or `PriceLimitNotMet`). A batch that fills at least one request re-anchors the NAV-move guard: its baseline becomes the NAV after the fill (see [Share value](share-value.md#the-nav-move-guard)).
3. **Claim.** The provider calls `claim_shares` at any time after the fill. Shares from a filled but unclaimed deposit already count in `shares_outstanding`, so they share in every later NAV change.

Deposit fills are allowed while the reserve is below its coverage target. New capital is how the reserve recapitalises, and the new depositor buys at a NAV that already reflects the loss.

## Redemption flow

```mermaid
stateDiagram-v2
    [*] --> PENDING: request_redeem
    PENDING --> FILLED: fulfil_redeems (whole fill)
    PENDING --> [*]: cancel_redeem (owner, shares returned, closes)
    PENDING --> CANCELLED: cancel_redeem (protocol admin parks)
    FILLED --> [*]: claim_assets (closes)
    CANCELLED --> [*]: cancel_redeem (owner, shares returned, closes)
```

1. **Request.** The provider escrows shares from its own share token account; delegates are never used. The size is checked in BRS at the current NAV, `value = assets_for(shares)`: 0 is refused, above `max_request` is refused, and from `min_request` up is a normal request. Below `min_request` only an exit of the balance is allowed (see [Exit rights](#exit-rights)). `min_assets_out` is the provider's own price limit.
2. **Fill.** The protocol admin fills up to 8 requests in strict FIFO order from `redeem_head`. Before every fill the program recomputes a budget:

   ```text
   budget = min(max_assets − assets_paid_in_this_call, free_capital, liquid_budget)
   ```

   - `free_capital` is the stable assets above what the guarantees require (`coverage_required`). Redemptions are paid only from this surplus.
   - `liquid_budget` is liquid BRS above the open claim provisions, so an exit never spends BRS a filed claim needs.
   - `max_assets` lets the protocol admin fill less than the budget. It can never change the order.

   While an external slot holds value, the BRS left after each fill must also be at or above the [settlement floor](../reserve-framework/assets-and-income.md#settlement-floor). A request that would leave less waits.

   Each fill burns the escrowed shares and moves `assets_for(shares)` BRS into the `claims` escrow account. A fill is refused when the protocol is paused, or the reserve is below its coverage target (`UnderCovered`), underwater (`ReserveUnderwater`), halted by the NAV-move guard (evaluated inside the fill, without latching, as for deposits), outside `nav_bounds`, or frozen. A head that would miss its `min_assets_out` stops the batch. A call that fills nothing fails, so an empty batch is never recorded as a success. A successful batch re-anchors the NAV-move guard, as for deposits. Shares outstanding never reach 0: the reserve's locked minimum shares can never redeem (see [Share value](share-value.md#locked-minimum-shares)).
3. **Claim.** The provider calls `claim_assets` to move the BRS from `claims` to its own BRS account.

### Whole fills

The program fills whole requests only. If the head request is larger than the budget, or would leave less than the settlement floor, the batch stops there and later requests wait. The maximum request size bounds how large a head can be.

Partial fills at the head ([ADR 0010](../decisions/0010-partial-fills-at-queue-head.md)) are not built. See [Known limitations](../security/known-limitations.md#deferred-features).

### A head worth nothing

A head worth 0 BRS at the fill is never filled: no fill pays nothing or burns shares for nothing. `fulfil_redeems` stops the batch with the head untouched (`RequestTooSmall` when nothing was filled). The owner cancels it with `cancel_redeem` and the shares go back to it, or the protocol admin parks it; either way the queue moves on. The sub-minimum floor below keeps such heads rare ([ADR 0029](../decisions/0029-claims-and-capital-rules-in-the-program.md)).

## NAV bounds on every fill

Fills are signed by the protocol admin's multisig and run after its time lock. The NAV can change between the proposal and the execution. So each `fulfil_deposits` and `fulfil_redeems` call carries `nav_bounds: NavBounds { min, max }`, fixed when the proposal is composed (`min > max` is `InvalidParameter`). If the live NAV at execution is outside that range, the fill is refused with `NavOutOfBounds`. `clear_fulfil_halt` takes the same bounds. Every fill therefore happens at a price the signers saw and approved.

## Cancel and claim rights

These owner actions never depend on the protocol admin, and a pause does not stop them. The protocol admin can also remove a pending request from the queue: it **parks** it ([ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)), nothing moves, and the escrow stays yours to collect with the same cancel.

| Action | When | Effect |
|---|---|---|
| `cancel_deposit` | Request pending, or parked by the protocol admin | BRS returned to the owner; request closed. The protocol admin's cancel only parks a pending request |
| `claim_shares` | Deposit filled | Shares minted to the owner; request closed |
| `cancel_redeem` | Request pending, or parked by the protocol admin | Shares returned to the owner; request closed. The protocol admin's cancel only parks a pending request |
| `claim_assets` | Redemption filled | BRS paid from `claims` to the owner |

- The owner's `cancel_deposit` and `cancel_redeem`, `claim_shares` and `claim_assets` create the owner's associated token account if it does not exist. The caller pays its rent. The protocol admin's cancel creates nothing.
- Closed requests return their rent to the owner.
- A cancelled request leaves a gap in the queue. The permissionless `advance_queue_head(queue, max)` crank skips closed and parked requests in one queue per call. It moves no money.

## Exit rights

Entry is gated; exit is open ([ADR 0023](../decisions/0023-capital-flows-and-exit-rights.md)).

| Situation | Rule |
|---|---|
| Holder removed from the allowlist | `request_redeem` checks eligibility only when the share token account it debits is empty, which a redemption could not use anyway. A holder can always ask to exit. |
| Pending deposit from a removed or unreachable wallet | The protocol admin signs `cancel_deposit` for that request, which parks it ([ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)): nothing moves, `DepositParked` names the signer (`by`), and the deposit queue moves on. The BRS stays in escrow, owed to the owner, who collects it with its own `cancel_deposit` into its BRS associated token account. Nothing the owner does to its own token account (frozen, reassigned, memo-required) can stop the park. |
| Balance below `min_request` | Only an exit of the balance. The request must debit the owner's canonical share account (its associated token account), leave a remainder there worth less than `min_request`, and be worth at least `max(1, min_request / 10)` (R$100 at the R$1,000 minimum). A share sent into the account cannot block the exit, and a balance cannot be split across accounts into sub-minimum requests. Deposits keep the minimum. |
| Balance below the floor (`min_request / 10`) | It waits. It stays transferable and is valued in NAV, and can be redeemed once it grows or is combined. |
| Head worth 0 at the fill | Not filled. The owner cancels it and gets the shares back, or the protocol admin parks it and the owner collects it afterwards. |
| Protocol paused | The pause is one flag for every reserve. New requests and fills wait. Cancels and collection stay open, so escrowed money is never trapped. |
| Deposits stopped on one reserve | The protocol admin can stop deposit requests and deposit fills on a single reserve (`disabled_ops`). Redemptions, cancels and collection are not affected. |
| Reserve still in its sandbox | A new reserve takes no new guarantees until it is promoted. Capital requests and fills run under its starting caps. |
| Reserve below its coverage target | Redemption fills stop until capital comes in or guarantees run off. Requests can still be made and cancelled. |
| Reserve underwater | Deposit and redemption fills stop until MUTAV recapitalizes the reserve. Cancels stay open. |

The app's `/capital` page has a "Redeem all" button for the exit-of-balance case.

### What can delay an exit

An exit is a request, not an instant withdrawal. A filled redemption needs surplus over what the guarantees require. An exit waits when:

- there is not enough free capital or liquid BRS for the head request;
- the reserve is below its coverage target, or underwater;
- the head is worth 0 BRS and waits for a cancel;
- fills are halted by the NAV-move guard until the protocol admin clears it;
- the protocol is paused;
- a reserve token account is frozen by the BRS issuer;
- the protocol admin's multisig has not yet filled the queue.

Two features that would shorten these waits are **not built**: partial fills at the head, and the exit fallback ([ADR 0025](../decisions/0025-exit-fallback-cooldown-exit.md)), under which anyone could fill a head redemption that has waited longer than a maximum time. The exit fallback's parameter, `max_queue_wait_secs`, exists and is 0, which means off. The claim-notice gate, which would hold fills while a known missed rent is not yet filed, is not built either. All three are listed in [Known limitations](../security/known-limitations.md#deferred-features).

## Pause scope for capital

The pause is one protocol-wide flag on `ProtocolConfig`. It applies to every reserve at once.

| Stopped by a pause | Always open |
|---|---|
| `request_deposit`, `request_redeem` (including a removed holder's), `fulfil_deposits`, `fulfil_redeems`. Also new guarantees and cover increases | `cancel_deposit`, `cancel_redeem`, `claim_shares`, `claim_assets`, `refresh`, `advance_queue_head`, and every claim and role instruction |

The pauser and up to three guardians can pause with no time lock; the protocol admin can also pause, through its multisig's time lock. Only the protocol admin unpauses.

A single reserve's deposits can also be stopped without a pause (`disabled_ops`, the deposit bit). That stop does not touch redemptions.

## Sources

- [Specification](../spec.md): [3.8 Request accounts](../spec.md#38-depositrequest-and-redeemrequest), [5.5 Capital](../spec.md#55-investor-capital-async), [5.8 Public instructions](../spec.md#58-public), [6 Under-coverage mode](../spec.md#6-under-coverage-mode)
- Program: [`instructions/capital/`](../../programs/mutav/src/instructions/capital/), [`state/request.rs`](../../programs/mutav/src/state/request.rs), [`instructions/admin/pause.rs`](../../programs/mutav/src/instructions/admin/pause.rs)
- [ADR 0023](../decisions/0023-capital-flows-and-exit-rights.md) (capital flows and exit rights), [ADR 0029](../decisions/0029-claims-and-capital-rules-in-the-program.md) (the exit size rule, a head worth 0), [ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md) (a cancel by the protocol admin parks the request)
