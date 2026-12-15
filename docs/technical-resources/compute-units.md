# Compute units

This page says what each instruction of the MUTAV reserve program costs in compute units (CU), and which compute limits the off-chain composers ask for. It is for integrators who build transactions and for auditors who check that no instruction can run out of compute.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

The program is built with `opt-level = "z"` (size over speed): the binary was 724,472 bytes instead of 953,256 at `opt-level = 3`, which locks about 1.16 SOL less in ProgramData. In exchange, every instruction costs more CU. That binary size was measured for an earlier commit and was not rechecked.

## Current figures

This table holds the latest figure this page has for each of the 70 instructions, in the order of `lib.rs`. No figure is new: each is copied from the runs kept under [History](#history).

- **When:** measured on 2026-12-10 with `compute_unit_table`, in LiteSVM, at `opt-level = "z"`.
- **What changed since:** the figures were taken before [ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md) and [ADR 0040](../decisions/0040-accept-operator-waits-the-config-delay.md) (PR #202) changed `pay_claim`, `approve_claim`, `propose_operator` and `accept_operator`, and before the audit-fix PR #203. PR [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) (ADR 0041, ADR 0043) then added the valuation of asset slots to `refresh`, both fills and every instruction that reads the coverage figures, and the external slot to the config-change and destination instructions. Those figures were not measured again.
- **Not measured:** `veto_approval` and the six instructions of the external holdings slot.
- **Next:** every figure is measured again at the freeze commit.

A single number is one call on one fixture. A range is the lowest and highest of 12 fresh fixtures. CU figures move with PDA bump searches, which depend on the mint, wallet and request addresses. A real cluster charges the same CU for the same work.

| # | Instruction | CU at `opt-level = "z"` | Notes |
|---:|---|---:|---|
| 1 | `initialize_protocol` | 23,256 |  |
| 2 | `init_reserve` | 189,927 to 203,427 | Worst of 12 fixtures. |
| 3 | `promote_reserve` | 47,565 |  |
| 4 | `create_product` | 34,582 |  |
| 5 | `activate_product` | 23,986 |  |
| 6 | `retire_product` | 24,099 |  |
| 7 | `set_protocol_config` | 18,113 |  |
| 8 | `set_reserve_config` | 48,167 | 93,833 with every field changed. |
| 9 | `propose_operator` | 58,661 | Changed since by PR #202. |
| 10 | `accept_operator` | 53,668 | Changed since by PR #202. |
| 11 | `cancel_pending_operator` | 47,672 |  |
| 12 | `propose_role` | 25,436 |  |
| 13 | `accept_role` | 28,433 to 34,433 |  |
| 14 | `propose_admin` | 25,439 |  |
| 15 | `accept_admin` | 30,372 |  |
| 16 | `cancel_pending` | 22,870 |  |
| 17 | `set_guardians` | 26,227 |  |
| 18 | `revoke_pauser` | 17,199 |  |
| 19 | `propose_destination` | 54,882 | Payments or treasury. Rent collector 50,861. Compliance account 52,611 to 55,611. |
| 20 | `activate_pending_destination` | 57,687 | Payments or treasury. Rent collector 53,386. Compliance account 55,141 to 58,141. |
| 21 | `cancel_pending_destination` | 50,582 | Payments or treasury. Rent collector 49,901. |
| 22 | `set_allowlist_root` | 48,105 |  |
| 23 | `clear_fulfil_halt` | 42,034 |  |
| 24 | `pause` | 21,484 |  |
| 25 | `unpause` | 23,197 |  |
| 26 | `revoke_operator` | 46,352 |  |
| 27 | `approve_claim` | 49,083 | Changed since by PR #202. |
| 28 | `open_agency_book` | 42,136 to 46,636 |  |
| 29 | `register_guarantee` | 74,350 to 80,350 |  |
| 30 | `adjust_cover` | 76,384 to 80,884 |  |
| 31 | `finalize_cover_adjustment` | 74,890 to 74,905 |  |
| 32 | `cancel_cover_adjustment` | 60,066 to 60,081 |  |
| 33 | `record_liability_end` | 55,585 |  |
| 34 | `amend_refs` | 50,817 |  |
| 35 | `close_guarantee` | 62,766 to 62,800 |  |
| 36 | `contribute_fees` | 68,942 |  |
| 37 | `sweep_income` | 64,706 |  |
| 38 | `file_claim` | 74,519 to 86,519 |  |
| 39 | `pay_claim` | 77,806 to 83,806 | Book in step. 88,950 to 93,450 when approved, exhausting the guarantee, with both book totals clamped. Changed since by PR #202. |
| 40 | `settle_payout` | 42,376 |  |
| 41 | `record_late_settlement` | 35,112 |  |
| 42 | `request_deposit` | 64,884 |  |
| 43 | `cancel_deposit` | 63,630 |  |
| 44 | `fulfil_deposits` | 77,089 | 152,318 with 8 whole fills. |
| 45 | `claim_shares` | 63,800 | 54,800 to 68,300 across four runs of the same build: the cost moves with a bump search. |
| 46 | `request_redeem` | 66,260 |  |
| 47 | `cancel_redeem` | 74,266 |  |
| 48 | `fulfil_redeems` | 85,833 | 170,329 with 8 whole fills. |
| 49 | `claim_assets` | 61,184 |  |
| 50 | `advance_queue_head` | 38,948 |  |
| 51 | `refresh` | 54,150 | 54,291 after the redeem fills. |
| 52 | `close_claim_filing` | 62,449 to 62,464 |  |
| 53 | `close_guarantee_account` | 46,206 |  |
| 54 | `withdraw_excess_rent` | 14,995 |  |
| 55 | `veto_approval` | Not measured | Added by PR #202. |
| 56 | `withdraw_filing` | 68,346 |  |
| 57 | `set_agency_exposure_limit` | 44,543 |  |
| 58 | `propose_config_change` | 61,318 |  |
| 59 | `activate_config_change` | 62,343 |  |
| 60 | `cancel_config_change` | 44,899 |  |
| 61 | `skim` | 49,916 |  |
| 62 | `classify_unsolicited` | 59,159 |  |
| 63 | `book_unsolicited` | 67,214 |  |
| 64 | `return_unsolicited` | 52,395 | Source `Unsolicited`. The other sources read 45,343 to 53,865 in the run before, and the last run added 33 to each. |
| 65 | `add_external_slot` | Not measured | Added by PR #211. |
| 66 | `set_external_bounds` | Not measured | Added by PR #211. |
| 67 | `move_to_custody` | Not measured | Added by PR #211. |
| 68 | `return_from_custody` | Not measured | Added by PR #211. |
| 69 | `post_external_value` | Not measured | Added by PR #211. |
| 70 | `mark_down_external` | Not measured | Added by PR #211. |

Bundles and calls through Squads v4, from the same runs:

| Call | CU at `opt-level = "z"` | Measured |
|---|---:|---|
| `refresh` + `set_reserve_config` (every field) + `refresh`, one transaction, signed directly | 205,315 | 2026-12-10 |
| The same bundle through Squads `vault_transaction_execute` | 242,833 | 2026-12-09 |
| `initialize_protocol` through the upgrade multisig | 51,431 | 2026-12-09 |
| `init_reserve` through the protocol admin multisig | 228,136 to 241,636 | 2026-12-09 |
| `init_reserve` + `set_reserve_config(MaxNewCoverPerPeriod)`, the reserve-creation proposal, through Squads | 284,309 to 302,309 | 2026-12-09 |
| `fulfil_deposits`, 8 whole fills, through Squads | 193,216 | 2026-12-09 |
| `fulfil_redeems`, 8 whole fills, through Squads | 214,556 | 2026-12-09 |
| `approve_claim` through Squads, one approval | 77,128 | 2026-12-09 |
| `approve_claim` through Squads, a batch of four | 251,158 | 2026-12-09 |

## The limits that matter

| Limit | Value | Where it applies |
|---|---:|---|
| Default per instruction | 200,000 CU | A transaction without `SetComputeUnitLimit` gets 200,000 CU per top-level instruction (Compute Budget instructions excluded). A Squads `vault_transaction_execute` is one top-level instruction, so the whole proposal runs inside 200,000 CU unless the transaction asks for more. |
| Maximum per transaction | 1,400,000 CU | The most `SetComputeUnitLimit` can request. |

Several calls pass the 200,000 default: `init_reserve` (up to 203,427 CU directly and up to 241,636 through Squads) and the `refresh` + `set_reserve_config` + `refresh` bundle (205,315 CU in the latest run and 228,609 in an earlier one). A fill of 8 requests comes close to it. So every transaction the composers build that can reach the default sets an explicit limit, below.

No instruction comes within 30% of the 1,400,000 maximum. The `compute_unit_table` test fails if one does.

## Limits the composers set

Each limit was set at about 1.5 times the worst case measured when it was chosen, rounded up, except `pay_claim`. The limits were checked against [`scripts/devnet/lib/compute.ts`](../../scripts/devnet/lib/compute.ts) and [`app/lib/server/compose.ts`](../../app/lib/server/compose.ts) at `4014cfb`. The "Latest worst case" column is the figure from the tables above, and the last column is the limit divided by it.

| Transaction | Constant | Latest worst case | `SetComputeUnitLimit` | Ratio |
|---|---|---:|---:|---:|
| Squads `vault_transaction_execute`, any proposal except the three below | `SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT` (app and scripts) | 241,636 (`init_reserve` alone) | 320,000 | 1.32 |
| Squads execute of the reserve-creation proposal: `init_reserve` + `set_reserve_config(MaxNewCoverPerPeriod)` | `SQUADS_INIT_RESERVE_COMPUTE_UNIT_LIMIT` (scripts) | 302,309 | 455,000 | 1.51 |
| Squads execute of the `refresh` + `set_reserve_config` + `refresh` bundle | `SQUADS_CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT` (app and scripts) | 242,833 | 405,000 | 1.67 |
| Squads execute of a batch of four `approve_claim` | `SQUADS_APPROVE_BATCH_COMPUTE_UNIT_LIMIT` (scripts) | 251,158 | 380,000 | 1.51 |
| `refresh` + `set_reserve_config` (every field) + `refresh`, signed directly | `CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT` (scripts); `COMPUTE_UNIT_LIMITS.set_reserve_config` (app) | 205,315 | 345,000 | 1.68 |
| `init_reserve`, signed directly | `INIT_RESERVE_COMPUTE_UNIT_LIMIT` (scripts) | 203,427 | 285,000 | 1.40 |
| `fulfil_deposits`, 8 requests, signed directly | `COMPUTE_UNIT_LIMITS.fulfil_deposits` (app) | 152,318 | 225,000 | 1.48 |
| `fulfil_redeems`, 8 requests, signed directly | `COMPUTE_UNIT_LIMITS.fulfil_redeems` (app) | 170,329 | 250,000 | 1.47 |
| `refresh` | `COMPUTE_UNIT_LIMITS.refresh` (app) | 54,291 | 75,000 | 1.38 |
| `pay_claim` | `PAY_CLAIM_COMPUTE_UNIT_LIMIT` (scripts); `COMPUTE_UNIT_LIMITS.pay_claim` (app) | 93,450 | 170,000 | 1.82 |

`pay_claim` gets more headroom than the others on purpose: running out of compute must never act as a refusal of a claim payment. Its highest figure in any run on this page is 99,329 CU, which the limit covers 1.71 times. The protocol-admin transactions signed directly (the config bundle, `init_reserve` and the two fills) are used on localnet, in dry runs and in the fork tests.

The code comments beside some of these constants quote figures from earlier runs. The limits themselves match the code.

**Durable-nonce scan.** Every instruction signed by the protocol admin loads every top-level instruction from the instructions sysvar to refuse `AdvanceNonceAccount`: about 1,300 to 1,500 CU for the scan plus about 400 CU for the extra account, so about 2,000 CU per instruction, inside every margin above.

**Where the limit goes.** A Compute Budget instruction must be top-level: it does nothing inside a vault transaction. So the Squads limit goes on the transaction that sends `vault_transaction_execute`, not into the proposal. The deploy scripts write each proposal as a payload that names `executeComputeUnitLimit`, and whoever executes it puts `SetComputeUnitLimit(executeComputeUnitLimit)` first in the execute transaction.

## History

The runs below are kept as they were written, newest first. Later runs supersede earlier ones where they differ. Their text uses the working names of the time ("pilot list", "layout pass", branch names and commit ids).

### After the audit #5 delta re-review fixes (2026-12-10)

`compute_unit_table`, one run before and one after `a55a89b` (the compliance account must be a System-owned wallet with no `OperatorKey` marker; `return_unsolicited` refuses the vault authority as the compliance account). Kind 4 now derives the marker address (`find_program_address`), so its cost moves with the bump search of the new key; the table now measures it.

| Call | Before | After |
|---|---:|---:|
| `propose_destination` (compliance) | 50,860 | 52,611–55,611 |
| `activate_pending_destination` (compliance) | 53,390 | 55,141–58,141 |
| `propose_destination` (rent collector) | 50,858 | 50,861 |
| `return_unsolicited` (pilot list) | 52,362 | 52,395 |
| `return_unsolicited`, each source | | +33 |

The `/admin` token return now prepends an Associated Token Account `CreateIdempotent` for the compliance account's ATA (`81374df`), an estimated 20,000–35,000 CU more in the same Squads execute (not measured in LiteSVM), well inside `SQUADS_EXECUTE_COMPUTE_UNIT_LIMIT` (320,000).

### After the audit #5 program batch (2026-12-10)

`compute_unit_table` at `opt-level = "z"` on `feat/layout-pass` after `8d7ecaf..9bdc985` (L-P1-1, L-P1-2, AV-P2-3, NEW-P2-2, R5P-7, R5T-2 B, AV-P2-2, F-P2-1), one run. These figures supersede the "Every instruction" and "Worst cases" tables below where they differ; the composer limits above still hold: `init_reserve` 285,000 (1.40 times 203,427), the fills 225,000 and 250,000 (1.48 and 1.47), the config bundle 345,000 (1.68), `pay_claim` 170,000 (1.82 times 93,450).

**`claim_shares` (+9k between `82b9037` and `ee7f18c`).** Not a code cost: F-P2-1 adds one `checked_sub` on an account already loaded writable. `claim_shares` creates the owner's share token account idempotently through the Associated Token program, which searches the bump of an address derived from the fixture's random investor key, about 1,500 CU per extra iteration. Four runs of the same build gave 54,800, 59,300, 63,800 and 68,300 (steps of 4,500, three bump iterations), so the single-fixture "Every instruction" row moves by several thousand CU from run to run; the 58,339 below was one such draw.

#### Every instruction (pilot list, one fixture)

| Instruction | opt-level z |
|---|---:|
| `accept_admin` | 30,372 |
| `accept_operator` | 53,668 |
| `activate_config_change` | 62,343 |
| `activate_pending_destination` | 57,687 |
| `advance_queue_head` | 38,948 |
| `amend_refs` | 50,817 |
| `approve_claim` | 49,083 |
| `book_unsolicited` | 67,214 |
| `cancel_config_change` | 44,899 |
| `cancel_deposit` | 63,630 |
| `cancel_pending` | 22,870 |
| `cancel_pending_destination` | 50,582 |
| `cancel_redeem` | 74,266 |
| `claim_assets` | 61,184 |
| `claim_shares` | 63,800 |
| `classify_unsolicited` | 59,159 |
| `close_guarantee` | 62,800 |
| `contribute_fees` | 68,942 |
| `file_claim` | 76,019 |
| `fulfil_deposits` | 77,089 |
| `fulfil_redeems` | 85,833 |
| `pause` | 21,484 |
| `pay_claim` | 77,809 |
| `propose_admin` | 25,439 |
| `propose_config_change` | 61,318 |
| `propose_destination` | 54,882 |
| `propose_operator` | 58,661 |
| `propose_role` | 25,436 |
| `record_late_settlement` | 35,112 |
| `record_liability_end` | 55,369 |
| `refresh` | 54,150 |
| `register_guarantee` | 73,859 |
| `request_deposit` | 64,884 |
| `request_redeem` | 66,260 |
| `return_unsolicited` | 52,362 |
| `revoke_operator` | 46,352 |
| `revoke_pauser` | 17,199 |
| `set_agency_exposure_limit` | 44,543 |
| `set_allowlist_root` | 48,105 |
| `set_guardians` | 26,227 |
| `set_protocol_config` | 18,113 |
| `set_reserve_config` | 48,167 |
| `settle_payout` | 42,376 |
| `skim` | 49,916 |
| `sweep_income` | 64,706 |
| `unpause` | 23,197 |
| `withdraw_filing` | 68,346 |

#### Layout lifecycle (worst of 12 fresh fixtures)

| Instruction | opt-level z |
|---|---:|
| activate_pending_destination (rent collector) | 53,386 |
| `activate_product` | 23,986 |
| `adjust_cover` | 76,384–80,884 |
| `amend_refs` | 50,817 |
| `approve_claim` | 49,083 |
| `cancel_cover_adjustment` | 60,066–60,081 |
| cancel_pending_destination (rent collector) | 49,901 |
| `close_claim_filing` | 62,449–62,464 |
| `close_guarantee` | 62,766–62,781 |
| `close_guarantee_account` | 46,206 |
| `create_product` | 34,582 |
| `file_claim` | 74,519–86,519 |
| `finalize_cover_adjustment` | 74,890–74,905 |
| `open_agency_book` | 42,136–45,136 |
| `pay_claim` | 78,340–90,340 |
| propose_destination (rent collector) | 50,858 |
| `record_liability_end` | 55,585 |
| `register_guarantee` | 74,350–80,350 |
| `retire_product` | 24,099 |
| `settle_payout` | 42,376 |
| `withdraw_excess_rent` | 14,995 |
| `accept_role` | 28,433–34,433 |
| `cancel_pending_operator` | 47,672 |
| `clear_fulfil_halt` | 42,034 |
| `promote_reserve` | 47,565 |
| return_unsolicited, burn surplus shares | 53,277 |
| return_unsolicited, foreign | 50,907–50,977 |
| return_unsolicited, lamports (program account) | 45,343 |
| return_unsolicited, lamports (vault authority) | 47,370 |
| return_unsolicited, surplus shares | 53,865 |

#### Worst cases (12 fresh fixtures each)

| Call | opt-level z |
|---|---:|
| `initialize_protocol` | 23,256 |
| `init_reserve` | 189,927–203,427 |
| `open_agency_book` | 42,136–46,636 |
| fulfil_deposits, 8 whole fills | 152,318 |
| fulfil_redeems, 8 whole fills | 170,329 |
| refresh (after the redeem fills) | 54,291 |
| set_reserve_config, every field changed | 93,833 |
| refresh + set_reserve_config (every field) + refresh, one transaction | 205,315 |
| file_claim (creates the filing) | 74,519–79,019 |
| approve_claim, above max_claim_per_call | 49,083 |
| pay_claim, approved, exhausting, both book totals clamped | 88,950–93,450 |
| pay_claim, book in step | 77,806–83,806 |
| pay_claim, both book totals clamped | 88,962–91,962 |
| one sequenced event (self-CPI + event_hash fold), from the two pay_claim rows | 2,578–7,078 |

### ADR 0038 figures (2026-12-08, layout pass step 2.12)

Measured at `opt-level = "z"` after ADR 0038 (locked minimum shares, NAV-guard baseline, seeds on every `reserve_config`, new-cover ring, exposure limit, `withdraw_filing`, pending config changes). Worst of 12 fresh fixtures where a range is given.

| Call | opt-level z |
|---|---:|
| `init_reserve` (creates and funds `locked_shares`: a system create, `initialize_account3`, `mint_to`, `transfer_checked`) | 180,617–189,617 |
| `register_guarantee` (new-cover ring, exposure check) | 73,037–77,537 |
| `finalize_cover_adjustment` | 73,577–73,592 |
| `file_claim` (open-provisions cap) | 73,206–79,206 |
| `pay_claim`, approved, exhausting, both book totals clamped | 87,317–91,817 |
| `pay_claim`, both book totals clamped | 87,329–99,329 |
| `fulfil_deposits`, 8 whole fills (re-anchors the guard) | 150,070 |
| `fulfil_redeems`, 8 whole fills (re-anchors the guard) | 168,071 |
| `refresh` | 53,172–53,313 |
| `set_reserve_config`, every field written (directional ones tightened) | 91,734 |
| `refresh` + `set_reserve_config` (every field) + `refresh`, one transaction | 201,260 |
| `withdraw_filing` | 67,033 |
| `set_agency_exposure_limit` | 43,565 |
| `propose_config_change` (one param, creates the 622-byte account) | 60,042 |
| `activate_config_change` (protocol target, one param) | 56,052 |
| `cancel_config_change` | 43,663 |

Seeds on `reserve_config` (ADR 0038 d9) add one `create_program_address` (about 1,500 CU) to the 13 contexts that lacked them. The composer limits above still hold: `init_reserve` 285,000 (1.5 times), `pay_claim` 165,000 (1.66 times), the fills 225,000 and 250,000, the config bundle 345,000.

### Through Squads after ADR 0038 (2026-12-09)

`squads_execute_overhead`, 6 fresh fixtures each, the whole execute transaction. Squads v4 binary dumped from mainnet on 2026-12-09 (SHA-256 `dec8d3e0…`, the same as the 2026-10-11 dump below); the harness fixture `97fb2a5c…` used before gave identical figures.

| Call | opt-level z |
|---|---:|
| `initialize_protocol`, through the upgrade multisig | 51,431 |
| `init_reserve`, through the protocol admin multisig | 228,136–241,636 |
| `init_reserve` + `set_reserve_config(MaxNewCoverPerPeriod)`, the reserve-init proposal | 284,309–302,309 |
| `fulfil_deposits`, 8 whole fills | 193,216 |
| `fulfil_redeems`, 8 whole fills | 214,556 |
| `refresh` + `set_reserve_config` (every field, tightened) + `refresh` | 242,833 |
| `approve_claim` | 77,128 |

The reserve-init proposal reached 0.94 of the generic 320,000 execute limit, so it now carries its own `executeComputeUnitLimit` of 455,000 (1.5 times); the test fails if it passes 0.85 of that. The same run, direct: `init_reserve` 180,617–207,617 and `pay_claim` (approved, exhausting, both totals clamped) 87,317–97,817, so the 285,000 and 165,000 composer limits are now 1.37 and 1.69 times.

### `approve_claim` batches (2026-12-09)

The daily batch (`scripts/devnet/approve-claims.ts`, and "Approve the day's claims" on `/admin`) packs several `approve_claim` into one Squads proposal. `approve_claim_batch_capacity` (ignored, needs `SQUADS_V4_SO`) measures it, each claim on its own guarantee (two accounts of its own per approval, the worst case). Legacy transactions, no memo, no lookup table:

| Approvals | Create tx (`vault_transaction_create` + `proposal_create`) | Execute tx | Execute CU |
|---:|---:|---:|---:|
| 1 | 720 B | 614 B | 77,128 |
| 2 | 867 B | 680 B | 134,794 |
| 3 | 1,014 B | 746 B | 192,804 |
| 4 | 1,161 B | 812 B | 251,158 |
| 5 | 1,308 B | 878 B | 310,090 |
| 8 | 1,749 B | 1,076 B | 488,251 |

What binds: the member's create transaction carries the whole vault message (147 B per approval) and passes the 1,232-byte packet at five. The execute transaction would fit eight, and Squads v4 fails at nine with an access violation in its default 32 KiB heap. Compute is not the limit (about 58,000 CU per approval). So `MAX_APPROVALS_PER_PROPOSAL` is 4, with an execute limit of 380,000 in the scripts' payloads (1.5 times); the app's generic 320,000 also covers it (0.78). More per proposal needs a Squads transaction buffer (to lift the create limit) or an address lookup table in the vault message, which `verify-proposal` refuses today.

### Layout pass figures (2026-12-08)

Measured at `opt-level = "z"` on `feat/layout-pass` (layout pass step 4.2), after the per-reserve event sequence and hash (ADR 0036 decision 14) and the durable-nonce check (ADR 0034). The `opt-level = 3` column of the earlier tables was not re-measured. Budget: no single instruction above 60% of the 200,000 default (120,000 CU); `compute_unit_table` fails if a typical call or a lifecycle call passes it, and allows only the worst cases listed below.

The rows dated 2026-12-09 were measured after ADR 0038 (`amend_refs` in `Fixture::layout_steps`; `promote_reserve`, `accept_role`, `cancel_pending_operator` and `clear_fulfil_halt` in `other_admin_calls`); the ADR 0038 instructions are in the table above.

**Above the 120,000 budget** (all composed with an explicit `SetComputeUnitLimit` or sent through Squads): `init_reserve` (up to 170,711), `fulfil_deposits` and `fulfil_redeems` with 8 fills (141,014 and 158,595), `set_reserve_config` with every field changed (132,812), and `refresh` + `set_reserve_config` (every field) + `refresh` in one transaction (228,609, above the 200,000 default: the 275,000 composer limit still covers it, at 1.2 times instead of 1.5).

`pay_claim`'s worst case is now 97,817 CU (approved, exhausting, both book totals clamped): the composers' limit was raised from 120,000 to 165,000 in stage 4 and to 170,000 on 2026-12-09 (founder decision, 2026-12-09), keeping about 1.7× headroom.

#### Worst cases (12 fresh fixtures each, min to max)

| Call | opt-level z |
|---|---:|
| `initialize_protocol` | 22,097 |
| `init_reserve` (classic SPL Token reserve mint) | 157,211–170,711 |
| `open_agency_book` | 35,108–39,608 |
| `fulfil_deposits`, 8 whole fills | 141,014 |
| `fulfil_redeems`, 8 whole fills | 158,595 |
| `refresh`, after the redeem fills | 46,938 |
| `set_reserve_config`, every field changed | 132,812 |
| `refresh` + `set_reserve_config` (every field) + `refresh`, one transaction | 228,609 |
| `file_claim` (creates the filing) | 66,336–81,336 |
| `approve_claim`, above `max_claim_per_call` | 43,330 |
| `pay_claim`, approved, exhausting, both book totals clamped | 81,657–96,657 |
| `pay_claim`, book in step | 71,313–74,383 |
| `pay_claim`, both book totals clamped (two `AgencyBookDrift` more) | 81,669–92,239 |
| One sequenced event: `emit_cpi!` self-CPI plus the `event_hash` fold (half the difference of the two rows above) | about 4,400 (4,428–10,428; the spread is bump searches across fixtures) |

#### Every instruction

The pilot instruction list on one fixture (typical calls, the larger figure where a name runs twice), then the layout lifecycle (`Fixture::layout_steps`: products, a second book, cover adjustment, liability end, the rent-collector destination, reclaim), worst of 12 fresh fixtures. Destinations of kinds 1–2 (payments, treasury) are in the pilot list; kind 3 (rent collector) in the lifecycle.

| Instruction | opt-level z |
|---|---:|
| `accept_role` (pauser) | 32,073 (2026-12-09) |
| `accept_admin` | 26,304 |
| `accept_operator` | 47,025 |
| `activate_pending_destination` (payments / treasury) | 50,735 |
| `activate_pending_destination` (rent collector) | 46,439 |
| `activate_product` | 22,720 |
| `adjust_cover` | 68,351–74,351 |
| `amend_refs` | 49,882 (2026-12-09) |
| `advance_queue_head` | 33,643 |
| `approve_claim` | 43,330 |
| `cancel_cover_adjustment` | 52,067–52,137 |
| `cancel_deposit` | 62,228 |
| `cancel_pending` | 21,330 |
| `cancel_pending_destination` (payments / treasury) | 44,034 |
| `cancel_pending_destination` (rent collector) | 43,353 |
| `cancel_pending_operator` | 46,534 (2026-12-09) |
| `cancel_redeem` | 68,336 |
| `claim_assets` | 60,189 |
| `claim_shares` | 58,339 |
| `clear_fulfil_halt` | 41,056 (2026-12-09) |
| `close_claim_filing` | 54,411–54,426 |
| `close_guarantee` | 54,629–54,667 |
| `close_guarantee_account` | 38,725 |
| `contribute_fees` | 60,568 |
| `create_product` | 33,208 |
| `file_claim` | 66,336–70,836 |
| `finalize_cover_adjustment` | 65,088–65,158 |
| `fulfil_deposits`, 2 slots (1 cancelled) | 70,168 |
| `fulfil_redeems`, 2 slots (1 cancelled) | 78,423 |
| `init_reserve` | 157,211–170,711 (worst cases above) |
| `initialize_protocol` | 22,097 |
| `open_agency_book` | 35,108–42,608 |
| `pause` | 19,944 |
| `pay_claim` | 71,316–76,217 |
| `promote_reserve` | 46,426 (2026-12-09) |
| `propose_admin` | 21,772 |
| `propose_destination` (payments / treasury) | 48,329 |
| `propose_destination` (rent collector) | 44,310 |
| `propose_operator` | 41,925 |
| `propose_role` | 21,724 |
| `record_late_settlement` | 25,899 |
| `record_liability_end` | 47,774–47,778 |
| `refresh` | 46,685 |
| `register_guarantee` | 64,847–69,347 |
| `request_deposit` | 58,964 |
| `request_redeem` | 60,316 |
| `retire_product` | 22,848 |
| `revoke_operator` | 40,109 |
| `revoke_pauser` | 21,217 |
| `set_allowlist_root` | 41,862 |
| `set_guardians` | 22,324 |
| `set_protocol_config` | 16,875 |
| `set_reserve_config`, 1 field | 42,230 |
| `settle_payout` | 35,400 |
| `sweep_income` | 50,767 |
| `unpause` | 21,657 |
| `withdraw_excess_rent` | 14,119 |

ADR 0024 (layout pass 2.13), measured in one later run of `compute_unit_table`, in which `sweep_income` read 60,497 (compare like with like):

| Instruction | CU |
|---|---|
| `skim` (`claims`) | 49,696 |
| `classify_unsolicited` | 57,061 |
| `book_unsolicited` (creates the receipt) | 65,558 |
| `return_unsolicited`, `Unsolicited` | 51,302 |
| `return_unsolicited`, surplus shares / burn | 52,805 / 52,582 |
| `return_unsolicited`, `Foreign` | 49,850 |
| `return_unsolicited`, `Lamports` (program account / vault authority) | 44,758 / 46,784 |

Instructions that write `VaultState` now pay for the event sequence and the `event_hash` fold on every event they emit, and the protocol-admin instructions read the instructions sysvar to refuse durable-nonce transactions: that is most of the growth over the pilot figures below.

### The v1 devnet program (before PR #187)

These tables describe the v1 devnet program, not the current program ([Status](../status.md#names)). They are kept for the `opt-level = 3` comparison and the Squads overhead.

#### Worst cases (pilot)

Fresh fixtures for each sample: 12 per row for direct calls, 6 for calls through Squads. Ranges are min to max.

| Call | opt-level 3 | opt-level z | Max change |
|---|---:|---:|---:|
| `initialize` (classic SPL Token reserve mint) | 96,608–125,108 | 145,946–172,946 | +38% |
| `fulfil_deposits`, 8 whole fills | 77,210–99,731 | 127,402–148,402 | +49% |
| `fulfil_redeems`, 8 whole fills | 89,345–111,845 | 146,919–163,349 | +46% |
| `refresh`, after the redeem fills | 23,649–37,149 | 37,753–49,753 | +34% |
| `set_config`, every field changed | 41,173 | 80,498–80,568 | +96% |
| `refresh` + `set_config` (every field) + `refresh`, one transaction | 84,142–99,142 | 151,665–181,665 | +83% |
| `approve_claim`, above `max_claim_per_call` | 13,729 | 24,140 | +76% |
| `pay_claim`, approved above `max_claim_per_call` | 32,124–35,124 | 51,709–60,779 | +73% |

"Every field" is every settable `set_config` field changed at once, except `feature_flags`, which has no supported bit and is listed at its current value.

#### Through Squads v4 `vault_transaction_execute`

The whole execute transaction, with the vault as the inner instructions' signer: the upgrade authority and payer for `initialize`, `VaultConfig.admin` for the rest. Squads adds about 25,000 to 60,000 CU on top of the inner instructions, growing with the number of accounts.

| Call | opt-level 3 | opt-level z | Max change |
|---|---:|---:|---:|
| `initialize`, through the upgrade multisig | 145,546–162,046 | 192,469–210,469 | +30% |
| `fulfil_deposits`, 8 whole fills | 121,049–134,549 | 172,741–178,741 | +33% |
| `fulfil_redeems`, 8 whole fills | 138,048–154,548 | 189,552–197,052 | +28% |
| `refresh` + `set_config` (every field) + `refresh` | 130,025–148,025 | 191,548–203,548 | +38% |
| `approve_claim` | 37,783 | 48,194 | +28% |

#### Every instruction (pilot)

One call of each instruction, in the order the pilot instruction list runs them on one fixture (the larger figure where a name runs twice). These are typical calls, not worst cases.

| Instruction | opt-level 3 | opt-level z | Change |
|---|---:|---:|---:|
| `accept_admin` | 14,027 | 26,191 | +87% |
| `accept_role` | 15,466 | 28,300 | +83% |
| `advance_queue_head` | 15,301 | 30,207 | +97% |
| `approve_claim` | 13,729 | 24,140 | +76% |
| `cancel_deposit` | 43,872 | 60,134 | +37% |
| `cancel_pending` | 11,764 | 21,550 | +83% |
| `cancel_redeem` | 39,357 | 52,760 | +34% |
| `claim_assets` | 44,933 | 59,855 | +33% |
| `claim_shares` | 30,233 | 37,266 | +23% |
| `close_guarantee` | 17,800 | 31,300 | +76% |
| `contribute_fees` | 32,382 | 51,403 | +59% |
| `file_claim` | 23,178 | 41,078 | +77% |
| `fulfil_deposits`, 2 slots (1 cancelled) | 36,336 | 57,203 | +57% |
| `fulfil_redeems`, 2 slots (1 cancelled) | 43,757 | 66,549 | +52% |
| `pause` | 11,728 | 21,761 | +86% |
| `pay_claim` | 33,621 | 51,707 | +54% |
| `propose_admin` | 12,094 | 22,198 | +84% |
| `propose_role` | 12,109 | 22,151 | +83% |
| `refresh` | 24,856 | 37,462 | +51% |
| `register_guarantee` | 24,188 | 39,906 | +65% |
| `request_deposit` | 28,413 | 49,707 | +75% |
| `request_redeem` | 31,074 | 51,221 | +65% |
| `revoke_operator` | 11,739 | 21,835 | +86% |
| `revoke_pauser` | 11,736 | 21,515 | +83% |
| `set_allowlist_root` | 11,761 | 21,684 | +84% |
| `set_config`, 2 fields | 20,975 | 35,609 | +70% |
| `set_guardians` | 12,397 | 23,168 | +87% |
| `set_payments_account` | 15,193 | 25,991 | +71% |
| `set_treasury_account` | 15,192 | 26,032 | +71% |
| `settle_payout` | 12,212 | 22,706 | +86% |
| `sweep_income` | 40,770 | 61,001 | +50% |
| `unpause` | 11,718 | 21,742 | +86% |

The simplest instructions roughly double, because Anchor's account checks and the `emit_cpi!` event self-CPI cost a fixed amount per instruction and are slower at `opt-level = "z"`. Token CPIs run in the token programs, whose cost does not change, so instructions with transfers grow less.

## Reproduce

```text
anchor build --ignore-keys
RUST_TEST_THREADS=4 cargo test -p mutav-tests --test compute -- --nocapture
```

`compute_unit_table` prints the "Worst cases" and "Every instruction" tables. For the Squads table, the test needs the Squads v4 program binary, which the repo does not vendor:

```text
solana program dump -u m SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf /tmp/squads_v4.so
SQUADS_V4_SO=/tmp/squads_v4.so cargo test -p mutav-tests --test compute -- --ignored --nocapture
```

For the `opt-level = 3` column, remove `opt-level = "z"` from `[profile.release]` in the root `Cargo.toml`, rebuild and run the same commands. Figures in this page come from Squads v4 as deployed on mainnet on 2026-10-11 (binary SHA-256 `dec8d3e0…a01d34c`).

## Related pages

- [Deployment and operations](deployment-and-operations.md)
- [Program reference](program-reference.md)
- [Configuration and reference](configuration-and-reference.md)

## Sources

- Root [`Cargo.toml`](../../Cargo.toml), `[profile.release]`
- [`tests/tests/compute.rs`](../../tests/tests/compute.rs)
- [`scripts/devnet/lib/compute.ts`](../../scripts/devnet/lib/compute.ts)
- [`app/lib/server/compose.ts`](../../app/lib/server/compose.ts) and [`app/lib/server/squads.ts`](../../app/lib/server/squads.ts)
