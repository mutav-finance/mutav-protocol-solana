# State machines

This page lists every lifecycle the program enforces, as states and transitions. It is for auditors and integrators who need to know which instruction moves which record, and who may send it. It is the one home of lifecycles as state machines.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`: status constants in [`constants.rs`](../../programs/mutav/src/constants.rs), transitions in the handlers under [`instructions/`](../../programs/mutav/src/instructions/).

How to read it:

- A status is a `u8` constant. An account with a status the program does not know is refused with `UnsupportedVersion`.
- "Protocol admin" is the key in `ProtocolConfig.admin`. "Operator" is the key in `ReserveConfig.operator`. "Anyone" means the instruction checks no signer.
- A **vetoer** is the pauser or one of up to 3 guardians.
- This page gives the transitions. The full rule list of each instruction is in the [program reference](../technical-resources/program-reference.md). The plain-words versions are [Guarantee lifecycle](../for-agencies/guarantee-lifecycle.md) and [Claims](../for-agencies/claims.md).

## Guarantee

One `Guarantee` account per lease, at `["guarantee", reserve_config, agency_key, agency_seq]`. It carries up to 4 legs of cover, defined by its product. The rule is [spec section 3.5.1](../spec.md#351-lifecycle).

| Value | Status | Meaning |
|---|---|---|
| 0 | `ACTIVE` | The lease runs. Claims can be filed |
| 2 | `ENDING` | A liability end is recorded and lies in the future |
| 3 | `ENDED` | The liability has ended. Claims can still be filed until the claims tail runs out |
| 4 | `EXHAUSTED` | Every leg is paid in full |
| 1 | `CLOSED` | Final. The remaining cover is released |

```mermaid
stateDiagram-v2
  [*] --> ACTIVE: register_guarantee (operator)
  ACTIVE --> ENDING: record_liability_end, end in the future
  ACTIVE --> ENDED: record_liability_end, end reached
  ENDING --> ENDED: record_liability_end, end reached
  ACTIVE --> EXHAUSTED: pay_claim pays the last cover
  ENDING --> EXHAUSTED: pay_claim pays the last cover
  ENDED --> EXHAUSTED: pay_claim pays the last cover
  ACTIVE --> CLOSED: close_guarantee(VOID), nothing paid
  ENDING --> CLOSED: close_guarantee(RELEASED), after the tail
  ENDED --> CLOSED: close_guarantee(RELEASED), after the tail
  EXHAUSTED --> CLOSED: close_guarantee(RELEASED)
  CLOSED --> [*]: close_guarantee_account (anyone)
