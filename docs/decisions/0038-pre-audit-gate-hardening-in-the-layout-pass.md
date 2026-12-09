# 0038 — Pre-audit gate hardening in the layout pass

- **Status:** Proposed (2026-12-06), draft for founder review. Decided by: Julia (CTO). Decision 1 is a founder decision (2026-12-06, on [#141](https://github.com/mutav-finance/mutav-protocol-solana/issues/141)); decisions 2 to 9 are proposals from the 2026-12-05 triage and wait for confirmation. Acceptance gate: accepted, or replaced, **before the layout freeze** of ADRs 0033–0036 (branch `feat/layout-pass`) and before the external audit, because each decision either takes account bytes or changes economic behaviour. Would amend ADR 0015 (what re-anchors the NAV guard), ADR 0021 (a protocol-admin withdrawal of a filing), ADR 0023 and 0029 (an empty share supply can no longer occur), ADR 0032 (registration starts the claim cooldown), ADR 0034 decisions 4 and 7 (the new-cover window shape; an on-chain delay for loosening config changes, see Open questions) and ADR 0036 decision 4 (a seventh book writer and a limit field in `AgencyBook`). Addresses [#141](https://github.com/mutav-finance/mutav-protocol-solana/issues/141), [#142](https://github.com/mutav-finance/mutav-protocol-solana/issues/142), [#159](https://github.com/mutav-finance/mutav-protocol-solana/issues/159), [#160](https://github.com/mutav-finance/mutav-protocol-solana/issues/160), [#140](https://github.com/mutav-finance/mutav-protocol-solana/issues/140), [#106](https://github.com/mutav-finance/mutav-protocol-solana/issues/106) (NEW-R1-1), [#108](https://github.com/mutav-finance/mutav-protocol-solana/issues/108) (NEW-R1-3, the `set_config` part), [#143](https://github.com/mutav-finance/mutav-protocol-solana/issues/143), [#139](https://github.com/mutav-finance/mutav-protocol-solana/issues/139) and [#144](https://github.com/mutav-finance/mutav-protocol-solana/issues/144) (items 1 and 3).
- **Spec.** [`spec.md`](../spec.md) is **not** edited until this ADR is accepted. Each decision names the spec sections its implementing PR updates, together with the code, as ADR 0001 requires. One correction ships now regardless: spec §5.5 says request/cancel cycles cannot stall the protocol admin, which #139 disproves.

## Context

The layout pass (ADRs 0033–0036, `feat/layout-pass` at `55ffbe9`) is the last time the program's accounts can change shape without a migration. Four outside sources found gaps that need either bytes in those accounts or a change of economic behaviour:

- **An outside review of `d196e12`** (#139, #140, #141, #143, #144). A one-unit share supply strands inflows and, above about R$18,446 of net assets per unit, makes `nav_per_share` overflow `u64`, which bricks `refresh` and both fills (#141). `refresh` re-baselines the NAV-move guard on every call, so `[file_claim, refresh]` repeated in one transaction walks NAV past `max_nav_move_bps` with no halt (#140). Close `VOID` plus re-register sidesteps the post-adjustment claim approval of audit #3 NEW-R1-1 (#143). A time-locked fill batch reverts when the queue head moves under it (#139). Six instructions take `config` without its seeds, and `shares_for` overflow reverts a whole batch (#144).
- **Internal audit #2** (#106, #108). Fake filings push the reserve under required coverage and freeze exits and new guarantees, and nothing undoes them before `amend_claim` ships (NEW-R1-1). The program has no delay of its own on loosening changes (NEW-R1-3). ADR 0034 took the destination and handover part of #108; the `set_config` part was left for L2.
- **The coverage-gated reserve benchmarks** ([`docs/research/coverage-gate-benchmarks.md`](https://github.com/mutav-finance/mutav-protocol-solana/blob/docs/coverage-gate-benchmarks/docs/research/coverage-gate-benchmarks.md), PR #158; #159, #160). The operator key is capped on the claim side but not on the issuance side (PC-43), and no agency's exposure is bounded.
- **Internal audit #4, scale** ([`docs/reviews/2026-12-internal-audit-4-scale.md`](https://github.com/mutav-finance/mutav-protocol-solana/blob/docs/internal-audit-4-scale/docs/reviews/2026-12-internal-audit-4-scale.md), PR #175; #172, #173, #174). It found the layout sound at 200,000 guarantees and the limits elsewhere. Three of its findings bear on this ADR: F-2 (the 60-day post-adjustment cooldown already sends about 16% of claims to approval), Q-1 (an approve-then-crank fill authorization as an alternative to #139's fix) and NEW-2 (a `last_mutation_seq` in `AgencyBook`, competing for the same bytes as #160).

The guiding rule is ADR 0034's, extended to the protocol admin: **risk-reducing changes take effect at once; risk-increasing changes wait and can be vetoed. No decision here blocks a claim payment.**

## Proposed decision

### 1. Locked minimum shares at reserve creation (#141, closes #142) — *decided*

- **Problem.** A share supply of one base unit splits the next guarantee fee with nobody and, past about R$18,446 per unit, overflows `nav_per_share` at `NAV_SCALE` (#141, reproduced). The virtual offset is V = 1 (`VIRTUAL_OFFSET_EXP = 0`), so it does not help. With zero shares and unfunded provisions, a fill prices new money into old losses (#142).
- **Rule.** `init_reserve` (the layout pass's per-reserve `initialize`, ADR 0033) mints `LOCKED_MIN_SHARES` shares to a program-owned token account that no instruction ever moves, burns or redeems. Its signer transfers the same number of reserve-mint base units into the reserve at par, booked like a deposit (`brs_balance`, `deposited_assets_total`, `minted_shares_total`, `shares_outstanding` all `+= L`), so every existing invariant holds. `shares_outstanding ≥ LOCKED_MIN_SHARES` becomes an invariant. The published `nav_per_share` saturates at `u64::MAX` instead of erroring, so a cached figure can never stop `refresh` (triage of #141).
- **Amount (decided by the founder, 2026-12-08).** `LOCKED_MIN_SHARES = 10^7` base units (10 shares, 10 BRS at par), a program constant, paid once when the reserve is created. With at least 10^7 shares, `nav_per_share` overflows only above about R$184 billion of net assets, and a dust holder's share of a fee is at most `1 / (10^7 + 1)` of it. The locked shares hold 0.001% of a R$1M reserve.
- **Where it lives.** A new PDA token account `["locked_shares", reserve_config]`, mint `share_mint`, token authority the same PDA (165 bytes, SPL token account rent, paid by `init_reserve`'s payer). **No state bytes**: the amount is a constant and the shares sit inside `shares_outstanding`. `"locked_shares"` joins the live seeds list and the prefix-collision test (§14.2).
- **Instructions touched.** `init_reserve`; `refresh` (saturating publish). **Inflow rule (decided by the founder, 2026-12-08):** `contribute_fees` and `sweep_income`, and `book_unsolicited` when it lands, refuse inflows while `shares_outstanding ≤ LOCKED_MIN_SHARES`, not only at zero, so fees paid after a wind-down never end up behind shares nobody can redeem. ADR 0029's "guard baseline across an empty supply" becomes unreachable and is removed from the spec text.
- **Spec.** §3.2 (`VaultState` notes), §3.3 (the locked-shares account), §4 (new invariant; invariant 25 note), §5.1 (`init_reserve`), §5.8 (`refresh`), §14.2 (seeds).
- **Tests.** The reviewer's `n1a` and `n1b` repros pass (no stranding beyond `1/(L+1)`, no `MathOverflow`); #142's repro (an empty supply with a deficit) cannot be built; a property test over random deposit, redeem, fee and claim sequences holds `shares_outstanding ≥ LOCKED_MIN_SHARES`; a grep test that `"locked_shares"` seeds appear only in `init_reserve`'s `init`; `refresh` with a saturated NAV succeeds.
- **Precedent.** Aave Umbrella's minimum-assets floor and Ensuro's scale floor (benchmarks item 6); Uniswap v2's burned `MINIMUM_LIQUIDITY`.

### 2. New-cover budget per 31 days: a 128-byte window (#159, PC-43)

ADR 0034 decision 4 already proposes the budget (count rules, value, fast-lowerable). This decision fixes its **shape**, because the 256-byte ring ADR 0034 assumed leaves `VaultState` below the R9 singleton floor once decision 4 below takes 8 bytes (see the byte budget).

- **Rule** (as ADR 0034 d4). `register_guarantee` adds the guarantee's total cover; `finalize_cover_adjustment` adds the increase. Closes never refund it; `reinstate_guarantee` is not counted. Refused with `NewCoverBudgetExceeded` when `window_sum + added > max_new_cover_per_period`. `0` means "no new cover"; the field starts at the ADR 0028-amended value, never 0. A refused finalize may be retried until the `PendingAdjustment` expires.
- **Shape.** The claim window's mechanism with narrower cells: `new_cover_day_buckets: [u32; 31]` in **whole reserve-mint units**, each addition rounded **up** (the reserve's favour), and `new_cover_day_anchor: u32` (Unix day). 31 × 4 + 4 = **128 bytes**. A `u32` day cell holds about R$4.29 billion; sums are taken in `u128`. `roll_claim_window`'s logic becomes one generic day ring used by both windows, so the clock-step-back and long-gap rules stay tested once.
- **Where it lives.** The ring in `VaultState._reserved` (128 of 564). The cap `max_new_cover_per_period: u64` in `Caps._reserved` (8 of 30), so it is a `ReserveParam` like the other caps; the 8 bytes `ReserveConfig._reserved` had planned for it are released.
- **Instructions touched.** `register_guarantee`, `finalize_cover_adjustment`, `set_reserve_config` (`ReserveParam::MaxNewCoverPerPeriod`), ADR 0034's `tighten`.
- **Spec.** §3.2, §5.2, §8 (PC-43 row: new cover per period adopted), §10 (error), §12 Q22, §14.2.
- **Tests.** The naive-oracle property test runs over the generic ring at both widths; rounding up never lets the window exceed the cap; close `VOID` plus re-register consumes the budget twice; reinstate is not counted; a refused finalize succeeds the next day once the window rolls.
- **Precedent.** Maker/Sky DC-IAM (`gap` per `ttl` under `line`); Quantstamp's ENSR-3 epoch growth limit for Ensuro; Squads spending limits and marginfi outflow limits (ADR 0034 d4).

### 3. Per-agency exposure limit in `AgencyBook` (#160)

- **Problem.** No per-agency bound exists since ADR 0019 removed `AgencyExposure`; one agency's book can take a reserve's whole capacity. Adding the field after mainnet means a new account per agency.
- **Rule.** `exposure_limit: u64` in `AgencyBook`, `0` = off. `register_guarantee` and `finalize_cover_adjustment` refuse with `AgencyExposureLimitExceeded` when `exposure_limit != 0 && remaining_cover_sum + added > exposure_limit`. The limit **may be set below current exposure**: that is "stop new guarantees for this agency" and touches no existing guarantee, filing or payment. It never gates `file_claim`, `pay_claim` or a close.
- **Who sets it.** The protocol admin, with `set_agency_exposure_limit(agency_key, limit)`. Lowering a non-zero limit applies at once; raising it, or setting it to 0 from non-zero, is a loosening and goes through decision 7's pending slot (as `PendingParam::AgencyExposureLimit`). This is a ceiling over an agency's whole book, not a judgement of one contract, so ADR 0020's rule holds.
- **Where it lives.** `AgencyBook._reserved`, 8 of 202 bytes. The setter is not a money writer: ADR 0036's Σ invariants are unchanged.
- **Spec.** New `AgencyBook` section (ADR 0036), §5.1, §5.2, §8, §10.
- **Tests.** At, above and below the limit in both issuance paths; a limit below current exposure refuses the next registration and lets `file_claim`, `pay_claim` and `close_guarantee` through; 0 is off; another agency's book cannot be passed to the setter (seeds negative test, per ADR 0036 §4).
- **Precedent.** Ensuro's per-risk-module `Exposure { active, limit }`; Sherlock's 50%-of-pool target per covered protocol.

### 4. A NAV-guard baseline that only fills and the halt clear re-anchor (#140)

- **Problem.** `refresh` is permissionless and rewrites the guard's baseline every call, so `[file_claim(small), refresh] × n` in one transaction moves NAV any distance without a halt, and the inline guard in the fills reads the same baseline (#140, reproduced). `known-limitations.md` calls this a slow drift; it takes one transaction.
- **Rule.** A separate `nav_guard_baseline: u64` in `VaultState`, set to `NAV_SCALE` at `init_reserve`. `refresh` compares the current NAV (net of inflows, ADR 0017) with it and latches `fulfil_halted` beyond `max_nav_move_bps`, but **never writes it**. Only two things re-anchor it: a protocol-admin-signed `fulfil_deposits` / `fulfil_redeems` that executes inside its `nav_bounds` (baseline = NAV at the fill), and `clear_fulfil_halt` (baseline = current NAV, inside the admin's `nav_bounds`). `inflow_nav` accumulates from the last re-anchor, not from the last `refresh`. The ADR 0025 exit fallback, when built, runs the inline guard but **does not re-anchor**, so alternating filings and permissionless fills cannot walk the baseline. `nav_per_share` stays the published figure, written by `refresh` as today.
- **Where it lives.** `VaultState._reserved`, 8 bytes.
- **Instructions touched.** `init_reserve`, `refresh`, `fulfil_deposits`, `fulfil_redeems`, `clear_fulfil_halt`; the exit fallback later.
- **Spec.** §3.2, §5.1 (`clear_fulfil_halt`), §5.5, §5.8, §7 (price safety), invariants; `known-limitations.md` (corrected now). Amends ADR 0015 and the inline-guard note of ADR 0023.
- **Tests.** The reviewer's split-filings repro now halts; the one-filing control still halts; `refresh` never changes `nav_guard_baseline`; fills and `clear_fulfil_halt` re-anchor; a long run of fees with no fills does not halt (inflows are netted); must pass before `max_queue_wait_secs` is ever set non-zero.
- **Precedent.** Nexus Mutual RAMM's cumulative release counters (benchmarks item 5).

### 5. Protocol-admin `withdraw_filing` and an open-provisions cap (#106)

- **Problem.** A compromised operator can file fake claims up to the full cover. Unpaid, they still lower NAV and push the reserve under required coverage, which stops fills and new guarantees; revoking the operator undoes nothing, and `amend_claim` (ADR 0021) is not built.
- **Rule, reverse gear.** `withdraw_filing(agency_key, agency_seq, filing, amount, expected_revision)`, signed by the protocol admin. It requires a `FILED` filing with nothing paid, `amount == provision` and `revision == expected_revision` (the checks of `approve_claim`), sets `CLAIM_WITHDRAWN` (already reserved, value 2) and releases **exactly** that provision: `leg.provision`, `VaultState.provisions` and `AgencyBook.provisions_sum` all `−= amount`, `open_claims −= 1`. It moves no tokens, is not pause-gated (it only reduces risk) and emits `ClaimWithdrawn { by }`. The record is then reclaimable by `close_claim_filing` like a settled one.
- **Rule, interim bound.** `max_open_provisions: u64` in `Caps`, `0` = off. `file_claim` refuses with `OpenProvisionsCapExceeded` when `provisions + amount > max_open_provisions`. It never gates `pay_claim` of an existing filing, so the `pay_claim_is_never_refused_for_coverage` property stands. It is **not** in ADR 0034's tighten set: a fast cut would stop legitimate filings, as with `max_claim_per_period`.
- **Where it lives.** `max_open_provisions` in `Caps._reserved` (8 bytes). `withdraw_filing` takes no bytes. It is a **seventh `AgencyBook` writer** (amends ADR 0036 §4's table and its property suite).
- **Spec.** §3.6 (status 2 in use), §4 (invariants 21, provisions), §5.4, §8, §9, §10; incident-response step 4.
- **Tests.** Happy path; refused when anything is paid, on an amount or revision mismatch, for a non-admin signer, on another agency's book; after withdrawal NAV and coverage return to their pre-filing values exactly; the Σ-books property suite includes `withdraw_filing`; `file_claim` at, above and below the cap; `pay_claim` of a filing booked before a cap cut still pays.
- **Precedent.** Ensuro v3's cancel and replace instructions, which reverse the capital lock exactly; Nexus Mutual's denied claims returning capacity (benchmarks item 2).

### 6. Registration starts the claim cooldown (#143)

- **Problem.** A claim filed within 60 days of a cover adjustment needs `approve_claim` (ADR 0032, audit #3 NEW-R1-1), keyed on `cover_adjusted_at`. A fresh guarantee has it at 0, so close `VOID` → register with higher cover → file → pay reaches the same end in one transaction with no delay or approval. The reviewer's `registered_at` key does not exist in the lean `Guarantee` (ADR 0036).
- **Rule.** `register_guarantee` sets `cover_adjusted_at = now`. The field's meaning becomes "when the cover was last set". `adjust_cover`'s `in_new_window` keys on `cover_anniversary_at`, so the first anniversary adjustment is still allowed.
- **Where it lives.** No bytes: `Guarantee.cover_adjusted_at: u32` exists.
- **Instructions touched.** `register_guarantee`; `pay_claim` unchanged.
- **Spec.** §3.5, §5.2, §5.4 rule 4b. Amends ADR 0032.
- **Tests.** The reviewer's repro returns `ClaimNeedsApproval`; a claim on a guarantee registered 61 days ago pays without approval; the first-anniversary `adjust_cover` still succeeds.
- **Precedent.** Internal: it closes the gap the audit #3 control was meant to close, at no byte cost.

### 7. Asymmetric protocol-admin changes: one pending-config slot (#108)

- **Problem.** A cap raise, a lower `c` or a smaller stress buffer takes effect when the Squads transaction executes; the guardians can only pause, which `pay_claim` ignores (NEW-R1-3 scenario). ADR 0034 decision 7 delayed destinations and `accept_admin` on-chain and left loosening config changes on the Squads lock (an L2 question).
- **Rule.** Each config field has a risk direction (ADR 0034's table and `app/lib/config-diff.ts`, extended to the layout-pass `ReserveParam` and `ProtocolParam`). `set_reserve_config` / `set_protocol_config` apply **tightening** params at once and refuse any **loosening** param with `LooseningNeedsDelay`. Loosening goes through the `adjust_cover` pattern: `propose_config_change(target, params)` (protocol admin) records it; after `config_delay_secs`, a permissionless `activate_config_change(target)` re-runs the full config validation (ADR 0026, including the refresh-in-slot rule) and applies it, before an expiry of 72 h after it is ready (the role-handover window); `cancel_config_change(target)` by the pauser, a guardian or the protocol admin vetoes it. One slot per config: a second proposal while one is pending is refused (`ConfigChangePending`). "Any change" fields (`FeatureFlags`, `MutavCapitalWallet`, `MaxQueueWaitSecs`, `MaxReinstateAge`, `CloseDelaySecs`, `SettleGraceSecs`, the redemption bit of `DisabledOps`) always take the delayed path. The fast-role `tighten` of ADR 0034 d1 is unchanged.
- **Delay (decided 2026-12-08).** `config_delay_secs` 48 h at L1 (matching `DESTINATION_DELAY_SECS`), floored at 24 h in the program; lowering it is itself a loosening. Localnet and devnet builds enable the `short-delays` cargo feature (60 s floor and default); mainnet builds never do, and the deployment record states which feature set each deployed binary was built with.
- **Where it lives.** The delay in `ProtocolConfig._reserved` (the 8 bytes already planned there for "the program time lock", spec §12 Q15). The slot is a **transient PDA** `["pending_config", target]`, where `target` is the `ReserveConfig` or the `ProtocolConfig`: `version`, `bump`, `target` (stored, so a watcher can attribute it without an indexer: the audit #4 NEW-4 lesson), `ready_at: i64`, `expires_at: i64`, `payer`, `params: Vec<PendingParam>` allocated for up to 8 entries of at most 34 bytes. **366 bytes**, closed on activate, cancel or expiry with rent back to `payer`; transient, so no `_reserved` (R9). No bytes in `ReserveConfig`.
- **Instructions touched.** `set_reserve_config`, `set_protocol_config`, `set_agency_exposure_limit` (decision 3); new `propose_config_change`, `activate_config_change`, `cancel_config_change`. IDL and Codama client change; `/admin` composer, `verify-proposal` intents and the governance watch (a pending change is CRITICAL, like a pending destination).
- **Spec.** §2, §5.1, §8, §9 (`ConfigChangeProposed` with the full params, `ConfigChangeActivated`, `ConfigChangeCancelled`), §10, invariants; baseline rows for the pauser and guardians.
- **Tests.** One test per field and direction (shared with ADR 0034's tighten tests); a mixed batch with any loosening param is refused whole by `set_*_config`; activate before `ready_at` and after `expires_at` refused; activation that would break a cross-field rule refused; cancel by each of pauser, guardian and protocol admin, refused for the operator; a second proposal refused; rent returns to `payer`.
- **Precedent.** Ensuro v2's role levels, Aave and Symbiotic veto windows (benchmarks item 4); Kamino, marginfi and Mango fast-tighten, slow-loosen (ADR 0034 d1); the program's own `adjust_cover` propose / finalize / cancel.

### 8. Fill loops skip a mismatched account instead of reverting (#139)

- **Problem.** Both fills require remaining account `i` to be the request PDA of `head + i`. A head cancel plus the public `advance_queue_head` crank, during the Squads time lock, makes the stored batch revert with `QueueOrderViolation`; each kill costs every request in the batch one time-lock period.
- **Rule.** In `fulfil_deposits` and `fulfil_redeems`, a remaining account whose key is not the PDA of the current `seq` is **skipped**, as `advance_queue_head` already does. `seq` advances only on a match, so FIFO holds. Case 2 of #139 (park plus fill in one vault transaction) stays operational: separate proposals. Case 3 (a run of dead seqs) is handled by the composer, which prepends `advance_queue_head` (audit #4 Q-2) with an address lookup table.
- **Where it lives.** No bytes, no economic change: the order and the price rules are unchanged.
- **Spec.** §5.5 (the "cannot stall" sentence corrected now; the skip rule on acceptance).
- **Tests.** The reviewer's `f1` deposit and redeem repros now fill the live requests; a property test over random account lists never fills a `seq` out of order or twice; an all-mismatch list fills nothing and changes no state.
- **Precedent.** `advance_queue_head`'s own skip.

### 9. Seeds on `reserve_config`; `shares_for` overflow stops the batch (#144)

- **Rule, seeds.** Every context that takes `reserve_config` (including the six of #144: `register_guarantee`, `file_claim`, `settle_payout`, `contribute_fees`, `sweep_income`, `refresh`) checks `seeds = ["segment", reserve_index LE], bump = reserve_config.bump`, and every context that takes `protocol_config` checks `["protocol"]`. Safe today by construction; this makes it hold by constraint.
- **Rule, overflow.** In `fulfil_deposits`, a `shares_for` conversion that does not fit `u64` stops the batch **at that request**, like the zero-share and price-limit cases, instead of reverting with `MathOverflow`.
- **Where it lives.** No bytes.
- **Spec.** §3.1 (seeds note), §5.5.
- **Tests.** An IDL test that every `reserve_config` and `protocol_config` account carries a PDA constraint; the near-zero-NAV repro stops at the large request and fills the ones before it.
- **Out of scope.** #144 item 2 (Token-2022 `DefaultAccountState`) needs no bytes and is decided before mainnet, after checking the mainnet BRS mint.

## Byte budget

Reserved bytes on `feat/layout-pass` at `55ffbe9`, what other ADRs already plan for them (from the `_reserved` doc comments), what this ADR takes, and what is left against rule R9 (ADR 0036: a singleton keeps ≥ 128 bytes; a never-closed account ≥ 256 bytes total and one third reserved; a closable record ≥ 16; a transient account none).

| Account (size) | Reserved now | Planned by other ADRs | This ADR | Left | R9 floor | Verdict |
|---|---|---|---|---|---|---|
| `ProtocolConfig` (544) | 201 | 8 (program time lock, Q15) | 0 new: uses the planned 8 as `config_delay_secs` (d7) | 193 | 128 | Fits |
| `ReserveConfig` (1,256) | 512 | 356 (`ExitParams` 275, backstop 40, ADR 0034 d2 pause 33, ADR 0034 d4 cap 8) | −8 (the PC-43 cap moves to `Caps`) | 164 | 128 | Fits |
| `Caps` (nested, 106) | 30 | spec §8 asks ≥ 24 for PC-43 | 16: `max_new_cover_per_period` 8 (d2), `max_open_provisions` 8 (d5) | 14 | — | Fits; a later `max_guarantees` (8) would leave 6 |
| `VaultState` (1,120) | 564 | 436 (exit state 88, earmark 8, notices 4, ADR 0012 counters 16, ADR 0034 d4 ring **256**, registry 64) | ring reshaped to **128** (−128, d2); `nav_guard_baseline` 8 (d4) | **248** | 128 | Fits. With ADR 0034's 256-byte ring it would be 120: **below the floor** |
| `AgencyBook` (256) | 202 | 0 (audit #4 NEW-2 proposes 8 for `last_mutation_seq`, undecided) | 8: `exposure_limit` (d3) | 194 (186 with NEW-2) | 86 (one third) | Fits |
| `Guarantee` (192) | 19 | 0 | 0 (`cover_adjusted_at` exists, d6) | 19 | 16 | Fits |
| `ClaimFiling` (160) | 24 | 0 | 0 (`CLAIM_WITHDRAWN` reserved, d5) | 24 | 16 | Fits |
| New `["locked_shares", reserve_config]` | — | — | 165 (SPL token account, d1) | — | — | New account, one per reserve |
| New `["pending_config", target]` | — | — | 366, transient (d7) | — | none | New account, at most one per config |

**Verdict: everything fits on `feat/layout-pass`, provided decision 2's 128-byte window replaces the 256-byte ring.** Audit #4 Q-1's fill authorization, if adopted later, has room in `VaultState`'s 248.

## Alternatives considered

- **A dust floor in `redeem_size_error` instead of locked shares (#141).** No layout change, but a holder can still burn shares through SPL Token, and it does not close #142. Rejected by the founder (2026-12-06).
- **ADR 0034's 256-byte `u64` ring for PC-43.** Exact to the base unit, but it pushes `VaultState` under the R9 floor once the NAV-guard baseline lands. A single rolling total with a window start (16 bytes) was also considered; it resets in a step and lets a burst at the window edge pass twice the cap. Rejected for whole-unit daily cells.
- **A time-anchored NAV baseline (re-anchor after a minimum interval, #140).** It still lets a patient caller walk the baseline across intervals without any fill. Rejected for fill- and clear-only re-anchoring.
- **Refuse a fill while `provisions > brs_balance` (#142).** One line, but superseded by decision 1.
- **Key the cooldown on a `registered_at` (#143).** The lean `Guarantee` has no such field; adding one costs 4 of its 19 reserved bytes for the same effect as decision 6.
- **Store only a hash of the pending params (#108).** 40 bytes instead of 366, but the guardians could not read on-chain what they are asked to veto; the event alone is not "read the chain".
- **Approve-then-crank fill authorization (audit #4 Q-1) instead of decision 8.** Removes #139's race and the 8-per-proposal limit, but it is a new authorization model and needs more bytes and audit surface. Kept as an open question.

## Consequences

- **Positive.** The share supply can never reach the dust or zero states of #141 and #142. Issuance is bounded per 31 days and per agency, as claim payments already were. The NAV guard cannot be walked in one transaction. A fake filing can be undone exactly without waiting for `amend_claim`. A blind-signed loosening waits 48 h on-chain and survives any one guardian's veto. Fill batches survive queue churn.
- **Negative.** More instructions (`withdraw_filing`, `set_agency_exposure_limit`, three pending-config instructions), two new PDAs, a seventh book writer and more audit scope. A legitimate cap raise, including the claim caps audit #4 F-1 expects to grow with the book, now takes about 3 days end to end; `approve_claim` stays the path for a single large claim meanwhile. Claims on guarantees in their first 60 days need approval (decision 6). `init_reserve` needs the reserve mint in hand.
- **Neutral.** No decision blocks `pay_claim`. Decisions 8 and 9 change no economics.
- **Program.** IDL and Codama client change; errors `NewCoverBudgetExceeded` (ADR 0034), `AgencyExposureLimitExceeded`, `OpenProvisionsCapExceeded`, `LooseningNeedsDelay`, `ConfigChangePending`; events `ClaimWithdrawn`, `ConfigChangeProposed`, `ConfigChangeActivated`, `ConfigChangeCancelled`; `ReserveParam::MaxNewCoverPerPeriod`, `ReserveParam::MaxOpenProvisions`, `ProtocolParam::ConfigDelaySecs`, appended.
- **Docs and ops.** `known-limitations.md` (#140 wording, now), spec §5.5 (#139 sentence, now), incident response (withdraw a fake filing; veto a pending loosening), governance watch (pending config changes, new-cover window use, exposure limits), `verify-proposal` (new intents), `/admin` (pending changes, budget use).

## Open questions

- [x] **Founder: locked share amount and funder (d1).** Decided 2026-12-08: 10 BRS (10^7 base units), paid once by the `init_reserve` signer; inflows refused while only the locked shares exist.
- [x] **Founder: PC-43 cap value (d2).** Decided 2026-12-08 as the starting value: R$1.35M per 31 days (2× the plan's new cover). A reserve parameter: the protocol admin lowers it at once and raises it through decision 7's delay. Whole-unit daily cells still to confirm with the shape question below.
- [x] **Founder: `max_open_provisions` value (d5).** Decided 2026-12-08: starts at 0 (off) for the pilot. The mechanism ships; R$100k (10% of `max_tvl`) is the reference value when the protocol admin turns it on. The per-agency `exposure_limit` (d3) also starts at 0 (off).
- [x] **Founder: config delay length (d7).** Decided 2026-12-08: 48 h at L1, program floor 24 h. Localnet and devnet builds use the `short-delays` cargo feature (60 s), recorded in the deployment record.
- [ ] **Conflict with ADR 0034 decision 7 (Proposed, merged).** It keeps loosening `set_config` changes on the Squads lock and defers an on-chain delay to L2. Decision 7 here brings that delay forward to the layout pass. Adopting it supersedes that bullet and the matching "Delay every protocol-admin action" alternative of ADR 0034; not adopting it drops decision 7 and the `ProtocolConfig` delay field stays unused. Founder to choose.
- [ ] **Shape change against ADR 0034 decision 4.** ADR 0034 names 31 `u64` buckets (~256 bytes); decision 2 keeps 31 strict daily buckets in 128 bytes. Confirm the refinement, or keep 256 and find 8 bytes elsewhere for decision 4.
- [x] **#143 against audit #4 F-2.** Decided by the founder 2026-12-08: keep decision 6's 60-day cooldown from registration as built, and add daily batching of `approve_claim` into one Squads proposal in the operator tooling before volume grows (which also answers audit #4 F-2). A small-claim allowance or a shorter registration window will be decided later from pilot data.
- [ ] **ADR 0020 and ADR 0034 decision 8: "the protocol admin never judges a single contract".** `withdraw_filing` is a per-filing protocol-admin act, like `approve_claim` (ADR 0021). Confirm it is in scope as a recovery tool, or restrict it to filings of a revoked operator.
- [ ] **Fast roles and the exposure limit (d3).** Add "lower one agency's limit" to ADR 0034's tighten set, or keep it protocol-admin only?
- [ ] **#139: skip-on-mismatch now, or audit #4 Q-1's approve-then-crank authorization instead?** Q-1 also lifts the 8-fills-per-proposal limit; it needs about 40 bytes in `VaultState` and an ADR of its own.
- [ ] **`AgencyBook` bytes.** Decide audit #4 NEW-2 (`last_mutation_seq`) and L-4 (narrow `next_agency_seq` to `u32`) in the same layout pass, so the book's carves land once.
- [ ] **Out of scope, same freeze.** Audit #4 L-1 (`IncomeReceipt` headroom, #174) amends ADR 0036 R9 and is decided there; A-1 and S-1 (#172, #173) are app and watch work with no program bytes.

## References

- Issues: [#106](https://github.com/mutav-finance/mutav-protocol-solana/issues/106), [#108](https://github.com/mutav-finance/mutav-protocol-solana/issues/108), [#139](https://github.com/mutav-finance/mutav-protocol-solana/issues/139), [#140](https://github.com/mutav-finance/mutav-protocol-solana/issues/140), [#141](https://github.com/mutav-finance/mutav-protocol-solana/issues/141), [#142](https://github.com/mutav-finance/mutav-protocol-solana/issues/142), [#143](https://github.com/mutav-finance/mutav-protocol-solana/issues/143), [#144](https://github.com/mutav-finance/mutav-protocol-solana/issues/144), [#159](https://github.com/mutav-finance/mutav-protocol-solana/issues/159), [#160](https://github.com/mutav-finance/mutav-protocol-solana/issues/160), [#172](https://github.com/mutav-finance/mutav-protocol-solana/issues/172), [#173](https://github.com/mutav-finance/mutav-protocol-solana/issues/173), [#174](https://github.com/mutav-finance/mutav-protocol-solana/issues/174).
- ADRs 0015, 0017, 0019, 0020, 0021, 0023, 0025, 0026, 0028, 0029, 0032; 0033 — Segmented reserves; 0034 — Role split hardening; 0035 — Products; 0036 — Lean generic guarantee registry; 0037 — The program stays on Anchor.
- [Coverage-gated reserve benchmarks](https://github.com/mutav-finance/mutav-protocol-solana/blob/docs/coverage-gate-benchmarks/docs/research/coverage-gate-benchmarks.md) (PR #158), items 1 to 6.
- [Internal audit #4, scale](https://github.com/mutav-finance/mutav-protocol-solana/blob/docs/internal-audit-4-scale/docs/reviews/2026-12-internal-audit-4-scale.md) (PR #175): F-1, F-2, Q-1, Q-2, NEW-2, NEW-4, L-1, L-4.
- Code on `feat/layout-pass` (`55ffbe9`): `programs/mutav/src/state/{protocol,reserve,state,config}.rs`, `state/next/{book,guarantee,claim}.rs`, `instructions/admin/set_config.rs`, `instructions/capital/{mod,fulfil_deposits,fulfil_redeems}.rs`, `instructions/public/{refresh,advance_queue_head}.rs`, `constants.rs`.
