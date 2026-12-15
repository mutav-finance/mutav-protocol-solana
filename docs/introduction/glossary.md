# Glossary

This page defines the terms used across the MUTAV docs, grouped by topic. It is for every reader. Code names are in `monospace`. Amounts are in BRL (R$); on chain they are BRS base units at 6 decimals, with 1 BRS valued at R$1.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

## Brazilian legal and market terms

| Term | Meaning |
|---|---|
| Agency (*imobiliária*) | The real-estate agency that runs the lease, offers MUTAV's guarantee, collects the guarantee fee with the rent, pays MUTAV one bill a month and sends payment requests. Agencies never sign on chain. |
| *Caução* | A cash deposit given as a lease guarantee. Capped at three months' rent. |
| Claims tail | A period after the liability ends during which claims for earlier debts may still be filed. A product field (`claims_tail_secs`), counted from the recorded liability end. The program allows up to 3 years. The length for the rental product is not decided ([specification, section 12](../spec.md#12-open-questions), question 35); until it is, a product can be created only on devnet and in the demo, which use 365 days ([specification, section 3.15](../spec.md#315-product)). |
| *Exoneração* (exoneration) | The fiador's exit from a guarantee once a lease runs for an indefinite term, after a statutory notice. Recorded with `record_liability_end` under an end reason the product marks as a guarantor notice. The liability then ends after the product's notice period. |
| Fiador | The guarantor in a fiança. MUTAV is an institutional fiador. |
| Fiança | A personal guarantee of a lease under Brazilian law (Lei 8.245/91, art. 37 II; Código Civil arts. 818 ff.). A *fiança onerosa* is a paid fiança. |
| Lei do Inquilinato | Lei 8.245/91, Brazil's residential lease law. It allows one guarantee per lease. |
| Limited fiança | A fiança with a fixed R$ ceiling (CC 823). Each MUTAV guarantee is one. |
| Payment request (*pedido de pagamento*) | The agency's request to MUTAV, on the landlord's behalf, after the tenant defaults. MUTAV reviews it off chain and files a claim on chain. |
| Pix | Brazil's instant payment system. MUTAV pays agencies by Pix. The program stores a settlement hash that commits to the Pix end-to-end ID. |
| *Principal pagador* | MUTAV waives the right to make the landlord pursue the tenant first (CC 827–828). |
| *Quitação* | The landlord's receipt that discharges a payment. The agency gives it under the landlord's mandate. The settlement hash recorded by `settle_payout` commits to it together with the Pix end-to-end ID. |
| *Valor afiançado* | The R$ ceiling of one fiança: the sum of the cover of its legs. It includes interest, penalties and court costs. |

## Guarantees and claims

| Term | Meaning |
|---|---|
| Automatic-claim budget | `max_claim_per_period`: the most the operator can pay in claims with no approval over a sliding 31 days, kept as 31 daily totals. Every payment counts in the window. A payment with no approval must fit. An approved payment that would not fit is not refused: it waits the config delay from its approval, and the pauser or a guardian can veto the approval during the wait ([ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)). |
| Bank-first payment | MUTAV pays the agency by Pix from its own bank account first, and the reserve then reimburses MUTAV's payments account through `pay_claim`. Keeps payments on time while an approval waits or a reserve account is frozen. |
| Claim | A payment request booked on chain by the operator with `file_claim` (a `ClaimFiling` account). Each claim is one event, such as one month's rent or one exit payment. The account carries the claim's status: `FILED`, `PAID`, `WITHDRAWN` or `SETTLED`. The times of payment and settlement are in events. |
| Claim approval | `approve_claim`, a protocol-admin action. A payment needs it when it is above `max_claim_per_call`, when the claim was filed within 60 days of the guarantee's registration or of a cover adjustment, or when it would not fit the automatic-claim budget. It binds the exact amount that may leave the reserve: the filing's provision. It moves no money and does not judge whether the claim is valid. See [Claims](../for-agencies/claims.md#3-approval). |
| Claim payment | `pay_claim`: BRS sent from the reserve to MUTAV's payments account. It pays exactly the filed provision. Never refused by the coverage gate or a pause. |
| Claim withdrawal (`withdraw_filing`) | The protocol admin releases the whole provision of a filed, unpaid claim. The filing becomes `WITHDRAWN`, and NAV and coverage return to their values before the filing. |
| Close (`close_guarantee`) | The operator ends a guarantee with a reason: `VOID` (2: still active, nothing paid on any leg, no open claim) or `RELEASED` (1: exhausted, or its liability ended and the claims tail ran; no open claim). Releases the remaining cover. A close is final. The account stays readable until its record is closed (see Reclaim). |
| Correction | `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned. To correct a filing, the protocol admin withdraws it with `withdraw_filing` and the operator files again under a new notice reference. A close is final. See [Known limitations](../security/known-limitations.md#deferred-features). |
| Cover | The R$ ceiling a guarantee can pay, split into up to four legs the product defines (two for the rental product). A cover rises only by a finalized yearly adjustment ([ADR 0032](../decisions/0032-yearly-rent-adjustment-raises-cover.md)). |
| Default leg / exit leg | The two legs of the rental product: rent and charges in arrears (default, leg id 1), and the tenant's debts at the end of the lease (exit, leg id 2). |
| Exposure limit | `AgencyBook.exposure_limit`: an optional ceiling on one agency's remaining cover, set by the protocol admin with `set_agency_exposure_limit`. 0 means off. It stops new cover for the agency above the limit and never stops a claim. |
| Guarantee | One lease's fiança, recorded as a `Guarantee` account by `register_guarantee`. Holds the product and version, the cover, amounts paid and open provisions per leg, the status and `refs_root`. It stores no agency reference: its address is derived from the reserve, the `agency_key` and the `agency_seq`. Rent stays off chain. |
| Guarantee fee | What the tenant pays each month for the fiança, with the rent. Booked on chain per agency bill with `contribute_fees`. Net of MUTAV's take, it enters the reserve and raises NAV. Never mints shares. The fee rule is in [Guarantee fees](../for-agencies/fees.md). |
| New-cover budget | `max_new_cover_per_period`: the most new cover a reserve accepts over a sliding 31 days, counting registrations and cover increases. 0 means off. |
| Provision | The amount of a filed, unpaid claim. It lowers NAV at once and is always held in full in coverage required. |
| Remaining cover | Cover not yet paid on a guarantee, summed over its legs. |
| Settlement (`settle_payout`) | The operator records that MUTAV paid the agency, with a settlement hash. |
| Unprovisioned cover | Remaining cover minus provisions: cover that could still be claimed. |

## Reserve and economics

| Term | Meaning |
|---|---|
| Asset slot | One of up to 8 places where a reserve can hold an asset other than its settlement asset. Three kinds are named: held (a token account the reserve owns), adapter (a position behind a pinned adapter program) and external (custody outside the program). Each slot has its own account and starts with its caps at 0. Only the external kind is built: the protocol admin can add one external slot per reserve, and it is inert until its parameters are set. The pilot reserve has no slot ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md), [ADR 0043](../decisions/0043-external-holdings-slot.md)). |
| Backstop | MUTAV's own BRS added to the reserve without minting shares, so it raises NAV for every holder. Used to recapitalise the reserve. MUTAV sends it to the `unsolicited` account and the protocol admin books it with `book_unsolicited`, receipt kind `BACKSTOP`. No fee take applies, and it is accepted even when only the locked minimum shares exist. |
| BRS | A BRL stablecoin on Solana issued by Nora. The pilot reserve's settlement asset and its only asset. Classic SPL token, 6 decimals. |
| Coverage ratio (`c`) | The share of all remaining cover the reserve must hold. Program floor 0.10, program maximum 1.0. Pilot value 0.25 ([ADR 0028](../decisions/0028-pilot-parameters.md)). |
| Coverage gate | The check that refuses a new guarantee, a cover increase or a redemption fill if the reserve could not hold the required coverage afterwards. It never applies to claim payments. |
| Coverage required (required coverage) | What the reserve must hold: `max(ceil(c × remaining cover), provisions + min(stress buffer, unprovisioned cover))`. Gates new guarantees, cover increases and redemptions, never claim payments. On the claim path (`file_claim`, `pay_claim`, `close_guarantee`) the cached value saturates instead of failing. |
| Fee take | MUTAV's share of each guarantee fee (`fee_take_bps`), sent straight to the treasury account. Program maximum 30%. Pilot value 20%. Raising it is a loosening (see Config delay). |
| Free capital | Stable assets above coverage required. Backs new guarantees and redemptions. |
| Haircut (coverage gate) | A percentage cut applied to an asset's value in the coverage gate, for prudence. The settlement asset's haircut is 0. NAV does not use it: other assets count at par there. The external slot has a haircut setting; no value is set, and the pilot reserve has no slot. Not the phase-2 instant-exit haircut, which is a deduction on an instant redemption. |
| Income inbox | The account where Nora pays issuer income. Untracked. Its money counts toward nothing until the operator books it with `sweep_income`. |
| Internal accounting | The program tracks the amounts it moved, not raw token balances. A direct transfer into a reserve account does not move NAV. |
| Issuer income | Nora's monthly partnership revenue, paid in BRS to the income inbox and booked with `sweep_income`. Reported apart from guarantee fees. Never enters the coverage math. BRS itself bears no interest. |
| NAV per share | Net assets divided by shares outstanding. Computed on chain. Every capital fill is priced at the NAV of that fill. |
| NAV-move guard | Stops capital fills when the share value moves by more than `max_nav_move_bps` without a booked inflow to explain it. A fill refuses the move without recording a halt; `refresh` records the halt, and only the protocol admin clears it with `clear_fulfil_halt`. |
| Net assets | Total assets minus provisions. |
| Payments account | MUTAV's BRS token account that receives claim payments. Set by the protocol admin and changed only through the destination delay. Not owned by the operator. |
| Reserve | The BRS held by the `mutav` program to back the guarantees. Operational infrastructure, not a yield product. The program can hold several reserves, each with its own `ReserveConfig`. |
| `ReserveUnderwater` | The refusal of deposit and redemption fills while the reserve is underwater, so new money never pays for old losses. Recovery is a MUTAV backstop. |
| Settlement asset | The one asset a reserve pays and receives in: claim payments, redemptions, guarantee fees and MUTAV's fee take. It is the reserve's `reserve_mint`, fixed when the reserve is created. BRS on the pilot. |
| Settlement floor | The least settlement asset a reserve keeps while any asset slot holds value: a minimum share of total assets at par (the slot at its booked value) or, if larger, provisions plus the 31-day claim budget. It is checked on what is left after a payment. It limits redemption fills and moves out to custody, protects liquidity for claims and is never enforced on `pay_claim`. Stored as `max_held_bps`, the share that may sit outside the settlement asset: 0 means a floor of 100%. |
| Stable assets | What the coverage gate counts: tracked BRS in the reserve plus the asset slots at their haircut. On a reserve with no slot, tracked BRS only. Excludes pending deposits and money owed to redeemers. A frozen reserve counts as 0. |
| Stress buffer | An R$ amount the protocol admin sets for the claims that could be filed next, held on top of provisions. Sized from the book, for example the three largest rents plus one exit payment. Bounded by `max_tvl`; 0 turns it off. Lowering it is a loosening. Pilot value R$19k ([ADR 0028](../decisions/0028-pilot-parameters.md)). |
| Total assets | Tracked BRS in the reserve plus the asset slots at par: the base of NAV and `max_tvl`. The settlement floor uses the slot's booked value instead. On a reserve with no slot it equals stable assets. |
| Treasury account | MUTAV's BRS token account that receives the fee take. Not part of the reserve. |
| Underwater | NAV per share below the smallest published unit (`net_assets × NAV_SCALE < shares_outstanding`). Both fills refuse with `ReserveUnderwater`; cancels stay open. |
| Under-coverage | Stable assets below coverage required. New guarantees, cover increases and redemptions stop; claims keep being paid. Public label: "reserve below target; MUTAV backstop active". |
| Unsolicited money | BRS or other tokens that arrived outside a booking path. They do not move NAV. `skim` and `classify_unsolicited` move them into a separate `unsolicited` account. The protocol admin returns them through MUTAV's compliance account, which refunds the sender off chain, or books them (receipt kind `UNSOLICITED`). See [Unsolicited money](../reserve-framework/unsolicited-money.md). |

## Capital

| Term | Meaning |
|---|---|
| Allowlist | The on-chain Merkle root of wallets allowed to request deposits. KYC is done off chain. |
| Capital provider | A wallet that holds reserve shares. During the pilot, only MUTAV's own capital wallet. The app route is `/capital`. |
| Deposit / redemption queue | First-in, first-out queues of capital requests. Each request is its own account. The protocol admin fills them in order. |
| Exit fallback | Not built. In the design, after a maximum queue wait (`max_queue_wait_secs`) anyone can fill the head redemption under the same rules. The parameter exists and is 0, which means off. See [Known limitations](../security/known-limitations.md#deferred-features). |
| Locked minimum shares | 10 BRS worth of shares (`LOCKED_MIN_SHARES`) that `init_reserve` mints into a locked account that can never redeem ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md), decision 1). Shares outstanding never fall below that amount. Guarantee fees and issuer income are refused until shares beyond the locked minimum exist. |
| Open exit | Any wallet that already holds shares can ask to redeem, even after removal from the allowlist. |
| Cancel deposit / redeem (`cancel_deposit`, `cancel_redeem`) | The owner cancels a pending request: the BRS or shares go back to the owner's own token account, and the queue moves on. The protocol admin's cancel only parks a pending request (`CANCELLED`): nothing moves, the queue moves past it, and the owner collects it with the same instruction ([ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)). Never paused. A redemption head worth 0 BRS is never filled and leaves the queue this way. |
| Reserve share | An SPL token for a pro-rata share of net assets. Minted on deposit fills, burned on redemption fills. |
| Sub-minimum exit | A redemption worth less than `min_request` (valued in BRS at current NAV). Allowed only as an exit of the balance: from the owner's canonical share account, leaving a remainder worth less than `min_request`, and worth at least the sub-minimum exit floor, `max(1, min_request / 10)` (R$100 at the pilot minimum of R$1,000). A smaller balance waits; it stays transferable and valued at NAV. |
| Whole fills | Each request is filled in full or not at all. Partial fills at the queue head are not built ([Known limitations](../security/known-limitations.md#deferred-features)). |

## Authority

The one map of roles, what each may sign, the delays and the vetoes is [Governance and keys](../security/governance-and-keys.md). The chain-neutral definitions and the security levels are in the [authority model and security baseline](../security/baseline.md#roles) (proposed, [ADR 0031](../decisions/0031-chain-neutral-authority-model-and-security-levels.md)). This table is a summary. Checked against `main` at `c02bc72`.

| Role | On chain | Power in one line |
|---|---|---|
| **Upgrade authority** | The program's upgrade authority: a Squads v4 multisig vault | Program upgrades and `initialize_protocol` |
| **Protocol admin** | `ProtocolConfig.admin`: a second Squads v4 multisig vault, one for every reserve | Reserves, products, limits, destinations, role appointments, claim approvals and withdrawals, capital fills, unsolicited money, unpause |
| **Operator** | `ReserveConfig.operator`, one per reserve | Agency books, guarantees, cover-adjustment proposals, fees and income, filing and paying claims, all within the protocol admin's caps |
| **Pauser** | `ProtocolConfig.pauser` | `pause`, `revoke_operator` and vetoes of pending changes |
| **Guardians** | `ProtocolConfig.guardians`, up to three | `pause`, `revoke_operator` and vetoes of pending changes |
| **Anyone** | Any signer | Steps that need no judgment, such as `refresh` and applying a change whose delay has passed |
| **Identity, MUTAV staff, admin app** | None. They live in MUTAV's platform (the mutav-app repository) | No on-chain authority. They prove who a person is and run the back office |

Writing rules, for people and agents:

- Never write a bare "admin". Write **"protocol admin"** (the Squads multisig) or **"staff admin role"** (a back-office role in MUTAV's platform). The field `ReserveConfig.reserve_admin` is reserved: it is written zero and read by no instruction.
- **"Operator"** means only the protocol key. People doing back-office work are **"staff"**.
- Qualify **"treasury"**: the staff treasury role, or the on-chain treasury account (`treasury_account`, which receives the fee take).
- Say **"multisig members"** for the people who approve proposals. How a proposal is checked before it is approved is in [Verify a proposal](../security/verify-proposal.md).

## Roles and governance

| Term | Meaning |
|---|---|
| Admin app | The back-office console MUTAV staff use, in the mutav-app repository. Off chain: it has no on-chain authority. It is not the protocol admin. |
| Anyone | Any signer. May run the permissionless instructions: `refresh`, `advance_queue_head`, `skim`, `activate_config_change`, `activate_pending_destination`, `finalize_cover_adjustment`, `close_claim_filing`, `close_guarantee_account` and `withdraw_excess_rent`. |
| Config delay | `ProtocolConfig.config_delay_secs`: how long a loosening change waits between the protocol admin's `propose_config_change` and `activate_config_change`, which anyone can send. Default 48 hours, floor 24 hours, ceiling 30 days. A tightening applies at once through `set_protocol_config` or `set_reserve_config`. A pending change can be vetoed and expires 72 hours after it is ready ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md), decision 7). |
| Guardian | One of up to three keys the protocol admin appoints with `set_guardians`, which only fills empty slots; removing one is a delayed change. A guardian can pause, revoke the operator ([ADR 0044](../decisions/0044-guardians-may-revoke-the-operator.md)) and veto, with no time lock. It cannot unpause, move money or change a parameter. |
| Identity | The login layer of MUTAV's platform. It proves who a person is and grants nothing on chain. |
| MUTAV staff | People who do back-office work in MUTAV's platform. Off chain: a staff role grants no on-chain authority. The staff admin role is not the protocol admin. |
| Operator | The protocol key of one reserve (`ReserveConfig.operator`). It runs agency books, guarantees and the claim cycle within the protocol admin's caps. It may be held by a separate company ([ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md)). `pay_claim` is its only irreversible money movement, and the claim caps bound it. |
| Operator-compromise recovery | The pauser, a guardian or the protocol admin revokes the operator with `revoke_operator`. The protocol admin proposes a new operator, which accepts after the config delay. The platform's records are then reconciled with on-chain events. Runbook: [Incident response](../security/incident-response.md). |
| Pause | One flag on `ProtocolConfig` for every reserve. Stops new capital requests, queue fills, new guarantees and cover increases. Never stops claim payments, cancels or collection of filled requests. The pauser, a guardian or the protocol admin can pause; only the protocol admin unpauses. Each reserve also has `disabled_ops`, which can stop its deposits on their own. |
| Pauser | A separate key for emergencies. Can `pause`, `revoke_operator` and veto, with no time lock. |
| Protocol admin | A Squads v4 multisig that looks after the reserves' financial health and security through limits: caps, coverage ratio, stress buffer, roles, destinations, the allowlist, capital fills, unpause, claim approvals and unsolicited money. It does not judge contracts. |
| Squads | A multisig program on Solana. One Squads vault is the protocol admin and a second is the upgrade authority. |
| Time lock | The delay between approval and execution of a multisig proposal. It is a Squads setting, separate from the program's own delays (config delay, destination delay, handover delays). [ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md) sets floors of 300 s (protocol admin) and 3,600 s (upgrade) for devnet, and 24 hours and 7 days for the real pilot. |
| Two-step handover | A new key must accept its role before it takes effect, so a typo cannot appoint a dead address. **Protocol admin:** `propose_admin`, then `accept_admin` no sooner than 24 hours and within 72 hours of that; the pauser or a guardian can cancel. **Operator:** `propose_operator`, then `accept_operator` after the config delay and within 72 hours of that; the protocol admin or a guardian can cancel with `cancel_pending_operator` ([ADR 0040](../decisions/0040-accept-operator-waits-the-config-delay.md)). **Pauser:** `propose_role` and `accept_role`, only while no pauser is set; removing a set pauser is a delayed change. |
| Two multisigs | The protocol admin's multisig and the upgrade multisig, each with its own time lock. The upgrade time lock is the longer one. |
| Veto | The cancelling of a pending change by the pauser or a guardian, with no time lock: a config change (`cancel_config_change`), a destination (`cancel_pending_destination`), a protocol-admin handover (`cancel_pending`), a claim approval (`veto_approval`) or a cover adjustment (`cancel_cover_adjustment`). A pending operator is cancelled by a guardian or the protocol admin, never by the pauser. |

## Programs and builds

| Term | Meaning |
|---|---|
| The current program | The program on the `main` branch of this repository. Every page describes it unless it says otherwise. See [Status](../status.md#names). |
| The v1 devnet program | The older program deployed on devnet (tag `v1.0.0-devnet`). See [Status](../status.md#what-runs-where). |
| `short-delays` build | A test build for localnet and devnet only. It shortens the config delay (floor and default), the destination delay and the protocol-admin handover delay to 60 seconds. Nothing else changes. |

## Registry, products and events

Terms of the layout pass (ADRs 0033–0036, accepted 2026-12-10; PR #187). See the specification, sections [3](../spec.md#3-accounts) and [4](../spec.md#4-invariants-and-formulas).

| Term | Meaning |
|---|---|
| Reserve index | The number in a reserve's address, `["segment", index]`. Taken from `ProtocolConfig.reserve_count` by `init_reserve`, so indexes are dense, never reused and say nothing about the reserve (no country, product or agency). Reserve 0 is the pilot. |
| Sandbox | A new reserve's first state (`RESERVE_SANDBOX`): capital and claims run under its caps, but it takes no new cover until the protocol admin's `promote_reserve`. |
| Product / product version | A guarantee type on chain (`Product`, `["product", id, version]`): its legs, the claim categories each leg may pay, the adjustment timings, the claims tail, the guarantor notice period and the end reasons. A version is immutable once created; a change is a new version, and a guarantee keeps the version it was registered under. The rental guarantee is product 1, version 1. |
| `ref_schema` | The format of a product's lease-document commitment (`refs_root`), on the product. Schema 1 is the document leaf and tree below. |
| Document leaf | One lease document as a leaf of `refs_root`: `sha256("mutav:ref:v1" ‖ doc_type ‖ revision ‖ salt ‖ sha256(document))`. The salt stays with the operator, so a leaf proves a document to whoever holds it and reveals nothing to anyone else. `amend_refs` replaces the root without a cover change. |
| Contract-signature attestation | The data format `mutav.contract-signature.v1` (129 bytes) that ties a signed contract to a guarantee: the document leaf, the guarantee's address parts, the signer roles (never names or tax ids), the signature method and a salted commitment to the e-signature evidence. The client encodes it; no attestation is issued yet. |
| Agency book | `AgencyBook`, one per agency per reserve, opened by `open_agency_book`: the agency's guarantee count, remaining cover, provisions, claims filed and claims paid, written in the same instruction as every change to its guarantees. Lets an agency prove its list of guarantees complete without trusting the operator (client `verifyAgencyBook`). It also holds the agency's optional exposure limit, which gates new cover. |
| `agency_key` | 16 bytes that name an agency on chain: `sha256("mutav:agency_key:v1" ‖ agency_id)[..16]`, computed off chain from the platform's random agency id. Never a CNPJ or a name. |
| `agency_seq` | A guarantee's number within its agency's book: 0, 1, 2, … from `next_agency_seq`. A guarantee's address is `["guarantee", reserve, agency_key, agency_seq]`; a number is never reused, so the addresses `0..next_agency_seq` are every guarantee the agency ever had. |
| `event_seq` / `event_hash` | Every event of a reserve carries the next `event_seq` (gap-free, in emission order), and `VaultState.event_hash` folds each event's bytes into a running hash. A reader that replays the events and reaches the same hash has seen all of them. Protocol-level events carry `config_seq` instead. |
| Destination delay | A change of the payments account, the treasury account, the rent collector or the compliance account is proposed by the protocol admin (`propose_destination`) and takes effect only after 48 hours (`activate_pending_destination`, permissionless). The pauser or a guardian can veto it meanwhile. The `short-delays` test build uses 60 seconds. |
| Destination expiry | A pending destination that is not activated within 72 hours after it became ready expires: it can no longer be activated, and a new proposal may replace it. |
| Rent collector | `ProtocolConfig.rent_collector`, the MUTAV address that receives the rent of reclaimed records. Changed only through the destination delay. Unset means reclaim refuses. |
| Reclaim | Closing a closed guarantee or a finished claim filing after the reserve's close delay, so its rent returns to the rent collector (`close_guarantee_account`, `close_claim_filing`, `withdraw_excess_rent`). Permissionless; the caller earns nothing. The record stays in events and in `closed_history_root`. Off when a reserve is created (`close_delay_secs` is 0); the conditions for switching it on are in the [specification, section 5.9](../spec.md#59-record-reclaim-permissionless). |

## Solana terms

| Term | Meaning |
|---|---|
| Account | A piece of on-chain state. The program's accounts hold the configuration, state, guarantees, claims and requests. |
| ATA | Associated token account: the default token account of a wallet for a given mint. |
| Carve | Turning bytes at the front of an account's reserved space into a new field without changing the account size. |
| CPI | Cross-program invocation: one program calling another, for example the token program. |
| Instruction | A call into a program, such as `register_guarantee` or `pay_claim`. |
| Layout freeze | The point from which account layouts, events and errors change only by appending: carves from reserved bytes, new accounts, new events and new errors. The specification names the tag `v2.0.0-devnet` as the freeze of the current program ([Status](../status.md#what-runs-where)). |
| Mint | The account that defines a token, such as BRS or the reserve share. |
| PDA | Program-derived address: an address owned by a program and derived from fixed seeds. |
| Upgrade authority | The key allowed to replace the program's code. For MUTAV, the upgrade multisig vault. |
| Vault authority | The PDA that owns every token account of a reserve and its share mint. It signs every outbound transfer. |

## Sources

- [Specification](../spec.md): [2 Roles and keys](../spec.md#2-roles-and-keys), [3 Accounts](../spec.md#3-accounts), [4 Invariants and formulas](../spec.md#4-invariants-and-formulas), [8 Caps](../spec.md#8-caps)
- Program code: [`constants.rs`](../../programs/mutav/src/constants.rs), [`state/`](../../programs/mutav/src/state/), [`instructions/admin/roles.rs`](../../programs/mutav/src/instructions/admin/roles.rs), [`instructions/operator/pay_claim.rs`](../../programs/mutav/src/instructions/operator/pay_claim.rs)
