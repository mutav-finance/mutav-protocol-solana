# 0044 — Guardians may revoke the operator

- **Status:** Accepted (2026-12-15), decided by Julia (founder). Amends ADR 0020 (decision 7, pause-only guardians, and recovery step 1, who revokes). Builds on ADR 0040 (a new operator waits the config delay). Closes finding NEW-R1-5 of [internal audit #2](../reviews/2026-10-internal-audit-2.md#new-r1-5-guardians-and-pause-cannot-contain-an-operator-compromise).

## Context

`pause` does not stop the operator: `file_claim`, `pay_claim`, `close_guarantee` and the operator's other claim and registry instructions run while paused, so that a claim is never blocked (ADR 0008, ADR 0020). What stops a compromised operator key is `revoke_operator`. Only the pauser, one key, could sign it at once; the protocol admin signs it through its Squads time lock (24 h on the pilot).

If the operator key is compromised and the pauser cannot be reached, the operator keeps filing claims and closing guarantees until a protocol-admin proposal clears that time lock. The claim caps bound the money, but a close is final and each false filing freezes more of the reserve. The guardians, up to three keys meant for emergencies, could only pause and veto.

## Decision

1. **A set guardian may sign `revoke_operator`,** like the pauser and the protocol admin. The instruction uses the check `pause` uses (`ProtocolConfig::can_pause`). An empty guardian slot grants nothing.
2. **Nothing else about the instruction changes.** It has no delay, clears the operator and the pending operator of one reserve, and keeps its accounts, events and errors. `OperatorRevoked.by` names the key that signed.
3. **Guardians still cannot** appoint an operator, unpause, loosen a limit or move money. `revoke_pauser` stays with the protocol admin.

## Consequences

- **An operator compromise can be stopped at once by any of up to four keys,** the pauser and three guardians, not by one.
- **Accepted cost.** One stolen or mistaken guardian key can stop on-chain claim payments on any reserve until a new operator is proposed and accepts. That takes at least the config delay (48 h by default, never below 24 h) plus the Squads time lock. The key can do it again until it is removed, and its removal also waits the config delay. A guardian that keeps revoking therefore stops payments for at least two config delays (96 h by default), the bound ADR 0040 decision 3 gives for a rogue pauser. MUTAV pays agencies bank-first meanwhile (ADR 0021 decision 6).
- **Two rogue vetoers have no on-chain end.** A guardian cannot veto its own removal (`CannotVetoOwnRemoval`), but any two of the pauser and the guardians can veto each other's. Two such keys could already block every new operator and every loosening; they can also remove the operator in place. Only a program upgrade ends that.
- **Re-appointment.** A guardian could already cancel a pending operator (`cancel_pending_operator`, ADR 0040). What is new is that it can also remove an operator that has accepted.
- **Program.** One constraint in `revoke_operator.rs`. No new account, field, error or event.

## Alternatives considered

- **Keep it as it was.** The pauser stays a single point of failure at the moment speed matters most. Rejected.
- **A guardian-set `disabled_ops` bit** that stops `file_claim`, `close_guarantee` and `register_guarantee` and leaves `pay_claim` open (the audit's second proposal). Claims filed before the incident would still be paid, but so would the attacker's filings, up to the claim caps, with the compromised key still in place. It also adds state and a check to three operator instructions. Rejected for the existing instruction.

## References

- ADR 0020 decision 7 and its recovery steps, ADR 0021 decision 6, ADR 0040 decisions 3 and 4.
- Spec §2 and §5.1 (`revoke_operator`).
