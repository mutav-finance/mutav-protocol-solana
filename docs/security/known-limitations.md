# Known limitations

The devnet release leaves some designed features for later. None of the items below is a feature of this release. Where the layout needs room for a later feature, the room is already carved or reserved, so no account migration is needed.

## Timing labels

| Label | Meaning |
|---|---|
| First upgrade | The first program upgrade after the hackathon. |
| Before outside capital | Built before any capital provider other than MUTAV can deposit. |
| Before mainnet | Decided and built before the mainnet `initialize`. |
| Later | Planned, no milestone fixed. |

## Deferred features

| Item | v1 behaviour | Plan | Timing |
|---|---|---|---|
| **Partial fills at the queue head** ([ADR 0010](../decisions/0010-partial-fills-at-queue-head.md)) | Whole fills only. A head request larger than the fill budget waits until free capital grows. Demo request sizes stay below free capital, and the operator and admin consoles show what a stuck head needs against what is available. | Head-only partial fills at the NAV of each fill. The partial-fill request fields were removed from v1 ([ADR 0026](../decisions/0026-program-simplification-for-the-freeze.md)); the padding test keeps room to carve them back without a migration. Any rounding or fee is computed once per request, not once per fill. | First upgrade |
| **Exit fallback** ([ADR 0025](../decisions/0025-exit-fallback-cooldown-exit.md)) | The field (`max_queue_wait_secs`) is carved with value 0, which means off. | Once the head redemption has waited longer than `max_queue_wait_secs` from its own request time, anyone can fill it under the admin's rules: free capital, FIFO, the program's NAV-move guard (no caller `nav_bounds`), claim-notice gate, pause. The upgrade time lock stays at least the maximum wait. | Before outside capital, together with the claim-notice gate |
| **Claim-notice gate** (`ClaimNotice`) | Not in v1: the `pending_notices` counter and its checks were removed ([ADR 0026](../decisions/0026-program-simplification-for-the-freeze.md)). Runbook: file the claim before any fill. | The operator flags a known missed rent before it is filed, and both queues refuse fills while a notice is open, so nobody enters or leaves at a NAV that misses a known loss. | Before outside capital, together with the exit fallback |
| **Claim amendment and withdrawal** (Wave 2, [ADR 0021](../decisions/0021-claims-approval-amendment-exact-payment.md)) | `pay_claim` pays exactly the provision; above `max_claim_per_call` only with the admin's `approve_claim` of that exact amount, which is in the program. A filing cannot be amended, withdrawn or re-filed, so an approval is never reset; status `WITHDRAWN` is reserved and refused. | `amend_claim` (an amendment to 0 withdraws), `refile_claim`. | First upgrade |
| **Guarantee reinstatement** ([ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md)) | A close is final. `caps.max_reinstate_age` is carved and 0. | `reinstate_guarantee` (operator) within `max_reinstate_age`. | First upgrade |
| **Unsolicited money and the booked backstop** ([ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md)) | The `unsolicited` account exists and stays empty. Money sent outside a booking path changes nothing. Income kinds `UNSOLICITED` and `BACKSTOP` are reserved. Money sent to the income inbox is the exception: `sweep_income` can book it (see below). **Interim backstop:** MUTAV recapitalizes an underwater reserve through `contribute_fees` with a fresh `invoice_ref_hash`. On-chain that is an ordinary guarantee fee: `fee_take_bps` of it goes to the treasury, it is counted in `fees_in_total` and `fee_take_total`, and its `IncomeReceipt` has kind `FEE`. So a backstop sent this way today is taxed and mislabelled; only mutav-app's record says it was a backstop. The operator sends `needed / (1 − fee_take_bps / 10_000)`, rounded up (spec §6). | `skim`, `classify_unsolicited`, `book_unsolicited(kind)`, `return_unsolicited(source, ...)` and the burn of surplus escrowed shares. The backstop is booked with `book_unsolicited(kind = BACKSTOP)`: no take, its own kind, not in `fees_in_total`. Not built yet. | Later |
| **Transfer-restricted shares** | Devnet shares are classic SPL tokens and transfer freely. The share mint's freeze authority is the vault authority PDA and is unused. | Shares restricted at the token level. The mechanism is chosen with the mainnet design and must fit the open-exit rule. | Before mainnet |
| **Adapters and a second reserve asset** ([ADR 0018](../decisions/0018-brs-only-pilot-reserve.md), [ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md), Proposed) | BRS only. The settlement floor is 100%. `adapter_count` and `adapter_bitmap` are 0, and no adapter instruction is in the binary. | A program upgrade adds one `AdapterState` account per adapter, a BRS liquidity floor enforced in `allocate` and `fulfil_redeems`, admin-executed two-phase moves, a bounded TESOURO price that MUTAV reads itself, post-CPI reload and delta checks, and the emergency path for guardians, the pauser and the admin. The TESOURO cap stays 0 until the open items with Etherfuse are closed. | Later |
| **Phase-2 instant exit** ([ADR 0011](../decisions/0011-phase2-instant-exit-and-upgrade-readiness.md)) | Designed, not in v1. Its parameters and the buffer earmark were removed ([ADR 0026](../decisions/0026-program-simplification-for-the-freeze.md)); the padding test keeps room for them. `feature_flags` stays fail-closed (`SUPPORTED_FEATURES = 0`), so it cannot be switched on. | A time-locked upgrade that carves the parameters back, then a separate time-locked config change after an observation period. | Later |
| **Fiança lifecycle states** ([ADR 0012](../decisions/0012-fianca-aligned-guarantee-lifecycle.md), generalised by ADR 0036) | Built in the layout pass: `ENDING`, `ENDED`, `EXHAUSTED`, the product's claims tail, claim categories and the `settlement_hash`. There is no `ACTIVE → RELEASED`: a lease end is recorded first, then the guarantee is released after the tail. | Settlement attestation becomes required once the operator and the protocol admin are separate companies. | Later |

