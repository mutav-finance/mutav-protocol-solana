# Glossary

Terms used across the MUTAV docs, grouped by topic. Code names are in `monospace`. Amounts are in BRL (R$); on-chain they are BRS base units at 6 decimals, with 1 BRS valued at R$1.

## Brazilian legal and market terms

| Term | Meaning |
|---|---|
| Agency (*imobiliária*) | The real-estate agency that runs the lease, offers MUTAV's guarantee, collects the guarantee fee with the rent, pays MUTAV one bill a month and sends payment requests. Agencies never sign on-chain. |
| *Caução* | A cash deposit given as a lease guarantee. Capped at three months' rent. |
| Claims tail | A period after the lease ends, or after an exoneration takes effect, during which claims may still be filed. A product field (`claims_tail_secs`, 365 days for the rental product), counted from the recorded liability end. |
| *Exoneração* (exoneration) | The fiador's exit from a guarantee once a lease runs for an indefinite term, after a statutory notice. Planned with the fuller fiança lifecycle. |
| Fiador | The guarantor in a fiança. MUTAV is an institutional fiador. |
| Fiança | A personal guarantee of a lease under Brazilian law (Lei 8.245/91, art. 37 II; Código Civil arts. 818 ff.). A *fiança onerosa* is a paid fiança. |
| Lei do Inquilinato | Lei 8.245/91, Brazil's residential lease law. It allows one guarantee per lease. |
| Limited fiança | A fiança with a fixed R$ ceiling (CC 823). Each MUTAV guarantee is one. |
| Payment request (*pedido de pagamento*) | The agency's request to MUTAV, on the landlord's behalf, after the tenant defaults. MUTAV reviews it off-chain and files a claim on-chain. |
| Pix | Brazil's instant payment system. MUTAV pays agencies by Pix. The program stores a hash of the Pix end-to-end ID. |
| *Principal pagador* | MUTAV waives the right to make the landlord pursue the tenant first (CC 827–828). |
| *Quitação* | The landlord's receipt that discharges a payment. The agency gives it under the landlord's mandate. Recorded on-chain later, with the fuller fiança lifecycle. |
| *Valor afiançado* | The R$ ceiling of one fiança: default cover plus exit cover. It includes interest, penalties and court costs. |

## Guarantees and claims

