# Prior-audit checklist

Findings from other protocols' audits and incidents, mapped to MUTAV's code paths. It is input for internal audit #5 and for the external auditor: each item names the source finding, the class of bug, where the same class could live in MUTAV, what MUTAV does about it today, and the check to run.

- **Code at:** `origin/main` [`5ed7769`](https://github.com/mutav-finance/mutav-protocol-solana/commit/5ed77695843fd6069632e8cbf276687466bd27e8) (paths below link to it). Where the layout pass changes a path, the equivalent on `origin/feat/layout-pass` [`aec39e0`](https://github.com/mutav-finance/mutav-protocol-solana/commit/aec39e03a9da27187232868f5305fb56cb4938ca) is given as **LP** (pinned links; the branch is still moving).
- **Date:** 2026-12-08. Internal material, not an independent audit.
- **Severities** are the source's own. They say how bad the bug was there, not here.

## Status legend

| Status | Meaning |
|---|---|
| **Covered** | A named test asserts the property on `main` (or on LP, where said). |
| **Mitigated** | The design rules the class out or bounds it; no single test, or the residual is accepted and documented. |
| **Open** | A tracked issue describes a MUTAV instance of the class. |
| **N/A** | The mechanism does not exist in MUTAV. Kept so the auditor can see it was considered. |

## Summary

| Status | Items |
|---|---|
| Covered | 26 |
| Mitigated | 4 |
| Open | 13 |
| N/A | 2 |
| **Total** | **45** (sections 1 to 5; section 6 lists 4 more N/A sources) |

The three open items that matter most, in order:

1. **Operator-driven freezes of exits and issuance** (E3, [#106](https://github.com/mutav-finance/mutav-protocol-solana/issues/106), [#159](https://github.com/mutav-finance/mutav-protocol-solana/issues/159)). Ensuro's ENSR-3 class: one key can raise required coverage (fake filings, new cover) until fills and new guarantees stop. `file_claim` has no cap and no reverse gear; there is no new-cover budget per period.
2. **No program-side delay on risk-increasing admin changes** (D2, D3, [#108](https://github.com/mutav-finance/mutav-protocol-solana/issues/108), [#123](https://github.com/mutav-finance/mutav-protocol-solana/issues/123)). The Drift 2026 class: a misled or pre-signed approval takes effect when the Squads time lock ends. LP adds the advance-nonce refusal and a 48 h delay on destinations; caps and `set_config` are still immediate.
3. **NAV edge cases that let value move between holders** (E1, E2, [#140](https://github.com/mutav-finance/mutav-protocol-solana/issues/140), [#141](https://github.com/mutav-finance/mutav-protocol-solana/issues/141), [#142](https://github.com/mutav-finance/mutav-protocol-solana/issues/142)). Ensuro's ENSR-1/ENSR-2 class: the NAV-move guard can be walked in one transaction, a dust share supply strands fees and can brick `refresh`, and a deposit into an empty reserve with unfunded provisions is priced at par.

---

## 1. Coverage-gated capital pools: Ensuro v3 (Quantstamp)

Source: Quantstamp, "Ensuro 3", audit 2025-11-24 to 2025-12-03 at commit `637ee48`, report dated 2025-12-17: [PDF](https://github.com/ensuro/ensuro/blob/main/audits/Quantstamp-Ensuro-v3-Final-Report-2025-12-17.pdf). 13 findings: 0 High, 2 Medium, 9 Low, 2 Informational. Ensuro is the closest audited prior art for a reserve that refuses new cover when locked capital would exceed capacity (see [Coverage-gated reserve benchmarks](https://github.com/mutav-finance/mutav-protocol-solana/blob/docs/coverage-gate-benchmarks/docs/research/coverage-gate-benchmarks.md)).

### E1. ENSR-1 "Pre-Loss Withdrawal Allows LPs to Escape Yield Vault Losses" (Medium, Fixed)

- **Class:** an exit priced from a stale mark lets early leavers push a known loss onto those who stay.
- **MUTAV path:** fills price from net assets computed inside the instruction, `brs_balance − provisions` ([`coverage.rs:94`](../../programs/mutav/src/coverage.rs#L94)), at [`fulfil_redeems.rs:131-132`](../../programs/mutav/src/instructions/capital/fulfil_redeems.rs#L131-L132) and [`:171`](../../programs/mutav/src/instructions/capital/fulfil_redeems.rs#L171), [`fulfil_deposits.rs:83-91`](../../programs/mutav/src/instructions/capital/fulfil_deposits.rs#L83-L91). The cached `nav_per_share` is only the guard's baseline ([`capital/mod.rs:80-92`](../../programs/mutav/src/instructions/capital/mod.rs#L80-L92)). LP: unchanged in shape ([`capital/mod.rs:80`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/capital/mod.rs#L80)).
- **Status: Open ([#140](https://github.com/mutav-finance/mutav-protocol-solana/issues/140)), with the on-chain mark Mitigated.** There is no off-chain mark: BRS is the only asset, internal accounting books only what the program moved, and a reserve with adapters fails closed ([`refresh.rs:56`](../../programs/mutav/src/instructions/public/refresh.rs#L56); test `interfaces.rs::a_reserve_with_adapters_fails_closed_in_this_binary`). Two residuals: (a) a loss known to the platform but not yet filed is invisible to the price; the claim-notice gate that would stop fills meanwhile is deferred ([known limitations](known-limitations.md)), and the runbook is "file before any fill"; (b) the NAV-move guard re-baselines on every `refresh`, so `[file_claim, refresh] × n` in one transaction walks NAV past `max_nav_move_bps` (#140, reproduced). LP keeps the per-call re-baseline ([`refresh.rs:107-116`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/public/refresh.rs#L107-L116)).
- **Auditor check:** confirm no fill or exit reads a cached value except as a guard baseline. Run the #140 test against LP. When adapters land (ADR 0027, [#124](https://github.com/mutav-finance/mutav-protocol-solana/issues/124)), confirm every move revalues the adapter in the same instruction ("mark before move", benchmark item 10).

### E2. ENSR-2 "Yield Vault Losses Can Block Vault Migration and Correct Accounting" (Medium, Acknowledged)

- **Class:** a loss (or gain) larger than a bound makes the accounting path itself revert, so the state can no longer be corrected.
- **MUTAV path:** `nav_per_share` ([`coverage.rs:103-108`](../../programs/mutav/src/coverage.rs#L103-L108)), `is_underwater` ([`coverage.rs:115`](../../programs/mutav/src/coverage.rs#L115)), `refresh`, the fills, `contribute_fees` / `sweep_income` share checks ([`contribute_fees.rs:88-91`](../../programs/mutav/src/instructions/operator/contribute_fees.rs#L88-L91), [`sweep_income.rs:103-106`](../../programs/mutav/src/instructions/operator/sweep_income.rs#L103-L106)). LP: same functions at the same lines in `coverage.rs`; [`contribute_fees.rs:97`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/operator/contribute_fees.rs#L97), [`sweep_income.rs:104`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/operator/sweep_income.rs#L104).
- **Status: Open ([#141](https://github.com/mutav-finance/mutav-protocol-solana/issues/141), [#142](https://github.com/mutav-finance/mutav-protocol-solana/issues/142)).** Losses never block the claim path: `claims.rs::file_claim_works_while_paused_and_under_covered`, `pay_claim_is_never_refused_for_coverage`, `demo_pay_claim_succeeds_while_under_covered`. But a fee into a 1-unit share supply makes `nav_per_share` overflow u64, after which `refresh`, both fills and `clear_fulfil_halt` return `MathOverflow` (#141, reproduced). And with zero shares the underwater check is skipped, so a deposit into a reserve whose provisions exceed its balance is filled at par (#142, reproduced; "new money pays for old losses").
- **Auditor check:** search for any reachable state in which `refresh`, `file_claim`, `pay_claim` or `clear_fulfil_halt` reverts on arithmetic; fuzz share supply near 0 and 1 with large inflows and provisions above balance.

### E3. ENSR-3 "SCR Manipulation Can Halt or Severely Throttle Liquidity Provider Withdrawals" (Low, Acknowledged)

- **Class:** a role that locks capital (opens cover) can raise the locked amount until withdrawals stop; nothing on-chain rate-limits it.
- **MUTAV path:** redemptions fill only from free capital; `register_guarantee` books new cover up to free capital ([`register_guarantee.rs:75-108`](../../programs/mutav/src/instructions/operator/register_guarantee.rs#L75-L108)); `file_claim` books provisions with no cap and no pause gate ([`file_claim.rs:56-97`](../../programs/mutav/src/instructions/operator/file_claim.rs#L56-L97)). LP: [`register_guarantee.rs:117`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/operator/register_guarantee.rs#L117), [`file_claim.rs:123`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/operator/file_claim.rs#L123).
- **Status: Open ([#106](https://github.com/mutav-finance/mutav-protocol-solana/issues/106), [#159](https://github.com/mutav-finance/mutav-protocol-solana/issues/159), [#160](https://github.com/mutav-finance/mutav-protocol-solana/issues/160)).** A compromised operator can file the full cover of real guarantees and push the reserve under required coverage, then underwater, in under a minute; revoking the operator undoes none of it (#106). There is no new-cover budget per period (PC-43, #159) and no per-agency exposure cap (#160; the LP `AgencyBook` has no such field). Ensuro declined the per-epoch limit Quantstamp asked for; MUTAV's benchmark ranks it first.
- **Auditor check:** compute how much of the exit capacity a single operator key can freeze without the protocol admin, and how fast the admin can undo it.

### E4. ENSR-4 "Unlimited ERC-20 Approvals Enable Malicious Yield Vault to Drain Funds" (Low, Fixed)

- **Class:** a standing allowance to an external program lets that program pull the whole balance if it is malicious or upgraded.
- **MUTAV path:** the program never approves or delegates; every outflow is a PDA-signed transfer to a fixed destination. Money accounts are checked for no delegate and no close authority ([`admin/mod.rs:137-138`](../../programs/mutav/src/instructions/admin/mod.rs#L137-L138), [`:305`](../../programs/mutav/src/instructions/admin/mod.rs#L305)).
- **Status: Covered.** `interfaces.rs::a_money_account_may_not_have_a_delegate_a_close_authority_or_be_frozen`; requests are owner-only, never delegate (`capital_async.rs::a_delegate_cannot_redeem_another_wallets_shares`, `fees.rs::a_source_not_owned_by_the_operator_is_rejected_even_as_delegate`).
- **Auditor check:** `grep approve` stays empty; with adapters (#124), the planned swap PDA holds only transit accounts and the vault authority never signs a route.

### E5. ENSR-11 "Payout-worthy incident may not be paid if it occurs near the policy expiration" (Low, Acknowledged)

- **Class:** anyone can expire a cover before a valid loss near its end is filed.
- **MUTAV path:** on `main` a guarantee stays `ACTIVE` until the operator closes it; there is no expiry, and the 15-day filing window is a typed TODO enforced off-chain ([`file_claim.rs:59-60`](../../programs/mutav/src/instructions/operator/file_claim.rs#L59-L60)). LP adds `record_liability_end` ([`record_liability_end.rs:86`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/operator/record_liability_end.rs#L86)) and a claims tail: `file_claim` accepts `ACTIVE`, `ENDING` and `ENDED` within the tail ([`file_claim.rs:153`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/operator/file_claim.rs#L153)).
- **Status: Covered (LP).** `lifecycle.rs::ending_closes_only_after_the_claims_tail`, `a_later_end_never_moves_it_later`, `a_product_without_a_claims_tail_cannot_end_a_liability`. On `main` the end is the operator's close only (`guarantees.rs::close_rejects_a_non_operator`).
- **Auditor check:** no permissionless path ends a liability or closes a guarantee before its claims tail; the end only moves earlier.

### E6. ENSR-7 / ENSR-8 strict inequality at a limit (Low, Fixed)

- **Class:** a cap check uses `<` where the matching update uses `<=`, so the limit itself is unreachable or inconsistent.
- **MUTAV path:** the claim caps ([`pay_claim.rs:162-170`](../../programs/mutav/src/instructions/operator/pay_claim.rs#L162-L170)), the coverage post-condition ([`register_guarantee.rs:94-106`](../../programs/mutav/src/instructions/operator/register_guarantee.rs#L94-L106)), `max_tvl`, `max_cover_per_guarantee`.
- **Status: Covered.** `claims.rs::pay_claim_per_call_cap_at_the_boundary`, `capital_async.rs::fulfil_deposits_tvl_cap_at_the_boundary`, `caps.rs::per_guarantee_cap_at_the_boundary`, `coverage_gate.rs::registration_fits_exactly_up_to_free_capital`.
- **Auditor check:** every new cap added by LP (book, product, destination delays) has an at-the-boundary test.

### E7. ENSR-9 "Precision Loss in Cost of Capital Calculation Due to Premature Division" (Low, Fixed)

- **Class:** dividing before multiplying loses precision against the protocol.
- **MUTAV path:** [`math.rs:23-73`](../../programs/mutav/src/math.rs#L23-L73) (`mul_div_u128` with explicit rounding, one division last), `coverage_required` ([`coverage.rs:35`](../../programs/mutav/src/coverage.rs#L35)).
- **Status: Covered.** `rounding.rs::conversions_round_in_the_reserves_favour`, `round_trip_never_gains`; `coverage.rs::coverage_required_rounds_up` and the `mul_div_brackets_the_exact_quotient` property test.
- **Auditor check:** no `/` on u64 outside `math.rs` in money paths.

### E8. ENSR-5 "UUPS Upgrade Can Change the Pool's Underlying Currency" (Low, Fixed)

- **Class:** an upgrade silently changes an asset that existing balances are denominated in.
- **MUTAV path:** the reserve mint is part of the config seeds (`[CONFIG_SEED, reserve_mint]`) and never changes.
- **Status: Covered.** `set_config.rs::reserve_mint_and_token_program_never_change`, `initialize.rs::each_reserve_mint_gets_its_own_config`, `version_guard.rs::every_instruction_refuses_a_newer_config_layout`.
- **Auditor check:** on LP, `ReserveConfig` keeps its mint immutable and every reserve-scoped PDA is seeded on it.

### E9. ENSR-10 "Signature Replay Across Riskmodules" (Low, Fixed)

- **Class:** a signed or proven message is not bound to its domain, so it is valid in another one.
- **MUTAV path:** the program verifies no off-chain signature. The allowlist proof leaf is `sha256(0x00 ‖ owner)`, not bound to a config ([`allowlist.rs:23`](../../programs/mutav/src/allowlist.rs#L23)); the root is set per config by the protocol admin.
- **Status: N/A.** A proof is only reusable where the admin set the same root. LP's record hashes bind the reserve key (`hashing.rs`).
- **Auditor check:** if LP's segmented reserves (ADR 0033) share one allowlist root, confirm that is intended.

### E10. Suggestion S5 "Lack of Independent Borrower Whitelist Allows Full Compromise if PolicyPool Is Breached" (Acknowledged)

- **Class:** one trusted component can lock, unlock and borrow capital; its compromise is total.
- **MUTAV path:** the operator key; bounded by the claim caps per call and per 31 days and by the fixed payments account ([`pay_claim.rs:162-173`](../../programs/mutav/src/instructions/operator/pay_claim.rs#L162-L173)).
- **Status: Open ([#143](https://github.com/mutav-finance/mutav-protocol-solana/issues/143), [#107](https://github.com/mutav-finance/mutav-protocol-solana/issues/107)).** The post-adjustment approval rule keys on `cover_adjusted_at` only, so `close VOID → register → file → pay` in one transaction sidesteps it (#143, reproduced; still at LP [`pay_claim.rs:186`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/operator/pay_claim.rs#L186)). Raising `max_claim_per_period` for one approved claim widens the room for unapproved ones (#107).
- **Auditor check:** the worst case a compromised operator reaches in one transaction and in one 31-day window, before the pauser revokes it.

## 2. Cover allocation and expiry: Nexus Mutual (iosiro, Dedaub)

Sources: iosiro, "Nexus Mutual V2 Audit", 2023-03-06, [gist](https://gist.github.com/iosiro-security/9ab387c0f43fddfc50e3a66802d2f4f7) (six Highs in the body, all closed; the executive summary says seven). Dedaub, "Nexus Mutual Staking v2", 2022-07-12, [report](https://dedaub.com/audits/nexus-mutual/nexus-mutual-staking-v2-jul-12-2022/) (no fix review published).

> Correction to the [benchmark note](https://github.com/mutav-finance/mutav-protocol-solana/blob/docs/coverage-gate-benchmarks/docs/research/coverage-gate-benchmarks.md) (item 7): only one iosiro High is "capacity not released on cover edit" (5.5.3); 5.5.1 is a related allocation-id bug, and 5.5.7 is the claim-after-edit consequence.

### N1. iosiro 5.5.3 "Editing cover does not deallocate existing cover" (High, Closed)

- **Class:** editing a cover adds the new amount to the locked total without releasing the old one.
- **MUTAV path:** `finalize_cover_adjustment` adds only `Δ = new_total − old_total`, increase only, nothing paid ([`adjust_cover.rs:196-238`](../../programs/mutav/src/instructions/operator/adjust_cover.rs#L196-L238), [`:343`](../../programs/mutav/src/instructions/operator/adjust_cover.rs#L343)); `close_guarantee` releases the remaining cover of the adjusted covers ([`close_guarantee.rs:72-76`](../../programs/mutav/src/instructions/operator/close_guarantee.rs#L72-L76)). LP: [`check_step` at `adjust_cover.rs:322`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/operator/adjust_cover.rs#L322), finalize at `:493`, and the `AgencyBook` sums ([`close_guarantee.rs:134-155`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/operator/close_guarantee.rs#L134-L155)).
- **Status: Covered**, one gap open. `guarantees.rs::remaining_cover_total_matches_the_book_after_any_sequence`, `adjust_cover_props.rs` (invariants over random register, file, pay, adjust, close), `claim_invariants.rs::filing_and_paying_keep_the_book_consistent`; LP `agency_book.rs::close_after_pay_and_adjust_brings_the_book_to_zero` and `t2_full`. The random sequences never close as `CLOSE_VOID` ([#161](https://github.com/mutav-finance/mutav-protocol-solana/issues/161)).
- **Auditor check:** Σ guarantees = `VaultState.remaining_cover_total` = Σ `AgencyBook.remaining_cover_sum` after every writer, including `CLOSE_VOID` and a close with a pending adjustment.

### N2. iosiro 5.5.1 "`coverId` not set when allocating capacity" (High, Closed)

- **Class:** an allocation is booked against the wrong record because its id is unset or defaulted.
- **MUTAV path:** each guarantee is bound by seeds (`[GUARANTEE_SEED, config, id]` on `main`; agency key and `agency_seq == book.next_agency_seq` on LP, [`register_guarantee.rs:76-80`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/operator/register_guarantee.rs#L76-L80)).
- **Status: Covered.** `guarantees.rs::duplicate_id_fails`; LP `agency_book.rs::every_book_context_binds_book_and_guarantee_to_one_agency_key`, `every_writer_refuses_a_foreign_a_non_book_and_a_missing_book`.
- **Auditor check:** every instruction taking both a book and a guarantee binds them to the same agency key.

### N3. iosiro 5.5.7 "`redeemPayout()` may fail when claiming during grace period of previous segment"

- **Class:** a claim against the pre-edit amount underflows once the edit has released part of it; Nexus disabled edits.
- **MUTAV path:** `adjust_cover` and its finalize require `open_claims == 0` and nothing paid ([`adjust_cover.rs:181-183`](../../programs/mutav/src/instructions/operator/adjust_cover.rs#L181-L183)); `pay_claim` bounds the payment by the leg's remaining cover minus other open provisions ([`pay_claim.rs:113-127`](../../programs/mutav/src/instructions/operator/pay_claim.rs#L113-L127)).
- **Status: Covered.** `claims.rs::pay_claim_cannot_take_another_open_filings_provision`, `pay_claim_surfaces_a_broken_leg_invariant_instead_of_masking_it`; the adjust tests refuse a finalize with an open claim.
- **Auditor check:** no sequence pays more than a leg's cover, and none underflows a leg; see also #143 (E10).

### N4. iosiro 5.5.9 "Expired cover included in MCR calculations" (Medium, Closed)

- **Class:** the active-cover total grows on every sale and never shrinks on expiry, so the capital requirement inflates.
- **MUTAV path:** `remaining_cover_total` shrinks only by `pay_claim` and `close_guarantee` ([`close_guarantee.rs:72-76`](../../programs/mutav/src/instructions/operator/close_guarantee.rs#L72-L76)). There is no on-chain expiry: a lease that ended but was never closed keeps its cover in required coverage.
- **Status: Mitigated.** It fails safe (more coverage required, less issuance and fewer exits), never toward paying out unbacked. LP adds liability end and `RELEASED` closes after the tail, still operator-driven. Reconciliation against the platform's book is [#162](https://github.com/mutav-finance/mutav-protocol-solana/issues/162) (open).
- **Auditor check:** count guarantees past their liability end that are still `ACTIVE`/`ENDED` on devnet; confirm the watch or the verify-coverage script flags them.

### N5. iosiro 5.5.10 "Incorrect refund calculation", 5.5.11 "Incorrect premium calculation" (Medium, Closed)

- **Class:** fee or refund arithmetic on the wrong period or with misplaced parentheses.
- **MUTAV path:** the program does not price guarantees; the guarantee fee is set off-chain. On-chain it only splits the take ([`contribute_fees.rs`](../../programs/mutav/src/instructions/operator/contribute_fees.rs)).
- **Status: Covered** for the split: `fees.rs::take_rounds_down_in_the_reserves_favour`, `maximum_take_is_thirty_percent`.
- **Auditor check:** none beyond the split; pricing review belongs to mutav-app.

### N6. iosiro 5.5.5 "Unable to migrate cover due to changes in contract's slot layout" (High, Closed)

- **Class:** an upgrade moves a field, so old records decode wrongly.
- **MUTAV path:** frozen layouts with `_reserved` carves, golden layout fixtures (`tests/tests/layout`), version bytes on every account. LP is the deliberate layout reset before mainnet (ADR 0036, ADR 0037).
- **Status: Covered.** `padding.rs::padding_bytes_are_where_the_layout_says`, `padding_survives_every_instruction`; `version_guard.rs`; `idl-compat` in CI. Audit #3 NEW-R2-1/NEW-R2-2 (rollback) fixed.
- **Auditor check:** LP fixtures match the spec's byte tables; a v1 account cannot be read as an LP account or the reverse.

### N7. Dedaub C1 "Users can overwrite the pool manager's deposit records" (Critical) and M1 (`tokenId = 0` sentinel)

- **Class:** a zero id or timestamp doubles as "new" and as a real record.
- **MUTAV path:** queue seqs and request PDAs ([`capital/mod.rs:194-236`](../../programs/mutav/src/instructions/capital/mod.rs#L194-L236)); zero timestamps as "none" in the adjustment fields (audit #3 NEW-R1-4, fixed: `require!(now > 0)` at [`adjust_cover.rs:251`](../../programs/mutav/src/instructions/operator/adjust_cover.rs#L251)).
- **Status: Covered.** `capital_async.rs::queue_invariants_hold_over_random_sequences`, `unknown_request_status_or_version_is_refused`.
- **Auditor check:** list every field where `0` means "none" (on LP too: `pending_at`, `closed_at`, `agency_seq`) and confirm `0` is unreachable as a real value.

### N8. Dedaub H1 (bit packing) and M2 "No update will ever be possible for tranches" (stale buckets)

- **Class:** packed bucket state or a rolling window that never advances.
- **MUTAV path:** the 31-day claim window in `pay_claim`; LP flag bits (`G_FLAG_*`, `disabled_ops`).
- **Status: Covered.** `claims.rs::pay_claim_per_period_cap_over_31_sliding_days`; `set_config.rs::unsupported_feature_bits_fail_closed`.
- **Auditor check:** on LP, unknown flag bits fail closed in every reader.

## 3. Governance and signing: Drift, 2026-04-01

Sources: BlockSec, ["Drift Protocol Incident: Multisig Governance Compromise via Durable Nonce Exploitation"](https://blocksec.com/blog/drift-protocol-incident-multisig-governance-compromise-via-durable-nonce-exploitation) (2026-04-03); Halborn, ["Explained: The Drift Hack (April 2026)"](https://www.halborn.com/blog/post/explained-the-drift-hack-april-2026) (2026-04-06); Drift's thread ([Thread Reader](https://threadreaderapp.com/thread/2039564437795836039)). Two of five Security Council members (Squads v4, 2-of-5, no time lock) pre-signed transactions with durable nonces; the attacker held them for over a week and through a council change, then transferred the admin, listed a worthless collateral token on its own oracle and removed withdrawal limits. Reported loss $270M to $285M. No program bug.

### D1. Durable-nonce pre-signed approvals

- **Class:** a signature that never expires can be executed after its context has changed.
- **MUTAV path:** every instruction signed by the protocol admin. On `main`: practice only ([signing ceremony](signing-ceremony.md) rules 7 and 9, [verify a proposal](verify-proposal.md) rule 6, baseline row 7 "practice, not enforceable") and the [governance watch](governance-watch.md) nonce-account check. LP: `refuse_advance_nonce` ([`admin/mod.rs:45`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/admin/mod.rs#L45)) on admin instructions (ADR 0034 §3).
- **Status: Open ([#123](https://github.com/mutav-finance/mutav-protocol-solana/issues/123)); Covered on LP for the execute transaction.** LP `nonce.rs::every_admin_instruction_refuses_a_durable_nonce_and_the_rest_accept_one`, `an_admin_call_by_cpi_sees_the_outer_transaction`, `a_wrong_instructions_sysvar_is_refused`. As ADR 0034 says, this does **not** close the Drift vector: pre-signed Squads `proposal_create` / `proposal_approve` never reach MUTAV.
- **Auditor check:** the sysvar check scans every top-level instruction; a CPI from Squads sees the outer transaction; the watch flags any multisig transaction whose first instruction is `AdvanceNonceAccount`.

### D2. No time lock and a low threshold on the admin multisig

- **Class:** an approval takes effect at once, so nobody can react between approval and execution.
- **MUTAV path:** the program has no delay of its own; the delay is a Squads property. Every admin handler checks only `config.admin == signer`; `propose_admin` accepts any distinct key ([`admin/mod.rs:56-69`](../../programs/mutav/src/instructions/admin/mod.rs#L56-L69)). LP: payments, treasury and rent-collector destinations take effect 48 h after proposal, vetoable by the admin, the pauser or a guardian ([`destinations.rs:210`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/admin/destinations.rs#L210)).
- **Status: Open ([#108](https://github.com/mutav-finance/mutav-protocol-solana/issues/108), [#99](https://github.com/mutav-finance/mutav-protocol-solana/issues/99)).** LP covers destinations (`destinations.rs::a_destination_takes_effect_48_hours_after_its_proposal_and_not_before`, `the_admin_the_pauser_and_each_guardian_may_veto`); cap raises, `set_config` and role handovers still apply when the vault transaction executes. The devnet test deploy's Squads time locks are below the ADR 0028 floor (#99).
- **Auditor check:** list every admin instruction that increases risk (cap raise, `c` lower, stress buffer lower, role handover) and whether it is delayed and vetoable on LP.

### D3. Admin can remove withdrawal limits and list new collateral

- **Class:** once the admin key is taken, limits and asset lists are one instruction away.
- **MUTAV path:** the reserve mint is fixed in the seeds (no listing path); outflows go only to the payments account, the treasury, `claims` or the owner (security README rule 5). Claim caps are `set_config` fields, immediate.
- **Status: Open ([#108](https://github.com/mutav-finance/mutav-protocol-solana/issues/108)).** No new collateral is possible (Covered: `set_config.rs::reserve_mint_and_token_program_never_change`); a cap raise followed by operator claims is the drain path #108 describes.
- **Auditor check:** the fastest path from a taken admin key to BRS leaving the reserve, on `main` and on LP.

### D4. Squads spending limits bypass the time lock (ADR 0034 §6)

- **Class:** a pre-authorised spending path skips the vote and the time lock.
- **MUTAV path:** off-program: the protocol-admin, upgrade and any reserve-holding multisig. `verify-proposal` decodes `AddSpendingLimit` (`scripts/release/lib/squads-tx.ts`).
- **Status: Open ([#123](https://github.com/mutav-finance/mutav-protocol-solana/issues/123)).** The watch check that expects no `SpendingLimit` account and the deploy-script refusal are proposed in ADR 0034, not built.
- **Auditor check:** `getProgramAccounts` on Squads for `SpendingLimit` with each multisig key returns none.

### D5. Signers approved what they could not see

- **Class:** the build-display-sign chain is compromised, not the keys.
- **MUTAV path:** `/admin` composes; members check with `verify-proposal` on their own machine and approve in the Squads app.
- **Status: Open ([#145](https://github.com/mutav-finance/mutav-protocol-solana/issues/145), [#146](https://github.com/mutav-finance/mutav-protocol-solana/issues/146), [#147](https://github.com/mutav-finance/mutav-protocol-solana/issues/147), [#152](https://github.com/mutav-finance/mutav-protocol-solana/issues/152)).** The program id is taken from the intent (#145); a loader `Write` beside the upgrade passes (#146); the watch skips some approved proposals (#147); `/admin` signs server-built bytes unchecked (#152).
- **Auditor check:** in scope for the off-chain tooling review, not the program.

## 4. Solana RWA vault: OnRe (Ackee, OtterSec)

Sources: OnRe's audit list at [docs.onre.finance](https://docs.onre.finance/security-and-verification/independent-audits.md). Ackee Blockchain, "Tokenized (re)Insurance Pools", v1.2 2025-11-25, [PDF](https://app.onre.finance/files/ackee-blockchain-onre-onre-report.pdf) (17 findings). OtterSec, "OnreApp Solana", 2026-07-30, [PDF](http://osec.io/reports/onre_app_solana_audit_final.pdf) (16 findings). Four Quantstamp reports (2025 to 2026) are listed but their findings could not be read (the certificate pages render client-side); the auditor should request them. MUTAV's function-level comparison is in [Vault function comparison](../research/vault-function-comparison.md) and [OnRe comparable](../research/onre-comparable.md).

### O1. Ackee L2 "Boss role hijack via Initialize call frontrun" (Low, Fixed)

- **Class:** whoever calls `initialize` first owns the program.
- **MUTAV path:** `initialize` requires the upgrade authority from `ProgramData` ([`initialize.rs:61-72`](../../programs/mutav/src/instructions/admin/initialize.rs#L61-L72), `upgrade_authority_of` at `:264`).
- **Status: Covered.** `initialize.rs::initialize_only_by_the_upgrade_authority`, `program_data_with_another_authority_rejected`, `program_data_of_another_program_rejected`, `second_initialize_fails`.
- **Auditor check:** the same on LP's protocol and reserve initializers.

### O2. Ackee L1 "Unsafe Single-Step Ownership Transfer" (Low, Fixed)

- **Class:** the top role can be handed to a dead key.
- **MUTAV path:** propose / accept / cancel per role, with expiry ([`roles.rs`](../../programs/mutav/src/instructions/admin/roles.rs)); LP [`roles.rs:149-535`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/admin/roles.rs#L149).
- **Status: Covered.** `roles_pause.rs::admin_handover_in_two_steps`, `accept_re_checks_the_roles_of_now`, `cancel_pending_clears_a_handover`. The open part is #108 (the next admin may be any key, not a time-locked Squads vault).
- **Auditor check:** a pending handover expires and can be cancelled; accept re-validates role separation.

### O3. Ackee M3 "Boss Unbounded ONyc Token Minting" (Medium, Fixed)

- **Class:** a role can mint shares not backed by deposits.
- **MUTAV path:** shares are minted only in `claim_shares` for a filled deposit ([`claim_shares.rs:91`](../../programs/mutav/src/instructions/capital/claim_shares.rs#L91)); the mint authority is a PDA; no admin mint path.
- **Status: Covered.** `capital_async.rs::claim_shares_is_owner_only_fulfilled_only_and_never_paused`, `rounding.rs::conversions_never_dilute`.
- **Auditor check:** `mint_to` has one call site, and its amount comes from the filled request.

### O4. Ackee M1 "Missing token_program constraint prevents Token-2022 vault withdrawals" (Medium, Fixed)

- **Class:** a token program defaulted instead of bound to the mint.
- **MUTAV path:** token accounts are `InterfaceAccount`s bound to the config's mint and token program.
- **Status: Covered.** `fees.rs::wrong_mint_or_token_program_is_rejected`, `income.rs::wrong_mint_or_token_program_is_refused`, `interfaces.rs::claim_and_cancel_create_the_owners_token_accounts`.
- **Auditor check:** every token CPI takes the program from the config, never from the caller unchecked.

### O5. Ackee M4 / W9 / W10 Token-2022 extensions unchecked (Medium Acknowledged; Warnings Fixed)

- **Class:** permanent delegate, transfer fee, transfer hook or default-frozen state break custody or the price math.
- **MUTAV path:** [`token_guard.rs:28-60`](../../programs/mutav/src/token_guard.rs#L28-L60), run at `initialize` only.
- **Status: Open ([#144](https://github.com/mutav-finance/mutav-protocol-solana/issues/144), Info).** `mint_guard.rs` refuses permanent delegate, transfer hook, non-zero or changeable transfer fee, non-transferable, `DefaultAccountState = Frozen`, scaled UI amount, interest-bearing and pausable. It accepts `DefaultAccountState = Initialized`, which the freeze authority can flip later (#144); the guard is not re-run. Same check on LP. A second reserve asset needs a screen at every swap (#124).
- **Auditor check:** refuse `DefaultAccountState` outright; re-run the screen whenever a new mint is admitted.

### O6. OtterSec ADV-02 "Denial of Service via Prefunding Account" (Low, Resolved)

- **Class:** sending lamports to a PDA before it is created makes `create_account` fail forever.
- **MUTAV path:** Anchor `init` allocates and assigns a prefunded address; the income inbox may be created by a third party first. Off-chain, a closed request PDA funded with lamports breaks the SDK's queue reads ([`capital/mod.rs:212-229`](../../programs/mutav/src/instructions/capital/mod.rs#L212-L229) treats it as closed; the SDK does not).
- **Status: Open ([#150](https://github.com/mutav-finance/mutav-protocol-solana/issues/150)) off-chain; Covered on-chain.** `income.rs::initialize_succeeds_when_a_third_party_created_the_inbox_first`; `capital_async.rs::the_head_crank_clears_request_cancel_cycles`.
- **Auditor check:** no `system_program::create_account` CPI in the program; every PDA created later (LP books, filings, receipts, pending adjustments) tolerates prefunding.

### O7. OtterSec SUG-00 "Zero Outputs Bypass Redemption Safeguards" (Info, Resolved) and SUG-03 "Ceiling Fees can Confiscate Redemptions" (Info, Ack'd)

- **Class:** a fill that pays or mints 0; a rounded-up fee charged once per partial fill.
- **MUTAV path:** `shares_for` / `assets_for` ([`math.rs:48-73`](../../programs/mutav/src/math.rs#L48-L73)); whole fills only, no exit fee.
- **Status: Covered.** `capital_async.rs::a_deposit_that_would_mint_zero_shares_is_not_filled`, `rounding.rs::deposit_into_a_zero_nav_reserve_is_refused_upstream`, `inflation_attack_does_not_zero_the_next_depositor`. Partial fills are deferred, and the plan charges any rounding once per request ([known limitations](known-limitations.md)). The dust-supply case is E2 (#141).
- **Auditor check:** when partial fills land, rounding is per request, not per fill.

### O8. Ackee W8 "Immediate Fee Changes Enable TOCTOU Attacks" (Warning, Acknowledged)

- **Class:** a parameter that sets the user's price changes between quote and fill.
- **MUTAV path:** `set_config` is immediate; requests carry `min_shares_out` / `min_assets_out`, and the admin's fills carry `nav_bounds`.
- **Status: Mitigated.** `interfaces.rs::a_deposit_price_limit_stops_the_batch_at_its_request`, `a_redeem_price_limit_stops_the_batch_at_its_request`, `fills_refuse_a_nav_outside_the_bounds`. The fee take does not touch holder value directly (`fees.rs::the_take_never_touches_stable_assets`). Delay on config is #108.
- **Auditor check:** no parameter that changes a holder's outcome escapes the request's own price limit.

### O9. OtterSec ADV-01 "Stale Exclusion Cache Skews Market Stats" and SUG-05 "External ONyc Deflates Circulating Supply" (Ack'd)

- **Class:** a cached supply or balance drifts from the real one.
- **MUTAV path:** `shares_outstanding` and `brs_balance` are internal counters; donations do not move NAV.
- **Status: Mitigated.** `income.rs::no_drift_between_the_reserve_and_brs_balance`, `rounding.rs::inflation_with_donation_equal_to_the_deposit`. Residual: a holder can burn shares with SPL Token, so the mint supply and invariant 4 drift (noted in #141).
- **Auditor check:** decide whether a burn must be refused (mint without burn rights is impossible in SPL) or invariant 4 restated.

### O10. OtterSec ADV-03 "Mutable Setters Desynchronize Protocol State" (Low, Resolved)

- **Class:** a setter changes a mint that other records copied.
- **MUTAV path:** mints are immutable and in the seeds.
- **Status: Covered.** `set_config.rs::reserve_mint_and_token_program_never_change`.
- **Auditor check:** LP `ProtocolConfig` / `ReserveConfig` setters touch no field other accounts copy.

### O11. OtterSec SUG-01 "Missing Boss Authorization Enables Fee Vault Drainage" (Info, Ack'd)

- **Class:** an unsigned withdraw is safe only because its destination is fixed.
- **MUTAV path:** permissionless instructions: `refresh`, `advance_queue_head`, `finalize_cover_adjustment`, and on LP the reclaim crank (lamports only to `rent_collector`, [`reclaim.rs:30-40`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/public/reclaim.rs#L30-L40)).
- **Status: Mitigated.** None moves BRS. LP `reclaim.rs::a_rent_collector_other_than_the_protocols_is_refused`, `a_guarantee_closes_to_the_rent_collector_only`.
- **Auditor check:** a permissionless call can neither move BRS nor choose where lamports go.

## 5. Classic Solana classes

Each maps to existing tests. The auditor should rerun them against LP, where most account contexts changed.

| # | Class | MUTAV path | Status | Evidence | Check |
|---|---|---|---|---|---|
| C1 | Missing signer check | Every admin, operator and owner instruction | Covered | `roles_pause.rs::every_admin_instruction_rejects_a_non_admin_signer`; `*_rejects_a_non_operator` in `claims.rs`, `guarantees.rs`, `fees.rs`, `income.rs`; `capital_async.rs::request_deposit_requires_the_source_owner_to_sign` | Run against every LP instruction, including books, products, destinations, reclaim |
| C2 | Missing owner or type check | Anchor typed accounts; manual `load_slot` ([`capital/mod.rs:222-236`](../../programs/mutav/src/instructions/capital/mod.rs#L222-L236)); `ProgramData` read in `initialize` | Covered | `capital_async.rs::unknown_request_status_or_version_is_refused`; `initialize.rs::program_data_owned_by_another_program_rejected`, `malformed_program_data_rejected`; `version_guard.rs` | Every `UncheckedAccount` / `AccountInfo` has an owner and address check |
| C3 | PDA seed confusion | `config` taken without seeds in six instructions ([`register_guarantee.rs:32-36`](../../programs/mutav/src/instructions/operator/register_guarantee.rs#L32-L36) and others); LP `reserve_config` bound by `has_one = protocol` only ([`register_guarantee.rs:56-61`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/operator/register_guarantee.rs#L56-L61)) | Open [#144](https://github.com/mutav-finance/mutav-protocol-solana/issues/144) | Safe today (only the initializer creates a config-typed account); `initialize.rs::each_reserve_mint_gets_its_own_config`; LP `agency_book.rs::every_book_context_binds_book_and_guarantee_to_one_agency_key` | Add seeds on every config/reserve binding; try a second reserve's config in each context |
| C4 | Account revival after close; reinitialisation | `main` closes only request PDAs (seqs never reused). LP reclaim closes filings and guarantees ([`reclaim.rs:122`, `:229`](https://github.com/mutav-finance/mutav-protocol-solana/blob/aec39e03a9da27187232868f5305fb56cb4938ca/programs/mutav/src/instructions/public/reclaim.rs#L122)); guarantee PDAs use a monotonic `agency_seq`; a filing closes only once its guarantee is `CLOSED`, which `file_claim` refuses | Covered | `initialize.rs::second_initialize_fails`; `guarantees.rs::duplicate_id_fails`, `close_twice_fails`; LP `reclaim.rs::a_filed_filing_never_closes`, `a_guarantee_with_live_filings_stays`, `a_guarantee_not_closed_keeps_its_records` | After reclaim, the same `notice_ref_hash` cannot be filed or paid again (a filing PDA was the idempotency record) |
| C5 | Arbitrary CPI | CPIs: token (program from config), ATA `create_idempotent` ([`capital/mod.rs:171-190`](../../programs/mutav/src/instructions/capital/mod.rs#L171-L190)), System, `emit_cpi` ([`events.rs:128`](../../programs/mutav/src/events.rs#L128)). No adapter CPI (fails closed) | Covered; depth Open [#165](https://github.com/mutav-finance/mutav-protocol-solana/issues/165) | `fees.rs::wrong_mint_or_token_program_is_rejected`; `interfaces.rs::a_reserve_with_adapters_fails_closed_in_this_binary`. A Squads-executed instruction already reaches stack height 4 of 5 | Map CPI depth before any adapter or hook; test the deepest path at height 2 |
| C6 | Rounding direction | [`math.rs`](../../programs/mutav/src/math.rs), `coverage_required` | Covered | `rounding.rs` (property tests: `round_trip_never_gains`, `inflation_attack_is_never_profitable`); `coverage.rs::coverage_required_rounds_up`; `fees.rs::take_rounds_down_in_the_reserves_favour` | Every new LP division states its rounding and is in the reserve's favour |
| C7 | `init_if_needed` | Not used on `main` or LP (`grep init_if_needed programs/` is empty); owner token accounts use ATA `create_idempotent` | N/A | `capital_async.rs::the_owners_cancel_recreates_its_share_account`; `queue_parking.rs::a_reassigned_share_account_cannot_wedge_the_redeem_queue` | Keep it absent; any idempotent create re-checks owner and mint |
| C8 | Duplicate mutable accounts | Treasury, payments and reserve accounts | Covered | `initialize.rs::treasury_and_payments_must_differ`, `treasury_and_payments_cannot_be_reserve_accounts`; `set_config.rs::payments_cannot_be_a_reserve_account` | Same for LP's rent collector and destinations |
| C9 | Integer overflow | Checked math, overflow checks on in release | Covered | `math.rs::mul_div_errors_never_wraps`; `coverage.rs::compute_saturates_never_wraps`; `guarantees.rs::cover_sum_overflow_errors`; `rounding.rs::extremes_error_never_wrap` | The overflows that *revert* a needed path are E2 (#141) and #144 (`shares_for` in a batch) |
| C10 | Sysvar spoofing | LP instructions sysvar for the nonce refusal | Covered (LP) | LP `nonce.rs::a_wrong_instructions_sysvar_is_refused` | Address-check every sysvar passed as an account |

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
- MUTAV: [internal audit #3](../reviews/2026-12-internal-audit-3.md), [ADR 0034 role-split hardening](../decisions/0034-role-split-hardening.md), [vault function comparison](../research/vault-function-comparison.md), [OnRe comparable](../research/onre-comparable.md), coverage-gate benchmarks (branch `docs/coverage-gate-benchmarks`), [specification](../spec.md), [known limitations](known-limitations.md).
