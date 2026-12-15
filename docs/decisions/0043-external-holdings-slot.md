# 0043 — External holdings slot

- **Status:** Accepted (2026-12-15), decided by Julia (founder). **Built, inert** (2026-12-15; see [Design (2026-12-15)](#design-2026-12-15)): the program has the slot account and its instructions, and every parameter starts at its inert value. Proposed (2026-12-15). Decision D1 is answered yes: one capped external portion may carry a posted, attested value. D5 is decided: yield goes to share value, with no buffer. D2 to D4, D6 and the parameter values stay open. The slot stays inert until its parameters are set, each through its delay, and it still needs an external audit before the cap leaves 0. A **bounded exception** to ADR 0004 (NAV is computed on-chain from amounts the program moved, "not pushed by an admin") and to ADR 0027 decision 1 as accepted through ADR 0041 ("MUTAV reads value itself"), for one capped slot. Amends spec §1 principle 2 (only holdings and prices verifiable on-chain count toward the reserve) and principle 5 (one more destination for reserve outflows). Builds on ADR 0041 (the *external* slot kind, the settlement floor), ADR 0034 decision 7 (the 48 h destination delay with veto) and ADR 0038 decision 7 (the config delay with veto). Inspired by OnRe's custody portion ([OnRe as a comparable](../research/onre-comparable.md)). Amended 2026-12-15 by [ADR 0045](0045-settlement-floor-after-each-fill.md): the floor is checked after each redemption fill, on the booked value (inferred rules 8 and 9, and the `liquid_budget` formula), and `max_held_bps` stays at or below `cap_bps`, held by the deploy checks.
- **Spec.** [`spec.md`](../spec.md) is edited in the PR that builds the slot (2026-12-15). The sections that changed are listed under *Consequences*.

## Context

ADR 0041 names three ways a reserve can hold an asset beside its settlement asset. Two keep the asset where the program can see it: a token account the reserve owns (ADR 0042) and a position behind a pinned adapter program (ADR 0027). Both wait on things MUTAV does not control: a BRL stablecoin that qualifies, or an issuer route and an adapter build and audit.

The third way is the one this ADR sets rules for: **assets held in custody outside the program, with a value that is posted on-chain and attested by a third party.**

- **Why consider it.** It is the only way to hold income-bearing assets before adapters are realistic. The rough program size is 600 to 1,000 lines, smaller than adapters.
- **The comparable.** OnRe keeps its collateral in off-chain custody released only by multisig, publishes monthly third-party attestations of NAV and treasury, and keeps a separate on-chain liquidity carve-out of about 15% of capital for redemptions (research of 2026-09-30).
- **What MUTAV does not take from OnRe.** A NAV asserted by the controlling key for the whole reserve; no coverage check in the program; withdrawals by that key with no delay. Those stay rejected. Here the posted value covers one slot, under a cap, and every gate keeps running on-chain.
- **What it costs.** MUTAV's first principle for the reserve is that anyone can recompute NAV, coverage and free capital from public state (ADR 0004). For the external portion that stops being true: the program cannot see the assets, and readers must trust a posted number. ADR 0027 rejected adapter-reported values and a price set by the protocol admin alone for this reason: the key that posts the number becomes the oracle. This ADR accepts that for one bounded slot and says so.

Terms used below, each once: the **external portion** is the assets in custody outside the program; the **posted value** is the BRL value of that portion as written on-chain by the protocol admin; an **attestation** is a third party's published statement of what the custody accounts hold on a date.

## Decision

### 1. One external slot per reserve, of the kind named in ADR 0041

- **One capped external portion may carry a posted, attested value** (D1). Decided by Julia (founder), 2026-12-15: yes, as a bounded exception to ADR 0004 and to ADR 0027 decision 1 (decision 7 below).
- A reserve may have at most one slot of kind *external*. It uses one bit of the shared bitmap. The kind is named in ADR 0041 (decided by Julia (founder), 2026-12-15) and stays unusable until this ADR is built and its open parameters are set (see *Open questions*). Built inert on 2026-12-15 (see *Design (2026-12-15)*).
- It is created inert: cap 0, posted value 0. Creating it moves nothing and counts nothing.
- The assets sit in a custody multisig. **The program never holds them** and never signs for them.
- The slot account reuses the `"asset_state"` prefix that ADR 0041 reserves. No prefix of its own is reserved before the freeze: any further prefix is added when this ADR is built, and reserving a prefix later needs no layout change. Its other seeds and its fields are set by the design pass that follows this ADR; none is designed yet. Settled on 2026-12-15: seeds `["asset_state", reserve_config, "external"]`, with the fields in *Design (2026-12-15)*.

### 2. The value is posted, with a delay and a veto on raises

- The protocol admin posts the external portion's value in the settlement asset's unit.
- **A raise waits the config delay** (`config_delay_secs`, 48 h at L1) and the pauser, a guardian or the protocol admin may cancel it (ADR 0038 decision 7).
- **A lowering applies at once.**
- As for every slot (ADR 0041 decision 9), guardians and the pauser may mark the slot down at once, and the markdown can only increase; undoing it is a delayed change. The adoption plan does not spell this out for the external slot; it follows from the emergency path of ADR 0027 decision 8.

### 3. Bounds on the posted value

Four bounds limit what a wrong or hostile post can do. Each is a parameter; a change that loosens one waits the config delay.

| Bound | Rule | First value |
|---|---|---|
| **Cap** | The posted value counts only up to a share of the reserve's total assets | Starts at 0. The founders' call; the plan suggests, for example, 20 to 30% of assets (D2) |
| **Maximum change per period** | A raise may lift the posted value by at most a set amount per period | The founders' call; the sources suggest no value |
| **Maximum age** | A posted value older than the limit counts as 0 | The founders' call; the sources suggest no value. It should be longer than the attestation cadence, or the value lapses between attestations (an inference) |
| **Haircut** | The coverage gate counts the posted value less a percentage | The founders' call; the sources suggest no value for this slot (D2) |

### 4. Where the posted value counts

- **Coverage:** at the haircut, within the cap, and only while fresh. The coverage gate counts every asset at its haircut (ADR 0041 decision 6, decided 2026-12-15).
- **NAV:** at the posted value without the haircut, within the cap and only while fresh, as every slot counts at par for NAV (ADR 0041 decision 6). A value marked down by a guardian or the pauser is marked down for NAV too. A stale value counts 0 in both.
- **Two cached totals.** The slot's posted value enters the par total and its haircut value the haircut total that ADR 0041 earmarks in `VaultState`.
- **Never liquid.** The external portion is never part of the budget for claim payments or redemptions. Those use the settlement asset only. `pay_claim` reads no posted value, cap, age or haircut, and the coverage gate still never blocks a claim payment.
- **Isolation.** A stale, marked-down or zero external slot never makes the valuation of the settlement asset or any other slot revert.

### 5. How the settlement asset moves out and back

- **Out.** The settlement asset leaves the reserve only to **one pinned custody destination**, changed only after the 48 h destination delay with veto (ADR 0034 decision 7). The protocol admin executes the move through the Squads time lock. It is refused if the external portion would exceed its cap, or if the settlement balance after the move would be below the settlement floor (ADR 0041 decision 5).
- **Back.** A return is booked as the **measured** amount of the settlement asset that arrives, never as a figure the caller supplies.
- No other instruction can send reserve assets to custody.

### 6. Published addresses and third-party attestation

- Every custody **address** is published. Addresses are public and readable on chain. Who holds the keys and how they sign is never published (see the disclosure rule in decision 9).
- An independent third party attests what those accounts hold, on a fixed cadence, and the attestation is published. Recommended: monthly (D3).
- The posted value is expected to follow the latest attestation. The program cannot check that; the transparency page shows both so that anyone can.

### 7. What this is an exception to

Stated plainly:

- **ADR 0004** says NAV is computed on-chain by the program, "not pushed by an admin", from amounts the program moved itself. For the external slot, part of NAV and of coverage **is** a number pushed by the protocol admin.
- **ADR 0027 decision 1**, accepted through ADR 0041, says the program reads value itself and never books a value reported to it. For the external slot it books a reported value.
- **Spec §1 principle 2** says only holdings and prices verifiable on-chain count toward the reserve, NAV or coverage. The external portion is verifiable only through the attestation.
- **Spec §1 principle 5** lists where reserve money may go. The pinned custody destination is a new entry on that list.

The exception is bounded: one slot per reserve, a cap as a share of assets, raises that are delayed, rate-limited and vetoable, a value that expires, a haircut in coverage, and no role in liquidity. It applies to no other slot, and the rest of the reserve stays recomputable from public state.

### 8. The trust it adds

Each line is a party that readers must now trust, and what bounds the harm.

- **The protocol admin as the source of a value.** A wrong post overstates NAV and coverage. Bounded by the cap, the maximum change per period, the delay and veto on raises, and the maximum age.
- **The custody signers.** They can move the assets with no program check. Nothing on-chain bounds this beyond the cap on how much was ever sent. The custody structure, its legal home and the attestation carry it (D3, D4).
- **The attester.** Its independence and cadence decide how soon a gap between the posted value and the assets is seen.
- **The custodian and the assets' issuers**, and the legal title to the assets (D4).
- **Timing.** Between attestations, holders enter and leave at a NAV that includes a number nobody outside can check that day.

### 9. What the transparency page must show

On `/reserve`, public, for the external slot:

- That this part of the reserve is held outside the program, and that its value is **posted by the protocol admin and attested by a third party**, not read by the program. The same statement appears on the risks tab.
- The custody addresses.
- The posted value, when it was posted, its age against the maximum age, and whether it currently counts.
- The haircut, and the value the coverage gate uses.
- The external portion's share of assets against its cap.
- The settlement balance against the settlement floor.
- Any pending raise, with the time it can take effect.
- The latest attestation as a dated row: date, attester, document. Earlier ones stay listed.
- The history of posts and of moves out and back.
- On an incident: the last snapshot with its time, and "paused".

**Disclosure rule.** Public pages and this repository never name who holds which key or device, and carry no signing logistics. Custody structure beyond the published addresses, and signer detail, stay in the due-diligence pack.

## Design (2026-12-15)

Decided by Julia (founder) on 2026-12-15 and built in the PR that adds this section. **The slot is built but inert until its parameters are set:** the bounds, `max_held_bps`, `max_value_age_secs` and the custody account, each through its delay. The parameter values are not decided, and every new setting defaults to its inert value. The slot still needs an external audit before the cap leaves 0.

### Founder decisions

1. **The seam.** Total assets = the settlement balance + other assets. `VaultState` stores two totals for the other assets, 24 bytes carved from `_reserved`: a par total (NAV) and a haircut total (the coverage gate), plus when they were last valued. A total older than the configured maximum age counts zero. With no slot both are zero, and behaviour is identical to before.
2. **Valuation.** Par for NAV, the haircut only in the coverage gate. The gate counts all assets at their haircut.
3. **The settlement floor uses face value** (the par total): `floor = max(ceil(min_settlement_bps × total_assets_at_par / 10_000), provisions + max_claim_per_period)`. It limits redemption fills and moves out to custody while other assets hold value. It is never enforced on `pay_claim`.
4. **External holdings.**
   - One slot per reserve, created inert.
   - Moves are booked at the measured amount. Out: the amount sent is added at once. Back: the measured amount received is subtracted, floored at zero.
   - The protocol admin posts only gains or losses. A raise waits the config delay with veto (the pending path of ADR 0038). A lowering applies at once.
   - Guardians and the pauser may mark the slot down at once. A markdown only increases; undoing it is a delayed change.
   - Each post records a 32-byte hash of the attestation document, stored on the slot and emitted.
   - The bounds (the cap as a share of total assets, the haircut, the maximum raise per period with its period, the maximum age) all start inert. Loosening one waits the config delay with veto; tightening applies at once.
   - Deposit fills are refused while a raise is pending.
   - One pinned custody destination, changed only through the existing destination delay with veto (destination kind 5).
   - The move out is executed by the protocol admin and refused over the cap or under the floor.
   - Never liquid: `pay_claim` has no diff and reads none of this.
   - Isolation: a stale, marked-down or zero slot never makes another valuation revert.
   - The NAV guard is unchanged.
   - Yield goes to share value. There is no buffer.
5. **Parameter values are not decided.** Every new setting defaults to its inert value.

### Layout

No existing account grows or moves: two carves from `_reserved` (zero-safe) and one new account.

**`VaultState`** (1,184 bytes, unchanged): 24 bytes carved from the front of `_reserved`.

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 724 | `held_value_total` | `u64` | Other assets at their haircut. Read by the coverage gate |
| 732 | `held_par_total` | `u64` | Other assets at par. Read for NAV and the floor |
| 740 | `held_valued_at` | `i64` | When both were last valued |
| 748 | `_reserved` | `[u8; 372]` | Was 396. Planned carves 180, spare 192 |

**`ReserveConfig`** (1,256 bytes, unchanged): 6 bytes carved from the front of `_reserved`.

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 760 | `max_held_bps` | `u16` | The settlement floor as its complement. `0` = everything in the settlement asset |
| 762 | `max_value_age_secs` | `u32` | A cached total older than this counts 0. `0` = it never counts |
| 766 | `_reserved` | `[u8; 490]` | Was 496. Planned carves 348, spare 142 |

Both are set through `ReserveParam::MaxHeldBps` and `ReserveParam::MaxValueAgeSecs` (`ConfigUpdated` field ids 126 and 127). Raising either is a loosening. `max_held_bps ≤ 10_000`. A change of `max_value_age_secs` needs a `refresh` in the same slot (`RefreshRequired`). `MAX_CONFIG_PARAMS` goes from 24 to 26.

**`ExternalSlot`** (new, 384 bytes): seeds `["asset_state", reserve_config, "external"]`. `"asset_state"` moves from reserved to live. The third seed is 8 bytes and a held slot's is a 32-byte mint, so the two kinds never derive the same address. Never closed. Every field zero is an inert slot.

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump` | `u8` ×2 | |
| 10 | `kind` | `u8` | `ASSET_KIND_EXTERNAL = 3` |
| 11 | `slot` | `u8` | `1`: bit 0 of `adapter_bitmap` |
| 12 | `flags` | `u8` | Bit 0 `EXTERNAL_RAISE_PENDING`. Any other bit fails the version guard |
| 13 | `reserve_config` | `Pubkey` | |
| 45 | `value` | `u64` | The booked value, in settlement base units: sent, less returned, plus posted gains, less posted losses |
| 53 | `posted_at` | `i64` | When `value` was last posted |
| 61 | `attestation_hash` | `[u8; 32]` | Hash of the attestation document of the last post |
| 93 | `cap_bps`, `haircut_bps` | `u16` ×2 | Bounds |
| 97 | `max_age_secs`, `raise_period_secs` | `u32` ×2 | Bounds |
| 105 | `max_raise_per_period` | `u64` | Bound, in base units. `0` = no raise |
| 113 | `markdown_bps` | `u16` | The emergency markdown |
| 115 | `raise_window_start` | `i64` | Start of the current raise window |
| 123 | `raised_in_window` | `u64` | Gains activated in it |
| 131 | `custody_account`, `pending_custody_account` | `Pubkey` ×2 | The pinned custody token account and a proposed one. Default = none |
| 195 | `pending_custody_at`, `pending_custody_expires_at` | `i64` ×2 | The destination delay and its expiry |
| 211 | `sent_total`, `returned_total` | `u64` ×2 | Lifetime totals |
| 227 | `_reserved` | `[u8; 157]` | Zeroed. Above the 128-byte floor of spec §14.2 R9; the size is a multiple of 32 |

The custody account and its pending key use `ConfigUpdated` field ids 128 and 129.

### Formulas

```text
fresh(slot)      = max_age_secs ≠ 0 and now − posted_at ≤ max_age_secs
marked           = floor(value × (10_000 − markdown_bps) / 10_000)
cap_limit        = floor(brs_balance × cap_bps / (10_000 − cap_bps))      (no limit at cap_bps = 10_000)
counted_par      = fresh ? min(marked, cap_limit) : 0
counted_haircut  = floor(counted_par × (10_000 − haircut_bps) / 10_000)

held(now)        = (held_par_total, held_value_total) if max_value_age_secs ≠ 0
                   and now − held_valued_at ≤ max_value_age_secs, else (0, 0)
total_assets     = brs_balance + held_par          (NAV, the floor, max_tvl)
stable_assets    = brs_balance + held_haircut      (the coverage gate, surplus, mode)
net_assets       = max(0, total_assets − provisions)

min_settlement_bps = 10_000 − max_held_bps
settlement_floor = max( ceil(min_settlement_bps × total_assets / 10_000),
                        provisions + max_claim_per_period )
liquid_budget    = max(0, brs_balance − settlement_floor)   while slot.value > 0
                 = max(0, brs_balance − provisions)         otherwise
```

- `cap_limit` is the largest counted value that is at most `cap_bps` of the settlement balance plus itself.
- Every division rounds against the counted value; the floor rounds up. `u128` intermediates; the sums saturate.
- With no slot both totals are 0, and every figure equals the settlement-only one.
- **Who writes the cached totals:** `refresh`, `fulfil_deposits` and `fulfil_redeems` (the slot is their first remaining account) and every instruction that changes the slot. The other gates (`register_guarantee`, `adjust_cover`, `request_redeem`, `clear_fulfil_halt`) read the cache under the age rule. `pay_claim` reads and writes none of it.

### Instructions

| Instruction | Signer | Rule |
|---|---|---|
| `add_external_slot` | Protocol admin | No slot yet. Creates the account inert, sets bit 0 of the bitmap and the count to 1 |
| `set_external_bounds(bounds)` | Protocol admin | Tightening only (`LooseningNeedsDelay` otherwise) |
| `mark_down_external(markdown_bps)` | Protocol admin, pauser or a guardian | Strictly higher than the markdown in place, at most 10,000 |
| `post_external_value(loss, attestation_hash)` | Protocol admin | `value −= loss`, floored at 0. Restarts the age and stores the hash. `loss = 0` confirms the value |
| `move_to_custody(amount)` | Protocol admin | The settlement asset to the pinned account. `value += amount` at once |
| `return_from_custody(amount)` | The custody account's token authority | From the pinned account only. Books the measured amount; `value −= received`, floored at 0 |
| `propose_destination(5)`, with its activate and cancel | As for the other kinds | The slot is the first remaining account |
| `propose_config_change`, with its activate and cancel | As today | The params below. The slot is the first remaining account |

- **`PendingParam`** gains three variants, appended: `ExternalGain { amount, attestation_hash }`, `ExternalBounds(bounds)` and `ExternalMarkdown { from, to }`. At most one of each kind per proposal (`DuplicateParam`), on a reserve target only.
- **A gain.** At activation: the raise limit (a fixed window), `value += amount`, the age restarts and the hash is stored. The proposal runs the same checks on a copy first, so a raise that could not activate now is refused when proposed.
- **Bounds** are written whole: `ExternalBounds { cap_bps, haircut_bps, max_age_secs, raise_period_secs, max_raise_per_period }`.
- **`EXTERNAL_RAISE_PENDING`** is set when a change that can raise the value NAV counts is proposed, and cleared when that change is activated or cancelled. `fulfil_deposits` refuses while it is set (`ExternalRaisePending`). First built for a gain only; see *Changes after the build review*.
- **`move_to_custody` refuses** when the protocol is paused, when the post is stale, when the slot is marked down, over the cap, under the floor, or when the coverage gate would fail after the move. So a move that succeeds never changes NAV.
- **Loosening:** a higher `cap_bps`, `max_age_secs`, `max_raise_per_period`, `max_held_bps` or `max_value_age_secs`; a lower `haircut_bps`, `raise_period_secs` or `markdown_bps`; any gain.
- **No existing instruction's account list or arguments change** (spec §14.4). The slot arrives as a remaining account.

### Events and errors

- **Events:** `ExternalSlotAdded`, `ExternalBoundsSet`, `ExternalMarkdownSet`, `ExternalValuePosted` (carries `attestation_hash`) and `ExternalMoved` (`direction` 1 out, 2 back). The destination and config events are reused.
- **Errors**, appended in this order: `AssetSlotMismatch`, `ExternalCapExceeded`, `SettlementFloorBreached`, `ExternalValueStale`, `ExternalMarkedDown`, `ExternalRaisePending`, `ExternalRaiseLimitExceeded`, `ExternalMarkdownChanged`, `InvalidCustodyAccount`.

### Inferred rules

Each rule below is an inference: the decision text does not state it, and the build takes the fail-closed reading. **Each is to be confirmed.** Rules 3, 6 and 12 are kept as built and listed as known behaviour in [Known limitations](../security/known-limitations.md#limits-of-the-build).

1. **The cap's base.** "A share of total assets" is the settlement balance plus the counted external value, not plus the posted value.
2. **Two ages.** The slot's `max_age_secs` (a post too old) and the reserve's `max_value_age_secs` (a cached total too old). A post can count for at most `max_value_age_secs` past its own age, until anyone calls `refresh`.
3. **Cap drift.** The cap is applied when the totals are valued, not on every read. A claim payment can leave the cached value above the cap share until the next valuation.
4. **Posts are deltas** (a loss, a gain), so a move during a pending raise is never overwritten.
5. **A zero-loss post applies at once.** It is not a raise.
6. **The raise limit** uses a fixed window. A period of 0 is refused while the limit is set.
7. **Undoing a markdown binds `from`.** A lowering proposed before a new markdown is refused at activation (`ExternalMarkdownChanged`).
8. **The floor's trigger.** The floor applies in `fulfil_redeems` while `slot.value > 0`, even when the value counts 0.
9. **The floor's budget** is measured against the floor before the fill. The floor after a fill is never higher.
10. **A move out has extra refusals:** paused, stale, marked down, and the coverage gate after the move.
11. **The first move.** A move into an empty slot (`value == 0`) starts the age clock.
12. **Returns** come only from the pinned custody account, are never blocked, and are not a verified inflow: a return above the booked value is a NAV move the guard measures.
13. **The custody account** is a plain token account of the settlement asset, not owned by the vault authority, the operator or the capital wallet, and not the treasury or the payments account. It is checked again at each move out. Extended on 2026-12-15 (see *Changes after the build review*).
14. **`max_tvl`** is checked on total assets at par.
15. **`return_unsolicited` `Foreign`** stays refused on a reserve with any slot (the level-1 rule is kept).

### Changes after the build review (2026-12-15)

Two reviews of the build found two gaps. Both are closed on the fail-closed reading, as defaults the founder can override.

1. **Deposit fills need the whole booked value to count.** A fill priced while part of the booked value is left out sells shares too cheaply: the value can come back at once (a post with `loss = 0` on a stale value) or after a delay, and the new shares take part of it. `fulfil_deposits` now refuses while `slot.value > 0` and its counted par, valued in the same call, is below it, whatever the reason: a stale post, or `max_value_age_secs` at 0 (`ExternalValueStale`); a markdown (`ExternalMarkedDown`); the cap (`ExternalCapExceeded`). These are the conditions `move_to_custody` already sets.
   - **A pending raise is any pending change that can raise the counted value:** a gain, a lower markdown, or bounds with a higher cap or maximum age. The haircut and the raise limit are not read by NAV and set no flag. The flag follows the params, not the booked value, so it is also set on an empty slot: the proposal that first opens the bounds stops deposit fills until it is activated or cancelled.
   - **One change per reserve is pending at a time** (the `["pending_config", target]` account), so clearing the flag never drops another raise. `cancel_config_change` takes the slot for every external-slot param, so a veto cannot leave the flag set.
   - **What stays open:** claim payments, deposit requests, cancels and redemption fills. Deposit fills stay allowed in under-coverage (ADR 0008), but not while the slot does not fully count. The protocol admin reopens them by posting the value or its loss, or by bringing money back from custody. A slot whose booked value is 0 stops no fill, markdown or not.
2. **The custody account is not owned by a key that controls the protocol.** The checks of destination kind 5 also refuse an account owned by the protocol admin, the pauser or a guardian (`InvalidCustodyAccount`), at the proposal, at activation and at every move out. Otherwise the key that sends money out could hold it outside: the "withdrawals by that key with no delay" this ADR rejects. **A role change does not check the slot.** A handover to the custody account's owner can bring the overlap back after the account is pinned. The next move out then refuses; what is already in custody stays there, and `return_from_custody` keeps working.

### Not built

- The warning event for a balance below the floor (ADR 0041 decision 5). The floor is readable from state.
- The exit-lead-time multiplier of the floor's second term. No lead-time setting exists.
- Removing a slot. An unused slot is inert at cap 0.
- The app screens, the governance-watch alerts and the devnet scripts.

## Consequences

- **Positive.** The reserve can hold income-bearing assets before a qualifying stablecoin or an adapter exists. The build is smaller than adapters and adds no CPI. Claims and redemptions stay on the settlement asset, behind the floor.
- **Negative.** The reserve is no longer fully recomputable from chain state: this is the first number in NAV and coverage that depends on trust in MUTAV and an attester. It adds custody, counterparty and legal risk that no program rule can bound. The audit and the public pages must state it. A raise is known 48 h before it lands.
- **Neutral.** The slot is built and inert. Nothing changes for a reserve until D2 to D4, D6 and the parameter values are set, the slot is audited, and the cap leaves 0.
- **Program** (rough estimate, **not a design pass**): 600 to 1,000 lines, plus client, app and governance-watch work. Instructions to create the slot, post a value (the raise through the pending-config path), mark it down, move the settlement asset out and book a return; a new destination kind; new events and errors. **As built (2026-12-15):** six instructions (`add_external_slot`, `set_external_bounds`, `post_external_value`, `mark_down_external`, `move_to_custody`, `return_from_custody`), one account (`ExternalSlot`, 384 bytes), destination kind 5 (`DEST_CUSTODY`), three `PendingParam` variants, two `ReserveParam` variants, five events and nine errors, all named in *Design (2026-12-15)*. The client, app and governance-watch work is not built.
- **Off-chain setup.** The custody structure, the attester and the legal home of the assets, which ties to the regulated vehicle. The governance watch needs alerts for a pending raise, a value near its maximum age, and a post that differs from the latest attestation.
- **Spec** (edited in the PR that builds the slot): the pilot-assets note, §1 (principles 2 and 5), §2 (who posts, who vetoes, who marks down), §3.1, §3.2 and §3.3 (the carves; the live `"asset_state"` seed; no token account for the portion), §3.9 (the slot account), §4 (`total_assets`, `stable_assets`, the floor and `liquid_budget`), §5.1 (the destination kind; the loosening list; the new params), §5.5 (fills), §5.7 (the slot's instructions), §5.8 (`refresh` and the age rule), §7 (the bounds on a posted value), §8 (the floor), §9 and §10 (events and errors), §12, §14.2 and §14.7.
- **Docs.** `introduction/transparency.md`, `for-capital-providers/risks.md`, `security/known-limitations.md`, the baseline's conformance table, the threat model (a hostile post; custody loss; a late or wrong attestation; a stale value) and the incident runbook. Updated in the PR that builds the slot: `security/known-limitations.md`, `security/invariants.md`, the threat model, `technical-resources/program-reference.md`, the glossary and the decisions index. The pages that describe the pilot as holding BRS only stay true while the slot is inert; they, the baseline's conformance table and the incident runbook change before the cap leaves 0.
- **Audit.** A delta audit after an internal one. Then the cap rises from 0 in steps.

## Alternatives considered

- **No external holdings: only assets the program can see** (ADR 0042 and adapters). It keeps ADR 0004 whole. The reserve then earns only issuer income on BRS until a coin qualifies or an adapter ships. Not chosen: D1 was answered yes (Julia, 2026-12-15).
- **An adapter into a tokenized bond** (ADR 0027, TESOURO). The program reads the value itself. It waits on a BRS route, a KYC record for a program address and a written redemption time, and on 2026-11-29 TESOURO had no DEX exit. Kept as the long-term path.
- **A posted value for the whole reserve**, as OnRe does. Rejected: it removes the on-chain NAV and the coverage gate's meaning.
- **Count the external portion at 0 in coverage and at its posted value in NAV.** The coverage gate then needs no trust in the post. Capital in custody then backs no cover. Not adopted as the rule, since the coverage gate counts every asset at its haircut (ADR 0041); a 100% haircut gives the same result, so the founders can choose it through D2.
- **A value posted by the attester's key instead of the protocol admin.** It separates the oracle from MUTAV. It needs an attester able to sign on Solana on a schedule, and a new role with its own handover and recovery. Not adopted now; it can return by a new ADR.

## Open questions

Decided on 2026-12-15: D1 (decision 1), answered yes; D5, yield goes to share value and there is no buffer (*Design (2026-12-15)*).

The founder decisions below stay open after acceptance, with the parameter values: the cap, the haircut, the maximum change per period and its period, the maximum age, the attester and its cadence, and the legal home of the assets. **The slot is built (2026-12-15) and stays inert until they are set.**

| # | Decision | Recommendation |
|---|---|---|
| D2 | The cap and the haircut for that portion | Start at cap 0. First values are the founders' call (for example a cap of 20 to 30% of assets) |
| D3 | Who attests, and how often | An independent third party, monthly, published |
| D4 | The legal home of the custody assets | Decide with counsel, together with the regulated vehicle |
| D6 | Which comes first after the audit: external holdings or held stablecoins | External holdings, unless a BRL stablecoin qualifies first |

Design points this draft raised. Those ticked are settled in *Design (2026-12-15)*:

- [x] **Booking a move out.** A raise of the posted value waits 48 h. If a move out only lowers the settlement balance, NAV dips until the raise lands. A move out could book the amount sent as external value at once, at cost, since the program measured it; only a raise above cost would then be a "post". **Settled:** `move_to_custody` adds the amount sent to the booked value at once, and a move that succeeds leaves NAV unchanged.
- [x] **Booking a return.** A return adds settlement asset. Unless the same instruction lowers the posted value by the amount received, the value is counted twice until the protocol admin lowers it. **Settled:** `return_from_custody` subtracts the measured amount received in the same instruction, floored at zero.
- [x] **A pending raise is public.** Someone could deposit before a known raise lands and take part of the step. On the pilot the allowlist and protocol-admin fills limit this; before outside capital it needs a rule. **Settled:** `fulfil_deposits` refuses while a raise is pending (`ExternalRaisePending`).
- [x] **The NAV guard.** A raise, a markdown or an expiry that moves NAV beyond `max_nav_move_bps` halts fills. That is fail-closed, and it means a large post needs `clear_fulfil_halt`. **Settled:** the guard is unchanged.
- [ ] **The maximum change per period and the maximum age:** values, and the period. The values stay open. The period is a setting (`raise_period_secs`), and its value is not decided either.
- [x] **The slot's other seeds**, after the `"asset_state"` prefix (decision 1). **Settled:** `["asset_state", reserve_config, "external"]`.

## References

- ADR 0004, ADR 0005, ADR 0026, ADR 0027 (decisions 1, 4 and 8; the alternatives "adapter-reported values" and "a pure admin-set accrual price"), ADR 0034 decision 7, ADR 0038 decision 7.
- ADR 0041 — Multi-asset reserves by default (Accepted) and ADR 0042 — BRL stablecoins held directly (accepted, not built).
- Research: [OnRe as a comparable](../research/onre-comparable.md) (2026-09-30; OnRe docs re-read 2026-12-15).
- The OnRe adoption plan and the multi-asset design pass of 2026-12-15. Working notes, not part of the repository.
- Spec §1 (principles 2 and 5), §3.9, §5.7, §7, §8.