```

| Transition | Signer | What must hold |
|---|---|---|
| `register_guarantee` | Operator | The coverage gate and the caps. See [Coverage model](../reserve-framework/coverage-model.md#the-coverage-gate) |
| `record_liability_end(reason, ts)` | Operator | Status `ACTIVE`, `ENDING` or `ENDED`. The reason is one the product defines. The end only moves earlier. Never paused |
| `pay_claim` to `EXHAUSTED` | Operator | The payment brings every leg's `paid` up to its `cover`. This branch only writes. It never refuses a payment |
| `close_guarantee(VOID)` | Operator | Status `ACTIVE`, nothing paid on any leg, no open claim |
| `close_guarantee(RELEASED)` | Operator | No open claim, and status `EXHAUSTED`, or `ENDING` or `ENDED` strictly after the end of the claims tail. `ACTIVE` to `RELEASED` is refused: the end is recorded first |

- **The claims tail.** The time after the liability end during which a claim can still be filed. It ends at `max(liability_end_ts, start of the UTC day after the end was recorded) + product.claims_tail_secs`. A backdated end cannot release a guarantee the same day.
- **`ENDING` and `ENDED` follow the same rules.** The stored status changes only when an instruction runs. No instruction is needed to move from one to the other.
- **A filed claim stays payable.** No status and no tail expiry stops `pay_claim` on a filed claim. `close_guarantee` waits until no claim is open.
- **A close is final.** `reinstate_guarantee` is deferred, with none planned ([Known limitations](../security/known-limitations.md#deferred-features)).
- **Cover rises only through a cover adjustment** ([below](#cover-adjustment-pendingadjustment)).
- **The lease references can change without a cover change.** `amend_refs` (operator) replaces `refs_root` on a guarantee that is not `CLOSED` and has no pending adjustment. It moves no money.

### Closing the record

Guarantee and claim filing accounts are closable. Closing returns their SOL rent and keeps the history checkable.

| Step | Instruction | Signer | What must hold |
|---|---|---|---|
| Close a filing | `close_claim_filing` | Anyone | Its guarantee has been `CLOSED` for longer than `close_delay_secs`. The filing is `SETTLED` or `WITHDRAWN`, or it is `PAID` and a further `settle_grace_secs` has passed |
| Close the guarantee | `close_guarantee_account` | Anyone | `CLOSED` for longer than `close_delay_secs`, no filing account left, no pending adjustment |
| Sweep spare lamports | `withdraw_excess_rent` | Anyone | The target is a config, state, product, agency book, receipt, guarantee, filing, external slot or operator-key account that holds more than its rent-exempt minimum |

- **Who pays, who collects.** The `payer` of `register_guarantee` and `file_claim` pays the rent. In `register_guarantee` the payer must not be the operator key. On close, every lamport goes to the **rent collector**, the address in `ProtocolConfig.rent_collector`. The caller earns nothing.
- **Off until set.** Record closing is off while `close_delay_secs` is 0, while the reserve's reclaim bit in `disabled_ops` is set, or while no rent collector is set. `init_reserve` leaves `close_delay_secs` at 0.
- **Bounds.** `close_delay_secs` is 0 or between 30 and 365 days, and never below `max_reinstate_age`. `settle_grace_secs` is between 7 and 365 days ([`constants.rs`](../../programs/mutav/src/constants.rs)).
- **The history survives.** Each close emits the record's final bytes (`GuaranteeFinalized`, `ClaimFilingFinalized`) and folds their hash into `VaultState.closed_history_root`. See [Transparency](../introduction/transparency.md).
- **A late settlement.** If MUTAV settles a payment after its filing account was closed, the operator records it with `record_late_settlement`. It emits an event and writes no account.

## Claim filing

One `ClaimFiling` account per claim notice, at `["filing", reserve_config, agency_key, agency_seq, notice_ref_hash]`. The rule is [spec section 5.4](../spec.md#54-claims-and-payouts-operator).

| Value | Status | Meaning |
|---|---|---|
| 0 | `FILED` | The provision is booked. The claim waits for payment |
| 1 | `PAID` | The reserve paid the payments account |
| 3 | `SETTLED` | The operator recorded the off-chain settlement. Terminal |
| 2 | `WITHDRAWN` | The protocol admin released the provision. Nothing was paid. Terminal |

```mermaid
stateDiagram-v2
  [*] --> FILED: file_claim (operator)
  FILED --> FILED: approve_claim (protocol admin)
  FILED --> FILED: veto_approval (pauser or guardian)
  FILED --> PAID: pay_claim (operator)
  FILED --> WITHDRAWN: withdraw_filing (protocol admin)
  PAID --> SETTLED: settle_payout (operator)
  PAID --> [*]: close_claim_filing, after the settle grace
  SETTLED --> [*]: close_claim_filing (anyone)
  WITHDRAWN --> [*]: close_claim_filing (anyone)
