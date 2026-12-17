# MUTAV reserve program — specification

*Status: draft for the pilot build, 2026-10-01; revised 2026-10-02 for partial fills at the queue head ([ADR 0010](decisions/0010-partial-fills-at-queue-head.md)), the earmark-aware coverage formula, the phase-2 instant exit and upgrade readiness ([ADR 0011](decisions/0011-phase2-instant-exit-and-upgrade-readiness.md)), and the alignment with a limited fiança onerosa, Lei 8.245/91 art. 37 II ([ADR 0012](decisions/0012-fianca-aligned-guarantee-lifecycle.md)); revised 2026-10-07 for the BRS income intake ([ADR 0017](decisions/0017-brs-income-intake.md)) and the BRS-only pilot reserve ([ADR 0018](decisions/0018-brs-only-pilot-reserve.md)); revised 2026-10-10 for the v1 layout of the devnet release ([ADR 0019](decisions/0019-v1-layout-for-the-devnet-release.md)); revised 2026-12-08 for the layout pass on a new program ID: segmented reserves (ADR 0033), the pre-audit subset of the role-split hardening (ADR 0034: durable-nonce refusal, destination delay with veto, protocol-admin handover delay), products (ADR 0035) and the lean generic guarantee record with agency books, event sequencing and the document layer (ADR 0036, decisions 14 and 15). Those four ADRs are **Proposed**; this spec describes the binary as built, and [Known limitations: accepted deviations of the layout pass](security/known-limitations.md#accepted-deviations-of-the-layout-pass) lists where it departs from the plan. Revised 2026-12-15 for multi-asset reserves by default, level 1 ([ADR 0041](decisions/0041-multi-asset-reserves-by-default.md)): the settlement asset, asset slots, the settlement floor, three reserved seed prefixes and the padding earmarks, with only the settlement asset live. Revised the same day for the valuation seam and the external holdings slot ([ADR 0043](decisions/0043-external-holdings-slot.md)): two cached slot totals, the stored settlement floor and one external slot per reserve, built inert. Derived from the MUTAV project document (§2–§7), the adversarial review and the mutav-app operations review. This file is the source of truth for the program's business rules. Any change to economic behaviour needs an ADR in [`decisions/`](decisions/).*

**Reserve assets.** Every reserve is multi-asset by design ([ADR 0041](decisions/0041-multi-asset-reserves-by-default.md)): one **settlement asset**, `reserve_mint`, fixed by `init_reserve` for the life of the reserve (BRS on the pilot), plus up to 8 **asset slots** (§3.9). Claim payments, redemptions, guarantee fees and MUTAV's fee take use only the settlement asset. **The pilot reserve holds BRS only:** it has no slot (ADR 0018). Other assets arrive through slots of three kinds: *held* (a token account the reserve owns; ADR 0042, accepted and not built), *adapter* (TESOURO is the first candidate, pending an Etherfuse BRS path; ADR 0018, ADR 0027) and *external* (custody outside the program, at a value the protocol admin posts and a third party attests; ADR 0043). **The external slot is built but inert until its parameters are set:** `add_external_slot` creates it with every bound `0`, and it counts nothing and takes nothing until the bounds, `max_held_bps`, `max_value_age_secs` and the custody account are set, each through its delay (§3.9, §5.7). No value is decided, and the slot still needs an external audit before its cap leaves 0. The pricing (§7) and the adapter instructions (`allocate`, `deallocate`, §5.7) define the first adapter and are not built: the binary has no price fields and reads no price (ADR 0019). With no slot, nothing can leave BRS and `total_assets = stable_assets = brs_balance`. **Allocation limits:** the **settlement floor** ([§8](#8-caps)), stored as `ReserveConfig.max_held_bps` (`0` = everything in the settlement asset), plus each slot's own cap and value bounds in its own PDA (§3.9). `ReserveConfig` records which slots exist through `adapter_count` and `adapter_bitmap` (the asset-slot count and bitmap; the field names are kept), both `0` in the pilot.

**Target design and devnet binary.** This spec describes the target design. Parts of it are built later: the ADR 0012 lifecycle and its fields, claim notices, the Wave 2 instructions other than `approve_claim` and the ADR 0024 set (ADRs 0020, 0021), adapters and pricing, partial fills (ADR 0010) and phase 2 (§13). Their fields are **carves**: they are not in the devnet layout, and the padding sized before the freeze holds every one of them (§14.2, ADR 0019). Where a section describes something the devnet binary does not have, it says so.

Where a value or behaviour is not yet decided, this spec says **TBD** and lists it under [§12 Open questions](#12-open-questions). Items marked *(derived)* are not named in the project document but follow from a rule it states; they are the minimum the program needs to enforce that rule.

## Contents

1. [Principles](#1-principles)
2. [Roles and keys](#2-roles-and-keys)
3. [Accounts](#3-accounts)
4. [Invariants and formulas](#4-invariants-and-formulas)
5. [Instructions](#5-instructions)
6. [Under-coverage mode](#6-under-coverage-mode)
7. [Price safety](#7-price-safety)
8. [Caps](#8-caps)
9. [Events](#9-events)
10. [Errors](#10-errors)
11. [Requirements from the adversarial review](#11-requirements-from-the-adversarial-review)
12. [Open questions](#12-open-questions)
13. [Phase 2 — Instant exit (designed, disabled in the pilot)](#13-phase-2--instant-exit-designed-disabled-in-the-pilot)
14. [Upgrade readiness](#14-upgrade-readiness)
15. [Glossary](#15-glossary)

## Conventions

- **Amounts** are `u64` in base units. BRS has 6 decimals, so `1_000_000` = R$1.00. Every value in the reserve's accounting (`stable_assets`, `coverage_required`, covers, provisions, caps) is denominated in **BRS base units**, with BRS valued at par to BRL.
- **TESOURO quantities** are `u64` in TESOURO base units. They are converted to BRS base units only through the bounded price ([§7](#7-price-safety)).
- **Shares** are `u64` base units of the share mint (6 decimals).
- **Timestamps** are `i64` Unix seconds from the `Clock` sysvar.
- **Hashes** are `[u8; 32]`. They are commitments to off-chain records held by MUTAV (salted or HMAC'd where the preimage could identify a person). No personal data is stored on-chain.
- **Basis points** are `u16`, `10_000` = 100%.
- **Arithmetic** uses `u128` intermediates with explicit rounding, always in the reserve's favour. Overflow checks are on in release builds. Any overflow is an error, never a wrap.
- Every per-reserve PDA includes the `ReserveConfig` address in its seeds. The exceptions are `ProtocolConfig` (`["protocol"]`), `ReserveConfig` (`["segment", index]`), `Product` (`["product", id, version]`, protocol-wide) and `PendingAdjustment` (`["adjustment", guarantee]`). Seeds use distinct string prefixes, no prefix of another (§14.2), and fixed-width components.
- **Timestamps on per-lease records** (`Guarantee`, `ClaimFiling`, `PendingAdjustment`) are `u32` Unix seconds; every write checks the conversion (`MathOverflow` past 2106).
- All token transfers use `transfer_checked`, and every instruction constrains the mint and token program against the values stored in `ReserveConfig`.

---

## 1. Principles

1. **The business model is the fixed requirement.** The program implements it; it does not price, underwrite or decide claims. Those stay in the MUTAV platform (mutav-app).
2. **The reserve is on-chain and verifiable.**
   - Only holdings and prices verifiable on-chain count toward the reserve, NAV or coverage.
   - Off-chain items (fees in transit, recoveries, BRL at MUTAV's bank) count only once they settle on-chain.
   - Losses are recognized early: a filed claim is provisioned immediately.
   - The program's accounting is internal: it tracks the amounts it moved, not raw token-account balances, so a direct transfer into a reserve account does not move NAV. Issuer income enters NAV only when `sweep_income` books a statement (ADR 0017).
   - The remaining trust in issuer backing (Nora for BRS; Etherfuse for TESOURO, once an adapter adds it) is disclosed, not hidden.
   - A reserve is one settlement asset plus up to 8 asset slots (ADR 0041). Claim payments, redemptions, guarantee fees and MUTAV's fee take use only the settlement asset: `pay_claim` reads no other asset, no price and no floor. The pilot reserve has no slot.
   - **One bounded exception** (ADR 0043): a reserve's one external slot counts a value that the protocol admin posts and a third party attests, for assets in custody outside the program. The program cannot see those assets. The exception is bounded: one slot per reserve, a cap as a share of total assets, raises that are delayed, limited per period and vetoable, a value that expires, a haircut in the coverage gate, and no role in liquidity. It applies to no other slot, and the rest of the reserve stays recomputable from public state. The slot is built but inert until its parameters are set (§3.9).
3. **MUTAV operates every chain touchpoint.** Agencies, tenants and landlords never sign on-chain. The operator key is the only writer for guarantees and claims. It pays claims within its caps; a payment above the per-call cap needs the protocol admin's `approve_claim` of the exact amount (ADR 0021).
4. **The coverage gate protects the reserve. It never stops a claim payment.** It gates capital moving in and out, allocations, and new guarantees. `pay_claim` is never coverage-gated.
5. **No arbitrary outflows.** Reserve funds leave only to (a) investor claim escrows on fulfilled redemptions, (b) the whitelisted MUTAV payments account, (c) a whitelisted adapter's capped sub-authority (once adapters are built), (d) in phase 2 only, an instant redemption paid from the earmarked buffer to the redeeming holder ([§13](#13-phase-2--instant-exit-designed-disabled-in-the-pilot)), or (e) the one pinned custody account of the reserve's external slot, by `move_to_custody` (ADR 0043, §5.7): within the slot's cap and the settlement floor, and to an account that changes only through the destination delay with veto (kind 5, §5.1). No custody account is pinned until the protocol admin proposes one. The income inbox (§3.3) is not reserve money; its only program exit is `reserve`: there is no take on issuer income (ADR 0019, amending ADR 0017).
6. **Bound risk with caps and start tight.** Every outflow and every new liability is capped on-chain. Admins raise caps as the pilot proves itself.
7. **The covers are the fiança's legal ceiling.** Each guarantee is one limited fiança onerosa (CC 823). Its valor afiançado is the sum of its legs' covers (`Σ legs[i].cover`, up to four legs whose meaning the product defines), and it includes interest, penalties, charges, court costs and fees. It changes after registration only through a cover adjustment (`adjust_cover`, then `finalize_cover_adjustment` after a 48-hour delay), which follows the lease's yearly readjustment clause within the protocol admin's dated cap (ADR 0032). The signed instrument and its cap schedule are leaves of the guarantee's `refs_root` (§3.5.3). The operator caps limit what a compromised key can move. They never limit what MUTAV owes the landlord, so a payment above them has its own path ([§5.4](#54-claims-and-payouts-operator)).

## 2. Roles and keys

| Role | Key | May call |
|---|---|---|
| **Protocol admin** | Squads v4 multisig vault (the admin multisig, short time lock; ADR 0020), `ProtocolConfig.admin`, one for every reserve (ADR 0033 §6 option (a)) | `initialize_protocol` (signed by the upgrade authority), `init_reserve`, `promote_reserve`, `set_protocol_config`, `set_reserve_config`, `create_product`, `activate_product`, `retire_product`, `propose_role`, `propose_admin`, `cancel_pending`, `set_guardians`, `revoke_pauser`, `propose_operator`, `cancel_pending_operator`, `propose_destination`, `cancel_pending_destination`, `set_allowlist_root`, `clear_fulfil_halt`, `whitelist_adapter`, `remove_adapter`, `pause`, `unpause`, `revoke_operator`, `cancel_deposit` and `cancel_redeem` (any owner's), `fulfil_deposits`, `fulfil_redeems`, `allocate`, `deallocate`, `approve_claim`; for the external slot (ADR 0043): `add_external_slot`, `set_external_bounds`, `post_external_value`, `mark_down_external`, `move_to_custody` |
| **Operator** | Hot key held by mutav-app in KMS, used from Convex actions; one per reserve (`ReserveConfig.operator`) | `open_agency_book`, `register_guarantee`, `adjust_cover`, `cancel_cover_adjustment`, `record_liability_end`, `amend_refs`, `close_guarantee`, `contribute_fees`, `sweep_income`, `file_claim`, `pay_claim`, `settle_payout`, `record_late_settlement` (`flag_claim_notice`, `close_claim_notice` later) |
| **Pauser** | Separate key, `ProtocolConfig.pauser` | `pause`, `revoke_operator`, `cancel_cover_adjustment`, `retire_product`, `cancel_pending(ROLE_ADMIN)`, `cancel_pending_destination`, `veto_approval` (ADR 0039), `mark_down_external` (ADR 0043) |
| **Guardian** | Up to 3 keys set by the protocol admin in one step (ADR 0020) | `pause`, `revoke_operator` (ADR 0044), `cancel_cover_adjustment` (ADR 0032), `retire_product`, `cancel_pending(ROLE_ADMIN)`, `cancel_pending_operator` (ADR 0040), `cancel_pending_destination` (ADR 0034 §7), `veto_approval` (ADR 0039), `mark_down_external` (ADR 0043) |
| **Proposed key** | The key named in a pending handover | `accept_role` (pauser), `accept_operator`, `accept_admin` (24 hours after the proposal at the earliest) |
| **Custody authority** | The token authority of the external slot's pinned custody account (ADR 0043). Not a protocol role: the token program checks it | `return_from_custody` |
| **Investor** | Own wallet, on the allowlist (KYC done off-chain) | `request_deposit`, `cancel_deposit`, `claim_shares`, `request_redeem`, `cancel_redeem`, `claim_assets` |
| **Anyone** | — | `refresh`, `advance_queue_head`, `finalize_cover_adjustment` (ADR 0032), `activate_pending_destination` (after the delay), `close_claim_filing`, `close_guarantee_account`, `withdraw_excess_rent` (the caller earns nothing: rent goes to `rent_collector`, §5.9) |

Phase-2 instructions ([§13](#13-phase-2--instant-exit-designed-disabled-in-the-pilot)), not in the pilot binary: operator `fund_exit_buffer`; protocol admin or operator `defund_exit_buffer`; investor `instant_redeem`; anyone `release_starved_buffer`, `quote_instant_redeem`.

- **Two multisigs** (ADR 0020, closing §12 Q15 with option (b)): the **admin multisig** is `ProtocolConfig.admin`, with a short time lock (devnet 5 minutes; real pilot 24 hours); the **upgrade multisig** is the program's upgrade authority, with a long time lock (devnet 1 hour; real pilot 7 days). Both have the same members. Every protocol-admin action is time-locked except `pause` and `revoke_operator` by the pauser or a guardian.
- **No durable nonces on protocol-admin instructions** (ADR 0034 §3). Every instruction the protocol admin signs (the **N** list, §5) takes the instructions sysvar and fails with `DurableNonceRefused` if any top-level instruction of the transaction is System `AdvanceNonceAccount`. The scan covers every top-level instruction, so a protocol-admin call made by CPI from a Squads vault transaction is covered.
- **Two-step handover for every role** (ADR 0020, ADR 0034 §7). The protocol admin proposes (`propose_role(ROLE_PAUSER, key)` for the pauser, `propose_operator(key)` for a reserve's operator, `propose_admin(key)` for the admin) and the proposed key accepts by signing (`accept_role(ROLE_PAUSER)`, `accept_operator`, `accept_admin`) within `HANDOVER_WINDOW_SECS` (72 hours). **`accept_admin` waits 24 hours** after the proposal (`HandoverNotReady`; `ADMIN_HANDOVER_DELAY_SECS`; 60 s in the `short-delays` test build, §8), and the window runs from then. **`accept_operator` waits the config delay** (`max(config_delay_secs, MIN_CONFIG_DELAY_SECS)`, fixed at the proposal; `HandoverNotReady`), and the window runs from then ([ADR 0040](decisions/0040-accept-operator-waits-the-config-delay.md)). `revoke_operator` never waits. Role ids: `ROLE_OPERATOR = 1` (operator handovers have their own instructions), `ROLE_PAUSER = 2`, `ROLE_ADMIN = 3`; `0` and unknown values fail with `InvalidParameter`. The pauser and the admin keys are distinct from each other and from the default key, and none is a guardian (`RolesNotDistinct`); an operator is distinct from the admin and the pauser. A new operator may not own the reserve's treasury or payments account. A new proposal is refused while an unexpired one waits for the same role (`HandoverPending`).
- **Cancelling a pending handover.** `cancel_pending(ROLE_ADMIN)`: the protocol admin, the pauser or a guardian (a veto of an admin handover during its delay). `cancel_pending(ROLE_PAUSER)`: the protocol admin only, so a pauser never cancels its own replacement. `cancel_pending_operator`: the protocol admin or a guardian (a veto of an operator handover during its delay, [ADR 0040](decisions/0040-accept-operator-waits-the-config-delay.md), amended 2026-12-14); not the pauser, which already clears a pending operator with `revoke_operator`.
- The pauser or a guardian ([ADR 0044](decisions/0044-guardians-may-revoke-the-operator.md)) revokes a reserve's operator at once (`revoke_operator`), which also clears its pending operator; the protocol admin may too, through its time lock. The protocol admin removes a pauser after the config delay (`propose_config_change` with `RevokePauser { old }`, audit #5 NEW-P2-1); a guardian or the admin may veto it, the pauser itself may not. `propose_role(ROLE_PAUSER)` appoints only into an empty seat (`LooseningNeedsDelay` while a pauser is set): replacing the pauser is that delayed revocation, then the proposal and the new key's acceptance. Appointing is always a protocol-admin proposal followed by the new key's acceptance; neither the pauser nor a guardian appoints.
- **Others veto, not self** (audit #5 NEW-P2-1): a pending change that removes or replaces a vetoer (a guardian slot, the pauser) binds the key it removes (`old`). The protocol admin and every other vetoer may cancel it; that key may not (`CannotVetoOwnRemoval`). Activation refuses it once that key is no longer in place (`StaleRoleTarget`). With no other vetoer set, it activates after the delay. The program cannot know its cluster, so "at least two vetoers besides the admin off localnet" is a deploy, verify-proposal and watch check, not a program rule; role fills are instant, so no on-chain count could hold it (audit #5 NEW-P2-1).
- Guardians (`set_guardians`, one step for an empty slot; removing or replacing one waits the config delay, audit #5 NEW-P2-1) may only `pause`, revoke the operator (ADR 0044), veto a pending cover adjustment, a pending protocol-admin handover or a pending destination, retire a product, and mark the external slot down (ADR 0043). The default key marks an empty slot and is never a guardian; a guardian may not be a role key or repeat another slot (`RolesNotDistinct`).
- **The external slot's value** (ADR 0043). The protocol admin posts it: a lowering at once (`post_external_value`), a raise only as a pending config change (`ExternalGain`, §5.1), which waits the config delay. The pauser, a guardian or the protocol admin may veto that raise (`cancel_config_change`) and may mark the slot down at once (`mark_down_external`); undoing a markdown is a delayed change by the protocol admin. The protocol admin moves the settlement asset to custody (`move_to_custody`); only the custody account's own token authority returns it (`return_from_custody`).

### 2.1 Three separate MUTAV money flows (ADR 0009), and issuer income (ADR 0017)

MUTAV touches the program in three roles. They never mix:

| Flow | What it is | Instruction | Destination | Shares |
|---|---|---|---|---|
| **Guarantee fees → reserve** | The net guarantee fee from each contract after MUTAV's take. It belongs to the reserve and raises NAV for **all** shareholders pro rata | `contribute_fees` (operator) | `reserve` | **Never minted** |
| **MUTAV operation** | MUTAV's take (`fee_take_bps`): operating revenue | Same `contribute_fees` call, as a separate transfer | `ReserveConfig.treasury_account` (whitelisted) | None; never part of the reserve or NAV |
| **MUTAV's share of the reserve** | MUTAV as a capital provider | `request_deposit` / `request_redeem` from MUTAV's allowlisted capital wallet | `pending_deposits` → `reserve` | Minted at NAV at fulfil, like any investor |
| **Issuer income → reserve** (ADR 0017) | Nora's monthly BRS revenue share, paid under a commercial agreement to the income inbox (§3.3). MUTAV routes it into the reserve; it raises NAV for **all** shareholders pro rata | `sweep_income` (operator), one call per Nora statement. No take: all of it builds the reserve (ADR 0019) | income inbox → `reserve` | **Never minted** |

Rules:
- **Three different accounts.** `treasury_account`, `payments_account` (claim payouts) and MUTAV's capital wallet are three different accounts. `init_reserve` and the destination instructions (`propose_destination`, `activate_pending_destination`, kinds 1 and 2) reject `treasury_account == payments_account`. The capital wallet is an ordinary allowlisted investor wallet. Its address is recorded in `ReserveConfig.mutav_capital_wallet` for public disclosure and so the phase-2 instant exit can bar it (ADR 0011, amending ADR 0009); it gets no other special treatment. Because `mutav_capital_wallet` is a wallet and the other two are token accounts, the check compares owners: `init_reserve`, `set_reserve_config` and the destination instructions receive the treasury and payments token accounts and reject `mutav_capital_wallet` equal to either account's `owner` field. Neither may be one of the reserve's own token accounts (§3.3): they reject a treasury or payments account whose `owner` is the vault authority PDA (`InvalidParameter`). **Neither may be controlled by the operator** (ADR 0020): an account owned by the operator is refused (`InvalidTreasuryAccount` / `InvalidPaymentsAccount`), here and when a new operator accepts its role (`accept_operator`). **The account being installed may not have a delegate or a close authority, or be frozen** (same errors): someone other than the owner could move or close it, and a frozen payments account stops `pay_claim` until it is replaced (runbook). This plainness check applies only to the account being installed (`init_reserve`: both; a destination proposal and its activation: the new account, re-checked at activation); the account already in place is checked only for the mint, the key separation and the owner rules, and `set_reserve_config` re-checks only the owner rules, so an issuer freeze or a delegate on a current account never blocks replacing either account or changing the config. **A closed current account** (no data; it may still hold lamports) has no owner to compare: its rules are skipped, so a closed treasury or payments account never blocks `set_reserve_config`, `accept_operator` or replacing either account. Those instructions take the current accounts address-bound and decode them leniently; data owned by another program at that address is refused (`InvalidTreasuryAccount` / `InvalidPaymentsAccount`).
- **Fees never mint shares and never count as MUTAV capital.** MUTAV benefits from fees only through the shares it bought with its own capital, like every holder.
- **Separate on-chain accounting:** `fees_in_total` (net fees into the reserve), `fee_take_total` (to the treasury), `income_total` (issuer income, ADR 0017) and the deposit/redeem totals are tracked separately. Each has its own event (`FeesContributed`, `IncomeSwept`, `DepositsFulfilled`, `RedeemsFulfilled`).
- **Issuer income is not a guarantee fee.** It never counts in `fees_in_total`, and public copy labels it "issuer partnership revenue", a separate, removable line that never enters the base yield or the coverage math (ADR 0017).

### 2.2 MUTAV as fiador: off-chain duties (ADR 0012)

MUTAV Brasil is the fiador of each lease under a **limited fiança onerosa** (Lei 8.245/91 art. 37 II; CC 818, 823). The program records the fiança's ceiling, its lifecycle and its payments. The duties below sit with MUTAV and mutav-app, and the program cannot enforce them:

| Duty | Rule | What MUTAV does | On-chain trace |
|---|---|---|---|
| **The landlord is the creditor** | CC 818, 820 | The landlord signs the fiança instrument with MUTAV, or the agency signs under a special power from the landlord. The tenant's fee contract is separate | A leaf of `refs_root` (lease and instrument, §3.5.3) |
| **Limited fiança** | CC 819, 822, 823 | The instrument states the valor afiançado, the leg sub-limits and the guaranteed categories, and says that accessories are **inside** the ceiling. Anything not listed is excluded. mutav-app refuses to register when the arguments differ from the signed schedule | `legs[i].cover`; the cap schedule is a leaf of `refs_root` |
| **Principal pagador** | CC 827–828 | MUTAV waives the benefício de ordem. It pays within N days of a **complete payment request**, which means the agency's request together with the evidence list the instrument defines | `ClaimFiled.request_complete_ts` (event), `Product.payment_term_secs` |
| **No mora from our own caps** | CC 395, 397 | Within the term, a payment above `max_claim_per_call` needs the protocol admin's `approve_claim` of the exact amount (ADR 0021). If the program cannot pay in time because of a cap, the time lock, low liquid BRS or a freeze, MUTAV advances the payment from its own funds, and the reserve then reimburses MUTAV's `payments_account` | `ClaimFiling.flags` (`PAYOUT_BACKSTOP_REIMBURSEMENT` reserved) |
| **Pay the creditor's representative** | CC 308 | MUTAV pays the agency under the landlord's mandate to receive payments and give quitação. The agency forwards the payment within K days, and MUTAV may pay the landlord directly. Settlement waits for the quitação | The mandate is a leaf of `refs_root`; `ClaimFiling.settlement_hash` |
| **Liquidated debts only** | CC 821 | Every exit-leg payment needs a liquidated amount: a comparison of the move-in and move-out inspections, invoices or quotes, a cost bill, or a judgment | `ClaimFiled.debt_calc_hash` (event), `ClaimFiling.category` |
| **No unconsented moratória** | CC 838 I; Súmula 214 | A payment plan, grace period, waiver or addendum agreed with the tenant needs MUTAV's prior consent in the platform. Without that consent, MUTAV is released for the affected amounts. Agencies see this rule before they negotiate | None (off-chain consent record) |
| **Preserve subrogation** | CC 838 II, 831–833 | The landlord and the agency deliver the debt file and cooperate in recovery. MUTAV keeps a receivables ledger | None (PC-3, §12 Q5) |
| **Exoneration and keys** | LI 39, 40 X | MUTAV notifies the landlord in writing before an exoneration. The agency reports the key handover or the repossession, with evidence | `record_liability_end` (end reasons 2 and 1 of the rental product) |
| **Extinction at exhaustion** | CC 823; LI 59 §1º IX | When the valor afiançado is exhausted, MUTAV notifies the landlord that the fiança is extinguished | `Guarantee.status = EXHAUSTED` (in `GuaranteeState`) |
| **Reserve health is not MUTAV's patrimony** | CC 826, 955; LI 40 II | Public copy says "reserve below target; MUTAV backstop active", never "insolvent" or "uncovered". The instrument states that the coverage ratio is an operational metric and that the landlord's claim is against MUTAV Brasil's whole patrimony. The backstop is disclosed | `backstop_commitment_hash`, `backstop_amount` (`ReserveConfig` carves, built later) |

## 3. Accounts

All program-owned accounts carry `version: u8`, `bump: u8` as their first fields and a zeroed `_reserved` padding array as their last field, and follow the layout rules in [§14](#14-upgrade-readiness) so that later versions add fields without migrating or re-initializing live accounts. The tables below list these three fields only where they are discussed; every account has them. Padding sizes per account are listed in §14.2. Status and mode fields are stored as `u8` with explicit constants; a value the binary does not know fails closed with `UnsupportedVersion` (§14.2 R1b).

### 3.1 `ProtocolConfig` and `ReserveConfig`

The layout pass (ADRs 0033 to 0036, accepted 2026-12-10) replaced the pilot `VaultConfig` (`["config", reserve_mint]`, one reserve per mint) with two accounts: one protocol-wide `ProtocolConfig` and one `ReserveConfig` per reserve, addressed by an opaque index. The roles, the global pause, the fee take and the hard bounds moved to `ProtocolConfig`; everything that belongs to one reserve stays on its `ReserveConfig`. The `"config"` seed is retired (§14.2). Offsets below include the 8-byte discriminator.

**`ProtocolConfig`** — seeds `["protocol"]`, one per program. Created by `initialize_protocol`; written by the protocol-admin, role, pause and destination instructions, `init_reserve` (`reserve_count`) and `create_product` (`product_count`). Never closed. **624 bytes.**

| Off | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump` | `u8`, `u8` | |
| 10 | `paused` | `u8` | Global pause, `0` or `1` (a `u8`, so the version guard refuses any other value). The only pause in this binary (ADR 0033 §5; the per-reserve pause is a planned carve, ADR 0034 d2) |
| 11 | `fee_take_bps` | `u16` | MUTAV's take from each guarantee fee, `≤ MAX_FEE_TAKE_BPS = 3_000`. Starts at **2_000** (ADR 0028) |
| 13 | `min_coverage_ratio_bps` | `u16` | Protocol floor of every reserve's `c`, settable within `[MIN_COVERAGE_RATIO_BPS = 1_000, 10_000]`. Init `1_000` |
| 15 | `max_cover_adjust_bps_ceiling` | `u16` | Protocol ceiling of every reserve's `caps.max_cover_adjust_bps`, `≤ MAX_COVER_ADJUST_BPS = 5_000` |
| 17 | `product_count` | `u16` | Products created at version 1; the next product id is `product_count + 1`, `≤ MAX_PRODUCTS = 64` |
| 19 | `reserve_count` | `u32` | The next reserve index |
| 23 | `admin` | `Pubkey` | The protocol admin: the Squads vault of the admin multisig |
| 55 | `pauser` | `Pubkey` | |
| 87 | `guardians` | `[Pubkey; 3]` | `Pubkey::default()` = empty slot |
| 183 | `pending_admin` | `Pubkey` | Two-step admin handover (ADR 0020, ADR 0034 §7) |
| 215 | `pending_admin_ready_at` | `i64` | Proposal + `ADMIN_HANDOVER_DELAY_SECS` (24 h; 60 s in the `short-delays` test build, §8): the earliest `accept_admin` |
| 223 | `pending_admin_expires_at` | `i64` | `ready_at + HANDOVER_WINDOW_SECS` (72 h). `0` = nothing pending |
| 231 | `pending_pauser`, `pending_pauser_expires_at` | `Pubkey`, `i64` | Pauser handover (no delay, 72-hour window) |
| 271 | `rent_collector` | `Pubkey` | Where reclaimed rent goes (ADR 0036 §6). Default = unset: every reclaim instruction refuses (`RentCollectorNotSet`) |
| 303 | `pending_rent_collector` | `Pubkey` | Proposed under the destination delay (destination kind 3, §5.1) |
| 335 | `pending_rent_collector_at` | `i64` | When it may be activated (proposal + 48 h). `0` = none pending |
| 343 | `config_seq` | `u64` | Protocol event sequence (ADR 0036 decision 14a): `+= 1` per protocol-level event, in emission order; every such event carries it (§9) |
| 351 | `pending_rent_collector_expires_at` | `i64` | `pending_rent_collector_at + 72 h`: activation after it is refused |
| 359 | `config_delay_secs` | `i64` | Delay of a loosening config change (ADR 0038 d7, spec §12 Q15): `DEFAULT_CONFIG_DELAY_SECS = 48 h` at `initialize_protocol`; within `[MIN_CONFIG_DELAY_SECS = 24 h, MAX_CONFIG_DELAY_SECS = 30 d]`; lowering it is itself a loosening |
| 367 | `_reserved` | `[u8; 177]` | Zeroed |
| 544 | `compliance_account` | `Pubkey` | MUTAV's compliance account, the only destination of `return_unsolicited` (audit #5 R5T-2, design B; destination kind 4). Default = unset: every return is refused (`ComplianceAccountNotSet`). Appended after `_reserved`, so the R9 floor stays |
| 576 | `pending_compliance_account` | `Pubkey` | Proposed under the destination delay (kind 4) |
| 608 | `pending_compliance_at`, `pending_compliance_expires_at` | `i64`, `i64` | As for the rent collector: proposal + 48 h, then + 72 h. `0` = none pending |

**`ReserveConfig`** — seeds `["segment", reserve_index: u32 LE]`, one per reserve. Created by `init_reserve` with `reserve_index == ProtocolConfig.reserve_count`, so indexes are dense, never reused and say nothing about the reserve. Written by `set_reserve_config`, `promote_reserve`, the operator handover, the destination instructions, `set_allowlist_root` and `add_external_slot` (the slot count and bitmap). Never closed. Every instruction that passes both checks `reserve_config.protocol == ProtocolConfig`. **1,256 bytes.**

| Off | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump`, `authority_bump` | `u8` ×3 | `authority_bump`: bump of the vault authority (§3.3), fixed at `init_reserve` |
| 11 | `status_flags` | `u8` | Bit 0 `RESERVE_SANDBOX` (ADR 0033 §7): set by `init_reserve`, cleared by `promote_reserve`. While set, `register_guarantee`, `adjust_cover` and `finalize_cover_adjustment` refuse (`ReserveSandboxed`). Any other bit fails the version guard |
| 12 | `reserve_index` | `u32` | Equals the seed |
| 16 | `protocol` | `Pubkey` | The `ProtocolConfig` it belongs to |
| 48 | `operator` | `Pubkey` | Operator key. Default = revoked |
| 80 | `reserve_admin` | `Pubkey` | Written zero and read by no instruction (ADR 0033 §6 option (a): one protocol admin for every reserve). Kept so a per-reserve admin is a carve-free upgrade |
| 112 | `reserve_mint`, `reserve_token_program` | `Pubkey` ×2 | Immutable. `reserve_mint` is the reserve's **settlement asset** (ADR 0041): BRS on the pilot |
| 176 | `reserve_decimals` | `u8` | Immutable |
| 177 | `share_mint` | `Pubkey` | |
| 209 | `coverage_ratio_bps` | `u16` | `c`, `≥ ProtocolConfig.min_coverage_ratio_bps`. The gates read `c_eff = max(c, P.min_coverage_ratio_bps)` |
| 211 | `payments_account`, `treasury_account` | `Pubkey` ×2 | The whitelisted MUTAV token accounts (§2.1). Changed only through the destination delay (§5.1) |
| 275 | `investor_allowlist_root` | `[u8; 32]` | |
| 307 | `caps` | `Caps` (106) | [§8](#8-caps). The gates read `cap_eff = min(caps.max_cover_adjust_bps, P.max_cover_adjust_bps_ceiling)` |
| 413 | `feature_flags` | `u64` | `SUPPORTED_FEATURES = 0` ([§14.3](#143-feature-flags)) |
| 421 | `mutav_capital_wallet` | `Pubkey` | Disclosed on-chain (PC-34) |
| 453 | `adapter_count`, `adapter_bitmap` | `u8` ×2 | `0` with no slot. The count and the bitmap of enabled **asset slots**, of any kind (ADR 0041; the field names are kept): bit `k` is slot `k + 1`, and slot 0 is the settlement asset. `add_external_slot` sets the count to `1` and bit 0; no other instruction writes them ([§3.9](#39-asset-slots)) |
| 455 | `pending_operator`, `pending_operator_expires_at` | `Pubkey`, `i64` | Operator handover: ready at `expires_at − 72 h`, after the config delay; 72-hour window ([ADR 0040](decisions/0040-accept-operator-waits-the-config-delay.md)) |
| 495 | `disabled_ops` | `u8` | Bit 0 `DISABLED_OP_DEPOSITS`, the per-reserve deposit stop (`request_deposit`, `fulfil_deposits`; audit #5 AV-P2-3); bit 1 redeems, refused until a redemption stop is designed; bit 2 `DISABLED_OP_RECLAIM` (read by the reclaim instructions, §5.9) |
| 496 | `kyc_attester`, `attestation_program`, `required_attestation_type`, `attester_epoch` | | The investor attestation block (ADR 0023), zero |
| 596 | `max_cover_adjust_until` | `i64` | ADR 0032 decision C: `0 ≤ until ≤ now + 45 days` |
| 604 | `jurisdiction` | `[u8; 2]` | ISO 3166-1 alpha-2, `A`–`Z` |
| 606 | `product_mask` | `u64` | Bit `product_id − 1` set = the product is eligible on this reserve (ADR 0033, ADR 0035) |
| 614 | `risk_band_min`, `risk_band_max` | `u8` ×2 | Eligible bands, `min ≤ max` |
| 616 | `agency_root` | `[u8; 32]` | Must be zero: the agency proof is not built, so no field claims a check the binary does not run |
| 648 | `close_delay_secs` | `i64` | `0` = record reclaim off. Otherwise in `[max(30 d, caps.max_reinstate_age), 365 d]` (§5.9) |
| 656 | `settle_grace_secs` | `i64` | `[7 d, 365 d]`: how long a `PAID` filing waits before it may be closed unsettled (§5.9) |
| 664 | `pending_payments_account`, `pending_payments_at` | `Pubkey`, `i64` | Destination kind 1 under the delay |
| 704 | `pending_treasury_account`, `pending_treasury_at` | `Pubkey`, `i64` | Destination kind 2 under the delay |
| 744 | `pending_payments_expires_at`, `pending_treasury_expires_at` | `i64` ×2 | `at + 72 h`. A proposal past its expiry cannot be activated, and a new one may replace it |
| 760 | `max_held_bps` | `u16` | The settlement floor, stored as its complement (ADR 0041 d5, [§8](#8-caps)): the most of total assets at par that may sit outside the settlement asset. `0` = everything in the settlement asset; `≤ 10_000`. Raising it lowers the floor and is a loosening. Carved from `_reserved` |
| 762 | `max_value_age_secs` | `u32` | A cached slot total (§3.2) older than this counts `0` (ADR 0041 d8). `0` = it never counts. Raising it is a loosening; a change needs a `refresh` in the same slot. Carved from `_reserved` |
| 766 | `_reserved` | `[u8; 490]` | Zeroed. Planned: phase-2 `ExitParams` 275, the backstop amount and commitment 40, the ADR 0034 d2 per-reserve pause 33 (348), leaving 142. The two ADR 0041 fields above took 6 of the former 496 bytes. The d4 new-cover budget lives in `Caps` |

**Not built in this binary, carved later from `ReserveConfig._reserved`:** `backstop_amount` (`u64`) and `backstop_commitment_hash` (`[u8; 32]`), MUTAV Brasil's disclosed backstop commitment (PC-34). A separate layer: never counted in `stable_assets`, `coverage_required` or NAV. The ADR 0012 fields that sat on `VaultConfig` (`claims_tail_secs`, `payment_term_secs`, `optional_categories`) are not carved: they live on the product (§3.15).

### 3.2 `VaultState`

Seeds: `["state", reserve_config]`. One reserve's internal accounting. Created by `init_reserve`; written by every instruction that changes the reserve or emits a reserve event (`event_seq` lives here); recomputed by `refresh`. The name is kept from the pilot. **1,184 bytes.**

| Off | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump` | `u8`, `u8` | |
| 10 | `mode` | `u8` (`MODE_NORMAL = 0`, `MODE_UNDER_COVERED = 1`) | [§6](#6-under-coverage-mode) |
| 11 | `reserve_config` | `Pubkey` | The reserve it belongs to |
| 43 | `brs_balance` | `u64` | Tracked BRS in `reserve`. In the BRS-only pilot this is `stable_assets` (§4) |
| 51 | `remaining_cover_total` | `u64` | `Σ` remaining cover of every guarantee that is not `CLOSED` (§4 invariant 18) |
| 59 | `coverage_required` | `u64` | `max(c_eff × remaining_cover_total rounded up, provisions + …)` (§4) |
| 67 | `provisions` | `u64` | `Σ` open claim provisions |
| 75 | `shares_outstanding`, `nav_per_share` | `u64` ×2 | `shares_outstanding >= LOCKED_MIN_SHARES` always (ADR 0038 d1); `nav_per_share` is the published NAV, saturating at `u64::MAX` |
| 91 | `pending_deposits_total`, `pending_redeem_shares`, `claimable_assets_total` | `u64` ×3 | Escrows, excluded from `stable_assets` |
| 115 | `active_guarantees` | `u32` | Guarantees not `CLOSED` (`ACTIVE`, `ENDING`, `ENDED`, `EXHAUSTED`) |
| 119 | `next_deposit_seq`, `deposit_head`, `next_redeem_seq`, `redeem_head` | `u64` ×4 | FIFO sequences and heads ([§5.8](#58-public)) |
| 151 | `fees_in_total`, `fee_take_total`, `claims_paid_total` | `u64` ×3 | Lifetime totals |
| 175 | `fulfil_halted` | `bool` | Set when the NAV-move guard trips ([§7](#7-price-safety)) |
| 176 | `last_refresh_ts`, `last_refresh_slot` | `i64`, `u64` | |
| 192 | `income_total`, `inflow_nav` | `u64` ×2 | ADR 0017 |
| 208 | `claim_day_buckets` | `[u64; 31]` | Claim payments per UTC day over the last 31 days (ADR 0019) |
| 456 | `claim_day_anchor` | `i64` | |
| 464 | `deposited_assets_total`, `minted_shares_total`, `redeemed_shares_total`, `redeemed_assets_total` | `u64` ×4 | Lifetime capital counters |
| 496 | `books_opened` | `u32` | `AgencyBook`s opened on this reserve (ADR 0036) |
| 500 | `guarantees_created` | `u64` | Guarantees ever registered: `Σ book.next_agency_seq` |
| 508 | `closed_history_root` | `[u8; 32]` | Fold of every reclaimed record's final hash (§5.9) |
| 540 | `closed_history_count` | `u64` | Records folded into it |
| 548 | `mutation_seq` | `u64` | `+= 1` on every guarantee mutation; carried by `GuaranteeState` |
| 564 | `new_cover_day_buckets`, `new_cover_day_anchor` | `[u32; 31]`, `u32` | ADR 0038 d2: new cover per UTC day over the last 31 days, in **whole reserve-mint units**, each addition rounded **up**; the anchor is a Unix day. The claim window's ring (one generic `roll_ring`). Recorded always; checked when `caps.max_new_cover_per_period ≠ 0` |
| 556 | `nav_guard_baseline` | `u64` | The NAV-move guard's baseline (ADR 0038 d4): `NAV_SCALE` at `init_reserve`; re-anchored only by a protocol-admin fill inside its `nav_bounds` and by `clear_fulfil_halt`; `refresh` never writes it (§7) |
| 692 | `unsolicited_total` | `u64` | Unsolicited money booked by `book_unsolicited` (kind `UNSOLICITED`), lifetime (ADR 0024; carved in layout pass 2.13) |
| 700 | `backstop_total` | `u64` | MUTAV backstops booked (kind `BACKSTOP`), lifetime (ADR 0022, ADR 0024) |
| 708 | `burned_surplus_shares_total` | `u64` | Surplus shares burned by `return_unsolicited`, lifetime (audit #5 R5P-4), so `minted_shares_total − redeemed_shares_total − burned_surplus_shares_total` reconciles with `shares_outstanding` |
| 716 | `unclaimed_shares` | `u64` | Shares of fulfilled deposits not yet claimed: `fulfil_deposits` adds, `claim_shares` subtracts (audit #5 F-P2-1). With the share mint's supply it is the holders' side of the inflow gate and makes invariant 5 checkable |
| 724 | `held_value_total` | `u64` | The asset slots' value at their haircut, as last valued (ADR 0041 d6, d8): what the coverage gate counts beside `brs_balance`. `0` with no slot. Carved from `_reserved` |
| 732 | `held_par_total` | `u64` | The asset slots' value at par, as last valued: what NAV and `max_tvl` count beside `brs_balance`. Carved from `_reserved` |
| 740 | `held_valued_at` | `i64` | When both totals were last valued. Both count `0` once `now − held_valued_at > R.max_value_age_secs`, and always while that setting is `0` (§4). Carved from `_reserved` |
| 748 | `_reserved` | `[u8; 372]` | Zeroed. Planned: phase-2 `InstantExitState` 88 and the buffer earmark 8, `pending_notices` 4, the ADR 0012 counters 16, the registry tree and root 64 (180), leaving 192. The three ADR 0041 fields above took 24 of the former 396 bytes |
| 1120 | `event_seq` | `u64` | Reserve event sequence (ADR 0036 decision 14a): `+= 1` per reserve event, in emission order; every reserve event carries it (§9). Appended after `_reserved` so the earmarks above and the R9 floor stay |
| 1128 | `event_hash` | `[u8; 32]` | Running hash of the reserve's events (decision 14b): `event_hash = sha256("mutav:events:v1" ‖ event_hash ‖ event_seq_le ‖ sha256(event bytes))`, where the event bytes are the self-CPI instruction data `emit_cpi!` sends: Anchor's event tag, the event discriminator and the Borsh body |
| 1160 | `_reserved_tail` | `[u8; 24]` | Zeroed |

**Built later, carved from the front of `_reserved`:** `pending_notices: u32` (claim notices, §3.12), `backstop_reimbursed_total: u64` (ADR 0012), `buffer_earmark: u64` (phase 2).

The pilot's `VaultState` (688 bytes) is gone with the pilot program ID; ADR 0019's removals still stand (`tesouro_*`, the cached `stable_assets`, the tumbling claim window, `late_payouts`, `income_take_total`).

### 3.3 Vault authority and token accounts

- **Vault authority**: PDA `["authority", reserve_config]`, no data. Owns every reserve token account and is the share mint's mint authority. It is never passed as a signer into an adapter CPI.
- **Share mint**: PDA `["share_mint", reserve_config]`, a classic SPL Token mint with 6 decimals, created by `init_reserve`. Mint authority and freeze authority are the vault authority; no pilot instruction uses the freeze authority (it keeps share-transfer gating, PC-32, possible without a new mint).
- **Token accounts** (each a PDA owned by the vault authority, so one issuer freeze does not trap every balance):

| Account | Seeds | Mint | Holds |
|---|---|---|---|
| `reserve` | `["reserve", reserve_config]` | BRS | The liquid reserve |
| `pending_deposits` | `["pending_deposits", reserve_config]` | BRS | Escrowed deposit requests |
| `pending_redemptions` | `["pending_redemptions", reserve_config]` | share | Escrowed redeem requests |
| `claims` | `["claims", reserve_config]` | BRS | Assets owed to investors on fulfilled redemptions |
| `locked_shares` | `["locked_shares", reserve_config]` | share | `LOCKED_MIN_SHARES` (10^7 base units, 10 shares) minted at `init_reserve` (ADR 0038 d1). Its **token authority is its own PDA**, not the vault authority, and only `init_reserve` signs for it, to create it: no instruction moves, burns or redeems these shares. 165 bytes, rent paid by `init_reserve`'s payer |
| `unsolicited` | `["unsolicited", reserve_config]` | BRS | Money sent to the reserve unasked, until the protocol admin books or returns it (ADR 0024). Created by `init_reserve`; untracked and outside NAV. In: `skim` (from `reserve`, `pending_deposits`, `claims`) and `classify_unsolicited` (from the income inbox). Out: `book_unsolicited` (to `reserve`) and `return_unsolicited` (to MUTAV's compliance account only, audit #5 R5T-2) ([§5.3b](#53b-unsolicited-money-and-backstops-adr-0024)) |

- **Income inbox** (ADR 0017): the vault authority's **associated token account** for `reserve_mint` under `reserve_token_program`, created idempotently by `init_reserve` (it succeeds if a third party created it first). It is the address MUTAV gives Nora for the monthly revenue share. It is **not tracked**: nothing in it counts toward `stable_assets`, NAV or coverage, and `refresh` does not read it. `sweep_income` (to `reserve`) and `classify_unsolicited` (to `unsolicited`, protocol admin, ADR 0024) are its only program exits; nothing is ever returned from it. `reserve` stays a PDA rather than the associated token account, so a mistaken send to the vault authority's "wallet" lands in the inbox, outside NAV.

TESOURO is held in each adapter's own staging/position accounts under the adapter's sub-authority ([§3.9](#39-asset-slots)), not by the vault authority.

**Per-asset accounts** (ADR 0041). A held asset slot (not built) uses three PDAs, each at `[prefix, reserve_config, mint]`: its state account (`"asset_state"`), the token account that holds the asset (`"asset_vault"`) and that asset's pending deposits (`"asset_escrow"`). `"asset_state"` is a live seed since ADR 0043: the external slot's state account is `["asset_state", reserve_config, "external"]` (§3.9). The other two prefixes stay reserved (§14.2). The external portion has no token account in the program: its assets sit in custody outside it, and the settlement asset reaches them only through the slot's pinned custody account (§5.7). Every account in the table above, and the income inbox, stays settlement-only.

### 3.4 `AgencyBook`

Seeds: `["book", reserve_config, agency_key]`. One per agency per reserve (ADR 0036 §2, reversing for verification only the removal of `AgencyExposure` by ADR 0019; there is still no per-agency cap). Created by `open_agency_book` (operator; a separate rent payer) with an explicit `init`, so a second open fails. Written by the five book writers of §4. **Never closed, never reallocated; an `agency_key` is never reassigned.** **256 bytes.**

`agency_key` is 16 bytes: `sha256("mutav:agency_key:v1" ‖ agency_id_32)[..16]`, computed off-chain by the operator platform from the agency's opaque 128-bit random id (golden vectors in Rust and TS). The program never derives it; it is an instruction argument.

| Off | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump` | `u8`, `u8` | |
| 10 | `agency_key` | `[u8; 16]` | The full key; every writer checks it against its argument (`ConstraintSeeds`) |
| 26 | `guarantee_count` | `u32` | Guarantees of this agency not `CLOSED` |
| 30 | `next_agency_seq` | `u32` | The next `agency_seq`: the agency's registrations so far. Monotonic, never reset, so a guarantee address is never reused. `u32`, the width of the seed (audit #4 L-4) |
| 34 | `remaining_cover_sum` | `u64` | Same delta as `VaultState.remaining_cover_total`, in the same instruction |
| 42 | `provisions_sum` | `u64` | Same delta as `VaultState.provisions` |
| 50 | `claims_filed_count` | `u32` | Claims filed against this agency's guarantees (`file_claim`) |
| 54 | `claims_paid_sum` | `u64` | Claim payments made (`pay_claim`, saturating) |
| 62 | `exposure_limit` | `u64` | ADR 0038 d3: `register_guarantee` and `finalize_cover_adjustment` refuse when `remaining_cover_sum + added > exposure_limit` (`AgencyExposureLimitExceeded`); `0` = off. May sit below the current exposure (stops new cover for the agency, touches nothing existing); never gates `file_claim`, `pay_claim` or a close. Set by `set_agency_exposure_limit` (protocol admin; a lowering at once) or, for a raise or a clear, a pending config change |
| 70 | `_reserved` | `[u8; 186]` | Zeroed |

The book lets an agency prove its list of guarantees complete, with the right totals, on any RPC and without trusting the operator: the guarantee addresses over `0..next_agency_seq` are exactly its guarantees, live or closed (a closed one matches a `GuaranteeFinalized` event), and the sums equal the book (ADR 0036 §5; client `verifyAgencyBook`). The book publishes the agency's count, remaining cover and provisions under an opaque key (ADR 0036 D2, K0); split books for small agencies (K2) are not built.

### 3.5 `Guarantee`

Seeds: `["guarantee", reserve_config, agency_key, agency_seq: u32 LE]` (ADR 0036). One per lease. `agency_seq` is assigned by the agency's book: `register_guarantee` requires `agency_seq == book.next_agency_seq` (`AgencySeqMismatch`). The account stores neither the key nor the reserve; the seeds bind both, and every context re-derives the address from the instruction arguments. The opaque lease id (`guarantee_id`) is carried only by `GuaranteeRegistered`; its uniqueness is kept by the operator platform (id → `(agency_key, agency_seq)`), not on-chain. Each `Guarantee` is the on-chain record of **one limited fiança onerosa** (ADR 0012); its ceiling, the **valor afiançado**, is `Σ legs[i].cover`, and the legs are **sub-limits** of that one ceiling. Created by `register_guarantee`; closed for rent by `close_guarantee_account` after the reserve's close delay (§5.9). **192 bytes.**

| Off | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump` | `u8`, `u8` | |
| 10 | `status` | `u8`: `ACTIVE = 0`, `CLOSED = 1`, `ENDING = 2`, `ENDED = 3`, `EXHAUSTED = 4` | [§3.5.1](#351-lifecycle). An unknown value fails closed (R1b) |
| 11 | `prev_status` | `u8` | The status before `close_guarantee` (for a later `reinstate_guarantee`, ADR 0020) |
| 12 | `close_reason` | `u8` | `CLOSE_RELEASED = 1`, `CLOSE_VOID = 2`; `0` while not closed |
| 13 | `end_reason` | `u8` | The product end reason (1–7) that set `liability_end_ts` |
| 14 | `flags` | `u8` | Bit 0 `G_FLAG_RETURNED` (the asset was returned: keys handed over or unit repossessed), bit 1 `G_FLAG_PENDING_ADJ` (a `PendingAdjustment` exists) |
| 15 | `open_claims` | `u16` | Filed, unpaid claims |
| 17 | `live_filings` | `u16` | `ClaimFiling` accounts not yet closed |
| 19 | `product_id`, `product_version` | `u16` ×2 | The product version it was registered under (§3.15). Immutable |
| 23 | `extensions` | `u16` | Extension accounts; `0` in v1 (the `"extension"` seed is reserved) |
| 25 | `agency_seq` | `u32` | Equals the seed |
| 29 | `legs` | `[Leg; 4]`, `Leg { cover: u64, paid: u64, provision: u64 }` (24 bytes each, leg *i* at `29 + 24·i`) | Leg id `n ∈ 1..=4` is `legs[n − 1]`; `0` or `> 4` fails `InvalidParameter`. Meaning and allowed claim categories come from the product's `legs[n − 1]`. For the rental product, leg 1 is the default leg (rent and charges in arrears) and leg 2 the exit leg (liquidated debts at the end of occupation) |
| 125 | `refs_root` | `[u8; 32]` | Merkle root of the salted lease documents (§3.5.3). Changed by `finalize_cover_adjustment` and `amend_refs` |
| 157 | `liability_end_ts` | `u32` | `0` until a liability end is recorded |
| 161 | `closed_at` | `u32` | `0` until `CLOSED` |
| 165 | `cover_anniversary_at` | `u32` | The first finalized adjustment's proposal time: anchor of the yearly windows (ADR 0032). `0` until then |
| 169 | `cover_adjusted_at` | `u32` | When the cover was last set: the registration time (ADR 0038 d6, #143), then the proposal time of each finalized adjustment |
| 173 | `end_recorded_day` | `u16` | UTC day the current liability end was recorded, `now / 86_400`, `0` until then (audit #5 L-P1-1): the claims tail never starts before the next UTC day. A day, not a second, so R9 keeps 16 bytes after the `payer_slot` earmark |
| 175 | `_reserved` | `[u8; 17]` | Zeroed. The last byte is earmarked for `payer_slot` (ADR 0036 §6) |

Timestamps are `u32` Unix seconds: every write is `u32::try_from(now)` (`MathOverflow` past 2106). `remaining_cover(g) = Σ (cover − paid)`, checked. `valor_afiancado(g) = Σ cover`; only `finalize_cover_adjustment` changes it after registration, and only upward (ADR 0032).

**Data minimization (ADR 0019, ADR 0036).** Only the reserve maths is on-chain: covers, payments, provisions, status and timestamps. Identifiers are opaque (`agency_key`, `agency_seq`, `guarantee_id` in an event only); every document is a salted leaf of `refs_root`, with the salts held by the operator. History lives in events: every mutation emits `GuaranteeState` with the whole 184-byte record and its `state_hash` (§9), so a reclaimed account can be rebuilt byte for byte.

**`state_hash`** = `sha256("mutav:guarantee:v1" ‖ reserve_config ‖ agency_key ‖ agency_seq_le ‖ data[8..192])`. The per-reserve creation index (`guarantees_created` at registration) is **not** in the preimage: the record does not store it and the account close could not recompute it; it is carried by `GuaranteeRegistered.creation_index`.

The ADR 0012 rental fields of the pilot design (`contract_cap_hash`, `landlord_mandate_hash`, `exoneration_effective_ts`, `keys_returned_ts`, `claims_tail_until_ts`) are not carved: the documents are leaves of `refs_root`, the end is `liability_end_ts` with `end_reason` and `G_FLAG_RETURNED`, and the tail is `max(liability_end_ts, (end_recorded_day + 1) × 86_400) + product.claims_tail_secs`.

#### 3.5.1 Lifecycle

ADR 0012 as generalised by ADR 0036 decision 1. `notify_exoneration` and `record_keys_returned` are one instruction, `record_liability_end(reason, ts)`, whose effect comes from the product's `end_reason_rules[reason]`: `END_BY_GUARANTOR_NOTICE` sets the end to `now + product.guarantor_notice_secs` (`ts` ignored), any other defined reason takes `0 < ts ≤ now`; whenever the end moves, `end_recorded_day = now / 86_400` (audit #5 L-P1-1: the tail starts no earlier than the next UTC day, so a backdated end cannot release the guarantee at once); `END_RETURNS_ASSET` sets `RETURNED`.

```text
ACTIVE | ENDING | ENDED          ── record_liability_end (end > now) ───────────────▶ ENDING
ACTIVE | ENDING | ENDED          ── record_liability_end (end ≤ now) ───────────────▶ ENDED
ACTIVE | ENDING | ENDED          ── pay_claim reaches the valor afiançado ──────────▶ EXHAUSTED
ENDING | ENDED                   ── close_guarantee(RELEASED), once now ≥ end + tail ▶ CLOSED
EXHAUSTED                        ── close_guarantee(RELEASED) ──────────────────────▶ CLOSED
ACTIVE                           ── close_guarantee(VOID), nothing ever paid ───────▶ CLOSED
CLOSED                           ── close_guarantee_account, after the close delay ─▶ (account closed; record in events)
```

| State | Meaning | New claims (`file_claim`) | Cover counted in `remaining_cover_total` | Leaves by |
|---|---|---|---|---|
| `ACTIVE` | The lease is running and the fiança is live | Yes | All remaining cover | `record_liability_end`, exhaustion, `close_guarantee(VOID)` |
| `ENDING` | An end is scheduled in the future (a guarantor notice: liable for `guarantor_notice_secs` more, LI 40 X) | Yes, until `liability_end_ts + claims_tail_secs`; accrual categories only up to `liability_end_ts` | All remaining cover | `record_liability_end` (an earlier end), exhaustion, `close_guarantee(RELEASED)` after the tail |
| `ENDED` | Liability has ended (keys returned, unit repossessed, or another defined reason) | As `ENDING` | All remaining cover | Exhaustion, `close_guarantee(RELEASED)` after the tail |
| `EXHAUSTED` | Total paid equals the valor afiançado: the fiança is extinguished (CC 823). `GuaranteeState` carries the status; there is no separate `GuaranteeExhausted` event | No (`GuaranteeNotActive`) | `0` (nothing remains) | `close_guarantee(RELEASED)` |
| `CLOSED` | Final | No | `0` | `close_guarantee_account` (rent reclaim, §5.9) |

- **No `ACTIVE → RELEASED`** (plan D26, strict ADR 0012). A lease that ends takes `record_liability_end`, then `close_guarantee(RELEASED)` once the claims tail has run (`ClaimsTailOpen` before). `VOID` is only for a registration reversed with nothing paid. Pilot runbooks that released an `ACTIVE` guarantee now record the end first.
- **The end only moves earlier.** A later `record_liability_end` sets `liability_end_ts = min(old, new)`; a later end is a no-op that still counts as a mutation (`mutation_seq`, events). `end_reason` changes only when the end moved. `RETURNED` may be set after the end.
- **The tail is the product's.** `claims_tail_until = max(liability_end_ts, (end_recorded_day + 1) × 86_400) + product.claims_tail_secs` (audit #5 L-P1-1: from the end, or from the day after it was recorded, whichever is later), from the immutable product version, so no config change shortens a running tail. `create_product` refuses `claims_tail_secs = 0`, since an ended guarantee could then never be released; `record_liability_end` keeps a `ClaimsTailNotSet` check as a second line.
- **Filed claims always stay payable.** No transition and no tail expiry stops `pay_claim` of a claim filed in time, and `close_guarantee` requires `open_claims == 0`.
- **EXHAUSTED is reached only by payment**, inside the `pay_claim` that brings `Σ paid` to `Σ cover`; that branch only writes, it never refuses.
- **Close, then reclaim.** A `CLOSED` guarantee keeps its account until `close_guarantee_account` (permissionless, after `close_delay_secs`, with no live filing and no pending adjustment) closes it to the rent collector. The record survives in events and in `closed_history_root` (§5.9).

#### 3.5.2 `PendingAdjustment`

Seeds: `["adjustment", guarantee]` (the guarantee's address: it lives at most the proposal lifetime). A proposed cover adjustment (ADR 0032 as moved by ADR 0036). Created by `adjust_cover` (a separate rent payer); closed to its stored `payer` by `finalize_cover_adjustment`, `cancel_cover_adjustment` or `close_guarantee`. Transient, so it has no `_reserved` (R9). **142 bytes.**

| Off | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump` | `u8`, `u8` | |
| 10 | `guarantee` | `Pubkey` | The guarantee it adjusts (audit #4 NEW-4) |
| 42 | `covers` | `[u64; 4]` | The proposed covers, by leg |
| 74 | `refs_root` | `[u8; 32]` | The proposed `refs_root` |
| 106 | `pending_at` | `u32` | When it was proposed |
| 110 | `payer` | `Pubkey` | Who paid the rent; it is returned there |

#### 3.5.3 Lease documents (`refs_root`)

The document layer is an off-chain spec versioned by `Product.ref_schema` (ADR 0036 decision 15, options A and C). Schema 1 (`REF_SCHEMA_V1`):

- **Document leaf** = `sha256("mutav:ref:v1" ‖ doc_type ‖ revision_le ‖ salt ‖ sha256(document))`; the salt is held by the operator.
- **Tree:** leaves sorted by `(doc_type, revision)`; each node is `sha256("mutav:ref-node:v1" ‖ min(a, b) ‖ max(a, b))` (sorted pair); an odd node is carried up. `refs_root` is the root.
- Rust test helpers and the client (`refLeaf`, `refsRoot`, `refProof`, `verifyRefProof`) share golden vectors; the client verifier opens one document against a guarantee's `refs_root`.
- `amend_refs` replaces the root without a cover change (an addendum, a correction, a beneficiary change, other; §5.2).
- **Contract-signature attestation** (`mutav.contract-signature.v1`, decision 15e): a fixed 129-byte data layout (little-endian, arrays unprefixed): the document leaf, `reserve`, `agency_key`, `agency_seq`, `doc_type`, `revision`, `signer_roles` (role bits only, never names or tax ids), `signed_at`, the signature `method` (Lei 14.063 classes) and `envelope_commitment = sha256("mutav:envelope:v1" ‖ salt ‖ sha256(e-signature evidence))`. The client encodes and decodes it with golden vectors; no attestation program is called yet (when to issue them is open, D13).

### 3.6 `ClaimFiling` *(derived)*

Seeds: `["filing", reserve_config, agency_key, agency_seq: u32 LE, notice_ref_hash]` (ADR 0036; the prefix is `"filing"`, not `"claim"`, because `"claim"` prefixes the live `"claims"` token-account seed, §14.2). One per claim notice, from filing to settlement. Created by `file_claim` (a separate rent payer), which books the provision; `pay_claim` releases it and records the payment; `settle_payout` records the settlement; `close_claim_filing` closes it to the rent collector after the reserve's close delay (§5.9). Its status makes payment **idempotent per notice**. It absorbs the former `Payout` account (ADR 0019). **160 bytes.**

| Off | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump` | `u8`, `u8` | |
| 10 | `leg` | `u8` | Leg id `1..=4`; anything else fails the version guard |
| 11 | `category` | `u8` | The guaranteed debt ([§3.13](#313-claim-categories)), a bit of the leg's `category_mask` |
| 12 | `status` | `u8`: `FILED = 0`, `PAID = 1`, `WITHDRAWN = 2`, `SETTLED = 3` | `WITHDRAWN`: released by the protocol admin's `withdraw_filing` (ADR 0038 d5), nothing paid; terminal, reclaimable like `SETTLED` |
| 13 | `flags` | `u8` | Bit 0 `PAYOUT_ADMIN_PATH`: paid with an `approve_claim` approval equal to the amount. Bit 1 `PAYOUT_BACKSTOP_REIMBURSEMENT`: reserved |
| 14 | `revision` | `u16` | `0` at filing; nothing in v1 changes it. `amend_claim` and `refile_claim`, which would increment it, are deferred to a later upgrade (none planned soon); corrections today: withdraw the filing and file again under a new notice reference. `approve_claim` must name it (ADR 0021 decision 8) |
| 16 | `provision` | `u64` | Booked by `file_claim`, released by `pay_claim` or `withdraw_filing` |
| 24 | `approved_amount` | `u64` | The exact amount the protocol admin approved. `0` = not approved |
| 32 | `filed_at`, `accrued_until_ts` | `u32` ×2 | `accrued_until_ts`: the latest date the debt relates to |
| 40 | `guarantee` | `Pubkey` | |
| 72 | `notice_ref_hash` | `[u8; 32]` | Keyed hash of the operator's claim-notice reference |
| 104 | `settlement_hash` | `[u8; 32]` | Commitment to the settlement (the PIX end-to-end id and the landlord's receipt, salted). Zero until settled |
| 136 | `approved_at` | `u32` | When `approve_claim` wrote `approved_amount`; `0` with it. An approval over the period cap pays from `approved_at` + the config delay; `veto_approval` clears both (ADR 0039) |
| 140 | `_reserved` | `[u8; 20]` | Zeroed |

`request_complete_ts` and `debt_calc_hash` are arguments of `file_claim` and fields of `ClaimFiled` only (event-only, ADR 0036); the paid amount, time and destination are in `ClaimPaid`. `filing_hash = sha256("mutav:filing:v1" ‖ reserve_config ‖ agency_key ‖ agency_seq_le ‖ notice_ref_hash ‖ data[8..160])` is the filing's final hash at reclaim.

### 3.7 `Payout` *(merged into `ClaimFiling`)*

Merged into `ClaimFiling` before the freeze (ADR 0019): the payment and settlement fields live on the filing (§3.6), `settle_payout` writes the filing, and the separate `["payout", guarantee, notice_ref_hash]` account is gone. The `"payout"` seed is retired and never reused (§14.2). The payout SLA (`late`, `payout_sla_secs`) is not in the program: it belongs to the operator platform (ADR 0019).

### 3.8 `DepositRequest` and `RedeemRequest`

Seeds: `["deposit", reserve_config, seq]` and `["redeem", reserve_config, seq]`, `seq: u64` taken from the reserve's `VaultState`. The layout is the pilot's; the request does not store its reserve (the seeds bind it; the 187-byte layout with a `reserve_config` field, plan §2.10, is defined but not wired). Rent is paid by the owner and returned to the owner on close.

**`DepositRequest`** (closed on `claim_shares` or the owner's `cancel_deposit`):

| Field | Type | Meaning |
|---|---|---|
| `version`, `bump` | `u8`, `u8` | |
| `reserve_config` | `Pubkey` | The reserve it queues in; equals the seed, checked by `has_one` and on every queue read (ADR 0033) |
| `owner` | `Pubkey` | |
| `seq` | `u64` | FIFO position |
| `assets` | `u64` | BRS escrowed |
| `shares_out` | `u64` | Set at fulfil |
| `nav_at_fulfil` | `u64` | |
| `requested_at`, `fulfilled_at` | `i64`, `i64` | |
| `status` | `u8` (`PENDING = 0`, `FULFILLED = 1`, `CANCELLED = 2`) | `CANCELLED`: parked by the admin's cancel, BRS still owed to the owner (ADR 0030) |
| `min_shares_out` | `u64` | *Carve (ADR 0019).* The owner's price limit: the fewest shares this request accepts (ADR 0023). `0` = no limit |
| `_reserved` | `[u8; 56]` | Earmarked: `asset_slot: u8`, the slot of the deposited asset, `0` = the settlement asset (ADR 0041), leaving 55 |

**`RedeemRequest`** — filled **whole**, at the NAV of the fill (ADR 0019). The partial fills of [ADR 0010](decisions/0010-partial-fills-at-queue-head.md) are a later carve.

| Field | Type | Meaning |
|---|---|---|
| `version`, `bump` | `u8`, `u8` | |
| `reserve_config` | `Pubkey` | The reserve it queues in; equals the seed, checked by `has_one` and on every queue read (ADR 0033) |
| `owner` | `Pubkey` | |
| `seq` | `u64` | FIFO position. Never changes |
| `shares` | `u64` | Shares escrowed in `pending_redemptions` by `request_redeem`. Immutable |
| `assets_out` | `u64` | BRS moved to `claims` at the fill, owed to the owner. `0` until filled |
| `nav_at_fill` | `u64` | NAV per share at the fill (`NAV_SCALE`) |
| `requested_at`, `filled_at` | `i64`, `i64` | `filled_at = 0` until filled |
| `status` | `u8` (`PENDING = 0`, `FILLED = 1`, `CANCELLED = 2`) | `CANCELLED`: parked by the admin's cancel, shares still owed to the owner (ADR 0030) |
| `shares_filled` | `u64` | *Carve (ADR 0019).* Shares burned by fills: `0` while pending, `shares` after the whole fill. The remainder is derived, `shares − shares_filled`, never stored |
| `min_assets_out` | `u64` | *Carve (ADR 0019).* The owner's price limit: the least BRS this request accepts (ADR 0023). `0` = no limit |
| `_reserved` | `[u8; 48]` | Zeroed. Holds the rest of the ADR 0010 partial-fill fields (18 bytes) without a migration |

Both are **187 bytes** including the discriminator, pinned in `constants.rs` (`DEPOSIT_REQUEST_SIZE`, `REDEEM_REQUEST_SIZE`).

- **Close rule:** a `PENDING` or `CANCELLED` request closes on the owner's `cancel_redeem` (shares back to the owner); a `FILLED` request closes on `claim_assets`. The admin's cancel never closes: it parks a `PENDING` request as `CANCELLED` (ADR 0030). A fill never closes the account, because it always leaves `assets_out > 0`.
- **Partial fills (ADR 0010, a later carve).** `shares_filled` is already a v1 field, written `= shares` on every whole fill. The first post-hackathon upgrade carves the rest (`assets_claimed: u64`, `fill_count: u16`, `last_fill_at: i64`, 18 bytes) from `_reserved`, adds a `PARTIALLY_FILLED` status constant and lets `claim_assets` collect between fills. The remainder `shares − shares_filled` and the claimable amount are derived, never stored, so a request live at that upgrade decodes as it is: a pending request with every share remaining, a filled one with none, and no stored remainder can disagree with `shares`. Until then a head that does not fit the budget stops the batch (§5.5).

### 3.9 Asset slots

*The external slot is built, inert (ADR 0043). The held and adapter kinds are not built (ADR 0042, ADR 0027). The pilot reserve has no slot (ADR 0018).* A reserve is one settlement asset (`reserve_mint`, the implicit slot 0) plus up to 8 **asset slots**. Each slot is described by its own PDA, never by an entry inside the reserve's config. `ReserveConfig` keeps only the count and the bitmap of enabled slots (`adapter_count`, `adapter_bitmap`: the names are kept, the meaning is asset slots of any kind; both `0` in the pilot; `MAX_ADAPTERS = 8`, the bitmap's width). Bit `k` is slot `k + 1`. A new slot starts inert, with caps 0 and inputs disabled; enabling it is a separate, delayed step (a loosening, [§8](#8-caps)).

**Slot kinds** (ADR 0041 decision 4). The slot account stores its kind as a `u8` constant (§14.2 R2). `0` names no kind. `ASSET_KIND_EXTERNAL = 3` is pinned; `HELD = 1` and `ADAPTER = 2` are suggested and are pinned when those kinds are built.

| Kind | What it is | How its value is known | Slot account | Rules | Status |
|---|---|---|---|---|---|
| **Held** | A token account the reserve owns, holding another asset directly. No CPI | Tracked units, valued by the program within bounds | `["asset_state", reserve_config, mint]` | ADR 0042 (accepted) | Not built |
| **Adapter** | A position reached through a pinned adapter program acting through its own capped sub-authority | Tracked units × a price the program reads and bounds | `["adapter_state", reserve_config, adapter_program_id]` | ADR 0002, ADR 0027 | Not built |
| **External** | Assets in custody outside the program | A value posted by the protocol admin and attested by a third party, within bounds | `["asset_state", reserve_config, "external"]` | ADR 0043 (accepted) | Built, inert until its parameters are set (`ExternalSlot`, below) |

**The gates with a slot.** `refresh`, `fulfil_deposits` and `fulfil_redeems` take the reserve's external slot as their first remaining account and value it (§5.8); a missing or wrong account is `AssetSlotMismatch`. This binary knows no other slot: a reserve whose `adapter_count` is above `1` is refused (`FeatureNotSupported`). `return_unsolicited` returns no foreign token while the count or any bitmap bit is not `0` (§5.3b).

**The external slot: `ExternalSlot`** (ADR 0043). **Built, inert until its parameters are set.** Seeds `["asset_state", reserve_config, "external"]`. The third seed is 8 bytes and a held slot's is a 32-byte mint, so the two kinds never share an address. One per reserve. Created by `add_external_slot`; written by the slot's instructions (§5.7), by the destination instructions of kind 5 and by a config change that carries an external-slot param (§5.1). Never closed. **384 bytes.** The assets sit in custody outside the program: the program never holds them and never signs for them. Every field zero is an inert slot: nothing counts and nothing can be sent.

| Off | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump` | `u8`, `u8` | |
| 10 | `kind` | `u8` | `ASSET_KIND_EXTERNAL = 3` |
| 11 | `slot` | `u8` | The slot number, `1`: bit `slot − 1` of `R.adapter_bitmap` |
| 12 | `flags` | `u8` | Bit 0 `EXTERNAL_RAISE_PENDING`: a change that can raise the value NAV counts is pending, and deposit fills wait for it (§5.1, §5.5). Any other bit fails the version guard |
| 13 | `reserve_config` | `Pubkey` | The reserve it belongs to |
| 45 | `value` | `u64` | The **booked value** of the external portion, in settlement base units: what was sent, less what came back, plus posted gains, less posted losses |
| 53 | `posted_at` | `i64` | When `value` was last posted. A move does not restart it, except the first move into an empty slot |
| 61 | `attestation_hash` | `[u8; 32]` | Hash of the attestation document the last post is based on. The program cannot check the document |
| 93 | `cap_bps` | `u16` | Bound: the value counts up to this share of total assets at par. `0` = nothing counts and nothing can be sent |
| 95 | `haircut_bps` | `u16` | Bound: cut from the counted value in the coverage gate only |
| 97 | `max_age_secs` | `u32` | Bound: a post older than this counts `0`. `0` = it never counts |
| 101 | `raise_period_secs` | `u32` | Bound: the window of `max_raise_per_period` |
| 105 | `max_raise_per_period` | `u64` | Bound: the most the posted value may be raised in one window, in base units. `0` = no raise |
| 113 | `markdown_bps` | `u16` | The emergency markdown (ADR 0041 d9): cut from the value in NAV and in the coverage gate. It rises at once and falls only after the config delay |
| 115 | `raise_window_start` | `i64` | Start of the current raise window |
| 123 | `raised_in_window` | `u64` | Gains activated in that window |
| 131 | `custody_account` | `Pubkey` | The one pinned custody token account (destination kind 5, §5.1). Default = none: nothing can be sent or returned |
| 163 | `pending_custody_account` | `Pubkey` | Proposed under the destination delay |
| 195 | `pending_custody_at`, `pending_custody_expires_at` | `i64` ×2 | When it may be activated (proposal + 48 h; `0` = none pending) and when the proposal expires (+ 72 h) |
| 211 | `sent_total`, `returned_total` | `u64` ×2 | Settlement asset sent to custody and received back, lifetime |
| 227 | `_reserved` | `[u8; 157]` | Zeroed. Above the R9 floor of 128 (§14.2); the size is a multiple of 32 |

- **What it counts** (§4): the booked value after the markdown, within the cap, and only while the post is fresh. The coverage gate's figure also takes the haircut.
- **The bounds** are written whole as `ExternalBounds { cap_bps, haircut_bps, max_age_secs, raise_period_secs, max_raise_per_period }`: `cap_bps ≤ 10_000`, `haircut_bps ≤ 10_000`, and a raise limit needs a window (`raise_period_secs ≠ 0` while `max_raise_per_period ≠ 0`).
- **Inert until set.** A new slot is usable only after the protocol admin sets, each through its delay with veto: the bounds (from zero every bound is a loosening, §5.1), `R.max_held_bps` and `R.max_value_age_secs` (loosenings, §8), and the custody account (`propose_destination(5)`, §5.1). No value is decided. The slot still needs an external audit before `cap_bps` leaves `0`.
- **Not built:** removing a slot. An unused slot is inert at cap `0`.

**Adapter slots.** An adapter is described by its own `AdapterState` PDA. The inline `AdapterEntry` array (8 × 177 bytes) was removed before the freeze. Per-adapter pinning (PC-27: deployed slot and upgrade authority), if adopted, goes in `AdapterState` too.

**`AdapterState` (design; built with the first adapter upgrade).** One PDA per adapter at `["adapter_state", reserve_config, adapter_program_id]`, created by `whitelist_adapter` and closed by `remove_adapter` (which requires a zero position). Its seed prefix is reserved now (§14.2), so no pilot PDA can take it. It holds the adapter's limits, price feed and position; `stable_assets = brs_balance + Σ adapter value`. `max_nav_move_bps` stays global in `Caps`: it guards NAV, not a price. `refresh` and the gated instructions pass each enabled adapter's `AdapterState`. Fields, all zero-safe (a zeroed account values nothing and allows nothing):

| Field | Type | Meaning |
|---|---|---|
| `version`, `bump` | `u8`, `u8` | As every account (§14.2 R1) |
| `reserve_config` | `Pubkey` | The reserve it belongs to |
| `adapter_program` | `Pubkey` | The adapter program it describes |
| `slot` | `u8` | Its bit in `ReserveConfig.adapter_bitmap`; the bit set means enabled |
| `sub_authority` | `Pubkey` | PDA `["adapter", reserve_config, program_id]` of the core program. Owns only this adapter's staging account |
| `asset_mint` | `Pubkey` | Position asset (e.g. TESOURO) |
| `cap` | `u64` | Maximum BRS-equivalent value allocated through this adapter |
| `allocated` | `u64` | Current BRS-equivalent value allocated |
| `max_share_bps` | `u16` | The most of `stable_assets` this adapter's value may be: `adapter value ≤ max_share_bps × stable_assets / 10_000` (ADR 0018). Zero means nothing may be allocated |
| `price_account` | `Pubkey` | The asset's on-chain price account |
| `max_staleness_secs` | `i64` | Staleness bound of that price ([§7](#7-price-safety)) |
| `max_deviation_bps` | `u16` | Deviation bound against `last_price` |
| `p0`, `t0`, `y_max_bps` | `u64`, `i64`, `u16` | Accrual ceiling `p0 × (1 + y_max)^((t − t0) / year)` |
| `units` | `u64` | Position held through the adapter, in the asset's base units |
| `last_price` | `u64` | Last bounded price (`PRICE_SCALE`) |
| `price_ts` | `i64` | Publish time of `last_price` |
| `_reserved` | `[u8; 64]` | |

The exact field order and the pinned size are set by the upgrade that builds it; this table fixes the content and the seeds.

### 3.10 `HolderState` *(removed)*

Removed before the freeze, with its `init_if_needed` in `request_deposit` and `claim_shares` (ADR 0019). A rule that needs to know whether a wallet holds shares reads the share balance. The phase-2 holding period needs a per-wallet stamp; it returns with phase 2 as a new account ([§13.2](#132-parameters-exitparams)). The `"holder"` seed is retired and never reused (§14.2).

### 3.11 `FeeReceipt` *(folded into `IncomeReceipt`)*

Folded into `IncomeReceipt` with `kind = FEE` (ADR 0019, [§3.14](#314-incomereceipt)). The seed `["fee", reserve_config, invoice_ref_hash]` keeps its prefix, so each invoice still counts exactly once.

### 3.12 `ClaimNotice`

Seeds: `["notice", …]` (prefix reserved, §14.2; the full seeds are fixed when it ships). Created by `flag_claim_notice` at the first missed-rent signal; closed by `close_claim_notice` (rent to the operator). It gates the redemption and deposit queues ([§5.4](#54-claims-and-payouts-operator)). **Built later**, before outside capital: not in the devnet binary (ADR 0019); the counter `VaultState.pending_notices` is carved with it.

| Field | Type | Meaning |
|---|---|---|
| `version`, `bump` | `u8`, `u8` | |
| `guarantee` | `Pubkey` | |
| `notice_ref_hash` | `[u8; 32]` | Same hash the later `ClaimFiling` uses |
| `flagged_at` | `i64` | |
| `_reserved` | `[u8; 64]` | |

### 3.13 Claim categories

Each claim names the debt it pays (ADR 0012), as a generic code (ADR 0035). Which leg may pay which category, and the rules each category carries, come from the guarantee's product version (§3.15): `file_claim` requires `category ≠ 0` and its bit set in `product.legs[leg − 1].category_mask` (`CategoryNotAllowed`), then applies the rule bits of `product.category_rules[category]`. The amount is always inside the valor afiançado, accessories included.

| Code | Constant | Debt (rental product, Lei 8.245/91) | Rental product v1: legs | Rule bits (rental product v1) |
|---|---|---|---|---|
| `0` | — | — | none | Never accepted (zero means off) |
| `1` | `CAT_UNPAID_OBLIGATION` | Rent until the keys are returned (art. 23 I) | 1, 2 | `RULE_ACCRUAL_WITHIN_LIABILITY` |
| `2` | `CAT_CHARGES` | Encargos passed to the tenant: condomínio, IPTU, utilities (arts. 23, 25) | 1, 2 | `RULE_ACCRUAL_WITHIN_LIABILITY` |
| `3` | `CAT_DAMAGE` | Damage beyond normal wear, proven against the move-in inspection (art. 23 III, V, VI) | 2 | `RULE_REQUIRES_RETURN` |
| `4` | `CAT_LEGAL_COSTS` | Court costs and attorney fees **owed by the tenant** (CC 822; LI 62 II) | 2 | — |
| `5` | `CAT_EARLY_TERMINATION` | Early-termination penalty (art. 4) | none in rental product v1 (excluded in the pilot; a later product version may allow it on leg 2 with `RULE_REQUIRES_RETURN`, §12 Q40) | — |
| `6` | `CAT_RECOVERY_COSTS` | Abandonment and repossession costs owed by the tenant (art. 66) | 2 | `RULE_REQUIRES_RETURN` |
| `7` | `CAT_OTHER` | Other tenant debts listed in the instrument | 1, 2 | `RULE_ACCRUAL_WITHIN_LIABILITY` |

- `RULE_ACCRUAL_WITHIN_LIABILITY`: when `liability_end_ts ≠ 0`, `accrued_until_ts ≤ liability_end_ts` (`AccruedAfterLiabilityEnd`).
- `RULE_REQUIRES_RETURN`: the guarantee has `G_FLAG_RETURNED` (`AssetNotReturned`).
- `debt_calc_hash ≠ 0` for every category, so every payment is tied to a liquidated amount (CC 821). Sub-limits per category live in the instrument; mutav-app enforces them.

### 3.14 `IncomeReceipt`

Seeds: `["income", reserve_config, income_ref_hash]` for an issuer statement (created by `sweep_income`, ADR 0017) and `["fee", reserve_config, invoice_ref_hash]` for a guarantee fee (created by `contribute_fees`, ADR 0009). `book_unsolicited` writes kinds `UNSOLICITED` and `BACKSTOP` at `["unasked", reserve_config, ref_hash]` (ADR 0024; its own seed since audit #5 R5P-7, so a booking and an issuer statement never block each other's reference), so a reference books once whatever its kind. The separate prefixes mean an invoice and a statement can never collide. Its existence makes each statement or invoice count exactly once. **Never closed, written once** at creation. **143 bytes.**

| Off | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump` | `u8`, `u8` | |
| 10 | `kind` | `u8`: `ISSUER_STATEMENT = 0`, `FEE = 1`, `UNSOLICITED = 2`, `BACKSTOP = 3` | All four are written and accepted (R1b); `2` and `3` by `book_unsolicited` (ADR 0024, layout pass 2.13) |
| 11 | `reserve_config` | `Pubkey` | The reserve it was booked to (ADR 0033) |
| 43 | `ref_hash` | `[u8; 32]` | Commitment to the issuer's statement, the fee invoice, the unsolicited transfer's signature, or the founders' backstop decision record. Each kind hashes a domain-separated input (`"mutav:income:"`, `"mutav:invoice:"`, `"mutav:unsolicited:"`, `"mutav:backstop:"`), so one kind's reference never takes another's receipt under the shared `"income"` seed (audit #5 R5P-7; the forms are in the incident-response runbook, *Reference hashes*) |
| 75 | `period` | `u32` | The statement's month, `YYYYMM`. `0` for a fee |
| 79 | `gross`, `take`, `net` | `u64` ×3 | Amount received, MUTAV's take (fees only), net into `reserve` |
| 103 | `slot` | `u64` | |
| 111 | `_reserved` | `[u8; 32]` | Zeroed. An accepted exception to R9 (write-once; plan D11) |

### 3.15 `Product`

Seeds: `["product", product_id: u16 LE, product_version: u16 LE]`. A guarantee type and version (ADR 0035), protocol-wide: no reserve in the seeds, since several reserves may back one product (`ReserveConfig.product_mask`). Created by `create_product` (protocol admin) in `DRAFT`; `activate_product` (protocol admin) moves it to `ACTIVE`; `retire_product` (protocol admin, pauser or a guardian) to `RETIRED`. `RETIRED → ACTIVE` does not exist: a change is a new version. **Immutable after creation** except `status` and `activated_at`, so a guarantee's rules never change under it. Never closed. **353 bytes.**

| Off | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump` | `u8`, `u8` | |
| 10 | `product_id` | `u16` | `1..=64`, from `ProtocolConfig.product_count` (version 1 only). `0` is never valid |
| 12 | `product_version` | `u16` | `1`, or the previous version + 1 (the previous account is passed in) |
| 14 | `kind` | `u8` | `≠ 0`. `PRODUCT_KIND_RESIDENTIAL_LEASE = 1` |
| 15 | `status` | `u8`: `DRAFT = 0`, `ACTIVE = 1`, `RETIRED = 2` | Only `ACTIVE` products register new guarantees; existing guarantees of a retired product keep filing and paying |
| 16 | `created_at`, `activated_at` | `i64` ×2 | |
| 32 | `legs` | `[LegRules; 4]`, `LegRules { meaning: u8, category_mask: u32, _reserved: [u8; 11] }` (16 bytes) | `meaning = 0`: leg unused (its cover must be 0). A used leg has a non-zero mask within `KNOWN_CATEGORIES`, bit 0 clear |
| 96 | `category_rules` | `[u8; 32]` | Indexed by category code: `RULE_*` bits; `0` for a category in no mask |
| 128 | `adjust_enabled` | `u8` | Cover adjustments allowed (ADR 0032) |
| 129 | `adjust_interval_secs`, `adjust_window_secs`, `adjust_delay_secs`, `adjust_proposal_lifetime_secs` | `i64` ×4 | When enabled: `0 < window ≤ interval`; `delay ≥ 24 h`; `delay < lifetime ≤ window`; `lifetime + 30 d ≤ 60 d` (the claim cooldown still runs ≥ 30 days past any finalize). All `0` when disabled |
| 161 | `claims_tail_secs` | `i64` | `1 s ≤ tail ≤ 3 years` (a zero tail could never release an ended guarantee; ADR 0035 amendment 2026-12-15). Until Q35 (§12) sets the value, no product can be created outside devnet and the demo, which use 365 days |
| 169 | `payment_term_secs` | `i64` | `≤ 365 d`. Disclosure only (principal pagador, §2.2) |
| 177 | `guarantor_notice_secs` | `i64` | `≤ 365 d`; `> 0` if any end reason uses `END_BY_GUARANTOR_NOTICE` |
| 185 | `terms_hash` | `[u8; 32]` | The product's contract template, or zero |
| 217 | `end_reason_rules` | `[u8; 8]` | Indexed by end reason (1–7; slot 0 is 0): `END_DEFINED`, `END_RETURNS_ASSET`, `END_BY_GUARANTOR_NOTICE` (not both of the last two). At least one slot has `END_DEFINED` |
| 225 | `ref_schema` | `u8` | The `refs_root` leaf format (§3.5.3), `REF_SCHEMA_V1 = 1` |
| 226 | `_reserved` | `[u8; 127]` | Zeroed. One byte below the 128-byte singleton floor: accepted, because the account is never carved in place (a new rule is a new version) |

**Rental product v1** (`product_id = 1`, version 1, kind 1; plan D10): leg 1 meaning 1 (default), mask cat 1, 2, 7; leg 2 meaning 2 (exit), mask cat 1, 2, 3, 4, 6, 7; legs 3 and 4 unused; adjustments on with interval 365 d, window 30 d, delay 48 h, lifetime 30 d; `claims_tail_secs` 365 d; `payment_term_secs` 0; `guarantor_notice_secs` 120 d (LI 40 X); end reason 1 `END_DEFINED | END_RETURNS_ASSET` (keys returned or repossessed), 2 `END_DEFINED | END_BY_GUARANTOR_NOTICE` (exoneration notice); `ref_schema` 1.

---

### 3.16 `OperatorKey`

Seeds: `["operator_key", key]` (audit #5 AV-P2-2, decision b1). A permanent marker that `key` has been the operator, or a proposed operator, of some reserve. Created, if absent, by `init_reserve` (the operator; its payer pays) and `propose_operator` (the proposed key; a `payer` signer, the admin vault, pays); created the way Anchor `init` does, so a pre-funded address does not block it. **Never closed, never rewritten.** It exists when this program owns the address: a system-owned address, funded or not, is no marker. **70 bytes.**

| Off | Field | Type | Meaning |
|---|---|---|---|
| 8 | `version`, `bump` | `u8`, `u8` | |
| 10 | `key` | `Pubkey` | The marked key |
| 42 | `first_reserve_index` | `u32` | The reserve that first named it |
| 46 | `created_at` | `i64` | |
| 54 | `_reserved` | `[u8; 16]` | Zeroed (R9) |

## 4. Invariants and formulas

In this binary (no phase 2; ADR 0018, ADR 0019, ADR 0041). With no slot, `held_par = held_haircut = 0` and every figure is the settlement-only one:

```text
held_par, held_haircut = S.held_par_total, S.held_value_total                      // if R.max_value_age_secs ≠ 0 and now − S.held_valued_at ≤ R.max_value_age_secs
                       = 0, 0                                                      // otherwise, and always with no slot (ADR 0041 d6, d8)
total_assets       = brs_balance + held_par                                        // every asset at par: NAV, max_tvl
stable_assets      = brs_balance + held_haircut                                    // every asset at its haircut: the coverage gate, surplus, mode
                     // internal accounting; computed at every gate (only the slot totals are cached)
                     // excludes pending_deposits_total and claimable_assets_total
remaining_cover(g) = Σ_{i=1..4} (g.legs[i].cover − g.legs[i].paid)
remaining_cover_total = Σ_{g.status != CLOSED} remaining_cover(g)                 // ADR 0012: every open state
unprovisioned      = max(0, remaining_cover_total − provisions)
c_eff              = max(R.coverage_ratio_bps, P.min_coverage_ratio_bps)            // ADR 0033 §5: never below the protocol floor
coverage_required  = max(ceil(c_eff × remaining_cover_total / 10_000),             // ADR 0016
                         provisions + min(stress_buffer, unprovisioned))           // stress_buffer = caps.stress_buffer; ADR 0022, saturating
surplus            = max(0, stable_assets − coverage_required)                     // capital above required coverage
free_capital       = surplus
settlement_floor   = max(ceil((10_000 − R.max_held_bps) × (brs_balance + slot.value) / 10_000), // §8; after a fill or a move out, on the booked value, rounded up
                         provisions + caps.max_claim_per_period)                   // saturating; never read by pay_claim
liquid_budget      = max(0, brs_balance − provisions)                              // liquid BRS a redemption fill may use; the settlement floor is checked after the fill (§8)
net_assets         = total_assets − provisions                                     // saturating at 0
NAV/share          = net_assets / shares_outstanding                               // pending deposits and redemptions excluded
```

**The external slot's counted value** (ADR 0043; §3.9). Valuing the slot computes:

```text
fresh            = slot.max_age_secs ≠ 0 and now − slot.posted_at ≤ slot.max_age_secs
marked           = floor(slot.value × (10_000 − slot.markdown_bps) / 10_000)
cap_limit        = floor(brs_balance × slot.cap_bps / (10_000 − slot.cap_bps))     // no limit at cap_bps = 10_000
counted_par      = fresh ? min(marked, cap_limit) : 0
counted_haircut  = floor(counted_par × (10_000 − slot.haircut_bps) / 10_000)
```

and writes `S.held_par_total = counted_par`, `S.held_value_total = counted_haircut` and `S.held_valued_at = now`.

- `cap_limit` is the largest value that is at most `cap_bps` of total assets at par, where total assets are the settlement balance plus the counted value itself.
- Every division rounds down, against the counted value, and the sums saturate. Valuing never fails: a stale, marked-down or zero slot counts less or nothing and never makes another valuation revert (isolation).
- **Who values the slot:** `refresh`, `fulfil_deposits` and `fulfil_redeems`, which take the slot as their first remaining account (§5.8), and every instruction that changes the slot (§5.7, and an activated config change with an external-slot param, §5.1). The other gates (`register_guarantee`, `adjust_cover`, `finalize_cover_adjustment`, `request_redeem`, `clear_fulfil_halt`) read the stored totals under the age rule above. **`pay_claim` reads and writes none of it.**
- **Two ages.** `slot.max_age_secs` bounds the post; `R.max_value_age_secs` bounds the stored totals. Between two valuations the cap is not applied again, and a post that has gone stale still counts, for at most `max_value_age_secs`, until anyone calls `refresh`.

**Later terms** (not in this binary). A held slot (ADR 0042) and an adapter slot (ADR 0027, valued at its bounded price) add to the same two totals when they are built: at par for NAV, and at each asset's haircut in the coverage gate (§3.9, §7; ADR 0041). With phase 2, the buffer earmark is carved back into `VaultState` and two formulas gain an earmark term:

```text
free_capital       = surplus − earmark_eff                                         // = max(0, stable_assets − coverage_required − earmark_eff)
liquid_budget      = max(0, brs_balance − provisions − earmark_eff)
```

**Effective earmark** (ADR 0011; **phase 2 only**, a later carve, not in the pilot layout). The buffer earmark is BRS inside `reserve` that is reserved out of surplus for the phase-2 instant exit ([§13.3](#133-the-buffer-earmark)). It still counts in `stable_assets` and `net_assets`, so it backs coverage, and `pay_claim` can always spend it. It only reduces the surplus that can leave through the redemption queue or back new guarantees. Every instruction that reads `free_capital` computes it inline:

```text
earmark_eff  = 0                                    if feature_flags & INSTANT_EXIT == 0
             = 0                                    if the instruction holds the queue head and it is starved:
                                                       now − head.requested_at > exit.buffer_release_after_secs > 0
             = min( state.buffer_earmark,           // stored level
                    surplus,                        // never more than the surplus
                    max(0, brs_balance − provisions) )  // must be liquid, after filed claims
```

- **No headroom term in the gates.** The headroom (`exit.buffer_headroom_bps`) applies only to instant-exit availability and to funding ([§13.5](#135-instructions)). A term that falls with surplus would let every outflow re-derive a smaller earmark, so the queue and new guarantees could consume the earmark step by step. With this formula, every gated outflow or new liability is bounded by `free_capital` computed **before** it, which leaves `surplus_after ≥ earmark_eff_before`, so the earmark is unchanged (invariant 16). Only ungated events lower it: claim payments and filed provisions (through the liquidity term), price mark-downs (through the surplus term), the starvation release and an explicit defund.
- **The queue head** is the `RedeemRequest` at `seq == redeem_head` that is still `PENDING`, after skipping dead seqs ([§5.5](#55-investor-capital-async), [§5.8](#58-public)). Only instructions that receive the head apply the starvation term: `fulfil_redeems`, phase-2 `release_starved_buffer`, and phase-2 `instant_redeem` / `quote_instant_redeem` whenever the queue is non-empty. `register_guarantee` and `allocate` do not; `release_starved_buffer`, cranked by mutav-app, is the canonical path that stores the release.
- **Ratchet:** `state.buffer_earmark := earmark_eff`. In phase 2, applied only by instructions that already read the price and `free_capital`: `register_guarantee`, `fulfil_redeems`, `allocate`, `deallocate`, `refresh`, and in phase 2 `instant_redeem`, `fund_exit_buffer`, `defund_exit_buffer`, `release_starved_buffer`. Every other instruction (`pay_claim`, `approve_claim`, `file_claim`, `settle_payout`, `contribute_fees`, `sweep_income`, `record_liability_end`, `amend_refs`, `close_guarantee`, the reclaim instructions, `fulfil_deposits`, `flag_claim_notice`, `close_claim_notice`, `advance_queue_head`, `request_*`, `cancel_*`, `claim_*`) neither reads nor writes `buffer_earmark` and so needs no price for it. This is safe because `earmark_eff` is recomputed on every read.
- The pilot binary has no earmark: it was removed before the freeze (ADR 0019), so `free_capital = surplus` and `liquid_budget = brs_balance − provisions` by construction. Phase 2 carves `buffer_earmark` (8 bytes) into `VaultState`, adds this function and the instructions that raise the stored level. With `INSTANT_EXIT` clear the function returns `0`, so clearing the flag releases any earmark at once.
- **`pay_claim` never reads or writes `buffer_earmark`.** The liquidity term clamps the effective earmark after a claim payment, and the next ratcheting instruction stores it. Phase 2 therefore needs no change to the claim path.
- The stored level only moves down through the ratchet, `instant_redeem`, `defund_exit_buffer` and `release_starved_buffer`. It moves up only through the phase-2 `fund_exit_buffer`.

**Share conversion** (virtual offset `V = 10^k` with `k = 0`, so `V = 1`; decided 2026-10-06, [§12 Q20](#12-open-questions)). With the 6-decimal share mint, one share is worth 1 BRS at launch. No seed deposit is minted at `init_reserve`. A larger offset is not needed against first-depositor inflation: NAV uses internal accounting and ignores direct token transfers (invariant 1), so only the operator's `contribute_fees` and `sweep_income` (ADR 0017) can raise `net_assets` without minting shares, and deposits are allowlisted and fulfilled by the protocol admin. At `V = 1` an inflation attempt is never profitable for the attacker.

```text
shares_for(assets) = floor(assets × (shares_outstanding + V) / (net_assets + 1))     // deposit: round down
assets_for(shares) = floor(shares × (net_assets + 1) / (shares_outstanding + V))     // redeem: round down
```

**Invariants** (asserted in tests after every instruction):

1. `stable_assets` and `total_assets` use only tracked balances (and, once adapters exist, their bounded prices), never raw token balances or unverifiable inputs. The one bounded exception is the external slot's posted value (ADR 0043; invariants 38 to 45).
2. For every guarantee and every leg: `paid ≤ cover` and `provision ≤ cover − paid`; an unused leg of the product has `cover = 0`. These hold with several open filings on one leg too, because a payment pays exactly its own filing's provision (§5.4 `pay_claim` rule 2, ADR 0021), never cover another open filing has provisioned.
3. `remaining_cover_total = Σ remaining_cover(g)` over guarantees that are not `CLOSED`; `provisions = Σ` open `ClaimFiling.provision`.
4. Token-account balances are at least the tracked amounts: `reserve ≥ brs_balance`, `pending_deposits ≥ pending_deposits_total`, `claims ≥ claimable_assets_total`, `pending_redemptions ≥ pending_redeem_shares`. The income inbox tracks nothing, so all of its balance is untracked until `sweep_income` moves a statement into `reserve` (ADR 0017).
5. `share_mint.supply + unclaimed_shares ≤ shares_outstanding`, where `unclaimed_shares = Σ shares_out` of fulfilled, unclaimed deposits; the difference is the shares holders burned themselves with the token program, which stay in `shares_outstanding` (a burn never moves NAV; audit #5 F-P2-1). Shares escrowed in `pending_redemptions` are still minted, so they stay in `shares_outstanding` until a fill burns them (see §12, NAV denominator).
6. A provision reduces NAV only. It never reduces `stable_assets`, so nothing is counted twice against coverage: a filed-but-unpaid claim is already inside `remaining_cover_total`. `coverage_required` is never below `provisions` (ADR 0016): at `c ≥ 1` this always holds through the ratio term; below 1 the provisions term keeps filed claims fully covered.
7. Paying a claim reduces `stable_assets` and `remaining_cover_total` by the same amount `a`, and releases its provision. While the ratio term binds, `surplus` changes by `(c − 1) × a` (up to rounding): unchanged at `c = 1.0`, higher above it, and lower below it. Below 1 a claim payment can therefore move the reserve into under-coverage; it is still never refused (§5.4 rule 7), and the next `refresh` records the mode (ADR 0016). The payment amount `a` may differ from the filing's provision (ADR 0014: `pay_claim` releases the filing's whole provision and may pay up to that provision plus the leg's unprovisioned cover). The result still holds: while the ratio term binds, provisions do not enter `coverage_required`, so only `a` moves `stable_assets` and `remaining_cover_total`, whatever provision is released (the property test `claim_payment_moves_surplus_by_c_minus_one` takes the provision equal to `a`, the common case).

**Redemption-queue invariants** (whole fills, ADR 0019):

8. `Σ shares` over `PENDING` `RedeemRequest`s `= pending_redeem_shares`.
9. `Σ assets_out` over `FILLED`, unclaimed `RedeemRequest`s `= claimable_assets_total`.
10. **Strict FIFO.** No request is filled while a request with a lower seq is still `PENDING`. `redeem_head` is at or below the lowest `PENDING` seq; every seq between them passes the skip proof of `advance_queue_head` ([§5.8](#58-public)).
11. A request is filled whole or not at all: a `FILLED` request has burned all of its `shares` and has `assets_out > 0`.
12. Every fill is priced at the NAV of that fill and rounds in the reserve's favour, so a fill never lowers NAV per share at the conversion price `(net_assets + 1) / (shares_outstanding + V)`. Against the true pro-rata value the virtual offset leaves a bias of less than one base unit per fill: below NAV 1 a redemption can pay up to one base unit more than `shares × net_assets / shares_outstanding`, and above NAV 1 a deposit can cost the holders who stay up to one share unit's worth; this is the offset of §12 Q20, not a rounding direction (property tests `redemption_overpay_is_sub_unit`, `deposit_dilution_is_under_one_share_unit`). Every fill satisfies `assets ≤ budget` at the time of the fill.

In the devnet binary, a `PENDING` request has `shares_filled = 0` and a `FILLED` one `shares_filled = shares`, so `Σ (shares − shares_filled) = pending_redeem_shares`. With the ADR 0010 carve (partial fills at the head, later; the remainder `shares − shares_filled` is derived), 8–11 become: `Σ (shares − shares_filled) = pending_redeem_shares`; `Σ assets_claimable = claimable_assets_total`; at most one request is partially filled, and it is the head; `shares_filled ≤ shares` until a cancel; a partial fill also satisfies `assets ≥ caps.min_fill_assets` and leaves a remainder worth at least `caps.min_request`.

**Earmark invariants** (ADR 0011; **phase 2 only**, tested when the earmark is carved; the pilot binary has no earmark):

13. `0 ≤ earmark_eff ≤ buffer_earmark`; `earmark_eff ≤ surplus`; `earmark_eff ≤ brs_balance − provisions` (saturating); `earmark_eff = 0` whenever `INSTANT_EXIT` is clear.
14. `pay_claim` reads neither `buffer_earmark` nor any instant-exit state. The property test that `pay_claim` is never refused by the coverage gate also fuzzes a non-zero earmark with the flag set.
15. In under-coverage, `earmark_eff = 0` and `buffer_earmark` cannot increase.
16. **Gated changes never consume the earmark.** `register_guarantee`, every fill of `fulfil_redeems`, `allocate` and `deallocate` must fit in `free_capital` (or, for `allocate`, the liquidity check) computed **before** the change, so `earmark_eff` after the change equals `earmark_eff` before it, unless a starvation release applies. With an injected earmark `E` and the flag set, their capacity shrinks by exactly `min(E, surplus, brs_balance − provisions)`, and any number of sequential fills in one batch takes at most `surplus − earmark_eff` in total.
17. In the pilot: `feature_flags == 0` and there is no earmark, so `free_capital == surplus`.

**Lifecycle invariants** (ADR 0012 as generalised by ADR 0036; [§3.5.1](#351-lifecycle)):

18. **Coverage release by state.** A guarantee in `ACTIVE`, `ENDING` or `ENDED` contributes its full `remaining_cover(g)` to `remaining_cover_total`. Recording a liability end, or its passing, releases nothing. Cover enters `remaining_cover_total` only by `register_guarantee` or `finalize_cover_adjustment` (ADR 0032; a pending proposal adds nothing), and leaves it only by payment (`pay_claim`) or by `close_guarantee`. An `EXHAUSTED` guarantee contributes `0` because nothing remains; a `CLOSED` one contributes `0` by definition.
19. **The ceiling only rises, and only by a finalized adjustment.** Each leg's `cover` changes after registration only through `finalize_cover_adjustment`, which never lowers a leg (ADR 0032). `refs_root` changes only with it or through `amend_refs`, which moves no money and no cover. Always `Σ paid ≤ valor_afiancado(g)`.
20. `status == EXHAUSTED` exactly when `Σ paid == Σ cover` and the guarantee is not `CLOSED`. An `EXHAUSTED` guarantee has `open_claims == 0` and every provision at `0`.
21. `close_guarantee` succeeds only when `open_claims == 0` and one of these holds: the status is `ENDING` or `ENDED` and `now ≥ liability_end_ts + product.claims_tail_secs`; the status is `EXHAUSTED` (reason `RELEASED`); or the status is `ACTIVE`, the reason is `VOID`, and every leg has `paid == 0`. There is no `ACTIVE → RELEASED`.
22. A `ClaimFiling` whose category carries `RULE_ACCRUAL_WITHIN_LIABILITY`, on a guarantee whose `liability_end_ts` was set at filing, has `accrued_until_ts ≤ liability_end_ts`; one filed in `ENDING`/`ENDED` has `filed_at ≤ liability_end_ts + claims_tail_secs`; one whose category carries `RULE_REQUIRES_RETURN` was filed with `G_FLAG_RETURNED` set.
23. `liability_end_ts` is written only by `record_liability_end` and only moves earlier once set. `G_FLAG_PENDING_ADJ` is set exactly when the guarantee's `PendingAdjustment` account exists. `live_filings` equals the number of its `ClaimFiling` accounts not yet closed.

**Income invariants** (ADR 0017):

24. NAV and `stable_assets` rise from issuer income only through `sweep_income`, by exactly the swept amount; a transfer into the inbox or into `reserve` moves neither. `income_total = Σ IncomeReceipt.net` over receipts of kind `ISSUER_STATEMENT`.
25. With no outside transfers into `reserve`, `reserve.amount == brs_balance` after any sequence of pilot instructions (no drift).
26. `inflow_nav` is the sum, over every `contribute_fees` and `sweep_income` since the last re-anchor (a protocol-admin fill or `clear_fulfil_halt`, ADR 0038 d4), of `ceil(net × NAV_SCALE / shares_outstanding)` at that inflow (`0` while no shares are outstanding), saturating at `u64::MAX`.

**Claim-window invariant** (ADR 0019):

27. `Σ claim_day_buckets` sums **every** claim payment of the last 31 UTC days, approved or not ([ADR 0039](decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)): an approved payment is added to the bucket but not checked against the cap. After every **unapproved** `pay_claim` (`approved_amount ≠ amount`), that sum, this payment included, `≤ caps.max_claim_per_period`; an approved payment may take it above the cap, only from `approved_at` + the config delay, and unapproved payments are then refused until the window slides. Because the window slides by UTC day, the **unapproved** payments of **any 31 consecutive UTC days**, with the approved ones counted beside them, stay within the cap, and so do those of **any 30 × 24 h span** (which touches at most 31 UTC days); a 31 × 24 h span can touch 32 days. The former tumbling window allowed up to twice the cap across a boundary.

**Agency-book invariants** (ADR 0036 §4; per reserve, after every instruction; by construction, checked by the property suite and the governance watch, never at runtime):

28. Σ `AgencyBook.remaining_cover_sum` = `VaultState.remaining_cover_total`.
29. Σ `AgencyBook.provisions_sum` = `VaultState.provisions`.
30. Σ `AgencyBook.next_agency_seq` = `VaultState.guarantees_created`.
31. Σ `AgencyBook.guarantee_count` = `VaultState.active_guarantees`.
32. The number of books = `VaultState.books_opened`.

They hold because exactly six instructions write a book's sums, each with the same delta as `VaultState` in the same instruction (`set_agency_exposure_limit` and `activate_config_change` write only `exposure_limit`, ADR 0038 d3): `register_guarantee` (`next_agency_seq`, `guarantee_count`, `remaining_cover_sum` up), `finalize_cover_adjustment` (`remaining_cover_sum` up by the delta), `file_claim` (`provisions_sum` up, `claims_filed_count` up), `pay_claim` (`provisions_sum` and `remaining_cover_sum` down, `claims_paid_sum` up) `close_guarantee` (`remaining_cover_sum` down by the released cover, `guarantee_count` down) and `withdraw_filing` (`provisions_sum` down by the released provision, ADR 0038 d5). Every writer derives the book and the guarantee from the **same** `agency_key` argument, so a wrong book can only pair with a guarantee of that same agency (the same-key lint over the writer contexts). `pay_claim` writes the book with **saturating** subtractions and emits `AgencyBookDrift` on a clamp, so the book can never refuse a claim payment (plan D9); every other writer is checked. `EXHAUSTED` does not change `guarantee_count` (the count is "not `CLOSED`"). The reclaim instructions do not write books (the records are already at zero). **Enumeration:** for each agency, the guarantee PDAs over `0..next_agency_seq` are exactly its guarantees, live or closed (each closed one matched by a `GuaranteeFinalized`), and closed + live = `guarantees_created`.

**Event invariants** (ADR 0036 decision 14):

33. Every event of a reserve carries `event_seq`, and the reserve's events form a gap-free sequence `1, 2, …` in emission order; `VaultState.event_seq` is the last one. Every protocol-level event carries `config_seq`, gap-free on `ProtocolConfig.config_seq`. `RentWithdrawn` is the one unsequenced event (§9).
34. `VaultState.event_hash` equals the fold `h_n = sha256("mutav:events:v1" ‖ h_{n−1} ‖ n_le ‖ sha256(bytes_n))` over all reserve events from `h_0 = [0; 32]`, where `bytes_n` is event `n`'s self-CPI instruction data (event tag, discriminator, Borsh body). A reader replaying the events proves it saw all of them.
35. Every guarantee mutation increments `VaultState.mutation_seq` once and emits one `GuaranteeState` carrying the record after the change, its `state_hash`, the new `mutation_seq` and the agency book's totals after the change.
36. `VaultState.closed_history_root` equals the fold of `sha256("mutav:closed-history:v1" ‖ root ‖ account ‖ final_state_hash)` over every reclaimed record, in close order; `closed_history_count` is their number.
37. `shares_outstanding ≥ LOCKED_MIN_SHARES` and the `locked_shares` account holds exactly `LOCKED_MIN_SHARES`, from `init_reserve` on (ADR 0038 d1): no instruction moves, burns or redeems the locked shares, so the supply is never zero (ADR 0029's guard baseline across an empty supply is unreachable).

**Asset-slot invariants** (ADR 0041, ADR 0043):

38. With no slot, `held_par = held_haircut = 0` and `total_assets = stable_assets = brs_balance`: every figure is the settlement-only one.
39. `counted_haircut ≤ counted_par ≤ slot.value`: the coverage gate's figure is never above NAV's, and neither is above the booked value. Both are `0` while `cap_bps = 0`, `max_age_secs = 0`, the post is stale or `markdown_bps = 10_000`.
40. Valuing a slot never fails. A stale, marked-down or zero slot never makes `refresh`, a fill or any other valuation revert.
41. `pay_claim` reads and writes no slot account, no cached total and no settlement floor. No state of the slot refuses a claim payment.
42. A `move_to_custody` that succeeds leaves `total_assets` and NAV unchanged: the booked value rises by exactly the amount that left `reserve`, and all of it counts at par.
43. The booked value rises only by `move_to_custody` (the amount sent) and by an `ExternalGain` activated after its delay, within `max_raise_per_period` per window. It falls at once: by a posted loss, or by the amount a return brings back, floored at `0`.
44. `markdown_bps` rises at once and falls only through an `ExternalMarkdown` activated after its delay, and only while the markdown is still the one the proposal names.
45. The settlement asset reaches custody only by `move_to_custody`, and only into `slot.custody_account`, which changes only through the destination delay with veto (kind 5).

**Gated on `free_capital` (and `mode == Normal`):** `register_guarantee`, `adjust_cover`, `finalize_cover_adjustment`, `fulfil_redeems`, `allocate`, `deallocate` (with the under-coverage exception in [§6](#6-under-coverage-mode)); in phase 2, `fund_exit_buffer`.

**Never coverage-gated:** `pay_claim`, `approve_claim`, `file_claim`, `settle_payout`, `record_late_settlement`, `contribute_fees`, `sweep_income`, `fulfil_deposits`, `record_liability_end`, `amend_refs`, `close_guarantee`, `cancel_cover_adjustment`, the reclaim instructions, `flag_claim_notice`, `close_claim_notice`, investor `cancel_*` and `claim_*`, `refresh`, `advance_queue_head`, and of the external slot's instructions `add_external_slot`, `set_external_bounds`, `post_external_value`, `mark_down_external` and `return_from_custody`. `move_to_custody` has a coverage post-condition of its own (§5.7).

**Claim-notice gate** (ADR 0011; **built later**, before outside capital, with the notice instructions and the `pending_notices` carve; the devnet binary has no gate, ADR 0019): while `pending_notices > 0`, `fulfil_deposits` and `fulfil_redeems` (and in phase 2 `instant_redeem`) refuse with `ClaimNoticePending`, so nobody enters or leaves at a NAV that misses a known, unprovisioned loss. The gate never touches `file_claim`, `pay_claim` or any other claim-path instruction.

---

## 5. Instructions

Each instruction lists its signer, main accounts, arguments, rules (checked in this order) and effects. The devnet binary reads no price: the reserve is BRS only (ADR 0018, ADR 0019). Once adapters exist, every instruction that reads `stable_assets` requires a non-stale price for each adapter that holds value ([§7](#7-price-safety)), except `pay_claim`. Where an instruction below names an argument, account or rule that comes with a later carve (claim notices, adapters, phase 2), it says so; the devnet binary's arguments are those of the IDL.

Common account rules:
- `P` is `ProtocolConfig` (`["protocol"]`), `R` the `ReserveConfig` the instruction acts on (`["segment", index]`), `S` that reserve's `VaultState`. Every context checks each account against its seeds with the stored bump, `R.protocol == P` when both are passed, and `S.reserve_config == R`. Children of a reserve are derived under `R`.
- `u8` selectors taken as arguments (roles, close reasons, queues, destination kinds, end and amendment reasons) start at `1`; `0` and unknown values fail with `InvalidParameter`.
- Every instruction rejects a program-owned account whose `version` is above the binary's `PROGRAM_LAYOUT_VERSION`, or whose status, mode, leg or kind is unknown (`UnsupportedVersion`, §14.2 R1b).
- **Guarantee instructions** take `agency_key: [u8; 16]` and `agency_seq: u32` as their **first two arguments** and derive both the guarantee (`["guarantee", R, agency_key, agency_seq_le]`) and, where passed, the book (`["book", R, agency_key]`, with `book.agency_key == agency_key`, else `ConstraintSeeds`) from that one argument (§4).
- **Rent payer.** `open_agency_book`, `register_guarantee`, `adjust_cover` and `file_claim` take a separate `payer` signer for the new account's rent; `payer == R.operator` is refused (`InvalidParameter`). `contribute_fees` and `sweep_income` also take a `payer` signer, for the receipt's rent, and accept the operator there (founder decision, 2026-12-15).
- **N** marks a protocol-admin instruction that also takes the instructions sysvar (address-checked) and refuses `DurableNonceRefused` if **any** top-level instruction of the transaction is System `AdvanceNonceAccount` (ADR 0034 §3). The N list: `init_reserve`, `promote_reserve`, `set_protocol_config`, `set_reserve_config`, `create_product`, `activate_product`, `retire_product` (when the signer is the protocol admin), `propose_role`, `propose_admin`, `accept_admin`, `cancel_pending` (protocol admin), `set_guardians`, `revoke_pauser`, `propose_operator`, `cancel_pending_operator`, `unpause`, `propose_destination`, `cancel_pending_destination` (protocol admin), `set_allowlist_root`, `clear_fulfil_halt`, `approve_claim`, `fulfil_deposits`, `fulfil_redeems`, `add_external_slot`, `set_external_bounds`, `post_external_value`, `move_to_custody`, and the protocol admin's `cancel_deposit` / `cancel_redeem`. Not on fast-role or permissionless instructions (`pause`, `revoke_operator`, `retire_product` by the pauser or a guardian, `activate_pending_destination`, `mark_down_external`, `return_from_custody`).
- **Events.** Every event is emitted with `emit_cpi!` and carries `event_seq` (reserve events) or `config_seq` (protocol events) (§9, invariant 33). So `S` is writable in every instruction that emits a reserve event, including `approve_claim`, `settle_payout`, `record_late_settlement`, `adjust_cover`, `cancel_cover_adjustment`, `amend_refs`, `claim_shares` and `claim_assets` (plan D12 as built).
- **Owner, never delegate.** In every investor instruction the token account the program debits (`request_deposit`, `request_redeem`, phase-2 `instant_redeem`) must have `owner == signer`, `mint` equal to the configured mint and the token program equal to that mint's program; the program transfers or burns with the signer as owner authority only, never as an approved delegate.

### 5.1 Protocol, reserves, products and roles

#### `initialize_protocol(args)`

- **Signer:** the program's upgrade authority (checked against `ProgramData`), so no one can front-run initialization; a separate payer.
- **Accounts:** payer, upgrade authority, `ProgramData`, `P` (init), system program.
- **Arguments:** `admin` (the Squads vault), `pauser`, `fee_take_bps`, `min_coverage_ratio_bps`, `max_cover_adjust_bps_ceiling`, `rent_collector` (may be default = unset; D29).
- **Rules:** the upgrade authority matches; `admin` and `pauser` set and distinct (`InvalidParameter`, `RolesNotDistinct`); `fee_take_bps ≤ 3_000`, `1_000 ≤ min_coverage_ratio_bps ≤ 10_000`, `max_cover_adjust_bps_ceiling ≤ 5_000`.
- **Effects:** writes `P`; counts `0`; guardians empty. **Event:** `ProtocolInitialized`.

#### `init_reserve(args)` **N**

- **Signer:** protocol admin; a separate payer.
- **Accounts:** `P` (writable), `R` (init at `["segment", P.reserve_count]`), `S` (init), vault authority, `reserve_mint`, share mint (init), the token accounts of §3.3 (init), the income inbox (idempotent create), the treasury and payments token accounts, token, associated-token and system programs, instructions sysvar.
- **Arguments:** `reserve_index`, `jurisdiction`, `operator`, `mutav_capital_wallet`, `coverage_ratio_bps`, `caps` (`CapsInput`, §8), `product_mask`, `risk_band_min`, `risk_band_max`, `settle_grace_secs`.
- **Rules:** protocol admin; nonce; `reserve_index == P.reserve_count`; jurisdiction `A`–`Z`; the mint guard (6 decimals; for Token-2022, no `PermanentDelegate`, `TransferHook`, non-zero `TransferFee` or fee authority, `NonTransferable`, `DefaultAccountState = Frozen`, `ScaledUiAmount`, `InterestBearingConfig`, `Pausable`); the income inbox is the vault authority's associated token account (`InvalidIncomeSource`); the operator differs from the protocol admin and the pauser; the money accounts as in §2.1; the whole config passes `validate_reserve_config` (§8), with `close_delay_secs = 0`, `agency_root = 0` and `max_cover_adjust_until = 0`.
- **Effects:** `R` with `status_flags = SANDBOX`; `S` with `reserve_config`; `P.reserve_count += 1`. **Locked minimum shares** (ADR 0038 d1): creates `locked_shares` (§3.3), mints `LOCKED_MIN_SHARES` into it and moves `LOCKED_MIN_SHARES` reserve-mint base units from `locked_source` (a token account of the payer, who signs) into `reserve`, booked as a deposit at par: `brs_balance = deposited_assets_total = minted_shares_total = shares_outstanding = LOCKED_MIN_SHARES`; `nav_per_share = nav_guard_baseline = NAV_SCALE`. Accounts add `locked_shares` and `locked_source`.
- **Errors:** `Unauthorized`, `InvalidMint`, `UnsupportedMintExtension`, `InvalidParameter`, `RolesNotDistinct`, `InvalidIncomeSource`, `InvalidTreasuryAccount`, `InvalidPaymentsAccount`, `DurableNonceRefused`. **Event:** `ReserveInitialized` (full config snapshot, and `locked_shares`).

#### `promote_reserve()` **N**

- **Signer:** protocol admin. **Rules:** nonce; `SANDBOX` set and the operator set (`InvalidParameter`); `validate_reserve_config`. **Effects:** clears `SANDBOX`, so the reserve accepts new cover (ADR 0033 §7). **Events:** `ConfigUpdated` (`status_flags`, field 121), `ReservePromoted`.

#### `set_protocol_config(params)` / `set_reserve_config(params)` **N**

Sparse (ADR 0026), split from the pilot `set_config`.

- **`set_protocol_config`:** protocol admin; `params: Vec<ProtocolParam>` with `FeeTakeBps(u16)`, `MinCoverageRatioBps(u16)`, `MaxCoverAdjustBpsCeiling(u16)`, `ConfigDelaySecs(i64)` (ADR 0038 d7); 1 to 4 params, none twice (`DuplicateParam`); bounds as at `initialize_protocol`. **Events:** one `ProtocolConfigUpdated { field, old, new }` per changed field. A raised floor applies to every reserve at its next gate through `c_eff`; each reserve's cached `coverage_required` stays as it was until its next refresh or gate.
- **`set_reserve_config`:** protocol admin; accounts `P`, `R` (writable), `S`, the current treasury and payments accounts (address-checked, §2.1). `params: Vec<ReserveParam>`: the pilot's reserve variants (`CoverageRatioBps`, `FeatureFlags`, `MutavCapitalWallet`, the `Caps` fields, `StressBuffer`, `MaxQueueWaitSecs`, `MaxReinstateAge`, `MaxCoverAdjustBps`, `MaxCoverAdjustUntil`) plus `ProductMask(u64)`, `RiskBandMin(u8)`, `RiskBandMax(u8)`, `CloseDelaySecs(i64)`, `SettleGraceSecs(i64)`, `DisabledOps(u8)`. **The variants are append-only** (Borsh encodes the index; §14.4). Money accounts, the allowlist root, roles, pause and the fields fixed at `init_reserve` are not params.
  0. **Tightening only** (ADR 0038 d7): any param that loosens its field against the current value (the directions of §8) refuses the whole call with `LooseningNeedsDelay`; a loosening goes through `propose_config_change`. The same rule holds for `set_protocol_config`. `ReserveParam` appends `MaxNewCoverPerPeriod(u64)` and `MaxOpenProvisions(u64)`, then `MaxHeldBps(u16)` and `MaxValueAgeSecs(u32)` (ADR 0041: the settlement floor as its complement, and the maximum age of the cached slot totals; raising either is a loosening).
  1. `1 ≤ params.len() ≤ MAX_CONFIG_PARAMS` (26); no field twice (`DuplicateParam`).
  2. Apply, then check the **whole resulting reserve config against `P`** (`validate_reserve_config`, §8). `feature_flags & !SUPPORTED_FEATURES != 0` fails `FeatureNotSupported`.
  3. A change of `coverage_ratio_bps`, `max_nav_move_bps`, `stress_buffer` or `max_value_age_secs` needs `S.last_refresh_slot == now_slot` (`RefreshRequired`); `/admin` puts `refresh` first in the same transaction.
  - **Effects:** each param writes its field; `coverage_required` is recomputed with `c_eff`. **Events:** one `ConfigUpdated { field, old, new }` per changed field.
- **Errors:** `Unauthorized`, `UnsupportedVersion`, `InvalidParameter`, `DuplicateParam`, `FeatureNotSupported`, `RefreshRequired`, `InvalidTreasuryAccount`, `InvalidPaymentsAccount`, `MathOverflow`, `DurableNonceRefused`, `LooseningNeedsDelay`.
- **No income take** (ADR 0019, ADR 0026): field ids 17 and 106 stay retired. The settlement floor is stored again, as `max_held_bps` under the new id 126 (ADR 0041).

#### `propose_config_change(target, params)` **N** / `activate_config_change()` / `cancel_config_change()`

ADR 0038 d7 (#108): risk-reducing changes take effect at once; risk-increasing ones wait `config_delay_secs` and can be vetoed. The `adjust_cover` pattern, one slot per config.

**Outside the delay by design** (audit #5 NEW-P2-2, accepted by Julia 2026-12-09): `promote_reserve`, `set_allowlist_root` and `unpause` loosen what the operator or investors can do but take effect at once, as does an `init_reserve` at the loosest bounds followed by its promotion. **Except product activation** (decided by Julia 2026-12-09): `activate_product` waits `max(config_delay_secs, MIN_CONFIG_DELAY_SECS)` from the draft's `created_at` (`LooseningNeedsDelay`), since a new version's rules reach every reserve whose mask has its id; the pauser or a guardian vetoes by retiring the draft. The governance watch reports each one as HIGH (`ReservePromoted`, `AllowlistRootUpdated`, `Unpaused`, and `ProductCreated` so the veto has time, plus `ProductStatusChanged` to ACTIVE; [governance watch](security/governance-watch.md)).

- **`PendingConfigChange`** (transient, no `_reserved`, R9): seeds `["pending_config", target]`, `target` the `ReserveConfig` or the `ProtocolConfig`. `version`, `bump`, `target` (stored, so a watcher attributes it without an indexer), `ready_at: i64`, `expires_at: i64`, `payer`, `params: Vec<PendingParam>` (at most `MAX_PENDING_PARAMS = 8`), allocated at **622 bytes** (8 × 66 per param). `PendingParam` = `Reserve(ReserveParam)` | `Protocol(ProtocolParam)` | `AgencyExposureLimit { agency_key, limit }` (ADR 0038 d3) | `Guardian { slot, key, old }` | `RevokePauser { old }` (audit #5 NEW-P2-1; `old` is the key removed) | `ExternalGain { amount, attestation_hash }` | `ExternalBounds(ExternalBounds)` | `ExternalMarkdown { from, to }` (ADR 0043, the external slot), append-only. The one Borsh `Vec` and enum in an account (R2): transient, fixed allocation, never migrated.
- **`propose_config_change(target, params)`:** protocol admin, a separate rent payer; accounts `P` (writable, protocol log), `R`, `S` (writable, reserve log), `pending` (init), system program, instructions sysvar. `target` is `R` or `P` (else `InvalidParameter`); protocol targets take only `Protocol`, `Guardian` (`slot < 3`) and `RevokePauser`, and a `Guardian` or `RevokePauser` param must be the **only** param of its proposal (`VetoerChangeMustStandAlone`, audit #5 R5P-1: with one pending change per target, vetoers are removed one at a time and every other vetoer can veto each removal); reserve targets only `Reserve`, at most one `AgencyExposureLimit` and at most one external-slot param of each kind (`InvalidParameter`, `DuplicateParam`); `1 ≤ len ≤ 8`. **Role params** (audit #5 NEW-P2-1): removing or replacing a set guardian and revoking a set pauser take a vetoer away, so they wait here; `set_guardians`, `revoke_pauser` and `propose_role(ROLE_PAUSER)` refuse them (`LooseningNeedsDelay`). Each binds `old`, the key in place (the slot's key, the pauser; `RevokePauser.old` is never the default key), checked at propose and again at activation (`StaleRoleTarget`). A dry run applies the params to a copy and runs the config validation, so a change that could never activate is refused now. A param that tightens is accepted too and waits the delay like a loosening (only `set_*_config` and `set_agency_exposure_limit` apply tightenings at once); decoders show the value now as "from", reading the agency book for an exposure limit (audit #5 R5T-4). `ready_at = now + max(P.config_delay_secs, MIN_CONFIG_DELAY_SECS)`; `expires_at = ready_at + 72 h` (the role-handover window). A second proposal while one is pending fails on the existing account (Anchor "already in use"). **Event:** `ConfigChangeProposed { ready_at, expires_at, params }` (`ProtocolConfigChangeProposed` on the protocol log for a protocol target).
- **External-slot params** (ADR 0043; reserve targets only). `ExternalGain { amount, attestation_hash }` raises the slot's booked value by `amount` on a new attestation; `ExternalBounds(bounds)` writes the five bounds whole; `ExternalMarkdown { from, to }` lowers the emergency markdown.
  - **The slot is the first remaining account** of a proposal that carries one of them (`AssetSlotMismatch` when it is missing or wrong, §5.8): writable, in `propose_config_change`, `activate_config_change` and `cancel_config_change`.
  - **At the proposal** the params run on a copy of the slot, so a change that could not activate now is refused: a gain of `0`, bounds outside their limits or `to ≥ from` (`InvalidParameter`); a gain above what the raise limit leaves in the current window (`ExternalRaiseLimitExceeded`, so every raise on a slot whose limit is `0`); a `from` that is not the markdown in place (`ExternalMarkdownChanged`). **A proposal that can raise the value NAV counts** sets the slot's `EXTERNAL_RAISE_PENDING` flag: a gain, a lower markdown, or bounds with a higher `cap_bps` or `max_age_secs` than the ones in place (the haircut and the raise limit are not read by NAV). **`fulfil_deposits` refuses until the change is activated or cancelled** (`ExternalRaisePending`, §5.5). A reserve has one pending config change at a time, so clearing the flag never drops another raise. An expired proposal keeps the flag until anyone cancels it.
  - **At activation** every check runs again on the state of now. A gain: the raise limit over a **fixed window** (`raised_in_window + amount ≤ max_raise_per_period`; the window restarts at the first raise at or after `raise_window_start + raise_period_secs`), then `value += amount`, `posted_at = now` and the hash is stored. A lower markdown: only while `markdown_bps == from`, so a lowering proposed before a new markdown never undoes it. The flag is cleared and the slot is valued (§4). A raise that moves NAV beyond `max_nav_move_bps` halts fills at the next `refresh` or fill (§7).
  - **Events at activation:** `ExternalValuePosted` for a gain, `ExternalBoundsSet` when the bounds changed, `ExternalMarkdownSet { by: the protocol admin }` when the markdown changed, before `ConfigChangeActivated`.
  - **A cancel** of a proposal with a gain clears the flag. An expired proposal still holds the flag until someone cancels it, which anyone may do.
- **`activate_config_change()`:** anyone; accounts `P`, `R`, `S` (writable), the current treasury and payments accounts, the book of an `AgencyExposureLimit` param (optional), `pending` (closed to its `payer`), `payer`. `ready_at ≤ now < expires_at` (`ConfigChangeNotReady`, `HandoverExpired`); re-runs **every** check of `set_reserve_config` / `set_protocol_config` on the state of now (validation, refresh-in-slot, money accounts); the book must be the PDA of the param's `agency_key` (`ConstraintSeeds`). Role params: each `old` must still be in place (`StaleRoleTarget`); `RevokePauser` clears the pauser and the pending pauser; each `Guardian` sets its slot; the guardians are then checked against the admin and pauser of now and each other, and with a `Guardian` param the new key against its `OperatorKey` marker (its one remaining account, audit #5 AV-P2-2) (`RolesNotDistinct`, `InvalidParameter`). **Events:** one `ConfigUpdated` per changed field, `AgencyExposureLimitSet` for a limit, `PauserRevoked { by: admin }` and `GuardiansUpdated` for role params, then `ConfigChangeActivated` (or the `Protocol*` events).
- **`cancel_config_change()`:** the protocol admin, the pauser or a guardian (the veto; `Unauthorized` otherwise, the operator included), but not the vetoer a role param removes (`CannotVetoOwnRemoval`: a `Guardian` whose `old` is the signer and `key` is not, or a `RevokePauser` whose `old` is the signer; audit #5 NEW-P2-1); anyone once expired. Closes `pending` to its `payer`. **Event:** `ConfigChangeCancelled { by }` (`ProtocolConfigChangeCancelled`).

#### `set_agency_exposure_limit(agency_key, limit)` **N**

ADR 0038 d3. Protocol admin; accounts `P`, `R`, `S` (writable, event log), the book (writable, seeds from `agency_key`), instructions sysvar. A **lowering** of a non-zero limit, or a first limit from `0`, applies at once, even below the current exposure; raising a limit or clearing it to `0` is a loosening (`LooseningNeedsDelay`) and goes through `propose_config_change` with `AgencyExposureLimit`. Not a money writer: the Σ invariants are unchanged. **Event:** `AgencyExposureLimitSet { agency_key, old_limit, new_limit }`.

#### `create_product(args)` / `activate_product(id, version)` / `retire_product(id, version)`

ADR 0035; plan D10, D11, D14, D15.

- **`create_product`** **N**: protocol admin, separate payer; accounts `P` (writable), `product` (init at `["product", id, version]`), `previous` (required iff `version > 1`, at `["product", id, version − 1]`). Arguments: the fields of §3.15. Rules: `version == 1` ⇒ `product_id == P.product_count + 1` and `P.product_count < 64` (`ProductLimitReached`, checked before the id rule; audit #4 L-5); `version > 1` ⇒ `previous` exists; `kind ≠ 0`; at least one used leg; each used leg's mask non-zero, bit 0 clear, within `KNOWN_CATEGORIES`; unused legs mask 0; `category_rules[c] = 0` for every category in no mask and for `c = 0`, only `KNOWN_RULES` bits; the adjustment timings of §3.15; `0 < tail ≤ 3 years` (no product can be created until Q35 sets the tail, §12), term ≤ 365 d, notice ≤ 365 d; `end_reason_rules[0] = 0`, every slot within `KNOWN_END_BITS`, a non-zero slot has `END_DEFINED`, at least one slot has `END_DEFINED` (so every product's guarantees can end; ADR 0035 amendment 2026-12-15), `END_BY_GUARANTOR_NOTICE` needs a notice period, not both `END_RETURNS_ASSET` and `END_BY_GUARANTOR_NOTICE`; `ref_schema` known (`InvalidParameter` for every rule but the limit). Effects: `DRAFT`, `created_at = now`; `P.product_count += 1` for version 1. **Event:** `ProductCreated` (all rules).
- **`activate_product`** **N**: protocol admin; status `DRAFT` (`ProductNotActive`); `now ≥ created_at + max(P.config_delay_secs, MIN_CONFIG_DELAY_SECS)` (`LooseningNeedsDelay`, audit #5 NEW-P2-2; `retire_product` by the pauser or a guardian is the veto) → `ACTIVE`, `activated_at = now`. **Event:** `ProductStatusChanged`.
- **`retire_product`**: the protocol admin (**N**), the pauser or a guardian (`Unauthorized` otherwise); status not `RETIRED` (`InvalidParameter`) → `RETIRED`. **Event:** `ProductStatusChanged { by }`. A retired product registers nothing new; its guarantees keep filing, paying and closing.

#### `propose_role(role, key)` / `accept_role(role)` / `propose_admin(key)` / `accept_admin()` / `cancel_pending(role)`

Two-step handover of the protocol roles on `P` (ADR 0020, ADR 0034 §7). Never paused.

- **Role distinctness across reserves (audit #5 AV-P2-2, b1; replaces the plan 2.11c list of every `ReserveConfig`):** `propose_role`, `accept_role`, `propose_admin`, `accept_admin` and `set_guardians` take as remaining accounts the `OperatorKey` address (§3.16) of each new key (`set_guardians`: of each set slot, in slot order), and nothing else (missing, extra, out of order or not that key's PDA: `InvalidParameter`); a key whose marker exists (owned by this program) is refused (`RolesNotDistinct`), at propose and again at accept. The rule is stricter than "not an operator now": a key that was **ever** an operator or proposed operator of any reserve never takes a protocol role. O(1) in the number of reserves.

- **`propose_role`** **N**: protocol admin; `role == ROLE_PAUSER` (operator handovers use `propose_operator`); `key` checked as in §2; refused while an unexpired proposal waits (`HandoverPending`); refused while a pauser is set (`LooseningNeedsDelay`, after the key checks): a set pauser is first revoked through `propose_config_change` (audit #5 NEW-P2-1). Records `pending_pauser`, `expires_at = now + 72 h`. **Events:** `ProtocolConfigUpdated` (field 20), `ProtocolRoleProposed { role, key, ready_at: 0, expires_at }`.
- **`accept_role`**: signed by the pending pauser; `NoPendingHandover`, `Unauthorized`, `HandoverExpired`; re-checks the key. **Events:** `ProtocolConfigUpdated`, `ProtocolRoleAccepted { role, old, new }`.
- **`propose_admin`** **N**: protocol admin. `pending_admin`, `ready_at = now + 24 h`, `expires_at = ready_at + 72 h`. **Event:** `ProtocolRoleProposed { role: 3, ready_at, expires_at }`.
- **`accept_admin`** **N**: the pending admin; `now ≥ ready_at` (`HandoverNotReady`), `now ≤ expires_at` (`HandoverExpired`). Clears the pending pauser handover (a proposal by the old admin does not survive it); each reserve's pending operator stays. **Event:** `ProtocolRoleAccepted`.
- **`cancel_pending(role)`**: `ROLE_ADMIN` by the protocol admin (**N**), the pauser or a guardian; `ROLE_PAUSER` by the protocol admin only. **Event:** `ProtocolHandoverCancelled { role, key, by }`.

#### `propose_operator(key)` / `accept_operator()` / `cancel_pending_operator()`

The operator of one reserve, on `R` (ADR 0033 §6). `propose_operator` **N** (protocol admin; `P`, `R` writable): `key` set, distinct from the protocol admin and the pauser, not a guardian; `R.pending_operator`, `expires_at = now + max(config_delay_secs, MIN_CONFIG_DELAY_SECS) + 72 h`. `accept_operator` (the pending key; [ADR 0040](decisions/0040-accept-operator-waits-the-config-delay.md)): not before `expires_at − 72 h` (`HandoverNotReady`), not after `expires_at` (`HandoverExpired`); a new operator may not own the reserve's treasury or payments account (§2.1). `cancel_pending_operator` **N** when the protocol admin signs; a guardian may also sign it, as a veto, with no nonce check (not the pauser; ADR 0040, amended 2026-12-14). **Events:** `ConfigUpdated` (field 19 / 2), `RoleProposed`, `RoleAccepted`, `HandoverCancelled`, on the reserve's log.

#### `set_guardians(guardians)` **N**

- **Signer:** protocol admin, one step (ADR 0020), **filling empty slots only**: a call that removes or replaces a set guardian is `LooseningNeedsDelay`; that goes through `propose_config_change` with `Guardian` params, after the config delay and vetoable by the admin and every other vetoer, not by the guardian being removed (audit #5 NEW-P2-1). A set slot is not the protocol admin or the pauser and does not repeat another slot (`RolesNotDistinct`). **Events:** `ProtocolConfigUpdated` per changed slot (21–23), then `GuardiansUpdated`.

#### `propose_destination(kind)` / `activate_pending_destination(kind)` / `cancel_pending_destination(kind)`

ADR 0034 §7: a destination changes only after a delay that the pauser and the guardians can veto. Replaces the pilot's `set_payments_account` and `set_treasury_account`. Kinds: `DEST_PAYMENTS = 1` and `DEST_TREASURY = 2` (on `R`), `DEST_RENT_COLLECTOR = 3` and `DEST_COMPLIANCE = 4` (audit #5 R5T-2) (on `P`; `R` is still passed so the three instructions keep one account list), and `DEST_CUSTODY = 5` (ADR 0043): the custody account of the reserve's external slot, on its `ExternalSlot`, which the three instructions take as their **first remaining account**, writable (`AssetSlotMismatch` when it is missing or wrong, §5.8).

- **`propose_destination`** **N**: protocol admin; accounts `P`, `R`, `S` (writable), the new account, and `other_account`: the current other money account (kinds 1, 2), not read (kinds 3 and 5), the new key's `OperatorKey` marker `["operator_key", key]` (kind 4). Rules: kinds 1 and 2 take the money-account checks of §2.1 (mint, token program, not frozen, no delegate or close authority, not owned by the vault authority, the operator or `mutav_capital_wallet`, different from the other account); kinds 3 and 4 take any account that is not the default key and not owned by this program (`InvalidParameter`). Kind 4 also must be owned by the System program, so a wallet or a Squads vault and never a token account or another program's account; an address never funded reads as System-owned and is accepted, as for the rent collector (`InvalidParameter`); and it must never have been an operator key: `other_account` must be its marker address (`InvalidParameter`) and the marker must not exist (`RolesNotDistinct`; audit #5 delta re-review). **Kind 5** takes a token account of the settlement mint under the reserve's token program (`InvalidMint`, `InvalidCustodyAccount`) that is plain (no delegate, no close authority, not frozen), is not owned by the vault authority, the operator, `mutav_capital_wallet`, the protocol admin, the pauser or a guardian, and is neither the treasury nor the payments account (`InvalidCustodyAccount`); `move_to_custody` runs these checks again at every move. A role change does not read the slot: a role handed to the custody account's owner later stops the next move out, not the role change. Activation runs the same checks again. Refused while a proposal of that kind is pending and not expired (`DestinationPending`). Records the pending key, `at = now + DESTINATION_DELAY_SECS` (48 h; 60 s in the `short-delays` test build, §8) and `expires_at = at + 72 h`.
- **`activate_pending_destination`** (anyone): a proposal pending (`NoPendingDestination`), the passed account equals it, `now ≥ at` (`DestinationNotReady`), `now ≤ expires_at` (`HandoverExpired`); the kind's checks run again against the state now. Installs it and clears the pending slot. `pay_claim`, `contribute_fees` and `move_to_custody` keep using the current account until then.
- **`cancel_pending_destination`**: the protocol admin (**N**), the pauser or a guardian; a proposal pending. Clears it.
- **Events:** `DestinationProposed { kind, key, effective_at, expires_at }`, `DestinationActivated { kind, old, new }`, `DestinationCancelled { kind, key, by }` on the reserve's log for kinds 1, 2 and 5; the `Protocol*` forms on the protocol log for kinds 3 and 4; plus `ConfigUpdated` / `ProtocolConfigUpdated` for the pending and installed fields (10, 11, 26, 27, 29, 30, 122, 123; 128 and 129 for the custody account).

#### `set_allowlist_root(root)` **N**

- **Signer:** protocol admin. **Event:** `AllowlistRootUpdated`.

#### `clear_fulfil_halt(nav_bounds)` **N**

[ADR 0015](decisions/0015-admin-clear-fulfil-halt.md); the reserve and the bounds per ADR 0020 and ADR 0023.

- **Signer:** protocol admin. **Accounts:** `P`, `R`, `S`, `reserve` (seeds-checked), instructions sysvar. Never paused.
- **Rules:** `fulfil_halted == true` and `min ≤ max` (`InvalidParameter`); `reserve` is not frozen (`ReserveFrozen`); the published NAV of now lies within `nav_bounds` (`NavOutOfBounds`).
- **Effects:** `fulfil_halted = false`; `nav_per_share` and `nav_guard_baseline` = the published NAV of now (the re-anchor, ADR 0038 d4); `inflow_nav = 0`. **Event:** `FulfilHaltCleared { nav_per_share }`.

#### `whitelist_adapter(program_id, asset_mint, cap, max_share_bps, price)` / `remove_adapter(program_id)`

*Not in the devnet binary (ADR 0018).*

- **Signer:** protocol admin. **Rules:** `max_share_bps ≤ 10_000`; a free slot in `adapter_bitmap`; `whitelist_adapter` creates the adapter's `AdapterState` ([§3.9](#39-asset-slots)), sets its bit and increments `adapter_count`; `remove_adapter` requires `allocated == 0` and a zero `AdapterState.units`, clears the bit, decrements the count and closes the account. Pinning the adapter's deployed slot and upgrade authority (PC-27) is **TBD**. Events and errors are appended by the upgrade that builds them.

#### `pause()` / `unpause()`

- **Signer:** `pause`: pauser, protocol admin or a guardian, no time lock. `unpause`: protocol admin (**N**).
- **Effects:** sets `P.paused`, the **global** pause: one flag for every reserve (plan D19; a per-reserve pause and pause expiry are ADR 0034 d2, deferred). While paused, these are rejected: capital flows (`request_*`, `fulfil_*`), new and raised cover (`register_guarantee`, `adjust_cover`, `finalize_cover_adjustment`), `move_to_custody` and `allocate`/`deallocate`; in phase 2 also `instant_redeem` and `fund_exit_buffer`. **Everything else stays open:** `contribute_fees`, `sweep_income`, `file_claim`, `pay_claim`, `approve_claim`, `settle_payout`, `record_late_settlement`, `record_liability_end`, `amend_refs`, `close_guarantee`, `cancel_cover_adjustment`, the reclaim instructions, `refresh`, `advance_queue_head`, investor `cancel_*` and `claim_*`, `clear_fulfil_halt`, every role, product and destination instruction, and the external slot's other instructions (`add_external_slot`, `set_external_bounds`, `post_external_value`, `mark_down_external`, `return_from_custody`). Claims are never blocked.
- **Events:** `Paused { by }`, `Unpaused { by }` (protocol log).

#### `revoke_operator()` / `revoke_pauser()`

- **`revoke_operator`:** pauser, protocol admin or a guardian ([ADR 0044](decisions/0044-guardians-may-revoke-the-operator.md); `Unauthorized` otherwise), no time lock (not **N**). `R.operator = Pubkey::default()` and `R`'s pending operator is cleared; operator instructions on that reserve fail until a new operator is proposed and accepts. **Events:** `ConfigUpdated`, `OperatorRevoked { by }`.
- **`revoke_pauser`** **N**: protocol admin only. With a pauser set it is `LooseningNeedsDelay` (audit #5 NEW-P2-1): removing the pauser is `propose_config_change` with `RevokePauser { old }`, after the config delay, vetoable by a guardian or the admin but not by the pauser. With no pauser set it clears the pending pauser. **Events:** `ProtocolConfigUpdated`, `PauserRevoked { by }`.

### 5.2 Guarantees (operator)

#### `open_agency_book(agency_key)`

- **Signer:** operator; a separate rent payer. **Accounts:** `R`, `S` (writable), the book (init at `["book", R, agency_key]`), system program.
- **Rules:** operator (`Unauthorized`); payer ≠ operator (`InvalidParameter`); `agency_key ≠ [0; 16]` (`InvalidParameter`). A second open of the same key fails at account creation ("already in use").
- **Effects:** `book.agency_key = agency_key`, the rest zero; `S.books_opened += 1`. **Event:** `AgencyBookOpened { agency_key, books_opened }`.

#### `register_guarantee(agency_key, agency_seq, guarantee_id, product_id, product_version, risk_band, refs_root, covers)`

- **Signer:** operator; a separate rent payer.
- **Accounts:** `P`, `R`, `S` (writable), `product` (at `["product", product_id, product_version]`), the book (writable; declared before the guarantee), `guarantee` (init), `reserve` (seeds-checked, read for its freeze state), system program.
- **Rules:**
  1. Operator; payer ≠ operator; `agency_seq == book.next_agency_seq` (`AgencySeqMismatch`). The seq check is an account constraint that Anchor evaluates after the guarantee's `init`; a refused call reverts, so no rent is lost ([accepted deviations](security/known-limitations.md#accepted-deviations-of-the-layout-pass)).
  2. Not paused; not sandboxed (`ReserveSandboxed`); `mode == Normal`; `reserve` not frozen (`ReserveFrozen`); not under-covered.
  3. The product is `ACTIVE` (`ProductNotActive`); its bit is set in `R.product_mask` and `risk_band ∈ [risk_band_min, risk_band_max]` (`NotEligible`).
  4. Per leg: an unused leg of the product (meaning 0) has cover 0 (`InvalidParameter`); `total = Σ covers > 0`, checked.
  5. `total ≤ caps.max_cover_per_guarantee` (`GuaranteeCapExceeded`).
  6. **Coverage post-condition:** `coverage_required_after ≤ stable_assets`, the §4 `coverage_required` with `c_eff` and `remaining_cover_total + total` (`InsufficientFreeCapital`). In phase 2 the check adds `earmark_eff_before` (invariant 16).
  7. **Exposure and budget** (ADR 0038 d3, d2): `book.exposure_limit = 0` or `book.remaining_cover_sum + total ≤ exposure_limit` (`AgencyExposureLimitExceeded`); `total` is added to the 31-day new-cover ring, refused beyond `caps.max_new_cover_per_period` when it is set (`NewCoverBudgetExceeded`, §8).
- **Effects:** the guarantee: `ACTIVE`, product id and version, `agency_seq`, leg covers, `refs_root`, `cover_adjusted_at = now` (starts the claim cooldown, ADR 0038 d6). `S.remaining_cover_total += total`, `coverage_required` recomputed, `active_guarantees += 1`, `guarantees_created += 1`, `mutation_seq += 1`. Book: `next_agency_seq += 1`, `guarantee_count += 1`, `remaining_cover_sum += total` (checked).
- **Off-chain precondition:** mutav-app registers only when the covers equal the signed instrument's cap schedule, a leaf of `refs_root`; it keeps `guarantee_id → (agency_key, agency_seq)` unique and serialises registrations per agency (one in flight, retry on `AgencySeqMismatch`).
- **Errors:** `Unauthorized`, `InvalidParameter`, `AgencySeqMismatch`, `Paused`, `ReserveSandboxed`, `UnderCovered`, `ReserveFrozen`, `ProductNotActive`, `NotEligible`, `GuaranteeCapExceeded`, `AgencyExposureLimitExceeded`, `NewCoverBudgetExceeded`, `InsufficientFreeCapital`, `MathOverflow`, `ConstraintSeeds` (a foreign book).
- **Events:** `GuaranteeRegistered { guarantee_id, agency_key, agency_seq, creation_index, product_id, product_version, risk_band, refs_root, covers, remaining_cover_total, coverage_required, active_guarantees }` (`creation_index` = `guarantees_created` before the increment), then `GuaranteeState`.

#### `adjust_cover(agency_key, agency_seq, covers, refs_root)`

- **Signer:** operator, after the agency reports the lease's yearly rent readjustment (ADR 0032); a separate rent payer. It **proposes**: only the new `PendingAdjustment` and the guarantee's flag change until `finalize_cover_adjustment`.
- **Accounts:** `P`, `R`, `S` (writable, for `mutation_seq` and the event sequence), the guarantee (writable), `product` (from the guarantee's product id and version), the book (read, for `GuaranteeState`), `pending` (init at `["adjustment", guarantee]`), `reserve` (seeds-checked), system program.
- **Rules:** operator; payer ≠ operator; `G_FLAG_PENDING_ADJ` clear (`AdjustmentPending`; the pending account's `init` also fails while one exists); `product.adjust_enabled` (`CoverAdjustmentOff`); the **anniversary window** with the product's `adjust_interval_secs` and `adjust_window_secs` (the first adjustment at any time after registration; later ones in window `k ≥ 1` after `cover_anniversary_at`, one finalized adjustment per window; `CoverAdjustTooSoon`); then the **step rules** `check_step`: not paused; not sandboxed (`ReserveSandboxed`); `mode == Normal`; `reserve` not frozen; not under-covered; status `ACTIVE` (`GuaranteeNotActive`); `open_claims == 0` (`OpenClaims`); every leg `paid == 0` (`GuaranteeHasPayments`); `cap_eff > 0` (`CoverAdjustmentOff`) and `now ≤ R.max_cover_adjust_until` (`CoverAdjustmentCapExpired`); per leg `old ≤ new ≤ ⌊old × (10_000 + cap_eff) / 10_000⌋` in `u128` and the total strictly up (`CoverAdjustmentOutOfBounds`); `total ≤ caps.max_cover_per_guarantee` (`GuaranteeCapExceeded`); the coverage post-condition with `c_eff` (`InsufficientFreeCapital`).
- **Effects:** `pending` = `guarantee`, covers, `refs_root`, `pending_at = now`, payer; `G_FLAG_PENDING_ADJ` set; `mutation_seq += 1`. Covers and totals unchanged.
- **Events:** `CoverAdjustmentProposed { agency_key, agency_seq, refs_root, old_covers, covers, ready_at }` (`ready_at = now + product.adjust_delay_secs`), `GuaranteeState`.

#### `finalize_cover_adjustment(agency_key, agency_seq)`

- **Signer:** none; permissionless. The fee payer only pays fees.
- **Accounts:** `P`, `R`, `S` (writable), the guarantee (writable), `product`, the book (writable, same `agency_key`), `pending` (writable, closed to its payer), the payer (writable, address = `pending.payer`), `reserve` (seeds-checked).
- **Rules:** `now ≥ pending_at + product.adjust_delay_secs` (`AdjustmentNotReady`); `now < pending_at + product.adjust_proposal_lifetime_secs` (`AdjustmentExpired`; an expired proposal is cancelled, never finalized); then **every step rule again**, against the state now. A claim filed during the delay therefore blocks the finalize (M1). A claim filed after the finalize is paid only with the protocol admin's approval during the cooldown (`pay_claim` rule 4b). The increase counts against the agency's `exposure_limit` and the new-cover budget (ADR 0038 d3, d2; `AgencyExposureLimitExceeded`, `NewCoverBudgetExceeded`); a refused finalize may be retried until the proposal expires.
- **Effects:** leg covers and `refs_root` take the pending values; `cover_adjusted_at = pending_at`; `cover_anniversary_at = pending_at` if it was `0`; flag cleared; `pending` closed (rent to its payer); `S.remaining_cover_total += Δ`, `coverage_required` recomputed; **book `remaining_cover_sum += Δ`** (checked); `mutation_seq += 1`.
- **Errors:** `AdjustmentNotReady`, `AdjustmentExpired`, `AgencyExposureLimitExceeded`, `NewCoverBudgetExceeded`, the step-rule errors, `MathOverflow`.
- **Events:** `CoverAdjusted { agency_key, agency_seq, old_refs_root, refs_root, old_covers, covers, remaining_cover_total, coverage_required, cover_adjusted_at, cover_anniversary_at }`, `GuaranteeState`.

#### `cancel_cover_adjustment(agency_key, agency_seq)`

- **Signer:** the operator, the pauser or a guardian (`Unauthorized` for anyone else, the protocol admin included: it never judges a single contract, ADR 0020). Never paused.
- **Accounts:** `P`, `R`, `S` (writable), the guarantee (writable), the book (read), `pending` (writable, closed to its payer), the payer.
- **Rules:** `G_FLAG_PENDING_ADJ` set (`AdjustmentNotReady`). **Effects:** flag cleared, `pending` closed (rent to its payer), `mutation_seq += 1`. A **correction** is a cancel and a new `adjust_cover` in the same window; a **veto** is a cancel by the pauser or a guardian during the delay; cancelling is the only way out of an expired proposal.
- **Operator compromise (runbook).** A revoked operator's pending proposals stay finalizable by anyone. Revoke the operator and pause, then cancel each pending proposal (the pauser or a guardian), then unpause. While paused, no finalize passes.
- **Events:** `CoverAdjustmentCancelled { agency_key, agency_seq, by, refs_root }` (the dropped proposal's root), `GuaranteeState`.

#### `record_liability_end(agency_key, agency_seq, reason, ts)`

ADR 0036 decision 1: one instruction for the guarantor's notice and the asset's return (it replaces the designed `notify_exoneration` and `record_keys_returned`).

- **Signer:** operator, once MUTAV's written notice has reached the landlord (end reason "guarantor notice", LI 40 X) or the agency reports the key handover or repossession with evidence (end reason "asset returned", LI 39, 66).
- **Accounts:** `R`, `S` (writable), the book (read), the guarantee (writable), `product`.
- **Rules:** operator; status `ACTIVE`, `ENDING` or `ENDED` (`GuaranteeNotActive`); `1 ≤ reason ≤ 7` and `product.end_reason_rules[reason]` has `END_DEFINED` (`InvalidParameter`); `product.claims_tail_secs ≠ 0` (`ClaimsTailNotSet`); the new end is `now + guarantor_notice_secs` for `END_BY_GUARANTOR_NOTICE` (`ts` ignored), otherwise `ts` with `0 < ts ≤ now` (`InvalidParameter`). When the end moves, `end_recorded_day = now / 86_400` (audit #5 L-P1-1), so the tail runs until `max(end, (end_recorded_day + 1) × 86_400) + claims_tail_secs`: a backdated end keeps the guarantee in required coverage, and open to claims, for a full tail after the recording. The stated end itself, and the accrual bound it sets, stay operator trust (`known-limitations.md`). `EndBeforeRegistration` is no longer raised (its code is kept).
- **Effects:** `liability_end_ts = new` if it was `0`, else `min(old, new)`; `end_reason = reason` when the end moved; `G_FLAG_RETURNED` set for `END_RETURNS_ASSET`; `status = ENDING` if the end is after now, else `ENDED`; `mutation_seq += 1`. **Cover is unchanged** (invariant 18). Never paused, never coverage-gated.
- **Events:** `LiabilityEnded { agency_key, agency_seq, reason, liability_end_ts, claims_tail_until, returned, status }`, `GuaranteeState`.

#### `amend_refs(agency_key, agency_seq, expected_refs_root, new_refs_root, reason)`

ADR 0036 decision 15 (option C): a document update without a cover change.

- **Signer:** operator. **Accounts:** `R`, `S` (writable), the book (read), the guarantee (writable).
- **Rules:** `reason ∈ {AMEND_ADDENDUM = 1, AMEND_CORRECTION = 2, AMEND_BENEFICIARY_CHANGE = 3, AMEND_OTHER = 4}` (`InvalidParameter`); status not `CLOSED` (`InvalidGuaranteeStatus`); no cover adjustment pending (`AdjustmentPending`: the pending proposal carries its own root); `refs_root == expected_refs_root` (`RefsRootMismatch`), so two amendments cannot race.
- **Effects:** `refs_root = new_refs_root`; `mutation_seq += 1`. No money, cover or status moves. Never paused, never coverage-gated.
- **Events:** `RefsAmended { agency_key, agency_seq, old_refs_root, new_refs_root, reason }`, `GuaranteeState`. The governance watch alerts on a high rate of beneficiary changes per agency.

#### `close_guarantee(agency_key, agency_seq, reason)`

- **Signer:** operator. Not paused, not coverage-gated (it releases liability).
- **Accounts:** `P`, `R`, `S` (writable), the guarantee (writable), `product`, the book (writable), `pending` and its payer (optional; required iff `G_FLAG_PENDING_ADJ`, `AdjustmentPending` otherwise).
- **Arguments:** `reason`: `CLOSE_RELEASED = 1` (the fiança ended: liability ended and the tail ran, or the ceiling was exhausted) or `CLOSE_VOID = 2` (the reversal of a registration: the lease never took effect, or an error).
- **Rules** (invariant 21): `open_claims == 0` (`OpenClaims`); `VOID`: status `ACTIVE` and every leg `paid == 0` (`GuaranteeHasPayments`); `RELEASED`: status `EXHAUSTED`, or `ENDING`/`ENDED` with `now > claims_tail_until` (`ClaimsTailOpen`; strictly after, since the tail's last second still takes a filing, audit #5 L-P1-2); any other pair `InvalidGuaranteeStatus`. Limits on `VOID` such as a window after registration are **TBD** (§12 Q43).
- **Effects:** `released = remaining_cover(g)`; `prev_status = status`; `status = CLOSED`, `closed_at = now`, `close_reason = reason`; `S.remaining_cover_total −= released` (checked), `coverage_required` recomputed (saturating), `active_guarantees −= 1`; **book `remaining_cover_sum −= released`, `guarantee_count −= 1`** (checked); a pending adjustment is closed (rent to its payer) and the flag cleared; `mutation_seq += 1`.
- **Events:** `CoverAdjustmentCancelled { by: operator }` first if a pending adjustment was dropped (audit #3 E-R1-2), `GuaranteeClosed { agency_key, agency_seq, reason, from_status, released_cover, remaining_cover_total, coverage_required, active_guarantees }`, `GuaranteeState`.

### 5.3 Guarantee fees (operator)

#### `contribute_fees(invoice_ref_hash, amount)`

- **Signer:** operator, who also signs the BRS transfer from its own BRS token account (fees reach it via PIX → BRS mint off-chain). Batched per invoice.
- **Accounts:** `P` (read: pause and `fee_take_bps`), `R`, `S` (writable), the share mint (read-only, audit #5 F-P2-1), `fee_receipt` (init), an `IncomeReceipt` of kind `FEE` at seeds `["fee", R, invoice_ref_hash]` (ADR 0019), the treasury account (`R.treasury_account`).
- **Rules:** `amount > 0`; `share_mint.supply + unclaimed_shares > LOCKED_MIN_SHARES` (`NoSharesOutstanding`; audit #5 F-P2-1: the shares someone still holds or can claim, so shares a holder burned do not count; the share mint is passed read-only) (inflows wait for holders beyond the locked minimum, so a fee never sits behind shares nobody can redeem, after a wind-down too; the fee waits with the operator, ADR 0023, ADR 0038 d1); source mint = `reserve_mint`; `fee_receipt` must not exist, so **each invoice is recorded exactly once**; `treasury_account` matches `R.treasury_account`. **Not paused, never coverage-gated:** fees are accepted during pause and under-coverage (ADR 0009).
- **Effects:** creates the `IncomeReceipt` (`kind = FEE`, `ref_hash = invoice_ref_hash`, `period = 0`; [§3.14](#314-incomereceipt)), which mutav-app reconciles against its invoices. `take = floor(amount × P.fee_take_bps / 10_000)`; transfer `take` → `R.treasury_account` (directly; the program holds no fee balance); transfer `amount − take` → `reserve`; `brs_balance += amount − take`; `fees_in_total += amount − take`; `fee_take_total += take`; `inflow_nav += ceil((amount − take) × NAV_SCALE / shares_outstanding)` (`0` with no shares; ADR 0017, §7). NAV rises immediately. Streaming fees into NAV (PC-15) is **not adopted**; see §12. Never mints shares.
- **Errors:** `InvalidParameter`, `NoSharesOutstanding`, `InvalidMint`, `InvalidTokenProgram`, `InvalidTreasuryAccount`; account-already-in-use on a duplicate `invoice_ref_hash`.
- **Event:** `FeesContributed { invoice_ref_hash, gross, take, net, fees_in_total, fee_take_total, brs_balance }` (totals after the contribution).

### 5.3a Issuer income (operator)

Proposed in [ADR 0017](decisions/0017-brs-income-intake.md), pending founder confirmation. Nora pays MUTAV's monthly BRS revenue share, under a commercial agreement, into the income inbox (§3.3) and sends a statement with the amount and a reference. The inbox counts toward nothing until the operator sweeps the statement.

#### `sweep_income(income_ref_hash, period, amount)`

- **Signer:** operator. The program owns both token accounts, and the vault authority signs the transfers.
- **Accounts:** `P`, `R`, `S` (writable), the share mint (read-only, audit #5 F-P2-1), `income_receipt` (init, kind `ISSUER_STATEMENT`) at seeds `["income", R, income_ref_hash]`, `income_inbox`, `reserve`, vault authority, BRS mint, token program, payer, system program. No treasury account: there is no take on issuer income (ADR 0019, ADR 0026).
- **Arguments:** `income_ref_hash` commits to Nora's statement; `period` is the statement's month as a `u32` `YYYYMM`; `amount` is the amount on the statement.
- **Rules** (in order):
  1. `amount > 0`; `period` is a well-formed `YYYYMM` month (`InvalidParameter`); `share_mint.supply + unclaimed_shares > LOCKED_MIN_SHARES` (`NoSharesOutstanding`; audit #5 F-P2-1: the shares someone still holds or can claim, so shares a holder burned do not count; the share mint is passed read-only) (the income waits in the inbox until a deposit beyond the locked minimum is filled, ADR 0023, ADR 0038 d1).
  2. `income_inbox.mint == reserve_mint` and the mint account is `reserve_mint` (`InvalidMint`); the token program is `reserve_token_program` (`InvalidTokenProgram`).
  3. `income_inbox` is the vault authority's associated token account for `reserve_mint` and `reserve_token_program`; a look-alike token account owned by the vault authority fails (`InvalidIncomeSource`).
  4. `amount ≤ income_inbox.amount` (`IncomeExceedsInbox`). The inbox holds nothing tracked, so its whole balance is untracked.
  5. The inbox is not frozen (`InvalidIncomeSource`: a frozen inbox is not a source the program can take income from) and `reserve` is not frozen (`ReserveFrozen`).
  6. `income_receipt` must not exist, so **each statement counts exactly once**; several statements in one `period` (e.g. a correction) each have their own reference.
  7. After the transfer, `reserve.amount` rose by exactly `amount` and the inbox fell by exactly `amount` (`PostCpiCheckFailed`).
  8. **Not paused, never coverage-gated, no `mode` check, not gated by claim notices.** Money coming in is accepted once shares exist, as with `contribute_fees`.
- **Effects:** no take (ADR 0019): the vault authority transfers `amount` from the inbox to `reserve`. `brs_balance += amount`; `income_total += amount`; `inflow_nav += ceil(amount × NAV_SCALE / shares_outstanding)` (`0` with no shares). Creates the `IncomeReceipt` (`kind = ISSUER_STATEMENT`, `gross = net = amount`, `take = 0`; [§3.14](#314-incomereceipt)). NAV rises immediately; it never mints shares. Anything in the inbox not on a statement stays there, untracked.
- **Not for:** returned claim payments, recoveries or reversals (PC-3, §12 Q5); MUTAV capital (`request_deposit`, ADR 0008); guarantee fees (`contribute_fees`, ADR 0009). Untracked BRS goes to `unsolicited` and is booked or returned by the protocol admin ([§5.3b](#53b-unsolicited-money-and-backstops-adr-0024), ADR 0024).
- **Errors:** `Unauthorized`, `InvalidParameter`, `NoSharesOutstanding`, `InvalidMint`, `InvalidTokenProgram`, `InvalidIncomeSource`, `IncomeExceedsInbox`, `ReserveFrozen`, `PostCpiCheckFailed`, `UnsupportedVersion`; account-already-in-use on a duplicate `income_ref_hash`.
- **Event:** `IncomeSwept { income_ref_hash, period, amount, inbox_after, income_total, brs_balance }`. `inbox_after` is what stays in the inbox, untracked; the totals are after the sweep.

### 5.3b Unsolicited money and backstops (ADR 0024)

The program counts only BRS it moved itself (§1 principle 2). Money that reaches a program account any other way is skimmed or classified into `unsolicited` (§3.3), then booked into `reserve` or returned to its sender. None of these instructions is pause-gated or coverage-gated. Runbook: [incident response](security/incident-response.md#unsolicited-money-and-backstops).

#### `skim(account)`

- **Signer:** anyone. **Accounts:** `R`, `S` (writable, events), `source`, `unsolicited`, vault authority, BRS mint, token program.
- **Rules:** `account` is `SKIM_RESERVE` (0, tracked total `brs_balance`), `SKIM_PENDING_DEPOSITS` (1, `pending_deposits_total`) or `SKIM_CLAIMS` (2, `claimable_assets_total`), and `source` is that PDA (`InvalidParameter`); neither `source` nor `unsolicited` is frozen (`ReserveFrozen`); `surplus = source.amount − tracked > 0` (`NothingToSkim`). The income inbox is never skimmed.
- **Effects:** transfer `surplus` to `unsolicited` (post-CPI check). No counter changes.
- **Event:** `UnsolicitedSkimmed { account, source, amount, unsolicited_after }`.

#### `classify_unsolicited(amount)` **N**

- **Signer:** protocol admin. **Accounts:** `P`, `R`, `S` (writable), income inbox, `unsolicited`, vault authority, BRS mint, token program, instructions sysvar.
- **Rules:** `amount > 0` (`InvalidParameter`); the inbox is the vault authority's associated token account (`InvalidIncomeSource`); `amount ≤ inbox.amount` (`IncomeExceedsInbox`); neither account frozen (`ReserveFrozen`). **Runbook condition** the program cannot check: the operator has swept every issuer statement of the period first, so Nora's income is never classified.
- **Effects:** transfer `amount` from the inbox to `unsolicited`. **Event:** `UnsolicitedClassified { amount, inbox_after, unsolicited_after }`.

#### `book_unsolicited(amount, ref_hash, kind)` **N**

- **Signer:** protocol admin; a payer pays the receipt rent. **Accounts:** `P`, `R`, `S` (writable), the share mint (read-only, audit #5 F-P2-1), `income_receipt` (init) at `["unasked", R, ref_hash]` (audit #5 R5P-7), `unsolicited`, `reserve`, vault authority, BRS mint, token program, payer, system program, instructions sysvar.
- **Arguments:** `kind` is `UNSOLICITED` (2) or `BACKSTOP` (3), any other `InvalidIncomeKind`. For a backstop, `ref_hash` commits to the founders' written decision record; for unsolicited money, to the original transfer.
- **Rules:** `amount > 0`; `UNSOLICITED` needs `share_mint.supply + unclaimed_shares > LOCKED_MIN_SHARES` (`NoSharesOutstanding`; audit #5 F-P2-1: the shares someone still holds or can claim, so shares a holder burned do not count; the share mint is passed read-only) (ADR 0038 d1); **`BACKSTOP` is exempt** (wind-down, founders 2026-12-09: MUTAV can pay a wound-down reserve's last claims; the money accrues to the locked shares); `amount ≤ unsolicited.amount` (`UnsolicitedExceedsBalance`); neither `unsolicited` nor `reserve` frozen (`ReserveFrozen`); the receipt must not exist (one booking per reference, in the statements' namespace).
- **Effects:** transfer `amount` to `reserve` (post-CPI check). **No take, no shares minted**: `brs_balance += amount`; `unsolicited_total` or `backstop_total += amount`; `inflow_nav += ceil(amount × NAV_SCALE / shares_outstanding)` (saturating): a verified inflow, so the NAV-move guard measured from `nav_guard_baseline` (ADR 0038 d4) is not tripped by it. Receipt: `kind`, `gross = net = amount`, `take = 0`, `period = 0`. NAV per share rises for every holder.
- **Event:** `UnsolicitedBooked { ref_hash, kind, amount, unsolicited_total, backstop_total, brs_balance }`.

#### `return_unsolicited(source, amount, ref_hash)` **N**

- **Signer:** protocol admin. **Accounts:** `P`, `R`, `S` (writable), vault authority (writable), `from`, `to` (optional), `mint` (optional), `token_program` (optional), system program, instructions sysvar.
- **`source`** (`UnsolicitedSource`): `Unsolicited` (BRS from the `unsolicited` PDA), `PendingRedemptionsSurplus` (shares in `pending_redemptions` above `pending_redeem_shares`), `Foreign` (a classic SPL Token mint, never Token-2022 and **never a reserve asset**: the settlement mint, the share mint or the mint of an asset slot (ADR 0041), in a token account owned by the vault authority. This binary cannot read a slot's mint, so while any slot exists every mint counts as a reserve asset: `adapter_count ≠ 0` is `FeatureNotSupported`, and a bitmap bit alone is `InvalidReturnSource`. The external slot (ADR 0043) has no mint and keeps this rule: `Foreign` stays refused on a reserve with a slot. The upgrade that first builds a slot with a mint (held or adapter) replaces it with a check of each enabled slot's mint and of the `asset_*` source accounts, in the same upgrade, never later; that is left to [ADR 0042](decisions/0042-brl-stablecoins-held-directly.md) (founder decision, 2026-12-15)), `Lamports` (SOL above the rent-exempt minimum of this reserve's `ReserveConfig` or `VaultState`, or of its vault authority; audit #5 R5P-6: any other account, the `ProtocolConfig` and other reserves' accounts included, is `InvalidReturnSource`, so the event's `reserve` owns the source). A token account is never a lamport source.
- **Rules:** `amount > 0`; **no `to` means burn**, allowed only for `PendingRedemptionsSurplus`; otherwise `P.compliance_account` is set (`ComplianceAccountNotSet`) and `to` is it (`Lamports`) or a token account it owns (tokens) (`InvalidParameter`; audit #5 R5T-2, design B: the only destination, changed under the 48 h destination delay with veto); the compliance account is never the reserve's vault authority (`InvalidParameter`), so a return never lands in one of the reserve's own token accounts, and its other accounts are this program's, which kind 4 refuses; the source account, mint and token program match the source (`InvalidReturnSource`, `InvalidMint`, `InvalidTokenProgram`); `amount ≤` the source's untracked balance (`UnsolicitedExceedsBalance`); a frozen source is `ReserveFrozen`. **Never from the income inbox or `reserve`.** MUTAV screens the sender and refunds off-chain from the compliance account (runbook). The link to the original transfer is a record: `ref_hash = sha256(signature bytes)` of that transfer; `/admin` reads it and checks that it brought at least `amount` into the reserve at most 30 days ago (a burn: at most the shares it brought in); `verify-proposal --transfer-sig` repeats the check (`clients/js` `returnTransferProblems`).
- **Effects:** transfer (or burn) `amount`. A burn needs `last_refresh_slot == now's slot` (`refresh` first in the same transaction; `RefreshRequired`, audit #5 R5P-3), then `shares_outstanding −= amount` (never below `LOCKED_MIN_SHARES`), `burned_surplus_shares_total += amount` and `inflow_nav += ceil(nav_per_share × amount / shares_after)` at that slot's NAV, so it raises NAV per share like a booking without tripping the guard.
- **Event:** `UnsolicitedReturned { source, from, mint, amount, destination, ref_hash, burned_surplus_shares_total }` (`destination` is `to`: the compliance account or its token account, the default key for a burn; `mint` default for `Lamports`; the counter after the instruction).

### 5.4 Claims and payouts (operator)

#### `flag_claim_notice(notice_ref_hash)` / `close_claim_notice(notice_ref_hash, reason)`

**Built later**, before outside capital: not in the devnet binary (ADR 0019; its errors and events were removed before the freeze and are appended when it ships). Designed in ADR 0011. MUTAV learns of a missed rent up to 15 days before `file_claim` books the provision, and MUTAV is both a queue participant (its capital wallet) and the party that times admin fills. The notice keeps the queues closed while a known loss is not yet in NAV.

- **Signer:** operator. Never paused, never coverage-gated. They gate only `fulfil_deposits`, `fulfil_redeems` and phase-2 `instant_redeem`; they never gate `file_claim`, `pay_claim`, `settle_payout` or `close_guarantee`, and `file_claim` does not require a notice.
- **Accounts:** `R`, `S`, the guarantee, `claim_notice` (init on flag, close on close); on close also the notice's `ClaimFiling` when it exists.
- **`flag_claim_notice`:** guarantee `status ∈ {ACTIVE, ENDING, ENDED}` and, in `ENDING`/`ENDED`, within the claims tail (`InvalidGuaranteeStatus`). Creates `ClaimNotice` ([§3.12](#312-claimnotice)); `pending_notices += 1`. The operator flags **at the first missed-rent signal** in the platform, not when the 15-day filing is complete. Duplicate notice fails at account creation.
- **`close_claim_notice`:** `reason` is one of
  - `Paid`: the `ClaimFiling` exists and its status is `PAID`, so the whole payment is already out of NAV;
  - `FullyProvisioned`: the `ClaimFiling` exists, is `FILED`, and the leg is provisioned for its whole remaining cover (`leg_provision == leg_cover − leg_paid`), so no later payment on that leg can exceed what NAV already reflects (ties to PC-12, §12 Q13);
  - `Withdrawn`: MUTAV dropped the notice (rent was paid, or the claim was not approved).

  A notice is never closed merely because a smaller provision was filed: `pay_claim` pays exactly the filing's provision ([ADR 0021](decisions/0021-claims-approval-amendment-exact-payment.md)), so a larger debt needs its own filing for the rest of the leg's cover. Otherwise `NoticeNotResolved`. Closes the notice (rent to the operator); `pending_notices −= 1`.
- **Liveness:** while any notice is open the queues wait. MUTAV can always reopen them by provisioning the leg fully (`FullyProvisioned`), which only lowers NAV, in the reserve's favour. The transparency page shows every open notice and its age and flags any open longer than 15 days.
- **Errors:** `InvalidGuaranteeStatus`, `NoticeNotResolved`, `ClaimNotFiled`; account-already-in-use on a duplicate notice.
- **Events:** `ClaimNoticeFlagged { agency_key, agency_seq, notice_ref_hash }`, `ClaimNoticeClosed { agency_key, agency_seq, notice_ref_hash, reason }`.

#### `file_claim(agency_key, agency_seq, leg, category, amount, notice_ref_hash, accrued_until_ts, request_complete_ts, debt_calc_hash)`

- **Signer:** operator, after MUTAV has verified and approved the payment request in the platform; a separate rent payer. The agency's 15-day filing window is checked in the platform and decided off chain; the program does not check it (PC-2; founder decision, 2026-12-15).
- **Accounts:** `P`, `R`, `S` (writable), the guarantee (writable), `product` (from the guarantee), the book (writable), `claim_filing` (init at `["filing", R, agency_key, agency_seq_le, notice_ref_hash]`), system program.
- **Rules:**
  1. Operator; payer ≠ operator.
  2. Guarantee status `ACTIVE`, `ENDING` or `ENDED` (`GuaranteeNotActive`); in `ENDING`/`ENDED`, `now ≤ liability_end_ts + product.claims_tail_secs` (`ClaimsTailEnded`). `EXHAUSTED` and `CLOSED` take no new claims.
  3. `leg ∈ 1..=4` (`InvalidParameter`); `category ≠ 0` and its bit set in `product.legs[leg − 1].category_mask` (`CategoryNotAllowed`).
  4. `amount > 0`, `debt_calc_hash ≠ 0`, `accrued_until_ts > 0` (`InvalidParameter`).
  5. `RULE_ACCRUAL_WITHIN_LIABILITY` and `liability_end_ts ≠ 0` ⇒ `accrued_until_ts ≤ liability_end_ts` (`AccruedAfterLiabilityEnd`).
  6. `RULE_REQUIRES_RETURN` ⇒ `G_FLAG_RETURNED` (`AssetNotReturned`).
  7. `amount ≤ cover − paid − provision` of the leg (`ExceedsRemainingCover`).
  8. `caps.max_open_provisions = 0` or `S.provisions + amount ≤ max_open_provisions` (`OpenProvisionsCapExceeded`, ADR 0038 d5). Never read by `pay_claim`.
  - **Never paused, never coverage-gated.** A retired product's guarantees still file.
- **Effects:** the filing (`FILED`, `provision = amount`, `filed_at = now`, `revision = 0`, leg, category, `accrued_until_ts`, `guarantee`, `notice_ref_hash`); leg `provision += amount`; `open_claims += 1`; `live_filings += 1`; `S.provisions += amount` (checked), `coverage_required` recomputed (saturating); **book `provisions_sum += amount`, `claims_filed_count += 1`** (checked); `mutation_seq += 1`. NAV reflects the claim at once.
- **Errors:** `Unauthorized`, `InvalidParameter`, `GuaranteeNotActive`, `ClaimsTailEnded`, `CategoryNotAllowed`, `AccruedAfterLiabilityEnd`, `AssetNotReturned`, `ExceedsRemainingCover`, `OpenProvisionsCapExceeded`, `MathOverflow`; "already in use" on a duplicate notice.
- **Events:** `ClaimFiled { agency_key, agency_seq, leg, category, amount, notice_ref_hash, accrued_until_ts, request_complete_ts, debt_calc_hash, provisions_after, coverage_required_after }`, `GuaranteeState`.

#### `pay_claim(agency_key, agency_seq, notice_ref_hash, expected_amount)`

[ADR 0021](decisions/0021-claims-approval-amendment-exact-payment.md): exact payment of the provision.

- **Signer:** operator.
- **Accounts:** `P` (read, for `c_eff` only), `R`, `S` (writable), the guarantee (writable), the book (writable), `claim_filing` (writable; decoded in the handler so a missing filing is `ClaimNotFiled`), `reserve`, `payments_account` (== `R.payments_account`), vault authority, BRS mint, token program. No payer and no system program.
- **Rules:**
  1. The filing exists and is `FILED` (`ClaimNotFiled`).
  2. `expected_amount == filing.provision` (`ExpectedAmountMismatch`); the payment `amount` is the provision, `> 0` (`InvalidParameter`).
  3. A defensive consistency check, implied by rule 2: `amount ≤ filing.provision + (cover − paid − provision)` of the leg (the [ADR 0014](decisions/0014-pay-claim-bound-with-concurrent-filings.md) bound, which ADR 0021 narrowed to "pays exactly the provision"); checked, so a broken invariant 2 surfaces as `MathOverflow`.
  4. **Per-call cap:** above `caps.max_claim_per_call`, `filing.approved_amount == amount` (`ClaimCallCapExceeded`). Bank-first payment while the approval waits (ADR 0021).
  4b. **After a registration or a cover adjustment** (ADR 0032, audit #3 NEW-R1-1; ADR 0038 d6, #143: `register_guarantee` sets `cover_adjusted_at = now`, so close `VOID` and re-register with a higher cover cannot skip the approval): if `cover_adjusted_at ≠ 0` and `filed_at < cover_adjusted_at + COVER_ADJUST_CLAIM_COOLDOWN_SECS` (60 days, a program constant), `approved_amount == amount` at any amount (`ClaimNeedsApproval`).
  5. **Claim window** (ADR 0019, [ADR 0039](decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)): roll the 31-day ring to today; if `Σ claim_day_buckets + amount > caps.max_claim_per_period`, require `filing.approved_amount == amount` (`ClaimPeriodCapExceeded`), `filing.approved_at ≠ 0` and `now ≥ filing.approved_at + max(P.config_delay_secs, MIN_CONFIG_DELAY_SECS)` (`ApprovalNotReady`). A filing approved before ADR 0039 has `approved_at = 0`: it is re-approved before an over-cap payment, which starts its delay. The delay is read at payment time. An approved payment that fits pays at once; every payment is booked in today's bucket. The delay lets the pauser or a guardian `veto_approval` a large outflow.
  6. Destination equals `R.payments_account` (`InvalidPaymentsAccount`).
  7. `brs_balance ≥ amount` (`InsufficientLiquidBalance`), and `reserve` is not frozen (`ReserveFrozen`).
  8. **No coverage check, no `mode` check, no pause check, no guarantee-status or tail check, and the book never refuses.** A claim filed in time stays payable in every state. The property test `pay_claim_is_never_refused_for_coverage` asserts it, with a fuzzed book drift.
- **Effects:** transfer `amount` BRS `reserve` → `payments_account` (vault authority signs); leg `paid += amount`, `provision −= released`; `open_claims −= 1`; filing `status = PAID`, `flags |= PAYOUT_ADMIN_PATH` when `approved_amount == amount`; if `Σ paid == Σ cover`, `status = EXHAUSTED`; `S`: `brs_balance`, `provisions`, `remaining_cover_total` down (checked), `coverage_required` recomputed (saturating), today's bucket and `claims_paid_total` up; **book: `provisions_sum` and `remaining_cover_sum` down with saturating subtraction, `claims_paid_sum` up (saturating)**; `mutation_seq += 1`.
- **Idempotency:** a second `pay_claim` for the same notice fails (`ClaimNotFiled`).
- **Errors:** `Unauthorized`, `UnsupportedVersion`, `ClaimNotFiled`, `ExpectedAmountMismatch`, `InvalidParameter`, `ExceedsRemainingCover`, `ClaimCallCapExceeded`, `ClaimNeedsApproval`, `ClaimPeriodCapExceeded`, `ApprovalNotReady`, `InvalidPaymentsAccount`, `InsufficientLiquidBalance`, `ReserveFrozen`, `InvalidMint`, `InvalidTokenProgram`, `MathOverflow` (never from the book).
- **Events:** `ClaimPaid { agency_key, agency_seq, leg, amount, notice_ref_hash, payments_account, provisions_after, coverage_required_after, window_paid, brs_balance_after, claims_paid_total }`, `GuaranteeState`, and one `AgencyBookDrift { agency_key, agency_seq, field (1 = cover, 2 = provisions), book_before, delta, mutation_seq }` per clamped book field.

#### `approve_claim(agency_key, agency_seq, notice_ref_hash, amount, expected_revision)` **N**

[ADR 0021](decisions/0021-claims-approval-amendment-exact-payment.md) decisions 2 and 8.

- **Signer:** protocol admin (the Squads vault, through the admin time lock). Never paused, never coverage-gated, no mode check; it works with the operator revoked.
- **Accounts:** `P`, `R`, `S` (writable, for the event sequence), the guarantee, `claim_filing` (writable), instructions sysvar. No token account.
- **Rules:** nonce; the filing is known and `FILED` (`ClaimNotFiled`); `amount > 0` (`InvalidParameter`); `amount == filing.provision` (`ExpectedAmountMismatch`); `expected_revision == filing.revision` (`ClaimRevisionMismatch`). No cap is read.
- **Effects:** `approved_amount = amount`, `approved_at = now`. Re-approving the same amount restarts the delay. **Event:** `ClaimApproved { agency_key, agency_seq, leg, notice_ref_hash, amount, revision, previous_amount, max_claim_per_call }`.
- An approved payment skips the period cap of `pay_claim` rule 5 and still counts in the window ([ADR 0039](decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)), so an unusually large claim needs no cap raise (the protocol admin can still raise `max_claim_per_period` through `propose_config_change`, a loosening with the config delay and a veto). When it would not fit the window it pays only from `approved_at` plus the config delay.

#### `veto_approval(agency_key, agency_seq, notice_ref_hash)` **N**

[ADR 0039](decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md) decision 6.

- **Signer:** the pauser or a current guardian (`P.can_veto`; `Unauthorized` otherwise, the protocol admin and the operator included). Never paused; no nonce check, so a veto stays fast.
- **Accounts:** `P`, `R`, `S` (writable, for the event sequence), `claim_filing` (writable).
- **Rules:** the filing is `FILED` (`ClaimNotFiled`); `approved_amount ≠ 0` (`ClaimNotApproved`).
- **Effects:** `approved_amount = 0`, `approved_at = 0`; the filing stays `FILED` with its provision. The protocol admin may approve again, which restarts the delay. **Event:** `ClaimApprovalVetoed { agency_key, agency_seq, leg, notice_ref_hash, amount, approved_at, by }`.

#### `withdraw_filing(agency_key, agency_seq, notice_ref_hash, amount, expected_revision)` **N**

ADR 0038 d5 (#106): the reverse gear for a fake or mistaken filing. `amend_claim`, `refile_claim` and `reinstate_guarantee` (ADR 0020, ADR 0021) are deferred to a later upgrade (none planned soon); corrections today: withdraw the filing and file again under a new notice reference (ADR 0040).

- **Signer:** protocol admin. **Accounts:** `P`, `R`, `S` (writable), the book (writable, seeds from `agency_key`), the guarantee (writable), the filing (writable), instructions sysvar. Not pause-gated (it only reduces risk); moves no tokens.
- **Rules:** the filing is `FILED` (`ClaimNotFiled`; a paid or settled filing has nothing to release); `amount > 0` (`InvalidParameter`), `amount == provision` (`ExpectedAmountMismatch`), `revision == expected_revision` (`ClaimRevisionMismatch`): the checks of `approve_claim`.
- **Effects:** filing `status = WITHDRAWN`; **exactly** the provision released: leg `provision −= amount`, `open_claims −= 1`, **book `provisions_sum −= amount`** (checked: AgencyBook writer 7), `S.provisions −= amount`, `coverage_required` recomputed; `mutation_seq += 1`. NAV and coverage return to their pre-filing values. The filing stays live until `close_claim_filing`.
- **Events:** `ClaimWithdrawn { agency_key, agency_seq, leg, notice_ref_hash, amount, revision, by, provisions_after }`, `GuaranteeState`.

#### `settle_payout(agency_key, agency_seq, notice_ref_hash, settlement_hash)`

- **Signer:** operator, after MUTAV has offramped BRS → BRL, paid the agency by PIX, and the agency, under the landlord's mandate, gave quitação (CC 308).
- **Accounts:** `R`, `S` (writable, for the event sequence), the guarantee, `claim_filing` (writable).
- **Rules:** `status ≠ SETTLED` (`PayoutAlreadySettled`); `status == PAID` (`ClaimNotPaid`); `settlement_hash ≠ 0` (`InvalidParameter`). `settlement_hash` is the salted commitment to the PIX end-to-end id and the landlord's receipt.
- **Effects:** `status = SETTLED`, `settlement_hash` stored. The program sets no settlement deadline (ADR 0019). **Event:** `PayoutSettled { agency_key, agency_seq, notice_ref_hash, settlement_hash }`.

#### `record_late_settlement(agency_key, agency_seq, notice_ref_hash, settlement_hash)`

- **Signer:** operator. **Accounts:** `R`, `S` (writable, for the event sequence), the filing's PDA (read-only, bound by seeds). Event only: it records a settlement that arrived after the filing was reclaimed (§5.9), so the settlement trail stays complete.
- **Rules:** operator; `settlement_hash ≠ 0` (`InvalidParameter`); the filing's PDA holds no data and is not program-owned, i.e. reclaimed or never filed (`FilingStillOpen`; a live filing settles through `settle_payout`; audit #5 E-P1-1). **Event:** `LateSettlementRecorded { agency_key, agency_seq, notice_ref_hash, settlement_hash }`.
- **Indexer rule (audit #5 E-P1-1).** The program cannot tell a reclaimed filing from one never made, so the event indexer decides: a `LateSettlementRecorded` is **valid** only after a `ClaimFilingFinalized` for the same `(agency_key, agency_seq, notice_ref_hash)` with status PAID and `settlement_hash == 0`; the first valid one wins. Any other is an **orphan** (no such filing), **conflicting** (the filing was finalised SETTLED or WITHDRAWN) or a **duplicate** (a valid one exists), and is shown as such, never as the settlement. A wrong hash cannot be corrected on-chain. The operator action checks the same rule before sending. No tombstone account.

### 5.5 Investor capital (async)

Investors are allowlisted: every `request_*` carries an `eligibility` argument, an append-only enum (ADR 0023) whose variant 0 is `Merkle { proof }`, a Merkle proof of `owner` against `investor_allowlist_root`; an attestation variant (the attester block of §3.1) is appended later. Each request also carries the owner's **price limit** (`0` = none): at a fill, a request whose limit is not met stops the batch at that request, neither filled nor skipped (ADR 0023). Request-size limits are enforced (`caps.min_request`, `caps.max_request`; devnet R$1,000 and R$100,000, §8).

#### `request_deposit(assets, min_shares_out, eligibility)` / `cancel_deposit()` / `claim_shares()`

- **`request_deposit`:** signer investor. Not paused; deposits not stopped (`disabled_ops` bit 0, `DepositsStopped`); eligible (`NotAllowlisted`); size within limits; source BRS account `owner == signer`. Transfer `assets` BRS investor → `pending_deposits`; create `DepositRequest { seq: next_deposit_seq++, min_shares_out, status: PENDING }` (rent paid by the owner); `pending_deposits_total += assets`. Escrowed funds are excluded from `stable_assets` and the coverage math until fulfilled. **Event:** `DepositRequested`.
- **`cancel_deposit`:** signed by the request's **owner or the protocol admin** (**N** when the protocol admin signs; the instructions sysvar is always passed) (ADR 0023; `Unauthorized` otherwise). Accounts: the signer, the owner (bound by address to the request, receives the rent), `P`, `R` (seeds-checked), the owner's associated token account for `reserve_mint` (address-bound), `pending_deposits`, vault authority, mint, token program, associated token program, system program. Only this request changes; `deposit_head` is advanced later by `fulfil_deposits` or `advance_queue_head`. Never pausable.
  - **The admin parks** (ADR 0030): `status == PENDING` (`InvalidRequestStatus`); sets `status = CANCELLED` and nothing else: no account creation, no transfer, no close. The BRS stays in `pending_deposits` and in `pending_deposits_total`, owed to the owner. The admin path touches no account the owner controls, so a reassigned, closed, frozen or memo-required owner account cannot make it fail. **Event:** `DepositParked { owner, seq, assets, by }`.
  - **The owner collects:** `status ∈ {PENDING, CANCELLED}` (`InvalidRequestStatus`). The program creates the owner's associated token account idempotently (the owner pays), refunds the BRS into it, `pending_deposits_total −= assets`, and closes the request (rent to the owner). If the owner's account refuses the transfer (frozen, reassigned, memo required), only this call fails. **Event:** `DepositCancelled { owner, seq, assets, by }`.
- **`claim_shares`:** owner; `status == FULFILLED` (a parked request is never claimable). The program creates the owner's share associated token account idempotently (the owner pays its rent), mints `shares_out` into it and closes the request (rent to the owner). Never pausable. **Event:** `SharesClaimed`.
- **Errors:** `NotAllowlisted`, `RequestTooSmall`, `RequestTooLarge`, `InvalidRequestStatus`, `Paused`, `DepositsStopped`, `Unauthorized`.

#### `fulfil_deposits(count, nav_bounds)` **N**

- **Signer:** protocol admin.
- **Arguments:** `nav_bounds: NavBounds { min, max }`, NAV per share (`NAV_SCALE`) composed by `/admin` at proposal time (ADR 0023).
- **Accounts:** the next `count` `DepositRequest` accounts in **strict FIFO** `seq` order, starting at `deposit_head`. Dead seqs (closed, fulfilled, or parked by the admin, ADR 0030) are skipped under the skip proof of `advance_queue_head` ([§5.8](#58-public)), and no pending request is ever skipped. A remaining account that is **not the PDA of the current `seq` is skipped** without advancing `seq` (ADR 0038 d8, #139), so a head cancel plus the `advance_queue_head` crank during the time lock never reverts a stored batch; FIFO holds because `seq` moves only on a match. The first `adapter_count` remaining accounts are the reserve's asset-slot accounts (§5.8): with a slot, its `ExternalSlot`, which is valued before anything else so the batch is priced on a current value.
- **Rules:** the asset slot, if any, is present and valued (`AssetSlotMismatch`); **no raise of the external value is pending** (the slot's `EXTERNAL_RAISE_PENDING` flag, `ExternalRaisePending`; ADR 0043: a known raise is not sold at the price before it); **the slot's whole booked value counts at par**: while `slot.value > 0`, the post is fresh and `R.max_value_age_secs ≠ 0` (`ExternalValueStale`), `markdown_bps == 0` (`ExternalMarkedDown`) and the value is within the cap (`ExternalCapExceeded`), on the valuation this call just made, so no share is sold at a price that leaves out value that can come back (ADR 0043); not paused; deposits not stopped (`disabled_ops` bit 0, `DepositsStopped`; queued requests stay cancellable); `0 < count ≤ MAX_FULFIL_BATCH` (`InvalidParameter`); `fulfil_halted == false`; not underwater: `net_assets × NAV_SCALE ≥ shares_outstanding` whenever `shares_outstanding > 0`, i.e. NAV per share at least the smallest published unit (`ReserveUnderwater`, ADR 0029; ADR 0022); the **inline NAV-move guard**: the NAV now, net of `inflow_nav`, has not moved more than `max_nav_move_bps` from `nav_guard_baseline`, the rule `refresh` applies ([§7](#7-price-safety); `FulfilHalted`, ADR 0023; the refusal changes nothing, and the next `refresh` raises the halt); `nav_bounds.min ≤ nav_bounds.max` (`InvalidParameter`); each fill's conversion NAV within `nav_bounds` (`NavOutOfBounds`); a fill that would mint 0 shares, or whose `shares_for` does not fit `u64` (ADR 0038 d9, #144; `MathOverflow` when nothing filled), stops the batch at that request, which keeps its BRS in escrow and stays pending (a batch that fills nothing fails with `RequestTooSmall`); each fill meets its request's `min_shares_out` or the batch stops there (a batch that fills nothing fails with `PriceLimitNotMet`); `total_assets + Σ assets ≤ caps.max_tvl`, on total assets at par (§4). With later carves: `pending_notices == 0` (claim notices) and fresh adapter prices. Deposits **may** be fulfilled in under-coverage mode. They add capital and are the recapitalization path; the new depositor buys at the NAV, which already reflects the loss (ADR 0008).
- **Effects (per request, in order):** price at the NAV at fulfil: `shares_out = shares_for(assets)`; transfer BRS `pending_deposits` → `reserve`; `brs_balance += assets`; `pending_deposits_total −= assets`; `shares_outstanding += shares_out`; `deposited_assets_total += assets`; `minted_shares_total += shares_out`; `status = Fulfilled`; advance `deposit_head`. A batch that fills re-anchors the guard (ADR 0038 d4): `nav_guard_baseline = published_nav(net_assets, shares_outstanding)` after the batch, `inflow_nav = 0`.
- **Errors:** `Unauthorized`, `Paused`, `FulfilHalted`, `ReserveUnderwater`, `InvalidParameter`, `NavOutOfBounds`, `RequestTooSmall`, `PriceLimitNotMet`, `TvlCapExceeded`, `QueueOrderViolation`, `ReserveFrozen` (`pending_deposits` or `reserve` frozen when the batch moves BRS), `AssetSlotMismatch`, `ExternalRaisePending`, `ExternalValueStale`, `ExternalMarkedDown`, `ExternalCapExceeded`, `FeatureNotSupported` (a reserve with more than one slot, in this binary).
- **Events:** one `DepositFilled { owner, seq, assets, shares, nav, shares_outstanding_after, net_assets_after }` per fill, then `DepositsFulfilled { from_seq, to_seq, assets, shares, nav, deposited_assets_total, minted_shares_total }`.

#### `request_redeem(shares, min_assets_out, eligibility)`

- **Signer:** investor. **Rules:** not paused; share token account `owner == signer` (no delegate); **exit is open to holders** (ADR 0023): eligibility is checked only when that share account is empty, so a de-listed holder can always leave; `shares > 0`; size checked in BRS at the current NAV, `value = assets_for(shares)` (later NAV drift is ignored; ADR 0029, `math::redeem_size_error`): `value > 0` (`RequestTooSmall`) and `value ≤ caps.max_request` (`RequestTooLarge`); `value ≥ caps.min_request` is a normal request; **below `min_request`, only an exit of the balance**: the request debits the owner's **canonical share associated token account**, leaves a remainder in it worth less than `min_request` (`assets_for(balance − shares)`), and is worth at least `max(1, min_request / SUB_MINIMUM_EXIT_FLOOR_DIVISOR)` (R$100 at a R$1,000 minimum); otherwise `RequestTooSmall`. A balance in any other token account cannot be split into sub-minimum requests, one share sent into a holder's account does not block the exit, and a balance worth less than the floor waits (it stays transferable) (NEW-B).
- **Effects:** transfer `shares` → `pending_redemptions`; create `RedeemRequest { seq: next_redeem_seq++, shares, min_assets_out, status: PENDING }`; `pending_redeem_shares += shares`.
- **Event:** `RedeemRequested { owner, seq, shares, min_assets_out }`.

#### `fulfil_redeems(count, max_assets, nav_bounds)` **N** — whole fills (partial fills later, ADR 0010)

- **Signer:** protocol admin.
- **Accounts:** the `RedeemRequest` accounts from `redeem_head` in strict `seq` order (up to `count`, at most `MAX_FULFIL_BATCH`). A seq is skipped only under the skip proof of `advance_queue_head` ([§5.8](#58-public)). A remaining account that is not the PDA of the current `seq` is skipped without advancing `seq` (ADR 0038 d8, #139); a batch that fills nothing fails with `QueueOrderViolation`. The first `adapter_count` remaining accounts are the reserve's asset-slot accounts (§5.8): with a slot, its `ExternalSlot`, valued before anything else; the totals hold for the whole batch. A pending raise of the external value does not stop redemption fills. In practice mutav-app cranks `advance_queue_head` first, so the admin's batch starts at a live head and its size does not grow with the number of cancelled seqs. The Squads vault transaction references the static vault accounts through a per-reserve address lookup table.
- **Arguments:** `max_assets` lets the admin fulfil **less** than the available budget, for example to keep room for new guarantees (PC-30, §12). It can never change the order. `u64::MAX` means no admin limit. `nav_bounds` as for `fulfil_deposits`.
- **Rules:** not paused; `mode == Normal` and not under-covered; `fulfil_halted == false`; `0 < count ≤ MAX_FULFIL_BATCH`; not underwater, as for `fulfil_deposits` (`ReserveUnderwater`, ADR 0029: heads would be paid 0 or near 0); the inline NAV-move guard, as for `fulfil_deposits` (`FulfilHalted`, ADR 0023). With later carves: `pending_notices == 0` (claim notices) and fresh adapter prices. There is no weekly cap. **Strict FIFO:** no request is filled while an earlier one is still `PENDING`.
- **Budget**, recomputed before every fill (paying a fill at NAV reduces `stable_assets`, `surplus` and `free_capital` one-for-one and leaves `coverage_required` unchanged):

  ```text
  budget = min(max_assets − assets_paid_in_this_call, free_capital, liquid_budget)
  ```

  **The settlement floor** (ADR 0041 d5, [ADR 0045](decisions/0045-settlement-floor-after-each-fill.md), [§8](#8-caps)). While the external slot's booked value is above `0`, a fill of `value` inside the budget must also leave the floor, checked **after** that fill: with `brs_after = brs_balance − value`, `brs_after ≥ max(ceil((10_000 − R.max_held_bps) × (brs_after + slot.value) / 10_000), provisions + caps.max_claim_per_period)`. The slot enters at its **booked** value, never the counted one: a value that counts `0` (stale, marked down or over its cap) is still outside the reserve. With a 100% floor no fill passes while the slot holds value. A head that does not pass stops the batch and waits (`InsufficientLiquidBalance` when nothing was filled). With no slot, or a slot whose booked value is `0`, there is no floor.

  In phase 2 the head request is passed, so `earmark_eff` includes the starvation term ([§4](#4-invariants-and-formulas)) and the ratchet applies.
- **Loop**, from the head (devnet binary, whole fills only; ADR 0019):
  1. `value = assets_for(shares)` at the current NAV. If `value == 0`, there is **no fill**: the batch stops with the head untouched (`RequestTooSmall` if nothing was filled), as every design reference refuses a zero output (ADR 0029). The owner cancels it, or the admin parks it (`cancel_redeem`, ADR 0030), and the queue moves on.
  2. If `value < min_assets_out`, the batch **stops** with the head untouched (`PriceLimitNotMet` if nothing was filled). This applies to a head worth 0 too: an owner who set a limit never has shares burned for less.
  3. **Full fill** if `value ≤ budget`, the settlement floor holds after it and the fill's conversion NAV is within `nav_bounds` (`NavOutOfBounds`): fill all of `shares` for `value`; continue with the next seq.
  4. Otherwise the batch **stops** with the head untouched. The pilot keeps request sizes below free capital, and `/operator` and `/admin` explain a stuck head (needed vs available).
- **Partial fills (ADR 0010, a later carve).** With the `RedeemRequest` partial-fill carve (§3.8) and `caps.min_fill_assets` carved back into `Caps`, step 3 becomes a partial fill of the head, then the batch stops:
  - `fill_max = budget`, lowered to the largest fill that leaves the settlement floor while the slot holds value;
  - if `value − fill_max < caps.min_request`, then `fill_max = value − caps.min_request` (saturating at 0), so the remainder stays a normal-size request;
  - if `fill_max < caps.min_fill_assets`, there is **no fill**: the head is left untouched and the batch stops;
  - `shares_fill = floor(fill_max × (shares_outstanding + V) / (net_assets + 1))` and `assets = assets_for(shares_fill)`; both round down, so `assets ≤ fill_max`;
  - **checks on the rounded values:** while `assets_for(shares − shares_filled − shares_fill) < caps.min_request`, decrease `shares_fill` by 1 and recompute `assets`; then, if `assets < caps.min_fill_assets` or `assets == 0`, there is **no fill**. The partial-fill form of the queue invariants (§4) therefore holds on the amounts actually moved.
  - A head whose value is below `caps.min_request + caps.min_fill_assets` can therefore only be filled whole.
- **Effects per fill:** burn `shares` from `pending_redemptions`; transfer `value` BRS `reserve` → `claims`; `brs_balance −= value`; `claimable_assets_total += value`; `shares_outstanding −= shares`; `pending_redeem_shares −= shares`; `redeemed_shares_total += shares`; `redeemed_assets_total += value`. On the request: `shares_filled = shares`, `assets_out = value`, `nav_at_fill = nav`, `filled_at = now`, `status = FILLED`. Advance `redeem_head` past it. The batch re-anchors the guard (ADR 0038 d4): `nav_guard_baseline` = the published NAV after it, `inflow_nav = 0`. The locked minimum shares are never redeemed, so the supply never reaches zero (ADR 0038 d1).
- If the call makes no fill at all, it fails with `InsufficientFreeCapital` (or `InsufficientLiquidBalance` when `liquid_budget` was the binding term or the settlement floor refused the fill), so an empty batch is never recorded as a success.
- **Errors:** `Unauthorized`, `Paused`, `UnderCovered`, `FulfilHalted`, `InvalidParameter`, `InsufficientFreeCapital`, `InsufficientLiquidBalance`, `ReserveUnderwater`, `RequestTooSmall` (the head is worth 0 and nothing was filled), `PriceLimitNotMet`, `NavOutOfBounds`, `QueueOrderViolation`, `ReserveFrozen` (`reserve` or `claims` frozen when a fill is paid), `AssetSlotMismatch`, `FeatureNotSupported` (a reserve with more than one slot, in this binary).
- **Events:** one `RedeemFilled { owner, seq, shares, assets, nav }` per fill, then a batch summary `RedeemsFulfilled { …, redeemed_shares_total, redeemed_assets_total }`.

#### `claim_assets()`

- **Signer:** owner. Never pausable.
- **Rules:** `status == FILLED` (`InvalidRequestStatus`; a parked request is never claimable).
- **Effects:** the program creates the owner's associated token account for `reserve_mint` idempotently (the owner pays its rent; the destination is address-bound to it, `Unauthorized` otherwise) and transfers `assets_out` from `claims` into it; `claimable_assets_total −= assets_out`; close the request (rent to the owner). A frozen destination fails cleanly and leaves the amount claimable later. With the ADR 0010 carve, `claim_assets` also works **between fills**, collecting what has been filled so far without losing the place in the queue.
- **Event:** `AssetsClaimed { owner, seq, assets }`.

#### `cancel_redeem()`

- **Signer:** the request's **owner or the protocol admin** (**N** when the protocol admin signs; ADR 0023; `Unauthorized` otherwise). Accounts mirror `cancel_deposit`: the signer, the owner (bound by address to the request, receives the shares and the rent), `P`, `R` (seeds-checked), the owner's share associated token account (address-bound). Never pausable. No cooldown: investors are allowlisted, a cancel only costs the canceller the place in line, and request-size limits bound spam. Request/cancel cycles do not stall the admin: dead seqs are cleared by the permissionless `advance_queue_head` crank, which moves no funds, and a stored fill batch whose head was cancelled and cranked during the time lock skips the stale accounts instead of reverting (ADR 0038 d8, #139). Only this request changes: `redeem_head` is not moved here (the instruction cannot see later seqs); `fulfil_redeems` and `advance_queue_head` (and phase-2 `release_starved_buffer`) advance it.
- **The admin parks** (ADR 0030) a head that cannot fill (for example a `min_assets_out` no fill can meet) so the queue behind it moves: `status == PENDING` (`InvalidRequestStatus`); sets `status = CANCELLED` and nothing else. The shares stay in `pending_redemptions`, in `pending_redeem_shares` and in `shares_outstanding`, owed to the owner; NAV and coverage are unchanged. **Event:** `RedeemParked { owner, seq, shares, by }`.
- **The owner collects:** `status ∈ {PENDING, CANCELLED}` (`InvalidRequestStatus`). Return `shares` from `pending_redemptions` to the owner's share associated token account, created idempotently (the owner pays; address-bound, `Unauthorized` otherwise); `pending_redeem_shares −= shares`; close the request (rent to the owner). A new `request_redeem` takes a fresh tail seq. With the ADR 0010 carve, a partially filled request cancels its remainder and keeps the filled assets claimable. **Event:** `RedeemCancelled { owner, seq, shares_returned, by }`.

### 5.6 MUTAV capital

MUTAV contributes and withdraws capital through the **same async flow as every investor** (ADR 0008). MUTAV's wallet is allowlisted, and it receives shares at the NAV at fulfil and redeems them only out of `free_capital`, in strict FIFO, with the same fill rules. Because MUTAV also controls the admin multisig (which times fills) and the operator (which learns of missed rents first), the claim-notice gate ([§5.4](#54-claims-and-payouts-operator); built before outside capital, not in the devnet binary) closes both queues while a known loss is not yet in NAV: neither MUTAV nor anyone else is filled at a NAV that misses it, and no depositor buys in at that NAV. The gate is only as good as the operator's flagging discipline, which the transparency page makes auditable (§12 Q29). There is no `contribute_capital` or `withdraw_surplus` instruction. Its address is recorded in `ReserveConfig.mutav_capital_wallet`, and in phase 2 it is **barred from instant exit** ([§13.6](#136-anti-front-running-rules)): MUTAV earns from instant-exit haircuts only through its shares, like every holder, so it never sits on the exit side.

### 5.7 Reserve allocation (protocol admin, through adapters)

*Two parts.* The **external holdings slot** (ADR 0043) is **built, inert until its parameters are set**; its six instructions come first. The **adapter instructions** (`allocate`, `deallocate`) are not built (ADR 0018) and follow.

**External holdings slot** (ADR 0043; §3.9, §4). Assets in custody outside the program, counted at a value the protocol admin posts and a third party attests, within bounds. The program never holds those assets and never signs for them. The external portion is never liquid: claim payments and redemptions use the settlement asset only, and `pay_claim` has no diff and reads none of this. No existing instruction's arguments or account list change (§14.4): where another instruction needs the slot, it arrives as a remaining account (§5.8). Nothing below is usable until the bounds, `max_held_bps`, `max_value_age_secs` and the custody account are set, each through its delay; no value is decided, and the slot still needs an external audit before its cap leaves 0.

#### `add_external_slot()` **N**

- **Signer:** protocol admin; a separate payer for the slot account's rent.
- **Accounts:** `P`, `R` (writable), `S` (writable), the slot (init at `["asset_state", R, "external"]`), system program, instructions sysvar.
- **Rules:** nonce; `R.adapter_count == 0` and `R.adapter_bitmap == 0` (`FeatureNotSupported`): one slot per reserve in this binary. A second call fails on the existing account (the System program's "already in use"). Not pause-gated.
- **Effects:** `R.adapter_count = 1`, `R.adapter_bitmap = 1` (slot 1 is bit 0). The slot gets `version`, `bump`, `kind = ASSET_KIND_EXTERNAL`, `slot = 1` and `reserve_config`; every other field is `0`, so it is inert: it moves nothing and counts nothing. From here on `refresh` and both fills take the slot as their first remaining account (§5.8).
- **Errors:** `Unauthorized`, `UnsupportedVersion`, `FeatureNotSupported`, `DurableNonceRefused`. **Event:** `ExternalSlotAdded { slot, slot_index }`.

#### `set_external_bounds(bounds)` **N**

- **Signer:** protocol admin. **Accounts:** `P`, `R`, `S` (writable), the slot (writable), instructions sysvar.
- **Arguments:** `bounds: ExternalBounds { cap_bps: u16, haircut_bps: u16, max_age_secs: u32, raise_period_secs: u32, max_raise_per_period: u64 }`, written whole.
- **Rules:**
  1. Nonce.
  2. **Tightening only** (ADR 0038 d7): bounds that loosen any field against the ones in place (a higher `cap_bps`, `max_age_secs` or `max_raise_per_period`; a lower `haircut_bps` or `raise_period_secs`) refuse the call (`LooseningNeedsDelay`). A loosening goes through `propose_config_change` with `ExternalBounds` (§5.1). From a new slot every non-zero bound is a loosening.
  3. `cap_bps ≤ 10_000`, `haircut_bps ≤ 10_000`, and `raise_period_secs ≠ 0` while `max_raise_per_period ≠ 0` (`InvalidParameter`).
- **Effects:** writes the five bounds; values the slot (§4), so a lower cap or a higher haircut counts at once. **Event:** `ExternalBoundsSet { old, new }`.
- **Errors:** `Unauthorized`, `UnsupportedVersion`, `LooseningNeedsDelay`, `InvalidParameter`, `DurableNonceRefused`.

#### `post_external_value(loss, attestation_hash)` **N**

- **Signer:** protocol admin. **Accounts:** as `set_external_bounds`.
- **Arguments:** `loss: u64`, in settlement base units; `attestation_hash: [u8; 32]`, the hash of the attestation document the post is based on.
- **Rules:** nonce. A lowering is never refused and is not pause-gated. **A raise is never posted here:** it is `propose_config_change` with `ExternalGain`, which waits the config delay with veto (§5.1).
- **Effects:** `value = max(0, value − loss)`; `posted_at = now`; the hash is stored on the slot; the slot is valued (§4). `loss = 0` confirms the value and restarts its age: a value that had gone stale counts again at once, in NAV and in the coverage gate, with no delay. The program cannot check the document behind the hash: readers can.
- **Errors:** `Unauthorized`, `UnsupportedVersion`, `DurableNonceRefused`. **Event:** `ExternalValuePosted { value_before, value_after, attestation_hash }`.

#### `mark_down_external(markdown_bps)`

- **Signer:** the protocol admin, the pauser or a guardian (`Unauthorized` otherwise). No nonce check, so the fast roles stay fast. **Accounts:** `P`, `R`, `S` (writable), the slot (writable).
- **Rules:** `markdown_bps > slot.markdown_bps` and `markdown_bps ≤ 10_000` (`InvalidParameter`). The markdown only rises here. Lowering it is `propose_config_change` with `ExternalMarkdown { from, to }`, by the protocol admin, after the config delay with veto (§5.1). Not pause-gated.
- **Effects:** writes `markdown_bps`; values the slot (§4). The cut applies to NAV and to the coverage gate (ADR 0041 d6, d9), so NAV falls at once; a fall beyond `max_nav_move_bps` halts fills (§7). While the markdown is not `0`, `move_to_custody` refuses, and so does `fulfil_deposits` unless the booked value is `0` (§5.5).
- **Errors:** `Unauthorized`, `UnsupportedVersion`, `InvalidParameter`. **Event:** `ExternalMarkdownSet { by, old_bps, new_bps }`.

#### `move_to_custody(amount)` **N**

- **Signer:** protocol admin.
- **Accounts:** `P`, `R`, `S` (writable), the slot (writable), `reserve`, the custody token account, the vault authority, `reserve_mint`, the token program, instructions sysvar.
- **Rules:**
  1. The custody account passed is the slot's pinned `custody_account` (`InvalidCustodyAccount`; with none pinned every call fails here).
  2. Nonce; `amount > 0` (`InvalidParameter`); not paused (`Paused`).
  3. The mint guard and the custody-account checks of destination kind 5 (§5.1) run again at every move (`UnsupportedMintExtension`, `InvalidMint`, `InvalidCustodyAccount`; ADR 0027 A2); `reserve` is not frozen (`ReserveFrozen`); `S.brs_balance ≥ amount` (`InsufficientLiquidBalance`).
  4. **After the move** (ADR 0027 A7), on the booked value that includes `amount`:
     - the post is fresh and `R.max_value_age_secs ≠ 0` (`ExternalValueStale`);
     - the slot is not marked down, `markdown_bps == 0` (`ExternalMarkedDown`);
     - the whole booked value counts, `held_par == slot.value`: the external portion is within `cap_bps` of total assets at par (`ExternalCapExceeded`);
     - `brs_balance ≥ settlement_floor` ([§8](#8-caps); `SettlementFloorBreached`);
     - the coverage gate holds with the external portion at its haircut: `stable_assets ≥ coverage_required` (`UnderCovered`).
- **Effects:** transfer `amount` `reserve` → the custody account, signed by the vault authority; post-CPI check that both balances moved by exactly `amount` (`PostCpiCheckFailed`). **Booked at the amount sent, at once:** `slot.value += amount`, `slot.sent_total += amount`, `brs_balance −= amount`; a move into an empty slot (`value == 0`) sets `posted_at = now`. The slot is valued (§4). A move that succeeds leaves `total_assets` and NAV unchanged.
- **Errors:** `Unauthorized`, `UnsupportedVersion`, `InvalidParameter`, `Paused`, `InvalidCustodyAccount`, `InvalidMint`, `UnsupportedMintExtension`, `InvalidTokenProgram`, `ReserveFrozen`, `InsufficientLiquidBalance`, `PostCpiCheckFailed`, `MathOverflow`, `ExternalValueStale`, `ExternalMarkedDown`, `ExternalCapExceeded`, `SettlementFloorBreached`, `UnderCovered`, `DurableNonceRefused`.
- **Event:** `ExternalMoved { direction: EXTERNAL_OUT = 1, custody_account, amount, value_before, value_after, brs_balance_after }`.

No other instruction sends reserve assets to custody.

#### `return_from_custody(amount)`

- **Signer:** the custody account's own token authority (its owner, or a delegate): the token program checks it. Not a protocol role, no nonce check, never paused.
- **Accounts:** `R`, `S` (writable), the slot (writable), the custody token account, `reserve`, `reserve_mint`, the token program.
- **Rules:** `amount > 0` (`InvalidParameter`); the source is the slot's pinned `custody_account` (`InvalidCustodyAccount`): money from any other account is unsolicited (ADR 0024, §5.3b). **Never refused for pause, cap, floor, age or markdown:** a move into the settlement asset removes risk (ADR 0027 A7).
- **Effects:** transfer `amount` from the custody account to `reserve`, signed by the authority. **The amount measured on `reserve` is what is booked**, and it must equal `amount` (`PostCpiCheckFailed`): `slot.value = max(0, value − received)`, `slot.returned_total += received`, `brs_balance += received`. The slot is valued (§4). A return above the booked value is a gain that is already in the settlement asset: it is not a verified inflow (no `inflow_nav`), so the NAV-move guard measures it (§7).
- **Errors:** `UnsupportedVersion`, `InvalidParameter`, `InvalidCustodyAccount`, `InvalidMint`, `InvalidTokenProgram`, `PostCpiCheckFailed`, `MathOverflow`.
- **Event:** `ExternalMoved { direction: EXTERNAL_BACK = 2, custody_account, amount: received, value_before, value_after, brs_balance_after }`.

**Not built** for the slot: the warning event for a settlement balance below the floor (§8), the lead-time multiplier of the floor's second term (§8), and removing a slot.

**Adapters.** *Not in the pilot binary (ADR 0018).* This is how the reserve expands beyond BRS through a venue: a program upgrade adds these instructions, then Squads proposals whitelist an adapter with its cap and share limit, set its price feed, and lower the settlement floor below 100%. TESOURO is the first candidate. An adapter is one of three slot kinds (§3.9, ADR 0041); a held asset (ADR 0042) or an external holding (ADR 0043) uses none of the adapter instructions below.

**What the adapter upgrade adds** (ADR 0019 removed it before the freeze): the per-adapter `AdapterState` accounts (§3.9), and the errors and events below (`AdapterNotWhitelisted`, `AdapterCapExceeded`, `WorsensCoverage`, `StalePrice`, `Allocated`, `Deallocated`), appended with new codes. The settlement floor ([§8](#8-caps)) is already stored, as `ReserveConfig.max_held_bps` (ADR 0041), and `SettlementFloorBreached` already exists (§10).

The core never passes the vault authority or the share-mint authority into a CPI. Each adapter acts only through its own capped sub-authority PDA, which owns only that adapter's staging account.

**CPI depth.** Admin instructions run inside Squads `vault_transaction_execute`, so `allocate` is already Squads (1) → mutav (2) → adapter (3) → venue (4) → token program (5), the maximum invoke stack height. Adapter rule: an adapter makes at most one level of CPI into its venue, the venue path must not exceed one further CPI, and the adapter emits no events by self-CPI (the core emits them). Plan Tasks 13–14 test `allocate` / `deallocate` executed through a real Squads v4 vault transaction, not only `fulfil_redeems`.

#### `allocate(adapter_program, amount)`

- **Signer:** protocol admin.
- **Rules:** not paused; `mode == Normal`; adapter whitelisted and enabled; `allocated + amount ≤ adapter.cap`; price fresh; after the move, the **settlement floor** `brs_balance ≥ settlement_floor` ([§8](#8-caps); ADR 0018, ADR 0041; stored as `max_held_bps`) and the adapter's **share limit** `adapter value ≤ adapter.max_share_bps × stable_assets / 10_000`, rounded down; **coverage post-condition** `stable_assets_after ≥ coverage_required`, with `stable_assets_after` valued at the bounded price; **liquidity post-condition** `brs_balance_after ≥ provisions + earmark_eff_before`, with `earmark_eff_before` computed before the transfer (a value recomputed afterwards would be clamped by the same liquidity and make the check vacuous), so an allocation into TESOURO cannot spend BRS that filed claims or the buffer earmark rely on (ADR 0011). The ratchet is applied only after the check passes; a failing allocation leaves `buffer_earmark` unchanged. Whether `amount` itself must also fit in `free_capital` is **TBD**.
- **Effects:** core transfers `amount` BRS `reserve` → adapter staging (vault-authority signed); CPI `adapter.deposit` signed by the sub-authority only; reload accounts; record the received asset units; update `brs_balance` and the adapter's `AdapterState` (`units`, `allocated`). **Post-CPI checks:** every vault token account and the share supply are unchanged except for the expected deltas.
- **Errors:** `AdapterNotWhitelisted`, `AdapterCapExceeded`, `SettlementFloorBreached`, `InsufficientFreeCapital`, `InsufficientLiquidBalance`, `UnderCovered`, `PostCpiCheckFailed`, `StalePrice`.
- **Event:** `Allocated { adapter, brs_out, tesouro_in }`.

#### `deallocate(adapter_program, tesouro_units)`

- **Signer:** protocol admin.
- **Rules:** not paused; adapter whitelisted; price fresh. Let `value_before` and `value_after` be `stable_assets` before and after, both at the same bounded price.
  - **Normal mode:** `value_before − value_after ≤ free_capital` (any value lost in conversion must fit in surplus).
  - **Under-coverage mode:** allowed **only if it does not worsen coverage**: `value_after ≥ value_before`. Moving TESOURO into BRS at or above its bounded value is therefore allowed, and is the expected de-risking move. Any slippage tolerance is **TBD**.
- **Effects:** CPI `adapter.withdraw` via the sub-authority; BRS returns to `reserve`; update `brs_balance` and the adapter's `AdapterState`; post-CPI checks as for `allocate`.
- **Errors:** `AdapterNotWhitelisted`, `WorsensCoverage`, `InsufficientFreeCapital`, `PostCpiCheckFailed`, `StalePrice`.
- **Event:** `Deallocated { adapter, tesouro_out, brs_in }`.

An asynchronous conversion path for TESOURO (PC-18) is **TBD**; the pilot adapter interface is synchronous and the mock implements it.

> **Predates ADR 0027.** This section (synchronous `deposit` / `withdraw` plus `report_value`) was written before ADR 0027. ADR 0027 (Proposed) has adapters that never report a value MUTAV books (decision 1: MUTAV values tracked units at the price it reads itself) and two-phase `allocate` / `deallocate`. ADR 0041 accepts those two decisions of ADR 0027, read for asset slots of any kind; this section is rewritten with the first adapter upgrade. Until then, it is not built into the program. The shared adapter interface will be defined with the first real adapter under ADR 0027 (the earlier `mutav-adapter-interface` crate was removed before the external audit, founder 2026-12-15).

### 5.8 Public

#### `refresh()`

- **Signer:** anyone.
- **Accounts:** `P` (read, for `c_eff`), `R`, `S` and the four reserve token accounts (`reserve`, `pending_deposits`, `pending_redemptions`, `claims`). Remaining accounts: the reserve's asset-slot accounts, by the convention below: its `ExternalSlot` when `adapter_count == 1`, none while it is `0`.
- **Effects:**
  0. Value the asset slots first (ADR 0041 d6, d8): with a slot, read and check its `ExternalSlot` and write `held_par_total`, `held_value_total` and `held_valued_at` (§4). A stale, marked-down or zero slot counts less or nothing and never stops `refresh`.
  1. Detect frozen reserve token accounts and fail closed: emit `ReserveFrozenDetected` for each frozen one. Only a frozen `reserve` changes the published figures: it counts as 0 BRS in `stable_assets` (and so in everything §4 derives from it). The tracked `brs_balance` is not changed. The other gates (`register_guarantee`, `adjust_cover`, `fulfil_deposits`, `fulfil_redeems`, `pay_claim`, `sweep_income`) compute their figures from the unzeroed `brs_balance` and refuse with `ReserveFrozen` when an account they move BRS through, or `reserve`, is frozen.
  2. Recompute `total_assets`, `stable_assets`, `coverage_required`, `surplus`, `free_capital`, `net_assets`, `nav_per_share` (§4), with the slot totals at par in NAV and at their haircut in the coverage gate. With adapters, read and bound each price first ([§7](#7-price-safety)); in phase 2, compute `earmark_eff` and apply the ratchet.
  3. If NAV per share, **net of `inflow_nav`**, moved more than `caps.max_nav_move_bps` from `nav_guard_baseline`, set `fulfil_halted = true` (and emit `FulfilHaltRaised { prev_nav_per_share = nav_guard_baseline }` when it was clear) ([§7](#7-price-safety), ADR 0017). `refresh` **never writes** `nav_guard_baseline` or resets `inflow_nav` (ADR 0038 d4, #140): only a protocol-admin fill inside its `nav_bounds` and [`clear_fulfil_halt`](#clear_fulfil_haltnav_bounds-n) re-anchor them, so `[file_claim, refresh] × n` in one transaction cannot walk NAV past the bound. Only the protocol admin's `clear_fulfil_halt` clears the flag (ADR 0015).
  4. Set `mode` ([§6](#6-under-coverage-mode)); store `coverage_required`, `nav_per_share` (saturating at `u64::MAX`, ADR 0038 d1, so a cached figure never stops `refresh`), `last_refresh_ts`, `last_refresh_slot`.

  There is no late-payout scan: the payout SLA belongs to the operator platform (ADR 0019).
- **Errors:** `UnsupportedVersion`, `MathOverflow`, `AssetSlotMismatch` (the slot account is missing or is not the reserve's), `FeatureNotSupported` (a reserve with more than one slot, in this binary). With adapters, a stale price is recorded and flagged rather than refused, and the gated instructions refuse to run on it.
- **Events:** `StateRefreshed { stable_assets, coverage_required, surplus, provisions, nav_per_share, mode, prev_nav_per_share, inflow_nav, guard_nav, shares_outstanding, net_assets, fulfil_halted }`, plus `ModeChanged` on a transition and `FulfilHaltRaised { prev_nav_per_share, guard_nav, inflow_nav, max_nav_move_bps, source }` when the halt trips. (In the BRS-only pilot `free_capital = surplus`.)

#### `advance_queue_head(queue, max)`

- **Signer:** anyone (a crank run by mutav-app before every admin fulfil). Moves no funds and involves no discretion. Never paused.
- **Arguments:** `queue`: `QUEUE_DEPOSIT = 1` or `QUEUE_REDEEM = 2` (`0` and others fail with `InvalidParameter`); `max` bounds the remaining accounts read.
- **Accounts:** `R`, `S`, then up to `max` request accounts of that queue as remaining accounts, from its head, each at the PDA derived for that seq. An account that is not the queue's next seq is ignored: the crank moves no funds, so a wrong list only wastes the caller's fee.
- **Skip proof**, per seq, in order:
  - the account address equals the PDA for `seq`, **and**
  - either the account is closed (`owner == system_program && data_is_empty()`; lamports may be non-zero, because anyone can send lamports to a closed address), **or** it decodes as a valid request of this reserve with nothing left in the queue (`status != PENDING`: `FILLED` / `FULFILLED`, or `CANCELLED`, parked by the protocol admin, ADR 0030).
- **Effects:** advances that queue's head over every seq that passes the proof and stops at the first seq that does not (a live request) or at `next_*_seq`. The other queue's head never moves. Seq numbers are never reused, so a closed seq can never come back to life.
- **Event:** `QueueHeadsAdvanced { redeem_head, deposit_head }` (both heads after the call).

**Remaining accounts of the gates** (ADR 0018, ADR 0027, ADR 0041). In `refresh`, `fulfil_deposits` and `fulfil_redeems`, the first `R.adapter_count` remaining accounts are the state accounts of the enabled asset slots, in bitmap order, then the request PDAs. With `adapter_count == 0` (the devnet pilot) every remaining account is a request PDA, as before. With `adapter_count == 1` the first remaining account is the reserve's `ExternalSlot` (ADR 0043): an account owned by this program, at the slot's address for `R`, with `reserve_config == R` (`AssetSlotMismatch` otherwise, and when it is missing), of a known version and with no unknown flag (`UnsupportedVersion`). The gate values it into the cached totals (§4) before anything else. This binary knows no other slot: a higher count is refused (`FeatureNotSupported`). The other gates (`register_guarantee`, `adjust_cover`, `finalize_cover_adjustment`, `request_redeem`, `clear_fulfil_halt`) take no slot account and read the cached totals under the age rule of §4; `pay_claim` reads neither. The same first-remaining-account rule carries the slot into the destination instructions of kind 5 and into a config change with an external-slot param (§5.1), where it is writable and written back in place (§14.2 R6).

`fulfil_deposits` and `fulfil_redeems` apply the same skip proof inline. "The queue head" in §4 and §13 is the request at `seq == redeem_head` that is still `PENDING`; an instruction that needs it fails with `QueueOrderViolation` if the passed account is not that request.

### 5.9 Record reclaim (permissionless)

ADR 0036 §6. Closed records give their rent back to MUTAV's **rent collector**, never to the caller (the caller earns nothing, so a crank can be neither monetised nor redirected). Every byte of a reclaimed record is already in events (`GuaranteeState`, `ClaimFilingFinalized`, `GuaranteeFinalized`) and folded into `closed_history_root`. **Reclaim ships off** (`close_delay_secs = 0` on every reserve); enabling it needs the replay test, the platform event indexer and reader switch, and a set `rent_collector` (plan R5).

**Reclaim gate (RG)**, shared by the two closes: `R.close_delay_secs ≠ 0` and `R.disabled_ops & DISABLED_OP_RECLAIM == 0` (`ReclaimDisabled`); `P.rent_collector` set (`RentCollectorNotSet`) and the passed rent collector is that address; the guarantee is `CLOSED` (`GuaranteeNotClosed`); `now > closed_at + close_delay_secs` (`CloseDelayNotElapsed`).

**History fold** (both closes): `S.closed_history_root = sha256("mutav:closed-history:v1" ‖ closed_history_root ‖ account ‖ final_state_hash)`; `S.closed_history_count += 1`.

#### `close_claim_filing(agency_key, agency_seq)`

- **Accounts:** `P`, `R`, `S` (writable), the book (read), the guarantee (writable), `claim_filing` (writable, closed to the rent collector), the rent collector (writable). The filing is passed as an account; there is no `notice_ref_hash` argument (it is read from the filing; dropped to fit ten closes in one transaction).
- **Rules:** RG; `status == SETTLED`, or `PAID` and `now > closed_at + close_delay_secs + settle_grace_secs` (`FilingNotClosable`); a `FILED` filing never closes (its guarantee cannot be `CLOSED` with an open claim).
- **Effects:** `live_filings −= 1`; `final_state_hash = filing_hash(…)` (§3.6); fold; `mutation_seq += 1`; the filing's lamports go to the rent collector.
- **Events:** `ClaimFilingFinalized { agency_key, agency_seq, notice_ref_hash, record: [u8; 152], final_state_hash, closed_history_root, closed_history_count }`, `GuaranteeState`.

#### `close_guarantee_account(agency_key, agency_seq)`

- **Accounts:** `P`, `R`, `S` (writable), the guarantee (writable, closed to the rent collector), the rent collector (writable).
- **Rules:** RG; `live_filings == 0` (`LiveFilings`); no pending adjustment (`AdjustmentPending`); `extensions == 0` (`InvalidParameter`).
- **Effects:** `final_state_hash = state_hash(g)` (§3.5); fold; `mutation_seq += 1`; the account's lamports go to the rent collector. The address can never be re-created: its `agency_seq` is below the book's `next_agency_seq`.
- **Event:** `GuaranteeFinalized { agency_key, agency_seq, record: [u8; 184], final_state_hash, closed_history_root, closed_history_count }` (audit NEW-3).

#### `withdraw_excess_rent()`

- **Accounts:** `P`, the rent collector (writable), `target` (writable, owned by this program).
- **Rules:** `P.rent_collector` set (`RentCollectorNotSet`); the target's discriminator is one of `ProtocolConfig`, `ReserveConfig`, `VaultState`, `Product`, `AgencyBook`, `IncomeReceipt`, `Guarantee`, `ClaimFiling`, `ExternalSlot`, `OperatorKey` (`InvalidParameter`; never a request, a `PendingAdjustment` or a `PendingConfigChange`, whose rent belongs to their payer); `excess = lamports − rent-exempt minimum > 0` (`InvalidParameter`).
- **Effects:** moves `excess` lamports to the rent collector (lamports someone sent to a program account, or a rent rate that fell).
- **Event:** `RentWithdrawn { account, amount }`, **unsequenced**: the target may be `ProtocolConfig` itself, which cannot also be passed writable as the log ([accepted deviations](security/known-limitations.md#accepted-deviations-of-the-layout-pass)).


---

## 6. Under-coverage mode

- **Trigger:** `stable_assets < coverage_required`, for example after an adapter-asset mark-down, an issuer freeze or, at `c < 1`, claim payments (invariant 7) or filed provisions above stable assets (`coverage_required` is never below provisions, ADR 0016). Set by `refresh`, and checked inline by every gated instruction.
- **Frozen automatically:** `register_guarantee`, `adjust_cover`, `finalize_cover_adjustment`, `fulfil_redeems`, `allocate`; in phase 2 also `instant_redeem` and `fund_exit_buffer` (and, because `surplus = 0`, `earmark_eff = 0` and the ratchet releases any stored earmark).
- **Restricted:** `deallocate` only if it does not worsen coverage ([§5.7](#57-reserve-allocation-protocol-admin-through-adapters)).
- **Keeps working:** `pay_claim`, `approve_claim`, `file_claim`, `settle_payout`, `contribute_fees`, `sweep_income`, `fulfil_deposits` (ADR 0008; subject to the claim-notice gate once it is built), `record_liability_end`, `amend_refs`, `close_guarantee`, `cancel_cover_adjustment`, the reclaim instructions, `flag_claim_notice`, `close_claim_notice`, `refresh`, `advance_queue_head`, investor `cancel_*` and `claim_*`, `request_*` (queued, not fulfilled).
- **Underwater** (ADR 0022, ADR 0029): NAV per share below the smallest published unit while shares are outstanding (`net_assets × NAV_SCALE < shares_outstanding`). Both fills refuse (`ReserveUnderwater`). **Recovery is a MUTAV backstop** (ADR 0022, ADR 0024): MUTAV sends BRS to `unsolicited` (or to `reserve`, then `skim`), and the protocol admin books it with `book_unsolicited(amount, ref_hash, BACKSTOP)` ([§5.3b](#53b-unsolicited-money-and-backstops-adr-0024)): no shares, no take, a verified inflow for the NAV-move guard, counted in `backstop_total`, accepted even at the locked minimum shares (wind-down). `cancel_deposit` and `cancel_redeem` stay open throughout, so no request is held by the refusal.
- **Alert:** a `ModeChanged { to: UnderCovered, deficit }` event, consumed by the mutav-app indexer to alert the protocol admin's members.
- **Exit:** `refresh` sets `mode = Normal` once `stable_assets ≥ coverage_required` again (through fees, swept issuer income, capital contributions, a price recovery or run-off).
- **Disclosure: reserve health is not MUTAV's solvency** (ADR 0012). `MODE_UNDER_COVERED` stays the program constant, but public surfaces label it "reserve below target; MUTAV backstop active", never "insolvent", "uncovered" or "descoberto". The transparency page shows two separate layers:
  1. **Reserve health:** `stable_assets`, `coverage_required`, the coverage ratio and the mode, all from program state.
  2. **MUTAV's backstop:** `ReserveConfig.backstop_amount`, `backstop_commitment_hash` (the signed commitment and its latest attestation) and `state.backstop_reimbursed_total` (ADR 0012 carves, built later).

  The backstop never counts in `stable_assets`, `coverage_required` or NAV. The landlord's claim is against MUTAV Brasil's whole patrimony, not against the reserve. This is meant to defuse an argument under CC 826 / 955 or LI 40 II that a public deficit proves the fiador insolvent. Whether it works is a question for counsel (§12 Q39).

## 7. Price safety

- **BRS** is valued at par: 1 BRS base unit = 1 unit of value.
- **Two values per asset slot** (ADR 0041 decision 6; built for the external slot, §4). NAV counts another asset at par, never above it. The coverage gate counts every asset at its **haircut**: a percentage cut applied to an asset's value for prudence, `0` for the settlement asset (not the instant-exit haircut of §13.4). A frozen or unreadable slot counts `0` and never makes the valuation of the others revert; an asset marked down by a raised haircut still counts, at that haircut. An asset marked down in an emergency is marked down for NAV too. Liquidity for claims is protected by the settlement floor ([§8](#8-caps)), not by the coverage gate. The rules of each kind are in ADR 0042 (held), ADR 0027 (adapter) and ADR 0043 (external).
- **The external slot's posted value** (ADR 0043; built, inert until its parameters are set). The program cannot see the assets, so it bounds the number instead. Every bound starts at `0`, which is inert, and no value is decided:
  - **Cap** (`cap_bps`): the value counts only up to this share of total assets at par (§4). The cap is applied when the slot is valued, not on every read.
  - **Haircut** (`haircut_bps`): cut from the counted value in the coverage gate only.
  - **Maximum raise per period** (`max_raise_per_period` over `raise_period_secs`, a fixed window): a raise above what the window leaves is refused (`ExternalRaiseLimitExceeded`).
  - **Maximum age** (`max_age_secs`): a post older than this counts `0` in NAV and in the coverage gate. A second age, `R.max_value_age_secs`, does the same for the cached totals (§4).
  - **Posts are deltas.** A loss applies at once (`post_external_value`); a gain is a pending config change that waits the config delay with veto (`ExternalGain`, §5.1), so a move in or out while a raise is pending is never overwritten. Each post stores and emits the 32-byte hash of its attestation document. The posted value is expected to follow the latest attestation; the program cannot check that.
  - **Markdown** (`markdown_bps`): the pauser, a guardian or the protocol admin may mark the slot down at once, in NAV and in the coverage gate. It only rises at once; undoing it waits the config delay.
  - **Deposit fills need the whole value.** `fulfil_deposits` refuses while any part of a booked value above `0` does not count (stale, marked down, over the cap), and while a change that can raise it is pending (§5.5). Claim payments, deposit requests, cancels and redemption fills do not.
  - **Isolation.** A stale, marked-down or zero slot never makes the valuation of the settlement asset revert.
  - **The NAV-move guard is unchanged.** A posted loss, an activated gain, a markdown, a post going stale, or a return above the booked value moves NAV like any other accounting change; beyond `max_nav_move_bps` it halts fills until `clear_fulfil_halt`. A `move_to_custody` does not move NAV, and neither does a return within the booked value while the whole value counts.
- **The devnet binary reads no price** (ADR 0018, ADR 0019): the reserve is BRS only, and `PriceParams` and the `tesouro_*` fields were removed before the freeze. The rules below apply to an adapter's asset once adapters exist; each adapter's price account and bounds live in its `AdapterState` (§3.9).
- **TESOURO** (the first adapter candidate) is valued at `min(on-chain price, accrual curve)`:
  - `on-chain price`: read from Etherfuse's on-chain price account (the `BondPrice` PDA under the stablebond program). Account layout **TBD** (Etherfuse to confirm).
  - `accrual curve`: `p0 × (1 + y_max)^((t − t0) / year)`, a ceiling from a reference price `p0` at `t0` and a maximum annual yield `y_max`, all in the adapter's `AdapterState`. Values **TBD**.
  - **Staleness bound:** if the price's publish time is older than the adapter's `max_staleness_secs`, it is stale. Gated instructions fail with `StalePrice` (appended with the adapter upgrade); `pay_claim` never reads the price. Valuing a stale price with a haircut instead (PC-17) is **TBD**.
  - **Deviation bound:** if the on-chain price moved more than the adapter's `max_deviation_bps` against the last accepted price, it is rejected as stale until admin review.
- **NAV-move guard** (in the devnet binary): a NAV-per-share move of more than `caps.max_nav_move_bps` ("X%") from the guard's baseline sets `fulfil_halted`, which pauses `fulfil_deposits` and `fulfil_redeems`. X is **TBD**. **Baseline (ADR 0038 d4, #140):** `nav_guard_baseline`, `NAV_SCALE` at `init_reserve`, re-anchored only by a protocol-admin `fulfil_deposits` / `fulfil_redeems` that fills inside its `nav_bounds` (baseline = the published NAV after the fill) and by `clear_fulfil_halt` (the published NAV of now, inside the admin's bounds); both reset `inflow_nav = 0`. `refresh` compares against it but never writes it, so splitting a move across refreshes, even in one transaction, is measured whole. The ADR 0025 exit fallback, when built, runs the inline guard but does not re-anchor. The fills run the same rule inline before filling. The move is measured to the NAV **net of verified inflows, per share**: `max(published_nav(net_assets, shares_outstanding) − inflow_nav, 1)`, where `inflow_nav` adds `ceil(net × NAV_SCALE / shares_outstanding)` at every `contribute_fees` and `sweep_income` since the last re-anchor (ADR 0017). Guarantee fees and swept income are booked by the instruction that moved them, so they never trip the guard; price and accounting shocks do, including a loss in the same window as an inflow. The counter is per share because the fills convert at the live NAV, which already includes the inflow (#29). Rounding up makes the guard's NAV never higher than the true NAV net of inflows, so a fall is never understated. A counter that would overflow saturates, which reads as a fall to the floor of `1` and halts. The NAV that `refresh` publishes includes the inflows and saturates at `u64::MAX`. With the locked minimum shares (ADR 0038 d1) the supply is never zero, so every window is measured; the published NAV is floored at `1` (10⁻⁹ BRS per share), so a collapse to NAV 0 (provisions ≥ `stable_assets`, or frozen balances counted as 0) trips the guard.
- **Instant exit** (phase 2) uses the tighter bound `min(exit.max_price_age_secs, the adapter's max_staleness_secs)` ([§13.6](#136-anti-front-running-rules)).
- Price-source changes are admin actions (time-locked).

`PriceParams` (`tesouro_price_account`, `p0`, `t0`, `y_max_bps`, `max_staleness_secs`, `max_deviation_bps`) was removed before the freeze; its price fields return per adapter in `AdapterState`. `max_nav_move_bps` moved into `Caps` and keeps its `ConfigUpdated` id (206) (ADR 0019).

## 8. Caps

Each reserve's caps live in `ReserveConfig.caps` and are set by the protocol admin (time-locked) through `set_reserve_config`, inside the protocol bounds on `ProtocolConfig`. The devnet column holds the devnet and pilot values the founders set in ADR 0028; `verify.ts` locks them on devnet. A reserve starts in its sandbox at the operational defaults of plan D6 (`max_tvl` 10,000 BRS, `max_request` 1,000 BRS) and is raised to these values at promotion.

| Field | Type | Enforced in | Devnet |
|---|---|---|---|
| `max_tvl` | `u64` | `fulfil_deposits`, on total assets at par (§4) | R$1M |
| `max_cover_per_guarantee` | `u64` | `register_guarantee`, `adjust_cover`, `finalize_cover_adjustment` | R$120k |
| `max_claim_per_call` | `u64` | `pay_claim`: above it, only with an `approve_claim` approval of the exact amount (ADR 0021) | R$15k |
| `max_claim_per_period` | `u64` | `pay_claim`: the budget for automatic (unapproved) claim payments. Every payment of the last **31 UTC days** counts; an unapproved one, this one included, must fit; an approved one that does not fit waits the config delay from its approval, with a veto (ADR 0019, ADR 0039) | R$20k per 31 days |
| `min_request`, `max_request` | `u64`, `u64` | `request_deposit`, `request_redeem` | R$1,000 / R$100,000 |
| `max_nav_move_bps` | `u16` | `refresh` (NAV-move guard, §7). A change needs a `refresh` in the same slot | `10_000` on devnet on purpose; lower for the real pilot |
| `stress_buffer` | `u64` | `coverage_required` (§4; ADR 0022, ADR 0029). `stress_buffer ≤ max_tvl`; `0` = off. A change needs a `refresh` in the same slot | R$19k (ADR 0028) |
| `max_queue_wait_secs` | `i64` | *Settable, `0` = off, `≥ 0`.* Exit fallback (ADR 0025), built before outside capital | `0` |
| `max_reinstate_age` | `i64` | *Settable, `≥ 0`.* How long after closing a guarantee may be reinstated (`reinstate_guarantee`, not built); the reserve's `close_delay_secs`, when on, is at least this | `0` |
| `max_new_cover_per_period` | `u64` | ADR 0038 d2 (PC-43): `register_guarantee` adds the total cover, `finalize_cover_adjustment` the increase, to the 31-day ring of `VaultState`; refused with `NewCoverBudgetExceeded` when `(window units + ceil(added / 10^6)) × 10^6 > cap`. Closes never refund it. `0` = off | `0` at `init_reserve` (no field); the deploy sets R$1.35M (`1_350_000 × 10^6`) right after in the same proposal (founder decision 2026-12-08) |
| `max_open_provisions` | `u64` | ADR 0038 d5: `file_claim` refuses `provisions + amount > cap` (`OpenProvisionsCapExceeded`); never read by `pay_claim`. `0` = off | `0` (value open) |
| `max_cover_adjust_bps` | `u16` | `adjust_cover`, `finalize_cover_adjustment` through `cap_eff = min(it, P.max_cover_adjust_bps_ceiling)`: the most one adjustment may raise each leg, dated by `R.max_cover_adjust_until` (ADR 0032 decision C). `0` = adjustments off. Not in `CapsInput`: `init_reserve` writes `0`. **Gates before it leaves `0`** (audit #3 NEW-R3-6): the governance watch's pending-adjustment check, the `cancel-cover-adjustment` command with the `/admin` compose path, and the [veto runbook](security/incident-response.md#veto-a-cover-adjustment) | `0` |

Outside `Caps`:

| Field | On | Type | Enforced in | Devnet |
|---|---|---|---|---|
| `coverage_ratio_bps` (`c`) | `R` | `u16` | every gate, as `c_eff`. `P.min_coverage_ratio_bps ≤ c ≤ 10_000`; a change needs a `refresh` in the same slot | `2_500` (0.25; ADR 0028) |
| `min_coverage_ratio_bps` | `P` | `u16` | the floor of every reserve's `c` (`c_eff`); `[1_000, 10_000]` (ADR 0016, ADR 0033 §5) | `1_000` |
| `max_cover_adjust_bps_ceiling` | `P` | `u16` | the ceiling of every reserve's `max_cover_adjust_bps` (`cap_eff`); `≤ 5_000` | `5_000` |
| `fee_take_bps` | `P` | `u16` | `contribute_fees`; `≤ 3_000` | `2_000` (20%, ADR 0028) |
| `product_mask`, `risk_band_min`, `risk_band_max` | `R` | `u64`, `u8`, `u8` | `register_guarantee` (`NotEligible`); mask bits only below `P.product_count`, `min ≤ max` | product 1; bands `0..=255` |
| `close_delay_secs` | `R` | `i64` | the reclaim gate (§5.9). `0` (off) or `[max(MIN_CLOSE_DELAY_SECS = 30 d, max_reinstate_age), MAX_CLOSE_DELAY_SECS = 365 d]` | `0` (reclaim off) |
| `settle_grace_secs` | `R` | `i64` | `close_claim_filing` of a `PAID`, unsettled filing; `[MIN_SETTLE_GRACE_SECS = 7 d, MAX_SETTLE_GRACE_SECS = 365 d]` | 30 d |
| `disabled_ops` | `R` | `u8` | bits 0 and 2 only (bit 1 refused, audit #5 AV-P2-3); bit 0 stops deposits, bit 2 stops reclaim | `0` |
| `max_held_bps` | `R` | `u16` | the settlement floor as its complement (below); `fulfil_redeems` and `move_to_custody`, never `pay_claim`. `≤ 10_000`; `0` = everything in the settlement asset | `0` (value not decided) |
| `max_value_age_secs` | `R` | `u32` | every gate that reads the cached slot totals (§4): older totals count `0`. `0` = they never count. A change needs a `refresh` in the same slot | `0` (value not decided) |
| The external slot's bounds | `ExternalSlot` | `ExternalBounds` | §3.9, §7. Set by `set_external_bounds` (tightening) and `propose_config_change` (loosening) | all `0`, inert (values not decided) |

The claims tail, the payment term, the guarantor notice period and the adjustment timings are **product** fields (§3.15), immutable per product version, with the bounds of `create_product` (§5.1): `0 < claims_tail_secs ≤ MAX_CLAIMS_TAIL_SECS` (3 years, the prescription of rent claims, CC 206 §3º I), `payment_term_secs ≤ 365 d`, `guarantor_notice_secs ≤ 365 d`, `adjust_delay_secs ≥ MIN_COVER_ADJUST_DELAY_SECS` (24 h), `adjust_proposal_lifetime_secs + 30 d ≤ COVER_ADJUST_CLAIM_COOLDOWN_SECS` (60 d).

`Caps` is 106 bytes and ends with `_reserved: [u8; 14]` after the ADR 0038 carves, so a later `max_guarantees` (8) still fits.

**Risk directions (ADR 0038 d7).** `set_reserve_config` and `set_protocol_config` apply a **tightening** param at once and refuse a **loosening** one with `LooseningNeedsDelay` (a mixed batch is refused whole); a loosening goes through `propose_config_change` (§5.1). Looser when higher: `max_tvl`, `max_cover_per_guarantee`, `max_claim_per_call`, `max_claim_per_period`, `max_request`, `max_nav_move_bps`, `max_cover_adjust_bps`, `max_cover_adjust_until`, `risk_band_max`, `fee_take_bps`, `max_cover_adjust_bps_ceiling`, `max_held_bps` (a lower floor), `max_value_age_secs`. Looser when lower: `coverage_ratio_bps`, `stress_buffer`, `min_request`, `risk_band_min`, `min_coverage_ratio_bps`, `config_delay_secs`. **The external slot** (ADR 0043): looser with a higher `cap_bps`, `max_age_secs` or `max_raise_per_period`, a lower `haircut_bps`, `raise_period_secs` or `markdown_bps`, and with any gain of the posted value; a posted loss and a higher markdown apply at once. A new `product_mask` bit; clearing a `disabled_ops` bit, or any change of its redemption bit. Caps whose `0` means off (`max_new_cover_per_period`, `max_open_provisions`, `exposure_limit`): turning off or raising. Delayed on any change: `feature_flags`, `mutav_capital_wallet`, `max_queue_wait_secs`, `max_reinstate_age`, `close_delay_secs`, `settle_grace_secs`. The fast-role `tighten` of ADR 0034 d1 is not built.

**`validate_reserve_config`** (the whole reserve config, at `init_reserve`, `promote_reserve` and every `set_reserve_config`): `max_tvl > 0`, `max_cover_per_guarantee > 0`, `max_claim_per_call > 0`, `max_claim_per_period ≥ max_claim_per_call`, `0 < min_request ≤ max_request`, `stress_buffer ≤ max_tvl`, `max_nav_move_bps ≤ 10_000`, `max_queue_wait_secs ≥ 0`, `max_reinstate_age ≥ 0`, `P.min_coverage_ratio_bps ≤ coverage_ratio_bps ≤ 10_000`, `max_cover_adjust_bps ≤ P.max_cover_adjust_bps_ceiling`, `0 ≤ max_cover_adjust_until ≤ now + 45 days`, `mutav_capital_wallet` set, `product_mask` only bits below `P.product_count`, `risk_band_min ≤ risk_band_max`, `agency_root == 0`, `close_delay_secs` and `settle_grace_secs` as above, `disabled_ops` only bits 0 and 2 (`KNOWN_DISABLED_OPS`), `max_held_bps ≤ 10_000`, `feature_flags ⊆ SUPPORTED_FEATURES` (`FeatureNotSupported`), and the money-account owner rules of §2.1.

**Settlement floor** (ADR 0041 decision 5; built with the external slot). While a reserve has no slot the floor is 100% by construction, and a zeroed `max_held_bps` is a 100% floor too. It is the least settlement asset the reserve keeps while any slot holds value:

```text
min_settlement_bps = 10_000 − max_held_bps
settlement_floor   = max( ceil(min_settlement_bps × (brs_balance + slot.value) / 10_000),
                          provisions + max_claim_per_period )
```

- The first term is a share of **total assets at par** (decided by Julia (founder), 2026-12-15: the floor uses face value, the par total; [§12](#12-open-questions) Q54), rounded up. The slot enters at its **booked** value, `slot.value`, not at what it counts ([ADR 0045](decisions/0045-settlement-floor-after-each-fill.md)): a stale slot counts `0`, and a share of the settlement balance alone would never bind. The second follows the claim book (confirmed by Julia (founder), 2026-12-15; [§12](#12-open-questions) Q50); the sum saturates. For a slot whose asset needs more than 31 days to become the settlement asset, the design makes it `provisions + max_claim_per_period × max(1, ceil(exit_lead_time_secs / 31 days))`, with the longest lead time among the slots that hold value. **That multiplier is not built:** no lead-time setting exists, and the binary uses the formula above.
- **Where it is enforced:** while the external slot's booked value is above `0`, always on the balance that is left: `fulfil_redeems` after each fill, so a request that would take the settlement balance below the floor waits (§5.5); `move_to_custody` after the move (`SettlementFloorBreached`, §5.7). A move **into** the settlement asset (`return_from_custody`) is never blocked by the floor, a band or a cap. Built later, with the held kind: a deposit fill in another asset is checked against the share term.
- **Never enforced on `pay_claim`**, which reads no floor, no other asset and no price. A claim payment may take the settlement balance below the floor. In the design, a balance below the floor is flagged by a warning event and marks a move back as due; it moves nothing by itself. **That warning event is not built:** the floor is readable from state.
- **Stored form:** `ReserveConfig.max_held_bps` (`u16`, offset 760, carved from `_reserved`, §3.1): the complement of the floor's share (`0` = everything in the settlement asset, so a zeroed field is the pilot's behaviour, §14.1). Set through `ReserveParam::MaxHeldBps` (`ConfigUpdated` field 126). Raising it lowers the floor and is a loosening: it waits the config delay with veto. Its value is not decided.
- **At or below the slot's cap.** On a reserve with an external slot, `max_held_bps ≤ slot.cap_bps` ([ADR 0045](decisions/0045-settlement-floor-after-each-fill.md)). Above it, a fill could push the booked value over the cap, and NAV would fall for those who stay. **The program does not check it:** `verify-proposal` refuses a proposal that would break it, and the governance watch reports a live reserve that does.

**Removed before the freeze** (ADR 0019; their `ConfigUpdated` ids are retired): `max_cover_per_agency` (102), `claim_period_secs` (105), `min_settlement_bps` / `max_allocated_bps` (106), `min_fill_assets` (109), `payout_sla_secs` (13) and `income_take_bps` (17).

Program constants: `MAX_FEE_TAKE_BPS = 3_000`, `MIN_COVERAGE_RATIO_BPS = 1_000`, `MAX_COVERAGE_RATIO_BPS = 10_000`, `MAX_COVER_ADJUST_BPS = 5_000`, `MAX_COVER_ADJUST_VALIDITY_SECS = 45 d`, `COVER_ADJUST_CLAIM_COOLDOWN_SECS = 60 d`, `RESERVE_DECIMALS = 6`, `MAX_CONFIG_PARAMS = 26`, `HANDOVER_WINDOW_SECS = 72 h`, `ADMIN_HANDOVER_DELAY_SECS = 24 h`, `DESTINATION_DELAY_SECS = 48 h`, `MAX_PRODUCTS = 64`, `MAX_LEGS = 4`, `MIN_COVER_ADJUST_DELAY_SECS = 24 h`, `MAX_CLAIMS_TAIL_SECS = 3 × 365 d`, `MAX_GUARANTOR_NOTICE_SECS = MAX_PAYMENT_TERM_SECS = 365 d`, `MIN_CLOSE_DELAY_SECS = 30 d`, `MAX_CLOSE_DELAY_SECS = 365 d`, `MIN_SETTLE_GRACE_SECS = 7 d`, `MAX_SETTLE_GRACE_SECS = 365 d`; the role ids `ROLE_OPERATOR = 1`, `ROLE_PAUSER = 2`, `ROLE_ADMIN = 3`; the destination kinds `DEST_PAYMENTS = 1`, `DEST_TREASURY = 2`, `DEST_RENT_COLLECTOR = 3`, `DEST_COMPLIANCE = 4`, `DEST_CUSTODY = 5`; the external slot's `ASSET_KIND_EXTERNAL = 3`, `EXTERNAL_RAISE_PENDING = 1 << 0`, `EXTERNAL_OUT = 1`, `EXTERNAL_BACK = 2`; the close reasons `CLOSE_RELEASED = 1`, `CLOSE_VOID = 2`; the amendment reasons `AMEND_ADDENDUM = 1` … `AMEND_OTHER = 4`; `REF_SCHEMA_V1 = 1`; `RESERVE_SANDBOX = 1 << 0`; `DISABLED_OP_RECLAIM = 1 << 2`; the queues `QUEUE_DEPOSIT = 1`, `QUEUE_REDEEM = 2`; `HALT_SOURCE_REFRESH = 1`; `CLAIM_WINDOW_DAYS = 31`; `SECONDS_PER_DAY = 86_400`; `MAX_ADAPTERS = 8`; `NAV_SCALE = 10^9`; `VIRTUAL_OFFSET = 1`; `INSTANT_EXIT = 1 << 0`; `SUPPORTED_FEATURES = 0`; `PROGRAM_LAYOUT_VERSION = 1` (again `1` on the new program ID); `SUB_MINIMUM_EXIT_FLOOR_DIVISOR = 10`; `MAX_FULFIL_BATCH = 8`; the category, rule, end-reason and status constants of §3. Domain tags: `"mutav:agency_key:v1"`, `"mutav:guarantee:v1"`, `"mutav:filing:v1"`, `"mutav:closed-history:v1"`, `"mutav:events:v1"`, `"mutav:ref:v1"`, `"mutav:ref-node:v1"`, `"mutav:envelope:v1"`.

**The `short-delays` test build** (a cargo feature of `mutav`) sets four of these constants to 60 s: `MIN_CONFIG_DELAY_SECS` (24 h) and `DEFAULT_CONFIG_DELAY_SECS` (48 h) (ADR 0038 d7), and `DESTINATION_DELAY_SECS` (48 h) and `ADMIN_HANDOVER_DELAY_SECS` (24 h) (ADR 0034 decision 7 and ADR 0020, amended 2026-12-15). Every other constant, `HANDOVER_WINDOW_SECS` included, is the same in both builds, and the default build is unchanged. It is for localnet and devnet only and must never be deployed anywhere else ([deployment and operations](technical-resources/deployment-and-operations.md#the-short-delays-build-localnet-and-devnet-only)): the build embeds the string `MUTAV_BUILD_FLAVOUR=short-delays` in its binary (a static that no instruction reads; the default build holds no such bytes), and the deploy, upgrade, release and watch tooling refuse a binary that holds it on any other cluster (#188).

The operator claim caps bound what a compromised operator key can take: at most `max_claim_per_period` in any 31 consecutive UTC days, counting approved payments in the same window (ADR 0039). The protocol admin tunes that cap as the budget for automatic claims; an approved payment is not refused by it, so a large claim needs no raise, but one that does not fit waits the config delay from its approval, during which the pauser or a guardian may `veto_approval` it. They do **not** bound MUTAV's legal liability, which the valor afiançado sets. Payments above the per-call cap need the protocol admin's `approve_claim` of the exact amount (ADR 0021); while an approval waits on the time lock, MUTAV may pay from its own bank first and the reserve reimburses once the approval exists.

Instant-exit caps live in `ExitParams`, a phase-2 carve ([§13.2](#132-parameters-exitparams)). The redemption queue keeps **no weekly cap**.

## 9. Events

Emitted with `emit_cpi!` for every token movement and every state change the mutav-app indexer and the public transparency page consume. The table is the layout-pass binary's event set (`events.rs`), free to change until the `v2.0.0-devnet` tag and append-only from then (§14.4).

**Two logs** (ADR 0036 decision 14a). A **reserve event** carries `reserve: Pubkey` (the `ReserveConfig` address) and `event_seq: u64`, the reserve's next `VaultState.event_seq`; its bytes are folded into `VaultState.event_hash` (invariants 33, 34). A **protocol event** carries `protocol: Pubkey` and `config_seq: u64`, the next `ProtocolConfig.config_seq`; the protocol log is numbered, not hashed. A hash chain for it is not built now (founder decision, 2026-12-15); it can be added later and would cover events from then on. `RentWithdrawn` is the one event on neither log ([accepted deviations](security/known-limitations.md#accepted-deviations-of-the-layout-pass)). Every event carries `ts: i64` except `GuaranteeState`, `RefsAmended`, `AgencyBookDrift`, `ClaimFilingFinalized`, `GuaranteeFinalized` and `RentWithdrawn` (they always share a transaction with a timestamped event or need no time). After registration a guarantee is named by `(agency_key, agency_seq)`.

**Protocol events** (fields besides `protocol`, `config_seq`, `ts`):

| Event | Fields |
|---|---|
| `ProtocolInitialized` | `admin, pauser, fee_take_bps, min_coverage_ratio_bps, max_cover_adjust_bps_ceiling, rent_collector` |
| `ProtocolConfigUpdated` | `field: u16, old: [u8; 32], new: [u8; 32]` (encoding as `ConfigUpdated`) |
| `ProductCreated` | `product, rules` (the whole `create_product` argument) |
| `ProductStatusChanged` | `product, product_id, product_version, status, by` |
| `ProtocolRoleProposed` / `ProtocolRoleAccepted` / `ProtocolHandoverCancelled` | `role, key, ready_at, expires_at` / `role, old, new` / `role, key, by` (pauser and protocol-admin handovers) |
| `GuardiansUpdated` | `guardians: [Pubkey; 3]` |
| `PauserRevoked` | `by` |
| `Paused` / `Unpaused` | `by` |
| `ProtocolDestinationProposed` / `ProtocolDestinationActivated` / `ProtocolDestinationCancelled` | `kind, key, effective_at, expires_at` / `kind, old, new` / `kind, key, by` (kind 3, the rent collector; kind 4, the compliance account) |

(`ProductCreated` and `ProductStatusChanged` carry `product`, the product account, besides `config_seq`.)

**Reserve events** (fields besides `reserve`, `event_seq`, `ts`):

| Event | Fields |
|---|---|
| `ReserveInitialized` | `reserve_index, jurisdiction, status_flags, operator, reserve_mint, reserve_token_program, share_mint, coverage_ratio_bps, payments_account, treasury_account, mutav_capital_wallet, caps, product_mask, risk_band_min, risk_band_max, close_delay_secs, settle_grace_secs` |
| `ReservePromoted` | — |
| `ConfigUpdated` | `field: u16, old: [u8; 32], new: [u8; 32]`. Integers little-endian in the first bytes, zero-padded; `Pubkey`s and hashes as is. `field` ids are an append-only table in `constants.rs` (`CONFIG_FIELDS`), shared by `ConfigUpdated` and `ProtocolConfigUpdated`: `operator` 2, `reserve_mint` 4, `reserve_token_program` 5, `reserve_decimals` 6, `share_mint` 7, `coverage_ratio_bps` 8, `fee_take_bps` 9, `payments_account` 10, `treasury_account` 11, `investor_allowlist_root` 12, `paused` 14, `feature_flags` 15, `mutav_capital_wallet` 16, `admin` 1, `pauser` 3, `pending_admin` 18, `pending_operator` 19, `pending_pauser` 20, `guardians[0..3]` 21–23, `min_coverage_ratio_bps` 24, `max_cover_adjust_bps_ceiling` 25, `rent_collector` 26, `pending_rent_collector` 27; `caps.*` 100, 101, 103, 104, 107, 108, 110–113 and `caps.max_nav_move_bps` 206; `max_cover_adjust_until` 114, `product_mask` 115, `risk_band_min` 116, `risk_band_max` 117, `close_delay_secs` 118, `settle_grace_secs` 119, `disabled_ops` 120, `status_flags` 121, `pending_payments_account` 122, `pending_treasury_account` 123, `caps.max_new_cover_per_period` 124, `caps.max_open_provisions` 125, `max_held_bps` 126, `max_value_age_secs` 127 (ADR 0041), and, outside `CONFIG_FIELDS` because they are fields of `ExternalSlot`, `custody_account` 128 and `pending_custody_account` 129 (ADR 0043). **Retired, never reused** (ADR 0019): 13, 17, 102, 105, 106, 109, 200–205, 300–319 |
| `RoleProposed` / `RoleAccepted` / `HandoverCancelled` | `role, key, expires_at` / `role, old, new` / `role, key` (the reserve's operator handover) |
| `OperatorRevoked` | `by` |
| `DestinationProposed` / `DestinationActivated` / `DestinationCancelled` | `kind, key, effective_at, expires_at` / `kind, old, new` / `kind, key, by` (kinds 1, 2 and 5) |
| `AllowlistRootUpdated` | `root` |
| `AgencyBookOpened` | `agency_key, books_opened` |
| `GuaranteeRegistered` | `guarantee_id, agency_key, agency_seq, creation_index, product_id, product_version, risk_band, refs_root, covers: [u64; 4], remaining_cover_total, coverage_required, active_guarantees` |
| `GuaranteeState` | `agency_key, agency_seq, record: [u8; 184]` (the account's `data[8..192]` after the change), `state_hash`, `mutation_seq`, and the book after the change: `remaining_cover_sum, provisions_sum, guarantee_count`. Emitted by every guarantee mutation (invariant 35) |
| `CoverAdjustmentProposed` | `agency_key, agency_seq, refs_root, old_covers, covers, ready_at` |
| `CoverAdjusted` | `agency_key, agency_seq, old_refs_root, refs_root, old_covers, covers, remaining_cover_total, coverage_required, cover_adjusted_at, cover_anniversary_at` |
| `CoverAdjustmentCancelled` | `agency_key, agency_seq, by, refs_root` (the dropped proposal's root) |
| `LiabilityEnded` | `agency_key, agency_seq, reason, liability_end_ts, claims_tail_until, returned, status` |
| `RefsAmended` | `agency_key, agency_seq, old_refs_root, new_refs_root, reason` (no `ts`) |
| `GuaranteeClosed` | `agency_key, agency_seq, reason, from_status, released_cover, remaining_cover_total, coverage_required, active_guarantees` |
| `FeesContributed` | `invoice_ref_hash, gross, take, net, fees_in_total, fee_take_total, brs_balance` |
| `IncomeSwept` | `income_ref_hash, period: u32, amount, inbox_after, income_total, brs_balance` |
| `UnsolicitedSkimmed` | `account: u8, source, amount, unsolicited_after` (ADR 0024) |
| `UnsolicitedClassified` | `amount, inbox_after, unsolicited_after` |
| `UnsolicitedBooked` | `ref_hash, kind: u8, amount, unsolicited_total, backstop_total, brs_balance` |
| `UnsolicitedReturned` | `source: u8, from, mint, amount, destination, ref_hash, burned_surplus_shares_total` (`mint` default for lamports, `destination` default for a burn) |
| `ClaimFiled` | `agency_key, agency_seq, leg, category, amount, notice_ref_hash, accrued_until_ts, request_complete_ts, debt_calc_hash, provisions_after, coverage_required_after` |
| `ClaimApproved` | `agency_key, agency_seq, leg, notice_ref_hash, amount, revision, previous_amount, max_claim_per_call` |
| `ClaimApprovalVetoed` | `agency_key, agency_seq, leg, notice_ref_hash, amount, approved_at, by` (ADR 0039) |
| `ClaimWithdrawn` | `agency_key, agency_seq, leg, notice_ref_hash, amount, revision, by, provisions_after` (ADR 0038 d5) |
| `AgencyExposureLimitSet` | `agency_key, old_limit, new_limit` (ADR 0038 d3) |
| `ConfigChangeProposed` / `ProtocolConfigChangeProposed` | `ready_at, expires_at, params` (ADR 0038 d7; the protocol one on the protocol log) |
| `ConfigChangeActivated` / `ProtocolConfigChangeActivated` | — |
| `ConfigChangeCancelled` / `ProtocolConfigChangeCancelled` | `by` |
| `ClaimPaid` | `agency_key, agency_seq, leg, amount, notice_ref_hash, payments_account, provisions_after, coverage_required_after, window_paid, brs_balance_after, claims_paid_total` |
| `AgencyBookDrift` | `agency_key, agency_seq, field` (1 = cover, 2 = provisions), `book_before, delta, mutation_seq` (no `ts`) |
| `PayoutSettled` | `agency_key, agency_seq, notice_ref_hash, settlement_hash` |
| `LateSettlementRecorded` | `agency_key, agency_seq, notice_ref_hash, settlement_hash` |
| `ClaimFilingFinalized` | `agency_key, agency_seq, notice_ref_hash, record: [u8; 152], final_state_hash, closed_history_root, closed_history_count` (no `ts`) |
| `GuaranteeFinalized` | `agency_key, agency_seq, record: [u8; 184], final_state_hash, closed_history_root, closed_history_count` (no `ts`) |
| `DepositRequested` / `DepositCancelled` / `SharesClaimed` | `owner, seq, assets, min_shares_out` / `owner, seq, assets, by` / `owner, seq, shares` |
| `DepositFilled` (one per fill) | `owner, seq, assets, shares, nav, shares_outstanding_after, net_assets_after` |
| `DepositsFulfilled` | `from_seq, to_seq, assets, shares, nav, deposited_assets_total, minted_shares_total` |
| `RedeemRequested` | `owner, seq, shares, min_assets_out` |
| `RedeemFilled` (one per fill) | `owner, seq, shares, assets, nav` |
| `RedeemsFulfilled` | `from_seq, to_seq, shares, assets, nav, idle_free_capital, redeemed_shares_total, redeemed_assets_total` |
| `RedeemCancelled` | `owner, seq, shares_returned, by` |
| `DepositParked` / `RedeemParked` | `owner, seq, assets, by` / `owner, seq, shares, by` (ADR 0030) |
| `AssetsClaimed` | `owner, seq, assets` |
| `QueueHeadsAdvanced` | `redeem_head, deposit_head` |
| `StateRefreshed` | `stable_assets, coverage_required, surplus, provisions, nav_per_share, mode, prev_nav_per_share, inflow_nav, guard_nav, shares_outstanding, net_assets, fulfil_halted` |
| `FulfilHaltRaised` | `prev_nav_per_share, guard_nav, inflow_nav, max_nav_move_bps, source` |
| `ModeChanged` | `from, to, deficit` |
| `FulfilHaltCleared` | `nav_per_share` |
| `ReserveFrozenDetected` | `token_account` |
| `ExternalSlotAdded` | `slot` (the slot account), `slot_index: u8` (`1..=8`: bit `slot_index − 1` of the bitmap) (ADR 0043) |
| `ExternalBoundsSet` | `old: ExternalBounds, new: ExternalBounds` (`cap_bps, haircut_bps, max_age_secs, raise_period_secs, max_raise_per_period`). Tightened at once by `set_external_bounds`, or changed by an activated config change |
| `ExternalMarkdownSet` | `by, old_bps, new_bps`. Raised at once by `mark_down_external` (`by` the signer), or lowered by an activated config change (`by` the protocol admin) |
| `ExternalValuePosted` | `value_before, value_after, attestation_hash: [u8; 32]`. Lowered at once by `post_external_value` (equal when it only confirms the value), or raised by an activated config change |
| `ExternalMoved` | `direction: u8` (`EXTERNAL_OUT = 1`, `EXTERNAL_BACK = 2`), `custody_account, amount, value_before, value_after, brs_balance_after` (`move_to_custody`, `return_from_custody`) |

**Unsequenced:** `RentWithdrawn { account, amount }` (`withdraw_excess_rent`, §5.9).

`idle_free_capital` makes head-of-line blocking visible on the transparency page. MUTAV capital is visible through `DepositsFulfilled` / `RedeemFilled` filtered by `mutav_capital_wallet`.

**Removed by the layout pass:** `VaultInitialized` (→ `ProtocolInitialized` + `ReserveInitialized`), `PaymentsAccountUpdated`, `TreasuryAccountUpdated` (→ `DestinationActivated`); every event's `config` field became `reserve` (or `protocol`); `guarantee_id` is replaced by `(agency_key, agency_seq)` after registration; the two-leg cover fields by `[u64; 4]` arrays; `PayoutSettled.pix_e2e_hash` by `settlement_hash`. The designed `ExonerationNotified`, `KeysReturned` and `GuaranteeExhausted` are not built: `LiabilityEnded` and `GuaranteeState` carry them. **Removed before the pilot freeze** (ADR 0019): `RolesUpdated`, `PayoutLate`, the adapter and claim-notice events, and the always-constant fields listed in ADR 0019.

**Added later.** From the tag, existing events never change fields; new information goes in a new event ([§14.4](#144-client-and-idl-compatibility)), and the indexer skips unknown discriminators (the client's `decodeMutavEvents` throws on an unknown MUTAV event, so a new event needs a client release first). The five `External*` events were appended for ADR 0043. Later features append their own: the claim notices (`ClaimNoticeFlagged`, `ClaimNoticeClosed`), the adapters (`AdapterWhitelisted`, `AdapterRemoved`, `Allocated`, `Deallocated`), `tighten` (`Tightened`) and phase 2 ([§13.8](#138-events)).

## 10. Errors

The layout-pass binary's errors, in enum order (`errors.rs`). The pilot list was renumbered once for the new program ID (plan D30: variants the new binary cannot raise were dropped, then the new ones appended); from the `v2.0.0-devnet` tag it is **append-only**.

`Unauthorized`, `RolesNotDistinct`, `Paused`, `InvalidParameter`, `InvalidMint`, `UnsupportedMintExtension`, `ReserveFrozen`, `UnderCovered`, `InsufficientFreeCapital`, `InsufficientLiquidBalance`, `FulfilHalted`, `TvlCapExceeded`, `GuaranteeCapExceeded`, `GuaranteeNotActive`, `OpenClaims`, `ExceedsRemainingCover`, `ClaimNotFiled`, `ClaimCallCapExceeded`, `ClaimPeriodCapExceeded`, `InvalidPaymentsAccount`, `PayoutAlreadySettled`, `NotAllowlisted`, `RequestTooSmall`, `RequestTooLarge`, `InvalidRequestStatus`, `QueueOrderViolation`, `PostCpiCheckFailed`, `MathOverflow`, `FeatureNotSupported`, `InvalidTreasuryAccount`, `UnsupportedVersion`, `InvalidIncomeSource`, `IncomeExceedsInbox`, `InvalidTokenProgram`, `ClaimNotPaid`, `DuplicateParam`, `ExpectedAmountMismatch`, `NavOutOfBounds`, `NoPendingHandover`, `HandoverExpired`, `GuaranteeHasPayments`, `HandoverPending`, `RefreshRequired`, `PriceLimitNotMet`, `ReserveUnderwater`, `NoSharesOutstanding`, `ClaimRevisionMismatch`, `CoverAdjustmentOff`, `CoverAdjustTooSoon`, `CoverAdjustmentOutOfBounds`, `AdjustmentPending`, `AdjustmentNotReady`, `CoverAdjustmentCapExpired`, `AdjustmentExpired`, `ClaimNeedsApproval`; then the layout pass: `ProductNotActive`, `ProductLimitReached`, `NotEligible`, `ReserveSandboxed`, `CategoryNotAllowed`, `AccruedAfterLiabilityEnd`, `AssetNotReturned`, `ClaimsTailNotSet`, `ClaimsTailEnded`, `ClaimsTailOpen`, `InvalidGuaranteeStatus`, `AgencySeqMismatch`, `GuaranteeNotClosed`, `ReclaimDisabled`, `RentCollectorNotSet`, `CloseDelayNotElapsed`, `LiveFilings`, `FilingNotClosable` (ADR 0036), `DurableNonceRefused`, `DestinationPending`, `NoPendingDestination`, `DestinationNotReady`, `HandoverNotReady` (ADR 0034), `RefsRootMismatch` (`amend_refs`, ADR 0036 decision 15), `NewCoverBudgetExceeded`, `AgencyExposureLimitExceeded`, `OpenProvisionsCapExceeded`, `LooseningNeedsDelay`, `ConfigChangeNotReady` (ADR 0038), `EndBeforeRegistration` (unused since the L-P1-1 swap), `StaleRoleTarget`, `CannotVetoOwnRemoval` (audit #5), `NothingToSkim`, `InvalidIncomeKind`, `UnsolicitedExceedsBalance`, `InvalidReturnSource` (ADR 0024), `VetoerChangeMustStandAlone` (audit #5 follow-up), `FilingStillOpen` (`record_late_settlement`, audit #5 E-P1-1), `DepositsStopped` (audit #5 AV-P2-3), `ComplianceAccountNotSet` (audit #5 R5T-2), `ApprovalNotReady`, `ClaimNotApproved` (ADR 0039), `AssetSlotMismatch`, `ExternalCapExceeded`, `SettlementFloorBreached`, `ExternalValueStale`, `ExternalMarkedDown`, `ExternalRaisePending`, `ExternalRaiseLimitExceeded`, `ExternalMarkdownChanged`, `InvalidCustodyAccount` (ADR 0041, ADR 0043).

- A book whose key does not match the argument fails with Anchor's `ConstraintSeeds`; a missing book or guarantee with `AccountNotInitialized`; a second `init` of an existing account with the System program's "already in use" ([accepted deviations](security/known-limitations.md#accepted-deviations-of-the-layout-pass)).
- An expired pending destination reuses `HandoverExpired`.
- `ClaimCallCapExceeded` means a payment above `max_claim_per_call` without a matching approval (ADR 0021). `InvalidTokenProgram`: every instruction that moves BRS refuses a token program other than `reserve_token_program`.
- The asset-slot errors: `AssetSlotMismatch`, the reserve's asset-slot account is missing or is not the expected one (a gate, a kind 5 destination instruction, or a config change with an external-slot param); `ExternalCapExceeded`, `ExternalValueStale` and `ExternalMarkedDown` refuse a `move_to_custody`, and a `fulfil_deposits` while the slot's booked value does not fully count; `SettlementFloorBreached` refuses a `move_to_custody`; `ExternalRaisePending` refuses `fulfil_deposits` while a change that can raise the external value is pending; `ExternalRaiseLimitExceeded` refuses a raise above the limit for the period, when proposed or activated; `ExternalMarkdownChanged` refuses a lowering whose `from` is no longer the markdown in place; `InvalidCustodyAccount` refuses an account that is not the pinned custody account, or one that fails the custody-account checks.

Later features append their own, in the order they ship: the claim notices (`ClaimNoticePending`, `NoticeNotResolved`), the adapters (`AdapterNotWhitelisted`, `AdapterCapExceeded`, `WorsensCoverage`, `StalePrice`, `PriceDeviation`; `SettlementFloorBreached` is already in the list), ADR 0034's deferred items (`NotTighter`, `NewCoverBudgetExceeded`) and phase 2 ([§13.9](#139-errors)). A re-added error takes a new code.

---

## 11. Requirements from the adversarial review

The adversarial review (four reviews, 79 findings) proposed 48 changes (PC-1…PC-48). The table maps those relevant to the program. **Status:** *Adopted* = in this spec; *Partial* = the core is in, details are TBD; *Not adopted* = the project document chose differently or has not decided; the item is listed in §12. Off-chain items (PC-25 multisig hygiene, PC-33 funding structure, PC-39 agency fee share, PC-41 tenant disclosures, PC-44–PC-48 instrument, pilot sizing, pitch and evidence) are out of the program's scope.

| PC | Requirement | Status | Spec |
|---|---|---|---|
| PC-1 | Payouts only to MUTAV's whitelisted payments account; `Payout` PDA; PIX settlement proof; SLA flag | Adopted, with the payment and settlement recorded on `ClaimFiling` (ADR 0019). The SLA flag is not on-chain: the SLA belongs to the operator platform (ADR 0019). `agency_bank_hash` not adopted | §3.6, §5.4 |
| PC-2 | Filings through the platform, operator is the only on-chain writer; `agency_id` on each guarantee; on-chain 15-day filing check; evidence/declaration hashes | Partial: operator-only and `agency_id` adopted; the filing window is checked in the platform, not on-chain (founder decision, 2026-12-15); separate evidence hashes TBD | §2, §3.5, §5.4 |
| PC-3 | Recoveries and cures flow back to the reserve (`record_recovery`) | Not adopted (open decision) | §12 |
| PC-4 | Seasoning period and max rent per guarantee | Not adopted | §12 |
| PC-5 | One guarantee per lease, enforced by the PDA seed | Adopted (seed by `id`; `id` derivation off-chain) | §3.5 |
| PC-6 | Status lifecycle tied to legal release (Active → Defaulted → LeaseEnded → Settled) | Adopted in the fiança form (ADR 0012): `ACTIVE`, `EXONERATING`, `LEASE_ENDED`, `EXHAUSTED`, `CLOSED`, with a claims tail. No separate `Defaulted` state: open notices and filings carry the default | §3.5.1, §5.2 |
| PC-7 | No fee-current precondition on claims | Adopted (no such check) | §5.4 |
| PC-8 | Exit-draw preconditions (lease-end state, evidence hash) | Partial (ADR 0012): claim categories, `debt_calc_hash` on every filing, key handover required for damage and abandonment, no debts accrued after the liability end | §3.13, §5.4 |
| PC-9 | Exit deductible and per-unit cap | Not adopted | §12 |
| PC-10 | Gate scope: capital flows, new guarantees, allocations; never payouts; property test | Adopted | §1, §4, §5.4 |
| PC-11 | Under-coverage mode | Adopted | §6 |
| PC-12 | Provision booked at filing | Partial: provision = filed amount; full-leg and expected-exit terms TBD | §5.4 |
| PC-13 | Payouts senior to redemptions for the liquid buffer | Partial: redemption fills and allocations leave `provisions` (filed claims) in liquid BRS (`liquid_budget`, ADR 0011); once claim notices are built (before outside capital), both queues close while a notice is open (missed rent known, not yet provisioned); unfiled exposure is not reserved | §4, §5.4, §5.5, §5.7, §12 |
| PC-14 | Coverage ratio floor as a program constant | *Accepted in ADR 0016 (2026-10-15):* `MIN_COVERAGE_RATIO_BPS = 1_000` (0.10); `coverage_required` never below provisions | §3.1, §12 |
| PC-15 | Fees streamed into NAV over 30 days | Not adopted (fees raise NAV on receipt) | §5.3, §12 |
| PC-16 | Explicit TESOURO coverage weight | Not adopted: once an adapter adds it, TESOURO counts toward coverage at its bounded price, within the settlement floor and its adapter's limits (ADR 0018) | §4, §5.7, §12 |
| PC-17 | Bounded TESOURO price (accrual ceiling, staleness, deviation) | Adopted; stale-haircut behaviour TBD | §7 |
| PC-18 | In-transit conversion bucket for TESOURO | Not adopted | §5.7, §12 |
| PC-19 | Mint-extension check at whitelisting | Adopted; extended by ADR 0017 to `ScaledUiAmount`, `InterestBearingConfig` and `Pausable` | §5.1 |
| PC-20 | Split reserve token accounts; freeze detection, fail closed | Adopted (proof-of-reserves breaker and second vault are off-program) | §3.3, §5.8 |
| PC-21 | Split operator roles across separate keys | Not adopted (single operator) | §12 |
| PC-22 | Multisig above a payout threshold | Adopted as an over-cap approval (ADR 0021): the operator pays within its caps; above the per-call cap, the admin's `approve_claim` of the exact amount | §5.4 |
| PC-23 | Guardian that can only reduce privilege | Partial: the pauser and the guardians pause, veto and revoke the operator (ADR 0044) | §2, §5.1 |
| PC-24 | Granular pause that never traps funds | Partial: `cancel_*`/`claim_*` never pausable; granular flags TBD | §5.1 |
| PC-26 | Capped sub-authority per adapter; master authority never in a CPI | Adopted | §3.9, §5.7 |
| PC-27 | Pinned adapter code and post-CPI checks | Partial: post-CPI checks adopted; slot pinning TBD. If adopted, the pinned slot and upgrade authority go in the adapter's `AdapterState` (ADR 0019) | §3.9, §5.7 |
| PC-28 | Request size limits | Adopted (values TBD) | §5.5, §8 |
| PC-29 | Partial head fills and cancel semantics | Partial: the pilot fills whole requests, with owner cancel (no cooldown) and a permissionless head-advance crank against cancel spam. ADR 0010's head-only partial fills, minimum fill and remainder, and claim between fills return as a carve after the hackathon (ADR 0019); fills refused while a claim notice is open (ADR 0011) once notices are built | §3.8, §4, §5.4, §5.5, §5.8 |
| PC-30 | Queued redemptions take priority over new guarantees | Not decided | §12 |
| PC-31 | Fixed fulfil epochs with a permissionless fallback | Not adopted (admin fulfils at NAV at fulfil) | §12 |
| PC-32 | Share transfers gated to verified wallets | Not decided | §12 |
| PC-34 | MUTAV backstop disclosed on-chain | Adopted for disclosure (ADR 0012): `mutav_capital_wallet`, `backstop_amount`, `backstop_commitment_hash`, `backstop_reimbursed_total`. The commitment itself is off-chain | §3.1, §3.2, §6 |
| PC-35 | Junior/senior share classes | Not decided | §12 |
| PC-36 | Take-rate holdback, applied prospectively | Not adopted | §12 |
| PC-37 | Per-guarantee terms bounded by config maxima | Adopted as absolute per-lease covers (ADR 0006) | §3.5, §5.2 |
| PC-38 | Agency loss-ratio gate | Not adopted (pricing tiers stay off-chain) | §12 |
| PC-40 | Public claims ledger with an SLA clock | Partial: `ClaimFiling` timestamps (`filed_at`, `paid_at`, `settled_at`) and the claim events are public; the SLA clock and per-agency figures are computed off-chain (ADR 0019) | §3.6, §5.4 |
| PC-42 | Only hashes and amounts on-chain | Adopted | Conventions, §3 |
| PC-43 | Hard on-chain caps | Partial: TVL, per-guarantee, per-call and per-31-day claim caps adopted; new cover per 31 days (`max_new_cover_per_period`, R$1.35M at deploy, founder decision 2026-12-08), per-agency exposure (`AgencyBook.exposure_limit`) and open provisions (`max_open_provisions`) built by ADR 0038, the last two off (0); the settlement floor returns with adapters (ADR 0019); `max_guarantees` TBD | §8 |

## 12. Open questions

**From the project document's open items (§8) that affect the program:**

1. **Nora PDA whitelist and CPI burn.** Can a program-owned (PDA) token account be a whitelisted BRS mint destination, and is `burn` callable via CPI? This decides whether fees can be minted straight into `reserve` and whether claim payments can burn in-program, or whether both keep going through MUTAV's operator and payments wallets as specified here.
2. **TESOURO price account layout.** The layout of Etherfuse's `BondPrice` account, how the price is published and how often, and whether TESOURO is fixed-rate (LTN) or Selic-linked. This sets the adapter's price fields (`AdapterState`, §3.9) and the accrual-curve `y_max`. Until confirmed, the adapter ships as interface + mock only.
3. **Cap values.** The pilot values are decided (ADR 0028; §8). Open: how the caps scale for mainnet beyond the pilot (when `max_tvl`, `max_cover_per_guarantee` and the claim caps rise, and on what evidence).
4. **Take rate.** The value of `fee_take_bps` (program maximum 30%).
5. **Recoveries.** Whether recoveries flow back to the reserve (would add a `record_recovery` instruction, PC-3).
6. **BRS↔TESOURO path.** No direct path exists on Solana today (Etherfuse mints and redeems against USDC). `allocate`/`deallocate` against a real venue may need an async conversion state (PC-18). Until a path exists the pilot reserve is BRS only (ADR 0018).

**Raised while writing this spec:**

7. **Share treatment of MUTAV capital.** *Resolved (ADR 0008):* MUTAV uses the async flow and holds shares like any investor.
8. **`withdraw_surplus` destination.** *Resolved:* the instruction is removed (ADR 0008).
9. **Withdrawing MUTAV's take.** *Resolved (ADR 0007):* `contribute_fees` sends the take directly to the whitelisted `treasury_account`. There is no `fees` account and no `withdraw_fees`.
10. **Pause scope.** *Resolved (ADR 0008):* pause stops capital flows, new guarantees and allocation; fees (ADR 0009), claims, settlement, claim notices, `refresh`, `cancel_*` and `claim_*` stay open. Granular flags (PC-24) are still optional.
11. **`fulfil_deposits` in under-coverage.** *Resolved (ADR 0008):* allowed. It is the recapitalization path.
12. **NAV denominator.** Whether shares escrowed in `pending_redemptions` stay in `shares_outstanding` until fulfilment (current text: yes, they are only removed when a fill burns them). This also decides whether queued holders share in phase-2 instant-exit haircuts (current text: they do).
13. **Provision formula.** Provision = filed amount (current text) or the full outstanding default leg plus an expected-exit term (PC-12). Also: how a filed claim that MUTAV later withdraws releases its provision.
14. **Filing window on-chain.** *Closed (founder decision, 2026-12-15):* the 15-day filing window is checked in the platform and decided off chain; the program does not check it (PC-2, §5.4).
15. **Program-level time lock and multisig split.** Rely on the Squads time lock only, or also delay privilege increases on-chain. The Squads v4 time lock applies to the **whole** multisig and counts from approval, so with one multisig every `fulfil_redeems` waits as long as a program upgrade. Options: (a) one multisig with a moderate time lock (e.g. 24 h; fills are priced at NAV at execution, so the delay only postpones them), or (b) an `upgrade` multisig as upgrade authority (72 h–7 d) and a separate `admin` multisig as `VaultConfig.admin` with a shorter time lock ([§14.5](#145-upgrade-runbook)). Needs an ADR. **Closed (ADR 0020): option (b), two multisigs with the same members, a short admin time lock and a long upgrade time lock.**
16. **Pauser powers.** Can the pauser appoint the replacement operator, or only revoke? Can it unpause? **Closed (ADR 0020):** the pauser only pauses and revokes the operator; appointment and unpause stay with the admin.
17. **`coverage_ratio_bps` floor.** *Accepted in ADR 0016 (2026-10-15):* a program constant floor of 0.10 (`MIN_COVERAGE_RATIO_BPS = 1_000`, the worst-case floor of business rule 9w), with `coverage_required = max(ceil(c × remaining_cover_total), provisions)`. Devnet starts at 0.10. (Since then ADR 0022 added the stress term to `coverage_required` (§4) and ADR 0028 set devnet `c` to 0.25.) A per-lease tail floor is a later ADR.
18. **Allocation gate.** Must the allocated amount itself fit in `free_capital`, or is the coverage post-condition plus the settlement floor and the per-slot limits enough?
19. **Per-invoice idempotency for fees.** *Resolved (ADR 0009):* a receipt PDA seeded by `invoice_ref_hash` (since ADR 0019 an `IncomeReceipt` of kind `FEE`).
20. **Virtual offset and seed deposit.** *Resolved (2026-10-06):* `k = 0`, so `V = 1`: one share is worth 1 BRS at launch with the 6-decimal share mint. No seed deposit is minted at `initialize`. Rationale: NAV ignores direct transfers (internal accounting, invariant 1), and deposits are allowlisted and fulfilled by the admin, so a larger offset is not needed against first-depositor inflation. `PRICE_SCALE = NAV_SCALE = 10^9` (§8).
21. **NAV-move threshold X**, staleness window, deviation bound and stale-price behaviour (fail vs haircut). The clearing path for `fulfil_halted` is proposed in ADR 0015: an admin `clear_fulfil_halt` that also resets the guard's baseline (pending founder confirmation). ADR 0017 proposes measuring the move net of verified inflows, so fees and swept income no longer trip it.
22. **Adversarial-review items not yet decided:** PC-4, PC-8 (beyond ADR 0012), PC-9, PC-13 (beyond filed claims), PC-15, PC-16, PC-21, PC-30, PC-31, PC-32, PC-35, PC-36, PC-38, PC-43 (extra caps). See §11. PC-29 is resolved by ADR 0010; PC-6, PC-22 and PC-34 by ADR 0012. *The yearly rent readjustment is resolved by ADR 0032* (`adjust_cover` proposes, `finalize_cover_adjustment` applies after 48 hours; increase only, one capped step per anniversary window, under a dated cap). Still open: an `amend_guarantee` for signed addenda (a negotiated raise above the index, renewals, a new cap schedule; Súmula 214) and for a change of the landlord's mandate; and counsel's confirmation of the guarantee contract's readjustment clause before the first adjustment on mainnet (ADR 0032).

**Raised by the redemption-liquidity design (ADRs 0010, 0011):**

23. **Partial fills (PC-29).** *Resolved (ADR 0010):* head-only partial fills, each at the NAV of its fill; claim between fills; owner cancel returns the unfilled remainder, keeps filled assets claimable, and needs no cooldown.
24. **Partial-fill floors.** Values of `min_fill_assets` (proposed R$500; carved back with the ADR 0010 partial fills) and `min_request` / `max_request` (devnet R$1,000 / R$100,000). Whether a per-owner limit on open requests (e.g. 3) and a short re-request cooldown are wanted on top of the `advance_queue_head` crank.
25. **`max_assets` and PC-30.** `fulfil_redeems(count, max_assets)` lets the admin hold surplus back from the queue to back new guarantees (discretion over *how much*, never over *order*), and a funded phase-2 earmark is senior to new guarantees because `register_guarantee` must fit in the `free_capital` computed before it (invariant 16). Confirm both; PC-30 itself stays open. Also for phase 2: whether "queue empty" for `fund_exit_buffer` should mean "no request older than a short grace period" instead of `pending_redeem_shares == 0`, so one small standing request cannot block refills.
26. **Claims-senior liquidity (PC-13, part).** `liquid_budget = brs_balance − provisions` (minus `earmark_eff` in phase 2) caps redemption fills, and `allocate` keeps `brs_balance ≥ provisions + earmark_eff`. Confirm. Once a slot holds value, the settlement floor (§8, ADR 0041; built for redemption fills and `move_to_custody`) also keeps `provisions + max_claim_per_period` in the settlement asset.
27. **`RedeemRequest` seeds.** Seeding by `seq` makes concurrent `request_redeem` calls race on `next_redeem_seq` (one fails and retries). Alternative: seeds `["redeem", config, owner, client_nonce]` with `seq` still stored and checked by `fulfil_redeems`. **Closed (ADR 0023):** keep the `seq` seeds; a client whose seq was taken retries with the next one.
28. **Earmark form.** Accounting-only inside `reserve` (this spec) or a separate `["exit_buffer", config]` token account. The accounting form keeps the earmark spendable by `pay_claim` and adds no freeze-exposed account.
29. **Claim-notice definition.** On-chain meaning of "an unprovisioned claim is pending": the operator flag `flag_claim_notice` at the first missed-rent signal, **built before outside capital** (not in the devnet binary, ADR 0019) and gating `fulfil_deposits`, `fulfil_redeems` and phase-2 `instant_redeem` ([§5.4](#54-claims-and-payouts-operator)). The flag's timing is the main residual front-running risk (MUTAV controls the operator); the notice SLA and how it shows on the transparency page need confirming.
30. **Effectiveness of the MUTAV bar.** If shares are freely transferable (PC-32), MUTAV or any holder can move shares to another allowlisted wallet and dodge the bar, the holding period and the per-wallet caps. Options: allowlist leaves of the form `hash(wallet, identity_hash)` with caps keyed by identity (LGPD review: a salted hash, not personal data), and/or restricting share transfers.
31. **Haircut curve.** The integral curve and pilot parameters in §13.4 (50 bps floor, +600 bps at the full target, quadratic, 10% marginal cap, 7-day pressure epoch) are proposals, to be re-calibrated before enabling.
32. **Queue liveness under notices.** While any notice is open the queues wait; a notice closes only when the claim is paid, the leg is fully provisioned, or the notice is withdrawn. Confirm that this delay is acceptable, or narrow the queue gate to requests owned by `mutav_capital_wallet` / `exit.barred` (instant exit keeps the global gate).
33. **`MAX_ADAPTERS`.** *Resolved (2026-10-06):* `MAX_ADAPTERS = 8`. Since ADR 0019 it is the width of `ReserveConfig.adapter_bitmap`; per-adapter state (and PC-27 pinning, if adopted) lives in each `AdapterState` PDA. Since ADR 0041 the bitmap counts asset slots of any kind.

**Raised by the devnet fork test (plan Task 13):**

34. **Authorities of the devnet BRS mint.** Read on 2026-10-06 from devnet. `BRS2CELW6Cueo2mrMUVvAr5GDT7Pw8TeostC2JLMpBk4` is a classic SPL Token mint (not Token-2022), with 6 decimals, so it passes the mint guard. Its **mint authority** is `7764rLMKF8fd4daejEESKBDPjE5EQBEQNgKCKNCpMwJv`, a 186-byte account owned by program `9fBSeVHUCaHHUzkktiRp5Yn35emxx3S1ERzn7oHsi8je` (presumably Nora's minting program). Its **freeze authority** is `nora7ZTxmDrLdVheVazpsthHFB8u3JzgHeyh9foTZWC`, a system-owned wallet, so a single key can freeze any BRS token account, the reserve's included. Freeze detection (`refresh`, Task 10) and the fail-closed `stable_assets` cover this. Still to confirm with Nora:
    - who holds the freeze key on mainnet, and under what policy (multisig, published freeze criteria);
    - whether the mainnet mint has the same authorities and stays classic SPL;
    - whether the mint authority's program can be upgraded (and so change mint policy).

**Raised by the fiança alignment (ADR 0012).** Items marked *[counsel]* need a legal opinion before the instrument is signed.

35. **Claims-tail length.** How long after the keys, or after an effective exoneration, may claims still be filed? It must cover debts that are liquidated late (inspections, cost bills, judgments). It can be no longer than the 3-year prescription of rent claims (CC 206 §3º I). Could the instrument set a shorter contractual filing period? *[counsel]* `create_product` now refuses a zero tail (founder decision 2026-12-15), so no product, and no new product version, can be created for the real pilot or mainnet until this question sets the value. Devnet and the pilot demo use a working value of 365 days for product 1 v1 (`productV1()` in [`scripts/devnet/lib/compose.ts`](../scripts/devnet/lib/compose.ts), `product_v1()` in [`tests/src/helpers/products.rs`](../tests/src/helpers/products.rs)); it is not counsel's answer.
36. **Payment term N** (`payment_term_secs`). Is a contractual term of N business days from a complete payment request effective against automatic mora (CC 397), now that MUTAV waives the benefício de ordem and is principal pagador? What evidence makes a request "complete"? *[counsel]*
37. **Exhaustion as extinção.** Does a limited fiança whose ceiling is exhausted count as "extinção" of the guarantee for the LI 59 §1º IX liminar? Can the instrument say so expressly? Does `EXHAUSTED` (and the notice that follows `GuaranteeExhausted`) change the eviction track as `12-eviction-cost-south.md` §6 assumes? *[counsel]*
38. **Accessories inside the ceiling.** Does a ceiling that expressly includes interest, penalties, court costs and fees fully displace CC 822? Will a court add monetary correction or fees on top of a fixed R$ ceiling? *[counsel]*
39. **Under-coverage and insolvency.** Can a landlord rely on CC 826 (insolvency without a judicial declaration) in a lease, or does LI 40 II displace it? Could a public reserve deficit serve as evidence of insolvency (CC 955)? Can the instrument waive CC 826 and keep only the LI 40 list? Is the two-layer disclosure (§6) enough? *[counsel]*
40. **Early-termination penalty** (LI 4). *Decided at protocol level:* the protocol accepts category 5 (`CAT_EARLY_TERMINATION`) as a known code. Whether a product covers it is decided per product version through `create_product` (config delay, guardian veto). Rental product v1 excludes it for the pilot. The protocol has no per-category sub-limit, so a covered penalty would share the leg-2 exit sub-limit; a separate cap needs its own ADR. Open for counsel: a fiador owes the penalty by default (CC 822; STJ REsp 1.906.869), so the fiança instrument must exclude it expressly while v1 is in force. *[counsel]*

    Options if a later product version covers it:

    - (a) **Shared exit cap:** category 5 on leg 2 with `RULE_REQUIRES_RETURN`, sharing the 6× exit sub-limit with damage, legal and recovery costs. No program change; a product version through `create_product`. Market precedent: Loft / Fiança Aluguel, with one exit cap of 3–7× rent.
    - (b) **Separate penalty sub-limit**, e.g. at most 3× rent inside the exit leg. Needs a per-category sub-limit in the program, so a program change plus its own ADR. Market precedent: Porto's seguro-fiança product (a SUSEP-regulated product MUTAV does not offer) caps its optional penalty cover at 3× rent.
    - (c) **Optional add-on with its own fee step:** either (a) or (b), offered per lease at a higher guarantee fee (an estimated +2 pp of rent keeps claims near 30% of fees; a working estimate, not pricing). A product and pricing choice off-chain; on-chain it is a separate product version.

    In all cases, pay only after the keys are returned or the unit is abandoned, prorated under art. 4.
41. **Discharge under the mandate.** Is payment to the agency under the landlord's mandate a full discharge (CC 308) even if the agency does not forward the money? Should the quitação be the agency's under the mandate (this spec, at settlement) or the landlord's own, in a second step (`confirm_receipt`) that keeps the SLA clock separate from the agency's forwarding time? Should the agency use a segregated account? *[counsel]*
42. **Admin-path latency.** The Squads time lock delays `approve_claim` (ADR 0021; bank-first payment covers it). Options: a claims multisig with a short time lock (ties Q15 option (b)), or rely on the backstop advance plus a later reimbursement. Also: should a backstop reimbursement require the operator caps or the admin path?
43. **`VOID` close.** Should `close_guarantee(VOID)` have a time window after registration, an evidence hash argument, or the admin as signer? Today it is open to the operator whenever nothing has been paid and no claim is open.
44. **Exoneration mechanics.** Does LI 40 X (120 days) displace CC 835 (60 days) in leases? Can MUTAV exonerate during the fixed term, or only after an indefinite extension? Does the on-chain `now` stand in for the delivery date of the notice? *[counsel]*
45. **Two legs or one.** *Superseded by ADR 0035:* up to four generic legs per product; the rental product uses two. Was: keep `default_cover` / `exit_cover` as sub-limits inside the one ceiling (this spec), or collapse to a single ceiling with category sub-limits only. The legs mirror today's product (3× + 6× rent) and the claim-notice rules. A single ceiling matches the instrument more simply.
46. **CC 838 I on-chain.** Should MUTAV's consents to payment plans and addenda be recorded on-chain (e.g. as amendment hashes), or does the platform record suffice? Can MUTAV waive the CC 838 I release in advance for agency-negotiated plans it later ratifies? *[counsel]*

**Raised by the BRS income intake (ADR 0017):**

47. **Cap on MUTAV's take from issuer income** (`MAX_INCOME_TAKE_BPS`). The pilot routes all income into the reserve, and `income_take_bps` was removed from the layout before the freeze (ADR 0019). In phase 2 the vehicle's share may become a term of the service agreement, set under an on-chain cap and the time lock; the field and its cap would return as a carve. Also: the tax treatment of income routed into the reserve (booked as MUTAV revenue, then contributed) *[counsel]*.
48. **Terms of Nora's revenue share.** The written agreement (term, termination, rate changes); whether Nora can allowlist the vault authority PDA as a mint destination or transfers from a treasury; the basis (average daily or month-end balance, over which of the reserve's addresses); the rate formula, whether it can be zero and who withholds tax; minted or transferred, and whether each payment can carry a reference for `income_ref_hash`; the cut-off, payment day, SLA and clawback policy; a per-partner statement or an on-chain record the program could verify; whether sBRS would take over the revenue share. Until answered, the operator sweeps only the amount on a statement.
49. **Recovery of untracked BRS and the phase-2 timing guard.** An admin-only, timelocked `recognize_untracked(ref_hash, kind, amount)` for BRS sent to `reserve` by mistake or to the inbox outside a statement, bounded by `reserve.amount − brs_balance` and never used for returned claim payments; and, once outside investors can deposit, a guard against buying just before a monthly NAV step (`min_hold_secs ≥` the income period, fulfilment after recognition, optional vesting). Neither is in the pilot binary.

**Raised by multi-asset reserves (ADR 0041).** Decided by Julia (founder) on 2026-12-15 and in the text above: the settlement asset (BRS on the pilot, fixed for the life of a reserve), par for NAV with the haircut only in the coverage gate, which counts every asset, the three slot kinds named now, and the Rust field names kept. Q51 and Q52 stay open; until each is decided, the text as written applies (the split as listed, no queue-wait link). Q50 is closed (the second term as built) and so is Q54 (par), and the seam and the external slot are built, inert (ADR 0043).

50. **The floor's second term.** *Closed (Julia, founder, 2026-12-15): confirmed as built.* The second term of the settlement floor is the issue #30 form, `provisions + max_claim_per_period` (§8). The lead-time multiplier for a slot slower than 31 days is not built. Was: is the second term that form, which ADR 0027 recommended and left open?
51. **The ADR 0027 split.** Is ADR 0027 split as ADR 0041 decision 11 lists: decisions 1 to 3, A1, A2 and A7 accepted through ADR 0041, decision 7 replaced by ADR 0038 decision 7, and the rest left Proposed or taken up by ADR 0042? Recommended: yes.
52. **The queue-wait link.** ADR 0027 decision 7 kept its delay at or above `max_queue_wait_secs`, so that holders could leave before a risk-adding change lands. Slot changes now wait `config_delay_secs` (ADR 0038 d7), which has no such link. Keep the rule, or drop it? `config_delay_secs` is one protocol-wide delay, so tying it to the queue wait would slow every loosening; a longer wait for slot changes alone would need its own field. No recommendation.
53. **Level 2.** The questions of the first asset that holds value are in ADR 0042 (which coin, the issuer bar, the de-peg guard, the first caps and floor) and ADR 0043 (the cap, the haircut, the maximum raise per period and its period, the maximum age, the attester and its cadence, and the legal home; that one capped external slot may carry a posted, attested value is decided). ADR 0042 is accepted and not built. **ADR 0043 is built, inert:** every parameter starts at its inert value, no value is decided, and the slot needs an external audit before its cap leaves 0. Also open for the external slot: the values of `max_held_bps` and `max_value_age_secs`, and the inferred rules listed in ADR 0043 *Design (2026-12-15)*, each built as the fail-closed reading and to be confirmed. *Settled by the build:* `ASSET_KIND_EXTERNAL = 3` is pinned (the held and adapter values when those kinds are built), and both totals, par and haircut, are cached (§3.2).
54. **The floor's base.** *Closed (Julia, founder, 2026-12-15): par.* The first term of the settlement floor is a share of total assets at par, the face value (§8). Was: the first term is a share of `stable_assets`, which has two values once a slot holds value, at par (NAV) and at haircut (the coverage gate); which one does the floor use?

---

## 13. Phase 2 — Instant exit (designed, disabled in the pilot)

*Status: designed now so that the pilot's padding, pause/mode semantics and feature flags already cover it ([ADR 0011](decisions/0011-phase2-instant-exit-and-upgrade-readiness.md)). None of the instructions or fields in this section exist in the pilot binary: `ExitParams`, the buffer earmark and the earmark terms of the coverage formula were removed before the freeze and return as carves, which the padding test proves fit (ADR 0019). Enabling it takes a Squads-timelocked program upgrade and then a separate timelocked `set_reserve_config` that sets the `INSTANT_EXIT` flag ([§14.5](#145-upgrade-runbook)). Design reference: OnRe's Prop AMM sell (`onre-finance/onre-sol`, MIT), adapted; see [`provenance.md`](provenance.md).*

### 13.1 What it is

- An allowlisted holder burns shares and receives BRS **immediately**, at NAV minus a convex **haircut**. There is no queue and no admin fulfilment.
- It pays **only** from the **buffer earmark**: BRS inside `reserve`, reserved out of surplus that the redemption queue does not need ([§13.3](#133-the-buffer-earmark)). Investors never deposit into the buffer.
- The haircut **stays in the reserve**: NAV rises for every remaining holder. It is never MUTAV revenue and never counts as a guarantee fee.
- It is **off automatically** when: the flag is off, the program is paused, `mode == UnderCovered`, `fulfil_halted`, an adapter price is stale, a claim notice is pending (an unprovisioned claim), the exit would take surplus below the headroom, or the queue head is starved. MUTAV's capital wallet and listed affiliates are barred.
- It is the one deliberate exception to "withdrawals are strict FIFO and admin-fulfilled" (ADR 0008, amended by ADR 0011). What is kept: exits come only from the earmarked surplus, and they never reduce `free_capital` (the haircut even adds to it), so they never take capacity from the queue.

### 13.2 Parameters (`ExitParams`)

`ReserveConfig.exit` is **carved by the phase-2 binary** from the front of `ReserveConfig._reserved` (275 bytes of 512; ADR 0019 removed it from the pilot layout). Live configs decode it as all zero. Every value is checked only when the resulting config has `INSTANT_EXIT` on; a zero cap makes a half-configured enable fail closed.

| Field | Type | Meaning | Enable-time rule | Proposed phase-2 start |
|---|---|---|---|---|
| `buffer_target_bps` | `u16` | Target earmark as a share of `stable_assets`; also the curve's reference size `E` | `0 < x ≤ MAX_BUFFER_TARGET_BPS` (1_000) | 500 (5%) |
| `buffer_headroom_bps` | `u16` | Headroom as a share of `coverage_required`. Instant exit requires `stable_assets − out ≥ coverage_required + headroom`, and funding stops at `surplus − headroom`. Not part of the gates' `earmark_eff` (§4) | `> 0` | 1_000 (10%) |
| `buffer_release_after_secs` | `i64` | Queue-head wait after which the earmark is released to the queue | `> 0` | 14 days |
| `curve_version` | `u8` | `1` = quadratic integral curve (§13.4). `0` = none | `== 1` | 1 |
| `h_min_bps`, `h_peg_bps`, `h_max_bps` | `u16` ×3 | Marginal haircut floor; added marginal rate at `x = E`; marginal cap | `0 < h_min ≤ h_max ≤ MAX_EXIT_HAIRCUT_BPS` (2_000); `h_peg > 0` | 50 / 600 / 1_000 |
| `pressure_epoch_secs` | `i64` | Decay epoch for recent exit volume | `> 0` | 7 days |
| `min_instant_assets` | `u64` | Smallest exit, in BRS at NAV | `> 0` | R$100 |
| `max_instant_per_tx` | `u64` | Largest single exit | `> 0` | R$2,500 |
| `max_instant_per_wallet` | `u64` | Per wallet, per `instant_period_secs` | `> 0`, `≤ max_instant_per_period` | R$2,500 |
| `max_instant_per_period` | `u64` | Global, per `instant_period_secs` | `> 0` | R$10,000 |
| `instant_period_secs` | `i64` | Cap window | `> 0` | 30 days |
| `min_hold_secs` | `i64` | Minimum time since the wallet's last `claim_shares` | `> 0` | 30 days |
| `max_price_age_secs` | `i64` | Tighter staleness bound for instant exit | `0 < x ≤` each adapter's `max_staleness_secs` | TBD |
| `allowlist_root` | `[u8; 32]` | Merkle root of wallets eligible for instant exit (may be narrower than `investor_allowlist_root`) | `!= [0; 32]` | — |
| `barred` | `[Pubkey; 4]` | Affiliated or insider wallets barred in addition to `mutav_capital_wallet`; `Pubkey::default()` = empty slot | — | — |
| `_reserved` | `[u8; 32]` | Room for later exit parameters | — | — |

Enabling also requires `mutav_capital_wallet != Pubkey::default()`.

**`InstantExitState`** — carved by the phase-2 binary from `VaultState._reserved`, together with `buffer_earmark: u64` (88 + 8 bytes of the 372 left after the ADR 0041 carve; the padding test asserts they fit beside the claim-notice counter and the ADR 0012 counters, and the 88 is pinned by a test of the serialized size, not by hand; zero is the correct starting value of every field). `pending_notices` is not here: it is carved with the claim notices, before phase 2 (§3.2).

| Field | Type | Meaning |
|---|---|---|
| `exit_epoch_start` | `i64` | Start of the current pressure epoch |
| `exit_curr`, `exit_prev` | `u64`, `u64` | Exit volume (raw BRS) in the current and previous epoch |
| `exit_period_start`, `exit_period_paid` | `i64`, `u64` | Global cap window |
| `instant_assets_total`, `instant_shares_total`, `haircut_total` | `u64` ×3 | Lifetime BRS paid out, shares burned, haircut retained. `haircut_total` is separate from `fees_in_total` |
| `buffer_funded_total`, `buffer_released_total` | `u64`, `u64` | Lifetime earmark increases and releases |
| `last_instant_ts` | `i64` | |

**State created after the upgrade** (no migration; seed prefixes reserved now, [§14.2](#142-padding-and-version)). `ClaimNotice` ([§3.12](#312-claimnotice)) is built before phase 2.

| State | Where | Created by | Fields |
|---|---|---|---|
| Per-wallet state | A new per-wallet PDA (`HolderState` was removed before the freeze and its `"holder"` seed is retired, ADR 0019; the new prefix is chosen at build) | The first `request_deposit` or `claim_shares` after the upgrade | `last_shares_in_ts: i64` (holding period, §13.6 rule 4), `exit_period_start: i64`, `exit_period_paid: u64` |

Wallets that held shares before the upgrade have no stamp until their next deposit or claim, so they are not eligible for instant exit until then (fail closed). Whether to stamp existing holders another way is decided at build.

The earmark is **not** a separate token account: it is accounting inside `reserve`, so it still counts in `stable_assets`, `pay_claim` can always spend it, a direct transfer cannot inflate it, and no new freeze-exposed account appears. The prefix `"exit_buffer"` is reserved in case §12 Q28 decides otherwise.

### 13.3 The buffer earmark

Phase 2 carves `buffer_earmark` back into `VaultState`, adds `earmark_eff` and the earmark-aware `free_capital` and `liquid_budget` ([§4](#4-invariants-and-formulas)), and adds the instructions that move the stored level. The pilot binary has none of it (ADR 0019).

- **Reserved, not soft.** `earmark_eff = min(buffer_earmark, surplus, brs_balance − provisions)`, `0` with the flag clear or for a starved head (§4). Every gated outflow and new liability (queue fills, `register_guarantee`, `allocate`, `deallocate`) must fit in the `free_capital` computed before it, so none of them can consume the earmark (invariant 16). Only claims and filed provisions (liquidity term), price mark-downs (surplus term), the starvation release and a defund lower it.
- **Headroom applies to instant exit only.** `instant_redeem` requires `stable_assets − out ≥ coverage_required + headroom`, so instant exit switches itself off **before** the reserve is anywhere near under-coverage, and `fund_exit_buffer` funds at most `surplus − headroom`. When surplus falls below `earmark + headroom` (a mark-down or claims), the earmark stays reserved but cannot be spent by instant exit; if the queue waits meanwhile, the starvation release (or a defund) returns it to free capital.
- **Clamp to the target.** Phase-2 instructions that touch the earmark (`instant_redeem`, `fund_exit_buffer`, `defund_exit_buffer`, `release_starved_buffer`) first store `buffer_earmark := min(buffer_earmark, E)`, with `E` from the current `exit.buffer_target_bps` (§13.4), so lowering the target lowers what instant exit can pay. `E` is not part of the gates' formula, because `E` falls with every outflow and would leak the earmark the same way a headroom term would.
- **Ratchet.** The ratcheting instructions of §4 store `buffer_earmark := earmark_eff`, so the stored level never rises by itself. Recovered surplus goes to free capital (the queue) first; the earmark rises again only through `fund_exit_buffer`.
- **Queue priority.** `fund_exit_buffer` runs only while the redemption queue is empty (`pending_redeem_shares == 0`). An earmark that existed before a request arrived is not drained into the queue, but once the queue head has waited longer than `buffer_release_after_secs`, the earmark is released to free capital (`release_starved_buffer`, and inline in `fulfil_redeems`), and `instant_redeem`, which must present the head whenever the queue is non-empty, sees `earmark_eff = 0` and refuses. A buffer can never be spent ahead of, or sit idle next to, a starving queue.
- **Seniority.** A funded earmark is senior to new guarantees (`register_guarantee` must fit in the `free_capital` computed before it) and junior to claims (`pay_claim` spends it without reading it). Because it refills only when the queue is empty and only up to `buffer_target_bps` of the reserve, the cost to new-guarantee capacity is small (PC-30, §12 Q25).
- `allocate` keeps the earmark liquid: `brs_balance_after ≥ provisions + earmark_eff_before` ([§5.7](#57-reserve-allocation-protocol-admin-through-adapters)).

### 13.4 Haircut

The haircut is the **integral of a convex marginal rate** over the buffer's utilization state. Both terms of `x` rise by exactly `raw` per exit (`exit_curr += raw`, and the stored earmark falls by `raw`, not by `out`), so inside one pressure epoch splitting an exit into pieces pays the same total as one exit, up to rounding and to the small drift of `E` with `stable_assets`. In the edge case where the surplus or liquidity term, not the stored level, sets `earmark_eff`, depletion rises by `out` only and splitting can save at most `Σ haircut × h_max / 10_000`, a second-order amount. (OnRe's per-order formula is not split-proof: with a 50 bps floor, a 300 bps peg, exponent 2 and a R$5,000 buffer, one R$2,500 exit pays R$54.69 while five R$500 exits pay R$15.54 in total.)

```text
E        = floor(stable_assets × buffer_target_bps / 10_000)             // reference size; E == 0 → refuse
raw      = assets_for(shares)                                            // NAV value, round down
V_window = exit_prev × max(0, pressure_epoch − (now − exit_epoch_start)) / pressure_epoch + exit_curr
x        = max(V_window, E − earmark_eff)                                // recent exit volume, or depletion, whichever is worse
m(x)     = min(h_max, h_min + h_peg × (x / E)²)                          // marginal rate (bps)
H(x)     = ∫₀ˣ m                                                         // closed form below
haircut  = ceil(H(x + raw) − H(x))                                       // one exact rational, rounded up once
out      = raw − haircut

x*   = floor(E × sqrt((h_max − h_min) / h_peg))                          // where the marginal hits the cap; floor = reserve's favour
H(x) = (h_min·x + h_peg·x³ / (3·E²)) / 10_000                            for x ≤ x*
     = H(x*) + h_max·(x − x*) / 10_000                                   for x > x*
```

- Arithmetic in `u128` with an integer square root. The haircut is computed as **one** exact rational and rounded up once, never as a difference of separately rounded `H` values: for `a = x`, `b = x + raw ≤ x*`, `haircut = ceil((h_min·raw·3E² + h_peg·(b³ − a³)) / (3E²·10_000))`; across or above `x*` the same is done piecewise with a common denominator. Tests pin the examples below to the base unit.
- **Epoch roll:** when `now ≥ exit_epoch_start + pressure_epoch`, `exit_prev = exit_curr`, `exit_curr = 0` and the epoch start moves forward by whole epochs; after two or more empty epochs, both are zero.
- `V_window` makes a burst price worse even after a refill; `E − earmark_eff` makes a depleted buffer (including depletion from surplus shrinkage) price worse. Patience — waiting for the window to decay **and** for a refill, which happens only when the queue is empty — lowers the price. Splitting does not.
- The haircut prices liquidity and run speed only. It is **not** the defence against exits by holders who know of a coming claim; the claim-notice gate is ([§13.6](#136-anti-front-running-rules)).

**Worked examples** (proposed parameters; `E` = R$5,000; NAV R$1.00; 100,000 shares):

| Case | `x` before | `raw` | Haircut | Effective | `out` |
|---|---|---|---|---|---|
| Minimum exit | 0 | R$100 | R$0.50 | 0.50% | R$99.50 |
| Small exit | 0 | R$500 | R$2.60 | 0.52% | R$497.40 |
| At the per-wallet cap | 0 | R$2,500 | R$25.00 | 1.00% | R$2,475.00 |
| Same R$2,500 as 5 × R$500 in one epoch | 0 → 2,000 | 5 × R$500 | R$25.00 total | 1.00% | R$2,475.00 |
| R$2,000 right after a R$2,500 exit | 2,500 | R$2,000 | R$70.40 | 3.52% | R$1,929.60 |
| Whole buffer drained by several wallets in one epoch | 0 | R$5,000 | R$125.00 | 2.50% | R$4,875.00 |
| Burst past the target after a refill, same epoch | 5,000 | R$2,500 | R$226.54 | 9.06% | R$2,273.46 |

After the R$2,500 exit: 2,500 shares burned, R$2,475 paid, the R$25 haircut stays in `reserve`, so NAV goes from R$1.000000 to R$1.000256 for the 97,500 remaining shares (queued shares included). `surplus` falls by R$2,475 and `buffer_earmark` by R$2,500, so `free_capital` rises by the R$25 haircut: the retained haircut goes to the queue, never back into the buffer.

### 13.5 Instructions

#### `instant_redeem(shares, min_out, proof)`

- **Signer:** investor (owner of the shares). The share token account must have `owner == signer`; shares are burned with the signer as owner authority, never as a delegate (§5 common rules), so the bars, the holding period and the caps apply to the real holder.
- **Accounts:** `P`, `R`, `S`, the owner's per-wallet state (§13.2), owner share token account, owner BRS token account, `reserve`, share mint, BRS mint, vault authority, token programs, adapter price accounts; **the queue head `RedeemRequest` whenever `pending_redeem_shares > 0`** (checked as `seq == redeem_head` and still pending, otherwise `QueueOrderViolation`).
- **Rules (in order):**
  1. `INSTANT_EXIT` set (`FeatureDisabled`).
  2. Not paused; `mode == Normal`; `fulfil_halted == false`.
  3. Every adapter price fresh against `min(exit.max_price_age_secs, max_staleness_secs)` when that adapter holds value (`StalePrice`).
  4. `pending_notices == 0` (`ClaimNoticePending`).
  5. `owner != mutav_capital_wallet` and `owner ∉ exit.barred` (`InstantExitBarred`).
  6. Merkle proof of `owner` against `exit.allowlist_root` (`NotAllowlisted`).
  7. The per-wallet state exists and `now − last_shares_in_ts ≥ min_hold_secs` (`HoldingPeriodActive`). The stamp is refreshed by `request_deposit` and `claim_shares` from the upgrade on. A wallet with no stamp is not eligible.
  8. `raw = assets_for(shares)`; `min_instant_assets ≤ raw ≤ max_instant_per_tx`; per-wallet and global period caps, after rolling their windows (`InstantExitCapExceeded`).
  9. Clamp the stored level to `E` (§13.3), then compute `earmark_eff` with the head (a starved head gives `0`). Require `raw ≤ earmark_eff` and `stable_assets − out ≥ coverage_required + headroom`, with `headroom = ceil(coverage_required × exit.buffer_headroom_bps / 10_000)` (`InsufficientExitBuffer`).
  10. Compute `haircut` and `out` (§13.4). `out > 0` (`ZeroOutput`), whatever `min_out` is; `out ≥ min_out` (`SlippageExceeded`). Both are checked before any transfer.
- **Effects:** apply the ratchet; burn `shares` from the owner; transfer `out` BRS `reserve` → owner (vault-authority signed, direct: no `claims` escrow); `brs_balance −= out`; `shares_outstanding −= shares`; `buffer_earmark −= raw` (the haircut is released to free capital); `exit_curr += raw`; period counters and the wallet's `exit_period_paid += raw`; `instant_assets_total += out`, `instant_shares_total += shares`, `haircut_total += haircut`; `last_instant_ts = now`.
- **Not** coverage-gated beyond rule 9. It never lowers `free_capital`: `surplus` falls by `out` and the earmark by `raw`, so `free_capital` rises by the haircut.
- **Event:** `InstantRedeemed`.

#### `quote_instant_redeem(owner, shares, proof)`

- **Signer:** none (view, run by simulation; returns data). Takes the same accounts as `instant_redeem`, including the queue head when the queue is non-empty, and applies rules 1–10 without side effects. Returns `{ raw, haircut, out, x_before, earmark_eff }`, or the error that would apply. The client sets `min_out` from it with a slippage tolerance.

#### `fund_exit_buffer()`

- **Signer:** operator (a crank run by mutav-app). It moves no tokens. Restricted to the operator so that nobody can lock surplus away from new guarantees, or from a wave of incoming requests, by funding at an inconvenient moment.
- **Rules:** `INSTANT_EXIT` set; not paused; `mode == Normal`; price fresh; **`pending_redeem_shares == 0`**; `surplus ≥ headroom`.
- **Effects:** clamp to `E`; `buffer_earmark = min(E, surplus − headroom, brs_balance − provisions)`, never lower than the current `earmark_eff`; `buffer_funded_total += increase`.
- **Event:** `ExitBufferFunded { amount, level }`.

#### `defund_exit_buffer(amount)`

- **Signer:** admin or operator. It only reduces risk (returns surplus to the queue), so the operator may run it without the admin time lock. Allowed while paused and in under-coverage.
- **Effects:** clamp to `E`; `buffer_earmark = earmark_eff − min(amount, earmark_eff)`; `buffer_released_total += released`.
- **Event:** `ExitBufferReleased { amount, level, reason: Defund }`.

#### `release_starved_buffer()`

- **Signer:** anyone (cranked by mutav-app; the canonical path that stores a starvation release). **Accounts:** the queue head `RedeemRequest`, checked as `seq == redeem_head` and still pending (`QueueOrderViolation` otherwise; run `advance_queue_head` first if the head has died).
- **Rules:** `now − head.requested_at > buffer_release_after_secs` (`QueueHeadNotStarved`).
- **Effects:** `buffer_earmark = 0`; `buffer_released_total += released`. `fulfil_redeems` applies the same rule inline.
- **Event:** `ExitBufferReleased { amount, level: 0, reason: Starvation }`.

Claim notices (`flag_claim_notice`, `close_claim_notice`) ship before phase 2 ([§5.4](#54-claims-and-payouts-operator)); phase 2 only adds `instant_redeem` to what they gate.

### 13.6 Anti-front-running rules

1. **Claim notices gate exits.** While any notice is open, every instant exit fails (as do queue fills and deposit fulfilments once notices are built, §5.4), so a holder cannot exit at a NAV that does not yet reflect a known missed rent. A notice closes only when the claim is paid, the leg is fully provisioned, or the notice is withdrawn, so exits resume at a NAV that already carries the whole possible payment on that leg. An operator who abuses the flag can only push exits back to the queue at NAV. The transparency page shows every open notice and its age from `ClaimNoticeFlagged` events, and flags any open longer than 15 days. A late flag is the main residual risk (§12 Q29).
2. **MUTAV and affiliates are barred.** `mutav_capital_wallet` and `exit.barred` are public, so anyone can verify the bar. MUTAV exits only through the queue, like any holder (ADR 0008).
3. **Price.** A fresh bounded price for every adapter holding value, within the tighter `max_price_age_secs`, and `fulfil_halted == false`: an atomic exit is more sensitive to a stale mark than an admin-timed fill.
4. **Holding period.** The wallet's `last_shares_in_ts` (stamped by `request_deposit` and `claim_shares` from the phase-2 upgrade on, §13.2) must be at least `min_hold_secs` old. `contribute_fees` raises NAV on receipt (PC-15 not adopted), so without it a deposit → fee batch → instant exit round trip could be profitable. Stamping at the request closes the variant where a holder with old shares leaves a new deposit fulfilled but unclaimed (its shares already earn the fee) and instant-exits the same amount of old shares.
5. **Caps.** Per transaction, per wallet and global per period. With freely transferable shares (PC-32) wallet-level rules can be dodged across allowlisted wallets (§12 Q30).

### 13.7 Interaction with the FIFO queue and NAV

- **Separate pots.** The queue pays only from `free_capital`, which excludes the earmark, and every fill must fit in the `free_capital` computed before it, so fills never eat into the earmark (invariant 16). Instant exit pays only from the earmark, never lowers `free_capital`, and refuses while the queue head is starved. The earmark refills only when the queue is empty. Unlike OnRe, where atomic sells and queued fills draw on one vault, an atomic exit cannot take what a waiting queue is owed.
- **Queue first.** Surplus goes to queued holders at NAV before it goes into the buffer; a starved head releases the buffer and blocks instant exit; retained haircuts go to free capital.
- **Queued shares** sit in `pending_redemptions` and cannot be instant-redeemed. A holder may `cancel_redeem` and then use instant exit, subject to every gate, losing the place in line.
- **NAV accrual of the haircut:**

  ```text
  before:  NAV₀ = net_assets / S
  exit:    burn s shares, pay out = s·NAV₀ − haircut
  after:   NAV₁ = (net_assets − s·NAV₀ + haircut) / (S − s) = NAV₀ + haircut / (S − s)
  ```

  The haircut goes pro rata to every remaining share, including shares escrowed in the queue (§12 Q12). It never goes to `treasury_account`, and it is tracked as `haircut_total`, separately from `fees_in_total`.

### 13.8 Events

| Event | Fields (besides `reserve`, `event_seq`, `ts`) |
|---|---|
| `InstantRedeemed` | `owner, shares, raw, haircut, out, nav_before, nav_after, x_before, earmark_after` |
| `ExitBufferFunded` | `amount, level` |
| `ExitBufferReleased` | `amount, level, reason: u8 { Defund, Starvation }` |

`ClaimNoticeFlagged` / `ClaimNoticeClosed` ship with the claim notices, before phase 2 (§9).

A ratchet that lowers the stored level emits no event of its own. `StateRefreshed` cannot gain a field (§14.4; ADR 0019 removed its earmark field), so phase 2 adds a refresh event that carries `buffer_earmark` and `free_capital`, emitted by `refresh` beside `StateRefreshed`.

### 13.9 Errors

Appended after the pilot list, in this order: `FeatureDisabled`, `InstantExitBarred`, `InsufficientExitBuffer`, `SlippageExceeded`, `ZeroOutput`, `InstantExitCapExceeded`, `HoldingPeriodActive`, `QueueHeadNotStarved`.

---

## 14. Upgrade readiness

*Goal: phase 2 is enabled on a **live** reserve through a Squads-timelocked program upgrade, **with no account migration** and no change to any existing instruction, account layout, event or error ([ADR 0011](decisions/0011-phase2-instant-exit-and-upgrade-readiness.md)). The patterns follow programs that have done this on live accounts: OnRe (fields carved from `reserved`, a layout-compatibility test), Kamino klend (a FIFO withdraw queue added to live reserves from padding, per-feature flags) and Drift (bit-flag features; new config PDAs once padding ran out).*

### 14.1 Principle: zero means off

Anchor 1.2 decodes `#[account]` structs with Borsh and ignores trailing bytes. Splitting `_reserved: [u8; N]` into `new_field: T, _reserved: [u8; N − size_of(T)]` therefore reads the same bytes on a live account, and the new field reads as zero. Every phase-2 field is designed so that **zero is the correct pilot behaviour** (`0` = disabled / empty / no notices, `Pubkey::default()` = unset, status constant 0 = the safe default). A field that cannot meet this would need a `version` bump and a one-shot initializer — a migration — and is not allowed in phase 2.

### 14.2 Padding and version

**Layout rules** for every program-owned account:

- **R1.** The first fields are `version: u8` (pilot = `1`) and `bump: u8`. `version` changes only for a real migration; phase 2 needs none.
- **R1b.** Every instruction requires `account.version ≤ PROGRAM_LAYOUT_VERSION` for every program-owned account it reads (`UnsupportedVersion` otherwise), and `init` writes `PROGRAM_LAYOUT_VERSION`. An older binary therefore refuses, instead of misreading, an account that a later migration rewrote. Unknown `u8` status or mode values fail the same way.
- **R2.** Fixed-size types only: integers, `Pubkey`, `[u8; N]`, fixed arrays of fixed structs. Statuses, legs and modes are `u8` with explicit constants, not Borsh enums, so a later state is a new constant that older decoders read without failing to deserialize. **No `Option`, `Vec`, `String` or enums with data**; use sentinels. Nested config structs (`Caps`; `ExitParams` when phase 2 carves it) end with their own `_reserved` (`[u8; 32]` at v1; `Caps` keeps 30 after the ADR 0032 carve).
- **R3.** Fields carved from padding decode from zero to the pilot behaviour; carved flags are `u8` or bits in a `u64`, never `bool` (Borsh rejects any byte other than 0 or 1).
- **R4.** `_reserved` is the last field, initialized to `[0; N]`, never read or written by logic. Fields are carved from its front.
- **R5.** Append-only: never reorder, retype or delete fields; a retired field becomes `_deprecated_<name>`. Never rename an account struct (it changes the discriminator).
- **R6.** Code updates accounts **in place** (`config.field = x`) and never rebuilds a struct over an existing account, so bytes written by a newer binary survive a rollback.
- **R7.** Sizes are pinned: `const _: () = assert!(8 + T::INIT_SPACE == T_SIZE);` per account, with the constant committed.
- **R8.** Large accounts are boxed in instruction contexts (`Box<Account<'info, ReserveConfig>>`); the SBF stack frame is 4 KiB.

- **R9. Padding floor** (ADR 0035, as amended by ADR 0036 §3). After every carve planned by an Accepted or Proposed ADR: a **closable per-record** account (`Guarantee`, `ClaimFiling`) keeps at least 16 bytes of `_reserved` and a size that is a multiple of 32; a **never-closed per-agency** account (`AgencyBook`) is at least 256 bytes with at least a third reserved; a **singleton or per-reserve** account (`ProtocolConfig`, `ReserveConfig`, `VaultState`) keeps at least 128 bytes spare (it can be reallocated); a **transient** account (`PendingAdjustment`) has none. **Accepted exceptions:** `Product` keeps 127 (one byte of the singleton floor went to `ref_schema`; the account is immutable after creation, so it is never carved in place) and `IncomeReceipt` keeps 32 (write-once, never read back by logic; plan D11). A design that breaks the floor otherwise needs an ADR.

**Padding per account** (the layout-pass deploy; `padding_holds_every_planned_carve` asserts each budget). Rent is `(128 + size) × lamports_per_byte`. Measured on 2026-11-30, the rate was 5,080 lamports per byte on mainnet (SIMD-0437 step 2) and 2,575 on devnet; it changes by feature activation, in either direction (SIMD-0392, SIMD-0438), so budget with the former 6,960 and read `Rent` rather than hard-coding a rate.

| Account | Size | `_reserved` | Planned carves it holds | Spare after them |
|---|---|---|---|---|
| `ProtocolConfig` | 624 (80 appended after `_reserved`, audit #5 R5T-2) | 185 | The program time lock (§12 Q15, 8; carved as `config_delay_secs`) | 177 |
| `ReserveConfig` | 1,256 | 490 (496 before the ADR 0041 carve: `max_held_bps` 2 and `max_value_age_secs` 4) | Phase-2 `ExitParams` 275; backstop amount and commitment 40; ADR 0034 d2 per-reserve pause 33 (348) | 142 |
| `Caps` (nested) | 106 | 14 | `max_guarantees` (8) | 6 |
| `VaultState` | 1,184 | 372 (396 before the ADR 0041 carve: the cached slot totals, haircut and par, 16 and their time 8), plus a 24-byte tail after `event_seq` / `event_hash` | Phase-2 `InstantExitState` 88 and earmark 8; `pending_notices` 4; ADR 0012 counters 16; registry tree and root 64 (180) | 192 |
| `Product` | 353 | 127 | None (immutable) | 127 (exception) |
| `AgencyBook` | 256 | 186 | None | 186 (≥ ⅓) |
| `Guarantee` | 192 | 17 (last byte earmarked `payer_slot`; `end_recorded_day` took 2, audit #5 L-P1-1) | `payer_slot` 1 | 16 |
| `ClaimFiling` | 160 | 20 | None | 20 |
| `PendingAdjustment` | 142 | none (transient) | — | — |
| `IncomeReceipt` | 143 | 32 | None | 32 (exception) |
| `OperatorKey` | 70 | 16 | None | 16 (never closed, written once; audit #5 AV-P2-2) |
| `DepositRequest` | 187 | 56 | `asset_slot` 1 (ADR 0041) | 55 |
| `RedeemRequest` | 187 | 48 | The rest of the ADR 0010 partial fills (18) | 30 |
| `ExternalSlot` | 384 | 157 | None | 157 (per reserve, never closed: it keeps the singleton floor of 128; the size is a multiple of 32; ADR 0043) |

`ClaimNotice` (built later) and `AdapterState` (built with adapters) get their own `_reserved: [u8; 64]` when they ship.

**ADR 0041 carves and the one earmark left** (every field is zero-safe, §14.1). **Carved** with the external slot (ADR 0043), from the front of each `_reserved`: in `ReserveConfig`, the settlement floor as `max_held_bps: u16` at offset 760 (§8) and `max_value_age_secs: u32` at 762, after which a cached slot total counts `0` (6 bytes; `_reserved` 496 → 490 at 766); in `VaultState`, `held_value_total: u64` at 724 (the slots' cached haircut total, read by the coverage gate), `held_par_total: u64` at 732 (their cached par total, read for NAV and `max_tvl`) and `held_valued_at: i64` at 740 (24 bytes; `_reserved` 396 → 372 at 748). The spare bytes after the planned carves are unchanged: 142 and 192. **Still an earmark:** in `DepositRequest`, `asset_slot: u8`, carved by the upgrade that first reads it. `RedeemRequest` needs none while redemptions pay in the settlement asset only.

**The layout pass (ADRs 0033–0036).** One more reset of the v1 layout, allowed only because it ships on a **new program ID** with no live accounts (plan §7): `ProtocolConfig` and `ReserveConfig` replace `ReserveConfig`; `VaultState` gains the registry counters and the event log; `Product`, `AgencyBook` and `PendingAdjustment` are new; `Guarantee` and `ClaimFiling` are reset to 192 and 160 closable bytes; `IncomeReceipt` gains `reserve_config`. `PROGRAM_LAYOUT_VERSION` is `1` again on the new ID. The new golden fixtures and offset tables are `tests/tests/layout/v1.rs` (the pilot's tables moved to `layout/legacy_v1.rs`, deleted at the devnet redeploy). From the `v2.0.0-devnet` deploy on, this layout is frozen; every change is a carve from padding or a new account.

**Pinned sizes** (discriminator included, `constants.rs`, R7): `ProtocolConfig` 624, `ReserveConfig` 1,256 (`Caps` 106), `VaultState` 1,184, `Product` 353, `AgencyBook` 256, `Guarantee` 192, `ClaimFiling` 160, `PendingAdjustment` 142, `IncomeReceipt` 143, `OperatorKey` 70, `DepositRequest` 187, `RedeemRequest` 187, `ExternalSlot` 384. **Carve order:** each later feature carves from the front of the padding it needs, in the order it ships; its offsets are fixed by that upgrade's own golden test.

**Layout freeze** (checked before the devnet deploy): every account's padding holds its planned carves; `Caps` carries its tail; every status, leg, mode, kind and flag is a `u8` constant; every account has `version`, `bump` and `_reserved` (except the transient `PendingAdjustment`); the event set and the error list are final for append-only use; the retired seeds and field ids are guarded by tests.

**Seeds.** Live: `"protocol"`, `"segment"`, `"state"`, `"authority"`, `"share_mint"`, `"reserve"`, `"pending_deposits"`, `"pending_redemptions"`, `"claims"`, `"unsolicited"`, `"deposit"`, `"redeem"`, `"fee"`, `"income"`, `"product"`, `"book"`, `"guarantee"`, `"filing"`, `"adjustment"`, `"locked_shares"` (ADR 0038 d1), `"pending_config"` (ADR 0038 d7), `"unasked"` (`book_unsolicited` receipts, audit #5 R5P-7), `"operator_key"` (`OperatorKey`, audit #5 AV-P2-2), `"asset_state"` (the state account of an asset slot, ADR 0041; live since ADR 0043 as the external slot `["asset_state", reserve_config, "external"]`, whose 8-byte third seed is never a held slot's 32-byte mint). **Reserved prefixes** (no PDA may use them): `"exit_buffer"`, `"exit_limit"`, `"instant_exit"`, `"adapter_state"`, `"notice"`, `"extension"`, `"registry_tree"`, `"hot"`, and the token account and the pending deposits of a held asset slot, `"asset_vault"` and `"asset_escrow"` (ADR 0041; a bare `"asset"` is never reserved, because it would prefix them and `"asset_state"`). **Retired** (never reused, so a stale client can never address a new account by mistake): `"agency"`, `"payout"`, `"holder"`, `"config"`. The unit test `seeds_are_prefix_free` asserts that **no seed equals or is a prefix of another across every pair** of these three sets. That rule is why the filing seed is `"filing"` (`"claim"` prefixes `"claims"`) and the adjustment seed is `"adjustment"` (`"pending"` prefixes `"pending_deposits"`); `"claim"` and `"pending"` are not retired, since retiring them would itself break the rule. **Retired `ConfigUpdated` ids:** 13, 17, 102, 105, 106, 109, 200–205, 300–319 (`RETIRED_FIELD_IDS`, §9). If padding ever runs out, new state goes in a new PDA (`["instant_exit", reserve_config]`), loaded as optional by code that runs before it exists.

**Realloc** (Anchor `realloc`, `Migration<From, To>`) is an emergency fallback for the singletons only. A crank could reach every per-lease account, but in Anchor 1.2 a shorter account fails to decode under a longer struct (`AccountDidNotDeserialize`; a longer account under a shorter struct decodes, since trailing bytes are ignored). A resize after mainnet therefore means a version bump, a `Migration<From, To>` instruction and a window in which every instruction handles both sizes, so per-lease accounts are sized before mainnet instead.

### 14.3 Feature flags

- `ReserveConfig.feature_flags: u64`, bit 0 `INSTANT_EXIT`; other bits reserved. The pilot's `SUPPORTED_FEATURES = 0`.
- `set_reserve_config` rejects any bit outside `SUPPORTED_FEATURES` (`FeatureNotSupported`). Code paths for unsupported features do not exist in the binary.
- Turning a feature on takes **two separate timelocked proposals**: (1) the program upgrade that adds the feature to `SUPPORTED_FEATURES`, then, after an observation period with the code live and the feature off, (2) `set_reserve_config` that sets the bit (which validates the feature's parameters).
- Clearing a bit is always allowed. Combined with the pauser's untimelocked `pause`, it is the fast way to stop a feature. In the phase-2 binary, clearing `INSTANT_EXIT` also makes `earmark_eff = 0` at once (§4), so the earmark returns to free capital without a separate defund, and the next ratcheting instruction stores `0`.

### 14.4 Client and IDL compatibility

| Change | Allowed? |
|---|---|
| New instruction, account type, event or error (appended) | Yes. Publish the client as a minor version |
| Field carved from `_reserved` | Yes. Size and offsets of existing fields unchanged; regenerate the client |
| Changing an existing instruction's args or accounts | **No.** Add a `_v2` instruction |
| Changing an existing event's fields | **No.** Add a new event |
| Appending a variant to an argument enum (`ProtocolParam`, `ReserveParam`, `Eligibility`) | Yes, at the end only. Borsh encodes the variant index, so a variant is never removed, reordered or given another payload. Account fields stay free of enums (R2) |
| Reordering, retyping or removing fields or errors; changing an account's size | **No** |

- The IDL lives in a Program Metadata account written by the upgrade authority, so it is written by a Squads proposal of the upgrade multisig: its own follow-up proposal after the upgrade executes (§14.5 step 6; an upgrade transaction holds nothing beside the `Upgrade`).
- CI adds an `idl-compat` job from the first tagged release: it diffs `target/idl/mutav.json` against the last released IDL and fails on any change in the "No" rows.
- The mutav-app indexer skips unknown event discriminators and decodes accounts by discriminator, not by `dataSize` alone.

### 14.5 Upgrade runbook

**Before the PR merges.** ADR and spec update in the same PR. New fields carved from `_reserved`, new instructions added, `SUPPORTED_FEATURES` extended, and **no diff** in the `pay_claim` path. CI green: layout and fixture tests (§14.7), padding preservation, `idl-compat`, Codama regenerated with no diff, the full LiteSVM suite, Mollusk CU benchmarks. Review or audit of the diff. Client published as a minor version, and mutav-app deploys decoders that tolerate the new fields and events **before** the program changes.

**Rehearsal.** Surfpool fork of the live cluster: deploy the new `.so` over the forked program and run `tests-fork` against real accounts, including pending `RedeemRequest`s (decode, cancel, fill, claim). Then the full flow on devnet with the same Squads threshold and time lock, end to end through `apps/admin`.

**Build and buffer.**
1. `solana-verify build --arch v3 --cargo-build-sbf-args="--tools-version v1.57"` in the x86 release workflow (sBPF v3 and platform-tools v1.57 are what Anchor 1.2.2 uses and the tests run; the workflow fails on any other version; a devnet `short-delays` release appends `-- --features short-delays`, and every reproduction must too; the workflow fails when the build-flavour marker in the artifact and the requested features disagree, §8); record `solana-verify get-executable-hash target/deploy/mutav.so`.
2. `solana program show <PROGRAM_ID>`: if ProgramData is smaller than the new `.so`, it must be extended. Check the target cluster's feature set: where loader-v3 `ExtendProgramChecked` (SIMD-0164) is active, extending needs the upgrade authority's signature, so the extend instruction (signed by the upgrade-authority vault) goes **first in the same bundled Squads vault transaction**, before `Upgrade`; only where the unchecked variant still applies may it be run beforehand by any payer. The rehearsal asserts: new `.so` larger than ProgramData ⇒ the extend instruction is in the bundle.
3. `solana program write-buffer`, then `solana program set-buffer-authority <BUFFER> --new-buffer-authority <UPGRADE_VAULT>`, where `UPGRADE_VAULT` is the vault of the multisig that is the program's upgrade authority (the upgrade multisig under §12 Q15 option (b), not the admin multisig).
4. `solana-verify get-buffer-hash <BUFFER>` must equal step 1. The proposal memo carries both hashes, the git tag and the commit.
5. Write the IDL buffer and export the verify-PDA transaction (`solana-verify export-pda-tx … --uploader <UPGRADE_VAULT>`, with the same `--arch`, `--cargo-build-sbf-args` and `-- --features` as step 1).

**Proposal.**
6. One Squads vault transaction holding only the BPF Loader Upgradeable `Upgrade` (plus `ExtendProgramChecked` first if needed). After it executes (step 9), a second vault transaction, with its own intent, carries the Program Metadata IDL write and the verify-PDA write; it goes through steps 7-8 and its own time lock, and the verified-build steps in step 10 wait for it to execute.
7. **Mandatory, for every proposal (upgrade, admin or Squads config):** each signer runs [`verify-proposal`](security/verify-proposal.md) on their own machine, against an RPC they chose, before approving, and approves only on `MATCH` (exit code 0). The intent file (`governance/intents/<cluster>/<multisig[0..8]>/<index>.json`) is merged in a reviewed PR before the proposal is created. For an upgrade each signer first reproduces the build from the tag (`solana-verify build`) and passes it with `--so`: the tool decodes every instruction in the stored vault-transaction message and requires the buffer's hash to equal both the intent's `expectedHash` and the local build, the buffer to contain the target program ID, the buffer to hold no `short-delays` build-flavour marker off localnet and devnet (§8), and the buffer and ProgramData authorities to be the vault. The only allowed program IDs are BPF Loader Upgradeable (`Upgrade` with the expected program, buffer and spill accounts, and `ExtendProgramChecked`); the follow-up proposal's intent pins the Program Metadata and verify-program writes as raw entries by data hash. Any `SetAuthority` on the program, ProgramData or buffer, or any other instruction, is a reason to reject. Members compare the printed transaction digest on a call, approve from a second interface (the Squads app or CLI, not the app that composed the proposal), never use Approve + Execute, and never sign with a durable nonce.
8. Before approving, check the multisig: `config_authority == Pubkey::default()` (a "controlled" multisig could change members, threshold or time lock without a timelocked proposal) and `time_lock ≥` the agreed floor. Both are also checked at launch (plan Task 12) and shown on the transparency page. No Squads config change is proposed during an upgrade window, because a config change makes in-flight proposals stale. Approve. **The time lock counts from approval.** MUTAV announces the pending upgrade on the transparency page with the commit link. Members can reject or cancel during the window; the pauser can `pause` at any time.

**Execute and verify.**
9. Execute after the time lock; the program is live from the next slot.
10. Right after step 9, `solana-verify get-program-hash` equals step 1. Only after the follow-up proposal from step 6 executes (the verify PDA exists from then): `solana-verify remote submit-job`; explorers show "verified".
11. Update `governance/expected-state.<cluster>.json` `program.executableHash` to the step 1 hash in a PR, with any new expected fields; the governance watch is CRITICAL until it lands (audit #3 S-R3-5).
12. Smoke checks: `refresh` succeeds; `ReserveConfig` and `VaultState` decode with the new client and every newly carved field (for phase 2: `ExitParams`, `InstantExitState`, `buffer_earmark`) reads zero; `instant_redeem` fails with `FeatureDisabled`.

**Enable (separate, later proposals, each timelocked).**
13. `set_reserve_config` with `ExitParams` (conservative caps) and `exit.allowlist_root`; confirm every known missed rent is flagged (claim notices ship before phase 2).
14. `set_reserve_config` setting `INSTANT_EXIT`. Then `fund_exit_buffer` runs whenever the queue is empty.
15. Monitor events; raise caps gradually through further proposals.

### 14.6 Rollback

- **Fast:** the pauser runs `pause` (no time lock), which stops instant exit with the other capital flows; the operator may `defund_exit_buffer` at once; an admin proposal then clears `INSTANT_EXIT`, which by itself returns any earmark to free capital (§14.3).
- **Slow:** a timelocked upgrade back to the previous verified `.so` (keep its artefact and hash in the release notes), in this order: `pause` → clear `INSTANT_EXIT` (and let a ratcheting instruction store `buffer_earmark = 0`) → downgrade. The downgrade proposal is approved only after checking `feature_flags == 0 && buffer_earmark == 0`; otherwise the pilot `set_reserve_config` would reject every call that keeps the bit (`FeatureNotSupported`). Safe because the phase-2 binary adds no status constants to shared accounts, the pilot binary preserves `_reserved` bytes it does not understand (R6), and R1b refuses any account a later migration rewrote. Phase-2 state stays inert.
- **Rollback across the cover adjustment instructions (ADR 0032)**, before the downgrade proposal:
  - Cancel every pending adjustment (`cancel_cover_adjustment`, [veto runbook](security/incident-response.md#veto-a-cover-adjustment)) or let it finalize: an older binary's `close_guarantee` does not clear `pending_*`, so a closed guarantee would keep a stale `pending_at` (audit #3 NEW-R2-1). Readers trust `pending_at` only while the guarantee is `ACTIVE`.
  - When the target binary bounds fields 113 and 114 more narrowly (a lower `MAX_COVER_ADJUST_BPS` or `MAX_COVER_ADJUST_VALIDITY_SECS`), every `set_reserve_config` revalidates the whole config and fails until both are back in bounds: the first `set_reserve_config` after the rollback also writes them, `0` to switch adjustments off (audit #3 NEW-R2-2). The `/admin` forms send only a diff, so that proposal is composed by hand.

### 14.7 Layout-stability tests

1. **Golden layout test** (OnRe `layout_compatibility.rs` pattern): frozen copies of each layout-pass struct and golden field-offset tables in `tests/tests/layout/v1.rs` (by sentinel serialization), for `ProtocolConfig`, `ReserveConfig` with `Caps`, `VaultState` (including `event_seq` at 1,120 and `event_hash` at 1,128), `Product` with `LegRules`, `AgencyBook`, `Guarantee` with `Leg`, `ClaimFiling`, `PendingAdjustment`, `IncomeReceipt`, `OperatorKey`, the requests and `ExternalSlot`. Assert `8 + INIT_SPACE` equals the committed constant (`sizes_are_pinned`), the offset tables match, and the account discriminators are frozen.
2. **Planned carves fit and R9 holds** (`padding_holds_every_planned_carve`): the §14.2 budgets and floors, with the `Product` and `IncomeReceipt` exceptions asserted exactly (127 and 32), and the structs carrying exactly the table's padding.
3. **v1 → v2 decode:** a test-only `VaultStateV2` with `InstantExitState` carved from the front of `_reserved` decodes v1 bytes, every carved field reads zero, and every v1 field keeps its value and offset.
4. **Live fixtures:** `tests/fixtures/layout/v1/` holds `ProtocolConfig`, `ReserveConfig` and `VaultState` from a LiteSVM reserve; at the devnet redeploy (plan step 4.7) the live accounts are dumped next to them and decoded in CI, and the pilot fixtures and `layout/legacy_v1.rs` are deleted.
5. **Padding preservation:** for every instruction, inject random bytes into `_reserved` with LiteSVM `set_account`, run it, and assert they are unchanged.
6. **Padding zero at init:** every `init` leaves `_reserved` all zero; no instruction writes padding.
7. **Feature flags fail closed:** `set_reserve_config` with `INSTANT_EXIT` or any undefined bit fails `FeatureNotSupported`.
8. **Version guard:** an account injected with `version = 2` is refused with `UnsupportedVersion` by every instruction that reads it, on every new account; an unknown status, mode, leg, kind or `status_flags` bit is refused the same way, including `ClaimFiling.status = WITHDRAWN` and `ProtocolConfig.paused > 1`.
9. **Seeds and field ids:** unit tests in `constants.rs` assert that **no seed equals or prefixes another across every pair** of the 24 live, 10 reserved and 4 retired seeds (§14.2, no exception), that no live `ConfigUpdated` id is retired, and that field ids are unique; `the_external_seed_is_never_a_mint_key` asserts that the external slot's third seed is not 32 bytes long.
10. **Fixed-size types only:** an IDL check refuses `Option`, `Vec`, `String` and enums with data in any account.
11. **Books and events** (ADR 0036): the T2 agency-book suite (`tests/tests/agency_book.rs`) checks the five Σ equalities of §4 and each book against a model after every step, the enumeration proof, "no address initialised twice", and that every writer refuses a foreign book, a non-book account and a missing book with byte-identical state; the same-key lint over the five writer contexts; `no_instruction_closes_or_reallocs_a_book` over the IDL; every instruction advances `event_seq` by its event count, and a replay of a run's events folds to `VaultState.event_hash`; `GuaranteeState.state_hash` is recomputed from `record`. The byte-for-byte reclaim replay test (a gate before reclaim is enabled, §5.9) is built: `a_replay_of_the_events_rebuilds_every_record_byte_for_byte` in `tests/tests/event_seq.rs`.

## 15. Glossary

The program, the client and this spec use English protocol terms. Contracts, the fiança instrument and the pt-BR UI use the legal terms in the right-hand column. They never use insurance vocabulary, because MUTAV's guarantee is a fiança onerosa (Lei 8.245/91 art. 37 II) and not seguro-fiança (art. 41) (ADR 0012). The mapping is one-to-one, so a UI string can always be traced to a program field.

| English (protocol) | pt-BR (contract and UI) | Never use in pt-BR | Meaning |
|---|---|---|---|
| Guarantee | Fiança; garantia locatícia | Apólice, seguro | One limited fiança onerosa per lease (`Guarantee` account) |
| Cover (`Σ legs[i].cover`) | **Valor afiançado**; **limite da fiança** | Cobertura, importância segurada | The R$ ceiling of the fiança, accessories included (CC 823) |
| Default leg / exit leg | Sublimite para aluguéis e encargos em atraso / sublimite para débitos de saída | Cobertura de inadimplência, cobertura de saída | Legs 1 and 2 of the rental product: sub-limits inside the one ceiling |
| Remaining cover | Saldo do valor afiançado | Cobertura restante | `remaining_cover(g)` |
| Claim; claim notice | **Pedido de pagamento**; aviso de atraso | Sinistro, aviso de sinistro | A request from the agency, on the landlord's behalf, for MUTAV to pay a guaranteed debt (`ClaimFiling`; `ClaimNotice` built later) |
| Claim payment; payout | **Pagamento** (pela fiadora) | Indenização | `pay_claim`; recorded on the `ClaimFiling` (status `PAID`) |
| Complete payment request | Pedido de pagamento completo | — | Starts the contractual payment term (`request_complete_ts`) |
| Claim category | Débito garantido (categoria) | Risco coberto | §3.13 |
| Guarantee fee | **Taxa da fiança**; **taxa de garantia** | Prêmio | Paid by the tenant (`contribute_fees`) |
| Issuer income; issuer partnership revenue | Receita de parceria com o emissor | Rendimento do fundo, juros da reserva | Nora's monthly BRS revenue share, swept from the income inbox (`sweep_income`, ADR 0017). Never part of the guarantee fee |
| Settlement | Repasse; quitação | — | `settle_payout`: the PIX to the agency and the landlord's receipt, committed in `settlement_hash`; `ClaimFiling` status `SETTLED` |
| Landlord mandate | Mandato (procuração) do locador à imobiliária para receber e dar quitação | — | `landlord_mandate_hash` |
| Exoneration | Exoneração da fiadora | Cancelamento da apólice | `record_liability_end` with the guarantor-notice end reason (status `ENDING`); liable for 120 more days (LI 40 X) |
| Keys returned | Entrega das chaves; imissão na posse | — | `record_liability_end` with the asset-returned end reason (`G_FLAG_RETURNED`; LI 39, 66) |
| Exhausted | Valor afiançado esgotado; extinção da fiança | Perda total | `EXHAUSTED` |
| Claims tail | Prazo para pedidos de pagamento após o término | — | `Product.claims_tail_secs`, from `liability_end_ts` |
| Principal payer; waiver of the benefit of order | Principal pagadora; renúncia ao benefício de ordem | — | CC 827–828 |
| Recovery | Sub-rogação; cobrança regressiva | Salvado, ressarcimento de sinistro | CC 831–833 |
| Reserve | Reserva | Fundo, provisão técnica | The program's assets |
| Under-coverage mode | Reserva abaixo da meta; suporte da MUTAV ativo | Insolvente, descoberto | `MODE_UNDER_COVERED` (§6) |
| MUTAV backstop | Compromisso de suporte da MUTAV | Resseguro | `backstop_amount`, `backstop_commitment_hash` |