| Term | Meaning |
|---|---|
| Bank-first payment | MUTAV pays the agency by Pix from its own bank account first, and the reserve then reimburses MUTAV's payments account through `pay_claim`. Keeps payments on time while an approval waits or a reserve account is frozen. An option, not the only path above `max_claim_per_call`. |
| Claim | A payment request booked on-chain by the operator with `file_claim` (a `ClaimFiling` account). Each claim is one event, such as one month's rent or one exit payment. The same account records its payment and settlement. Status: `FILED`, `PAID`, `WITHDRAWN` or `SETTLED`. |
| Claim amendment | Planned upgrade, not in the devnet binary. The operator changes a filed claim's amount with `amend_claim`. Lowering it releases the difference; raising it books more, up to the leg's unprovisioned cover. Amending to 0 withdraws the claim. Any approval resets. |
| Claim approval | `approve_claim`, a reserve-admin action through the admin time lock. The program refuses a payment above `max_claim_per_call` (R$15k in the pilot) without an approved amount. It binds the exact amount that may leave the reserve: the filing's provision, at the filing's current revision. It moves no funds. It does not judge whether the claim is valid. |
| Claim payment | `pay_claim`: BRS sent from the reserve to MUTAV's payments account. It pays exactly the filed provision (`expected_amount` must equal it). Within `max_claim_per_call` and the sliding claim window. Never refused by the coverage gate or a pause. |
| Claim withdrawal | Planned upgrade. The operator releases a filed claim's whole provision with `amend_claim` to 0. The claim becomes `WITHDRAWN`. |
| Re-file (`refile_claim`) | Planned upgrade. The operator files a `WITHDRAWN` claim again on the same notice. It starts from scratch: provision, filing time and any approval are reset. |
| Close (`close_guarantee`) | The operator ends a guarantee with a reason: `VOID` (2: still active, nothing paid on any leg, no open claim) or `RELEASED` (1: exhausted, or its liability ended and the claims tail ran; no open claim). Releases the remaining cover. The account stays readable until it is reclaimed. |
| Cover | The R$ ceiling a guarantee can pay, split into up to four legs the product defines (two for the rental product). A cover rises only by a finalized yearly adjustment (ADR 0032). |
| Default leg / exit leg | The two sub-limits of one guarantee's cover: rent and charges in arrears (default, leg id 1), and the tenant's debts at the end of the lease (exit, leg id 2). |
| Guarantee | One lease's fiança, recorded as a `Guarantee` account by `register_guarantee`. Holds the agency ID, cover per leg, amounts paid and open provisions per leg, and status. Rent stays off-chain. |
| Guarantee fee | What the tenant pays each month for the fiança, with the rent. Booked on-chain per agency bill with `contribute_fees`. Net of MUTAV's take, it enters the reserve and raises NAV. Never mints shares. |
| Provision | The amount of a filed, unpaid claim. It lowers NAV at once and is always held in full in coverage required. |
| Reinstate (`reinstate_guarantee`) | Planned upgrade, not in the devnet binary. The operator undoes a close, within an admin-set maximum age (`max_reinstate_age`). Used to correct a wrongful close. |
| Remaining cover | Cover not yet paid on a guarantee, summed over both legs. |
| Settlement (`settle_payout`) | The operator records that MUTAV paid the agency, with the Pix end-to-end hash. |
| Sliding claim window | The limit on total claim payments (`max_claim_per_period`) over any 31-day window, kept as 31 daily totals. A payment goes through only if the last 31 days plus this payment stay within the cap, so no 30-day span exceeds it. Approved payments count toward it. |
| Unprovisioned cover | Remaining cover minus provisions: cover that could still be claimed. |

## Reserve and economics

