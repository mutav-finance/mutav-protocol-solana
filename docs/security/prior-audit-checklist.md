# Prior-audit checklist

This page lists findings from other protocols' audits and incidents, mapped to MUTAV's code paths. It is a dated input for the external auditor: each item names the source finding, the class of bug, where the same class could live in MUTAV, what MUTAV does about it, and the check to run. It was also an input for internal audit #5.

**Read it as a dated document.**

- **Written 2026-12-08** against two commits: [`5ed7769`](https://github.com/mutav-finance/mutav-protocol-solana/commit/5ed77695843fd6069632e8cbf276687466bd27e8), called here the v1 devnet program (the program before #187, of the same design as the one on devnet), and [`9bdc985`](https://github.com/mutav-finance/mutav-protocol-solana/commit/9bdc9852065496c29cd96a70b8ee4d903e5eb44c) on the branch of [#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187), called here the current program. #187 merged on 2026-12-10.
- **Links.** Links to the current program are pinned to `9bdc985`. Relative code links open the file on the current branch; the line numbers in their text are those of `5ed7769` and no longer match.
- **Statuses** were updated on 2026-12-10 and corrected on 2026-12-15 where later merges overtook them (#168 to #171, #183, #184, #187 and ADR 0039 in #202). The maintained status of every MUTAV finding is in [known issues](audit-package/known-issues.md); if the two disagree, that page wins.
- **Words.** "Premium", "policy" and "Yield Vault" appear only in the quoted titles of other protocols' findings. MUTAV's own terms are guarantee fee, guarantee and reserve.
- **Not updated for the code merged after #202** (the external slot of #211, the guardians' revocation of #213, the settlement floor of #215). Read it as a list of bug classes to try, with the [threat model](audit-package/threat-model.md) for the current code lines.
- Internal material, not an independent audit.
- **Severities** are the source's own. They say how bad the bug was there, not here.

## Status legend

| Status | Meaning |
|---|---|
| **Covered** | A named test asserts the property in the v1 devnet program (or in the current program, where said). |
| **Mitigated** | The design rules the class out or bounds it; no single test, or the residual is accepted and documented. |
| **Open** | A tracked issue describes a MUTAV instance of the class. |
| **N/A** | The mechanism does not exist in MUTAV. Kept so the auditor can see it was considered. |

## Summary

| Status | Items |
|---|---|
| Covered | 32 |
| Mitigated | 7 |
| Open | 3 |
| N/A | 2 |
| **Total** | **44** (sections 1 to 5; section 6 lists 4 more N/A sources) |

Most of the classes this checklist found open in the v1 devnet program are closed in the current program by ADR 0038 and the audit #5 fixes: the new-cover budget, per-agency exposure limit, `withdraw_filing` and open-provisions cap (E3), the config delay with veto (D2, D3), the NAV-guard baseline and locked minimum shares (E1, E2), registration starting the claim cooldown (E10, #143) and seeds on every `reserve_config` (C3). #187 merged on 2026-12-10, so they are closed on today's `main`.

The open items that matter most, in order:

1. **Pre-signed Squads approvals and spending limits** (D1, D4, [#123](https://github.com/mutav-finance/mutav-protocol-solana/issues/123)). The program refuses a durable nonce on the protocol-admin execute transaction, which does not reach a pre-signed Squads `proposal_approve`; the spending-limit watch check is not built.
2. **What the governance watch cannot see** (D5, [#147](https://github.com/mutav-finance/mutav-protocol-solana/issues/147) items 2 and 3). The rest of "signers approving what they cannot see" is fixed: #145 and #146 in [#170](https://github.com/mutav-finance/mutav-protocol-solana/pull/170), #152 in [#171](https://github.com/mutav-finance/mutav-protocol-solana/pull/171), item 1 of #147 in [#169](https://github.com/mutav-finance/mutav-protocol-solana/pull/169).
3. **Token-2022 `DefaultAccountState`** (O5, [#144](https://github.com/mutav-finance/mutav-protocol-solana/issues/144), Info).

Closed since this page was written: a raised period cap no longer widens the room for unapproved claims (E10, [#107](https://github.com/mutav-finance/mutav-protocol-solana/issues/107)), because an approved payment skips the period cap and nobody raises it ([ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)).

---

## 1. Coverage-gated capital pools: Ensuro v3 (Quantstamp)

Source: Quantstamp, "Ensuro 3", audit 2025-11-24 to 2025-12-03 at commit `637ee48`, report dated 2025-12-17: [PDF](https://github.com/ensuro/ensuro/blob/main/audits/Quantstamp-Ensuro-v3-Final-Report-2025-12-17.pdf). 13 findings: 0 High, 2 Medium, 9 Low, 2 Informational. Ensuro is the closest audited prior art for a reserve that refuses new cover when locked capital would exceed capacity (see [Coverage-gated reserve benchmarks](https://github.com/mutav-finance/mutav-protocol-solana/pull/158)).

### E1. ENSR-1 "Pre-Loss Withdrawal Allows LPs to Escape Yield Vault Losses" (Medium, Fixed)

- **Class:** an exit priced from a stale mark lets early leavers push a known loss onto those who stay.
- **MUTAV path:** fills price from net assets computed inside the instruction, `brs_balance − provisions` ([`coverage.rs:94`](../../programs/mutav/src/coverage.rs)), at [`fulfil_redeems.rs:131-132`](../../programs/mutav/src/instructions/capital/fulfil_redeems.rs) and [`:171`](../../programs/mutav/src/instructions/capital/fulfil_redeems.rs), [`fulfil_deposits.rs:83-91`](../../programs/mutav/src/instructions/capital/fulfil_deposits.rs). The cached `nav_per_share` is only the guard's baseline ([`capital/mod.rs:80-92`](../../programs/mutav/src/instructions/capital/mod.rs)). Current program: unchanged in shape ([`capital/mod.rs:80`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/capital/mod.rs#L80)).
- **Status: Covered (current program) for the walk ([#140](https://github.com/mutav-finance/mutav-protocol-solana/issues/140), open in the v1 devnet program); the on-chain mark Mitigated.** There is no off-chain mark: BRS is the only asset, internal accounting books only what the program moved, and a reserve with adapters fails closed ([`refresh.rs:56`](../../programs/mutav/src/instructions/public/refresh.rs); test `interfaces.rs::a_reserve_with_adapters_fails_closed_in_this_binary`). Two residuals: (a) a loss known to the platform but not yet filed is invisible to the price; the claim-notice gate that would stop fills meanwhile is deferred ([known limitations](known-limitations.md)), and the runbook is "file before any fill"; (b) in the v1 devnet program the NAV-move guard re-baselines on every `refresh`, so `[file_claim, refresh] × n` in one transaction walks NAV past `max_nav_move_bps` (#140, reproduced). The current program adds `nav_guard_baseline`, which `refresh` never writes; only a protocol-admin fill inside its `nav_bounds` and `clear_fulfil_halt` re-anchor it (ADR 0038 d4; [`refresh.rs:115-122`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/public/refresh.rs#L115-L122)). Current program tests: `gate_hardening.rs::split_filings_in_one_transaction_halt`, `one_filing_of_the_same_size_halts`, `a_long_run_of_fees_without_fills_does_not_halt`; `under_coverage.rs::refresh_never_moves_the_baseline`.
- **Auditor check:** confirm no fill or exit reads a cached value except as a guard baseline. Confirm no path other than the two named re-anchors writes `nav_guard_baseline`. When adapters land (ADR 0027, [#124](https://github.com/mutav-finance/mutav-protocol-solana/issues/124)), confirm every move revalues the adapter in the same instruction ("mark before move", benchmark item 10).

### E2. ENSR-2 "Yield Vault Losses Can Block Vault Migration and Correct Accounting" (Medium, Acknowledged)

- **Class:** a loss (or gain) larger than a bound makes the accounting path itself revert, so the state can no longer be corrected.
- **MUTAV path:** `nav_per_share` ([`coverage.rs:103-108`](../../programs/mutav/src/coverage.rs)), `is_underwater` ([`coverage.rs:115`](../../programs/mutav/src/coverage.rs)), `refresh`, the fills, `contribute_fees` / `sweep_income` share checks ([`contribute_fees.rs:88-91`](../../programs/mutav/src/instructions/operator/contribute_fees.rs), [`sweep_income.rs:103-106`](../../programs/mutav/src/instructions/operator/sweep_income.rs)). Current program: same functions at the same lines in `coverage.rs`; [`contribute_fees.rs:105`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/operator/contribute_fees.rs#L105), [`sweep_income.rs:112`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/operator/sweep_income.rs#L112).
- **Status: Covered (current program); open in the v1 devnet program ([#141](https://github.com/mutav-finance/mutav-protocol-solana/issues/141), [#142](https://github.com/mutav-finance/mutav-protocol-solana/issues/142)).** Losses never block the claim path: `claims.rs::file_claim_works_while_paused_and_under_covered`, `pay_claim_is_never_refused_for_coverage`, `demo_pay_claim_succeeds_while_under_covered`. But a fee into a 1-unit share supply makes `nav_per_share` overflow u64, after which `refresh`, both fills and `clear_fulfil_halt` return `MathOverflow` (#141, reproduced). And with zero shares the underwater check is skipped, so a deposit into a reserve whose provisions exceed its balance is filled at par (#142, reproduced; "new money pays for old losses"). Both are in the v1 devnet program. The current program locks `LOCKED_MIN_SHARES` (10 BRS) at `init_reserve` and refuses inflows while the share supply plus `unclaimed_shares` is at or below the lock, so self-burned shares never count (ADR 0038 d1; audit #5 F-P2-1). Current program tests: `gate_hardening.rs::n1a_a_dust_holder_takes_at_most_its_share_of_a_fee`, `n1b_refresh_never_overflows_and_saturates`, `issue_142_an_empty_supply_is_unbuildable`; `capital_rules.rs::inflows_are_refused_while_only_the_locked_shares_exist`, `self_burned_shares_do_not_open_the_inflow_gate`.
- **Auditor check:** search for any reachable state in which `refresh`, `file_claim`, `pay_claim` or `clear_fulfil_halt` reverts on arithmetic; fuzz share supply near 0 and 1 with large inflows and provisions above balance.

### E3. ENSR-3 "SCR Manipulation Can Halt or Severely Throttle Liquidity Provider Withdrawals" (Low, Acknowledged)

- **Class:** a role that locks capital (opens cover) can raise the locked amount until withdrawals stop; nothing on-chain rate-limits it.
- **MUTAV path:** redemptions fill only from free capital; `register_guarantee` books new cover up to free capital ([`register_guarantee.rs:75-108`](../../programs/mutav/src/instructions/operator/register_guarantee.rs)); `file_claim` books provisions with no cap and no pause gate ([`file_claim.rs:56-97`](../../programs/mutav/src/instructions/operator/file_claim.rs)). Current program: [`register_guarantee.rs:191-199`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/operator/register_guarantee.rs#L191-L199) (exposure limit and new-cover budget, also charged by `finalize_cover_adjustment`), [`file_claim.rs:180-191`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/operator/file_claim.rs#L180-L191) (open-provisions cap), [`withdraw_filing.rs:95`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/admin/withdraw_filing.rs#L95).
- **Status: Mitigated (current program); open in the v1 devnet program ([#106](https://github.com/mutav-finance/mutav-protocol-solana/issues/106), [#159](https://github.com/mutav-finance/mutav-protocol-solana/issues/159), [#160](https://github.com/mutav-finance/mutav-protocol-solana/issues/160)).** In the v1 devnet program a compromised operator can file the full cover of real guarantees and push the reserve under required coverage, then underwater, in under a minute; revoking the operator undoes none of it (#106), and there is no new-cover budget (PC-43, #159) or per-agency cap (#160). The current program builds ADR 0038 d2, d3 and d5: a new-cover budget per 31 days (starting value R$1.35M), `AgencyBook.exposure_limit`, a protocol-admin `withdraw_filing` that releases a fake filing's provision exactly, and `max_open_provisions`. The per-agency limit and the open-provisions cap start at 0 (off), so until they are set the bound on fake filings is the protocol admin's `withdraw_filing`, not a cap. Current program tests: `gate_limits.rs::the_new_cover_budget_bounds_registrations_over_31_days`, `the_exposure_limit_bounds_one_agencys_new_cover`, `withdraw_filing_restores_nav_and_coverage_exactly`, `withdraw_filing_refusals`, `the_open_provisions_cap_bounds_filings_never_payments`. Ensuro declined the per-epoch limit Quantstamp asked for; MUTAV's benchmark ranks it first.
- **Auditor check:** compute how much of the exit capacity a single operator key can freeze without the protocol admin, and how fast the protocol admin can undo it (`withdraw_filing` in the current program).

### E4. ENSR-4 "Unlimited ERC-20 Approvals Enable Malicious Yield Vault to Drain Funds" (Low, Fixed)

- **Class:** a standing allowance to an external program lets that program pull the whole balance if it is malicious or upgraded.
- **MUTAV path:** the program never approves or delegates; every outflow is a PDA-signed transfer to a fixed destination. Money accounts are checked for no delegate and no close authority ([`admin/mod.rs:137-138`](../../programs/mutav/src/instructions/admin/mod.rs), [`:305`](../../programs/mutav/src/instructions/admin/mod.rs)).
- **Status: Covered.** `interfaces.rs::a_money_account_may_not_have_a_delegate_a_close_authority_or_be_frozen`; requests are owner-only, never delegate (`capital_async.rs::a_delegate_cannot_redeem_another_wallets_shares`, `fees.rs::a_source_not_owned_by_the_operator_is_rejected_even_as_delegate`).
- **Auditor check:** `grep approve` stays empty; with adapters (#124), the planned swap PDA holds only transit accounts and the vault authority never signs a route.

### E5. ENSR-11 "Payout-worthy incident may not be paid if it occurs near the policy expiration" (Low, Acknowledged)

- **Class:** anyone can expire a cover before a valid loss near its end is filed.
- **MUTAV path:** in the v1 devnet program a guarantee stays `ACTIVE` until the operator closes it; there is no expiry, and the 15-day filing window is a typed TODO enforced off-chain ([`file_claim.rs:59-60`](../../programs/mutav/src/instructions/operator/file_claim.rs)). The current program adds `record_liability_end` ([`record_liability_end.rs:88`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/operator/record_liability_end.rs#L88)) and a claims tail: `file_claim` accepts `ACTIVE`, `ENDING` and `ENDED` within the tail ([`file_claim.rs:156`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/operator/file_claim.rs#L156)).
- **Status: Covered (current program).** `lifecycle.rs::ending_closes_only_after_the_claims_tail`, `a_later_end_never_moves_it_later`, `a_backdated_end_cannot_skip_the_claims_tail`. (`create_product` now refuses a product without a claims tail, so the test of that case was removed.) In the v1 devnet program the end is the operator's close only (`guarantees.rs::close_rejects_a_non_operator`).
- **Auditor check:** no permissionless path ends a liability or closes a guarantee before its claims tail; the end only moves earlier.

### E6. ENSR-7 / ENSR-8 strict inequality at a limit (Low, Fixed)

- **Class:** a cap check uses `<` where the matching update uses `<=`, so the limit itself is unreachable or inconsistent.
- **MUTAV path:** the claim caps ([`pay_claim.rs:162-170`](../../programs/mutav/src/instructions/operator/pay_claim.rs)), the coverage post-condition ([`register_guarantee.rs:94-106`](../../programs/mutav/src/instructions/operator/register_guarantee.rs)), `max_tvl`, `max_cover_per_guarantee`.
- **Status: Covered.** `claims.rs::pay_claim_per_call_cap_at_the_boundary`, `capital_async.rs::fulfil_deposits_tvl_cap_at_the_boundary`, `caps.rs::per_guarantee_cap_at_the_boundary`, `coverage_gate.rs::registration_fits_exactly_up_to_free_capital`.
- **Auditor check:** every new cap added by the current program (book, product, destination delays) has an at-the-boundary test.

### E7. ENSR-9 "Precision Loss in Cost of Capital Calculation Due to Premature Division" (Low, Fixed)

- **Class:** dividing before multiplying loses precision against the protocol.
- **MUTAV path:** [`math.rs:23-73`](../../programs/mutav/src/math.rs) (`mul_div_u128` with explicit rounding, one division last), `coverage_required` ([`coverage.rs:35`](../../programs/mutav/src/coverage.rs)).
- **Status: Covered.** `rounding.rs::conversions_round_in_the_reserves_favour`, `round_trip_never_gains`; `coverage.rs::coverage_required_rounds_up` and the `mul_div_brackets_the_exact_quotient` property test.
- **Auditor check:** no `/` on u64 outside `math.rs` in money paths.

### E8. ENSR-5 "UUPS Upgrade Can Change the Pool's Underlying Currency" (Low, Fixed)

- **Class:** an upgrade silently changes an asset that existing balances are denominated in.
- **MUTAV path:** on `5ed7769` the reserve mint was part of the config seeds. In the current program a reserve is indexed (`["segment", reserve_index]`), `init_reserve` fixes its `reserve_mint` for the life of the reserve, and no instruction changes it.
- **Status: Covered.** `set_config.rs::reserve_mint_and_token_program_never_change`, `initialize.rs::a_second_reserve_gets_its_own_accounts`, `version_guard.rs::every_instruction_refuses_a_newer_reserve_config_layout`, `every_instruction_refuses_a_newer_protocol_config_layout`.
- **Auditor check:** `ReserveConfig` keeps its mint immutable and every reserve-scoped PDA is seeded on the `ReserveConfig` key.

### E9. ENSR-10 "Signature Replay Across Riskmodules" (Low, Fixed)

- **Class:** a signed or proven message is not bound to its domain, so it is valid in another one.
- **MUTAV path:** the program verifies no off-chain signature. The allowlist proof leaf is `sha256(0x00 ‖ owner)`, not bound to a config ([`allowlist.rs:23`](../../programs/mutav/src/allowlist.rs)); the root is set per config by the protocol admin.
- **Status: N/A.** A proof is only reusable where the protocol admin set the same root. The current program's record hashes bind the reserve key (`hashing.rs`).
- **Auditor check:** if the current program's segmented reserves (ADR 0033) share one allowlist root, confirm that is intended.

### E10. Suggestion S5 "Lack of Independent Borrower Whitelist Allows Full Compromise if PolicyPool Is Breached" (Acknowledged)

- **Class:** one trusted component can lock, unlock and borrow capital; its compromise is total.
- **MUTAV path:** the operator key; bounded by the claim caps per call and per 31 days and by the fixed payments account ([`pay_claim.rs:162-173`](../../programs/mutav/src/instructions/operator/pay_claim.rs)).
- **Status: Covered.** #107 is fixed by [ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md) (#202): an approved payment skips the period cap and still counts in the 31-day window, so nobody raises `max_claim_per_period` for a large claim (`approve_claim.rs::an_approval_larger_than_the_period_cap_pays_without_a_raise`, `an_over_cap_approval_pays_only_after_the_config_delay`). #143 is Covered since #187. In the v1 devnet program the post-adjustment approval rule keys on `cover_adjusted_at` only, so `close VOID → register → file → pay` in one transaction sidesteps it ([#143](https://github.com/mutav-finance/mutav-protocol-solana/issues/143), reproduced). The current program's `register_guarantee` sets `cover_adjusted_at = now` (ADR 0038 d6), so the rule at [`pay_claim.rs:186`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/operator/pay_claim.rs#L186) now catches it (`adjust_cover.rs::registration_starts_the_claim_cooldown`), and a void-and-reregister consumes the new-cover budget twice (`gate_limits.rs::void_and_reregister_consumes_the_budget_twice`).
- **Auditor check:** the worst case a compromised operator reaches in one transaction and in one 31-day window, before the pauser revokes it.

## 2. Cover allocation and expiry: Nexus Mutual (iosiro, Dedaub)

Sources: iosiro, "Nexus Mutual V2 Audit", 2023-03-06, [gist](https://gist.github.com/iosiro-security/9ab387c0f43fddfc50e3a66802d2f4f7) (six Highs in the body, all closed; the executive summary says seven). Dedaub, "Nexus Mutual Staking v2", 2022-07-12, [report](https://dedaub.com/audits/nexus-mutual/nexus-mutual-staking-v2-jul-12-2022/) (no fix review published).

> Correction to the [benchmark note](https://github.com/mutav-finance/mutav-protocol-solana/pull/158) (item 7): only one iosiro High is "capacity not released on cover edit" (5.5.3); 5.5.1 is a related allocation-id bug, and 5.5.7 is the claim-after-edit consequence.

### N1. iosiro 5.5.3 "Editing cover does not deallocate existing cover" (High, Closed)

- **Class:** editing a cover adds the new amount to the locked total without releasing the old one.
- **MUTAV path:** `finalize_cover_adjustment` adds only `Δ = new_total − old_total`, increase only, nothing paid ([`adjust_cover.rs:196-238`](../../programs/mutav/src/instructions/operator/adjust_cover.rs), [`:343`](../../programs/mutav/src/instructions/operator/adjust_cover.rs)); `close_guarantee` releases the remaining cover of the adjusted covers ([`close_guarantee.rs:72-76`](../../programs/mutav/src/instructions/operator/close_guarantee.rs)). Current program: [`check_step` at `adjust_cover.rs:328`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/operator/adjust_cover.rs#L328), finalize at `:499`, and the `AgencyBook` sums ([`close_guarantee.rs:136-157`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/operator/close_guarantee.rs#L136-L157)).
- **Status: Covered.** `guarantees.rs::remaining_cover_total_matches_the_book_after_any_sequence`, `adjust_cover_props.rs` (invariants over random register, file, pay, adjust, close), `claim_invariants.rs::filing_and_paying_keep_the_book_consistent`; The current program's `agency_book.rs::close_after_pay_and_adjust_brings_the_book_to_zero` and `t2_full`. The gap this page named, random sequences that never close as `CLOSE_VOID` ([#161](https://github.com/mutav-finance/mutav-protocol-solana/issues/161)), is closed by the test added in [#183](https://github.com/mutav-finance/mutav-protocol-solana/pull/183).
- **Auditor check:** Σ guarantees = `VaultState.remaining_cover_total` = Σ `AgencyBook.remaining_cover_sum` after every writer, including `CLOSE_VOID` and a close with a pending adjustment.

### N2. iosiro 5.5.1 "`coverId` not set when allocating capacity" (High, Closed)

- **Class:** an allocation is booked against the wrong record because its id is unset or defaulted.
- **MUTAV path:** each guarantee is bound by seeds (`[GUARANTEE_SEED, config, id]` in the v1 devnet program; agency key and `agency_seq == book.next_agency_seq` in the current program, [`register_guarantee.rs:78-82`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/operator/register_guarantee.rs#L78-L82)).
- **Status: Covered.** `guarantees.rs::a_wrong_agency_seq_is_refused` (the v1 test `duplicate_id_fails` went with the id seed); `agency_book.rs::every_book_context_binds_book_and_guarantee_to_one_agency_key`, `every_writer_refuses_a_foreign_a_non_book_and_a_missing_book`.
- **Auditor check:** every instruction taking both a book and a guarantee binds them to the same agency key.

### N3. iosiro 5.5.7 "`redeemPayout()` may fail when claiming during grace period of previous segment"

- **Class:** a claim against the pre-edit amount underflows once the edit has released part of it; Nexus disabled edits.
- **MUTAV path:** `adjust_cover` and its finalize require `open_claims == 0` and nothing paid ([`adjust_cover.rs:181-183`](../../programs/mutav/src/instructions/operator/adjust_cover.rs)); `pay_claim` bounds the payment by the leg's remaining cover minus other open provisions ([`pay_claim.rs:113-127`](../../programs/mutav/src/instructions/operator/pay_claim.rs)).
- **Status: Covered.** `claims.rs::pay_claim_cannot_take_another_open_filings_provision`, `pay_claim_surfaces_a_broken_leg_invariant_instead_of_masking_it`; the adjust tests refuse a finalize with an open claim.
- **Auditor check:** no sequence pays more than a leg's cover, and none underflows a leg; see also #143 (E10).

### N4. iosiro 5.5.9 "Expired cover included in MCR calculations" (Medium, Closed)

- **Class:** the active-cover total grows on every sale and never shrinks on expiry, so the capital requirement inflates.
- **MUTAV path:** `remaining_cover_total` shrinks only by `pay_claim` and `close_guarantee` ([`close_guarantee.rs:72-76`](../../programs/mutav/src/instructions/operator/close_guarantee.rs)). There is no on-chain expiry: a lease that ended but was never closed keeps its cover in required coverage.
- **Status: Mitigated.** It fails safe (more coverage required, less issuance and fewer exits), never toward paying out unbacked. The current program adds liability end and `RELEASED` closes after the tail, still operator-driven. Reconciliation against the platform's book is [#162](https://github.com/mutav-finance/mutav-protocol-solana/issues/162) (open).
- **Auditor check:** count guarantees past their liability end that are still `ACTIVE`/`ENDED` on devnet; confirm the watch or the verify-coverage script flags them.

### N5. iosiro 5.5.10 "Incorrect refund calculation", 5.5.11 "Incorrect premium calculation" (Medium, Closed)

- **Class:** fee or refund arithmetic on the wrong period or with misplaced parentheses.
- **MUTAV path:** the program does not price guarantees; the guarantee fee is set off-chain. On-chain it only splits the take ([`contribute_fees.rs`](../../programs/mutav/src/instructions/operator/contribute_fees.rs)).
- **Status: Covered** for the split: `fees.rs::take_rounds_down_in_the_reserves_favour`, `maximum_take_is_thirty_percent`.
- **Auditor check:** none beyond the split; pricing review belongs to mutav-app.

### N6. iosiro 5.5.5 "Unable to migrate cover due to changes in contract's slot layout" (High, Closed)

- **Class:** an upgrade moves a field, so old records decode wrongly.
- **MUTAV path:** frozen layouts with `_reserved` carves, golden layout fixtures (`tests/tests/layout`), version bytes on every account. The current program is the deliberate layout reset before mainnet (ADR 0036, ADR 0037).
- **Status: Covered.** `padding.rs::padding_bytes_are_where_the_layout_says`, `padding_survives_every_instruction`; `version_guard.rs`; `idl-compat` in CI. Audit #3 NEW-R2-1/NEW-R2-2 (rollback) fixed.
- **Auditor check:** The current program's fixtures match the spec's byte tables; a v1 account cannot be read as an account of the current program or the reverse.

### N7. Dedaub C1 "Users can overwrite the pool manager's deposit records" (Critical) and M1 (`tokenId = 0` sentinel)

- **Class:** a zero id or timestamp doubles as "new" and as a real record.
- **MUTAV path:** queue seqs and request PDAs ([`capital/mod.rs:194-236`](../../programs/mutav/src/instructions/capital/mod.rs)); zero timestamps as "none" in the adjustment fields (audit #3 NEW-R1-4, fixed: `require!(now > 0)` at [`adjust_cover.rs:251`](../../programs/mutav/src/instructions/operator/adjust_cover.rs)).
- **Status: Covered.** `capital_async.rs::queue_invariants_hold_over_random_sequences`, `unknown_request_status_or_version_is_refused`.
- **Auditor check:** list every field where `0` means "none" (in the current program too: `pending_at`, `closed_at`, `agency_seq`) and confirm `0` is unreachable as a real value.

### N8. Dedaub H1 (bit packing) and M2 "No update will ever be possible for tranches" (stale buckets)

- **Class:** packed bucket state or a rolling window that never advances.
- **MUTAV path:** the 31-day claim window in `pay_claim`; the current program's flag bits (`G_FLAG_*`, `disabled_ops`).
- **Status: Covered.** `claims.rs::pay_claim_per_period_cap_over_31_sliding_days`; `set_config.rs::unsupported_feature_bits_fail_closed`.
- **Auditor check:** in the current program, unknown flag bits fail closed in every reader.

## 3. Governance and signing: Drift, 2026-04-01

Sources: BlockSec, ["Drift Protocol Incident: Multisig Governance Compromise via Durable Nonce Exploitation"](https://blocksec.com/blog/drift-protocol-incident-multisig-governance-compromise-via-durable-nonce-exploitation) (2026-04-03); Halborn, ["Explained: The Drift Hack (April 2026)"](https://www.halborn.com/blog/post/explained-the-drift-hack-april-2026) (2026-04-06); Drift's thread ([Thread Reader](https://threadreaderapp.com/thread/2039564437795836039)). Two of five Security Council members (Squads v4, 2-of-5, no time lock) pre-signed transactions with durable nonces; the attacker held them for over a week and through a council change, then transferred the protocol's admin authority, listed a worthless collateral token on its own oracle and removed withdrawal limits. Reported loss $270M to $285M. No program bug.

### D1. Durable-nonce pre-signed approvals

- **Class:** a signature that never expires can be executed after its context has changed.
- **MUTAV path:** every instruction signed by the protocol admin. In the v1 devnet program: practice only ([signing ceremony](signing-ceremony.md) rules 7 and 9, [verify a proposal](verify-proposal.md) rule 6, baseline row 7 "practice, not enforceable") and the [governance watch](governance-watch.md) nonce-account check. Current program: `refuse_advance_nonce` ([`admin/mod.rs:53`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/admin/mod.rs#L53)) on protocol-admin instructions (ADR 0034 §3).
- **Status: Open ([#123](https://github.com/mutav-finance/mutav-protocol-solana/issues/123)); Covered in the current program for the execute transaction.** The current program's `nonce.rs::every_admin_instruction_refuses_a_durable_nonce_and_the_rest_accept_one`, `an_admin_call_by_cpi_sees_the_outer_transaction`, `a_wrong_instructions_sysvar_is_refused`. As ADR 0034 says, this does **not** close the Drift vector: pre-signed Squads `proposal_create` / `proposal_approve` never reach MUTAV.
- **Auditor check:** the sysvar check scans every top-level instruction; a CPI from Squads sees the outer transaction; the watch flags any multisig transaction whose first instruction is `AdvanceNonceAccount`.

### D2. No time lock and a low threshold on the admin multisig

- **Class:** an approval takes effect at once, so nobody can react between approval and execution.
- **MUTAV path:** in the v1 devnet program the program has no delay of its own; the delay is a Squads property. Every protocol-admin handler checks only `config.admin == signer`; `propose_admin` accepts any distinct key ([`admin/mod.rs:56-69`](../../programs/mutav/src/instructions/admin/mod.rs)). Current program: payments, treasury, rent-collector and compliance destinations take effect 48 h after proposal, vetoable by the protocol admin, the pauser or a guardian ([`destinations.rs:226`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/admin/destinations.rs#L226)); every loosening config change waits `config_delay_secs` (48 h, floored at 24 h in the program; the `short-delays` feature is for localnet and devnet builds only, [#188](https://github.com/mutav-finance/mutav-protocol-solana/issues/188)) in a pending slot the same roles can cancel, while tightening applies at once ([`config_change.rs:202`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/admin/config_change.rs#L202)). Removing a guardian or revoking the pauser waits the same delay, the removed vetoer cannot veto it (`CannotVetoOwnRemoval`), and such a change must stand alone (`VetoerChangeMustStandAlone`).
- **Status: Mitigated.** #108 is fixed in #187; [#99](https://github.com/mutav-finance/mutav-protocol-solana/issues/99) is open. Tests: `destinations.rs::the_admin_the_pauser_and_each_guardian_may_veto`; `gate_limits.rs::every_reserve_field_tightens_at_once_and_loosens_only_after_the_delay`, `protocol_fields_tighten_at_once_and_loosen_after_the_delay`, `the_pauser_a_guardian_or_the_admin_vetoes_the_operator_cannot`; `roles_pause.rs::replacing_a_guardian_waits_the_delay_and_only_others_veto`, `a_vetoer_change_must_stand_alone`. Residuals: `promote_reserve`, `set_allowlist_root` and `unpause` stay immediate by design and are watched (ADR 0038 d7); the next protocol admin may be any key, behind a 24 h `accept_admin` delay; the Squads time locks of the deployed test multisigs are a recorded exception below the ADR 0020 floor (#99, [Status](../status.md#what-runs-where)).
- **Auditor check:** list every protocol-admin instruction that increases risk (cap raise, `c` lower, stress buffer lower, role handover) and confirm in the current program it is delayed and vetoable, or is one of the three named switches.

### D3. Admin can remove withdrawal limits and list new collateral

- **Class:** once the protocol-admin key is taken, limits and asset lists are one instruction away.
- **MUTAV path:** the reserve mint is fixed in the seeds (no listing path); outflows go only to the payments account, the treasury, `claims` or the owner (security README rule 5). On `5ed7769` the claim caps were fields of the single `set_config` instruction and changed at once.
- **Status: Covered.** #108 is fixed in #187. No new collateral is possible (`set_config.rs::reserve_mint_and_token_program_never_change`). In the v1 devnet program a cap raise followed by operator claims is the drain path #108 describes; in the current program a cap raise is a loosening and waits the config delay with veto (D2; `gate_limits.rs::every_reserve_field_tightens_at_once_and_loosens_only_after_the_delay`).
- **Auditor check:** the fastest path from a taken protocol-admin key to BRS leaving the reserve, in the v1 devnet program and in the current program.

### D4. Squads spending limits bypass the time lock (ADR 0034 §6)

- **Class:** a pre-authorised spending path skips the vote and the time lock.
- **MUTAV path:** off-program: the protocol-admin, upgrade and any reserve-holding multisig. `verify-proposal` decodes `AddSpendingLimit` (`scripts/release/lib/squads-tx.ts`).
- **Status: Open ([#123](https://github.com/mutav-finance/mutav-protocol-solana/issues/123)).** The watch check that expects no `SpendingLimit` account and the deploy-script refusal are decided in ADR 0034 (accepted 2026-12-10), not built.
- **Auditor check:** `getProgramAccounts` on Squads for `SpendingLimit` with each multisig key returns none.

### D5. Signers approved what they could not see

- **Class:** the build-display-sign chain is compromised, not the keys.
- **MUTAV path:** `/admin` composes; members check with `verify-proposal` on their own machine and approve in the Squads app.
- **Status: Mitigated; [#147](https://github.com/mutav-finance/mutav-protocol-solana/issues/147) items 2 and 3 open.** As written, four issues were open: the program id was taken from the intent ([#145](https://github.com/mutav-finance/mutav-protocol-solana/issues/145)); a loader `Write` beside the upgrade passed ([#146](https://github.com/mutav-finance/mutav-protocol-solana/issues/146)); the watch skipped some approved proposals (#147); `/admin` signed server-built bytes unchecked ([#152](https://github.com/mutav-finance/mutav-protocol-solana/issues/152)). Fixed since: #145 and #146 in [#170](https://github.com/mutav-finance/mutav-protocol-solana/pull/170), item 1 of #147 in [#169](https://github.com/mutav-finance/mutav-protocol-solana/pull/169), and #152 in [#171](https://github.com/mutav-finance/mutav-protocol-solana/pull/171) (a read-only `/admin`).
- **Auditor check:** in scope for the off-chain tooling review, not the program.

## 4. Solana RWA vault: OnRe (Ackee, OtterSec)

Sources: OnRe's audit list at [docs.onre.finance](https://docs.onre.finance/security-and-verification/independent-audits.md). Ackee Blockchain, "Tokenized (re)Insurance Pools", v1.2 2025-11-25, [PDF](https://app.onre.finance/files/ackee-blockchain-onre-onre-report.pdf) (17 findings). OtterSec, "OnreApp Solana", 2026-07-30, [PDF](http://osec.io/reports/onre_app_solana_audit_final.pdf) (16 findings). Four Quantstamp reports (2025 to 2026) are listed but their findings could not be read (the certificate pages render client-side); the auditor should request them. MUTAV's function-level comparison is in [Vault function comparison](../research/vault-function-comparison.md) and [OnRe comparable](../research/onre-comparable.md).

### O1. Ackee L2 "Boss role hijack via Initialize call frontrun" (Low, Fixed)

- **Class:** whoever calls `initialize` first owns the program.
- **MUTAV path:** `initialize_protocol` requires the upgrade authority from `ProgramData` ([`init.rs:62-80`](../../programs/mutav/src/instructions/admin/init.rs), `upgrade_authority_of` at `:492`).
- **Status: Covered.** `initialize.rs::initialize_only_by_the_upgrade_authority`, `program_data_with_another_authority_rejected`, `program_data_of_another_program_rejected`, `second_initialize_fails`.
- **Auditor check:** the same in the current program's protocol and reserve initializers.

### O2. Ackee L1 "Unsafe Single-Step Ownership Transfer" (Low, Fixed)

- **Class:** the top role can be handed to a dead key.
- **MUTAV path:** propose / accept / cancel per role, with expiry ([`roles.rs`](../../programs/mutav/src/instructions/admin/roles.rs)); the current program's [`roles.rs:157-617`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/admin/roles.rs#L157).
- **Status: Covered.** `roles_pause.rs::admin_handover_in_two_steps`, `accept_re_checks_the_roles_of_now`, `cancel_pending_clears_a_handover`. In the current program a permanent operator-key marker PDA (`["operator_key", key]`) keeps any key that was ever an operator out of the protocol roles (`roles_pause.rs::a_former_operator_key_can_never_take_a_protocol_role`, `an_operator_key_is_marked_once`). The open part is #108 (the next admin may be any key, not a time-locked Squads vault).
- **Auditor check:** a pending handover expires and can be cancelled; accept re-validates role separation.

### O3. Ackee M3 "Boss Unbounded ONyc Token Minting" (Medium, Fixed)

- **Class:** a role can mint shares not backed by deposits.
- **MUTAV path:** shares are minted only in `claim_shares` for a filled deposit ([`claim_shares.rs:91`](../../programs/mutav/src/instructions/capital/claim_shares.rs)); the mint authority is a PDA; no protocol-admin mint path.
- **Status: Covered.** `capital_async.rs::claim_shares_is_owner_only_fulfilled_only_and_never_paused`, `rounding.rs::conversions_never_dilute`.
- **Auditor check:** `mint_to` has one call site, and its amount comes from the filled request.

### O4. Ackee M1 "Missing token_program constraint prevents Token-2022 vault withdrawals" (Medium, Fixed)

- **Class:** a token program defaulted instead of bound to the mint.
- **MUTAV path:** token accounts are `InterfaceAccount`s bound to the config's mint and token program.
- **Status: Covered.** `fees.rs::wrong_mint_or_token_program_is_rejected`, `income.rs::wrong_mint_or_token_program_is_refused`, `interfaces.rs::claim_and_cancel_create_the_owners_token_accounts`.
- **Auditor check:** every token CPI takes the program from the config, never from the caller unchecked.

### O5. Ackee M4 / W9 / W10 Token-2022 extensions unchecked (Medium Acknowledged; Warnings Fixed)

- **Class:** permanent delegate, transfer fee, transfer hook or default-frozen state break custody or the price math.
- **MUTAV path:** [`token_guard.rs:28-60`](../../programs/mutav/src/token_guard.rs), run at `initialize` only.
- **Status: Open ([#144](https://github.com/mutav-finance/mutav-protocol-solana/issues/144), Info).** `mint_guard.rs` refuses permanent delegate, transfer hook, non-zero or changeable transfer fee, non-transferable, `DefaultAccountState = Frozen`, scaled UI amount, interest-bearing and pausable. It accepts `DefaultAccountState = Initialized`, which the freeze authority can flip later (#144); the guard is not re-run. Same check in the current program (`mint_guard.rs::accepts_default_account_state_initialized`); ADR 0038 leaves it to be decided before mainnet, after checking the mainnet BRS mint. A second reserve asset needs a screen at every swap (#124).
- **Auditor check:** refuse `DefaultAccountState` outright; re-run the screen whenever a new mint is admitted.

### O6. OtterSec ADV-02 "Denial of Service via Prefunding Account" (Low, Resolved)

- **Class:** sending lamports to a PDA before it is created makes `create_account` fail forever.
- **MUTAV path:** Anchor `init` allocates and assigns a prefunded address; the income inbox may be created by a third party first. Off-chain, a closed request PDA funded with lamports breaks the SDK's queue reads ([`capital/mod.rs:212-229`](../../programs/mutav/src/instructions/capital/mod.rs) treats it as closed; the SDK does not).
- **Status: Covered.** The off-chain part ([#150](https://github.com/mutav-finance/mutav-protocol-solana/issues/150)) is fixed in [#168](https://github.com/mutav-finance/mutav-protocol-solana/pull/168): the SDK reads a funded, closed request PDA as closed. On-chain: `income.rs::initialize_succeeds_when_a_third_party_created_the_inbox_first`; `capital_async.rs::the_head_crank_clears_request_cancel_cycles`.
- **Auditor check:** no `system_program::create_account` CPI in the program; every PDA created later (books, filings, receipts, pending adjustments) tolerates prefunding.

### O7. OtterSec SUG-00 "Zero Outputs Bypass Redemption Safeguards" (Info, Resolved) and SUG-03 "Ceiling Fees can Confiscate Redemptions" (Info, Ack'd)

- **Class:** a fill that pays or mints 0; a rounded-up fee charged once per partial fill.
- **MUTAV path:** `shares_for` / `assets_for` ([`math.rs:48-73`](../../programs/mutav/src/math.rs)); whole fills only, no exit fee.
- **Status: Covered.** `capital_async.rs::a_deposit_that_would_mint_zero_shares_is_not_filled`, `rounding.rs::deposit_into_a_zero_nav_reserve_is_refused_upstream`, `inflation_attack_does_not_zero_the_next_depositor`. Partial fills are deferred, and the plan charges any rounding once per request ([known limitations](known-limitations.md)). The dust-supply case is E2 (#141, Covered in the current program).
- **Auditor check:** when partial fills land, rounding is per request, not per fill.

### O8. Ackee W8 "Immediate Fee Changes Enable TOCTOU Attacks" (Warning, Acknowledged)

- **Class:** a parameter that sets the user's price changes between quote and fill.
- **MUTAV path:** on `5ed7769`, `set_config` was immediate; requests carry `min_shares_out` / `min_assets_out`, and the protocol admin's fills carry `nav_bounds`.
- **Status: Mitigated.** `interfaces.rs::a_deposit_price_limit_stops_the_batch_at_its_request`, `a_redeem_price_limit_stops_the_batch_at_its_request`, `fills_refuse_a_nav_outside_the_bounds`. The fee take does not touch holder value directly (`fees.rs::the_take_never_touches_stable_assets`). Since #187 a loosening config change waits the config delay with veto (D2; #108, fixed).
- **Auditor check:** no parameter that changes a holder's outcome escapes the request's own price limit.

### O9. OtterSec ADV-01 "Stale Exclusion Cache Skews Market Stats" and SUG-05 "External ONyc Deflates Circulating Supply" (Ack'd)

- **Class:** a cached supply or balance drifts from the real one.
- **MUTAV path:** `shares_outstanding` and `brs_balance` are internal counters; donations do not move NAV.
- **Status: Mitigated.** `income.rs::no_drift_between_the_reserve_and_brs_balance`, `rounding.rs::inflation_with_donation_equal_to_the_deposit`. Residual: a holder can burn shares with SPL Token, so the mint supply drifts from `shares_outstanding` (noted in #141). The current program accepts the burn: the inflow gate counts supply plus `unclaimed_shares`, and the invariant is restated as `supply + unclaimed_shares ≤ shares_outstanding` (audit #5 F-P2-1; `capital_rules.rs::self_burned_shares_do_not_open_the_inflow_gate`).
- **Auditor check:** confirm no reader of `shares_outstanding` assumes it equals the mint supply.

### O10. OtterSec ADV-03 "Mutable Setters Desynchronize Protocol State" (Low, Resolved)

- **Class:** a setter changes a mint that other records copied.
- **MUTAV path:** mints are immutable and in the seeds.
- **Status: Covered.** `set_config.rs::reserve_mint_and_token_program_never_change`.
- **Auditor check:** The current program's `ProtocolConfig` / `ReserveConfig` setters touch no field other accounts copy.

### O11. OtterSec SUG-01 "Missing Boss Authorization Enables Fee Vault Drainage" (Info, Ack'd)

- **Class:** an unsigned withdraw is safe only because its destination is fixed.
- **MUTAV path:** permissionless instructions: `refresh`, `advance_queue_head`, `finalize_cover_adjustment`, and in the current program the reclaim crank (lamports only to `rent_collector`, [`reclaim.rs:30-40`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/public/reclaim.rs#L30-L40)).
- **Status: Mitigated.** None moves BRS. The current program's `reclaim.rs::a_rent_collector_other_than_the_protocols_is_refused`, `a_guarantee_closes_to_the_rent_collector_only`.
- **Auditor check:** a permissionless call can neither move BRS nor choose where lamports go.

## 5. Classic Solana classes

Each maps to existing tests. The auditor should rerun them against the current program, where most account contexts changed.

| # | Class | MUTAV path | Status | Evidence | Check |
|---|---|---|---|---|---|
| C1 | Missing signer check | Every protocol-admin, operator and owner instruction | Covered | `roles_pause.rs::every_admin_instruction_rejects_a_non_admin_signer`; `*_rejects_a_non_operator` in `claims.rs`, `guarantees.rs`, `fees.rs`, `income.rs`; `capital_async.rs::request_deposit_requires_the_source_owner_to_sign` | Run against every instruction of the current program, including books, products, destinations, reclaim |
| C2 | Missing owner or type check | Anchor typed accounts; manual `load_slot` ([`capital/mod.rs:222-236`](../../programs/mutav/src/instructions/capital/mod.rs)); `ProgramData` read in `initialize` | Covered | `capital_async.rs::unknown_request_status_or_version_is_refused`; `initialize.rs::program_data_owned_by_another_program_rejected`, `malformed_program_data_rejected`; `version_guard.rs` | Every `UncheckedAccount` / `AccountInfo` has an owner and address check |
| C3 | PDA seed confusion | `config` taken without seeds in six instructions ([`register_guarantee.rs:32-36`](../../programs/mutav/src/instructions/operator/register_guarantee.rs) and others); the current program checks seeds on every `reserve_config` and `protocol_config` (ADR 0038 d9; [`register_guarantee.rs:56-63`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/operator/register_guarantee.rs#L56-L63)) | Covered (current program); open in the v1 devnet program [#144](https://github.com/mutav-finance/mutav-protocol-solana/issues/144) | In the v1 devnet program only the initializer created a config-typed account; `initialize.rs::a_second_reserve_gets_its_own_accounts`; The current program's `gate_hardening.rs::a_forged_config_is_refused_in_every_context`, `every_config_account_in_the_idl_is_a_pda`; `agency_book.rs::every_book_context_binds_book_and_guarantee_to_one_agency_key` | Try a second reserve's config in each context |
| C4 | Account revival after close; reinitialisation | The v1 devnet program closes only request PDAs (seqs never reused). The current program's reclaim closes filings and guarantees ([`reclaim.rs:124`, `:233`](https://github.com/mutav-finance/mutav-protocol-solana/blob/9bdc9852065496c29cd96a70b8ee4d903e5eb44c/programs/mutav/src/instructions/public/reclaim.rs#L124)); guarantee PDAs use a monotonic `agency_seq`; a filing closes only once its guarantee is `CLOSED`, which `file_claim` refuses | Covered | `initialize.rs::second_initialize_fails`; `guarantees.rs::a_wrong_agency_seq_is_refused`, `close_twice_fails`; The current program's `reclaim.rs::a_filed_filing_never_closes`, `a_guarantee_with_live_filings_stays`, `a_guarantee_not_closed_keeps_its_records` | After reclaim, the same `notice_ref_hash` cannot be filed or paid again (a filing PDA was the idempotency record) |
| C5 | Arbitrary CPI | CPIs: token (program from config), ATA `create_idempotent` ([`capital/mod.rs:171-190`](../../programs/mutav/src/instructions/capital/mod.rs)), System, `emit_cpi` ([`events.rs:128`](../../programs/mutav/src/events.rs)). No adapter CPI (fails closed) | Covered; the depth test of [#165](https://github.com/mutav-finance/mutav-protocol-solana/issues/165) was added in [#184](https://github.com/mutav-finance/mutav-protocol-solana/pull/184) (`tests/tests/cpi_depth.rs`) | `fees.rs::wrong_mint_or_token_program_is_rejected`; `interfaces.rs::a_reserve_with_adapters_fails_closed_in_this_binary`. A Squads-executed instruction already reaches stack height 4 of 5 | Map CPI depth before any adapter or hook; test the deepest path at height 2 |
| C6 | Rounding direction | [`math.rs`](../../programs/mutav/src/math.rs), `coverage_required` | Covered | `rounding.rs` (property tests: `round_trip_never_gains`, `inflation_attack_is_never_profitable`); `coverage.rs::coverage_required_rounds_up`; `fees.rs::take_rounds_down_in_the_reserves_favour` | Every new division in the current program states its rounding and is in the reserve's favour |
| C7 | `init_if_needed` | Not used in the v1 devnet program or the current program (`grep init_if_needed programs/` is empty); owner token accounts use ATA `create_idempotent` | N/A | `capital_async.rs::the_owners_cancel_recreates_its_share_account`; `queue_parking.rs::a_reassigned_share_account_cannot_wedge_the_redeem_queue` | Keep it absent; any idempotent create re-checks owner and mint |
| C8 | Duplicate mutable accounts | Treasury, payments and reserve accounts | Covered | `initialize.rs::treasury_and_payments_must_differ`, `treasury_and_payments_cannot_be_reserve_accounts` | Same for the current program's rent collector and destinations |
| C9 | Integer overflow | Checked math, overflow checks on in release | Covered | `math.rs::mul_div_errors_never_wraps`; `coverage.rs::compute_saturates_never_wraps`; `guarantees.rs::cover_sum_overflow_errors`; `rounding.rs::extremes_error_never_wrap` | The overflows that *revert* a needed path in the v1 devnet program are E2 (#141) and #144 (`shares_for` in a batch); in the current program both are fixed (`gate_hardening.rs::n1b_refresh_never_overflows_and_saturates`, `a_shares_for_overflow_stops_the_batch`) |
| C10 | Sysvar spoofing | The current program's instructions sysvar for the nonce refusal | Covered (current program) | The current program's `nonce.rs::a_wrong_instructions_sysvar_is_refused` | Address-check every sysvar passed as an account |

## 6. Not applicable, for the record

| Source | Why not |
|---|---|
| Ensuro ENSR-6 (component set inactive bricks funds) | No components or adapters in this binary; a reserve with adapters fails closed. Re-check with ADR 0027. |
| Ensuro tranches and internal loans (ENSR-2's context) | MUTAV has one share class and no internal lending. |
| Drift D3's oracle listing | No oracle read; one fixed mint per reserve. Re-check with the swap path in #124. |
| Nexus iosiro 5.5.4 "ETH Premium not sent to pool" | No native-asset path; fees arrive as BRS through `contribute_fees` with a receipt. |

## Sources

- Quantstamp, "Ensuro 3" (2025-12-17): <https://github.com/ensuro/ensuro/blob/main/audits/Quantstamp-Ensuro-v3-Final-Report-2025-12-17.pdf>
- iosiro, "Nexus Mutual V2 Audit" (2023-03-06): <https://gist.github.com/iosiro-security/9ab387c0f43fddfc50e3a66802d2f4f7>
- Dedaub, "Nexus Mutual Staking v2" (2022-07-12): <https://dedaub.com/audits/nexus-mutual/nexus-mutual-staking-v2-jul-12-2022/>
- BlockSec, Drift incident (2026-04-03): <https://blocksec.com/blog/drift-protocol-incident-multisig-governance-compromise-via-durable-nonce-exploitation>
- Halborn, "Explained: The Drift Hack (April 2026)": <https://www.halborn.com/blog/post/explained-the-drift-hack-april-2026>
- OnRe independent audits: <https://docs.onre.finance/security-and-verification/independent-audits.md>; Ackee report: <https://app.onre.finance/files/ackee-blockchain-onre-onre-report.pdf>; OtterSec report: <http://osec.io/reports/onre_app_solana_audit_final.pdf>
- MUTAV: [internal audit #3](../reviews/2026-12-internal-audit-3.md), [ADR 0034 role-split hardening](../decisions/0034-role-split-hardening.md), [vault function comparison](../research/vault-function-comparison.md), [OnRe comparable](../research/onre-comparable.md), coverage-gate benchmarks ([#158](https://github.com/mutav-finance/mutav-protocol-solana/pull/158)), [specification](../spec.md), [known limitations](known-limitations.md).
