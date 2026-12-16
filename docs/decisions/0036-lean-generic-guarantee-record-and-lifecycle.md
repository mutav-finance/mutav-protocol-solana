# 0036 — Lean generic guarantee registry: closable records and agency books

- **Status:** Accepted (Julia, 2026-12-10). Proposed (2026-11-30, rewritten the same day after the registry design comparison, and revised after round 1 of protocol testing: decisions 2, 4 and 10). Decision 14 (event sequence and checkable history) added 2026-12-06 after internal audit #4. Decision 15 (document layer) added 2026-12-08. Decision 7 extended 2026-12-15 (Julia): `withdraw_excess_rent` also takes `ExternalSlot` and `OperatorKey`, so lamports sent there by mistake can be recovered; only lamports above the rent-exempt minimum ever move. Deciders: the founders. Acceptance gate: accepted, or replaced, **before the external audit** and before the mainnet `initialize`, in the same layout pass as ADR 0033 and ADR 0035, because per-lease seeds and layouts cannot change after mainnet. Would amend ADR 0012 (its rental lifecycle fields become generic, its document hashes become leaves of one commitment), ADR 0019 (on-chain data minimization: history moves to events; decision 3's removal of `AgencyExposure` is partly reversed by the agency book), ADR 0020 (closing is followed by a permissionless account close after the reinstatement window), 0032 — The yearly rent adjustment raises a guarantee's cover (Proposed, #129; its pending fields move to their own account), 0033 — Segmented reserves (Proposed, #126; its layout reset uses this ADR's sizes and seeds) and 0035 — Products: guarantee types on-chain (Proposed, #130).
- **Supersedes:** ADR 0035's **decision 4 sizes** (the `Leg` struct of 4a, the byte budget of 4b, rule R9 as written in 4c and the rent paragraph of 4e), and the **earlier draft of this ADR** (a 512-byte guarantee shrunk to a 48-byte tombstone). ADR 0035 keeps the product model, the claim vocabulary, the four-leg array, the `extensions` bitmask and the reserved `"extension"` seed (re-keyed here, decision 3). Builds on ADR 0031 (authority vocabulary) and 0034 — Role split hardening (Proposed, #127; destination delay, tighten-only set).
- **Spec:** this ADR does not change [`spec.md`](../spec.md). When accepted, the implementing PR updates spec §3.1 (config fields), §3.2 (`VaultState`), §3.5 and §3.5.1 (`Guarantee`, its seeds, the lifecycle; "never closed, TBD" is resolved), §3.6 (`ClaimFiling`), a new section for `AgencyBook` and `PendingAdjustment`, §4 (invariants), §5.2 to §5.4 (instructions), §8 (bounds), §9 and §10 (events, errors) and §14.2 (sizes, rule R9, the rent rate) together with the code.

## Context

Founder direction (2026-11-30): *"My current concern is the protocol: it needs to be leaner and generalized for other types of guarantee."* The founders also ranked coverage first, split into three checks: **(a)** the reserve holds at least the required coverage, **(b)** the on-chain aggregate equals the true sum of guarantees, and **(c)** an agency can check, on its own, that every guarantee it signed is on-chain with the right cover. The mutav-app platform will be refactored to match later, so this ADR lists what the platform must provide (decision 8) instead of designing around today's app.

Four things drive the decision.

**The record still speaks rental.** ADR 0035 makes the product the place where a guarantee type's rules live, but the per-lease account it sizes keeps ADR 0012's rental fields: `exoneration_effective_ts`, `keys_returned_ts`, `contract_cap_hash`, `landlord_mandate_hash`, and on the filing `pix_e2e_hash` and `quitacao_hash`. A commercial lease, a utility deposit or a supplier guarantee would carry fields named after a residential lease.

**The record stores more than its rules read.** A field audit of the #129 worktree (`feat+adjust-cover`, HEAD `b181bbb`) grepped every instruction for reads of every field. Several are write-only and already carried by events. `ClaimFiling.paid_amount` always equals `provision` (`pay_claim.rs:105-108`, ADR 0021). The id, `agency_id` and `reserve_config` repeat what the seeds and the registration event already say.

**Nothing is ever closed.** `guarantee.rs` says "It is never closed". Kept forever, the current 377-byte layout locks **~R$359k** by year 10 of the cost study's book (100k active guarantees, about 140k live in lease plus tail, **324k signed by year 10**), and ADR 0035's 768/512-byte sizes lock **~R$620k**. The number grows with history, not with the active book. Every production program benchmarked closes settled records and relies on a **monotonic counter**, not a surviving account, to keep addresses unique: Squads v4 transactions, OpenBook v2 open orders, Drift sub-accounts, and this program's own capital-request queue. None keeps a tombstone.

**An agency cannot check its own book.** In every design that keeps per-guarantee accounts, (a) and (b) hold by construction: each instruction moves the record and `VaultState` by the same amount, atomically. (c) is where designs diverge. Listing an agency's guarantees through `getProgramAccounts` with a `memcmp` filter depends on each RPC provider: it is rate-limited, capped or silently truncated on common free tiers, and nothing on-chain tells the agency a result is incomplete. An omitted lease, or cover registered too low, makes coverage look healthier than it is; the agency is the party that can catch it.