| Term | Meaning |
|---|---|
| Asset slot | One of up to 8 places where a reserve can hold an asset other than its settlement asset. Three kinds are named: held (a token account the reserve owns), adapter (a position behind a pinned adapter program) and external (custody outside the program). Each slot has its own account and starts with its caps at 0. No slot exists in v1. In the program on `main` the external kind is built: the protocol admin can add one external slot per reserve, and it is inert until its parameters are set ([ADR 0041](../decisions/0041-multi-asset-reserves-by-default.md), [ADR 0043](../decisions/0043-external-holdings-slot.md)). |
| Backstop | MUTAV's own BRS added to the reserve without minting shares, so it raises NAV for every holder. Used to recapitalise the reserve. MUTAV sends it to the `unsolicited` account and the admin books it with `book_unsolicited`, receipt kind `BACKSTOP`. No fee take applies, and it works even when no shares are outstanding. |
| BRS | A BRL stablecoin on Solana issued by Nora. The reserve's only asset in v1. Classic SPL token, 6 decimals. |
| Coverage ratio (`c`) | The share of all remaining cover the reserve must hold. Program floor 0.10, program maximum 1.0. Devnet and pilot value 0.25 (ADR 0028). |
| Coverage gate | The check that refuses a new guarantee or a redemption fill if the reserve could not hold the required coverage afterwards. It never applies to claim payments. |
| Coverage required (required coverage) | What the reserve must hold: `max(ceil(c × remaining cover), provisions + min(stress buffer, unprovisioned cover))`. Gates new guarantees and redemptions, never claim payments. On the claim path (`file_claim`, `pay_claim`, `close_guarantee`) the cached value saturates instead of failing. |
| Fee take | MUTAV's share of each guarantee fee (`fee_take_bps`), sent straight to the treasury account. Program maximum 30%. Devnet and pilot value 20%. |
| Free capital | Stable assets above coverage required. Backs new guarantees and redemptions. |
| Haircut (coverage gate) | A percentage cut applied to an asset's value in the coverage gate, for prudence. The settlement asset's haircut is 0. NAV does not use it: other assets count at par there. No asset has one in v1. Not the phase-2 instant-exit haircut, which is a deduction on an instant redemption. |
| Income inbox | The account where Nora pays issuer income. Untracked. Its money counts toward nothing until the operator books it with `sweep_income`. |
| Internal accounting | The program tracks the amounts it moved, not raw token balances. A direct transfer into a reserve account does not move NAV. |
| Issuer income | Nora's monthly partnership revenue, paid in BRS to the income inbox and booked with `sweep_income`. Reported apart from guarantee fees. Never enters the coverage math. BRS itself bears no interest. |
| NAV per share | Net assets divided by shares outstanding. Computed on-chain. Every capital fill is priced at the NAV of that fill. |
| NAV-move guard | Stops capital fills when the share value moves by more than `max_nav_move_bps` without a booked inflow to explain it. A fill refuses the move without latching; `refresh` latches the halt, and only the admin clears it with `clear_fulfil_halt`. |
| Net assets | Stable assets minus provisions. |
| Payments account | MUTAV's BRS token account that receives claim payments. Whitelisted by the admin. Not owned by the operator. |
| Reserve | The BRS held by the `mutav` program to back the guarantees. Operational infrastructure, not a yield product. |
| `ReserveUnderwater` | The refusal of deposit and redemption fills while the reserve is underwater, so new money never pays for old losses. Recovery is a MUTAV backstop. |
| Settlement asset | The one asset a reserve pays and receives in: claim payments, redemptions, guarantee fees and MUTAV's fee take. It is the reserve's `reserve_mint`, fixed when the reserve is created. BRS on the pilot. |
| Settlement floor | The least settlement asset a reserve keeps while any asset slot holds value: a minimum share of total assets at par or, if larger, provisions plus the 31-day claim budget (that second term is still open). It limits redemption fills and moves out to custody, protects liquidity for claims and is never enforced on `pay_claim`. 100% in v1, where no slot exists and no floor is stored. The program on `main` stores it as `max_held_bps`, where 0 means 100%. |
| Stable assets | Tracked BRS in the reserve (plus any future priced asset). Excludes pending deposits and money owed to redeemers. A frozen reserve counts as 0. |
| Stress buffer | An admin-set R$ amount for the claims that could be filed next, held on top of provisions. Sized from the book, for example the three largest rents plus one exit payment. Bounded by `max_tvl`; 0 turns it off. Devnet and pilot value R$19k, set and locked (ADR 0028). |
| Treasury account | MUTAV's BRS token account that receives the fee take. Not part of the reserve. |
| Underwater | NAV per share below the smallest published unit while shares are outstanding (`net_assets × NAV_SCALE < shares_outstanding`). Both fills refuse with `ReserveUnderwater`; cancels stay open. An empty reserve with no shares is not underwater. |
| Under-coverage | Stable assets below coverage required. New guarantees and redemptions stop; claims keep being paid. Public label: "reserve below target; MUTAV backstop active". |
| Unsolicited money | BRS or other tokens that arrived outside a booking path. They do not move NAV. `skim` and `classify_unsolicited` move them into a separate `unsolicited` account. The admin returns them through MUTAV's compliance account, which refunds the sender off-chain (within 30 days of a request), or books them (receipt kind `UNSOLICITED`). Dust below R$10 is booked directly; that threshold is an off-chain runbook value. |

## Capital

