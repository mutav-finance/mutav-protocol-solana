# 0041 — Multi-asset reserves by default

- **Status:** Accepted (2026-12-15), decided by Julia (founder). Proposed (2026-12-15). Two founder questions stay open (in decisions 9 and 11); until each is decided, the text as written applies. The floor's base (decision 5) is decided before level 2 is built. Amends ADR 0002 (an asset can also be held directly or sit in external custody, beside the adapter), ADR 0018 ("BRS only" becomes "settlement asset BRS, every other slot empty") and ADR 0033 (`reserve_mint` is the reserve's settlement asset). Accepts the asset-generic parts of ADR 0027 (decisions 1 to 3, the already-decided decisions 4 and 8, and amendment decisions A1, A2 and A7) and replaces its decision 7 with ADR 0038 decision 7. Builds on ADR 0004 (internal accounting), ADR 0005 (the coverage gate never blocks a claim payment), ADR 0024 (unsolicited money) and ADR 0026 (`adapter_count` and a bitmap carved at 0; per-asset state in its own account). No economic behaviour changes in this binary: only the settlement asset is live. Amended 2026-12-15 by the build of ADR 0043: the seam and the external kind are built, inert, and the floor's base is decided (see [Amendments (2026-12-15)](#amendments-2026-12-15-the-seam-and-the-external-kind-are-built)). Confirmed 2026-12-15 by Julia (founder): the floor's second term (decision 5) as built, `provisions + max_claim_per_period`; the lead-time multiplier is not built. Amended 2026-12-15 by [ADR 0045](0045-settlement-floor-after-each-fill.md): `fulfil_redeems` checks the floor (decision 5) after each fill, on the slot's booked value.
- **Founder-decided** (Julia, 2026-12-15): the settlement asset is BRS on the pilot and fixed for the life of a reserve (decision 2); the Rust fields `adapter_count` and `adapter_bitmap` keep their names, and the rename is in meaning, in docs and comments (decision 3); the *external* slot kind is named now and stays unusable until ADR 0043 is built and its open parameters are set (decision 4); other assets count at par for NAV and at a haircut only in the coverage gate, which counts every asset (decision 6). The floor's second term was confirmed after acceptance, the same day. Still open: the ADR 0027 split and the queue-wait link (see *Open questions*).
- **Gate.** Accepted, or replaced, before the freeze tag and the external audit, because it fixes names, seed prefixes and padding earmarks that the frozen layout carries.
- **Spec.** The implementing PR edits [`spec.md`](../spec.md) together with the code. The sections it changes are listed under *Consequences*.

## Context

Founder direction: "one reserve holding several assets should be the default".