## Accepted constraints of this release

| Item | Detail |
|---|---|
| Claim payments with the operator key are final | Bounded by the per-call cap and the cap per rolling 31-day window (R$15k and R$20k on devnet and the pilot, [ADR 0028](../decisions/0028-pilot-parameters.md)). A fake registration is reversible with `close_guarantee(VOID)`. A fake close or a fake filing is not reversible until the first upgrade adds `reinstate_guarantee` and `amend_claim`. A fake filing's provision lowers NAV, so enough of them push the reserve under required coverage, which stops redemption and deposit fills and new guarantees, and they use up cover that real claims need. Revoking the operator stops further damage but undoes none of it. Tracked in #106. See [Incident response](incident-response.md#operator-compromise). |
| Issuer freeze authority on a single key | The BRS issuer can freeze any BRS account. Acceptable for devnet; raised with the issuer before mainnet. |
| No on-chain per-agency concentration limit | The per-agency cap was removed. The layout pass adds a per-agency `AgencyBook` for verification only (ADR 0036): it limits nothing. A future concentration limit would be a new account or a carve. |
| Claims above the per-call cap wait for an approval | A payment above `max_claim_per_call` needs the admin's `approve_claim`, which waits for the admin time lock. MUTAV may pay such claims bank-first meanwhile, and the reserve reimburses the payments account once the approval exists. |
| No take on issuer income | v1 has no income-take field ([ADR 0026](../decisions/0026-program-simplification-for-the-freeze.md)). A take returns as a carve once it is decided ([open questions](../meta/open-questions.md#open-questions), spec §12 Q47). |
| Small balances can wait | A redemption below `min_request` is accepted only as an exit of the balance worth at least `max(1, min_request / 10)` (R$100 at the R$1,000 minimum). A smaller balance waits; it stays transferable and valued at NAV. A head worth 0 BRS at fill time is never filled; the owner cancels it, or the admin parks it and the owner collects later ([ADR 0029](../decisions/0029-claims-and-capital-rules-in-the-program.md), [ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)). |
| Concurrent requests race on the sequence number | Request accounts use global sequence seeds. A client retries with the next sequence when the account is already in use. |
| Issuer income is booked on the operator's word | `sweep_income` books the `amount` the operator asserts from Nora's statement, bounded only by the inbox balance. The program cannot tell Nora's revenue share from any other BRS in the inbox, so anything sent there, unsolicited money included, can be booked as issuer income and raise NAV. Planned fix: [ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md)'s `classify_unsolicited` moves inbox money that no statement covers to `unsolicited`, and `skim` does the same for the other accounts; both are in the deferred row above. |
| Devnet runs a `short-delays` build | The devnet (and localnet) binary is built with the `short-delays` cargo feature: a loosening config change waits 60 s instead of at least 24 h (ADR 0038 d7). That is the only difference from the mainnet binary, which never enables it. The verified build hashes tell the two apart, and `config_delay_secs` reads 60 on devnet. See [Deployment and operations](../technical-resources/deployment-and-operations.md#the-short-delays-build-localnet-and-devnet-only). |
| Payout deadlines are off-chain | The program has no payout deadline. Deadlines live in the MUTAV platform. The program's promise is that, within the caps, `pay_claim` is never refused. |
| Unaudited | See [Reviews and audits](reviews-and-audits.md). |


## Accepted deviations of the layout pass

The layout pass (ADRs 0033–0036, Proposed; plan `layout-pass-plan.md`) departs from its plan or from the ADR text in these places. Each was reviewed and kept; the [specification](../spec.md) describes the behaviour as built.

| Item | Behaviour | Why it is kept |
|---|---|---|
| Anchor init-order errors | Anchor runs an account's `init` before the context's constraints. A second `adjust_cover` while one is pending, or a second `open_agency_book`, fails with the System program's "already in use", not `AdjustmentPending`; a missing book or guarantee fails with `AccountNotInitialized`. | The transaction reverts and no rent is lost. Manual init would fail earlier but in more hand-written code. The operator runtime maps "already in use" to "already proposed". |
| `AgencySeqMismatch` checked after the guarantee's `init` (audit #4 NEW-1) | `register_guarantee` with a wrong `agency_seq` creates the guarantee account inside the transaction, then fails the seq constraint. | The whole transaction reverts; the check still refuses every replayed, skipped or out-of-range seq. |
| `Protocol*` events | Events of `ProtocolConfig` (`ProtocolConfigUpdated`, `ProtocolRoleProposed`, `ProtocolRoleAccepted`, `ProtocolHandoverCancelled`, `ProtocolDestination*`) carry `protocol` and `config_seq`, not `reserve` and `event_seq`; the protocol log is numbered but not hashed. | A protocol change belongs to no reserve. Whether to hash the protocol log too is open (recommended yes). |
| `RentWithdrawn` is unsequenced | It carries neither `event_seq` nor `config_seq`. | Its target may be `ProtocolConfig` itself, which cannot also be passed writable as the log. |
| `VaultState` writable in every reserve-event instruction (D12) | The plan listed five instructions; the binary makes `VaultState` writable in every instruction that emits a reserve event (`approve_claim`, `settle_payout`, `record_late_settlement`, `adjust_cover`, `cancel_cover_adjustment`, `amend_refs`, `claim_shares`, `claim_assets` and the rest). | Every reserve event carries `event_seq` and folds into `event_hash`, so no event escapes the sequence. |
| `next_agency_seq` is `u32` (D20 overridden by audit #4 L-4) | The plan stored a `u64` with a `u32` seed; the book stores `u32`, the seed's width. | One width for seed, book and guarantee; at 2³² an agency can no longer register, which is unreachable. |
| `close_claim_filing` has no `notice_ref_hash` argument | The filing is passed as an account and its hash is read from it. | Transaction size: ten filing closes fit in one transaction (audit #4 L-3). |
| Nonce scan of every top-level instruction | `refuse_advance_nonce` loads every top-level instruction from the instructions sysvar, not only index 0 (~1.3–1.5k CU plus the sysvar account). | A protocol-admin call made by CPI (a Squads vault transaction) is covered whatever its position. |
| Test-only `forward` instruction on `mutav-adapter-mock` | The mock adapter has a `forward` instruction used by the nonce CPI test. | The mock is never deployed to mainnet; it is a test program. |
| `?fresh` read window per app instance | The app's 30-second fresh-read window after a transaction route is kept per server instance, with no per-IP limit. Only a successful transaction on this reserve that landed in the last 2 minutes opens it (audit #5 A-R3-2), so a failed, old or foreign signature cannot hold it open. | Accepted for pilot and devnet (Julia, 2026-12-08); a per-IP rate limit on `?fresh` is a pre-launch item before mainnet. |
| `Product` and `IncomeReceipt` below the R9 floor | `Product` keeps 127 reserved bytes (one went to `ref_schema`), `IncomeReceipt` 32 (143 bytes). | `Product` is immutable and never carved in place; `IncomeReceipt` is write-once (plan D11). |
| ADR 0038 values off by default | `max_open_provisions` and every `exposure_limit` start at `0` = off (the ADR proposed R$100k, and "0 = no new cover" for the budget). `max_new_cover_per_period` is R$1.35M per 31 days, set by the deploy's reserve step right after `init_reserve` (which writes 0). | Founder decision (2026-12-08): the budget set at deploy; the other two set later through the pending-config path. |
| Second pending config change: "already in use" | A second `propose_config_change` on the same target fails on the existing `["pending_config", target]` account (System program "already in use"), not with the ADR's `ConfigChangePending`. | The same Anchor init-order behaviour as a second `adjust_cover`; a manual create would be open to a pre-funded-address grief. `ConfigChangePending` is not in the error list. |
| `PendingConfigChange.params` is a Borsh `Vec` of an enum | The one account field outside R2's fixed-size types. | Transient (closed on activate or cancel), allocated at its maximum (366 bytes), never migrated; the guardians read on-chain what they may veto. |
| A stated liability end is operator trust (audit #5 L-P1-1) | `record_liability_end` accepts any past end; the program cannot check the lease. A false end sets a wrong accrual bound for later claims. | The tail starts no earlier than the UTC day after the recording (`end_recorded_day`), so a false end cannot release the guarantee early; the cost of an honest late recording is up to one more tail in required coverage. |
| Some loosenings skip the config delay (audit #5 NEW-P2-2) | `promote_reserve`, `set_allowlist_root` and `unpause` take effect at once, outside ADR 0038 d7; so does an `init_reserve` at the loosest bounds followed by its promotion. `activate_product` is the exception: it waits the config delay from the draft's creation (Julia, 2026-12-09). | By design, accepted by Julia (2026-12-09): each is a protocol- or reserve-admin act through the admin multisig's time lock, and the governance watch alerts HIGH on every one (`checkImmediateLoosenings`). |
| Config delay floor applies on devnet | `config_delay_secs` is floored at 24 h in the program, so a devnet loosening also waits at least 24 h (the ADR expected a short devnet value). | The floor is a program constant (ADR 0038 d7); a devnet-only build flag was not added. |
| New-cover day cells saturate | A day cell of the new-cover ring holds about R$4.29 billion (`u32` whole units) and saturates instead of refusing. | It only matters with the budget off or set above that; with a lower budget the `u128` check refuses first. |

## Sources

- [Specification §3.12 `ClaimNotice`](../spec.md#312-claimnotice), [§12 Open questions](../spec.md#12-open-questions), [§13 Phase 2](../spec.md#13-phase-2--instant-exit-designed-disabled-in-the-pilot), [§14.2 Padding and version](../spec.md#142-padding-and-version), [§14.3 Feature flags](../spec.md#143-feature-flags)
- Technical reference §13.2, devnet release design (branch `docs/protocol-reference`, PR #32)
- [Open questions and possible improvements](../meta/open-questions.md)
- Code: [`programs/mutav/src/constants.rs`](../../programs/mutav/src/constants.rs), [`programs/mutav/src/state/request.rs`](../../programs/mutav/src/state/request.rs)

## Decisions

- [ADR 0010: Partial fills at the queue head](../decisions/0010-partial-fills-at-queue-head.md)
- [ADR 0011: Phase-2 instant exit and upgrade readiness](../decisions/0011-phase2-instant-exit-and-upgrade-readiness.md)
- [ADR 0012: Guarantees aligned with a limited fiança onerosa](../decisions/0012-fianca-aligned-guarantee-lifecycle.md)
- [ADR 0017: BRS income intake](../decisions/0017-brs-income-intake.md)
- [ADR 0018: BRS-only pilot reserve](../decisions/0018-brs-only-pilot-reserve.md)
- [ADR 0019: v1 layout for the devnet release](../decisions/0019-v1-layout-for-the-devnet-release.md)
- [ADR 0020: Operator/admin separation and operator-compromise recovery](../decisions/0020-operator-admin-separation-and-recovery.md)
- [ADR 0021: Claims: approval, amendment and exact payment](../decisions/0021-claims-approval-amendment-exact-payment.md)
- [ADR 0022: Coverage: stress buffer and underwater reserve](../decisions/0022-coverage-stress-buffer-underwater-reserve.md)
- [ADR 0023: Capital flows and exit rights](../decisions/0023-capital-flows-and-exit-rights.md)
- [ADR 0024: Unsolicited money and backstop contributions](../decisions/0024-unsolicited-money-and-backstop.md)
- [ADR 0025: Exit fallback: a cooldown exit after `max_queue_wait_secs`](../decisions/0025-exit-fallback-cooldown-exit.md)
- [ADR 0026: Program simplification for the freeze](../decisions/0026-program-simplification-for-the-freeze.md)
- [ADR 0027: Multi-asset adapters, liquidity floor and rebalancing](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) (Proposed)
- [ADR 0028: Pilot parameters](../decisions/0028-pilot-parameters.md)
- [ADR 0029: Claims and capital rules in the program](../decisions/0029-claims-and-capital-rules-in-the-program.md)