| Term | Meaning |
|---|---|
| Allowlist | The on-chain Merkle root of wallets allowed to request deposits. KYC is done off-chain. |
| Capital provider | A wallet that holds reserve shares. During the pilot, only MUTAV's own capital wallet. The app route is `/investor`. |
| Deposit / redemption queue | First-in, first-out queues of capital requests. Each request is its own account. The reserve admin fills them in order. |
| Exit fallback | Planned. After a maximum queue wait (`max_queue_wait_secs`), anyone can fill the head redemption under the same rules. The parameter is reserved and off for devnet; it is built before outside capital. |
| Open exit | Any wallet that already holds shares can redeem, even after removal from the allowlist. |
| Cancel deposit / redeem (`cancel_deposit`, `cancel_redeem`) | The owner cancels a pending request: the BRS or shares go back to the owner's own token account, and the queue moves on. The admin's cancel only parks a pending request (`CANCELLED`): nothing moves, the queue moves past it, and the owner collects it later with the same instruction ([ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)). Never paused. A redemption head worth 0 BRS is never filled and leaves the queue this way. |
| Reserve share | An SPL token for a pro-rata share of net assets. Minted on deposit fills, burned on redemption fills. |
| Sub-minimum exit | A redemption worth less than `min_request` (valued in BRS at current NAV). Allowed only as an exit of the balance: from the owner's canonical share account, leaving a remainder worth less than `min_request`, and worth at least the sub-minimum exit floor, `max(1, min_request / 10)` (R$100 at the pilot minimum of R$1,000). A smaller balance waits; it stays transferable and valued at NAV. |
| Whole fills | The pilot fills each request in full or not at all. Partial fills at the queue head are planned. |

## Authority

