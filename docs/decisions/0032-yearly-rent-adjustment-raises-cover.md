# 0032 — The yearly rent adjustment raises a guarantee's cover

- **Status:** Proposed (2026-11-28; anniversary window added 2026-11-29 after the [design review](../reviews/2026-11-28-adjust-cover-design-review.md), finding M2; the delay, veto and dated cap added 2026-11-30, founder decisions A, C and D). Amends ADR 0006 ("a rent change that should raise cover requires an explicit operator action (not yet specified)") and resolves the rent-change part of spec §12 Q22 (`amend_guarantee`). Adds three instructions (`adjust_cover`, `finalize_cover_adjustment`, `cancel_cover_adjustment`), two `ConfigParam` variants, eight carved fields (one in `Caps`, one in `VaultConfig`, six in `Guarantee`) and three events, and appends seven errors. No existing layout offset, argument or account list changes.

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

1. **New operator instruction `adjust_cover(id, args)`** with `args = { default_cover, exit_cover, refs_hash }`, the new absolute covers and a new salted commitment. It is signed by the operator, and it only **proposes** (decision 9).
2. **The cap is the inflation index, set by the protocol admin.** A new cap, `caps.max_cover_adjust_bps: u16`, is carved from the front of `Caps._reserved` and set by `set_config` through the appended variant `ConfigParam::MaxCoverAdjustBps(u16)` (field id 113), together with its date (decision 10). The protocol admin sets it to **the higher of the IGP-M and IPCA 12-month variation**, rounded down to the basis point, and updates it as the indexes are published. `validate_config` bounds it to `≤ MAX_COVER_ADJUST_BPS` (5,000 bps, a typo guard above the 2021 IGP-M peak). **`0` = adjustments off.** That is the value at upgrade and at `initialize`, so the feature starts closed.
3. **The operator signs within the cap.** An increase above the cap is refused (`CoverAdjustmentOutOfBounds`). The path for a larger negotiated raise is for the protocol admin to raise the cap through a Squads proposal, which is reviewed and time-locked like any `set_config`.
4. **Rules:**
   1. Not paused, normal mode, reserve not frozen, and not under-covered before the change. These are the same entry checks as `register_guarantee`, because an increase adds liability.
   2. The guarantee is `ACTIVE` (`GuaranteeNotActive`) and has no open claims (`OpenClaims`). An adjustment reported once a claim is open is not taken, the same rule the market applies.
   3. `max_cover_adjust_bps > 0` (`CoverAdjustmentOff`), and the cap's date has not passed (decision 10).
   4. **Anniversary window** (founder, 2026-11-29). The adjustment is anchored on the contract's anniversary, not on the last adjustment, and is valid only inside a 30-day window after it. The lease start date stays off-chain, so:
      - The **first** adjustment may happen at any time after registration, with no wait. Its time becomes `cover_anniversary_at`, the anchor. Registration already sets any cover up to the cap, so a first-year lock would protect nothing, and it would block leases taken over mid-term.
      - Every **later** adjustment needs some `k ≥ 1` with `anchor + k × COVER_ADJUST_INTERVAL_SECS ≤ now < anchor + k × COVER_ADJUST_INTERVAL_SECS + COVER_ADJUST_WINDOW_SECS` (365 and 30 days), and only once per window: `k` must be greater than the window index of `cover_adjusted_at` (`CoverAdjustTooSoon`, reused for "outside the window").
      - A late adjustment inside the window does not move the next anniversary, so cover no longer drifts a year behind (review M2). The 30-day window also absorbs the leap-day drift of a 365-day period: about 7 days after 28 years.
      - **A missed window is lost**: the next chance is the next window, still one capped step.
      - With the delay (decision 9), "adjusted" means finalized: `cover_adjusted_at` takes the proposal's time at finalize, so a delay never pushes a window, and a cancelled proposal does not use one up.
   5. **Per leg, increase only, within the cap.** `old ≤ new ≤ ⌊old × (10,000 + cap) / 10,000⌋` on each leg, computed in `u128` and rounded down (the reserve's favour). The new total is strictly greater than the old one (`CoverAdjustmentOutOfBounds`). A leg with zero cover stays at zero.
   6. The new total is `≤ caps.max_cover_per_guarantee` (`GuaranteeCapExceeded`).
   7. **Coverage post-condition.** `coverage_required` with `remaining_cover_total + Δ` is `≤ stable_assets` (`InsufficientFreeCapital`), where `Δ` is the increase.
5. **Effects** (at finalize, decision 9):
   - Both legs are set and `refs_hash` is replaced.
   - `cover_adjusted_at = pending_at`, a new `i64` carved from the front of `Guarantee._reserved`. It is `0` on live accounts until their first adjustment.
   - `cover_anniversary_at = pending_at` on the first adjustment only, a second `i64` carved right after it. It never changes afterwards.
   - `remaining_cover_total += Δ`, and `coverage_required` is recomputed.
   - Paid amounts and provisions are untouched.
   - **Event** `CoverAdjusted { config, ts, id, old_refs_hash, refs_hash, old_default_cover, old_exit_cover, default_cover, exit_cover, remaining_cover_total, coverage_required }`.
6. **No decrease instruction.** Rents rarely fall in practice, and a claim payment is already capped by the debt owed, so a cover above the rent costs only coverage headroom. That headroom is released when the guarantee closes. A decrease can be added later as its own instruction if pilot data asks for one.
7. **`refs_hash` commits to the adjustment.** The new commitment covers the lease, the guarantee contract and the adjustment notice the agency reported. Anyone given the documents and the salt can match the new cover to them. The event carries the old commitment too (`old_refs_hash`).
8. **`contract_cap_hash` rotates with the cover.** When ADR 0012's `contract_cap_hash` is built, `adjust_cover` must propose a new one and `finalize_cover_adjustment` replace it, so the on-chain covers stay bound to the signed cap schedule (spec invariant 19).

9. **A pending adjustment with a delay and a veto** (founder, 2026-11-30, decisions A and D).
   - `adjust_cover` checks rules 1–7, refuses when an adjustment is already pending (`AdjustmentPending`), records it in `pending_default_cover`, `pending_exit_cover`, `pending_refs_hash` and `pending_at` (56 bytes carved after `cover_anniversary_at`, `Guarantee._reserved` 187 → 131; the 88 bytes of the ADR 0012 lifecycle fields still fit) and emits `CoverAdjustmentProposed`. Covers and coverage do not move.
   - **`finalize_cover_adjustment(id)`**, permissionless, applies it once `now ≥ pending_at + COVER_ADJUST_DELAY_SECS` (48 hours; `AdjustmentNotReady`) and while `now < pending_at + COVER_ADJUST_WINDOW_SECS` (`AdjustmentExpired`, appended after the independent review of #129). The 30-day lifetime keeps a stuck proposal from being finalized in a later window, which would set `cover_adjusted_at` to the old window and allow a second capped step within days. An expired proposal still blocks a new one until it is cancelled. It re-checks rules 1–3 and 5–7 against the state then, so a claim filed during the delay, a closed guarantee, a pause, under-coverage, a cap lowered or expired, or free capital used up all block it. It then applies the effects of decision 5, clears the pending fields and emits `CoverAdjusted`.
   - **`cancel_cover_adjustment(id)`**, signed by the operator, the pauser or a guardian and never paused, clears the pending fields and emits `CoverAdjustmentCancelled { config, ts, id, by, refs_hash }`. `close_guarantee` also clears a pending adjustment, for both reasons, and emits the same event with `by` the operator (audit #3 E-R1-2). The protocol admin is not on the list: it never judges a single contract (ADR 0020).
   - **Front-running** (review M1): a claim filed during the delay makes the finalize fail on `open_claims`, and after it is paid, on the paid amounts. The delay alone does not stop a finalize, a filing and a payment in one transaction; the post-adjustment approval below does (see "Since audit #3").
   - **Correction** (review P3, decision D): cancel and propose again inside the same window. It works because `cover_adjusted_at` moves only at finalize. The floor of a correction is the pre-adjustment cover, which is still the stored cover.
10. **The cap has a date** (founder, 2026-11-30, decision C). `VaultConfig.max_cover_adjust_until: i64` is carved from the front of `VaultConfig._reserved` (411 → 403; not from `Caps`, whose padding keeps 24 bytes for PC-43) and set through the appended `ConfigParam::MaxCoverAdjustUntil(i64)` (field id 114, numbered next to 113 although it is a top-level field). `validate_config` bounds it to `0 ≤ until ≤ now + MAX_COVER_ADJUST_VALIDITY_SECS` (45 days). Proposal and finalize both need `now ≤ until` (`CoverAdjustmentCapExpired`), so a stale index stops working by itself, and a cap posted without a date (`0`) keeps adjustments off. A past date never blocks an unrelated `set_config`.

## Consequences

- Cover keeps pace with the rent the way a fiador's liability and the regulated rent-guarantee products' limits do. `coverage_required` keeps tracking the real liability.
- The program still knows nothing about rents or indexes (ADR 0006). The operator computes the new covers. The protocol admin's cap bounds what a compromised operator key can add: at most one capped step per guarantee per anniversary window, and only while the reserve has free capital for it. The first adjustment may come early, but registration could already set that cover. Every step is public for 48 hours before it counts, and the pauser or any guardian can veto it.
- **Trust in the cap.** The cap is a number the protocol admin posts, not an oracle. A wrong value is bounded by `MAX_COVER_ADJUST_BPS`, and a stale one expires within 45 days. The governance watch alerts on any change of fields 113 and 114 from the expected state, and the proposal decoder flags every `set_config` that writes field 113, or that dates the cap or lengthens its date.
- **Leases on a lower index** (IPCA while IGP-M is higher) can still be adjusted by up to the higher of the two. The operator platform enforces each lease's own index, as it already does for pricing. The program only bounds the step.
- **A missed window is not caught up.** A lease whose window passed waits for the next anniversary and then takes one capped step. This is conservative, because cover can lag but never jump. The operator must adjust inside each window; mutav-app should schedule it from the anchor.
- **Legal (counsel).** The fiança is limited (CC 823), and its valor afiançado is the signed ceiling (spec §2 rule 7). The guarantee contract must say that the ceiling follows the lease's readjustment clause, so that a raised cover is the contract's own term and not an addendum the guarantor never agreed to (Súmula 214). Counsel must confirm the clause before the first adjustment on mainnet.
- **Invariants.** Invariant 18 gains one source: cover enters `remaining_cover_total` at registration and through `finalize_cover_adjustment` (a pending proposal adds nothing), and leaves it only by payment or close. Invariant 19 now says the ceiling only rises, and only through a finalized adjustment. Spec §1 rule 7 and §3.5 no longer say no instruction changes the valor afiançado.
- **Audit surface.** Three small handlers sharing one step check (`check_step`) that mirrors `register_guarantee`'s gate. No new account type and no CPI other than the events.
- **Operator compromise.** A revoked operator's pending proposals stay finalizable by anyone. Runbook: revoke the operator and pause, cancel each pending proposal (the pauser or a guardian can), then unpause. No finalize passes while paused.
- **Operations.** Each adjustment takes two transactions, a proposal and a finalize at least 48 hours later; mutav-app (or any keeper) sends the finalize. The protocol admin must re-post the index, with a new date, at least every 45 days while adjustments are wanted. A correction must land within the 48 hours: from `ready_at` anyone can finalize, and decision 6 rules out a decrease, so a wrong proposal inside the cap stays until the guarantee closes (audit #3 NEW-R1-3). mutav-app re-verifies each proposal against the lease index before `ready_at`, and the governance watch diffs each `CoverAdjustmentProposed` against the operator's expected value.

## Since audit #3

[Internal audit #3](../reviews/2026-12-internal-audit-3.md) found that decision 9's front-running statement was wrong (NEW-R1-1). The finalize is permissionless, so 48 hours after the proposal the operator could send `finalize_cover_adjustment`, `file_claim` and `pay_claim` in one transaction: the finalize passes because no claim exists yet, and a payment up to `max_claim_per_call` needed no approval. The claim caps still bounded it, but the raised cover could be claimed with no protocol-admin signature.

The fix changes what `pay_claim` gates (spec §5.4 rule 4):

- A filing with `filed_at < cover_adjusted_at + COVER_ADJUST_CLAIM_COOLDOWN_SECS` (60 days) on a guarantee with `cover_adjusted_at != 0` pays only the amount the protocol admin approved (`approved_amount == amount`, the ADR 0021 path), at any amount (`ClaimNeedsApproval`, appended).
- `cover_adjusted_at` is the proposal time and a finalize lands at most 30 days after it, so the cooldown runs at least 30 days past any finalize. It cannot move while a claim is open, because a finalize needs `open_claims == 0`.
- No new bytes: it reads `Guarantee.cover_adjusted_at` and `ClaimFiling.filed_at`.
- Payment liveness is unchanged. The protocol admin approves through `approve_claim`, which is never paused and never coverage-gated, and MUTAV may still pay bank-first while the approval waits (ADR 0021). It adds an approval, not a coverage check: `pay_claim` is still never coverage-gated.

## Decisions and what remains

- [x] **A + D** (founder, 2026-11-30). A pending adjustment with a 48-hour delay and a veto by the pauser or a guardian; a correction is cancel and propose again in the window (decision 9).
- [x] **B.** A missed window is lost, the next window takes one capped step (the recommended default, kept as implemented; not reopened on 2026-11-30).
- [x] **C** (founder, 2026-11-30). A valid-until date on the cap, at most 45 days ahead (decision 10).
- [ ] **Enable gates** (audit #3 NEW-R3-6). Field 113 stays `0` until all three have landed: (a) the governance watch's pending-adjustment check (`scripts/governance/lib/checks.ts`, [governance watch](../security/governance-watch.md)); (b) the `bun run cancel-cover-adjustment` command for the pauser or a guardian (Ledger), and the `/admin` compose path; (c) the [veto runbook](../security/incident-response.md#veto-a-cover-adjustment) (detect, decode, cancel, verify). All three ship with PR #129; the box is ticked when the watch runs them on the target cluster and a cancel has been rehearsed there.
- [ ] **Counsel.** Confirm the guarantee contract's readjustment clause (see Legal above) before the first adjustment on mainnet.
