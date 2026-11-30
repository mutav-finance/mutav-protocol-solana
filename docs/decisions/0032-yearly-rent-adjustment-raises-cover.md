# 0032 — The yearly rent adjustment raises a guarantee's cover

- **Status:** Proposed (2026-11-28; anniversary window added 2026-11-29 after the [design review](../reviews/2026-11-28-adjust-cover-design-review.md), finding M2). Amends ADR 0006 ("a rent change that should raise cover requires an explicit operator action (not yet specified)") and resolves the rent-change part of spec §12 Q22 (`amend_guarantee`). Adds one operator instruction, one `ConfigParam` variant, three carved fields (one in `Caps`, two in `Guarantee`) and one event, and appends three errors. No existing layout offset, argument or account list changes.

## Context

A guarantee's cover is two absolute amounts, `default_cover` and `exit_cover`, fixed at registration from the rent and the product's multiples (ADR 0006). The rent itself stays with the operator (ADR 0019). Until now, no instruction could change the cover after registration.

Brazilian residential leases are readjusted once a year, on the anniversary, by the index the lease names (Lei 10.192/2001 art. 2 §1: an index clause with a period under one year is void; Lei 8.245/91 arts. 17–18). IGP-M and IPCA are the common indexes, and IGP-M reached about 37% over 12 months in 2021. A cover that never moves falls behind the rent it was sized from. After a few years the landlord holds less than the product's promise of 3 and 6 rents, and `coverage_required` understates the liability MUTAV means to carry.

How the market handles it (research, 2026-11-28):

- **Rent-guarantee insurance (SUSEP Circ. 587/2019, since replaced by 671/2022).** The cover follows the lease's index and timing. Changes the lease already provides for are followed by endorsement. Any other change needs acceptance, and a change reported after a claim has started is refused (Porto Seguro and Chubb general conditions).
- **Personal guarantor (Súmula 214, STJ).** They answer for indexation the contract already provides for, but not for a negotiated raise above it that they did not agree to.
- **Fintech guarantees (Loft/CredPago).** The agency reports the new rent each year. If it doesn't, the guarantee applies the higher of IGP-M and IPCA itself, so the cover stays a multiple of the rent.
- **Rent reductions.** None of the terms read lowers the limit automatically. A payment is still capped by the debt actually owed.

The mutav-app side is already decided (2026-11-22): the agency reports the adjustment, and it changes the rent and the guarantee fee at the signed rate, nothing else. Repricing a signed contract is a separate mechanism, used only at renewal.

## Decision

