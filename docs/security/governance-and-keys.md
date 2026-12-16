# Governance and keys

This page is the authority map of the MUTAV reserve program on Solana. It says which role may sign which instruction, which changes wait a delay, and who can veto each pending change. It is for auditors, multisig members and anyone who checks the roles on chain.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

Checked against the program of [#211](https://github.com/mutav-finance/mutav-protocol-solana/pull/211) at `4014cfb`: the 70 instructions in [`lib.rs`](../../programs/mutav/src/lib.rs) and the signer check in each handler.

Related pages:

- The same roles without chain terms, and the security levels L0 to L2 a deployment must meet: [Authority model and security baseline](baseline.md) ([ADR 0031](../decisions/0031-chain-neutral-authority-model-and-security-levels.md), still Proposed).
- What a lost key can cost: [Roles and trust](../architecture/roles-and-trust.md).
- Every instruction with its accounts, events and errors: [Program reference](../technical-resources/program-reference.md).

## The core rule

The operator and the protocol admin are separate ([ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md)).

- The **operator** holds the contract facts. It registers guarantees and files and pays claims.
- The **protocol admin** looks after the reserve's financial health through limits. It does not judge a contract and cannot register a guarantee or pay a claim.

All role keys are distinct. The program refuses a key that would hold two roles (`RolesNotDistinct`), and a key that was ever an operator can never take a protocol role (the permanent `OperatorKey` marker account).

## Roles

| Role | Where the key is recorded | May sign |
|---|---|---|
| **Upgrade authority** | The program's upgrade authority. A Squads v4 multisig vault. | Program upgrades, and `initialize_protocol` (once). It holds no role inside a reserve. |
| **Protocol admin** | `ProtocolConfig.admin`. A second Squads v4 multisig vault. One for every reserve. | See [What the protocol admin signs](#what-the-protocol-admin-signs). |
| **Operator** | `ReserveConfig.operator`. One per reserve. | `open_agency_book`, `register_guarantee`, `adjust_cover`, `cancel_cover_adjustment`, `record_liability_end`, `amend_refs`, `close_guarantee`, `file_claim`, `pay_claim`, `settle_payout`, `record_late_settlement`, `contribute_fees`, `sweep_income`. |
| **Pauser** | `ProtocolConfig.pauser`. One key. | `pause` and `revoke_operator`, at once. The vetoes: `cancel_config_change`, `cancel_pending_destination`, `cancel_pending` of a protocol-admin handover, `veto_approval`, `cancel_cover_adjustment`, `retire_product`. Also `mark_down_external`, which only lowers what an external slot counts. |
| **Guardians** | `ProtocolConfig.guardians`. Up to 3 keys. | `pause` and `revoke_operator` ([ADR 0044](../decisions/0044-guardians-may-revoke-the-operator.md)), at once. The same vetoes as the pauser, plus `cancel_pending_operator`, and `mark_down_external`. |
| **Proposed key** | The pending key of a handover. | `accept_admin`, `accept_role` (pauser only), `accept_operator`. |
| **Capital provider** | Its own wallet. | `request_deposit`, `cancel_deposit`, `claim_shares`, `request_redeem`, `cancel_redeem`, `claim_assets`, for its own requests only. |
| **Custody authority** | The token authority of the external slot's pinned custody account. Not a protocol role. | `return_from_custody`, which sends the settlement asset back to the reserve. |
| **Anyone** | No role. | `refresh`, `advance_queue_head`, `skim`, `activate_config_change`, `activate_pending_destination`, `finalize_cover_adjustment`, `close_claim_filing`, `close_guarantee_account`, `withdraw_excess_rent`. Also `cancel_config_change` once the pending change has expired. |

This table groups the [signer matrix](../technical-resources/program-reference.md#signer-matrix), which is the list of record for the signer of each instruction.

Notes on the table:

- Neither the pauser nor a guardian can unpause, appoint a key, or change a limit. The one value either can change is the external slot's markdown, and only upwards.
- The operator moves money in two ways only: a claim payment to the reserve's payments account, and the fee take to the treasury account inside `contribute_fees`.
- The instructions that anyone may call move no tracked reserve money. `skim` moves untracked surplus into the reserve's own `unsolicited` account. The three record-reclaim instructions send rent only to the protocol's rent collector.
- `ReserveConfig.reserve_admin` is written as zero and read by no instruction. There is one protocol admin.

### What the protocol admin signs

| Area | Instructions |
|---|---|
| Reserves and products | `init_reserve` (a new reserve starts in a sandbox), `promote_reserve`, `create_product`, `activate_product`, `retire_product` |
| Configuration | `set_protocol_config`, `set_reserve_config`, `propose_config_change`, `cancel_config_change`, `set_agency_exposure_limit`, `set_allowlist_root` |
| Destinations | `propose_destination`, `cancel_pending_destination` |
| Roles | `propose_admin`, `propose_role`, `propose_operator`, `cancel_pending`, `cancel_pending_operator`, `set_guardians`, `revoke_pauser`, `revoke_operator`, `pause`, `unpause` |
| Claims | `approve_claim`, `withdraw_filing` |
| Capital queues | `fulfil_deposits`, `fulfil_redeems`, `clear_fulfil_halt`; `cancel_deposit` and `cancel_redeem` on any owner's pending request, which only parks it for the owner to collect ([ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)) |
| Unsolicited money | `classify_unsolicited`, `book_unsolicited` (kinds `UNSOLICITED` and `BACKSTOP`), `return_unsolicited` |
| External holdings slot (inert until its parameters are set) | `add_external_slot`, `set_external_bounds`, `post_external_value`, `mark_down_external`, `move_to_custody` |

The protocol admin cannot register or close a guarantee, file or pay a claim, or send reserve money anywhere outside the program's fixed destinations.

Protocol-admin instructions refuse a transaction that uses a durable nonce (`DurableNonceRefused`, [ADR 0034](../decisions/0034-role-split-hardening.md) decision 3). The exact list is the **N** list in [spec section 5](../spec.md#5-instructions). Four instructions that only reduce risk or drop a pending change are not on it: `pause`, `revoke_operator`, `mark_down_external` and `cancel_config_change`.

## The two multisigs

Two Squads v4 multisigs hold the top authorities. Their thresholds, members and time locks are Squads settings, readable on chain. The program does not check them.

| Multisig | Holds | Time-lock floor, test deployments | Time lock, real pilot and mainnet |
|---|---|---|---|
| Protocol admin multisig | `ProtocolConfig.admin` | 300 s | 24 hours |
| Upgrade multisig | The program's upgrade authority | 3,600 s | 7 days |

The floors and the pilot values come from [ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md). The values a deployment runs are in its deployment record; see [Status](../status.md#what-runs-where).

Rules:

- Every protocol-admin action waits the Squads time lock, the protocol admin's own `pause` included. The time lock counts from approval. The pauser and the guardians act with no time lock.
- Neither multisig has a config authority, so its members, threshold and time lock change only through its own proposals.
- A proposal is approved only after the member-side check in [Verify a proposal](verify-proposal.md), which is the one home of the signing rules. The ordered steps are in the [signing ceremony](signing-ceremony.md).
- The pilot app's `/admin` is read-only for protocol-admin actions. It exports a proposal for the Squads app and never asks a wallet to sign one, except on localnet builds (#152; founder decision, 2026-12-10). Role keys (the pauser, a guardian, a proposed key) and permissionless calls sign from the connected wallet.
- The deploy scripts, `verify-proposal` and the [governance watch](governance-watch.md) check both multisigs: owned by Squads v4, the exact member set and threshold, no config authority, and a time lock at or above the floor.

Requirements by security level ([baseline](baseline.md#security-levels)):

| | L0, test deployments | L1, capped pilot on mainnet |
|---|---|---|
| Multisig members | A threshold multisig, 2-of-2, stand-in keys allowed | Every member key on a hardware wallet, each held by a different person |
| Time locks | At or above the floors | At least 24 hours and 7 days |
| Operator key | A key file kept outside the repository | A key in a KMS (key management service), used only by the operator service |
| Vetoers | A pauser and at least one guardian | A pauser and at least two guardians |

Custody detail beyond these requirements is available in a due-diligence pack on request.

The exit fallback of [ADR 0025](../decisions/0025-exit-fallback-cooldown-exit.md) is not built ([Known limitations](known-limitations.md#deferred-features)). Once it is, the upgrade time lock must be at least its longest queue wait, so holders can leave before an upgrade takes effect.

## Delayed changes and who can veto them

Beyond the Squads time locks, the program itself delays every change that loosens a limit or moves authority. A tightening applies at once.

"Config delay" below is `max(ProtocolConfig.config_delay_secs, MIN_CONFIG_DELAY_SECS)`: default 48 hours, floor 24 hours, ceiling 30 days. A vetoer is the pauser or a guardian.

| Pending change | Starts with | Program delay | Takes effect by | Expires | Who can cancel, with which instruction |
|---|---|---|---|---|---|
| Loosening of a protocol or reserve setting, a higher agency exposure limit, removing or replacing a guardian, removing the pauser, a raise of the external slot's value, looser external bounds, a lower external markdown | `propose_config_change` (protocol admin) | Config delay | `activate_config_change` (anyone) | 72 hours after it is ready | `cancel_config_change`: the protocol admin or a vetoer. A key the change removes cannot cancel it (`CannotVetoOwnRemoval`). Anyone clears an expired one. |
| New payments, treasury, rent-collector or compliance account, or a new custody account of an external slot | `propose_destination` (protocol admin) | 48 hours (`DESTINATION_DELAY_SECS`) | `activate_pending_destination` (anyone) | 72 hours after it is ready | `cancel_pending_destination`: the protocol admin or a vetoer. |
| Protocol-admin handover | `propose_admin` (protocol admin) | 24 hours (`ADMIN_HANDOVER_DELAY_SECS`) | `accept_admin` (the new key) | 72 hours after it is ready | `cancel_pending(ROLE_ADMIN)`: the protocol admin or a vetoer. |
| Operator handover | `propose_operator` (protocol admin) | Config delay | `accept_operator` (the new key) | 72 hours after it is ready | `cancel_pending_operator`: the protocol admin or a guardian, never the pauser. `revoke_operator` (pauser, guardian or protocol admin) also clears it. |
| Claim approval whose payment would not fit the 31-day claim window | `approve_claim` (protocol admin) | Config delay, counted from `approved_at` | `pay_claim` (operator) | None | `veto_approval`: a vetoer. The filing stays filed; a new approval restarts the delay. |
| Cover adjustment | `adjust_cover` (operator) | The product's `adjust_delay_secs`, at least 24 hours | `finalize_cover_adjustment` (anyone) | The product's `adjust_proposal_lifetime_secs` after the proposal | `cancel_cover_adjustment`: the operator or a vetoer. |
| Product draft | `create_product` (protocol admin) | Config delay, counted from the draft's creation | `activate_product` (protocol admin) | None | `retire_product`: the protocol admin or a vetoer. A retired product cannot be activated. |
| Pauser appointment into an empty seat | `propose_role(ROLE_PAUSER)` (protocol admin) | None | `accept_role` (the new key) | 72 hours after the proposal | `cancel_pending(ROLE_PAUSER)` or `revoke_pauser`: the protocol admin only. |

Details:

- **Configuration** ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 7). `set_protocol_config` and `set_reserve_config` apply a tightening at once and refuse a loosening (`LooseningNeedsDelay`). One change may be pending per target, with at most 8 parameters. A change that removes or replaces a vetoer must stand alone in its proposal (`VetoerChangeMustStandAlone`). Which direction is a loosening for each setting is in [Configuration and reference](../technical-resources/configuration-and-reference.md).
- **Claim approvals** ([ADR 0039](../decisions/0039-approved-claim-payments-skip-the-automatic-claim-cap.md)). A payment above `max_claim_per_call` needs the protocol admin's `approve_claim` of the exact amount. So does any claim filed within 60 days of the guarantee's registration or of a cover adjustment. An approved payment that fits the 31-day claim window pays as soon as the approval exists. One that would not fit pays only after the delay in the table. Nobody raises a cap to pay a large claim.
- **Operator handover** ([ADR 0040](../decisions/0040-accept-operator-waits-the-config-delay.md)). The pauser cannot cancel a pending operator with `cancel_pending_operator`, because it already clears one with `revoke_operator`.
- **Protocol-admin handover.** `accept_admin` clears a pending pauser proposal of the old protocol admin. Its other pending items stay: operators, config changes, destinations, product drafts and claim approvals. Cancel them right after the handover ([runbook](incident-response.md#after-a-protocol-admin-handover)).
- **Pauser.** `propose_role` and `accept_role` accept `ROLE_PAUSER` only, and `propose_role` is refused while a pauser is set. Replacing a pauser is the delayed removal in the first row (`RevokePauser`), then a new appointment. `revoke_pauser` only clears a pending pauser.
- **Guardians.** `set_guardians` fills empty slots at once. Removing or replacing a set guardian is a delayed config change. The default key marks an empty slot.
- **Not delayed by the program:** `promote_reserve`, `set_allowlist_root` and `unpause` take effect at once, after the Squads time lock only. This is accepted and watched ([Known limitations](known-limitations.md)).
- **Two vetoers.** The program cannot know its cluster, so "at least two vetoers besides the protocol admin" is checked off chain by the deploy scripts, `verify-proposal` and the governance watch, not by the program. Appoint a replacement before proposing a removal ([Incident response](incident-response.md#rotating-a-vetoer)).
- **Test builds.** The `short-delays` build shortens the config delay, the destination delay and the protocol-admin handover delay to 60 s. It is for localnet and devnet only ([Status](../status.md#what-runs-where)).

## Program-owned authorities

| Authority | Holder | Purpose |
|---|---|---|
| Vault authority | A PDA with no data, seeds `["authority", reserve_config]`. One per reserve. | Owns every token account of the reserve. It is the mint authority and the freeze authority of the share mint. |
| Share mint authority | The vault authority PDA | Shares are minted in two places only: `claim_shares`, for a filled deposit, and `init_reserve`, for the locked minimum shares ([ADR 0038](../decisions/0038-pre-audit-gate-hardening-in-the-layout-pass.md) decision 1). |
| Share freeze authority | The vault authority PDA | Not used by any instruction. |

The seed component is the key of the reserve's `ReserveConfig` account, so each reserve has its own vault authority.

A reserve's BRS sits in separate token accounts (`reserve`, `pending_deposits`, `claims`, `unsolicited`, and the income inbox), and escrowed shares in `pending_redemptions`. One frozen account does not trap every balance.

## External authorities

| Authority | Holder | What it can do |
|---|---|---|
| BRS mint authority | The issuer | Mint BRS. |
| BRS freeze authority | The issuer | Freeze any BRS account, a reserve's included. See [Incident response](incident-response.md#frozen-reserve). |

This trust in the issuer is disclosed. The baseline requires it to be raised with the issuer before L1.

## No keys in the repository

No signing key exists in the program, the client or the pilot app.

| Surface | Rule | How it is checked |
|---|---|---|
| Program | Holds no keys. Authority comes from signers and PDAs. | Review. |
| TypeScript client (`@mutav-finance/mutav-protocol-solana`) | Composes instructions and reads accounts. Never signs. | [`scripts/check-no-keys.sh`](../../scripts/check-no-keys.sh) runs in CI. |
| Pilot app | The connected wallet signs. The server composes unsigned transactions and relays only fully signed ones. | The same CI check, code review and app tests. |
| Scripts | Compose proposals and read the chain. Only the deploy script passes key file paths to the Solana CLI, and it refuses a key file inside the repository. | The same CI check and the script tests. |
| Repository | No key files. `*.json` keypairs are gitignored. | [`SECURITY.md`](../../SECURITY.md) treats a committed key as a vulnerability. |

## Sources

- [Specification section 2, Roles and keys](../spec.md#2-roles-and-keys) and [section 5.1](../spec.md#51-protocol-reserves-products-and-roles)
- Code: [`instructions/admin/roles.rs`](../../programs/mutav/src/instructions/admin/roles.rs), [`config_change.rs`](../../programs/mutav/src/instructions/admin/config_change.rs), [`destinations.rs`](../../programs/mutav/src/instructions/admin/destinations.rs), [`veto_approval.rs`](../../programs/mutav/src/instructions/admin/veto_approval.rs), [`products.rs`](../../programs/mutav/src/instructions/admin/products.rs)
- Code: [`state/protocol.rs`](../../programs/mutav/src/state/protocol.rs) (`can_pause`, `can_veto`, `is_guardian`), [`constants.rs`](../../programs/mutav/src/constants.rs) (the delays)