```

| Transition | Signer | What it does |
|---|---|---|
| `file_claim` | Operator | Books a provision on one leg, within the leg's cover that is neither paid nor provisioned. The guarantee is `ACTIVE`, or `ENDING` or `ENDED` inside the claims tail. The category is one the product allows on that leg. Never paused, never coverage-gated |
| `approve_claim` | Protocol admin | Writes `approved_amount` and `approved_at`. The amount must equal the provision. Approving again restarts the clock. Moves no money |
| `veto_approval` | Pauser or a guardian | Clears the approval. The filing stays `FILED` with its provision. The protocol admin can approve again |
| `pay_claim` | Operator | Pays exactly the provision to the reserve's payments account. Rules below |
| `withdraw_filing` | Protocol admin | Releases exactly the provision. Pays nothing. NAV rises back |
| `settle_payout` | Operator | Writes `settlement_hash`, a commitment to the off-chain settlement |

**When `pay_claim` needs an approval** ([ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)):

1. A payment at or below `max_claim_per_call` that fits the automatic-claim budget needs none. The budget is `max_claim_per_period` over a sliding 31 UTC days.
2. A payment above `max_claim_per_call` needs the protocol admin's `approve_claim` for the exact amount.
3. A claim filed within 60 days of the guarantee's registration, or of the proposal of its last applied cover adjustment, needs that approval at any amount (`ClaimNeedsApproval`).
4. A payment that would not fit the 31-day budget needs the approval too, and then waits `config_delay_secs` from `approved_at`. During the wait a vetoer can cancel the approval with `veto_approval`.

Every payment, approved or not, is counted in the 31-day window. `pay_claim` checks no coverage, no mode and no pause. A frozen `reserve` account or too little liquid BRS stops it.

**Corrections.** `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final. See [Known limitations](../security/known-limitations.md#deferred-features).

**Times.** The filing stores `filed_at` and `approved_at`. The paid and settled times are in the `ClaimPaid` and `PayoutSettled` events only.

## Product

A product defines a guarantee type: its legs, claim categories, claims tail and timings ([ADR 0035](../decisions/0035-products-guarantee-types-on-chain.md)). One `Product` account per product id and version. Its rules never change after creation.

| Value | Status |
|---|---|
| 0 | `DRAFT` |
| 1 | `ACTIVE` |
| 2 | `RETIRED` |

```mermaid
stateDiagram-v2
  [*] --> DRAFT: create_product (protocol admin)
  DRAFT --> ACTIVE: activate_product (protocol admin), after the config delay
  DRAFT --> RETIRED: retire_product
  ACTIVE --> RETIRED: retire_product
```

- `activate_product` is refused until `config_delay_secs` has passed since the product was created.
- `retire_product` is signed by the protocol admin, the pauser or a guardian. It is the veto on a draft.
- `RETIRED` is final. A change is a new version.
- Only an `ACTIVE` product whose bit is set in the reserve's `product_mask` takes new guarantees. A guarantee keeps the product version it was registered with.

## Cover adjustment (`PendingAdjustment`)

A cover adjustment raises a guarantee's covers after the lease's yearly rent adjustment ([ADR 0032](../decisions/0032-yearly-rent-adjustment-raises-cover.md)). It is off while the reserve's `max_cover_adjust_bps` is 0.

```mermaid
stateDiagram-v2
  [*] --> Pending: adjust_cover (operator)
  Pending --> Applied: finalize_cover_adjustment (anyone)
  Pending --> Dropped: cancel_cover_adjustment
  Pending --> Dropped: close_guarantee
  Applied --> [*]
  Dropped --> [*]
```

| Transition | Signer | What must hold |
|---|---|---|
| `adjust_cover` | Operator | The same gate as a registration. Guarantee `ACTIVE`, no open claim, nothing paid, no adjustment pending. Each leg rises, within the posted cap |
| `finalize_cover_adjustment` | Anyone | The product's `adjust_delay_secs` have passed and the proposal has not outlived `adjust_proposal_lifetime_secs`. Every rule is checked again, with the agency exposure limit and the new-cover budget |
| `cancel_cover_adjustment` | Operator, pauser or a guardian | A pending adjustment exists. Never paused |

The `PendingAdjustment` account's rent goes back to the payer that funded it. Runbook: [veto a cover adjustment](../security/incident-response.md#veto-a-cover-adjustment).

## Configuration change (`PendingConfigChange`)

A change that tightens a limit applies at once through `set_protocol_config` or `set_reserve_config`. A change that loosens one waits ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 7). Which direction loosens is listed in [Configuration and reference](../technical-resources/configuration-and-reference.md).

```mermaid
stateDiagram-v2
  [*] --> Pending: propose_config_change (protocol admin)
  Pending --> Applied: activate_config_change (anyone), from ready_at
  Pending --> Dropped: cancel_config_change
  Pending --> Expired: 72 h after ready_at
  Expired --> Dropped: cancel_config_change (anyone)
```

- One pending change per target. The target is the `ProtocolConfig` or one `ReserveConfig`.
- `ready_at` is the proposal time plus `config_delay_secs`: 48 h by default, never below 24 h, at most 30 days. The `short-delays` test build uses 60 s.
- `activate_config_change` runs every check again. Activation is refused from 72 h after `ready_at`.
- `cancel_config_change` is signed by the protocol admin, the pauser or a guardian. A change that removes a vetoer cannot be cancelled by that vetoer.
- A change holds at most 8 parameters. Removing or replacing a set guardian, and removing the pauser, also go through this queue.
- On a reserve with an external slot, a pending change that can raise the slot's counted value stops deposit fills (`ExternalRaisePending`) until it is applied or dropped. An expired one keeps them stopped until someone drops it ([ADR 0043](../decisions/0043-external-holdings-slot.md)).

