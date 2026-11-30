# 0036 — Lean generic guarantee record and lifecycle

- **Status:** Proposed (2026-11-30), draft for founder review. Deciders: the founders. Acceptance gate: accepted, or replaced, **before the external audit** and before the mainnet `initialize`, in the same layout pass as ADR 0033 and ADR 0035, because per-lease accounts cannot be migrated after mainnet. Would amend ADR 0012 (its rental lifecycle fields become generic, and its document hashes become leaves of one commitment), ADR 0019 (on-chain data minimization: history moves to events), ADR 0020 (closing becomes followed by a one-way reclaim after the reinstatement window), 0032 — The yearly rent adjustment raises a guarantee's cover (Proposed, #129; its pending fields become a commitment), 0033 — Segmented reserves (Proposed, #126; its layout reset uses this ADR's sizes) and 0035 — Products: guarantee types on-chain (Proposed, #130; **this ADR supersedes its decision 4 sizes, the `Leg` struct of 4a, the byte budget of 4b, rule R9 as written in 4c and the rent paragraph of 4e**; ADR 0035 keeps the product model, the claim vocabulary, the four-leg array, the `extensions` bitmask and the reserved `"extension"` seed). Builds on ADR 0031 (authority vocabulary) and 0034 — Role split hardening (Proposed, #127; destination delay, tighten-only set).
- **Spec:** this ADR does not change [`spec.md`](../spec.md). When accepted, the implementing PR updates spec §3.1 (config fields), §3.2 (`VaultState`), §3.5 and §3.5.1 (`Guarantee`, the tombstone, the lifecycle; "never closed, TBD" is resolved), §3.6 (`ClaimFiling`), §4 (invariants), §5.2 to §5.4 (instructions), §8 (bounds), §9 and §10 (events, errors) and §14.2 (sizes, rule R9, the rent rate, the tombstone's exception to R4) together with the code.

## Context

Founder direction (2026-11-30): *"My current concern is the protocol: it needs to be leaner and generalized for other types of guarantee."* The mutav-app platform will be refactored to match later, so this ADR does not design around today's app; it lists what the platform must provide (decision 7).

Three things drive the decision.

**The record still speaks rental.** ADR 0035 makes the product the place where a guarantee type's rules live, but the per-lease account it sizes keeps ADR 0012's rental fields: `exoneration_effective_ts`, `keys_returned_ts`, `contract_cap_hash`, `landlord_mandate_hash`, and on the filing `pix_e2e_hash` and `quitacao_hash`. A commercial lease, a utility deposit or a supplier guarantee would carry fields named after a residential lease.

**The record stores more than its rules read.** A field audit of the #129 worktree (`feat+adjust-cover`, HEAD `b181bbb`) grepped every instruction for reads of every field. Several fields are write-only and already carried by events (`GuaranteeRegistered`, `GuaranteeClosed`, `ClaimPaid`, `PayoutSettled`, `CoverAdjusted*`). `ClaimFiling.paid_amount` always equals `provision`, because `pay_claim` pays exactly the provision (`pay_claim.rs:105-108`, ADR 0021). The pending adjustment of ADR 0032 stores the proposed covers and a second refs hash that `CoverAdjustmentProposed` already publishes.

**Nothing is ever closed, and that is where the cost is.** `guarantee.rs` says "It is never closed" and spec §3.5 leaves closing for rent TBD. ADR 0035 sizes `Guarantee` at 768 bytes and `ClaimFiling` at 512 under R9, a padding rule written for "a per-lease account that is never closed". At the mainnet rate measured on 2026-11-30 (**5,080 lamports per byte**, SIMD-0437 step 2; rent is `(128 + data bytes) × rate`; SOL = US$70.68 = R$390.29), a 768-byte guarantee locks R$1.78. The cost study's book (100k active guarantees by about year 5, each lease replaced every 30 months, a 12-month claims tail, 0.05 filings per guarantee-year) creates **324,024 guarantees by year 10**. Kept forever at ADR 0035's sizes they lock **~R$620k**. The number grows with history, not with the active book. Every production protocol benchmarked keeps per-record accounts only while they gate money: OnRe runs about US$250M on 28 program accounts by closing each redemption request on settlement; Squads v4 lets anyone close an executed transaction account and refunds a `rent_collector` fixed on the multisig, never the caller.

Cost is not existential (R$1.78 is 1.2% of the R$150 activation fee), so the case is capital efficiency and a clean audited design. The window matters more than the money: the layout pass of ADR 0033 and ADR 0035 is the last moment a per-lease layout can change for free.

The research behind this ADR is the founders' report *Onchain data cost benchmarks* (2026-11-30) and its notes (field audit, roles and platform), the report *Guarantee account space* (2026-11-30), and the cost study *Protocol rent and book growth* (2026-11-30), all kept outside this repo.

## Proposed decision

The principle: **live account state holds only what a rule reads while money can still move. History goes to `emit_cpi!` events. Documents go behind one salted commitment. A finished guarantee shrinks to a tombstone that keeps its id taken.**

### 1. A generic record

No field of `Guarantee` or `ClaimFiling` names a rental concept. What a leg covers, which claim categories it takes, what ends liability and how long the tail runs are the **product's** (ADR 0035). The rental product v1 maps its contract facts onto the generic fields.

**Liability end.** ADR 0012's two timestamps become one end and a reason:

- `liability_end_ts: u32`: when the guarantor's liability for new debts ends. `0` = not set.
- `end_reason: u8`: the product-defined code of the event that set it. `0` = none.
- `flags: u8` bit 0 `RETURNED`: the guaranteed asset is back with the beneficiary. Set by any end reason the product marks as a return; never cleared. Read by `RULE_REQUIRES_RETURN` (ADR 0035), which today reads `keys_returned_ts != 0`.
- `claims_tail_until_ts: u32`: last moment a claim may be filed, `liability_end_ts + product.claims_tail_secs`, fixed when the end is recorded.

`notify_exoneration` and `record_keys_returned` become one operator instruction, **`record_liability_end(reason, ts)`**. The product carries `end_reason_rules: [u8; 8]` (indexed by reason 1 to 7, carved from `Product._reserved` in the same pass): bit 0 `END_RETURNS_ASSET` sets `RETURNED`; bit 1 `END_BY_GUARANTOR_NOTICE` makes the effective end `now + product.guarantor_notice_secs` (the argument `ts` is ignored) and moves the guarantee to `ENDING`; any other used reason takes `ts ≤ now` and moves it to `ENDED`. A reason with no bits and not marked used is refused (`InvalidParameter`). The ADR 0012 rules carry over generically: a later end moves `liability_end_ts` only earlier, the tail is recomputed from it, a running tail is never shortened by a product or config change, and filed claims always stay payable.

The rental product v1 maps: reason 1 = keys returned or unit repossessed (LI 39), bits `END_RETURNS_ASSET`; reason 2 = guarantor's exoneration notice (LI 40 X), bit `END_BY_GUARANTOR_NOTICE`, with `guarantor_notice_secs` = 120 days. ADR 0035's `exoneration_notice_secs` is renamed `guarantor_notice_secs`.

**Statuses.** ADR 0012's codes keep their values with generic names: `ACTIVE = 0`, `CLOSED = 1`, `ENDING = 2` (was `EXONERATING`: an end is scheduled in the future), `ENDED = 3` (was `LEASE_ENDED`: liability has ended), `EXHAUSTED = 4`.

**Legs.** `legs: [Leg; 4]` with `Leg { cover: u64, paid: u64, provision: u64 }`, **24 bytes** (ADR 0035 had 32 with `pending_cover`). Meaning and claim categories come from `Product.legs[i]`. Amounts stay `u64`: a `u32` tops out at 4,294 BRS with 6 decimals.

**Documents.** One salted Merkle root, `refs_root`, replaces `refs_hash` and the planned `contract_cap_hash` and `landlord_mandate_hash`. Its leaves are domain-separated, salted commitments to each document the product lists (for the rental product: the lease, the signed instrument, the cap schedule, the beneficiary's mandate). Opening one document takes a Merkle proof. A rotation (an amendment, a cover adjustment) writes a new root and emits the old one. The root stays 32 bytes: the operator chooses the document, so collision resistance matters, and a 20-byte hash gives only 80-bit collision security.

**Settlement.** One `settlement_hash` on the filing replaces `pix_e2e_hash` and the planned `landlord_mandate_hash` and `quitacao_hash` of the filing: a keyed commitment to the payment's evidence (the transfer's end-to-end id, the mandate in force, the beneficiary's receipt). Rental names stay off-chain as the product's labels.

**Every current and planned field, with its generic name:**

| Account | Field today or planned (ADR 0012, 0032, 0035) | Generic name and place | Why |
|---|---|---|---|
| `Guarantee` | `default_cover`, `exit_cover`, `default_paid`, `exit_paid`, `provision_default`, `provision_exit` | `legs[0..2].{cover, paid, provision}` | Product defines leg meaning (ADR 0035) |
| `Guarantee` | `pending_default_cover`, `pending_exit_cover`, `pending_refs_hash` (ADR 0035: `Leg.pending_cover`) | `pending_hash` (decision 2) | Commitment; values in the event and the finalize arguments |
| `Guarantee` | `pending_at: i64` | `pending_at: u32` | Read by finalize and cancel |
| `Guarantee` | `refs_hash`, planned `contract_cap_hash`, `landlord_mandate_hash` | `refs_root` (leaves off-chain) | One commitment; the two planned hashes duplicated its scope |
| `Guarantee` | planned `exoneration_effective_ts`, `keys_returned_ts` | `liability_end_ts: u32`, `end_reason: u8`, `flags.RETURNED` | Only one end is live at a time; the reason says which |
| `Guarantee` | planned `claims_tail_until_ts: i64` | `claims_tail_until_ts: u32` | Read by `file_claim` |
| `Guarantee` | status `EXONERATING`, `LEASE_ENDED` | `ENDING`, `ENDED` (same codes) | Generic |
| `Guarantee` | `registered_at: i64` | event only (`GuaranteeRegistered.ts`) | No rule reads it |
| `Guarantee` | `closed_at: i64` | `closed_at: u32` | Read by reinstatement and reclaim (decision 4) |
| `Guarantee` | `close_reason` | `close_reason` (`RELEASED`, `VOID`) | Already generic |
| `Guarantee` | `cover_adjusted_at`, `cover_anniversary_at` (ADR 0032) | same names, `u32` | Read by `adjust_cover`; the timing comes from the product |
| `Guarantee` | planned `amend_guarantee` count and last hash | `amend_count: u16`; the last hash is `refs_root` | The hash was a duplicate |
| `ClaimFiling` | `paid_amount` | **dropped** | Always equals `provision` |
| `ClaimFiling` | `paid_at`, `payments_account`, `settled_at` | events only (`ClaimPaid`, `PayoutSettled`) | No rule reads them |
| `ClaimFiling` | `pix_e2e_hash`, planned `landlord_mandate_hash`, `quitacao_hash` | `settlement_hash` | One keyed commitment |
| `ClaimFiling` | planned `request_complete_ts` | event only | Disclosure of the payment term; no rule reads it |
| `ClaimFiling` | planned `debt_calc_hash` | event only (`ClaimFiled`, and the amendment event) | Checked non-zero as an argument at filing; nothing reads it after. Nexus Mutual keeps its proof-of-loss hash in an event the same way |
| `ClaimFiling` | `filed_at: i64`, planned `accrued_until_ts: i64` | `u32` each | `accrued_until_ts ≤ liability_end_ts` is checked at filing |
| `ClaimFiling` | planned `category`, `flags` | same names | Generic codes (ADR 0035) |
| `Product` (ADR 0035) | `exoneration_notice_secs` | `guarantor_notice_secs` | Generic |
| `Product` (ADR 0035) | `RULE_REQUIRES_RETURN` reads `keys_returned_ts` | reads `Guarantee.flags.RETURNED` | Generic |

### 2. What stays in live state

**Live** (a rule reads it while money can still move): the legs; `open_claims`; `status`, `close_reason`, `end_reason`, `flags`; `liability_end_ts`, `claims_tail_until_ts`, `closed_at`, `cover_anniversary_at`, `cover_adjusted_at`, `pending_at`; `pending_hash`; `refs_root`; `product_id`, `product_version`, `risk_band`, `extensions`, `amend_count`; `id` and `agency_id`; `reserve_config`.

- **`u32` times** are safe through 2106. Every write is a checked `u32::try_from(now)`; the program's clock never needs `i64` for these.
- **`agency_id`** is read by no rule today. It stays for per-agency transparency (a `memcmp` filter) and because a per-agency limit would need it back.
- **`reserve_config`** is already bound by the seeds `["guarantee", reserve_config, id]`. It stays for ADR 0033's `has_one` defence in depth and indexing.
- **`risk_band`** is checked once, at registration; one byte is not worth an event-only exception.

**The pending adjustment as a commitment (ADR 0032).** `adjust_cover(covers: [u64; 4], new_refs_root)` checks the proposal exactly as today, then stores

```text
pending_hash = sha256("mutav:pending-adjustment:v1" ‖ guarantee pubkey ‖ pending_at ‖ covers[0..4] LE ‖ new_refs_root)
pending_at   = now
```

and emits `CoverAdjustmentProposed` with the values. `finalize_cover_adjustment(covers, new_refs_root)` recomputes the hash from its arguments and refuses a mismatch (`PendingMismatch`, a new error), then applies the covers and rotates `refs_root`, emitting `CoverAdjusted` with `old_refs_root`. `cancel` and `close_guarantee` clear both fields, as #129 clears the four it has today. The guarantee key and `pending_at` in the preimage stop a proposal being replayed on another guarantee or after a cancel. The platform keeps the proposed values to pass at finalize (decision 7); anyone can also read them from the event.

**Events only:** `registered_at`, `paid_at`, `settled_at`, `payments_account`, `request_complete_ts`, `debt_calc_hash`, `old_refs_root`, and every per-step amount. **Dropped as duplicates:** `ClaimFiling.paid_amount` (equals `provision`) and any field that only repeats a seed: the tombstone keeps no `id`, because its address is the id. `ClaimFiling.notice_ref_hash` and `guarantee` stay while the filing lives: they make it self-describing and are the indexers' `memcmp` keys.

**Events must be complete.** Because history leaves the accounts, every event must carry what the account no longer does. The implementing PR adds `from_status` to `GuaranteeClosed` (ADR 0012 already planned it), `liability_end_ts`, `end_reason` and `claims_tail_until_ts` to the liability-end event, and the full final state to the close events of decision 4.

### 3. Lean sizes

**`Guarantee`: 512 bytes** (the report's Lean-A at a third of headroom). Offsets include the 8-byte discriminator.

| Offset | Field | Type | Bytes |
|---|---|---|---|
| 0 | discriminator | | 8 |
| 8 | `version`, `bump` | `u8`, `u8` | 2 |
| 10 | `status`, `close_reason`, `end_reason`, `flags`, `risk_band` | `u8` × 5 | 5 |
| 15 | `open_claims`, `product_id`, `product_version`, `extensions`, `amend_count` | `u16` × 5 | 10 |
| 25 | `id` | `[u8; 32]` | 32 |
| 57 | `agency_id` | `[u8; 32]` | 32 |
| 89 | `reserve_config` | `Pubkey` | 32 |
| 121 | `refs_root` | `[u8; 32]` | 32 |
| 153 | `pending_hash` | `[u8; 32]` | 32 |
| 185 | `legs` | `[Leg; 4]`, 24 each | 96 |
| 281 | `liability_end_ts`, `claims_tail_until_ts`, `closed_at`, `cover_anniversary_at`, `cover_adjusted_at`, `pending_at` | `u32` × 6 | 24 |
| 305 | `_reserved` | `[u8; 207]` | 207 |
| | **Total** | | **512** |

305 bytes are live; 207 (40%) are free. After the one carve named today, a 32-byte per-guarantee index allowance, **175 bytes (34%) stay free**. ADR 0012's lifecycle and the amendment count are named fields here, not carves.

**`ClaimFiling`: 224 bytes**, closable.

| Offset | Field | Type | Bytes |
|---|---|---|---|
| 0 | discriminator | | 8 |
| 8 | `version`, `bump` | `u8`, `u8` | 2 |
| 10 | `leg`, `category`, `status`, `flags` | `u8` × 4 | 4 |
| 14 | `revision` | `u16` | 2 |
| 16 | `provision` | `u64` | 8 |
| 24 | `approved_amount` | `u64` | 8 |
| 32 | `filed_at`, `accrued_until_ts` | `u32` × 2 | 8 |
| 40 | `guarantee` | `Pubkey` | 32 |
| 72 | `notice_ref_hash` | `[u8; 32]` | 32 |
| 104 | `settlement_hash` | `[u8; 32]` | 32 |
| 136 | `_reserved` | `[u8; 88]` | 88 |
| | **Total** | | **224** |

136 bytes live, 88 (39%) free. `approved_amount` stays a `u64` because ADR 0021's approval check is audited; replacing it with a `flags` bit `APPROVED` (bound by `revision`, as today) would free 8 more bytes and is left to the founders.

**`GuaranteeTombstone`: 48 bytes** (decision 4).

| Offset | Field | Type | Bytes |
|---|---|---|---|
| 0 | discriminator (its own) | | 8 |
| 8 | `version`, `bump` | `u8`, `u8` | 2 |
| 10 | `status` (the final status, `CLOSED`), `close_reason` | `u8` × 2 | 2 |
| 12 | `closed_at` | `u32` | 4 |
| 16 | `final_state_hash` | `[u8; 32]` | 32 |
| | **Total** | | **48** |

The tombstone has no `_reserved`: it is final and never carved, an explicit exception to R4. `version` still lets a migration recognise it.

**Rule R9, as this ADR amends it** (replacing ADR 0035 decision 4c):

> **R9. Padding floor.** A per-record account that is **never shrunk or closed** keeps at least 256 bytes **and** at least one third of its size in `_reserved` after every carve planned by an Accepted or Proposed ADR. A per-record account that is **closed or shrunk to a tombstone** at the end of its life (`Guarantee`, `ClaimFiling`) keeps at least one third. A singleton keeps at least 128 bytes (it can be reallocated). A final account (`GuaranteeTombstone`) has none. A design that breaks the floor needs an ADR that either moves data to an extension account or accepts the shortfall.

The 256-byte floor was what set ADR 0035's sizes, not the fields. An account that lives about 42 months (lease plus tail) and is then shrunk does not need the floor a forever-account needs. `IncomeReceipt` and the other never-shrunk accounts keep it. `padding_holds_every_planned_carve` asserts the rule per class; `sizes_are_pinned` pins `GUARANTEE_SIZE == 512`, `CLAIM_FILING_SIZE == 224`, `GUARANTEE_TOMBSTONE_SIZE == 48`, and the layout tests pin `size_of::<Leg>() == 24` and every offset above.

**Rent at 5,080 lamports per byte:**

| Account | Bytes | Lamports | R$ | US$ |
|---|---|---|---|---|
| `Guarantee`, ADR 0035 | 768 | 4,551,680 | 1.78 | 0.32 |
| **`Guarantee`, this ADR** | **512** | **3,251,200** | **1.27** | 0.23 |
| `ClaimFiling`, ADR 0035 | 512 | 3,251,200 | 1.27 | 0.23 |
| **`ClaimFiling`, this ADR** | **224** | **1,788,160** | **0.70** | 0.13 |
| **`GuaranteeTombstone`** | **48** | **894,080** | **0.35** | 0.06 |

Shrinking a 512-byte guarantee to its tombstone refunds 2,357,120 lamports (R$0.92); closing a filing refunds all of its R$0.70.

### 4. Lifecycle: close, tombstone, events

```text
ACTIVE ── record_liability_end ──▶ ENDING | ENDED ── tail runs out, close_guarantee(RELEASED) ──▶ CLOSED
ACTIVE ── close_guarantee(VOID) ──▶ CLOSED          EXHAUSTED ── close_guarantee(RELEASED) ──▶ CLOSED
CLOSED ── reinstate_guarantee, while now − closed_at ≤ max_reinstate_age ──▶ previous status
CLOSED ── tombstone_guarantee (anyone), once now − closed_at > close_delay_secs ──▶ GuaranteeTombstone (one-way)
```

**Tombstone (`tombstone_guarantee`, permissionless).** Anyone may shrink a guarantee when every condition below holds on-chain. The caller earns nothing.

- `status == CLOSED` (so `open_claims == 0` and the tail, when there was one, has run out: `close_guarantee` already requires both);
- `pending_at == 0`;
- `now − closed_at > close_delay_secs`, with `close_delay_secs ≥ max_reinstate_age`, so no guarantee that can still be reinstated is ever shrunk;
- reclaim is enabled: `close_delay_secs != 0` (zero is off, R3) and the reclaim bit of `disabled_ops` is clear.

The instruction computes `final_state_hash = sha256("mutav:guarantee-final:v1" ‖ guarantee pubkey ‖ the account's full data)`, emits **`GuaranteeTombstoned`** with the whole decoded final state and the hash, folds the hash into the history root (below), writes the tombstone's discriminator and fields, reallocates the account down to 48 bytes and moves the excess lamports to `rent_collector`. It is **one-way**: no instruction reads a tombstone as a `Guarantee` (the discriminator differs), so it can never be reinstated, filed against or adjusted. The PDA stays occupied, so `register_guarantee` with the same id still fails at account creation and a retried or malicious registration cannot recreate a finished guarantee.

**Claim filings (`close_claim_filing`, permissionless).** Anyone may close a filing, refunding all of its rent to `rent_collector`, when its guarantee (passed and checked by the filing's seeds) is either a tombstone, or a `Guarantee` with `status == CLOSED` and `now − closed_at > close_delay_secs`, and:

- the filing is `SETTLED` (or `WITHDRAWN`, once that status ships); or
- the filing is `PAID` and `now − closed_at > close_delay_secs + settle_grace_secs`. A settlement that arrives later is recorded by the event-only operator instruction `record_late_settlement(guarantee_id, notice_ref_hash, settlement_hash)`, which requires the filing PDA to be empty and the guarantee closed or tombstoned, and emits `PayoutSettled` with a `late` marker. It moves no money and writes no state.
- A `FILED` filing is never closable (a closed guarantee has none).

This is safe against notice replay because the guarantee's PDA outlives its filings: `file_claim` needs a live `Guarantee` in a filing status, which neither a closed one past its reinstatement window nor a tombstone is. Settle-grace is measured from `closed_at`, so `paid_at` stays event-only. The filing emits **`ClaimFilingClosed`** with its final state and `final_state_hash`.

**History root.** `VaultState` (per reserve under ADR 0033, at `["state", reserve_config]`) gains `closed_history_root: [u8; 32]` and `closed_history_count: u64`, carved from its padding (40 of 108 spare bytes). Every tombstone and every filing close does

```text
closed_history_root = sha256("mutav:closed-history:v1" ‖ closed_history_root ‖ account pubkey ‖ final_state_hash)
closed_history_count += 1
```

so anyone holding an archive of the close events can prove it is complete and unaltered against two on-chain values. Coverage and solvency never need an archived record: `close_guarantee` already releases the guarantee's remaining cover from `remaining_cover_total`, and paid totals stay in `VaultState`.

**Gate on enabling reclaim.** Reclaim ships **off** (`close_delay_secs = 0`). The protocol admin may set a non-zero delay only after a property test passes that **replays the events and rebuilds every per-record account's state** (each `Guarantee` and `ClaimFiling` field, and the history root), and after the platform's event indexer and reader switch of decision 7 are live. The deployment record names the test run.

### 5. Rent: who pays, who gets it back

- **Funding.** A dedicated **rent-payer wallet** signs as `payer` on `register_guarantee` and `file_claim` (the program already takes `payer` as a signer separate from `operator`, `register_guarantee.rs:46-61`). It is a hot wallet funded by the platform treasury and holds only SOL. The program refuses `payer == operator` (`InvalidParameter`), so the SOL float never sits on the claims key. The cost is absorbed in the activation fee, not billed as a line.
- **Refunds.** Every lamport released by `tombstone_guarantee`, `close_claim_filing` and `withdraw_excess_rent` goes to **`rent_collector`**, a cold MUTAV treasury address stored on the config (`ProtocolConfig` under ADR 0033; `VaultConfig` until then). Only the protocol admin changes it, as a new destination kind behind ADR 0034's destination delay and veto. Zero means unset, and every reclaim instruction refuses while it is unset. **The caller gets nothing** (the Squads v4 model), so a crank can be neither monetised nor redirected. A config-level collector costs no bytes per record; a per-record `rent_payer` (32 bytes) would be needed only if a separately owned operator company funded its own rent, and is not built.
- **Excess rent.** A permissionless **`withdraw_excess_rent(account)`** moves any lamports above `Rent::minimum_balance(data_len)` from a program-owned `Guarantee`, `GuaranteeTombstone`, `ClaimFiling`, `IncomeReceipt` or singleton to `rent_collector`, identified by discriminator and owner. A program-owned PDA can release lamports only through its own program's instruction, so without this the excess of every account created at today's rate stays locked if the rate falls (SIMD-0437 steps 3 to 5: 2,575 → 1,322 → 696). At 696 a 512-byte guarantee needs 445,440 lamports, so each one created today could return **2,805,760 lamports (R$1.10)**.
- **Figures** for the cost study's 100k-active book at year 10 (324,024 guarantees ever created):

| Scenario | At 5,080 | At 696 |
|---|---|---|
| ADR 0035 sizes (768 + 512), never closed | **~R$620k** (≈1,588 SOL) | ~R$85k |
| This ADR: 512-byte guarantee, 224-byte closable filing, 48-byte tombstone | **~R$247k** | **~R$34k** |

About R$66k of the R$247k is the ~187k tombstones: the price of keeping every old id taken on-chain. The reclaim delay adds a few weeks of live accounts that these figures ignore.

### 6. No compression for active guarantees

Active guarantees stay regular, uncompressed Anchor PDAs.

- **Liveness on the claims path.** Every write to ZK-compressed state needs a fresh validity proof from an indexer or prover. `pay_claim` would depend on that service being up, a liveness risk on the one path the coverage gate must never block.
- **Compute.** 200k to 400k compute units per write, and same-slot updates to one record fail.
- **Coverage must be enforced on-chain.** Remaining cover per leg and open claims are read by `file_claim`, `pay_claim` and `close_guarantee`; they cannot live behind a proof the program cannot check without a CPI.
- **No privacy gain.** Compression removes nothing from the ledger.
- **Roadmap risk.** Helius, which acquired Light in 2026, itself advises keeping hot state in regular accounts. SPL concurrent Merkle trees cost about 0.34 SOL up front, are not refundable per leaf, and the program's last audit is from December 2022.

**Revisit** compressed archiving of tombstones only at scale: if tombstones ever pass about 1M and rent has not fallen. At 696 lamports per byte a tombstone costs about R$0.05.

### 7. Responsibility matrix

Roles follow ADR 0020, ADR 0031 and ADR 0034: the protocol admin is slow and time-locked and sets ceilings; the operator records contract facts, fast and reversible; the pauser and guardians may only tighten; anyone acts where every condition is on-chain.

| Duty | Owner | Mechanism |
|---|---|---|
| Claims tail length | Protocol admin, through the product (ADR 0035) | Fixed at registration by the product version; ≤ 3 years (`MAX_CLAIMS_TAIL_SECS`); a running tail is never shortened |
| `close_delay_secs`, `settle_grace_secs` | Protocol admin | Time-locked `set_config`; validated `close_delay_secs ≥ max_reinstate_age` both ways (raising `max_reinstate_age` above it is refused); a program floor on `settle_grace_secs` |
| Liability end, `close_guarantee`, `reinstate_guarantee` | Operator | Contract facts; reversible within `max_reinstate_age` |
| `tombstone_guarantee`, `close_claim_filing`, `withdraw_excess_rent` | **Anyone** | All gates on-chain; the caller earns nothing |
| Stop reclaim, lengthen `close_delay_secs` | Pauser, guardians | Tighten-only (ADR 0034); the reclaim bit of `disabled_ops`, outside `pause` (reclaim is not a capital flow); only the protocol admin re-enables |
| `rent_collector` | Protocol admin | Destination delay and veto (ADR 0034 decision 7) |
| Funding rent | Rent-payer wallet | Platform-funded hot wallet, never the operator key |
| `closed_history_root`, final-state events | Program | Automatic |
| Late settlement record | Operator | `record_late_settlement`, event only |

**Platform requirements for the mutav-app refactor.** The protocol work is small; this list is the critical path, and reclaim stays off until the first four exist.

1. **Event indexer** that decodes every program event with the SDK's open decoder, and a **reader switch**: the transparency page, the admin app and the pilot app read history from events, not from `getProgramAccounts` (which loses closed accounts).
2. **Archive redundancy**: a second archival provider and a public, signed periodic export of decoded events, with an availability commitment in the agency and beneficiary terms at least as long as the longest retention period. Anyone must be able to rebuild history and check it against `closed_history_root`.
3. **Id and salt custody**: a commitments table holding, per record, the opaque random id, each leaf's random salt and key version, and the leaves of `refs_root`, classified as personal data with a retention rule.
4. **Pending adjustment values** kept until finalize, to pass as arguments.
5. **Salt delivery and escrow**: each record's salts go to the agency and the beneficiary (for the rental product, the landlord) with the signed instrument, and to an escrow outside the operator company, so verification does not depend on the operator surviving.
6. **LGPD retention and crypto-shredding** (decision 8).
7. **Rent-payer funding and monitoring**: SOL float runway, rent locked in live accounts, refunds due; an alert below N days of runway.
8. **Lifecycle mapping**: the off-chain exit window must fit inside the on-chain claims tail; the platform triggers `record_liability_end` and `close_guarantee`, and may crank reclaim.
9. **Registry attestations** (ADR 0020 §10): a periodic operator-signed Merkle root over the off-chain registry (opaque id → `refs_root`, status).

If the operator disappears, reclaim still works (anyone), refunds still reach the treasury, history is checked from the archive against the on-chain root, and salts survive in escrow and with the parties.

### 8. LGPD

Anything written to Solana stays in public archives, so closing or shrinking an account erases nothing. The design therefore puts **no personal data on-chain in any form** (ADR 0019): opaque random ids, amounts, codes, and salted or keyed commitments.

- **A random salt per record** (per leaf of `refs_root`, and a key per keyed hash), generated by the platform, never derived from the document. Shared with the agency and the beneficiary with the instrument, and held in escrow outside the operator.
- **Erasure is salt deletion.** At the end of retention the platform deletes the documents, the salts, the HMAC keys and the opaque-id-to-person map. The on-chain record and its events then remain as an unlinkable financial record. The EDPB's blockchain guidelines (02/2025, v2.0, July 2026, paras 52–54 and 102–104) take this position: a salted hash is personal data while the salt exists, and should not be linkable once it is deleted. LGPD art. 12 places irreversibly anonymised data outside the law; whether ANPD agrees for salted hashes is a counsel question.
- **Retention, proposed:** liability end and return of the asset, plus the claims tail, **plus 5 years** (the guarantor's recourse claim on a written instrument, CC 206 §5º I), with a **10-year ceiling** (CC 205). AML or regulated-entity rules may set 5 to 10 years. **Counsel sets the number.**
- **Two separate clocks.** On-chain reclaim runs at `closed_at + close_delay_secs` (weeks). Off-chain retention runs years. Reclaim is not an LGPD mechanism and retention does not delay reclaim. The terms state that verifying a document against `refs_root` works only during retention.

### 9. Sequencing

- **One layout pass** with ADR 0033 and ADR 0035, before the external audit: the 512-byte `Guarantee` with 24-byte legs, the 224-byte `ClaimFiling`, the tombstone type, R9 as amended, the `VaultState` and config carves, the new instructions and events. The golden fixtures and offset tables are regenerated once.
- **ADR 0032's code (#129) adapts in that pass:** its four pending fields become `pending_hash` + `pending_at: u32`; `finalize_cover_adjustment` takes the covers and the new `refs_root` as arguments and checks them against the hash; its timestamps become `u32`.
- **Devnet redeploy** under a new throwaway program id, as ADR 0033 and ADR 0035 propose, with reclaim off.
- **Before enabling reclaim** on any cluster: the platform requirements 1 to 4 and the event-replay test (decision 4).
- **Later, before phase 3 on mainnet:** salt escrow, counsel's retention term, attestations. Mainnet phase 1 writes no per-guarantee accounts (mutav-app ADR 0012), so nothing is migrated.

### 10. Open questions

Listed in [Open questions](../meta/open-questions.md#lean-guarantee-record-and-lifecycle-adr-0036-proposed):

- The values of `close_delay_secs` (at least `max_reinstate_age`, 30 days) and `settle_grace_secs`.
- Whether ids are 128-bit random, which would allow 16-byte `id` and `agency_id` (32 bytes per guarantee; changes seeds, client and events).
- The compute-unit cost of the lean layouts, the hash checks and the realloc, measured with Mollusk.
- Whether SIMD-0437's further steps (2,575 → 1,322 → 696) are live; the RPC still reported 5,080 on 2026-11-30.
- Counsel: the retention period, and whether salted hashes count as anonymised data once the salt is deleted.

## Alternatives considered

- **Keep ADR 0035's 768/512 sizes and never close.** Simplest, no new instructions. Rejected: ~R$620k locked by year 10 instead of ~R$247k, growing with every guarantee ever signed, and rental field names in a generic record.
- **Full close instead of a tombstone.** Returns R$0.35 more per guarantee. Rejected: idempotency of `register_guarantee` rests on the PDA existing, so a retried or malicious registration could recreate a finished guarantee; the replay check would move off-chain to the platform's promise never to reuse an id.
- **Close filings while the guarantee is active.** Rejected: frees the notice's PDA while `file_claim` can still run, so the same notice could be filed and paid twice.
- **Refund to the caller, or pay a crank bounty.** Rejected: monetises and redirects the crank. No benchmarked protocol pays a bounty. Refunding the creator (OnRe's worker key) turns a deposit into a fee for whoever funded it.
- **A per-record `rent_payer` field.** Refunds to whoever funded each record. Rejected for now: 32 bytes per record and refunds that follow key rotations to dead keys; needed only if a separate operator company funds its own rent.
- **Lean-B** (16-byte ids, no `reserve_config`, no close fields). About 528 bytes under the old R9; saves R$0.03 more than this layout and touches seeds, client, events and the id format. Deferred to the 16-byte id question.
- **Compression** of active guarantees (ZK compression or concurrent Merkle trees). Rejected, decision 6.
- **Keep the ADR 0012 timestamps as separate fields.** Rejected: two rental-named fields for one fact, when only one end is live at a time and the reason code says which.
- **Keep R9's 256-byte floor for reclaimable accounts.** Pads the 305 live bytes to 608. Rejected: the floor buys room for a forever-account; a reclaimable account can be reallocated on touch and lives about 42 months.
- **20-byte hashes, `u32` amounts, packing `status` with `close_reason`, deriving `open_claims`.** Rejected: weaker binding against an operator who picks the document, a 4,294 BRS ceiling, and fragile invariants for a byte or two.

## Consequences

- **Positive.** The record is generic: a second guarantee type is a product version, not new fields. Locked rent at year 10 falls from ~R$620k to ~R$247k (~R$34k if rent falls to 696). Live state equals what the rules read, which shrinks the audit surface of each account. Ids stay taken forever, so replay protection stays on-chain. `closed_history_root` makes archive completeness checkable by anyone, which goes further than the benchmarked registries (OnRe anchors nothing on-chain).
- **Negative.** Three new permissionless instructions (`tombstone_guarantee`, `close_claim_filing`, `withdraw_excess_rent`), one event-only operator instruction, one new account type, a realloc path, new config fields and a new destination kind, all in the audit scope. History of closed records lives in events and archives, not in readable accounts: the platform must build the indexer, the archive and the decoder first. Opening one document takes a Merkle proof. `finalize_cover_adjustment` grows its arguments. Every decoder changes (24-byte legs, `u32` times, renamed fields) in the same breaking release as ADR 0033 and ADR 0035.
- **Neutral.** No change to NAV, coverage or free capital, the gates or the caps. The coverage gate still never blocks a claim payment, and nothing in the claim path reads an event or a proof.
- **Data minimization (ADR 0019).** Fewer commitments on-chain, all salted or keyed; no personal data in accounts or events.

## References

- Research reports (founders' reports, outside this repo): *Onchain data cost benchmarks* (2026-11-30) and its notes *MUTAV on-chain field audit* and *Roles and platform*; *Guarantee account space* (2026-11-30); *Protocol rent and book growth* (2026-11-30).
- Spec §3.5, §3.5.1, §3.6, §3.13, §4, §5.2–5.4, §14.2, §14.7.
- ADRs 0012, 0019, 0020, 0021, 0031; 0032 — The yearly rent adjustment raises a guarantee's cover (#129); 0033 — Segmented reserves (#126); 0034 — Role split hardening (#127); 0035 — Products: guarantee types on-chain (#130).
- Code (#129 worktree): `programs/mutav/src/state/guarantee.rs`, `state/claim.rs`, `instructions/operator/{register_guarantee,adjust_cover,close_guarantee,pay_claim}.rs`, `events.rs`.
- SIMD-0437 (incremental rent reduction), SIMD-0438 (rent increase safeguard), SIMD-0392 (rent increase adaptations); Squads v4 `transaction_accounts_close.rs`; OnRe `redemption_offer_state.rs`; EDPB Guidelines 02/2025 on blockchain, v2.0.
