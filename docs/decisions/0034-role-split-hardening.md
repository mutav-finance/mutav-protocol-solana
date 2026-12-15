# 0034 — Role split hardening

- **Status:** Accepted (Julia, 2026-12-10). Proposed (2026-11-29). Decision 4 (the new-cover ring shape) and decision 7's deferral of an on-chain delay for loosening config changes are refined by ADR 0038, which records both as open at acceptance. Amends ADR 0020 (pause scope, who unpauses, guardian powers, destination changes) and ADR 0031 (the pauser and guardian rows of the baseline, conformance row 7). Addresses [#123](https://github.com/mutav-finance/mutav-protocol-solana/issues/123) and the destination part of [#108](https://github.com/mutav-finance/mutav-protocol-solana/issues/108) (NEW-R1-3). Coordinates with ADR 0032 (yearly rent adjustment raises cover) and ADR 0033 (per-country reserves), both written in parallel. Research: [§6 of Rent adjustment and guarantee cover](../research/rent-adjustment-and-cover.md#6-one-reserve-per-country-and-role-splits-in-production-solana-programs).
- **Amended 2026-12-15 (founder):** the `short-delays` test build (localnet and devnet only; it must never be deployed anywhere else) shortens both delays of decision 7 to 60 s: `DESTINATION_DELAY_SECS` and the `accept_admin` delay (`ADMIN_HANDOVER_DELAY_SECS`). A devnet round and the local rehearsal then install the compliance account and promote in minutes instead of days. The default build is unchanged: 48 h and 24 h.
- **Spec.** [`spec.md`](../spec.md) is **not** edited until this ADR is accepted. The spec update ships in the same PR as the program change, as ADR 0001 requires.

## Context

ADR 0020 splits authority four ways: the **operator** (a hot key, KMS later) runs contracts and claims; the **protocol admin** (a Squads v4 multisig with a 24 h time lock at L1) owns reserve health through ceilings; the **pauser** and up to three **guardians** act at once, but may only `pause` (and the pauser may also `revoke_operator`). ADR 0031 restates this chain-neutrally in the [baseline](../security/baseline.md).

Audited Solana programs bound fast keys more finely than this (research §6, sources there):

- **Kamino Lend.** The emergency council may only zero limits, set emergency mode or block a price; unblocking needs the market owner. Config instructions refuse a transaction that carries an advance-nonce instruction (`check_no_advance_nonce_ix_within_tx`).
- **marginfi v2.** The fast `admin` may move a bank only toward Paused or ReduceOnly; `governance_admin` restores it. Delegates are scoped to one field family (curve, limit, flow). The panic pause lasts 6 h, at most 3 a day, and anyone may unpause after it expires. Net outflow is limited per hour and per day.
- **Mango v4.** `security_admin` "can only make it stricter"; any loosening needs the group admin.
- **Drift v2.** A compiled-in hot wallet may only clear market bits; "only state admin can re-enable".
- **Squads v4.** A `SpendingLimit` is created through the time lock, but spending from it skips the vote and the time lock.
- **Drift, 2026-04-01 (about $280M, press reports).** Durable-nonce pre-signed multisig approvals gave the attacker control of Drift's admin authority; it listed a malicious asset and removed withdrawal limits.

Internal audit #2 found (NEW-R1-3, #108) that the program has no delay of its own: a new payments account, a cap raise or a protocol-admin handover takes effect when the Squads transaction executes, and the guardians can only `pause`, which `pay_claim` ignores. Its scenario: one blind-signed proposal appoints an operator, raises both claim caps and redirects `payments_account`, and the reserve drains in minutes after the 24 h lock.

What MUTAV has today: the pauser pauses and the protocol admin unpauses (a partial ratchet); claims are capped per call and per 31 days; durable-nonce pre-signing is forbidden by [signing practice](../security/signing-ceremony.md) and the [governance watch](../security/governance-watch.md) alerts on nonce accounts owned by member keys, but the program enforces nothing (baseline row 7, "practice, not enforceable"). There is no new-cover budget (PC-43), no fast "lower a limit" power, and no check that the multisigs carry no spending limits.

## Proposed decision

The guiding rule: **a fast role may only cut new risk-taking. It never blocks a claim payment or a holder's exit, and it never loosens.** Everything that loosens or re-enables goes through the protocol admin and its time lock.

### 1. One-way ratchet: a tighten-only set for the pauser and guardians

