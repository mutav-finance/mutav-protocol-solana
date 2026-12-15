# Roles and trust

This page says what each key can cost if it is lost or misused, and what bounds that cost. It is for auditors, partners and capital providers weighing the trust the design asks for.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

It does not list who signs each instruction, how handovers work or which veto answers which change. That is the authority map in [Governance and keys](../security/governance-and-keys.md). Runbooks are in [Incident response](../security/incident-response.md).

## The trust boundary

The program enforces ceilings. It does not judge facts.

- **Trusted to the operator:** that a registered guarantee matches a real lease, and that a filed claim is owed. The program cannot check either. It bounds how much cover the operator can add and how much it can pay out.
- **Trusted to the protocol admin:** that the limits fit the book. The program makes every loosening wait and lets the pauser or a guardian veto it.
- **Trusted to nobody:** custody. Every reserve token account and the share mint belong to the vault authority, a PDA with no data. No person holds it. Money leaves only to the fixed destinations in [Money flows](money-flows.md).

Two properties follow:

1. **The operator and the protocol admin are separate keys.** The program refuses a key that holds, or has ever held, the operator role as protocol admin, pauser or guardian, and the reverse (`RolesNotDistinct`).
2. **Tightening is immediate, loosening waits.** A stolen key can stop things at once. It cannot open things at once.