- **The pilot reserve holds BRS only** (ADR 0018). Other assets were designed to arrive through adapter programs (ADR 0002, ADR 0027, Proposed).
- **The binary is already shaped for more than one asset.** `ReserveConfig.adapter_count` and `adapter_bitmap` exist and are both 0 ([`reserve.rs:51-52`](../../programs/mutav/src/state/reserve.rs#L51-L52)). The `"adapter_state"` seed prefix is reserved ([`constants.rs:100`](../../programs/mutav/src/constants.rs#L100)). `refresh`, both fills and the `Foreign` branch of `return_unsolicited` refuse with `FeatureNotSupported` when `adapter_count ≠ 0` ([`capital/mod.rs:139`](../../programs/mutav/src/instructions/capital/mod.rs#L139), [`unsolicited.rs:491`](../../programs/mutav/src/instructions/admin/unsolicited.rs#L491)). `reserve_mint` is immutable per reserve (spec §3.1).
- **After the freeze, state is added only by carving `_reserved` or by new accounts** (spec §14.2). Naming the slots, the seeds and the carves now costs no bytes and no instruction. Deciding them later risks a layout change.
- **Inline slots would not fit.** Eight slots of about 80 bytes are about 640 bytes; `ReserveConfig` has 148 bytes spare (496 `_reserved` less 348 earmarked, spec §14.2). So a slot is a PDA.
- **An adapter is not the only way to hold an asset.** A second BRL stablecoin can sit in a token account the reserve owns: no adapter program, no CPI, no venue. Assets can also sit in custody outside the program, the pattern OnRe uses for its collateral ([OnRe as a comparable](../research/onre-comparable.md)). ADR 0002 and ADR 0027 describe only the adapter.
- **Claims are payable only in liquid BRS.** `pay_claim` pays from the `reserve` BRS account and is never refused for coverage or pause (ADR 0005, ADR 0020).
- **Spreading across issuers protects NAV, not claims.** `pay_claim` refuses with `ReserveFrozen` when the settlement account is frozen ([`pay_claim.rs:237`](../../programs/mutav/src/instructions/operator/pay_claim.rs#L237)). A freeze of BRS still stops claim payments however many other assets the reserve holds.
- **ADR 0033 already allows one reserve per coin** with no program change, at the cost of split capital (ADR 0033 decision 11).

Two levels are used below. **Level 1** is this ADR: the rule, the names and the reservations, with only the settlement asset live. **Level 2** is a second asset that holds value, under ADR 0042 (held stablecoins), ADR 0027 (adapters) or ADR 0043 (external holdings).

## Decision

### 1. Every reserve is multi-asset by design

A reserve is one **settlement asset** plus up to 8 **asset slots**. A reserve whose slots are all empty, like the pilot, is the same design with nothing enabled, not a different kind of reserve.

### 2. The settlement asset

- The settlement asset is `reserve_mint`, fixed by `init_reserve` for the life of the reserve. On the pilot it is BRS. The on-chain field keeps its name. Decided by Julia (founder), 2026-12-15.
- **Claim payments, redemptions, guarantee fees and MUTAV's fee take use only the settlement asset.** So do issuer income (ADR 0017) and unsolicited bookings (ADR 0024). The `claims`, `pending_redemptions`, treasury, payments, income-inbox and `unsolicited` accounts stay settlement-only.
- A reserve that needs another settlement asset is a new reserve (ADR 0033), with capital moved to it. A mutable settlement asset would be a migration. How the guarantee book reaches a new reserve is under *Consequences*.

### 3. Asset slots

- `ReserveConfig.adapter_count` and `adapter_bitmap` now mean the count and the bitmap of **enabled asset slots**, of any kind. The bytes do not move. Bit `k` is slot `k + 1`; slot 0 is the implicit settlement asset. The bitmap is 8 bits wide, so a reserve has at most 8 slots beside the settlement asset (`MAX_ADAPTERS = 8`).
- **The Rust and IDL field names stay** `adapter_count` and `adapter_bitmap`. Decided by Julia (founder), 2026-12-15. The rename is in meaning: docs and code comments say asset slots. A rename to `asset_count` and `asset_bitmap` would change the IDL and the generated client for no change in bytes or behaviour, and the `idl-compat` check reports a renamed field as "moved, renamed or removed". An upgrade that changes the IDL anyway may carry the rename; it is free only until the first `v2+` release tag, when `idl-compat` becomes active.
- Each slot is described by its own PDA, never by fields inside `ReserveConfig`.
- A new slot starts inert: caps 0 and inputs disabled (ADR 0027 decision 1). Enabling it is a separate, delayed step (decision 9).

### 4. Three slot kinds, named now

The slot account stores its kind as a `u8` constant (spec §14.2 R2). The three kinds are named in this ADR so that a later kind needs no layout change.

| Kind | What it is | How its value is known | Rules | Status |
|---|---|---|---|---|
| **Held** | A token account the reserve owns, holding another asset directly. No CPI | Tracked units, valued by the program within bounds | ADR 0042 (accepted, not built) | Not built |
| **Adapter** | A position reached through a pinned adapter program acting through its own capped sub-authority | Tracked units × a price the program reads and bounds | ADR 0002, ADR 0027 | Not built |
| **External** | Assets in custody outside the program | A value posted by the protocol admin and attested by a third party, within bounds | ADR 0043 (accepted) | Built, inert (2026-12-15) |

- **Slot accounts.** A held slot at `["asset_state", reserve_config, mint]`; an adapter slot at `["adapter_state", reserve_config, adapter_program_id]` (spec §3.9). Both share the bitmap. The external slot's account reuses the `"asset_state"` prefix; its other seeds are set when ADR 0043 is built, and any further prefix is reserved then (reserving a prefix later needs no layout change). Built on 2026-12-15: `["asset_state", reserve_config, "external"]`.
- **Kind values.** Suggested: `HELD = 1`, `ADAPTER = 2`, `EXTERNAL = 3`, so that a zeroed byte names no kind (the rule ADR 0026 set for leg and role ids). The sources name the kinds, not their values. No code in this binary uses them; the upgrade that builds the first slot account pins them. Pinned on 2026-12-15: `EXTERNAL = 3`.
- **The external kind is named now.** Decided by Julia (founder), 2026-12-15. ADR 0043 is accepted and not built: until it is built and its open parameters are set, no instruction can create an external slot. Built on 2026-12-15: `add_external_slot` creates it inert (see *Amendments*).

### 5. The settlement floor

The settlement floor is the least settlement asset the reserve keeps while any slot holds value:

```text
settlement_floor = max( ceil(min_settlement_bps × stable_assets / 10_000),
                        provisions + max_claim_per_period )
```

- The first term is a share of stable assets (ADR 0018). Once a slot holds value, `stable_assets` has a par value and a haircut value (decision 6); which one the floor uses is open, to be decided before level 2 is built (decided 2026-12-15: par; see *Amendments*). The second is in reais and follows the claim book: both inputs are on-chain, and `max_claim_per_period` bounds what the operator can pay alone in any 31 days (ADR 0027 decision 2, the issue #30 form; ADR 0039).
- For a slot whose asset needs more than 31 days to become the settlement asset, the second term is `provisions + max_claim_per_period × max(1, ceil(exit_lead_time_secs / 31 days))`, with the longest lead time among slots that hold value (ADR 0027 decision 2). With a lead time up to 31 days it is the formula above.
- **Where it is enforced** (each with the instruction that needs it):
  - `fulfil_redeems` refuses a fill that would take the settlement balance below the floor while any slot holds value. The request waits. Decided by the founders on 2026-10-10.
  - Every move that spends the settlement asset into a slot is checked **after** the move (ADR 0027 A7).
  - A deposit fill in another asset is checked against the share term (design pass).
  - A move **into** the settlement asset is never blocked by the floor, a band or a cap (ADR 0027 A7).
- **It is never enforced on `pay_claim`.** `pay_claim` reads no floor, no other asset and no price. A claim payment may take the settlement balance below the floor.
- A balance below the floor emits a warning event and marks a move back as due. It moves nothing by itself. Raising `max_claim_per_period` is never refused because of the floor.
- **This binary stores no floor.** While every slot is empty the floor is 100% by construction (ADR 0026). The stored field is earmarked (decision 8) and carved by the first upgrade that enables a slot. Carved on 2026-12-15 as `max_held_bps` (see *Amendments*).

### 6. Valuation

- `stable_assets = settlement balance + held_value`, where `held_value` is the value of every enabled slot. In this binary `held_value = 0`.
- **The program values what it tracks** (ADR 0004; ADR 0027 decision 1). A slot never reports a value the program books. ADR 0043 accepts one bounded exception, for one capped external slot (built, inert, 2026-12-15).
- **Every slot is present at every gate.** An instruction that computes `stable_assets` receives the state of every enabled slot, and their number equals the count. A missing or extra account refuses the call.
- **Isolation.** A frozen or unreadable slot counts 0. It never makes the valuation of the others revert. An asset marked down by a raised haircut is not zeroed: it counts at that haircut (ADR 0042 decision 5).
- **Two values per slot.** Decided by Julia (founder), 2026-12-15. A **haircut** is a percentage cut applied to an asset's value for prudence.
  - **NAV (the share price) counts other assets at par**, never above it. If NAV used the haircut, every deposit or rebalance at 1:1 would move NAV per share by the haircut.
  - **The coverage gate counts every asset, each at its haircut.** The settlement asset's haircut is 0.
  - **Liquidity for claims is protected by the settlement floor** (decision 5), not by the coverage gate.
  - An asset marked down in an emergency (decision 9) is marked down for NAV too, so no one enters or leaves at a stale value (ADR 0027 decision 8).
  - The program therefore keeps two totals for the slots, a par total and a haircut total; see decision 8.

### 7. Only the settlement asset is live

*Amended 2026-12-15 for the external kind by the build of ADR 0043; see Amendments. The text below is the level-1 decision.*

- No instruction in this binary sets a bit in the bitmap or creates a slot account.
- `refresh`, `fulfil_deposits`, `fulfil_redeems` and the `Foreign` branch of `return_unsolicited` keep refusing with `FeatureNotSupported` when the count is not 0.
- The helper `split_adapter_accounts` keeps its name (it is internal) and that refusal; its comment now says asset slots.
- No `held_value` input is added to `coverage_snapshot` or `CoverageInputs`. A field fixed at 0 would change the client's math mirror and the shared test vectors for nothing; the first upgrade that enables a slot adds it.

### 8. Reserved seed prefixes and padding earmarks

No layout reset. Seed prefixes are reserved now; fields are **earmarked** in spec §14.2 now and carved by the upgrade that needs them. Every carve is zero-safe (spec §14.1).

**Seed prefixes** added to `RESERVED_SEED_PREFIXES` (8 before this ADR, 11 with it), with the collision test extended (spec §14.7; `seeds_are_prefix_free` now counts 23 + 11 + 4). A bare `"asset"` is never reserved: it would prefix all three.

| Prefix | Planned use |
|---|---|
| `"asset_state"` | The slot account of a held asset, `["asset_state", reserve_config, mint]` |
| `"asset_vault"` | The token account holding that asset, `["asset_vault", reserve_config, mint]` |
| `"asset_escrow"` | That asset's pending deposits, `["asset_escrow", reserve_config, mint]` |

**Padding earmarks**, from the design pass:

| Account | Field | Bytes | Taken from | Spare after |
|---|---|---|---|---|
| `ReserveConfig` | `max_held_bps: u16`, the floor stored as its complement (0 = 100% in the settlement asset, ADR 0018 option (a)) | 2 | `_reserved` 496, of which 348 are already earmarked and 148 spare | 146 |
| `ReserveConfig` | `max_value_age_secs: u32`, after which a cached slot value counts 0 | 4 | Same | 142 |
| `VaultState` | `held_value_total: u64`, the cached haircut value of the slots, read by the coverage gate | 8 | `_reserved` 396, of which 180 are already earmarked and 216 spare | — |
| `VaultState` | A second `u64`, the cached par value of the slots, read for NAV (working name `held_par_total`; added by this ADR for decision 6, not a design-pass figure) | 8 | Same | — |
| `VaultState` | `held_valued_at: i64`, when both were cached | 8 | Same | 192 |
| `DepositRequest` | `asset_slot: u8` (0 = settlement asset) | 1 | `_reserved` 56 | 55 |
| `RedeemRequest` | None, while redemptions pay in the settlement asset only | 0 | `_reserved` 48 | Unchanged |

Totals: 6 bytes in `ReserveConfig`, 24 in `VaultState`, 1 in `DepositRequest`. The singleton floor of 128 spare bytes (spec §14.2 R9) holds for `ReserveConfig` (142) and `VaultState` (192). Nothing is carved in this binary: a carve changes the IDL and the golden offsets, and no instruction would read the field. `padding_holds_every_planned_carve` asserts the earmarks fit. Carved on 2026-12-15, except `asset_slot` (see *Amendments*).

**Settled in the implementing PR:**

- **`VaultState` reserved bytes.** The code has `_reserved: [u8; 396]` ([`state.rs:114`](../../programs/mutav/src/state/state.rs#L114)), pinned by the layout test. The carves planned before this ADR are 88 + 8 + 4 + 16 + 64 = 180, so 216 bytes were spare. Spec §3.2 said 224 and the spec §14.2 row said 564 with 128 spare: it still counted the new-cover ring (built, 128 bytes), `nav_guard_baseline` and four counters as padding. Both lines are corrected. The 24 bytes above leave 192.
- **Where the floor is stored.** In `ReserveConfig._reserved`, as above. Spec §5.7 said `Caps._reserved`; it is corrected. `Caps` keeps its 14 bytes, 8 of them planned for `max_guarantees`.
- **What the deposit request records.** `asset_slot: u8` (1 byte), not the asset's mint (32 bytes): the slot account names the mint.
- **More prefixes.** `"swap_budget"`, `"swap_authority"` and `"in_transit"` (ADR 0027 A3, A4 and A8, which stay Proposed) are not reserved. Reserving a prefix costs no bytes; not reserving one does not block a later account.

**Left to the upgrade that carves the fields:**

- **Two cached totals.** The design pass earmarked one total (16 bytes with its timestamp). Decision 6 needs a par total and a haircut total, so this ADR earmarks 24. If every instruction that reads NAV already receives every slot's state, the par total need not be cached and 8 bytes return to spare.
- **The floor's event field id.** `ConfigUpdated` field id 106 is retired (spec §5.1, §8), so the floor needs a new id when it is carved.

### 9. Governance of slots

- **Adding risk is slow, removing it is fast.** Any change that adds risk to a slot (enabling it, raising a cap or share, lowering a haircut, lowering the floor, widening a bound, re-approving a changed authority) is a loosening under ADR 0038 decision 7: it waits `config_delay_secs` and the pauser, a guardian or the protocol admin may cancel it. Any change that removes risk applies at once.
- **This replaces ADR 0027 decision 7.** Its separate `risk_delay_secs` queue is not built; the one pending-config slot of ADR 0038 does the same job.
- **One difference to confirm.** ADR 0027 decision 7 required its delay to be at least `max_queue_wait_secs` once that is non-zero (ADR 0025), so holders could leave before a risk-adding change lands. `config_delay_secs` has no such link. Whether to keep that rule is an open question below.
- **The emergency path** (ADR 0027 decision 8, decided 2026-10-10) applies to every slot kind: guardians, the pauser and the protocol admin may at once stop inflows into a slot and mark it down, and only the protocol admin, after the delay, can undo it.
- **The protocol admin moves assets** (ADR 0027 decision 4, decided 2026-10-10). No allocator role is added.

### 10. `return_unsolicited` never returns a reserve asset

The `Foreign` branch of `return_unsolicited` sends out tokens of a mint the reserve does not use. Once a slot exists, that branch is a way to take a reserve asset out unless enabled mints are refused.

- **Rule.** `return_unsolicited` refuses any mint that is the mint of an enabled slot, and any `asset_*` account as its source.
- **Order.** That check ships in the same upgrade as the first instruction that can enable a slot, never later. Until then the branch keeps failing closed on `adapter_count ≠ 0` ([`unsolicited.rs:491`](../../programs/mutav/src/instructions/admin/unsolicited.rs#L491)).
- **In this binary.** The `Foreign` branch asks one helper, [`ReserveConfig::is_reserve_asset_mint`](../../programs/mutav/src/state/reserve.rs#L114): the settlement mint, the share mint and, while the count or any bitmap bit is not 0, every mint. This binary cannot read a slot's mint, so it fails closed. The count check stays beside it, with its `FeatureNotSupported`. A comment in the helper leaves the per-slot mint check to [ADR 0042](0042-brl-stablecoins-held-directly.md) (founder decision, 2026-12-15) and says never just to delete the slot clause, so removing the count check alone still returns no token from a reserve with slots.
- **No address check on `asset_*` accounts yet.** Those accounts cannot exist while no slot exists, and with a slot every mint is refused. The per-account rule ships with the first slot instruction.

### 11. What changes in earlier ADRs

- **ADR 0002.** "Each yield venue gets its own adapter program" stays true for venues. Two more ways to hold an asset are added: held directly (no adapter, no CPI) and external custody. The core program still never passes the vault authority or the share-mint authority into a CPI.
- **ADR 0018.** "The pilot reserve holds BRS only" becomes "the pilot's settlement asset is BRS and every other slot is empty". "Assets expand through adapters" becomes "through asset slots". The pilot's values do not change.
- **ADR 0033.** The config field `reserve_mint`, "the mint the reserve holds", is the reserve's settlement asset. A reserve may hold other assets in slots. Several reserves may still share one mint.
- **ADR 0028.** A note only: the settlement floor is 100% and no slot is enabled. No value changes.
- **ADR 0027** is marked "Superseded in part by ADR 0041" and split as follows.

| Part of ADR 0027 | After this ADR |
|---|---|
| Decision 1, the slot model (one state account per slot, pinned programs, the program reads value itself, tracked balances, every account required, isolation, new slots at cap 0, the add / ramp / disable / drain / remove lifecycle) | Accepted through this ADR, read for asset slots of any kind |
| Decision 2, the liquidity floor | Accepted through this ADR in the issue #30 form (decision 5) |
| Decision 3, targets, bands, `cap` and `max_share_bps`, rate limits | Accepted through this ADR as rules; the fields ship with each slot account |
| Decision 4, the protocol admin moves assets, in two phases when a leg is asynchronous | Decided 2026-10-10; recorded as accepted |
| Decision 5, slippage bounds | Stays Proposed. The design pass does not assign it; it ships with the first move instruction |
| Decision 6, TESOURO pricing | Stays Proposed until the TESOURO cap can leave 0 |
| Decision 7, the asymmetric time lock | Replaced by ADR 0038 decision 7 (decision 9 above) |
| Decision 8, the emergency path | Decided 2026-10-10; recorded as accepted |
| A1 (dated figures), A2 (the mint screen at listing and at every move), A7 (the floor after every move) | Accepted through this ADR |
| A3, A4, A6, A8, A9, A11 (swap budget, swap PDA, minimum out, in-transit accounting, price source, a second BRL stablecoin first) | Stay Proposed. ADR 0042 takes up A8, A9 and A11; the swap decisions A3, A4 and A6 wait for a later amendment (the decisions report assigns all six to ADR 0042) |
| A5 (the pinned BRS/USDC pool) and A10 (what is built before the audit) | Stay Proposed until the TESOURO cap can leave 0 |

## Amendments (2026-12-15): the seam and the external kind are built

Decided by Julia (founder), 2026-12-15, and built with ADR 0043 in the same PR. The decision text above is kept as accepted; where it differs, this section applies. The external slot is built but inert until its parameters are set, and it still needs an external audit before its cap leaves 0. No parameter value is decided.

- **The seam is built** (decision 6). Total assets = the settlement balance + other assets. `total_assets = brs_balance + held_par` is the base of NAV, the floor and `max_tvl`. `stable_assets = brs_balance + held_haircut` is what the coverage gate counts. `CoverageInputs` gains `held_par`, `held_haircut` and `settlement_floor`. With no slot both totals are 0 and every figure is the settlement-only one.
- **The floor's base is decided: par** (decision 5). The first term is a share of total assets at par:

  ```text
  settlement_floor = max( ceil(min_settlement_bps × total_assets / 10_000),
                          provisions + max_claim_per_period )
  ```

  with `min_settlement_bps = 10_000 − max_held_bps`. It limits redemption fills and moves out to custody while a slot holds value. It is still never enforced on `pay_claim`. Not built: the warning event for a balance below the floor, and the lead-time multiplier of the second term (no lead-time setting exists).
- **Both totals are cached** (decision 8). `VaultState` carries `held_value_total` (haircut, offset 724), `held_par_total` (par, 732) and `held_valued_at` (740). A total older than `max_value_age_secs` counts 0, and so does any total while that setting is 0.
- **The earmarks are carved** (decision 8): 6 bytes in `ReserveConfig` (`max_held_bps` at 760, `max_value_age_secs` at 762; `_reserved` 496 → 490) and 24 in `VaultState` (`_reserved` 396 → 372). The spare bytes are unchanged: 142 and 192. `DepositRequest.asset_slot` stays an earmark.
- **The floor's event field id** (decision 8): `max_held_bps` is `ConfigUpdated` field 126 and `max_value_age_secs` is 127. Id 106 stays retired.
- **The kind value `EXTERNAL = 3` is pinned** (decision 4), as `ASSET_KIND_EXTERNAL`. `HELD = 1` and `ADAPTER = 2` stay suggested until those kinds are built.
- **`"asset_state"` is a live seed** (decisions 4 and 8). The external slot is at `["asset_state", reserve_config, "external"]`. Ten prefixes stay reserved, and `seeds_are_prefix_free` counts 24 + 10 + 4.
- **Decision 7 is amended for the external kind.** `add_external_slot` creates the slot account, sets bit 0 of the bitmap and the count to 1. `refresh`, `fulfil_deposits` and `fulfil_redeems` take that account as their first remaining account and value it (`AssetSlotMismatch` when it is missing or wrong); a count above 1 still refuses with `FeatureNotSupported`. The other gates read the cached totals under the age rule. The `Foreign` branch of `return_unsolicited` still refuses every mint on a reserve with a slot (decision 10). The held and adapter kinds stay not built.

## Consequences

- **Positive.** The frozen layout and the audited spec describe the reserve as multi-asset from the first tag. A second asset is then an upgrade plus protocol-admin proposals, not a migration. One rule covers held assets, adapters and external custody: one settlement asset, a floor, caps from 0, slow to add risk and fast to remove it.
- **Negative.** Three kinds are named before any is built, so the names carry decisions that the level-2 ADRs may still refine. More terms for readers: settlement asset, asset slot, settlement floor, haircut.
- **Neutral.** No change on devnet or in the pilot: no slot is enabled, the floor is 100% and no new instruction exists.
- **Program.** About 25 lines, 0 new instructions, no IDL change: three reserved prefixes with the collision test, the `is_reserve_asset_mint` helper and its use in `return_unsolicited`, comments that say asset slots, and the padding test for the earmarks. `init_reserve`, `promote_reserve` and `set_config` do not change. No new event or error.
- **Client and app.** None at level 1: the IDL does not move, so the generated client is unchanged, and there is nothing new on chain to read. Two reason strings of the governance watch now say asset slots. Slot PDAs, slot reads and the "Settlement asset" copy on `/reserve` and `/admin` move to level 2. Keeping the field name `reserve_mint` avoids a breaking client release.
- **Spec, in the implementing PR.** The pilot-assets note, §1 (the multi-asset principle; claims only in the settlement asset), §3.1 (`reserve_mint` is the settlement asset; the count and bitmap mean asset slots), §3.2 (the "leaving 224" figure), §3.3 (reserved prefixes for per-asset accounts), §3.8 (the `asset_slot` earmark), §3.9 (retitled "Asset slots", covering the kinds), §4 (the general `stable_assets`), §5.3b (the `return_unsolicited` rule), §5.7 (points to this ADR; the floor's home), §5.8 (the remaining accounts of the gates), §7 (two values per slot), §8 (the settlement floor), §12 (Q18, Q26 and Q33 updated; this ADR's open questions added as Q50 to Q53), §14.2 (the prefixes and the carve budget, with the `VaultState` row corrected) and §14.7 (the seed counts). Three stale padding figures found on the way are corrected against the layout test: `AgencyBook` (186 bytes at offset 70, §3.4 and §14.2), `ClaimFiling` (20, §14.2) and the `VaultState` total in §13.2. The level-2 rules (per-kind valuation, the planned invariants, the level-2 founder questions) enter the spec with ADR 0042, ADR 0043 or ADR 0027.
- **Docs.** In the implementing PR, only what level 1 makes false: `introduction/glossary.md`, `security/known-limitations.md`, `security/invariants.md` and `meta/decisions.md`. The pages that describe the pilot as BRS-only stay true and change when a slot can be enabled: `reserve-framework/assets-and-income.md`, `parameters.md` and `README.md`; `for-capital-providers/README.md` and `risks.md`; `introduction/what-is-mutav.md` and `how-it-works.md`; `litepaper.md`; `architecture/accounts.md` and `upgrades-and-layout.md`; `meta/open-questions.md`. Whether `litepaper.html` and `protocol-overview.html` are generated from the litepaper is **uncertain**.
- **Tests.** The seed-collision test with the new prefixes (`seeds_are_prefix_free`, `seed_sets_are_pinned`); the padding test proving the earmarks fit; unchanged golden layout fixtures; the helper's unit test (`a_reserve_asset_mint_is_never_foreign`); `the_settlement_mint_never_leaves_as_foreign` and `a_reserve_with_asset_slots_returns_no_foreign_token` in `tests/tests/unsolicited.rs`; the `FeatureNotSupported` paths for a non-zero count in `refresh`, both fills and `return_unsolicited`. `pay_claim` is not in the diff, and `pay_claim_is_never_refused_for_coverage` stays green.
- **Moving a guarantee book to another reserve** (founder question, 2026-12-15). A guarantee belongs to exactly one reserve, fixed by its seeds `["guarantee", reserve_config, agency_key, agency_seq]`, and no instruction takes two reserves (ADR 0033 decisions 2 and 10; spec §3.5). The settlement asset is fixed (decision 2), so changing it means a new reserve, and the book reaches it in one of two ways, both with today's instructions.
  - **Run-off.** Stop new registrations in the old reserve and let its guarantees end. Each one ends by `record_liability_end`, then `close_guarantee(RELEASED)` once `now > claims_tail_until` (the product's claims tail after the end) with no open claim; an exhausted guarantee with no open claim can close without waiting (spec §3.5, §5.2). Claims filed in time stay payable throughout, from the old reserve, in its settlement asset. The old reserve's capital stays committed until the cover is released. There is no registration stop of its own: `disabled_ops` has bits for deposits and reclaim only (spec §3.1). The operator stops registering there, or the protocol admin clears the reserve's `product_mask`, after which `register_guarantee` refuses with `NotEligible`. Whether clearing the mask applies at once as a tightening is **not confirmed**.
  - **Re-registration.** Register each guarantee in the new reserve and close the old record under the existing close rules.
    - The new reserve must pass every `register_guarantee` rule: not paused, not sandboxed, `mode == Normal`, the product eligible, the cover within `max_cover_per_guarantee`, and the coverage post-condition (`InsufficientFreeCapital` otherwise). It needs free capital for the cover it takes on, before the old reserve releases any. The new-cover budget per 31 days and the per-agency exposure limit (ADR 0038 decisions 2 and 3) also apply and may spread a large book over time. Registration starts the claim cooldown (ADR 0038 decision 6); what that means for a re-registered guarantee was **not checked**.
    - The old record closes only as the rules allow. `close_guarantee(VOID)` needs status `ACTIVE`, no open claim and nothing ever paid on any leg. `close_guarantee(RELEASED)` needs a recorded liability end plus the claims tail, or exhaustion. There is no `ACTIVE → RELEASED`. So a guarantee on which a claim was paid cannot be closed early: it runs off in the old reserve. `VOID` is defined as the reversal of a registration (the lease never took effect, or an error). Whether a move fits that meaning is for the founders and counsel, and limits on `VOID` are still TBD (spec §12 Q43).
    - While both records are open, both reserves count the cover.
    - The record gets a new address (its seeds carry the reserve) and a new `agency_seq` from the agency's book in the new reserve, and its payment history does not carry over. Every reference to the old record, the fiança instrument's included, must be updated. Whether the instrument cites the on-chain record, and whether mutav-app can keep the same `guarantee_id` (spec §5.2: it keeps `guarantee_id → (agency_key, agency_seq)` unique), are **not confirmed**.
  - **An on-chain "move guarantee" instruction is not part of this ADR.** It would be the first instruction that takes two reserves and needs its own ADR.
  - Spec drift seen while checking: invariant 21 states the tail as `now ≥ liability_end_ts + product.claims_tail_secs`; §5.2 uses `now > claims_tail_until`, which also counts from the day after the end was recorded. §5.2 is taken as current.
- **Audit.** Level 1 enters scope as the reserved prefixes, the fail-closed paths and spec text: no new instruction and under 1% of lines. The auditor is asked to read ADR 0042 as a design review, with no code. The freeze is not held for level 2.

## Alternatives considered

- **One reserve per coin (ADR 0033).** It needs no program change. Each reserve then needs its own coverage and stress buffer, so the same capital backs less cover, and a guarantee belongs to exactly one reserve, so capital in a second coin's reserve cannot pay the first reserve's claims. Rejected as the default; it stays available where a segment is wanted for its own sake.
- **A layout reset with inline slots.** About 640 bytes against 148 spare, and a reset is allowed only on a new program ID with no live accounts. PDAs and carves reach the same result. Rejected.
- **Waiting until a second asset is real.** The freeze and the audit would then describe a BRS-only reserve, and the seed names and earmarks would be decided after the layout is frozen. Deciding now costs a day of program work. Rejected.
- **Adapters only (ADR 0002 as written).** Every asset would need an adapter program, a CPI path and its own review (ADR 0018), even a stablecoin the reserve simply holds. Rejected for held assets; adapters stay for venues.
- **A settlement asset that can change.** It would let a reserve leave a frozen or failing settlement coin. It also makes every settlement-only account and every claim path depend on a mutable mint. Rejected (Julia, 2026-12-15): a switch is a new reserve.
- **The haircut in NAV as well as in coverage.** One number everywhere, and NAV is the cautious figure. Each 1:1 entry then steps NAV per share down and each exit steps it up. Rejected (Julia, 2026-12-15).
- **Par in both NAV and coverage.** Simplest, but the coverage gate then carries no margin for issuer risk. Rejected (Julia, 2026-12-15).
- **Coverage from the settlement asset only.** Simpler, but capital held in other assets then backs no cover. Rejected (Julia, 2026-12-15): the gate counts every asset at its haircut.

## Open questions

Decided on 2026-12-15 and moved into the decision text: F1 and F2 (decision 2), F6 and F10 (decision 6), the external kind (decision 4).

Two founder questions below stay open after acceptance (2026-12-15): the split and the queue-wait link. Until each is decided, the text as written applies: the split as listed in decision 11, and no queue-wait link (decision 9).

- [ ] **The ADR 0027 split** in decision 11: accepted as listed? Recommended: yes.
- [x] **The floor's second term:** the issue #30 form, `provisions + max_claim_per_period`? Decided by Julia (founder), 2026-12-15: yes, as built. The lead-time multiplier of decision 5 is not built.
- [ ] **The queue-wait link** of ADR 0027 decision 7: keep "the delay is at least `max_queue_wait_secs`" for slot changes, or drop it with the move to `config_delay_secs`? The sources give no recommendation. Note for the decision: `config_delay_secs` is one protocol-wide delay (ADR 0038 decision 7), so tying it to `max_queue_wait_secs` would slow every loosening, not only slot changes; a longer wait for slot changes alone would need its own field.
- [x] **The floor's base:** the par value or the haircut value of `stable_assets` in the floor's first term (decision 5)? Decided by Julia (founder), 2026-12-15: par.
- [x] Level-2 implementer: the slot-kind values (decision 4) and whether the par total is cached (decision 8). Settled 2026-12-15: `EXTERNAL = 3` is pinned (the other two when their kinds are built), and both totals are cached.

## References

- ADR 0002, ADR 0004, ADR 0005, ADR 0017, ADR 0018, ADR 0019, ADR 0024, ADR 0026, ADR 0027 (decisions 1 to 8, A1 to A11), ADR 0028, ADR 0033 (decisions 2, 3, 10 and 11), ADR 0036, ADR 0038 (decisions 2, 3, 6 and 7), ADR 0039.
- ADR 0042 — BRL stablecoins held directly (accepted, not built) and ADR 0043 — External holdings slot (accepted; built, inert).
- Research: [Keep claims liquid, price TESOURO at source](../research/multi-asset-vaults-on-solana.md), [OnRe as a comparable](../research/onre-comparable.md), [BRL currencies on Solana](../research/brl-currencies-on-solana.md).
- The multi-asset design pass of 2026-12-15 (program, off-chain, and decisions/docs/audit reports), read at `main` `387015f`. Working notes, not part of the repository.
- Spec §1, §3.1, §3.2, §3.3, §3.5, §3.9, §4, §5.2, §5.3b, §5.7, §7, §8, §12, §14.1, §14.2, §14.7.