A new instruction `tighten(params: Vec<TightenParam>)`, signed by the pauser, a guardian or the protocol admin. No time lock. Each param names one field and a new value, and the program refuses (`NotTighter`) any value that is not strictly tighter than the current one in that field's direction. The whole config is then validated as `set_config` does (ADR 0026), so cross-field rules hold (a cut of `max_tvl` below `stress_buffer` is refused). It emits `ConfigUpdated` per field plus a `Tightened { by }` event. Tightenings do not expire: only the protocol admin loosens, through `set_config`.

The set:

| Power | Field | Why it is safe for a fast key |
|---|---|---|
| Lower the reserve cap | `caps.max_tvl` | Stops deposit fills only; nothing already in the reserve is touched |
| Lower the per-guarantee cap | `caps.max_cover_per_guarantee` | Affects new registrations and cover raises only |
| Lower the per-call claim cap | `caps.max_claim_per_call` | A claim above it still pays through `approve_claim` (ADR 0021); no claim becomes unpayable |
| Lower the new-cover budget | `max_new_cover_per_period` (decision 4) | Affects new cover only |
| Set the cover-adjustment cap to 0 | `caps.max_cover_adjust_bps` (ADR 0032; 0 = adjustments off) | Stops future cover raises; existing cover unchanged |
| Veto one guarantee's pending adjustment | `cancel_pending_adjustment(guarantee)` (only if ADR 0032's pending adjustment is adopted) | Returns that guarantee to its current cover; see decision 8 |
| Stop new deposits | `disabled_ops` deposit bit (carved, ADR 0019) | Exits stay open (ADR 0023); the redemption bit is never fast-settable |

Every existing `set_config` field, mapped by direction. The direction column reuses `LOOSER_WHEN_HIGHER` / `LOOSER_WHEN_LOWER` / `FLAG_ANY_CHANGE` in [`app/lib/config-diff.ts`](../../app/lib/config-diff.ts), which should become the single source the program's direction check is tested against.

| `ConfigParam` | Loosens when | Fast roles | Reason |
|---|---|---|---|
| `MaxTvl` | higher | **may lower** | As above |
| `MaxCoverPerGuarantee` | higher | **may lower** | As above |
| `MaxClaimPerCall` | higher | **may lower** | As above |
| `MaxClaimPerPeriod` | higher | no | A cut below what the window already paid stops every claim for up to 31 days. `revoke_operator` is the fast stop for claims |
| `MaxRequest` | higher | no | Shapes holders' exit requests |
| `MaxNavMoveBps` | higher | no | Needs a `refresh` in the slot; fills are protocol-admin-signed anyway |
| `FeeTakeBps` | higher | no | Money split, not a risk ceiling |
| `CoverageRatioBps` | lower | no | A raise tightens the coverage gate on `fulfil_redeems` and can trap exits |
| `StressBuffer` | lower | no | Same as `c` |
| `MinRequest` | lower | no | A raise can block small holders' requests |
| `MaxQueueWaitSecs` | any change (0 = off) | no | Holders' exit fallback (ADR 0025) |
| `MaxReinstateAge` | any change (0 = never) | no | The operator's recovery tool (ADR 0020); a cut hampers reconciliation |
| `FeatureFlags` | any change | no | Feature switches, including phase-2 exit |
| `MutavCapitalWallet` | any change | no | A wallet, not a ceiling |
| `MaxCoverAdjustBps` (ADR 0032) | higher | **may set to 0** | As above |

**Precedent:** Kamino emergency council, marginfi admin vs `governance_admin`, Mango `security_admin`, Drift hot wallet.
**Risk accepted:** a compromised fast key can cut new business (registrations, deposits) until the protocol admin removes it and restores the values in one proposal, 24 h at L1. That is the same bound as a hostile pause today, and it never touches claims or exits.
**Impact:** new instruction `tighten` and `TightenParam` (append-only, like `ConfigParam`); new error `NotTighter`; event `Tightened`. Spec §2, §5.1, §9. Baseline: pauser and guardian rows. Tests: one per field and direction, plus "never tightens a forbidden field". The ADR 0027 adapter actions for guardians join this set when adapters ship.

### 2. A fast pause that expires