1. **New operator instruction `adjust_cover(id, args)`** with `args = { default_cover, exit_cover, refs_hash }`, the new absolute covers and a new salted commitment. It is signed by the operator.
2. **The cap is the inflation index, set by the protocol admin.** A new cap, `caps.max_cover_adjust_bps: u16`, is carved from the front of `Caps._reserved` and set by `set_config` through the appended variant `ConfigParam::MaxCoverAdjustBps(u16)` (field id 113). The protocol admin sets it to **the higher of the IGP-M and IPCA 12-month variation**, rounded down to the basis point, and updates it as the indexes are published. `validate_config` bounds it to `≤ MAX_COVER_ADJUST_BPS` (5,000 bps, a typo guard above the 2021 IGP-M peak). **`0` = adjustments off.** That is the value at upgrade and at `initialize`, so the feature starts closed.
3. **The operator signs within the cap.** An increase above the cap is refused (`CoverAdjustmentOutOfBounds`). The path for a larger negotiated raise is for the protocol admin to raise the cap through a Squads proposal, which is reviewed and time-locked like any `set_config`.
4. **Rules:**
   1. Not paused, normal mode, reserve not frozen, and not under-covered before the change. These are the same entry checks as `register_guarantee`, because an increase adds liability.
   2. The guarantee is `ACTIVE` (`GuaranteeNotActive`) and has no open claims (`OpenClaims`). An adjustment reported once a claim is open is not taken, the same rule the market applies.
   3. `max_cover_adjust_bps > 0` (`CoverAdjustmentOff`).
   4. **Anniversary window** (founder, 2026-11-29). The adjustment is anchored on the contract's anniversary, not on the last adjustment, and is valid only inside a 30-day window after it. The lease start date stays off-chain, so:
      - The **first** adjustment may happen at any time after registration, with no wait. Its time becomes `cover_anniversary_at`, the anchor. Registration already sets any cover up to the cap, so a first-year lock would protect nothing, and it would block leases taken over mid-term.
      - Every **later** adjustment needs some `k ≥ 1` with `anchor + k × COVER_ADJUST_INTERVAL_SECS ≤ now < anchor + k × COVER_ADJUST_INTERVAL_SECS + COVER_ADJUST_WINDOW_SECS` (365 and 30 days), and only once per window: `k` must be greater than the window index of `cover_adjusted_at` (`CoverAdjustTooSoon`, reused for "outside the window").
      - A late adjustment inside the window does not move the next anniversary, so cover no longer drifts a year behind (review M2). The 30-day window also absorbs the leap-day drift of a 365-day period: about 7 days after 28 years.
      - **A missed window is lost**: the next chance is the next window, still one capped step. This is the recommended default and still awaits a founder decision (B).
   5. **Per leg, increase only, within the cap.** `old ≤ new ≤ ⌊old × (10,000 + cap) / 10,000⌋` on each leg, computed in `u128` and rounded down (the reserve's favour). The new total is strictly greater than the old one (`CoverAdjustmentOutOfBounds`). A leg with zero cover stays at zero.
   6. The new total is `≤ caps.max_cover_per_guarantee` (`GuaranteeCapExceeded`).
   7. **Coverage post-condition.** `coverage_required` with `remaining_cover_total + Δ` is `≤ stable_assets` (`InsufficientFreeCapital`), where `Δ` is the increase.
5. **Effects:**
   - Both legs are set and `refs_hash` is replaced.
   - `cover_adjusted_at = now`, a new `i64` carved from the front of `Guarantee._reserved`. It is `0` on live accounts until their first adjustment.
   - `cover_anniversary_at = now` on the first adjustment only, a second `i64` carved right after it (`_reserved` 203 → 187). It never changes afterwards.
   - `remaining_cover_total += Δ`, and `coverage_required` is recomputed.
   - Paid amounts and provisions are untouched.
   - **Event** `CoverAdjusted { config, ts, id, old_refs_hash, refs_hash, old_default_cover, old_exit_cover, default_cover, exit_cover, remaining_cover_total, coverage_required }`.
6. **No decrease instruction.** Rents rarely fall in practice, and a claim payment is already capped by the debt owed, so a cover above the rent costs only coverage headroom. That headroom is released when the guarantee closes. A decrease can be added later as its own instruction if pilot data asks for one.
7. **`refs_hash` commits to the adjustment.** The new commitment covers the lease, the guarantee contract and the adjustment notice the agency reported. Anyone given the documents and the salt can match the new cover to them. The event carries the old commitment too (`old_refs_hash`).
8. **`contract_cap_hash` rotates with the cover.** When ADR 0012's `contract_cap_hash` is built, `adjust_cover` must take a new one and replace it, so the on-chain covers stay bound to the signed cap schedule (spec invariant 19).

## Consequences

- Cover keeps pace with the rent the way a fiador's liability and the regulated rent-guarantee products' limits do. `coverage_required` keeps tracking the real liability.
- The program still knows nothing about rents or indexes (ADR 0006). The operator computes the new covers. The protocol admin's cap bounds what a compromised operator key can add: at most one capped step per guarantee per anniversary window, and only while the reserve has free capital for it. The first adjustment may come early, but registration could already set that cover.
- **Trust in the cap.** The cap is a number the protocol admin posts, not an oracle. A wrong value is bounded by `MAX_COVER_ADJUST_BPS`. The governance watch alerts on any change of field 113 from the expected state, and the proposal decoder flags every `set_config` that writes it.
- **Leases on a lower index** (IPCA while IGP-M is higher) can still be adjusted by up to the higher of the two. The operator platform enforces each lease's own index, as it already does for pricing. The program only bounds the step.
- **A missed window is not caught up.** A lease whose window passed waits for the next anniversary and then takes one capped step. This is conservative, because cover can lag but never jump. The operator must adjust inside each window; mutav-app should schedule it from the anchor.
- **Legal (counsel).** The fiança is limited (CC 823), and its valor afiançado is the signed ceiling (spec §2 rule 7). The guarantee contract must say that the ceiling follows the lease's readjustment clause, so that a raised cover is the contract's own term and not an addendum the guarantor never agreed to (Súmula 214). Counsel must confirm the clause before the first adjustment on mainnet.
- **Invariants.** Invariant 18 gains one source: cover enters `remaining_cover_total` at registration and through `adjust_cover`, and leaves it only by payment or close. Invariant 19 now says the ceiling only rises, and only through `adjust_cover`. Spec §1 rule 7 and §3.5 no longer say no instruction changes the valor afiançado.
- **Audit surface.** One handler that mirrors `register_guarantee`'s gate and adds no account and no CPI other than the event.

## Open (founder decisions, not implemented)

- [ ] **A + D.** A pending adjustment with a ~48 h delay before it takes effect, or a 30-day `approve_claim` requirement on claims filed after an adjustment (review M1) plus an operator correction inside the window, bounded below by the pre-adjustment cover, without moving the anniversary (review P3).
- [ ] **B.** The missed-window rule. Implemented default: a missed window is lost, the next window takes one capped step.
- [ ] **C.** A valid-until date on the cap (`cover_adjust_cap_until`, carved from `Caps._reserved`), or a governance-watch alert when the posted cap is older than 45 days (review L2).
