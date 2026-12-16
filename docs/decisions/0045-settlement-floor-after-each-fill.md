# 0045 — The settlement floor is checked after each redemption fill

- **Status:** Accepted (2026-12-15), decided by Julia (founder). Amends ADR 0041 (decision 5 and its 2026-12-15 amendments: where the floor is measured in `fulfil_redeems`, and on which value) and ADR 0043 (inferred rules 8 and 9, and the `liquid_budget` formula of its design). Builds on ADR 0005 (a claim payment is never gated) and ADR 0019 (whole fills in strict order).
- **Scope.** Nothing live changes: the external slot is inert, and the floor applies only while it holds value.

## Context

The settlement floor is the least settlement asset a reserve keeps while its external slot holds value. The program applied it in two ways:

- `move_to_custody` checked the balance **after** the move, on the slot's **booked** value.
- `fulfil_redeems` took the floor from total assets **before** each fill, on the **counted** value, and paid only out of what was above it.

A fill lowers total assets too, so the second way kept back more than the floor asks. A simulation showed it: 901.98 in the settlement asset, 112 in the slot, a floor of 70%.

| Check | Largest single fill |
|---|---|
| Before the fill, on the counted value | 192.19 |
| After the fill, on the booked value | 640.64 |
| Before the fill, the same exit split into eight requests | about 604 in total |

The strict reading protected nothing, because the same money left when the holder split the request. As one request it did not fit, and it blocked the queue behind it.

## Decision

1. **The floor is checked on the result of each fill.** While the slot's booked value is above 0, a fill that pays `x` needs:

   ```text
   brs_after = brs_balance − x
   brs_after ≥ max( ceil((10_000 − max_held_bps) × (brs_after + slot.value) / 10_000),
                    provisions + max_claim_per_period )
   ```

   `move_to_custody` uses the same rule. It is a check, not a division: with a floor of 100% it refuses every fill while the slot holds value.
2. **On the booked value, never the counted one.** A stale slot counts 0. With the counted value, the share term would then ask for a share of the remaining balance alone, which always holds, and the floor would stop protecting its share exactly when the slot's value is in doubt. The same goes, in part, for a marked-down slot and one over its cap.
3. **Nothing else about a fill changes.** Free capital, the provisions (`liquid_budget = brs_balance − provisions`), `max_assets`, whole fills, strict order and the one valuation of the slot per batch are as before. A request under the floor stops the batch and waits; a call that fills nothing for that reason fails with `InsufficientLiquidBalance`, as before. `pay_claim` reads no floor. With no slot, or a slot whose booked value is 0, every result is the same as before.
4. **`max_held_bps` stays at or below the slot's `cap_bps`.** With `max_held_bps` at 30% and the cap at 20%, the fill of 640.64 above is allowed and leaves 261.34 beside a slot of 112. The cap then counts only 65.34 of it, and at the next valuation NAV falls by about 12% for those who stay. At or below the cap, the floor itself keeps the booked value within the cap after every fill.
5. **The deploy checks hold that rule, not the program.** The governance watch reports a live reserve that breaks it, and `verify-proposal` fails a proposal that would. A slot with a cap of 0 and `max_held_bps` at 0 passes. The program does not check it for two reasons:
   - The two values live in two accounts and change through different instructions. `set_reserve_config` does not take the slot, and its account list does not change (spec §14.4).
   - Lowering the cap reduces risk and must apply at once. A check in the program would refuse an emergency cut until `max_held_bps` was lowered too. `verify-proposal` asks for both in one proposal; both are tightenings.

## Consequences

- **One large exit is treated like the same amount in several requests,** up to the base unit that rounding the price down leaves in the reserve.
- **More can leave in one fill,** down to the floor itself. The external share of those who stay can reach `max_held_bps`. This is no promise of liquidity: a redemption still waits for free capital and for the protocol admin's fill.
- **It can be stricter than before.** When the booked value is well above the counted one and the balance is low, a fill that passed before now waits. With 30,000 left, 10,000 booked, a floor of 75% and a markdown of 100%, nothing leaves; before, 7,500 could. Posting the loss lowers the booked value and frees it.
- **What limits a holder who leaves before bad news** is unchanged: the time lock on every fill, `nav_bounds`, the NAV-move guard, the markdown, free capital and the provisions with the claim budget.
- **A claim payment can still push the slot over its cap,** since it is never gated. Decision 4 covers fills only.
- **Program:** `fulfil_redeems` and `coverage.rs`. No account, argument, event, error or layout changes.

## Alternatives considered

- **Leave it.** Conservative on paper only: splitting a request avoids it, and one large request blocks the queue. Two readings of one floor are also hard to audit. Rejected.
- **Move the check, keep the counted value.** In the example, a stale slot would let all 901.98 pass the share term. Rejected.
- **Partial fills at the head** (ADR 0010). Planned for later, with the exit fallback (ADR 0025), before any outside capital. They do not replace this change: with the old floor each partial fill would free a smaller slice than the last.
- **Skip a request that does not fit, or pay all requests pro rata.** Both give up strict order. Declined.

## References

- ADR 0041 decision 5 and its amendments; ADR 0043 inferred rules 3, 8 and 9.
- Spec §4, §5.5, §5.7 and §8.
