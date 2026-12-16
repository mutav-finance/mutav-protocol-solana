# 0040 — `accept_operator` waits the config delay, with a veto

- **Status:** Accepted (2026-12-14), decided by Julia (founder). Proposed (2026-12-14), decided by the founders. Amends ADR 0034 decision 7 (the open "`accept_role(OPERATOR)` gets the same delay only if the founders accept slower rotations") and ADR 0020 §6 (the operator handover). Builds on ADR 0038 decision 7 (risk-increasing changes wait `config_delay_secs` and can be vetoed). Closes the `accept_operator` part of #108 item 4 and records the founders' answers to the other open items of [#106](https://github.com/mutav-finance/mutav-protocol-solana/issues/106) and [#108](https://github.com/mutav-finance/mutav-protocol-solana/issues/108).
- **Amended 2026-12-14 (audit):** only a guardian vetoes an operator hand-over; the pauser already clears a pending operator with `revoke_operator`. A pauser veto let a rogue pauser keep a reserve without an operator, and two rogue vetoers cancel each other's removal. The bound that remains is in decision 3; the founder accepted it on 2026-12-15 (PD-AV-5), with an independent pauser and guardians planned before mainnet.

## Context

The operator key files and pays claims within the claim caps, and only to `payments_account` (ADR 0020). Installing a new operator is therefore a risk-increasing change: one protocol-admin proposal, once past the Squads time lock, could name a hostile key, and that key could accept in the next slot. ADR 0034 decision 7 gave `accept_admin` a 24 h delay with a veto, and ADR 0038 decision 7 made every loosening config change wait `config_delay_secs` (48 h at L1, program floor 24 h) with a veto by the pauser or a guardian. The operator handover was left without a delay, pending this decision.

## Decision

1. **`accept_operator` waits the config delay.** `propose_operator` sets the pending handover's expiry to `now + max(config_delay_secs, MIN_CONFIG_DELAY_SECS) + HANDOVER_WINDOW_SECS`. `accept_operator` is refused before `expires_at − HANDOVER_WINDOW_SECS` (`HandoverNotReady`) and after `expires_at` (`HandoverExpired`). The ready time is not stored: it is derived from the stored expiry, so **no account bytes change** and the IDL is unchanged apart from documentation. Re-proposing while a live handover is pending is refused (`HandoverPending`, [`roles.rs:93-96`](../../programs/mutav/src/instructions/admin/roles.rs#L93-L96)), so a new proposal cannot restart or replace a pending one; the protocol admin cancels it first.
2. **The window counts from the ready time.** The new operator has the full 72 h after the delay, as with `accept_admin`. The delay is fixed at the proposal: a later change of `config_delay_secs` does not move a pending handover.
3. **A guardian may veto** (amended 2026-12-14). `cancel_pending_operator` accepts the protocol admin (with the advance-nonce check) or any guardian (no nonce check, so a veto stays fast). The pauser, the operator and any other key are refused (`Unauthorized`). The pauser still clears a pending operator with `revoke_operator` (ADR 0020), so a rogue pauser can keep a reserve without an operator until its removal activates (the config delay), plus one more config delay for the next operator: at least 2 × `max(config_delay_secs, 24 h)`, 96 h at the 48 h default, plus the Squads time locks; with a colluding guardian, until a program upgrade. Claims are paid bank-first meanwhile (ADR 0021 decision 6).
4. **`revoke_operator` stays immediate.** Removing a doubtful operator never waits; only installing the replacement does.
   - `init_reserve` still sets a reserve's first operator directly, without the delay ([`init.rs:352`](../../programs/mutav/src/instructions/admin/init.rs#L352)); the delay applies to every later handover.
5. **Founders' answers to the remaining #106 and #108 items, recorded here:**
   - `amend_claim`, `refile_claim` and `reinstate_guarantee` are **not in v1**: deferred to a later upgrade (none planned soon); corrections today: withdraw the filing and file again under a new notice reference. The protocol admin withdraws with `withdraw_filing` (ADR 0038 decision 5); `file_claim` creates the filing with `init` on seeds that include `notice_ref_hash` ([`file_claim.rs:107-119`](../../programs/mutav/src/instructions/operator/file_claim.rs#L107-L119)), so the same notice reference cannot be filed twice. A close is final.
   - The check that a new protocol admin is a Squads v4 vault with a time lock at or above the floor (#108 item 4, the `propose_admin` half) is enforced off-chain by `verify-proposal` and the governance watch (built 2026-12-15, [Verify a proposal](../security/verify-proposal.md#run-the-check)), not in the program, so the program does not depend on Squads' account layout.

## Consequences

- **A planned rotation takes the config delay** (48 h at L1) plus the Squads time lock. During the gap claims are paid bank-first from MUTAV's account and reimbursed by the reserve once the new operator is in (ADR 0021 decision 6); `revoke_operator` covers an emergency at once.
- **A hostile operator appointment can be stopped on-chain** by a guardian before it takes effect, like a loosening or a destination change.
- **Devnet and localnet** builds with the `short-delays` feature wait 60 s, the same as the other config delays. The first devnet `propose_operator` after this change works as before; only its accept waits the 60 s config delay (`configDelaySecs` in [`devnet.example.json`](../../scripts/devnet/devnet.example.json)).
- **Program.** `propose_operator`, `accept_operator` and `cancel_pending_operator` in `roles.rs`. No new account, field, error or event. Tests: accept before the ready time fails, at it and through the window succeeds, after the window fails; the delay follows `config_delay_secs` above the floor; a guardian vetoes, the pauser, the operator and a stranger cannot, and a vetoed key finds nothing to accept; `revoke_operator` works during the delay.
- **App and scripts.** The `/admin` composer and the devnet scripts that propose and accept an operator in one go must wait the delay; a veto entry in the guardian tooling follows separately.

## Alternatives considered

- **Accept as is** (no delay). Fastest rotation, but one proposal installs a key that pays claims at once, the gap ADR 0038 closed for loosening config changes. Rejected.
- **A fixed 48 h, like the destinations** (`DESTINATION_DELAY_SECS`). Works, but adds a second delay constant to tune; the config delay already carries the program floor, the `short-delays` build and the governance meaning. Rejected for `config_delay_secs`.

## References

- ADR 0020 §6, ADR 0021 decision 6, ADR 0034 decision 7, ADR 0038 decisions 5 and 7.
- Issues #106 and #108.
- Spec §2, §5.1 (`propose_operator` / `accept_operator` / `cancel_pending_operator`), §3 (`ReserveConfig.pending_operator`).