Cost is not existential: every studied design keeps the per-guarantee deposit under 1.2% of the R$150 activation fee (the default in mutav-app's `convex/guarantees/pricing.ts`, `DEFAULT_PRICING_TABLE.activationFeeCents: 15_000`; each product can override it). What decides is the trust model and the audit surface. The window matters: the layout pass of ADR 0033 and ADR 0035 is the last moment a per-lease layout and its seeds can change for free.

Rates used throughout: rent is `(128 + data bytes) × rate` lamports, at **5,080 lamports per byte** (mainnet, measured 2026-11-30, SIMD-0437 step 2) and **696** (the planned end of SIMD-0437, not live on 2026-11-30); SOL = R$390.29.

The research behind this ADR is the report *Guarantee registry design options* (2026-11-30, kept in the founders' private docs), building on [Guarantee account space](../research/guarantee-account-space.md) (2026-11-30). Its notes (B layout and cost, agency coverage, pilot and option value, two gap reviews, the `AgencyBook` spike) and the earlier *Onchain data cost benchmarks* and *Protocol rent and book growth* (both 2026-11-30) stay in the founders' workspace, outside this repo.

## Proposed decision

The principle: **live account state holds only what a rule reads while money can still move. History goes to `emit_cpi!` events. Documents go behind one salted commitment. A finished guarantee is closed in full; its address is never reused because a per-agency counter, not a surviving account, assigns it. A small per-agency book, never closed, lets each agency prove its list complete on any RPC.**

### 1. A generic record

No field of `Guarantee` or `ClaimFiling` names a rental concept. What a leg covers, which claim categories it takes, what ends liability and how long the tail runs are the **product's** (ADR 0035). The rental product v1 maps its contract facts onto the generic fields.

**Liability end.** ADR 0012's two timestamps become one end and a reason:

- `liability_end_ts: u32`: when the guarantor's liability for new debts ends. `0` = not set.
- `end_reason: u8`: the product-defined code of the event that set it. `0` = none.
- `flags: u8` bit 0 `RETURNED`: the guaranteed asset is back with the beneficiary. Set by any end reason the product marks as a return; never cleared. Read by `RULE_REQUIRES_RETURN` (ADR 0035), which today reads `keys_returned_ts != 0`.
- **The claims tail** is derived, not stored: `claims_tail_until = max(liability_end_ts, (end_recorded_day + 1) × 86_400) + product.claims_tail_secs`. Product versions are immutable (ADR 0035), so the tail of a running guarantee can never be shortened by a product change.
- **The tail starts no earlier than the day after the end is recorded** (audit #5 L-P1-1, #191): `record_liability_end` sets `end_recorded_day: u16 = now / 86_400` whenever the end moves (carved from `_reserved`, 17 left, 16 after `payer_slot`, R9 holds), so a backdated end cannot start the tail in the past. The stated end and its accrual bound stay operator trust.

`notify_exoneration` and `record_keys_returned` become one operator instruction, **`record_liability_end(reason, ts)`**. The product carries `end_reason_rules: [u8; 8]` (indexed by reason 1 to 7, carved from `Product._reserved` in the same pass): bit 0 `END_RETURNS_ASSET` sets `RETURNED`; bit 1 `END_BY_GUARANTOR_NOTICE` makes the effective end `now + product.guarantor_notice_secs` (the argument `ts` is ignored) and moves the guarantee to `ENDING`; any other used reason takes `ts ≤ now` and moves it to `ENDED`. A reason with no bits and not marked used is refused (`InvalidParameter`). The ADR 0012 rules carry over generically: a later end moves `liability_end_ts` only earlier, a running tail is never shortened by a product or config change, and filed claims always stay payable.

The rental product v1 maps: reason 1 = keys returned or unit repossessed (LI 39), bit `END_RETURNS_ASSET`; reason 2 = guarantor's exoneration notice (LI 40 X), bit `END_BY_GUARANTOR_NOTICE`, with `guarantor_notice_secs` = 120 days. ADR 0035's `exoneration_notice_secs` is renamed `guarantor_notice_secs`.

**Statuses.** ADR 0012's codes keep their values with generic names: `ACTIVE = 0`, `CLOSED = 1`, `ENDING = 2` (was `EXONERATING`: an end is scheduled in the future), `ENDED = 3` (was `LEASE_ENDED`: liability has ended), `EXHAUSTED = 4`.

**Legs.** `legs: [Leg; 4]` with `Leg { cover: u64, paid: u64, provision: u64 }`, **24 bytes** (ADR 0035 had 32 with `pending_cover`). Meaning and claim categories come from `Product.legs[i]`. Amounts stay `u64`: a `u32` tops out at 4,294 BRS with 6 decimals.

**Documents.** One salted Merkle root, `refs_root`, replaces `refs_hash` and the planned `contract_cap_hash` and `landlord_mandate_hash`. Its leaves are domain-separated, salted commitments to each document the product lists (for the rental product: the lease, the signed instrument, the cap schedule, the beneficiary's mandate). Opening one document takes a Merkle proof. A rotation (an amendment, a cover adjustment) writes a new root and emits the old one. The root stays 32 bytes: the operator chooses the document, so collision resistance matters. `refs_root` is also the amendment's staleness guard (`expected_refs_root`), which replaces a stored amendment count.

**Settlement.** One `settlement_hash` on the filing replaces `pix_e2e_hash` and the planned `landlord_mandate_hash` and `quitacao_hash` of the filing: a keyed commitment to the payment's evidence (the transfer's end-to-end id, the mandate in force, the beneficiary's receipt). Rental names stay off-chain as the product's labels.

**Every current and planned field, with its generic name and place:**

| Account | Field today or planned (ADR 0012, 0032, 0035) | Generic name and place | Why |
|---|---|---|---|
| `Guarantee` | `default_cover`, `exit_cover`, `default_paid`, `exit_paid`, `provision_default`, `provision_exit` | `legs[0..2].{cover, paid, provision}` | Product defines leg meaning (ADR 0035) |
| `Guarantee` | `pending_default_cover`, `pending_exit_cover`, `pending_refs_hash`, `pending_at` | `PendingAdjustment` account (decision 3); `flags.PENDING_ADJ` | Lives ≤ 30 days; keeps finalize argument-free |
| `Guarantee` | `id`, `agency_id`, `reserve_config` | **seeds** `(reserve_config, agency_key, agency_seq)`; the opaque id in `GuaranteeRegistered` | Repeats the seeds; the agency key is 16 bytes (decision 2) |
| `Guarantee` | `refs_hash`, planned `contract_cap_hash`, `landlord_mandate_hash` | `refs_root` (leaves off-chain) | One commitment |
| `Guarantee` | planned `exoneration_effective_ts`, `keys_returned_ts` | `liability_end_ts: u32`, `end_reason: u8`, `flags.RETURNED` | Only one end is live at a time; the reason says which |
| `Guarantee` | planned `claims_tail_until_ts` | derived from the immutable product | No stored copy needed |
| `Guarantee` | status `EXONERATING`, `LEASE_ENDED` | `ENDING`, `ENDED` (same codes) | Generic |
| `Guarantee` | `registered_at`, `risk_band`, planned amendment count | events only (`GuaranteeRegistered`, amendment event); `refs_root` guards amendments | No rule reads them after registration |
| `Guarantee` | `closed_at: i64` | `closed_at: u32` | Read by reinstatement and account close |
| `Guarantee` | — | `prev_status: u8` (new) | `reinstate_guarantee` restores it; confirm against ADR 0020 |
| `Guarantee` | — | `live_filings: u16` (new) | Account close requires 0, so no filing's rent is stranded |
| `ClaimFiling` | `paid_amount` | **dropped** | Always equals `provision` |
| `ClaimFiling` | `paid_at`, `payments_account`, `settled_at`, planned `request_complete_ts`, `debt_calc_hash` | events only | No rule reads them |
| `ClaimFiling` | `pix_e2e_hash`, planned `landlord_mandate_hash`, `quitacao_hash` | `settlement_hash` | One keyed commitment |
| `ClaimFiling` | `filed_at: i64`, planned `accrued_until_ts: i64` | `u32` each | `accrued_until_ts ≤ liability_end_ts` is checked at filing |
| `Product` (ADR 0035) | `exoneration_notice_secs` | `guarantor_notice_secs` | Generic |
| `Product` (ADR 0035) | `RULE_REQUIRES_RETURN` reads `keys_returned_ts` | reads `Guarantee.flags.RETURNED` | Generic |

**Events must be complete.** Because history leaves the accounts, every event must carry what the account no longer does. Every mutation emits a full-state event, `GuaranteeState { reserve, agency_key, agency_seq, record_bytes, state_hash, mutation_seq }`, alongside the existing delta events; `GuaranteeClosed` gains `from_status`; the liability-end event carries `liability_end_ts`, `end_reason` and the derived tail; the account close emits `GuaranteeFinalized` with the final state and `final_state_hash`. Every event after registration carries `(reserve, agency_key, agency_seq)`, and `GuaranteeRegistered` maps that pair to the opaque id.

### 2. Addressing: per-agency sequence, never reused

A guarantee lives at

```text
["guarantee", reserve_config, agency_key, agency_seq_u32_le]
```

- **`agency_key: [u8; 16]`** is a **static opaque key** per agency (K0), derived from the platform's **full** 32-byte opaque agency id with a domain-separated hash: `agency_key = sha256("mutav:agency_key:v1" ‖ agency_id)[..16]`. It is the same key in the phase-1 bridge leaf, the book seed and the guarantee seed (decision 9). It is never derived from the agency's tax id or name, never a prefix of the id, and never reassigned. Uniqueness is set out below.

**Why a hash of the full id, and 16 bytes (round 1, F-T2-2).** The spike keyed the book by `agency_id[..16]`, and round 1 showed that two agencies whose ids share their first 16 bytes share one book: count 2, cover summed (`agency_book.rs:547`). A truncated prefix is unique only if the id's first half is, and nothing guarantees that (a structured or versioned id format would break it). Hashing the whole id with a domain tag spreads every id bit over the key and cannot collide with any other use of SHA-256 in the program. The remaining risk is a random collision of the 16-byte output. By the birthday bound, p ≈ n² / 2¹²⁹:

| Agencies `n` | p (16-byte key) | p (32-byte key) |
|---|---|---|
| 1,000 (well beyond the pilot) | 1.5 × 10⁻³³ | ≈ 10⁻⁷¹ |
| 100,000 (more than every agency in Brazil) | 1.5 × 10⁻²⁹ | ≈ 10⁻⁶⁷ |
| 1,000,000 | 1.5 × 10⁻²⁷ | ≈ 10⁻⁶⁵ |

An attacker cannot grind a collision: the platform generates agency ids, not the agency, and a chosen pair would still cost about 2⁶⁴ hashes. Keeping 32 bytes would add 16 bytes to every writer's arguments (register 628 → 644 of 1,232), to every event, every bridge leaf and every child seed, for no measurable gain. **Recommendation: the 16-byte hashed key.**

**Uniqueness is checked twice.** Off-chain, the platform's agency table keeps `agency_key` under a unique index and refuses an agency whose key is taken. On-chain, `open_agency_book` uses explicit `init`, so a second agency mapping to an existing key fails with "already in use" and never merges into the first book. The book **stores the full 16-byte key** (offset 10) and every writer checks `book.agency_key == agency_key` as well as the seeds, so a context that derived the book from another expression is still refused. The derivation is frozen before the first bridge posting (decision 11).
- **`agency_seq: u32`** is assigned by the agency's book: `register_guarantee` requires `agency_seq == book.next_agency_seq` (`AgencySeqMismatch`) and increments it. The counter is monotonic and never reset, so **an address is never reused** and a closed guarantee needs no tombstone. A retried or malicious registration with a used seq is refused by the check, and one with the next seq is simply the next guarantee. The book's `next_agency_seq` is a `u64` in the spike; whether it narrows to `u32` to match the seed is a tech-lead item (decision 11).
- **Trade.** On-chain uniqueness of the opaque lease id is gone: the program no longer refuses a second registration of the same lease id, because the id is no longer the address. The platform keeps the id → `(agency_key, agency_seq)` map unique, and the agency's own count catches a duplicate (decision 5). Whether that is worth about R$65k of tombstones by year 10 is decision **D1**.
- **Registration is serialised per agency.** The SDK predicts the next seq from the book; a concurrent registration for the same agency fails with `AgencySeqMismatch` and is retried. Different agencies do not contend.

### 3. Accounts and sizes

Offsets include the 8-byte discriminator.

**`Guarantee`: 192 bytes, fully closable.** 173 live, 19 reserved.

| Offset | Field | Type | Bytes | Read by |
|---|---|---|---|---|
| 0 | discriminator | | 8 | Anchor type check |
| 8 | `version`, `bump` | `u8` × 2 | 2 | version guard (R1b); seeds |
| 10 | `status` | `u8` | 1 | file, close, adjust, finalize, reinstate, account close |
| 11 | `prev_status` | `u8` | 1 | `reinstate_guarantee` |
| 12 | `close_reason` | `u8` | 1 | self-description (`RELEASED`, `VOID`) |
| 13 | `end_reason` | `u8` | 1 | `record_liability_end`; product end-reason rules |
| 14 | `flags` | `u8` | 1 | bit 0 `RETURNED` → file; bit 1 `PENDING_ADJ` → close, account close |
| 15 | `open_claims` | `u16` | 2 | file, pay, close, adjust |
| 17 | `live_filings` | `u16` | 2 | account close requires 0; `file_claim` +1, `close_claim_filing` −1 |
| 19 | `product_id`, `product_version` | `u16` × 2 | 4 | `Product` seeds; the tail is derived from the product |
| 23 | `extensions` | `u16` | 2 | account close requires 0 |
| 25 | `agency_seq` | `u32` | 4 | its own seed; events. Constraints re-derive the address from the instruction arguments |
| 29 | `legs` | `[Leg; 4]`, 24 each | 96 | file, pay, close, adjust, finalize |
| 125 | `refs_root` | `[u8; 32]` | 32 | finalize rotation; amendment guard; agency check of the cover |
| 157 | `liability_end_ts` | `u32` | 4 | file (accrual, tail), close |
| 161 | `closed_at` | `u32` | 4 | reinstate window; account close after `close_delay_secs` |
| 165 | `cover_anniversary_at` | `u32` | 4 | adjustment window |
| 169 | `cover_adjusted_at` | `u32` | 4 | adjustment window |
| 173 | `end_recorded_day` | `u16` | 2 | UTC day the end was recorded; the tail starts the next day (audit #5 L-P1-1) |
| 175 | `_reserved` | `[u8; 17]` | 17 | the last byte is earmarked `payer_slot` (decision 6) |
| | **Total** | | **192** | |

The agency key lives only in the seeds; storing it as well (224 bytes) would buy a `memcmp` filter the book makes unnecessary. `u32` times are safe through 2106; every write is a checked `u32::try_from(now)`.

**`ClaimFiling`: 160 bytes, closable.** Seeds `["filing", reserve_config, agency_key, agency_seq_le, notice_ref_hash]`. (`"filing"`, not `"claim"`, because `"claim"` is a prefix of the live `"claims"` token-account seed; the layout pass checks every pair of seeds, D23.)

| Offset | Field | Type | Bytes |
|---|---|---|---|
| 0 | discriminator | | 8 |
| 8 | `version`, `bump` | `u8` × 2 | 2 |
| 10 | `leg`, `category`, `status`, `flags` | `u8` × 4 | 4 |
| 14 | `revision` | `u16` | 2 |
| 16 | `provision` | `u64` | 8 |
| 24 | `approved_amount` | `u64` | 8 |
| 32 | `filed_at`, `accrued_until_ts` | `u32` × 2 | 8 |
| 40 | `guarantee` | `Pubkey` | 32 |
| 72 | `notice_ref_hash` | `[u8; 32]` | 32 |
| 104 | `settlement_hash` | `[u8; 32]` | 32 |
| 136 | `_reserved` | `[u8; 24]` | 24 |
| | **Total** | | **160** |

`approved_amount` stays a `u64` because ADR 0021's approval check is audited. `settlement_hash` is a candidate for event-only (−32 bytes); left to the layout pass.

**`PendingAdjustment`: 110 bytes, transient** (≤ 30 days). Seeds `["adjustment", guarantee]`. (`"adjustment"`, not `"pending"`, because `"pending"` is a prefix of `"pending_deposits"` and `"pending_redemptions"`, D23.)

| Offset | Field | Type | Bytes |
|---|---|---|---|
| 0 | discriminator | | 8 |
| 8 | `version`, `bump` | `u8` × 2 | 2 |
| 10 | `covers` | `[u64; 4]` | 32 |
| 42 | `refs_root` | `[u8; 32]` | 32 |
| 74 | `pending_at` | `u32` | 4 |
| 78 | `payer` | `Pubkey` | 32 |
| | **Total** | | **110** |

`adjust_cover` creates it (`init`, so "one pending at a time" is account existence) and sets `flags.PENDING_ADJ`. `finalize_cover_adjustment` stays **permissionless and argument-free**: it reads the values from this account, runs today's audited `check_step` against the state at finalize, applies the covers, rotates `refs_root` (the event carries the old one) and closes the account to its recorded `payer`. `cancel_cover_adjustment` and `close_guarantee` close it too (`close_guarantee` takes it as an optional account, required when `PENDING_ADJ` is set). A per-record payer is right here, unlike on the guarantee: the account lives days, so refunds cannot chase a rotated key, and it can close while reclaim is off. Rent R$0.47 at 5,080, at most once a year per guarantee.

**`AgencyBook`: 256 bytes, one per agency per reserve, never closed.** Seeds `["book", reserve_config, agency_key]`. The seed `"book"` is not prefixed by the retired `"agency"` seed and is added to the retired-seed guard test.

| Offset | Field | Type | Bytes | Meaning |
|---|---|---|---|---|
| 0 | discriminator | | 8 | |
| 8 | `version`, `bump` | `u8` × 2 | 2 | version guard; stored bump |
| 10 | `agency_key` | `[u8; 16]` | 16 | the full hashed key (decision 2), written by the opener and checked by every writer |
| 26 | `guarantee_count` | `u32` | 4 | `ACTIVE` guarantees: +1 on register and reinstate, −1 on close |
| 30 | `next_agency_seq` | `u64` | 8 | seed of the next guarantee; monotonic, never reset |
| 38 | `remaining_cover_sum` | `u64` | 8 | the same delta as `VaultState.remaining_cover_total`, in the same instruction |
| 46 | `provisions_sum` | `u64` | 8 | the same delta as `VaultState.provisions` |
| 54 | `_reserved` | `[u8; 202]` | 202 | R9 floor for a never-closed account (room for `opened_at`, a per-leg split, `closed_count`) |
| | **Total** | | **256** | |

**`VaultState`** (per reserve under ADR 0033) gains 60 bytes from its padding (about 108 spare): `books_opened: u32`, `guarantees_created: u64`, `closed_history_root: [u8; 32]`, `closed_history_count: u64`, `mutation_seq: u64`.

**Rule R9, as this ADR amends it** (replacing ADR 0035 decision 4c):

> **R9. Headroom.** A per-record account that is **closed at the end of its life** (`Guarantee`, `ClaimFiling`) keeps **at least 16 bytes reserved, and its size is rounded up to a multiple of 32**. Growth beyond that goes to an extension PDA (`["extension", reserve_config, agency_key, agency_seq_le, k]`, flagged in `extensions`) or to a new `version` read alongside the old one until old records drain. A **transient** account (lifetime ≤ 30 days: `PendingAdjustment`) keeps none. A **never-closed** account (`AgencyBook`, `IncomeReceipt`) keeps at least 256 bytes and one third; a singleton keeps at least 128 bytes (it can be reallocated). A design that breaks the rule needs an ADR.

The 256-byte floor exists because a forever account cannot be migrated. A closable record drains within one lease cycle (about 43 months: a 30-month lease, a 12-month tail, a 1-month delay), so a layout change is a `version` bump plus a dual read, never a bulk migration. New semantics go in a new `product_version`; cold data goes in extensions; the legs are already at the generic maximum of four. Keeping one third instead would make the guarantee 264 bytes, +R$0.14 of deposit and about +R$20k of float at year 10; the argument against it is leanness, not cost (D4). `sizes_are_pinned` pins `GUARANTEE_SIZE == 192`, `CLAIM_FILING_SIZE == 160`, `PENDING_ADJUSTMENT_SIZE == 110`, `AGENCY_BOOK_SIZE == 256`; the layout tests pin `size_of::<Leg>() == 24` and every offset above.

### 4. The agency book and its writers

**Opening.** Only the operator-only `open_agency_book(agency_key)` creates a book (explicit `init`; `books_opened += 1`). It is **not** created with `init_if_needed`, which ADR 0019 removed from this program.

**Writers.** Six instructions write the book **in the same instruction, by the same amount, as `VaultState`**:

| # | Instruction | Book update | Errors |
|---|---|---|---|
| 1 | `register_guarantee(agency_key, agency_seq, …)` | `require!(agency_seq == next_agency_seq)`; `next_agency_seq += 1`; `guarantee_count += 1`; `remaining_cover_sum += cover`; `VaultState.guarantees_created += 1` | `AgencySeqMismatch`, `ConstraintSeeds`, `AccountNotInitialized`, `MathOverflow` |
| 2 | `finalize_cover_adjustment(agency_key, agency_seq)` (**permissionless**) | `remaining_cover_sum += delta` | `ConstraintSeeds`, `MathOverflow` |
| 3 | `file_claim(agency_key, agency_seq, …)` | `provisions_sum += amount` | same |
| 4 | `pay_claim(agency_key, agency_seq, …)` | `provisions_sum −= released`; `remaining_cover_sum −= amount`, both **saturating**, with an alarm event on underflow (decision 4, F-T2-3) | `ConstraintSeeds` only: never `MathOverflow` on the book |
| 5 | `close_guarantee(agency_key, agency_seq, reason)` | `remaining_cover_sum −= released`; `guarantee_count −= 1` | same |
| 6 | `reinstate_guarantee` (ADR 0020, later) | `remaining_cover_sum += restored`; `guarantee_count += 1` | same |

Each writer carries one seeds constraint `["book", reserve_config, agency_key]` with the stored bump, one `book.agency_key == agency_key` check, one version guard, and 1 to 3 arithmetic lines (checked, except in `pay_claim`) mirroring the `VaultState` lines next to them. **Not writers:** `adjust_cover` (propose) and `cancel_cover_adjustment` move no cover; `settle_payout` and `approve_claim` change no amounts; `close_guarantee_account` and `close_claim_filing` reclaim records already at zero.

**The invariant.** For every reserve: **Σ books.`remaining_cover_sum` = `VaultState.remaining_cover_total`**, **Σ books.`provisions_sum` = `VaultState.provisions`**, **Σ books.`next_agency_seq` = `VaultState.guarantees_created`**, and the number of books = `books_opened`. It is enforced by construction and by property test, not at runtime.

**The riskiest constraint: the book and the guarantee are derived from the same `agency_key`.** Under these seeds a wrong book means a different `agency_key`, which derives a different guarantee address, which does not exist or belongs to that other agency. Another agency's book can be passed **only if a context derives the two PDAs from different expressions**. That is the one review item per context, mechanical and grep-checkable ("both seeds use the same `agency_key` expression"), with one negative test per writer. It matters most in the **permissionless `finalize_cover_adjustment`**, where an attacker chooses every account and only the seeds stand between them and another agency's book.

**How a missed writer fails.** It drifts. A `pay_claim` that forgets the book leaves it too high, and nothing on-chain notices; the property test, the agency's check and the watcher's Σ check (below) catch it. A drift that leaves it too low makes a later checked subtraction underflow. In `close_guarantee` that refuses a close: a liveness bug, not a loss of funds, and it is loud. In `pay_claim` it would refuse a claim payment, which spec §4 forbids, so `pay_claim` saturates instead (F-T2-3). The acceptance criteria are the property suite over all six writers (decision 10).

**F-T2-3: the book write in `pay_claim` never blocks a claim payment.** Round 1 found that a checked `remaining_cover_sum −= amount` on a book that drifted low fails with `MathOverflow`: a new way to block a claim payment, against the coverage gate rule (spec §4) and the `pay_claim_is_never_refused_for_coverage` property, whose `book_drift_pct` case passes today only because the spike's `pay_claim` takes no book. Two options:

- **(a) Saturating write plus an alarm (recommended).** `pay_claim` does `provisions_sum = provisions_sum.saturating_sub(released)` and `remaining_cover_sum = remaining_cover_sum.saturating_sub(amount)`. If either would have gone below zero, it emits `AgencyBookDrift { reserve, agency_key, agency_seq, field, book_before, delta, mutation_seq }` and the payment proceeds. `VaultState` keeps its checked arithmetic, unchanged: it is the reserve's ledger; the book is not.
- **(b) Drift impossible by construction, checked subtraction.** Argue from per-agency equality on every writer (the T2a property) that the book can never be lower than what `pay_claim` subtracts.

**Why (a).** Claim payment liveness beats book strictness. The book is a verification aid: nothing gates money on it, so clamping it can misstate one agency's totals but cannot move a token or change NAV, coverage or free capital. Option (b)'s proof is a property test, not a runtime check (the invariant above), and it must hold for every future writer and every upgrade, including `reinstate_guarantee` (row 6, not yet built); any bug there would turn into a refused claim payment, found by a tenant's landlord rather than by MUTAV. Option (a) costs one event and two saturating subtractions, and keeps the drift visible. The other writers stay checked: a refused register, finalize, file or close blocks no payment and makes the drift loud. A book that clamped in `pay_claim` is wrong from then on, so a later close for that agency may be refused; v1 has no instruction to repair a book, and the fix is a reviewed program upgrade.

**How the alarm is watched.** Two channels. The platform's event indexer (decision 8) raises an incident on any `AgencyBookDrift`, in near real time. The [governance watch](../security/governance-watch.md) gains a CRITICAL check when this ADR is implemented: every 6 hours, for each reserve, it reads all books and `VaultState` at one slot and compares the four Σ equalities; a mismatch or a failed read mails the founders like any other finding. The Σ check also catches drift that leaves a book too high, which emits no event. Both channels only report; neither writes on-chain.

**What the book must never do.** No instruction closes a book, and an `agency_key` is never reassigned: a re-opened book would restart at seq 0 and re-open used guarantee addresses. The book's rent (R$0.76 per agency per reserve at 5,080) is sunk by design. Moving a portfolio between agencies means close and re-register; a `reassign` instruction that never resets a seq is possible later (G8).

### 5. Agency verification, without an indexer

This is founder check **(c)**. An agency runs it with only `getAccountInfo` and `getMultipleAccounts` (100 keys per call), which every free RPC tier and the public endpoint serve; no `getProgramAccounts`, no indexer, no trust in the RPC or the operator:

```text
book  = getAccountInfo(PDA("book", reserve, my_agency_key))
addrs = [PDA("guarantee", reserve, my_agency_key, s) for s in 0 .. book.next_agency_seq]
accts = getMultipleAccounts(addrs) in chunks of 100            # ~30 calls for 3,000 guarantees
ACTIVE = accounts that exist with status ACTIVE
assert |ACTIVE|                  == book.guarantee_count        # an RPC that drops an account is caught
assert Σ remaining_cover(ACTIVE) == book.remaining_cover_sum
assert Σ provisions(ACTIVE)      == book.provisions_sum
assert book.next_agency_seq      == my own count of signed guarantees   # omission or misfiling is caught
for each ACTIVE: open refs_root with my salt → the cover matches my signed contract
missing seqs = closed and reclaimed → GuaranteeFinalized event + closed_history_root
```

**Third parties close the loop:** (a) read `VaultState` and the reserve token account; (b) list books by discriminator, check the count equals `books_opened`, then check the Σ invariant of decision 4. A full public audit at year 10 is about 1,400 `getMultipleAccounts` calls, roughly 6 minutes on the public endpoint. An early close by the operator shows as a `guarantee_count` drop, inside ADR 0020's 30-day reinstatement window.

**What no design prevents.** No data structure stops the operator from omitting a lease, under-registering cover or closing early. This design makes each of those **detectable by the agency, immediately, on its own**. The SDK ships the verifier; onboarding an agency includes running it.

### 6. Lifecycle and rent

```text
ACTIVE ── record_liability_end ──▶ ENDING | ENDED ── tail runs out, close_guarantee(RELEASED) ──▶ CLOSED
ACTIVE ── close_guarantee(VOID) ──▶ CLOSED          EXHAUSTED ── close_guarantee(RELEASED) ──▶ CLOSED
CLOSED ── reinstate_guarantee, while now − closed_at ≤ max_reinstate_age ──▶ prev_status
CLOSED, now − closed_at > close_delay_secs ──▶
    close_claim_filing × n   (anyone; filing SETTLED, or PAID and past settle_grace)   live_filings −= 1
    close_guarantee_account  (anyone; live_filings == 0, !PENDING_ADJ, extensions == 0, reclaim enabled)
```

**`close_guarantee_account` (permissionless).** Anyone may close a guarantee when every condition holds on-chain; the caller earns nothing. `status == CLOSED` (so `open_claims == 0` and the tail has run out), `live_filings == 0`, `PENDING_ADJ` clear, `extensions == 0`, `now − closed_at > close_delay_secs` with `close_delay_secs ≥ max_reinstate_age` (so nothing that can still be reinstated is closed), `rent_collector` set, and reclaim enabled (`close_delay_secs != 0` and the reclaim bit of `disabled_ops` clear). It computes `final_state_hash` (the frozen `state_hash` of decision 9 over the final record), emits `GuaranteeFinalized` with the whole final state, folds the hash into the history root and does a plain Anchor `close` to `rent_collector`. No realloc, no second discriminator. The guarantee and its 0 to 2 filings fit in one transaction.

**`close_claim_filing` (permissionless).** Anyone may close a filing, refunding all its rent to `rent_collector`, when its guarantee is `CLOSED` with `now − closed_at > close_delay_secs`, and the filing is `SETTLED` (or `WITHDRAWN`, once that status ships), or `PAID` with `now − closed_at > close_delay_secs + settle_grace_secs`. A `FILED` filing is never closable. A late settlement is recorded by the event-only operator instruction `record_late_settlement(agency_key, agency_seq, notice_ref_hash, settlement_hash)`, which moves no money and writes no state. Filings close before their guarantee (`live_filings` enforces it), so while the guarantee account exists the filing PDA cannot be recreated by a replayed notice: `file_claim` needs a live guarantee in a filing status. After the guarantee is closed, its address can never hold a guarantee again (decision 2), so no filing can be created under it.

**History root.** Every guarantee close and filing close does

```text
closed_history_root = sha256("mutav:closed-history:v1" ‖ closed_history_root ‖ account pubkey ‖ final_state_hash)
closed_history_count += 1
```

so anyone holding an archive of the close events can prove it complete and unaltered. With the dense per-agency index, **closed guarantees + live guarantees = `guarantees_created`**: a reader can prove it has seen every guarantee ever created. Coverage never needs an archived record: `close_guarantee` has already released the remaining cover from `VaultState` and the book.

**Gate on enabling reclaim.** Reclaim ships **off** (`close_delay_secs = 0`). The protocol admin may set a non-zero delay only after a property test passes that **replays the events and rebuilds every per-record account's state** (each `Guarantee` and `ClaimFiling` field, each book, and the history root), and after the platform's event indexer and reader switch (decision 8) are live. The deployment record names the test run. The gate matters more here than in the tombstone draft: after a close there is no on-chain remnant at all.

**Rent: who pays, who gets it back.**

- **Funding.** A dedicated **rent-payer wallet** signs as `payer` on `register_guarantee`, `file_claim`, `adjust_cover` and `open_agency_book`. It is a KMS-held hot wallet funded from the activation fee, holding only SOL. The program refuses `payer == operator` (`InvalidParameter`), so the SOL float never sits on the claims key. Agencies have no Solana wallets (onboarding is Auth0), so they never fund rent.
- **Refunds.** Every lamport released by `close_guarantee_account`, `close_claim_filing` and `withdraw_excess_rent` goes to **`rent_collector`**, a cold MUTAV treasury address on the config (`ProtocolConfig` under ADR 0033; `VaultConfig` until then). Only the protocol admin changes it, as a new destination kind behind ADR 0034's destination delay and veto. Zero means unset, and every reclaim instruction refuses while it is unset (the Squads `RentReclamationDisabled` pattern). **The caller gets nothing**, so a crank can be neither monetised nor redirected. Config-level costs 0 bytes per record. If a separately owned operator company ever funds its own rent in a shared reserve, the earmarked last reserved byte becomes a 1-byte `payer_slot` indexing `rent_collectors[n]`; records created before read 0, the protocol collector, so nothing is migrated.
- **Excess rent.** A permissionless **`withdraw_excess_rent(account)`** moves any lamports above `Rent::minimum_balance(data_len)` from a program-owned `AgencyBook`, `IncomeReceipt`, singleton, or a live `Guarantee` or `ClaimFiling` to `rent_collector`, identified by discriminator and owner. A program-owned PDA can release lamports only through its own program, so without it the excess of accounts created at today's rate stays locked if SIMD-0437's later steps land (2,575 → 1,322 → 696). Under B a closable record returns everything at close anyway, so the instruction matters most for the books and singletons.

### 7. Cost

**Per guarantee, against the R$150 activation fee** (the deposit is paid from the guarantee's own fee and comes back to MUTAV at close):

| Account | Bytes | At 5,080 | % of fee | Refunded | At 696 |
|---|---|---|---|---|---|
| **`Guarantee`** | **192** | **R$0.63** | **0.42%** | **all, at close** | R$0.09 |
| `ClaimFiling` (0.125 per lifecycle) | 160 | R$0.57 | 0.38% per claim | all, at close | R$0.08 |
| `PendingAdjustment` (≤ 30 days) | 110 | R$0.47 | — | all, at finalize or cancel | R$0.06 |
| **`AgencyBook`** | **256** | **R$0.76 per agency** | ≈0.10% at the pilot (19 agencies, 97 guarantees); ≈0.002% at scale | never (sunk by design) | R$0.10 |

Holding the refundable guarantee deposit for its ~43-month life costs about **0.15% of the fee** at an illustrative 10% cost of capital; **nothing per guarantee is sunk**. The fee covers the deposit about 240 times over. At a R$75 fee, every percentage doubles.

**The cost study's 100k-active book** (about 140k live, 324k signed by year 10, 2,000 agencies):

| Layout | Year 10 at 5,080 | Year 10 at 696 |
|---|---|---|
| Current (377 bytes, never closed) | **~R$359k** | ~R$49k |
| ADR 0035 draft (768/512, never closed) | ~R$620k | ~R$85k |
| Earlier draft of this ADR (512 → 48-byte tombstone) | ~R$250k (≈R$65k of it tombstones, growing ≈R$13k a year) | ~R$34k |
| **This ADR (192-byte closable record + 256-byte books)** | **~R$98k**, flat once the book is steady | **~R$13.5k** |

The year-10 figure tracks the **live** book, not history. The SIMD-0437 rent cut to 696 lamports per byte makes it **~7× lower**. Every SOL figure moves with the SOL price; the rent rate is read from `Rent`, never hard-coded.

### 8. Responsibility matrix

Roles follow ADR 0020, ADR 0031 and ADR 0034: the protocol admin is slow and time-locked and sets ceilings; the operator records contract facts, fast and reversible; the pauser and guardians may only tighten; anyone acts where every condition is on-chain.

| Duty | Owner | Mechanism |
|---|---|---|
| Claims tail length | Protocol admin, through the product (ADR 0035) | Fixed by the immutable product version; ≤ 3 years (`MAX_CLAIMS_TAIL_SECS`); a running tail is never shortened |
| `close_delay_secs`, `settle_grace_secs` | Protocol admin | Time-locked `set_config`; `close_delay_secs ≥ max_reinstate_age` validated both ways; a program floor on `settle_grace_secs` |
| `open_agency_book`, assigning `agency_key` | Operator (on-chain); platform generates the key | Explicit `init`; a key is never reassigned |
| Liability end, `close_guarantee`, `reinstate_guarantee` | Operator | Contract facts; reversible within `max_reinstate_age` |
| `finalize_cover_adjustment` | **Anyone** | After the adjustment delay; the book binding is seed-checked |
| `close_guarantee_account`, `close_claim_filing`, `withdraw_excess_rent` | **Anyone** | All gates on-chain; the caller earns nothing |
| Stop reclaim, lengthen `close_delay_secs` | Pauser, guardians | Tighten-only (ADR 0034); the reclaim bit of `disabled_ops`, outside `pause`; only the protocol admin re-enables |
| `rent_collector` | Protocol admin | Destination delay and veto (ADR 0034 decision 7) |
| Funding rent | Rent-payer wallet | Platform-funded KMS hot wallet, never the operator key |
| Book and `VaultState` totals, `closed_history_root`, full-state events | Program | Automatic, in the same instruction |
| Late settlement record | Operator | `record_late_settlement`, event only |
| Verifying its own book | Each agency | The SDK verifier (decision 5), run at onboarding and on demand |

**Platform requirements for the mutav-app refactor.** The protocol work is small; this list is the critical path, and reclaim stays off until the first four exist.

1. **Event indexer** that decodes every program event with the SDK's open decoder, and a **reader switch**: the transparency page, the admin app and the pilot app read history from events, and live state by `(agency_key, agency_seq)` through the book, not from `getProgramAccounts`.
2. **Archive redundancy**: a second archival provider and a public, signed periodic export of decoded events, with an availability commitment in the agency and beneficiary terms at least as long as the longest retention period.
3. **Id, key and salt custody**: a commitments table holding, per record, the opaque random id, its `(agency_key, agency_seq)`, each leaf's random salt and key version, and the leaves of `refs_root`, classified as personal data with a retention rule; per agency, its `agency_key`.
4. **Seq assignment**: read `next_agency_seq`, one in-flight registration per agency, retry on `AgencySeqMismatch`, and a unique id → seq map.
5. **Salt delivery and escrow**: each record's salts go to the agency and the beneficiary (for the rental product, the landlord) with the signed instrument, and to an escrow outside the operator company.
6. **LGPD retention and crypto-shredding** (decision 9).
7. **Rent-payer funding and monitoring**: SOL float runway, rent locked in live accounts, refunds due; an alert below N days of runway.
8. **Lifecycle mapping**: the off-chain exit window fits inside the on-chain claims tail; the platform triggers `record_liability_end` and `close_guarantee`, and may crank reclaim.
9. **The agency verifier** shipped to agencies and run at onboarding.

If the operator disappears, reclaim still works (anyone), refunds still reach the treasury, every agency can still verify its book on any RPC, history is checked from the archive against the on-chain root, and salts survive in escrow and with the parties.

### 9. LGPD and data minimization

Anything written to Solana stays in public archives, so closing an account erases nothing. The design puts **no personal data on-chain in any form** (ADR 0019): opaque random keys and sequence numbers, amounts, codes, and salted or keyed commitments.

- **A random salt per record** (per leaf of `refs_root`, and a key per keyed hash), generated by the platform, never derived from the document. Shared with the agency and the beneficiary with the instrument, and held in escrow outside the operator.
- **Erasure is salt deletion.** At the end of retention the platform deletes the documents, the salts, the HMAC keys and the opaque-id-to-person map. The on-chain record and its events remain as an unlinkable financial record. The EDPB's blockchain guidelines (02/2025, v2.0, July 2026, paras 52–54 and 102–104) take this position; LGPD art. 12 places irreversibly anonymised data outside the law; whether ANPD agrees for salted hashes is a counsel question.
- **The agency book is visible.** A book shows each opaque agency's count, remaining cover and provision signal: the same exposure as today's per-guarantee `agency_id`. The default is one static key per agency (K0); sole traders (MEI) may get split books (K2). Whether to publish provisions per book at all is D2.
- **Retention, proposed:** liability end and return of the asset, plus the claims tail, **plus 5 years** (CC 206 §5º I), with a **10-year ceiling** (CC 205). AML or regulated-entity rules may set 5 to 10 years. **Counsel sets the number.**
- **Two separate clocks.** On-chain reclaim runs at `closed_at + close_delay_secs` (weeks). Off-chain retention runs years. Reclaim is not an LGPD mechanism and retention does not delay reclaim.

### 10. Measured prototype

A throwaway LiteSVM spike (`spike/agency-book`, local commit `c5523fd`, not pushed) built the book, the opener and two writers on today's seeds, with the book bound through the guarantee's stored agency field, and measured them:

| Measurement | Result |
|---|---|
| `register_guarantee` compute units, opt-level z (shipped) | 38,790 → 43,167: **+4,377** (o3: +3,056) |
| `close_guarantee` compute units, opt-level z | 30,917 → 35,077: **+4,160** (o3: +2,968) |
| `open_agency_book`, once per agency | 16,629–21,129 (z); 8,762–10,262 (o3) |
| Headroom | every figure under 26% of the 200k default |
| Transaction size | register 586 → 628 bytes (+42); close 440 → 473 (+33); limit 1,232 |
| Σ invariant property test | **passes**: 8 seeds × 120 random steps over 5 agencies (≈380 registrations, ≈180 closes), checked after every step; refused calls never consume a seq |
| Binding negative tests | **pass**: another agency's book is refused with `ConstraintSeeds` in register and close, and nothing moves |
| Seq tests | a replayed, skipped or `u64::MAX` seq is refused (`AgencySeqMismatch`); opening twice fails; a non-operator gets `Unauthorized` |
| Existing suite | `guarantees.rs` 20/20 after two fixture changes |
| Program code added | 141 lines raw, **104 non-comment**; ≈180 for the full design (estimate) |
| `.so` size | 680,056 → 696,880 bytes (+16.8 KB, +2.5%); ≈+0.12 SOL of program rent once |
| Binding bugs found | **0** |

The other writers (finalize, file, pay) should cost about +4.2k compute units each. **Not built:** the seed switch to `(agency_key, agency_seq)` (one more 16-byte seed and an argument per writer, ≈1–1.5k compute units, estimated), the file, pay and finalize writers, the client regeneration and the event-wire tests.

**Audit surface.** The full design adds 1 account type and 1 opener, 6 writer contexts each with one seeds constraint and one version guard, 1 `require!`, 1 new error (`AgencySeqMismatch`) and about 9 checked-arithmetic lines. Five things keep the review weight above "trivial": the Σ invariant is enforced by construction and property test, never at runtime; the permissionless finalize faces attackers directly; "never closed" rests on the absence of a close instruction; the binding moves into instruction arguments in six places; and every writer's error-order tests change (`AccountNotInitialized` now precedes `Unauthorized`).

**Round 1 of protocol testing (2026-11-30)** ran a property harness on the spike (`spike/agency-book`, commit `19fa1a0`, `tests/tests/agency_book.rs`): 5 agencies, random sequences of register, close, propose, finalize, cancel, file, pay, warp and wrong-book, checked against an independent model after every step. Register and close passed (`t2_register_close`, 48 cases × 1..=64 steps), and so did the wrong-book test on those two writers. The full suite failed as expected, with the minimal counterexample **`[Register, File]`**: Σ `provisions_sum` = 0 against `provisions` = 10000, because the spike's `file_claim` books the provision in `VaultState` and not in the book. Pay and finalize diverge the same way. Round 1 also found the prefix collision (F-T2-2, decision 2) and the payment-blocking subtraction (F-T2-3, decision 4); it left the finalize, file and pay wrong-book draws as no-ops (60% of draws), finalize reached in only 5–6 of 48 cases, enumeration untested, and the IDL scan run only by hand, since CI does not build the IDL. The register and close results show the harness works; they do not show the design is safe. Hence:

**Acceptance criteria.** The implementing PR is not accepted, and the design does not go to the external audit, until this property suite passes in CI:

1. **Σ books == `VaultState` over all six writers.** Random sequences over register, finalize, file, pay, close and reinstate (once ADR 0020 ships it, in the same suite) keep the four Σ equalities and the per-agency book == model after every step. `t2_full` is un-ignored, and `[Register, File]` is kept as a fixed regression case. Finalize is reached in a meaningful share of cases (round 1: 5–6 of 48), and `close_guarantee` after a pay and an adjust brings the book to exactly 0.
2. **A wrong book is refused on every writer.** For each of the six, another agency's opened book fails with `ConstraintSeeds`, a non-book account with an owner or discriminator error, a missing book with `AccountNotInitialized`, and the raw bytes of every book and of `VaultState` are identical before and after. The permissionless `finalize_cover_adjustment` gets the heaviest weight, since an attacker picks every account there. Two agencies whose ids share 16 bytes get two distinct books (the round-1 prefix test, flipped).
3. **`pay_claim` is never refused for a drifted book.** `pay_claim_is_never_refused_for_coverage` with `book_drift_pct` in 0..=100 passes for real, and each clamped case emits `AgencyBookDrift`.
4. **Enumeration by seq proves completeness.** For each agency, the guarantee PDAs over `0..next_agency_seq` are exactly its registered guarantees, live or closed (closed ones match a `GuaranteeFinalized` event), and Σ `next_agency_seq` == `guarantees_created`.
5. **The IDL scan runs in CI.** CI runs `anchor build` (which builds the IDL) before `no_instruction_closes_or_reallocs_a_book`, so "nothing closes or reallocs a book" is checked on every PR.

Also required:

- a lint or test that every writer derives the book and the guarantee from the same `agency_key` expression;
- "no address initialised twice" and the retired-seed guard extended with `"book"`;
- golden vectors for the `agency_key` derivation, one Rust and one TS implementation;
- one internal review pass over the six contexts.

A failure is a finding with its minimal sequence; no property is weakened to pass.

### 11. Phased path and what to freeze now

- **Phase 1 (pilot: Squads vault plus BRS, registry in Convex).** Mainnet phase 1 writes no per-guarantee accounts (mutav-app ADR 0012). Ship a **merkle-sum bridge** in mutav-app: a daily posting to one SPL Record account (SPL Memo as fallback) of `vault | seq | slot | root | total | count | c | required | balance`, signed by a dedicated poster key; a per-agency `proof.json`; and an open verifier that checks the agency's leaves against its own contracts and the root against the posting on any public RPC. About R$0.71 a year in fees plus R$0.51 of refundable rent, 4–7 dev-days (estimate). It upgrades (b) to one public, timestamped total and (c) to a proof of inclusion of each agency's own guarantees. It does **not** prove completeness, and the copy must say so. Nodes hash both child sums (`0x01 ‖ L.hash ‖ L.sum ‖ R.hash ‖ R.sum`), leaves `0x00 ‖ preimage`, sums unsigned.
- **Protocol v1, before the external audit: this ADR.** One layout pass with ADR 0033 and ADR 0035: the 192-byte `Guarantee`, the 160-byte `ClaimFiling`, the 110-byte `PendingAdjustment`, the 256-byte `AgencyBook`, R9 as amended, the `VaultState` and config carves, the new instructions and events, the core logic kept over a struct (`GuaranteeCore`, pure functions) separate from account loading. ADR 0032's code (#129) adapts in that pass: its pending fields move to `PendingAdjustment`; its timestamps become `u32`. Devnet redeploy under a new throwaway program id, with reclaim off.
- **Cutover.** Register the in-force phase-1 book in one batch, reconciled per agency to the last bridge total, then retire the bridge.
- **Scale.** Stay on this design. Move to a compressed registry (option C, with MUTAV's own merkle-sum tree) lazily, **only if the book passes about 50k active guarantees and the 696 rent cut has not landed**. At 696 the whole year-10 float is about R$13.5k. Old records drain over about 43 months; a new audit is needed either way.

**Freeze now** (in mutav-app and the leaf schema), so the later steps need no migration:

1. **The ids.** The opaque `guarantee_id` derivation (ADR 0019 names it; on mutav-app `main` it is only a type comment), and the index `(agency_key, agency_seq)`.
2. **The 16-byte static `agency_key`** per agency, `sha256("mutav:agency_key:v1" ‖ agency_id)[..16]` over the full 32-byte agency id (decision 2), with golden vectors: the same key in the bridge leaf, the book seed and the guarantee seed, unique-indexed in the platform's agency table. Leaf order is shuffled per post for unlinkability; no per-post salt (it would break cutover reconciliation).
3. **Leaf schema v1:** `state_hash = sha256("mutav:guarantee:v1" ‖ reserve ‖ agency_key ‖ agency_seq ‖ canonical_record_bytes)`, mirroring the 192-byte record; one Rust and one TS implementation with golden vectors. The per-reserve creation index (`guarantees_created` at registration) is **not** in the preimage: the record does not store it, so the account close could not recompute it. It is carried by `GuaranteeRegistered.creation_index` and bound in a future compressed leaf (layout pass D24). The same function is `final_state_hash`, so a closed guarantee hashes the same whether it lived in an account, a leaf or a slot.
4. **Child seeds on `(agency_key, agency_seq)`**, not on the guarantee's address: `["filing", reserve_config, agency_key, agency_seq_le, notice_ref_hash]` and `["extension", reserve_config, agency_key, agency_seq_le, k]`. A compressed leaf or a slab slot has no PDA, so this keeps options C and E open.
5. **Reserved names:** the seed prefixes `registry_tree` and `hot`, and spare `VaultState` padding for a future `tree_registry` and `registry_root`.

### 12. No compression for active guarantees in v1

Active guarantees stay regular, uncompressed Anchor PDAs. Every write to ZK-compressed state needs a fresh validity proof from an indexer or prover, so `pay_claim` would depend on that service: a liveness risk on the one path the coverage gate must never block. Writes cost 200k to 400k compute units, and same-slot updates to one record fail. Remaining cover and open claims are read by `file_claim`, `pay_claim` and `close_guarantee` and cannot sit behind a proof the program cannot check without a CPI. Compression removes nothing from the ledger, so it gains no privacy. SPL concurrent Merkle trees are append-only (`set_leaf` refuses an index past the rightmost leaf), so a later move uses a per-tree offset plus the index bound in the leaf preimage (decision 11).

### 13. Open decisions

Listed in [Open questions](../meta/open-questions.md#lean-guarantee-registry-adr-0036-proposed):

- **D1 (founders).** Is on-chain uniqueness of the opaque lease id worth about R$65k of tombstones by year 10 (0.23% of each fee, sunk)? A yes moves the recommendation to the runner-up (Alternatives).
- **D2 (founders; counsel for MEI).** Agency key exposure: K0 static key by default, K2 split books for sole traders; publish provisions per book at all?
- **D4 (founders, tech lead).** R9 headroom: 192 bytes tight, or 264 (one third)?
- **D7 (founders).** The rubric weights: a 5-point move from cost to generality, upgrade or history flips the ranking.
- **D9 (founders).** Is R$150 the launch activation fee, per product, explicitly funding the deposit? Which cost of capital prices the float?
- **G8 (founders).** How often portfolios move between agencies (sale, merger, one owner with several agencies); decides whether a `reassign` instruction is worth building.
- **Reversing ADR 0019 decision 3 (founders).** `AgencyExposure` was removed on 2026-10-10 because its cap never bound; the book brings a per-agency account back, for verification only.
- The values of `close_delay_secs` (at least `max_reinstate_age`, 30 days) and `settle_grace_secs` (founders).
- The 16-byte ids: confirm mutav-app ids are 128-bit random, and adopt the recommended `agency_key` derivation (decision 2: a domain-separated hash of the full agency id, 16 bytes) before the first bridge posting (founders, implementation).
- **F-T2-3 (founders).** The book write in `pay_claim`: the recommended saturating write plus an `AgencyBookDrift` alarm, or a checked subtraction backed by an equality argument (decision 4).
- `next_agency_seq` as `u32` or `u64`; `prev_status` against ADR 0020's reinstatement spec; `settlement_hash` event-only (tech lead).
- Compute units of the seed switch and the full writer set, measured with Mollusk (implementation).
- Whether SIMD-0437's further steps (2,575 → 1,322 → 696) are live; mainnet still reported 5,080 on 2026-11-30 (implementation).
- **Counsel:** D3, LGPD for amounts in public accounts, proofs and sibling sums; D6, the retention period and the salt custodian; whether salted hashes count as anonymised once the salt is deleted (LGPD art. 12, ANPD); the bridge's disclosure copy ("inclusion, not completeness") and landlord proofs.
- **D8 (accountant).** Accounting for SOL deposits (CPC 04, impairment).
- **D10 (founders, tech lead).** A per-book hash chain on top of decision 14: lets an agency check its own event list against its book, but costs 32 of the book's 202 reserved bytes and only covers the six book writers.
- **D11 (founders).** R9 for write-once never-closed records (audit #4 L-1, #174): keep at most 32 bytes reserved on `IncomeReceipt` (367 → 143 bytes), or make fee receipts closable, or one receipt per reserve and period.
- **D12 (tech lead).** Decision 14a: make `VaultState` writable in `settle_payout`, `approve_claim`, `claim_shares`, `adjust_cover` and `cancel_cover_adjustment` (recommended), or give their events a record-local sequence.
- **D13 (founders, counsel).** Decision 15d: when to add Solana Attestation Service attestations, after its audit status, rent at volume and an LGPD review are checked.
- **D14 (founders).** Decision 15c: whether a beneficiary change should wait a delay with a veto, as destinations do, despite moving no money on chain (proposed: no; watch alert instead).

Two verified pilot defects in mutav-app sit outside this ADR but block the first activation: the health and capacity gate leaves out provisions and the R$19k floor (P1), and the public reserve doc overstates what phase 1 puts on-chain (P2). They are tracked in the report.

### 14. Event sequence and checkable history (amendment, 2026-12-06)

*Added after [internal audit #4](../reviews/2026-12-internal-audit-4-scale.md) (scale, PR #175) and the transparency indexer study. Proposed with the rest of this ADR, for the same layout pass.*

**Why.** At 200,000 contracts no reader can scan every account (audit #4 A-1, S-1), so lists and history come from an indexer (planned: Helius archival history into Convex). An indexer must not be trusted. Decisions 5 and 6 make the live book and the closed history provable, but two gaps remain. First, `mutation_seq` counts guarantee changes only, so a reader that misses a fee, income, capital, refresh, approval or config transaction sees no gap. Second, the closed history can be checked only by replaying every close since genesis (audit NEW-3). This decision gives every event a place in one numbered, hashed sequence per reserve, so any copy of the history is checkable against a few bytes on chain.

**14a. A per-reserve event sequence.** `VaultState` gains `event_seq: u64`. Every event emitted for a reserve carries the value after `event_seq += 1`, in emission order. Instructions that emit a reserve event but do not write `VaultState` today (`settle_payout`, `approve_claim`, `claim_shares`, `adjust_cover`, `cancel_cover_adjustment`) take it as writable: they are rare, and every other reserve writer already holds its write lock, so this adds no new contention. Events of the protocol-wide accounts (ADR 0033 `ProtocolConfig`) carry a `config_seq: u64` kept on that account. `mutation_seq` stays, for guarantee events.

**14b. A running event hash.** `VaultState` gains `event_hash: [u8; 32]`, updated with each event:

```text
event_hash = sha256("mutav:events:v1" ‖ event_hash ‖ event_seq_le ‖ sha256(event bytes as emitted))
```

"Event bytes as emitted" is the self-CPI instruction data: tag, discriminator and body. The body never contains the hash, so there is no cycle. A third party folds the events of an archive (any RPC with full history, or Old Faithful) from the deploy slot and compares the result with `VaultState` read at a known slot. Execution is serialized on `VaultState`, so order within a slot is not ambiguous: (slot, transaction index, outer instruction, inner instruction), with `event_seq` making it explicit. Cost: two `sol_sha256` calls, estimated at 0.4–1k compute units per instruction; measured with the rest of the writer set (decision 10).

**14c. Post-state in events.** `GuaranteeState` also carries the book's totals after the change (`remaining_cover_sum`, `provisions_sum`, `guarantee_count`) and `event_seq`, so a reader checks each event against the previous one with no chain read. Post-state is folded into existing events, never a new self-CPI (each costs about 1k compute units). The 256-byte `Vec::with_capacity` in `events.rs` is a capacity hint, not a limit; `GuaranteeState` is already about 292 bytes.

**14d. Checkpoints for the closed history** (audit NEW-3). `GuaranteeFinalized` carries `closed_history_count` and `closed_history_root` after the close, so a gap in an archive can be located rather than invalidating everything after it.

**14e. Room for it.** `VaultState`'s 564 reserved bytes are fully spoken for: 436 are earmarked (its doc comment) and the remaining 128 are the R9 floor for a singleton. So `VaultState` grows by 64 bytes (`event_seq` 8, `event_hash` 32, 24 reserved), about 325,000 lamports (0.0003 SOL) per reserve. Growing now is cheaper than a realloc later.

**14f. Book counters.** Inside the book's 202 reserved bytes: `closed_count` (already earmarked), `claims_filed_count: u32` and `claims_paid_sum: u64`. No `fees_sum`: it would make `contribute_fees` a seventh book writer. No `last_mutation_seq` is needed for consistent reads: a `VaultState.event_seq` that did not move across a set of reads proves no book moved either, because every book writer also writes `VaultState` (decision 4).

**What it gives.** The indexer becomes replaceable: its tables are checked on ingest (contiguous `event_seq`, post-state that adds up), by reconciliation (`event_seq` and `event_hash` against chain, Σ books against `VaultState`) and by anyone holding an archive. The coverage figure still reads live from chain.

**Acceptance.** Added to decision 10's criteria: a property test that every instruction emitting a reserve event advances `event_seq` by exactly the number of events; a replay test that folds the emitted events of a full test run and equals `VaultState.event_hash`; compute units of the hash updates measured with Mollusk.

### 15. The document layer: a versioned leaf format, document amendments, attestations later (amendment, 2026-12-08)

*Proposed with the rest of this ADR. Julia chose options A and C on 2026-12-08.*

**Why.** `refs_root` (decision 1) commits to a guarantee's documents, but two things are missing. First, the leaf format: an agency or beneficiary can open a document only if the verifier and the platform build leaves byte for byte the same way, and nothing specifies how. Second, a document update: today only `adjust_cover` rotates `refs_root`, and it needs the anniversary window and a cover change. An addendum that keeps the cover, a corrected document, or a new beneficiary mandate after a sale has no path.

**15a. The program stays document-agnostic.** It stores one opaque 32-byte `refs_root` per guarantee and the rules for when it may change. It never reads leaves, document types or salts. The document layer is a separate, versioned specification that the client library and the platform share.

**15b. The leaf format is versioned on the product.** `Product` gains `ref_schema: u8` (from its reserved bytes) naming the leaf format its guarantees use. Version 1:

```text
leaf      = sha256("mutav:ref:v1" ‖ doc_type_u8 ‖ revision_u16_le ‖ salt_32 ‖ sha256(document bytes))
node      = sha256("mutav:ref-node:v1" ‖ min(left, right) ‖ max(left, right))   (sorted pairs)
odd level = the last node is carried up unchanged
order     = leaves sorted by (doc_type, revision); only the documents in force
salt      = 32 random bytes per leaf, generated by the platform, never derived from the document
```

`doc_type` codes for the rental product: 1 lease, 2 signed instrument, 3 cap schedule, 4 beneficiary mandate; a product lists its required types in its rules. One Rust and one TypeScript implementation with golden vectors, as for `state_hash`. A new format is a new `ref_schema` value carried by a new product version; guarantees keep the schema of the product version they were registered under. Version 1 is frozen before the first mainnet registration, because the first committed root fixes it.

**15c. Document amendments.** A new operator instruction `amend_refs(agency_key, agency_seq, expected_refs_root, new_refs_root, reason)`:

- refused unless the guarantee is not `CLOSED` and `refs_root == expected_refs_root` (the staleness guard decision 1 planned, so two amendments cannot race);
- refused while a cover adjustment is pending (`AdjustmentPending`): `finalize_cover_adjustment` writes the root it proposed, so an amendment in between would be silently overwritten; amend before proposing or after finalize or cancel;
- moves no money and changes no cover; covers change only through `adjust_cover`;
- emits `RefsAmended { reserve, event_seq, agency_key, agency_seq, old_refs_root, new_refs_root, reason }` and `GuaranteeState`; `reason` codes: 1 addendum, 2 correction, 3 beneficiary change, 4 other;
- no delay or veto: the program pays the payments account, never the beneficiary, so a new mandate does not move money on chain. The governance watch alerts on a rate of beneficiary changes per agency.

The tree holds only the documents in force: a revision replaces its leaf. Earlier versions stay provable from the events (`old_refs_root`) and the salts the parties keep.

**15d. Attestations later (option C).** Once the program is audited, a second, optional layer can publish document attestations through the Solana Attestation Service: one schema per `doc_type`, issued by MUTAV (and optionally co-signed by the agency), each attestation carrying only the leaf hash and the guarantee's `(reserve, agency_key, agency_seq)`. It adds interoperability (wallets and other programs can read a standard attestation) without changing `refs_root`, which stays the source of truth. No CPI from MUTAV's program into the attestation program; attestations are issued off the money path. To decide before starting: the service's current audit status, rent per attestation at the guarantee volume, and LGPD review of what an attestation reveals.

**15e. The contract-signature attestation (first schema, defined now).** The signature of the contracts is the event the business rests on. Today only MUTAV's operator says it happened, by registering. This schema lets the party that witnessed the signing vouch for it on chain, without personal data.

- **Schema:** `mutav.contract-signature.v1`. One attestation per signed revision of a document (in the rental product: the signed instrument, `doc_type` 2; the lease and the mandate may get their own).
- **Data:**

| Field | Type | Meaning |
|---|---|---|
| `ref_leaf` | `[u8; 32]` | The decision 15b leaf of the signed document. Salted, so it reveals nothing without the salt |
| `reserve` | `Pubkey` | The reserve of the guarantee |
| `agency_key` | `[u8; 16]` | The agency's opaque key (decision 2) |
| `agency_seq` | `u32` | The guarantee's per-agency seq, pinned in the platform's outbox before signing, so the attestation can precede registration |
| `doc_type` | `u8` | Decision 15b code |
| `revision` | `u16` | The document revision signed |
| `signer_roles` | `u8` | Bitmask of the roles that signed: 1 tenant, 2 beneficiary, 4 agency, 8 guarantor (MUTAV). Roles only, never names or tax ids |
| `signed_at` | `i64` | Unix time of the last required signature |
| `method` | `u8` | 1 qualified (ICP-Brasil), 2 advanced, 3 simple, as Lei 14.063 classes them |
| `envelope_commitment` | `[u8; 32]` | `sha256("mutav:envelope:v1" ‖ salt ‖ sha256(e-signature evidence file))`, with its own random salt: commits to the provider's audit trail, which holds names |

- **Issuer:** the e-signature provider if it can hold an issuer key, otherwise MUTAV's platform after verifying the signed envelope; the issuer set is a short public list. The attestation adds a public, checkable record that a legally signed document with this leaf exists and belongs to this guarantee. The legal validity of the signature comes from the e-signature itself, not from the attestation.
- **Lifecycle:** no expiry: it records a past fact. Revoked only if the signature is annulled or found fraudulent, never because the guarantee closed or a later revision was signed. An amendment (15c) that changes the signed document gets a new attestation for the new revision; the old one stays valid as history.
- **Use by the program (later, D13).** After the audit, `register_guarantee` may require a valid signature attestation: an account owned by the attestation program, of this schema, from an allowed issuer, whose `(reserve, agency_key, agency_seq)` match and whose `ref_leaf` opens into `refs_root` with a proof passed in the arguments. Read only, no CPI. It would make "signed before active" a rule the program enforces. Until then, attestations are issued off the money path and checked by the client verifier and the watch.
- **Checks before building:** the attestation program's audit status and account cost at about 4,000 signatures a month; whether the chosen e-signature provider can issue directly; counsel review that roles, dates and salted commitments disclose no personal data (LGPD).

**Acceptance.** Golden vectors for leaves and roots (Rust and TypeScript agree) and for the 15e attestation data encoding; `amend_refs` tests: stale root refused, closed guarantee refused, non-operator refused, event and `GuaranteeState` emitted, `event_seq` advanced; the client verifier opens a document against `refs_root` with a Merkle proof.

## Alternatives considered

The founders' rubric weighted coverage 35 ((a) 8, (b) 12, (c) 15), generality 8, leanness 7, pilot fit 10, audit risk 15, time to audit 8, cost 5, operations 8, upgrade 2, history 2. Scores are judgments; only the arithmetic is computed.

| Design | Total /100 | Notes |
|---|---|---|
| **B + `AgencyBook` (this ADR)** | **85.7** | (c) 5: complete on any RPC; audit 3.5 after the spike |
| Lean + tombstone (the earlier draft) | 83.2 | Runner-up |
| Lean + book | 81.8 | The book is roughly neutral for Lean |
| B without the book | 80.6 | (c) only through MUTAV's list or an indexer |
| F: off-chain registry + on-chain merkle-sum root | 68.0 | Fails gate G1 as the phase-3 registry; recommended as the phase-1 bridge |
| E: slab allocator (224-byte slots) | 64.0 | |
| C: compressed registry, lazy claim accounts | 57.6 | |

- **Lean + tombstone (the earlier draft of this ADR, the runner-up).** A 512-byte record shrunk by realloc to a 48-byte tombstone that keeps the lease-id address taken. Keeps on-chain lease-id uniqueness and scores higher on generality, audit (4), upgrade and history. Not chosen: its (c) is 4, because a truncated `getProgramAccounts` result cannot be detected without an on-chain per-agency count; the tombstone sinks R$0.35 per guarantee, **≈R$65k by year 10** and growing ≈R$13k a year; it adds a realloc-down path and a second discriminator; and no surveyed program keeps tombstones. **D1** is exactly whether on-chain lease-id uniqueness is worth that.
- **C: compressed registry.** Cheapest (≈R$4.3k at year 10) but puts an indexer on the claim path, where claims carry legal deadlines, and needs a custom sum tree; no mutable compressed liability exists anywhere. Kept as the scale fallback above ~50k active if the rent cut has not landed (decision 11).
- **E: slab allocator.** ≈R$77k at year 10, but an allocator bug aliases a whole reserve (Crema- and Cashio-class binding failures), four legs force ≥ 224-byte slots, and every slab precedent holds evictable orders, not liabilities. Kept as a fallback that preserves on-chain reads.
- **F: off-chain registry with an on-chain merkle-sum root.** Nearly free, but liabilities are operator-declared and per-lease cover cannot be enforced when a claim is paid, so it fails G1 as the registry. It is the phase-1 bridge.
- **Keep the current layout or ADR 0035's sizes and never close.** ~R$359k or ~R$620k by year 10, sunk, growing with every guarantee ever signed; rental field names in the current one.
- **B plus a periodic sum-tree root over live records.** Adds nothing to (b): in an on-chain design the program is the sum tree.
- **A 32-byte `agency_key`.** Collision odds fall from 1.5 × 10⁻²⁷ at a million agencies to ≈10⁻⁶⁵, which changes nothing in practice; it costs 16 bytes in every writer's arguments, event, bridge leaf and child seed (decision 2).
- **A checked subtraction in `pay_claim`, backed by the equality argument (F-T2-3 option b).** Rejected: a future writer bug would refuse a claim payment (decision 4).
- **Store `agency_key` in the record (224 bytes).** Buys a `memcmp` filter the book makes unnecessary; +R$0.06 per guarantee.
- **Close or refund the book on off-boarding.** Rejected: a re-opened book restarts at seq 0 and re-opens used addresses.
- **Create the book with `init_if_needed` in `register_guarantee`.** Rejected: ADR 0019 removed it from this program.
- **Pending adjustment as a hash in the guarantee.** Saves the transient account but makes finalize take arguments, adds a `PendingMismatch` error and makes the crank fetch the proposal from events; for an account that lives ≤ 30 days, the values are cheaper to keep.
- **Refund to the caller, or pay a crank bounty.** Rejected: monetises and redirects the crank. No benchmarked protocol pays a bounty.
- **20-byte hashes, `u32` amounts, packing `status` with `close_reason`, deriving `open_claims`.** Rejected: weaker binding against an operator who picks the document, a 4,294 BRS ceiling, and fragile invariants for a byte or two.

**Sensitivity.** The lead is 2.5 points (12.5 weighted). One score change flips it: B + Book's audit falling to 2.5 (82.7), Lean's audit rising to 5 (Lean 86.2), or Lean's (c) rising to 5 (86.2, which means accepting that a truncated `getProgramAccounts` result cannot be detected). One 5-point weight move flips it: from cost to generality (84.7 against 85.2), upgrade or history; from cost to audit ties them. These do not: B + Book's audit at 3 (84.2) or pilot at 3 (83.7), leanness or cost one point down (84.3, 84.7), 5 points moved from (c) or leanness to generality. The lead rests on cost (the sunk tombstones) and on (c).

## Consequences

- **Positive.** Each agency can prove its list of guarantees complete, with the right totals, on any free RPC and without trusting the operator: the founders' check (c). The record is generic: a second guarantee type is a product version, not new fields. Locked rent at year 10 falls from ~R$359k (current layout) to ~R$98k, all of it a refundable float (~R$13.5k at 696). No tombstone type, no realloc path: every close is a plain Anchor `close`. The dense per-agency index makes the registry's history provably complete against `guarantees_created` and `closed_history_root`.
- **Negative.** On-chain lease-id uniqueness is gone; the platform keeps the id map unique and the agency's count catches duplicates. Two new account types (`AgencyBook`, `PendingAdjustment`), an operator-only opener, three permissionless reclaim instructions, one event-only operator instruction, a new config destination, and a book write in six instruction contexts, one of them permissionless, all in the audit scope. The Σ invariant is enforced by construction and property test, not at runtime; a missed writer drifts until the watcher's Σ check or an `AgencyBookDrift` alarm reports it, and a book that clamps in `pay_claim` stays wrong until a program upgrade. About +4.2–4.4k compute units per writer. Registration is serialised per agency. History of closed records lives only in events and archives. Every decoder and every seed changes in the same breaking release as ADR 0033 and ADR 0035. Moving a portfolio between agencies needs close and re-register. The book's R$0.76 per agency is sunk.
- **Neutral.** No change to NAV, coverage or free capital, the gates or the caps. The coverage gate still never blocks a claim payment, and nothing in the claim path reads an event, a proof or an indexer.
- **Data minimization (ADR 0019).** The id, `agency_id` and `reserve_config` leave the account; the agency key is a 16-byte domain-separated hash of the opaque agency id, never of a tax id or name; all commitments are salted or keyed; no personal data in accounts or events. A book exposes an opaque agency's totals, the same exposure as today's `agency_id`.

## References

- Research reports: *Guarantee registry design options* (kept in the founders' private docs) and [Guarantee account space](../research/guarantee-account-space.md) (2026-11-30). Outside this repo (founders' workspace): the registry report's notes (B layout and cost, agency coverage, pilot and option value, gap reviews rounds 1 and 2, the `AgencyBook` spike); *Onchain data cost benchmarks*, *Protocol rent and book growth* (2026-11-30).
- Spec §3.1, §3.2, §3.5, §3.5.1, §3.6, §3.13, §4, §5.2–5.4, §14.2, §14.7.
- ADRs 0012, 0019, 0020, 0021, 0031; 0032 — The yearly rent adjustment raises a guarantee's cover (#129); 0033 — Segmented reserves (#126); 0034 — Role split hardening (#127); 0035 — Products: guarantee types on-chain (#130).
- Code (#129 worktree): `programs/mutav/src/state/guarantee.rs`, `state/claim.rs`, `instructions/operator/{register_guarantee,adjust_cover,close_guarantee,pay_claim}.rs`, `events.rs`. mutav-app: `convex/guarantees/pricing.ts` (activation fee default).
- Precedents: Squads v4 (`vault_transaction_create.rs`, `transaction_accounts_close.rs`, `rent_collector`), OpenBook v2 (`create_open_orders_account.rs`), Drift v2 (`user.rs`, `UserStats`), SPL Account Compression, Jito tip distribution, exchange proof of liabilities (ePrint 2018/1139, 2022/043).
- SIMD-0437 (incremental rent reduction), SIMD-0438 (rent increase safeguard); Solana RPC `getMultipleAccounts`; provider `getProgramAccounts` limits (Helius, QuickNode, Alchemy, Triton); EDPB Guidelines 02/2025 on blockchain, v2.0.