## Destination change

The payments and treasury accounts of a reserve, the protocol's rent collector and compliance account, and the custody account of an external slot, change with a delay ([ADR 0034](../decisions/0034-role-split-hardening.md) decision 7). The pending key is stored in the config account itself, or on the `ExternalSlot` for a custody account.

```mermaid
stateDiagram-v2
  [*] --> Pending: propose_destination (protocol admin)
  Pending --> Installed: activate_pending_destination (anyone), after 48 h
  Pending --> Dropped: cancel_pending_destination
  Pending --> Expired: 72 h after it is ready
```

- The wait is `DESTINATION_DELAY_SECS`: 48 h, or 60 s on the `short-delays` test build.
- `cancel_pending_destination` is signed by the protocol admin, the pauser or a guardian.
- An expired proposal can be replaced by a new one without a cancel. Until activation every flow uses the current account.

## Role handovers

Every role changes in two steps: the protocol admin proposes a key, and that key accepts by signing. A second proposal while one is pending and unexpired is refused (`HandoverPending`).

| Role | Propose | Accept | Ready | Expires | Who can cancel |
|---|---|---|---|---|---|
| Protocol admin | `propose_admin` | `accept_admin` | 24 h after the proposal | 72 h after it is ready | The protocol admin, the pauser or a guardian, with `cancel_pending` |
| Operator (per reserve) | `propose_operator` | `accept_operator` | `config_delay_secs` after the proposal | 72 h after it is ready | The protocol admin or a guardian, with `cancel_pending_operator`. `revoke_operator` clears it too |
| Pauser | `propose_role` | `accept_role` | At once | 72 h after the proposal | The protocol admin, with `cancel_pending` or `revoke_pauser` |

- `propose_role` and `accept_role` take the pauser role only, and only while no pauser is set.
- Removing a set pauser or a set guardian is a loosening. It goes through `propose_config_change`. `set_guardians` only fills empty slots.
- `revoke_operator` (pauser, a guardian or the protocol admin) clears the operator and any pending operator at once. Operator instructions then fail until a new operator accepts.
- `accept_admin` clears a pending pauser. A pending operator stays until it expires or is cancelled.
- The first operator of a reserve is named in `init_reserve`.
- On the `short-delays` test build the protocol-admin wait and the config delay are 60 s.

Who holds which role and what each may sign: [Governance and keys](../security/governance-and-keys.md).

## Reserve

A reserve starts in a **sandbox**: a state in which it takes no new cover ([ADR 0033](../decisions/0033-segmented-reserves.md)).

```mermaid
stateDiagram-v2
  [*] --> Sandbox: init_reserve (protocol admin)
  Sandbox --> Open: promote_reserve (protocol admin)
```

- In the sandbox `register_guarantee`, `adjust_cover` and `finalize_cover_adjustment` are refused with `ReserveSandboxed`.
- `promote_reserve` needs an operator in place and a valid configuration. No instruction puts a reserve back in the sandbox.

Four more flags gate what a reserve accepts.

| Flag | Where | Set by | Cleared by | Stops |
|---|---|---|---|---|
| `mode = UNDER_COVERED` | `VaultState`, per reserve | `refresh` (anyone), when stable assets are below `coverage_required` | `refresh`, once they are not | New cover and redemption fills. Never a claim payment |
| `fulfil_halted` | `VaultState`, per reserve | `refresh`, when NAV per share moved more than `max_nav_move_bps` from the guard's baseline, net of verified inflows | `clear_fulfil_halt` (protocol admin), inside its `nav_bounds` | Deposit and redemption fills |
| `paused` | `ProtocolConfig`, every reserve | `pause` (pauser, a guardian or the protocol admin) | `unpause` (protocol admin) | Capital requests and fills, new guarantees, raised cover and moves to custody. Never a claim payment |
| `disabled_ops` | `ReserveConfig`, per reserve | `set_reserve_config` (a tightening) | `propose_config_change` (a loosening) | Bit 0: deposit requests and fills. Bit 2: record closing |