- `pause` by the pauser or a guardian sets `paused_until = now + FAST_PAUSE_SECS`. **Proposed: 48 h** (range 36 to 72 h). It must exceed the protocol-admin time lock (24 h at L1) with margin, so the protocol admin's own pause, proposed at the same time, executes before the fast one lapses.
- `pause` by the protocol admin sets `paused_until = 0`: no expiry. A fast pause never shortens a protocol-admin pause.
- A fast pause while paused extends to `now + FAST_PAUSE_SECS` and counts toward the limit.
- **Rate limit: at most 3 fast pauses per rolling 7 days per reserve**, across all fast keys. After that only the protocol admin can pause.
- The gates read `paused && (paused_until == 0 || now < paused_until)`. Nobody needs to call anything at expiry, which is marginfi's "anyone may unpause" without a crank. The app and the watch show `paused_until`.
- Only the protocol admin unpauses early.

**Weighing it.** The denial-of-service gain is small for MUTAV: a pause never stops claims, cancels or claim-backs (ADR 0020 §5), and the protocol admin can remove a hostile fast key and unpause in one 24 h proposal with or without expiry. The real gain is **liveness**: today a fast pause with no working protocol admin (lost member keys, absent members) is permanent; with expiry it is not. The cost is a **lapse during a real incident**: if the protocol admin does not act within 48 h, `register_guarantee` and capital flows reopen. A fast key can re-pause (counted), and the runbook says the protocol admin's indefinite pause is proposed in the first hour. An attacker cannot unpause early: expiry is the only release, and it is fixed when the pause is set. Recommendation: adopt at 48 h and 3 per 7 days, and revisit the values at L2 with an automated guardian.

**Precedent:** marginfi (6 h, 3 a day, anyone unpauses after expiry). MUTAV's lock is 24 h, so marginfi's 6 h would leave gaps; the values scale with the lock.
**Impact:** carve `paused_until: i64` and a 7-day pause counter from `VaultConfig._reserved` (or the reserve-level account of ADR 0033). Amends ADR 0020 §5 "only the admin unpauses". Spec §5.1, invariants, [incident response](../security/incident-response.md) (pause section and runbook timing).

### 3. Protocol-admin instructions refuse advance-nonce transactions

