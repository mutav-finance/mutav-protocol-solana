# Design review: `adjust_cover` (2026-11-28)

- **Scope:** branch `feat/adjust-cover` before its PR: [ADR 0032](../decisions/0032-yearly-rent-adjustment-raises-cover.md), the `adjust_cover` instruction, the `Caps.max_cover_adjust_bps` and `Guarantee.cover_adjusted_at` carves, `ConfigParam::MaxCoverAdjustBps` (field 113), the `CoverAdjusted` event and three errors.
- **Method:** two independent adversarial reviews. One reviewed the code against [spec](../spec.md) and the existing operator instructions. The other compared the design with rent-indexation and rent-guarantee practice in other countries ([research page](../research/rent-adjustment-and-cover.md)). Following the project's review rule, each finding comes with a proposed fix.
- **Status:** internal, pre-PR. Not an audit.

## Findings

| ID | Severity | Finding | Proposed fix | Disposition |
|---|---|---|---|---|
| H1 | High | The off-chain stack did not know variant 14 / field 113. The generated client was stale, so CI's client-diff check fails. The proposal decoder would show the change as undecodable. The config diff, `ExpectedCaps`, the devnet expected state and the governance watch would never flag a change, although the ADR says they alert. | Regenerate the client. Add field 113 to `FIELD`, `LOOSER_WHEN_HIGHER` and `FLAG_ANY_CHANGE` (0 → non-zero turns adjustments on), and to the expected state, the watch and the decode tests. | **Fixed** in this PR: client regenerated, field 113 in the config diff, decoder, `ExpectedCaps`, devnet expected state and watch, with tests |
| H2 | High | Only `open_claims == 0` was checked. After a paid claim, `open_claims` returns to 0, and the cover of a lease already proven delinquent could be raised. | Refuse when `default_paid` or `exit_paid` is non-zero (`GuaranteeHasPayments`). | **Fixed** (f5e440e), with tests on both legs |
| M1 | Medium | Front-running. The operator learns of missed rent first. It can adjust and file in one transaction, and a payment under `max_claim_per_call` needs no admin approval. | A claim filed within 30 days of an adjustment needs `approve_claim` for the exact amount. No new account bytes. | **Resolved by design** (2026-11-30, decision A): the adjustment waits 48 h, and a claim filed during the delay blocks the finalize |
| M2 | Medium | Drift. `cover_adjusted_at = now` and a 365-day minimum let each late adjustment push every later one back, so cover falls a year behind over time. The first year after registration is locked, which protects nothing (registration already sets any cover up to the cap) and blocks leases taken over mid-term. | Anchor to the anniversary with a 30-day window (founder input, 2026-11-29). The first adjustment may happen any time and fixes the anniversary. | **Fixed** in this PR: `cover_anniversary_at` anchor and 30-day window; the missed-window rule (lost, recommended) kept as built |
| M3 | Medium | The spec contradicts the code. §2 rule 7 and §3.5 say no instruction changes the valor afiançado. Invariant 19 says the ceiling is fixed. Invariant 18 lists only register as a source of cover. The `_reserved` sizes and the carved-field lists in §3 and §14 are stale. §5.2, §8, §9 and the error list lack the new items, and §12 Q22 is not updated. When ADR 0012's `contract_cap_hash` lands, `adjust_cover` must rotate it. | Rewrite those sections in this PR, and note the `contract_cap_hash` rotation in ADR 0032. | **Fixed** in this PR |
| L1 | Low | A compromised operator can raise every eligible guarantee by the cap in one block, Σ cover × cap. That uses up free capital, which blocks redemption fills and new registrations. Register can already do this, but this way is quieter. | The PC-43 "new cover per period" cap, counting both register and adjust. | **Deferred** to PC-43 |
| L2 | Low | The cap has no freshness check. A stale high figure stays in force, and an operator can time adjustments to the month the cap is highest. | Carve `cover_adjust_cap_until: i64` from `Caps._reserved`, set it with the cap, and refuse after expiry. Alternatively, have the watch alert when the cap is older than 45 days. | **Resolved by design** (2026-11-30, decision C): `max_cover_adjust_until`, at most 45 days ahead; undated or expired = off |
| L3 | Low | `refs_hash` was overwritten and the event did not carry the old commitment. | Add `old_refs_hash` to `CoverAdjusted`. | **Fixed** (f5e440e) |
| P1 | Medium | The cap is the higher of IGP-M and IPCA, so a lease on IPCA can get IGP-M-sized raises (2021: about 37% against about 10%). | A cap per index with the index on the guarantee, or a single cap plus mutav-app enforcing each lease's own index. | **Open**: founder chose the max rule; mutav-app enforcement recommended |
| P2 | Medium | Agency and landlord collusion. An inflated reported rent raises cover by about 9× the increase for a small extra fee. | mutav-app computes the new cover from the lease's index formula. The reported rent only bounds it. A raise above the index needs a signed addendum and underwriting. | **Open**, off-chain (mutav-app) |
| P3 | Medium | Errors could not be corrected. A wrong value was locked for a year, which breaks the baseline rule that every operator registry action can be reversed by another operator action. | An operator correction inside the anniversary window, bounded below by the pre-adjustment cover, without moving the anniversary. An admin correction of a single guarantee is rejected: the admin never judges a single contract (ADR 0020). | **Resolved by design** (2026-11-30, decision D): cancel (operator, pauser or guardian) and propose again in the window; no admin correction |
| I1 | Info | Checked and fine: clock skew over a year; the `cover_adjusted_at == 0` sentinel; checked maths and `u128` for the cap step; per-leg floor rounding; zero legs; the 5,000 bps bound; the cap not in `NEEDS_REFRESH`; carve offsets and v1 decoding; appended variant, event and errors; `CapsInput` not extended (the cap starts at 0). | none | none |

## Tests added after the review

- A paid claim on either leg blocks every later adjustment.
- Claims after an adjustment use the new cover, up to the raised amount.
- `CLOSE_RELEASED` and `CLOSE_VOID` after an adjustment release the adjusted cover.
- The cap in force at each adjustment applies, compounding on the adjusted cover.
- Stepping the clock back never opens an early adjustment.
- The event asserts `old_refs_hash`.

## Tests added with the window (2026-11-29)

- The first adjustment at any time; the window's edges (the anniversary, its last second, 30 days after); one per window; a late adjustment does not move the next anniversary; a missed window is lost and not caught up; 28 calendar anniversaries across leap years; the clock stepping back never reopens a window.
- `max_cover_per_guarantee` lowered after registration.
- Guarantees adjusted until free capital runs out, then a redemption fill refused, and filled once a guarantee closes.
- idl-compat against the released IDL (`v1.0.0-devnet`): no incompatible change.

## Tests added with the delay and the dated cap (2026-11-30)

- A proposal moves nothing; finalize before, exactly at and after the delay; one pending adjustment at a time.
- A claim filed during the delay blocks the finalize (and still does once paid); a closed guarantee cannot finalize; finalize re-checks pause, under-coverage, a frozen reserve, free capital, a lowered or zeroed cap and a lowered per-guarantee cap.
- Cancel by the operator, the pauser and a guardian; refused for a stranger and the protocol admin; works while paused; a correction proposed again in the same window; no second adjustment in a window once finalized.
- An undated cap, a cap past its date (at proposal and at finalize), the 45-day bound, and a past date not blocking an unrelated `set_config`.
- The `remaining_cover_total` invariant with proposals and finalizes mixed in.