Both fill instructions also run the NAV-move guard themselves and refuse with `FulfilHalted`. That refusal writes nothing. The next `refresh` records the halt. The coverage formula and the gate are in [Coverage model](../reserve-framework/coverage-model.md).

## Deposit request

One `DepositRequest` per queue position. The rule is [spec section 5.5](../spec.md#55-investor-capital-async).

```mermaid
stateDiagram-v2
  [*] --> PENDING: request_deposit (owner, allowlisted)
  PENDING --> FULFILLED: fulfil_deposits (protocol admin)
  PENDING --> CANCELLED: cancel_deposit (protocol admin parks)
  PENDING --> [*]: cancel_deposit (owner)
  CANCELLED --> [*]: cancel_deposit (owner)
  FULFILLED --> [*]: claim_shares (owner)
```

| Transition | Signer | Effect |
|---|---|---|
| `request_deposit` | Owner | BRS is escrowed in `pending_deposits`. Refused while paused or while the reserve's deposit stop is set |
| `fulfil_deposits` | Protocol admin | Strict order from the queue head, up to 8 per call. BRS moves to `reserve`. Shares are owed at the NAV of the fill, inside the caller's `nav_bounds` |
| `claim_shares` | Owner | Shares are minted to the owner. The request closes and its rent returns to the owner. Never paused |
| `cancel_deposit` by the owner | Owner | The escrowed BRS and the rent return to the owner. Works on a `PENDING` or `CANCELLED` request. Never paused |
| `cancel_deposit` by the protocol admin | Protocol admin | Parks a `PENDING` request as `CANCELLED`. Nothing moves. The queue passes it. Only the owner collects it later ([ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)) |

## Redemption request

```mermaid
stateDiagram-v2
  [*] --> PENDING: request_redeem (owner)
  PENDING --> FILLED: fulfil_redeems (protocol admin)
  PENDING --> CANCELLED: cancel_redeem (protocol admin parks)
  PENDING --> [*]: cancel_redeem (owner)
  CANCELLED --> [*]: cancel_redeem (owner)
  FILLED --> [*]: claim_assets (owner)
```

| Transition | Signer | Effect |
|---|---|---|
| `request_redeem` | Owner, never a delegate | Shares are escrowed in `pending_redemptions`. Refused while paused |
| `fulfil_redeems` | Protocol admin | Strict order from the queue head, whole requests only, up to 8 per call. Needs normal mode. Each fill fits free capital and liquid BRS, and leaves the settlement floor while an external slot holds value. Shares are burned and BRS moves to `claims` |
| `claim_assets` | Owner | BRS moves from `claims` to the owner. The request closes. Never paused |
| `cancel_redeem` by the owner | Owner | The escrowed shares return to the owner. Works on a `PENDING` or `CANCELLED` request. Never paused |
| `cancel_redeem` by the protocol admin | Protocol admin | Parks a `PENDING` request as `CANCELLED`. Nothing moves |

- Deposit fills are refused while part of an external slot's booked value does not count, or while a change that can raise it is pending.
- Both fills are refused while the reserve is underwater (`ReserveUnderwater`). See [Coverage model](../reserve-framework/coverage-model.md#underwater).
- `advance_queue_head` (anyone) moves a queue head past parked and closed requests. It moves no money.
- A head that does not fit the budget stops the batch. Partial fills ([ADR 0010](../decisions/0010-partial-fills-at-queue-head.md)) and the exit fallback ([ADR 0025](../decisions/0025-exit-fallback-cooldown-exit.md)) are not built: see [Known limitations](../security/known-limitations.md).

## Sources

- [Specification](../spec.md): sections 3.5.1, 5.1, 5.2, 5.4, 5.5 and 5.9.
- Status constants and delays: [`programs/mutav/src/constants.rs`](../../programs/mutav/src/constants.rs).
- Guarantee rules: [`state/guarantee.rs`](../../programs/mutav/src/state/guarantee.rs). Record closing: [`instructions/public/reclaim.rs`](../../programs/mutav/src/instructions/public/reclaim.rs).
- Handovers, config changes and destinations: [`instructions/admin/`](../../programs/mutav/src/instructions/admin/).