## What each key can cost

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`. Delays are the default build's; values of the caps are in [Parameters](../reserve-framework/parameters.md).

| Key | What it can do alone | What bounds it |
|---|---|---|
| **Operator** (one per reserve) | Pay filed claims. Register guarantees and file claims that are not real. Record a liability end or close a guarantee that should stay open | Payments go only to the reserve's payments account, which the operator cannot own. Without an approval a payment must fit `max_claim_per_call` and the automatic-claim budget, `max_claim_per_period` over a sliding 31 days. A claim filed within 60 days of a registration or cover adjustment needs the protocol admin's approval at any amount, so a guarantee the attacker registers cannot be claimed alone. New cover is bounded by the coverage gate, `max_cover_per_guarantee`, the agency exposure limit and `max_new_cover_per_period`. Open provisions can be capped with `max_open_provisions`. The pauser or a guardian removes the key at once with `revoke_operator`; the protocol admin can too, through its time lock |
| **Pauser** | Pause capital flows and new cover. Revoke the operator, which stops claim payments from the reserve until a new operator accepts. Veto pending changes and approvals. Retire a product. Mark an external slot down, which lowers NAV and coverage at once | It moves no money and loosens nothing. A pause never stops a claim payment, and only the protocol admin unpauses. A new operator waits the config delay, so a revoke can stall payments for that long; MUTAV pays agencies bank-first meanwhile. The protocol admin removes the pauser through a delayed configuration change that the pauser cannot veto |
| **Guardian** (up to 3) | Pause. Revoke the operator, which stops claim payments from the reserve until a new operator accepts ([ADR 0044](../decisions/0044-guardians-may-revoke-the-operator.md)). Veto pending changes, approvals and handovers. Retire a product. Mark an external slot down, which lowers NAV and coverage at once | It moves no money, loosens nothing and cannot unpause. A revoke can stall payments for at least the config delay, and the key can revoke again until it is removed; MUTAV pays agencies bank-first meanwhile. It can repeat a markdown after each undoing ([Known limitations](../security/known-limitations.md#trust-it-adds)). Replacing or removing it is a delayed configuration change that it cannot veto |
| **Protocol admin** (multisig) | Tighten any limit at once. Propose any loosening. Fill the capital queues. Approve a claim amount or withdraw a filing. Propose new destinations and new role keys. Book or return unsolicited money. Unpause. On a reserve with an external slot: post its value, and move the settlement asset to its pinned custody account | It cannot send reserve BRS to an address of its choice. A loosening waits `config_delay_secs` (48 h by default, never below 24 h). A new payments, treasury, rent-collector, compliance or custody account waits 48 h. A new operator waits the config delay; a new protocol admin waits 24 h. Each of these can be vetoed while it waits: by the pauser or a guardian, and for a new operator by a guardian (`revoke_operator`, by the pauser or a guardian, clears it too). An approval over the 31-day budget waits the config delay too, and still needs the operator to pay. A raise of the external slot's value waits the config delay too. Moves to custody stay within the slot's cap, the settlement floor and required coverage; every bound starts at 0. Redemption fills pay only the owners of queued requests, inside the coverage gate. Unsolicited money returns only to the compliance account. The multisig's own threshold and time lock apply on top |
| **Upgrade authority** (multisig) | Replace the program. A new program can change every rule and move every balance | The multisig's threshold and time lock. A pause does not stop an upgrade. This is the largest trust in the design |
| **A proposed key** (pending operator, pauser or protocol admin) | Nothing until it accepts | It can accept only inside its window, and the proposal can be cancelled. See [State machines](state-machines.md#role-handovers) |
| **Payments account owner** | Hold claim payments between the reserve and the agency | It receives only what `pay_claim` sends, within the claim caps. Replacing the account waits 48 h and can be vetoed |
| **Treasury, rent-collector and compliance account owners** | Receive MUTAV's fee take, reclaimed SOL rent, and returned unsolicited money | None of them receives reserve money. Each is replaced through the same 48 h destination change |
| **Custody account owner** (external slot only; the pilot reserve has no slot) | Move what is in custody, with no program check. Return it with `return_from_custody` | The program bounds only what was sent and how much of the slot can count. The slot is inert until its parameters are set, and it needs an external audit first. See the [threat model](../security/audit-package/threat-model.md#the-external-holdings-slot) |
| **Capital provider wallet** | Request, cancel and claim its own deposits and redemptions | It reaches only its own requests and shares. A redemption is filled by the protocol admin, from free capital only |
| **Anyone** | Send the permissionless instructions | They move money only to fixed places: an untracked surplus to `unsolicited`, a finished record's rent to the rent collector. They apply a pending change only after its delay |

On the `short-delays` test build, used on localnet and devnet only, the config delay, the destination delay and the protocol-admin handover delay are 60 s. A statement about "48 h" or "24 h" above does not hold there ([Upgrades and layout](upgrades-and-layout.md#the-short-delays-test-build)).

## After an operator compromise

What the program offers to undo the damage:

- **A payment made stays paid.** It sits in MUTAV's payments account and is bounded by the caps above.
- **A filing that is not real** is released by the protocol admin's `withdraw_filing`. Its provision is freed and NAV rises back. Nothing was paid.
- **A registration that is not real** is closed by the next operator with `close_guarantee(VOID)`, while nothing is paid on it and no claim is open.
- **A wrongful close is final.** `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. The lease is registered again, through the same gates ([Known limitations](../security/known-limitations.md#deferred-features)).

The steps, in order, are in [Incident response](../security/incident-response.md).

## Trust outside the program

| Party | What the design trusts it with | How the trust is bounded |
|---|---|---|
| BRS issuer | That BRS stays redeemable 1:1 for BRL. The issuer's freeze authority can freeze any BRS account | Reserve money is split across separate token accounts. A frozen `reserve` account counts as 0 in the coverage check. If a freeze blocks `pay_claim`, MUTAV pays from its bank account and the reserve reimburses it later. The slot for external holdings is built and inert; it does not spread this risk for claims, which are paid in the settlement asset only ([Assets and income](../reserve-framework/assets-and-income.md)) |
| MUTAV platform | The contract registry, claim review and the payment service level | Commitments on chain (`refs_root`, `notice_ref_hash`, `settlement_hash`) let a third party check a document or a settlement against what was recorded ([Transparency](../introduction/transparency.md)) |
| Squads v4 | Multisig execution and time locks for the protocol admin and the upgrade authority | The governance watcher compares each multisig's members, threshold and time lock with the expected state ([Governance watch](../security/governance-watch.md)) |

## Sources

- [Specification](../spec.md): [section 2, roles and keys](../spec.md#2-roles-and-keys), section 5.1 and 5.4.
- Role and veto checks: [`state/protocol.rs`](../../programs/mutav/src/state/protocol.rs), [`instructions/admin/`](../../programs/mutav/src/instructions/admin/) (`roles.rs`, `config_change.rs`, `destinations.rs`).
- Claim caps: [`instructions/operator/pay_claim.rs`](../../programs/mutav/src/instructions/operator/pay_claim.rs). Delays: [`constants.rs`](../../programs/mutav/src/constants.rs).