The roles, their powers and what each must never do are defined once, without chain terms, in the [authority model and security baseline](../security/baseline.md#roles) (proposed, [ADR 0031](../decisions/0031-chain-neutral-authority-model-and-security-levels.md)). This table maps them on Solana and in mutav-app. Off-chain layers prove identity and run the back office; only the on-chain keys move the reserve.

| Role | On Solana / in mutav-app | Power |
|---|---|---|
| **Protocol admin** (the reserve admin) | Squads v4 multisig vault = `ProtocolConfig.admin` (one for every reserve), short time lock ([spec §2](../spec.md#2-roles-and-keys)) | Reserve health through ceilings. See [baseline](../security/baseline.md#protocol-admin-the-reserve-admin) |
| **Upgrade authority** | A second Squads v4 multisig vault, same members, long time lock ([ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md)) | Program upgrades and `initialize` only |
| **Operator** | `ReserveConfig.operator` (one per reserve); held in KMS by mutav-app, used from Convex actions (devnet: a key file used by hand; may be a separate company) | Contracts, agencies and the guarantee and claim cycle, within the admin's caps |
| **Pauser** | `ProtocolConfig.pauser` | `pause` and `revoke_operator`, with no time lock |
| **Guardians** | `ProtocolConfig.guardians`, up to three (devnet: 1) | `pause`, and veto a pending cover adjustment, protocol-admin handover or destination |
| **Identity** | Auth0 login for mutav-app's `apps/agency` and `apps/admin` (dev tenant today; a separate prod tenant before launch, [mutav-app#119](https://github.com/mutav-finance/mutav-app/issues/119)) | Proves who you are. Grants nothing on its own |
| **MUTAV staff** | A `mutavStaff` row with role `admin`, `compliance`, `support` or `treasury` in mutav-app's Convex backend (`convex/mutavStaff/domain.ts`, guards in `convex/lib/auth.ts`). The ladder is `support` < `compliance` < `admin`; `treasury` sits outside it | Off-chain back-office actions. No on-chain authority |
| **Admin app** | mutav-app's `apps/admin`, at admin.mutav.finance | The UI staff use. No on-chain authority |

Writing rules, for people and agents:

- Never write a bare "admin". Write **"staff admin role"** (the `mutavStaff` role) or **"protocol admin"** (the Squads multisig). The program, spec and app call the protocol admin the "reserve admin" or "Admin"; both mean the Squads multisig.
- **"Operator"** means only the protocol key. People doing back-office work are **"staff"**.
- Qualify **"treasury"**: the `mutavStaff` treasury role, the Solana treasury account (`treasury_account`, which receives the fee take), or the Stellar treasury account (legacy).
- Today Squads proposals are exported from the read-only `/admin` console on [reserve.mutav.finance](https://reserve.mutav.finance/admin) and created by importing that export into the Squads app; `/admin` shows them decoded; members approve and execute them in the Squads app, after checking them locally with `bun run verify-proposal` ([Verify a proposal](../security/verify-proposal.md)). mutav-app's `apps/admin` becomes the signing home later (tracked in the mutav repo).
- The Auth0 staff connection with MFA is **planned** ([mutav-app#206](https://github.com/mutav-finance/mutav-app/issues/206)). It does not exist yet.

## Roles and governance

| Term | Meaning |
|---|---|
| Admin app | mutav-app's `apps/admin`, the back-office console MUTAV staff use at admin.mutav.finance. Off-chain: it has no on-chain authority. It is not the protocol admin. See [Authority](#authority). |
| Anyone | Any signer. May run the permissionless cranks `refresh`, `advance_queue_head` and `skim`. |
| Guardian | One of up to three keys, appointed by the admin in one step with `set_guardians`, that can only pause. Cannot revoke, unpause or change anything. Devnet: 1 guardian. With the first adapter upgrade, guardians may also take the risk-reducing adapter actions of ADR 0027. |
| MUTAV staff | People with a `mutavStaff` role (`admin`, `compliance`, `support` or `treasury`) in mutav-app's Convex backend. Off-chain: the role grants back-office actions and no on-chain authority. The staff admin role is not the protocol admin. See [Authority](#authority). |
| Operator | The operator key (MUTAV's today; may be held by a separate company, [ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md)): a hot key that runs contracts, agencies and the whole guarantee and claim cycle. Every operator registry action can be reversed by another operator action. Only `pay_claim` is irreversible, and it is bounded by the admin's caps. |
| Operator-compromise recovery | Freeze (the pauser revokes the operator), appoint a new operator, reconcile the platform's records with on-chain events, and correct with ordinary operator actions. |
| Pause | Stops only capital flows and new guarantees. Never stops claims and never traps holders' money. Only the admin unpauses. |
| Pauser | A separate key for emergencies. Can `pause` and `revoke_operator`, with no time lock. |
| Reserve admin | A Squads v4 multisig that looks after the reserve's financial health and security through ceilings: caps, coverage ratio, stress buffer, roles, accounts, the allowlist, capital fills, unpause, and, once those instructions ship, claim approvals above the per-call cap and unsolicited money. It does not judge contracts. |
| Squads | A multisig program on Solana. Its vault address is the reserve admin and, through a second multisig, the upgrade authority. |
| Time lock | The delay between approval and execution of a multisig proposal. ADR 0020 targets 5 minutes (admin) and 1 hour (upgrade) on devnet; the current test deploy runs 60 s and 120 s (#99 raises them). Real pilot (L1): 24 hours and 7 days. See `docs/security/baseline.md`. |
| Two-step handover | A new operator, pauser or admin key must accept its role before it takes effect, so a typo can't appoint a dead address. Operator and pauser use `propose_role` / `accept_role`; the admin uses `propose_admin` / `accept_admin`; the admin clears any pending handover with `cancel_pending`. Pending handovers expire after 72 hours, and revoking the operator clears the pending operator key (not the pending pauser key). |
| Two multisigs | The admin multisig (short time lock) and the upgrade multisig (long time lock), with the same members. |

## Registry, products and events

Terms of the layout pass (ADRs 0033–0036, accepted 2026-12-10). See [spec §3](../spec.md#3-accounts) and [§4](../spec.md#4-invariants-and-formulas).

| Term | Meaning |
|---|---|
| Reserve index | The number in a reserve's address, `["segment", index]`. Taken from `ProtocolConfig.reserve_count` by `init_reserve`, so indexes are dense, never reused and say nothing about the reserve (no country, product or agency). Reserve 0 is the pilot. |
| Sandbox | A new reserve's first state (`RESERVE_SANDBOX`): capital and claims run under its caps, but it takes no new cover until the protocol admin's `promote_reserve`. |
| Product / product version | A guarantee type on-chain (`Product`, `["product", id, version]`): its legs, the claim categories each leg may pay, the adjustment timings, the claims tail, the guarantor notice period and the end reasons. A version is immutable once created; a change is a new version, and a guarantee keeps the version it was registered under. The rental guarantee is product 1, version 1. |
| `ref_schema` | The format of a product's lease-document commitment (`refs_root`), on the product. Schema 1 is the document leaf and tree below. |
| Document leaf | One lease document as a leaf of `refs_root`: `sha256("mutav:ref:v1" ‖ doc_type ‖ revision ‖ salt ‖ sha256(document))`. The salt stays with the operator, so a leaf proves a document to whoever holds it and reveals nothing to anyone else. `amend_refs` replaces the root without a cover change. |
| Contract-signature attestation | The data format `mutav.contract-signature.v1` (129 bytes) that ties a signed contract to a guarantee: the document leaf, the guarantee's address parts, the signer roles (never names or tax ids), the signature method and a salted commitment to the e-signature evidence. The client encodes it; no attestation is issued yet. |
| Agency book | `AgencyBook`, one per agency per reserve: the agency's guarantee count, remaining cover, provisions, claims filed and claims paid, kept equal to the reserve's totals by the five instructions that write it. Lets an agency prove its list of guarantees complete without trusting the operator. Verification only: it limits nothing. |
| `agency_key` | 16 bytes that name an agency on-chain: `sha256("mutav:agency_key:v1" ‖ agency_id)[..16]`, computed off-chain from the platform's random agency id. Never a CNPJ or a name. |
| `agency_seq` | A guarantee's number within its agency's book: 0, 1, 2, … from `next_agency_seq`. A guarantee's address is `["guarantee", reserve, agency_key, agency_seq]`; a number is never reused, so the addresses `0..next_agency_seq` are every guarantee the agency ever had. |
| `event_seq` / `event_hash` | Every event of a reserve carries the next `event_seq` (gap-free, in emission order), and `VaultState.event_hash` folds each event's bytes into a running hash. A reader that replays the events and reaches the same hash has seen all of them. Protocol-level events carry `config_seq` instead. |
| Destination delay | A change of the payments account, the treasury account or the rent collector is proposed by the protocol admin and takes effect only after 48 hours (`activate_pending_destination`, permissionless). The pauser or a guardian can veto it meanwhile. |
| Destination expiry | A pending destination that is not activated within 72 hours after it became ready expires: it can no longer be activated, and a new proposal may replace it. |
| Rent collector | `ProtocolConfig.rent_collector`, the MUTAV address that receives the rent of reclaimed records. Changed only through the destination delay. Unset means reclaim refuses. |
| Reclaim | Closing a closed guarantee or a finished claim filing after the reserve's close delay, so its rent returns to the rent collector (`close_guarantee_account`, `close_claim_filing`, `withdraw_excess_rent`). Permissionless; the caller earns nothing. The record stays in events and in `closed_history_root`. Off on every reserve until the event indexer and replay test exist. |

## Solana terms

| Term | Meaning |
|---|---|
| Account | A piece of on-chain state. The program's accounts hold the reserve's configuration, state, guarantees, claims and requests. |
| ATA | Associated token account: the default token account of a wallet for a given mint. |
| Carve | Turning bytes at the front of an account's reserved space into a new field without changing the account size. |
| CPI | Cross-program invocation: one program calling another, for example the token program. |
| Instruction | A call into a program, such as `register_guarantee` or `pay_claim`. |
| Layout freeze | From the devnet deploy, v1 account layouts change only through carves or new accounts. |
| Mint | The account that defines a token, such as BRS or the reserve share. |
| PDA | Program-derived address: an address owned by a program and derived from fixed seeds. |
| Upgrade authority | The key allowed to replace the program's code. For MUTAV, the upgrade multisig vault. |
| Vault authority | The PDA that owns every reserve token account and the share mint. It signs every outbound transfer. |

## Sources

- [Specification §2 Roles and keys](../spec.md#2-roles-and-keys), [§2.2 MUTAV as fiador](../spec.md#22-mutav-as-fiador-off-chain-duties-adr-0012), [§3 Accounts](../spec.md#3-accounts), [§4 Invariants and formulas](../spec.md#4-invariants-and-formulas), [§8 Caps](../spec.md#8-caps), [§12 Open questions](../spec.md#12-open-questions)
- [Litepaper, Appendix A Glossary](../litepaper.md#a-glossary)
- Program code: [`programs/mutav/src/constants.rs`](../../programs/mutav/src/constants.rs), [`programs/mutav/src/state/`](../../programs/mutav/src/state/), [`programs/mutav/src/math.rs`](../../programs/mutav/src/math.rs), [`programs/mutav/src/coverage.rs`](../../programs/mutav/src/coverage.rs)
- Lei 8.245/91: <https://www.planalto.gov.br/ccivil_03/leis/l8245.htm>
- Código Civil: <https://www.planalto.gov.br/ccivil_03/leis/2002/l10406compilada.htm>
- Solana documentation (accounts, PDAs, CPI): <https://solana.com/docs/core>
- Squads v4: <https://github.com/Squads-Protocol/v4>

## Decisions

- [ADR 0004: NAV computed on-chain with internal accounting](../decisions/0004-onchain-nav-internal-accounting.md)
- [ADR 0005: Coverage gate scope](../decisions/0005-solvency-gate-scope.md)
- [ADR 0007: MUTAV's fee take goes directly to the treasury](../decisions/0007-fee-take-direct-to-treasury.md)
- [ADR 0008: One capital flow for everyone; FIFO deposits; pause never blocks claims](../decisions/0008-uniform-capital-flow-and-pause-scope.md)
- [ADR 0010: Partial fills at the queue head](../decisions/0010-partial-fills-at-queue-head.md)
- [ADR 0012: Guarantees aligned with a limited fiança onerosa](../decisions/0012-fianca-aligned-guarantee-lifecycle.md)
- [ADR 0015: Admin clear for the NAV-move halt](../decisions/0015-admin-clear-fulfil-halt.md)
- [ADR 0016: Coverage ratio below 1.0](../decisions/0016-coverage-ratio-below-one.md)
- [ADR 0017: BRS income intake](../decisions/0017-brs-income-intake.md)
- [ADR 0018: BRS-only pilot reserve](../decisions/0018-brs-only-pilot-reserve.md)
- [ADR 0019: v1 layout for the devnet release](../decisions/0019-v1-layout-for-the-devnet-release.md)
- [ADR 0020: Operator/admin separation and operator-compromise recovery](../decisions/0020-operator-admin-separation-and-recovery.md)
- [ADR 0021: Claims: approval, amendment and exact payment](../decisions/0021-claims-approval-amendment-exact-payment.md)
- [ADR 0022: Coverage: stress buffer and underwater reserve](../decisions/0022-coverage-stress-buffer-underwater-reserve.md) (amends 0016)
- [ADR 0023: Capital flows and exit rights](../decisions/0023-capital-flows-and-exit-rights.md)
- [ADR 0024: Unsolicited money and backstop contributions](../decisions/0024-unsolicited-money-and-backstop.md)
- [ADR 0025: Exit fallback: a cooldown exit after `max_queue_wait_secs`](../decisions/0025-exit-fallback-cooldown-exit.md)
- [ADR 0026: Program simplification for the freeze](../decisions/0026-program-simplification-for-the-freeze.md)
- [ADR 0027: Multi-asset adapters, liquidity floor and rebalancing](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) (proposed; guardian emergency actions decided)
- [ADR 0041: Multi-asset reserves by default](../decisions/0041-multi-asset-reserves-by-default.md)
- [ADR 0028: Pilot parameters](../decisions/0028-pilot-parameters.md)
- [ADR 0029: Claims and capital rules in the program](../decisions/0029-claims-and-capital-rules-in-the-program.md)
- [ADR 0030: The admin's cancel parks the request](../decisions/0030-admin-cancel-parks-the-request.md)
