# 0039 — Approved claim payments count in the 31-day window but skip the automatic-claim cap

- **Status:** Proposed (2026-12-14), decided by the founders. Amends ADR 0021 decision 2 (approved payments are checked against the period cap; `/admin` bundles a cap raise with a large approval) and decision 8 (an approval at or below `max_claim_per_call` has no effect at payment). Keeps ADR 0021 decision 5 (the 31 daily buckets) and ADR 0019 (the strict window). Closes audit #2 finding F-R1-2 ([#107](https://github.com/mutav-finance/mutav-protocol-solana/issues/107), known issue A2-F-R1-2).

## Context

`max_claim_per_period` bounds what a compromised operator key can take: at most the cap in any 31 consecutive UTC days, only to the fixed `payments_account` (ADR 0019, ADR 0020). ADR 0021 decision 2 also checked payments the protocol admin approved against the same cap, and told `/admin` to raise the cap for an unusually large claim and lower it again afterwards.

Audit #2 (F-R1-2, Medium) showed that the raise applies to every payment. While it lasts, unapproved payments up to `max_claim_per_call` each can use the extra room: in the audit's scenario a compromised operator pays three fake R$15k claims after a raise to R$50k meant for one approved R$45k claim, and the approved claim then fails. Under ADR 0038 decision 7 the raise is a loosening and waits `config_delay_secs` with a veto, but once active it opens the same room.

No ADR or review gives a reason to check approved payments against the cap. ADR 0012 already exempted its admin payment path from the operator's caps; ADR 0019 and ADR 0021 describe the cap as the bound on a compromised operator.

## Decision

1. **`max_claim_per_period` is the budget for automatic claim payments**: payments the operator makes alone, at or below `max_claim_per_call`. The protocol admin sets it to suit the reserve's scale and market conditions, and keeps it tight.
2. **Every claim payment, approved or automatic, is booked in the 31-day window** (`claim_day_buckets`).
3. **Only unapproved payments are checked against the cap.** `pay_claim` rule 5 becomes: roll the window to today; unless `filing.approved_amount == amount`, require `Σ claim_day_buckets + amount ≤ max_claim_per_period` (`ClaimPeriodCapExceeded`). An approved payment is not refused by the period cap and is still added to today's bucket.
4. **Every other rule still applies to an approved payment**: the exact amount (rule 2), the per-call approval match (rule 4), the post-adjustment approval (rule 4b), the destination, liquid BRS and the frozen-reserve check. Rule 8 is unchanged: no coverage, mode or pause check.
5. **No cap raise for a large claim.** `/admin` no longer bundles a `max_claim_per_period` raise with `approve_claim`; the approval alone pays the claim.

No account, field, error or event changes; the IDL is unchanged.

## Consequences

- **A raise is always about automatic room.** Paying a large approved claim never needs a cap raise, so a raise is a deliberate decision about how much the operator may pay alone, and never opens room the operator key can use for an approved claim's sake. This closes A2-F-R1-2.
- **The bound on a compromised operator holds as documented.** Unapproved payments in any 31 UTC days stay within `max_claim_per_period`, counting approved payments in the same window, so approved payments only ever shrink the operator's room.
- **Liveness trade-off.** After a large approved payment the window may sit above the cap. Automatic claims then stay blocked until the window slides past the payment, up to 31 days, unless the protocol admin re-tunes the cap (a loosening: 48 h with veto under ADR 0038 decision 7). A simulation at 97 leases with a R$39.6k approved claim measured a mean block of 16 days (p95 27). Only one loosening can be pending per config (ADR 0038 decision 7), so an unrelated loosening already pending blocks a reactive cap raise until it activates, expires or is cancelled. Meanwhile MUTAV pays landlords bank-first and the reserve reimburses `payments_account` later (ADR 0021 decision 6); that float is MUTAV's, sized by the claims paid during the pause. The protocol admin may also approve an individual claim during the pause, which then pays.
- **Approvals at or below the per-call cap now matter.** ADR 0021 decision 8 said such an approval has no effect at payment. It now lets that payment skip the period cap. An approval still binds one amount and one revision: an approval of any other amount skips nothing, and `amend_claim` and `refile_claim` must reset `approved_amount` when they ship (ADR 0021 decision 4), so an amended claim is capped again.
- **Approved outflow is not capped by the program.** It is bounded by an operator filing, the protocol admin's approval of each exact amount (Squads time lock), the leg's remaining cover and liquid BRS, and it pays only `payments_account`. Before this ADR a payment that did not fit the window also needed a cap raise, which ADR 0038 decision 7 delays 48 h with a veto by the pauser or a guardian; that second, vetoable step is gone for approved payments. What remains is off-chain: the governance watch flags every open Squads proposal, and `verify-proposal` lists each approval and the total before members sign.
- **Program.** One condition in `pay_claim` rule 5. The skip is conditioned on the approval (`approved_amount == amount`, non-zero because rule 2 refuses a zero amount), not on the amount being above `max_claim_per_call`, so an approval at the per-call cap or one required by rule 4b skips the cap too. Tests: an unapproved payment over the cap is refused; an approved payment above `max_claim_per_call` pays when the window plus the amount exceeds the cap and is added to the window; after it, an unapproved payment is refused until the window slides past it; an approved payment still meets every other rule; `pay_claim_is_never_refused_for_coverage` stays green.
- **Spec.** §5.4 `pay_claim` rule 5 and `approve_claim`, §8 (the cap row and the operator-cap paragraph), invariant 27.
- **App.** The `/operator` and `/admin` cap previews (`claimCapRefusal`) and the copy that says approved payments are checked against the 31-day cap follow in a separate change.

## Alternatives considered

- **(B) A separate operator-alone budget with a second ring** (audit #2's proposal: `max_unapproved_per_period`). Keeps approved payments under `max_claim_per_period` and adds a second cap for unapproved ones. It needs a new `Caps` field and two numbers to tune, and a large claim still needs a raise of the outer cap. Rejected: the same bound with more state.
- **(C) Accept the finding and lower the cap right after paying.** A procedure, not a rule: the room stays open for the raise's lifetime, and lowering is one more proposal that can be late. Rejected.
- **(D) The approval carries its own headroom.** `approve_claim` would reserve room in the window for its amount. It ties approval to the window at approval time, which ADR 0021 decision 8 avoids, and needs state per approval. Rejected.

## References

- ADR 0012, ADR 0019, ADR 0020, ADR 0021 (decisions 2, 5, 6 and 8), ADR 0038 decision 7.
- Audit #2, finding F-R1-2; issue [#107](https://github.com/mutav-finance/mutav-protocol-solana/issues/107).
- Spec §5.4, §8, invariant 27.