Every instruction signed by `config.admin` (`set_config`, `set_payments_account`, `set_treasury_account`, `set_allowlist_root`, `propose_role`, `propose_admin`, `accept_admin`, `cancel_pending`, `set_guardians`, `revoke_pauser`, `unpause`, `approve_claim`, `clear_fulfil_halt`, `fulfil_deposits`, `fulfil_redeems`, the protocol admin's `cancel_deposit` / `cancel_redeem`) takes the instructions sysvar (address-checked) and refuses with `DurableNonceRefused` if any top-level instruction in the transaction is System `AdvanceNonceAccount`. Fast-role instructions (`pause`, `tighten`, `revoke_operator`) are left unchecked: a pre-signed tightening is harmless by design.

**How Squads v4 runs it.** Members sign `proposal_create` and `proposal_approve` transactions; once the threshold approves, the time lock runs from the approval time; after it, a member with Execute permission sends `vault_transaction_execute`, which CPIs into MUTAV with the vault PDA as signer. Inside that CPI the instructions sysvar lists the **outer execute transaction's** instructions, so the check sees whether that transaction was durable-nonce based.

**What it stops:**
- an execute transaction pre-signed with a durable nonce and submitted later;
- every pre-signed admin action if `VaultConfig.admin` is ever a plain key (the `propose_admin` gap of #108).

**What it does not stop:**
- pre-signed `proposal_create` or `proposal_approve` transactions with durable nonces. They are Squads instructions; MUTAV never sees them. After the time lock, a fresh, non-nonce execute goes through. **This is the Drift vector, and the check does not close it**;
- Squads config transactions (members, threshold, time lock, spending limits), which never touch MUTAV.

Those stay with signing practice ([verify a proposal](../security/verify-proposal.md) rule 6), the watch's nonce-account check, and a new watch rule: flag any transaction on either multisig whose first instruction is `AdvanceNonceAccount`. It is cheap defence in depth, adopted for that reason. Baseline row 7 stays "practice" for approvals.

**Precedent:** Kamino `check_no_advance_nonce_ix_within_tx`; the Drift 2026 incident.
**Impact:** one more account on each listed instruction: IDL change, Codama client regenerated, `/admin` composers and intent files updated. A few hundred compute units per call. Spec §5.1.

### 4. A new-cover budget per period (PC-43)

- A new cap, `max_new_cover_per_period`, **per reserve**, protocol-admin-set, fast-lowerable (decision 1).
- It counts the total cover a `register_guarantee` adds and every **increase** an `adjust_cover` adds (ADR 0032). Closes do not refund the budget, so `close_guarantee(VOID)` plus re-registration cannot recycle it. `reinstate_guarantee` is not counted: it restores a liability that already existed and is bounded by `max_reinstate_age` (ADR 0020).
- The window reuses the claim window's mechanism: 31 daily buckets, strict (ADR 0021). One mechanism, one set of tests.
- **Proposed value: about 2× the plan's new cover per 31 days.** The pilot plan (ADR 0028) is 17 leases a month at R$39,600, about R$673k, so about **R$1.35M per 31 days** (range 1.5× to 3×). Set by an amendment to ADR 0028.
- `0` would mean "no new cover". The field starts at the ADR 0028 value at `initialize` or upgrade, never 0, so the upgrade does not stop registrations.

**Why:** the operator's money worst case is the claim caps (ADR 0020), but a compromised operator can still flood the registry with false cover. That consumes free capital (blocking legitimate registrations and redemptions through the coverage gate) and creates cover to file claims against. The budget bounds how fast that happens and keeps the reconciliation of ADR 0020 §4 small.
**Precedent:** Squads spending limits, marginfi outflow limits, Mango net-borrow limits, Kamino withdrawal caps.
**Impact:** 31 buckets plus a day index (about 256 bytes) in the reserve-level state of ADR 0033; error `NewCoverBudgetExceeded`; `ConfigParam::MaxNewCoverPerPeriod` appended. Spec §3, §5.2, §8.

### 5. Scoped delegates: deliberately not, for the pilot

`set_config` keeps one authority, the protocol admin. Field-family delegates (marginfi's curve, limit and flow delegates; Orca's per-tier fee authority) add keys to custody, watch and rotate. They pay off when different parties own different families. In the pilot, the same members sign everything and the fast need is met by decision 1.

Revisit when (a) the operator and the protocol admin are separate companies (ADR 0020 §10), or (b) ADR 0033 gives a country reserve its own protocol admin. The second is Kamino's two-tier model (protocol bounds plus a per-market owner), not field-family delegates. `ConfigParam` stays append-only, so a later split can map variants to families without a layout change.
**Impact:** none now.

### 6. Squads spending limits are a time-lock bypass

A Squads v4 `SpendingLimit` lets its listed members move a set mint and amount per period from a vault to set destinations, with no vote and no time lock. It cannot call the MUTAV program, so it cannot reach the program's reserve accounts. It **can** drain whatever the vault itself holds: SOL for fees, and, for any Squads multisig that holds reserve money directly (such as the phase-1 reserve multisig), the reserve itself.

- **Rule: no `SpendingLimit` account exists for any multisig that governs or holds the reserve** (protocol admin, upgrade, and any reserve-holding multisig).
- **Governance watch:** a CRITICAL check that lists `SpendingLimit` accounts by their `multisig` field (`getProgramAccounts` on the Squads program with a `memcmp`) and expects none. `verify-proposal` already decodes `AddSpendingLimit`; it should fail any intent that contains one.
- **Deploy scripts:** `scripts/devnet/lib/squads.ts` refuses a multisig with any spending limit, next to its `config_authority` check.

**Precedent:** Squads v4 `SpendingLimit` (create through the lock, spend without it).
**Impact:** ops and scripts only; no program change. Baseline: a new conformance row, and the "multisig settings" row 6 extended.

### 7. Protocol-admin destination changes get an on-chain delay and a veto (#108)

`set_payments_account` and `set_treasury_account` today take effect when the Squads transaction executes. They are the load-bearing part of the #108 scenario: as long as claim payments land in MUTAV's own `payments_account`, a cap raise or a hostile operator moves money to MUTAV, not out of it (ADR 0020 §2).

- Both become two-phase: the protocol admin's instruction records a **pending** account (`pending_payments_account`, `pending_treasury_account`, each with `effective_at`), with all the money-account checks run then.
- After `DESTINATION_DELAY_SECS`, a permissionless `activate_pending_destination(kind)` re-runs the checks and installs it. **Proposed: 48 h at L1** on top of the 24 h Squads lock (program floor; devnet uses a short test value recorded in the deployment record).
- During the delay, **the pauser, a guardian or the protocol admin may cancel it** (`cancel_pending_destination`). `pay_claim` and `contribute_fees` keep using the current account.
- Same pattern for **`accept_admin`**: a minimum delay of 24 h after `propose_admin`, cancellable by the pauser or a guardian. This covers the "hand the role to a plain key and lose the time lock" path. The 72 h expiry is lengthened to keep a usable window.
- `accept_role(OPERATOR)` gets the same delay **only if** the founders accept slower rotations. *Decided in [ADR 0040](0040-accept-operator-waits-the-config-delay.md): it waits the config delay, with a veto.* A fast-role cancel of a pending **pauser** is never allowed: a pauser in doubt must not be able to stop its own replacement (ADR 0020 §6).
- Loosening `set_config` changes (cap raises, a lower `c`) stay on the Squads lock and the watch for L1. An on-chain delay for them (#108 items 1 to 3, the asymmetric lock of ADR 0027) is an L2 question.

**Precedent:** the pending-change design of ADR 0032 and #108; Squads and OpenZeppelin-style delayed handovers; the existing two-step role handover (ADR 0020 §6), whose pending-key-and-expiry fields this reuses.
**Risk accepted:** a compromised fast key can veto a legitimate destination change until it is removed (24 h), and a real change of payments account takes about 3 days end to end.
**Impact:** carved pending fields; instructions `activate_pending_destination`, `cancel_pending_destination`; `accept_admin` timing. Amends ADR 0020 §6. Spec §5.1, invariants, §9 events. The watch reports pending destinations as CRITICAL.

### 8. The ADR 0020 rule stays

The protocol admin never judges a single contract, and this ADR gives no role a power over one guarantee's terms. The veto of a pending cover adjustment (decision 1) is **not sticky**: it cancels that one proposal, and the guarantee keeps its current cover. The operator may propose again inside the window, and a repeated veto is a signal for review off-chain. A sticky per-guarantee freeze was considered and left out: lifting it would need a per-guarantee protocol-admin power, which ADR 0020 rules out.

### 9. Sequencing

**Before the external audit, in one layout pass with ADR 0033** (role and cap fields move to the protocol and reserve level there, so every carve should land once):
- decision 1 (`tighten`);
- decision 2 (pause expiry), if accepted;
- decision 3 (nonce check);
- decision 4 (new-cover budget);
- decision 7 (destination delay and veto, `accept_admin` delay).

All of these touch the IDL or the layout. Before the real deploy (#91) they ship in the first bytes: no upgrade, no 7-day lock, no migration (the #108 consideration).

**Before L1 capital, no program change:** decision 6 (watch and deploy checks) and the watch's nonce-transaction rule. They can land any time.

**After the audit, or at L2:** scoped delegates (decision 5), an on-chain delay for loosening `set_config` changes, an automated guardian, and the pause values re-set.

Placement under ADR 0033: guardians and the pauser sit at the protocol level and act on any reserve. Pause state, the pause counter, the new-cover budget, the pending destinations and the tighten-only fields sit per reserve.

## Alternatives considered

- **Give fast roles a general `set_config` with a direction check on every field.** Fewer instructions, but it lets a fast key raise `c` or the stress buffer, which traps exits, or cut the 31-day claim cap, which stops claims. Rejected for an explicit, short set.
- **Make tightenings expire like the pause.** It limits griefing, but a real incident would have to keep re-tightening. Rejected: the protocol admin restores values in one proposal.
- **A non-expiring pause (today).** Kept for the protocol admin only. For fast keys it trades liveness for no real gain (decision 2).
- **Guardian veto without an on-chain delay for destinations.** Not possible: the change applies at execution, so there is nothing left to veto. Rejected.
- **Delay every protocol-admin action on-chain (#108 in full).** It is the strongest version. It also slows every routine change twice (Squads lock plus delay) and adds the most code before the audit. Deferred to L2, except destinations and `accept_admin`.
- **Rely on the Squads time lock and the watch alone.** It is what we have. It fails if the watch is down or misled and both members are misled at once (#108 scenario). Rejected for destinations.

## Consequences

- **Positive.** A fast key can stop new risk at once and never loosen. A lost protocol admin no longer means a permanent pause. Redirecting claim money needs about 3 days and can be vetoed by any one guardian, as long as two vetoers besides the admin stay set (audit #5 NEW-P2-1: an ops floor, not a program rule). Fake cover is bounded per window. Spending limits cannot quietly bypass the lock.
- **Negative.** More instructions, more fields in the audit scope, a longer path for a real change of destination or protocol admin, and more ways for a compromised fast key to grief new business (bounded by the 24 h it takes to remove it).
- **Neutral.** Claims and exits are never blocked by any fast power. The operator's worst case stays the claim caps.
- **Program.** `tighten`, `activate_pending_destination`, `cancel_pending_destination`, possibly `cancel_pending_adjustment`; the instructions-sysvar account on protocol-admin instructions; new fields `paused_until`, a pause counter, `max_new_cover_per_period` and its buckets, the pending destinations; errors `NotTighter`, `DurableNonceRefused`, `NewCoverBudgetExceeded`, `DestinationPending`. IDL and Codama client change.
- **Spec (after acceptance).** §2, §3, §5.1, §5.2, §8, §9, invariants.
- **Docs and ops.** Baseline pauser and guardian rows and rows 6 and 7 (pointers added now, text changed on acceptance); [incident response](../security/incident-response.md); [governance watch](../security/governance-watch.md) (spending limits, nonce transactions, pending destinations, `paused_until`); `verify-proposal` refuses `AddSpendingLimit`; `/admin` shows pending destinations and the pause expiry.

## Open questions

- [ ] Founders: adopt the tighten-only set as listed (decision 1), including `max_claim_per_call` and the deposit bit of `disabled_ops`?
- [ ] Founders: pause expiry at 48 h and 3 per 7 days, or another value in 36 to 72 h, or no expiry?
- [ ] Founders: adopt the advance-nonce check knowing it does not stop pre-signed approvals?
- [ ] Founders: new-cover budget at about R$1.35M per 31 days (2× plan), via an ADR 0028 amendment?
- [ ] Founders: destination delay at 48 h with fast-role veto; `accept_admin` delay at 24 h; delay `accept_role(OPERATOR)` too or not? *Yes: [ADR 0040](0040-accept-operator-waits-the-config-delay.md).*
- [ ] Founders: confirm no scoped delegates for the pilot.
- [ ] Founders: should `propose_admin` also check that the new key is a Squads v4 vault with `time_lock ≥` the floor (#108 item 4)? It means decoding a Squads account in the program. *No: will be enforced off-chain by `verify-proposal` and the governance watch (not built yet; tracked in #108) ([ADR 0040](0040-accept-operator-waits-the-config-delay.md)).*
- [ ] Verify the Squads v4 details used here: that the time lock counts from approval, that execute needs a member with Execute permission, that an Approved proposal can be cancelled, how `SpendingLimit` accounts are found, and that a spending limit cannot CPI.
- [ ] Verify Kamino's `check_no_advance_nonce_ix_within_tx` (all instructions or only the first; CPI behaviour).
- [ ] Verify the items taken from memory in the research: Jupiter Perps custody permissions, Marinade's role split and per-epoch cap, the marginfi bank seeds.
- [ ] Read the official Drift 2026 post-mortem. Was the multisig Squads? Were the approvals or the execution pre-signed? Did a time lock apply? Adjust decision 3 to match.
- [ ] Read the Mango v3 (2022) and Solend (2021, 2022) post-mortems against decisions 1 and 4.
- [ ] Coordinate field placement with ADR 0033 before the layout pass.

## References

- [Research §6: role splits in production Solana programs](../research/rent-adjustment-and-cover.md#6-one-reserve-per-country-and-role-splits-in-production-solana-programs)
- ADRs 0019, 0020, 0021, 0023, 0025, 0026, 0027, 0028, 0031; 0032 (yearly rent adjustment raises cover); 0033 — Per-country reserves.
- Issues [#108](https://github.com/mutav-finance/mutav-protocol-solana/issues/108) (NEW-R1-3), [#123](https://github.com/mutav-finance/mutav-protocol-solana/issues/123), [#91](https://github.com/mutav-finance/mutav-protocol-solana/issues/91).
- [Baseline](../security/baseline.md), [Governance watch](../security/governance-watch.md), [Verify a proposal](../security/verify-proposal.md), [Signing ceremony](../security/signing-ceremony.md), [Incident response](../security/incident-response.md).
- Code: `programs/mutav/src/instructions/admin/{pause,roles,set_config,set_payments_account,set_treasury_account,revoke_operator}.rs`, `programs/mutav/src/state/config.rs` (`can_pause`, `is_guardian`, `disabled_ops`), `app/lib/config-diff.ts`, `scripts/governance/`, `scripts/devnet/lib/squads.ts`.
