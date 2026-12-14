# Governance and keys

The core security rule is the split between the operator and the reserve admin. The operator holds the information about contracts and runs the guarantee and claim cycle. The reserve admin looks after the reserve's financial health and security through ceilings, and does not judge contracts. They may be separate companies.

> **Since the layout pass (merged 2026-12-10):** this page describes the deployed devnet binary (`v1.0.0-devnet`, layout v1). The program on `main` replaces `VaultConfig` with a `ProtocolConfig` and one `ReserveConfig` per reserve, and adds products, agency books, closable records and delayed config changes ([ADRs 0033–0036 and 0038](../meta/decisions.md#architecture-decision-records)). Until this page is rewritten, the [specification](../spec.md) is the reference for that program.

This page describes the Solana implementation. The chain-neutral roles, the security levels every deployment must meet, and the Solana conformance table are in the [authority model and security baseline](baseline.md) (proposed, [ADR 0031](../decisions/0031-chain-neutral-authority-model-and-security-levels.md)).

## Roles

| Role | Holder | May do | Cannot do |
|---|---|---|---|
| **Reserve admin** | Admin multisig vault (Squads v4, short time lock) | Set caps, coverage ratio, stress buffer and other config (sparse `set_config`, at most 16 params, no field twice); propose roles (`propose_role`) and a new admin (`propose_admin`), and cancel a pending handover (`cancel_pending`); fill empty guardian slots at once (`set_guardians`); remove or replace a guardian, or remove the pauser, through `propose_config_change` after the config delay (audit #5 NEW-P2-1); set the payments account, the treasury account and the allowlist root; fill the deposit and redemption queues (with `nav_bounds`); park a pending deposit or redemption so the queue moves on, for the owner to collect ([ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)); clear a NAV halt (with `nav_bounds`); pause and unpause; revoke the operator; approve claim amounts above the per-call cap (`approve_claim`); classify, book and return unsolicited money, and book backstop money (`classify_unsolicited`, `book_unsolicited`, `return_unsolicited`). After the first adapter upgrade, it also moves assets between the reserve and adapters ([ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md)). | Register or close guarantees; file or pay claims (and, later, reinstate, amend or re-file). |
| **Program upgrade authority** | Upgrade multisig vault (Squads v4, long time lock), same members as the admin multisig | Sign `initialize` and program upgrades. | Anything inside the reserve. It is not `VaultConfig.admin`. |
| **Operator** | Hot key | Register and close (RELEASED or VOID) guarantees; book guarantee fees (`contribute_fees`) and issuer income (`sweep_income`); file and pay claims; record settlement (`settle_payout`). Later: reinstate guarantees, amend (an amendment to 0 withdraws the filing) and re-file claims. | Move money anywhere except a claim payment to the payments account; change caps or roles; fill queues; book unsolicited money. |
| **Pauser** | Separate key | `pause` and `revoke_operator`, with no time lock. After the first adapter upgrade, also the risk-reducing adapter actions listed for guardians. | Unpause, appoint, change config. The admin removes it through `propose_config_change` (`RevokePauser`), after the config delay; the pauser may not veto its own removal. |
| **Guardians** | Up to 3 keys, set by the admin in one step with `set_guardians` | `pause`. After the first adapter upgrade, also `disable_adapter`, `impair_adapter` (the haircut can only rise) and `emergency_deallocate` (impaired adapters only, proceeds pinned to `reserve`). | Revoke, unpause, lower a haircut, raise a limit, or move value anywhere except back into `reserve`. |
| **Capital provider** | Own wallet | Request deposits (allowlisted with `Eligibility::Merkle`), request redemptions (open to holders: the allowlist is checked only when the debited share account is empty), cancel, claim. | Act for another wallet. Delegates are never used. |
| **Anyone** | Any signer | `refresh`, `advance_queue_head`, `skim`. These need no judgment and move no tracked money. | Book or return money. |

The full instruction-by-role matrix is in the [specification](../spec.md#2-roles-and-keys) and the technical reference.

### Why the split matters

The operator key is a hot key. The design limits what it can do on its own:

- Registry actions are reversible by another operator action: `register_guarantee` by `close_guarantee(VOID)`. With Wave 2, also a close by `reinstate_guarantee` (within `max_reinstate_age`), `file_claim` by `amend_claim(0)`, which sets the filing to `WITHDRAWN`, and an amount by another `amend_claim`. Until then a fake filing stays provisioned and is never paid.
- Only `pay_claim` is irreversible. It pays only to MUTAV's payments account, exactly the filing's provision, within the admin's per-call cap and the cap per rolling 31-day window (R$15k and R$20k on devnet and the pilot, [ADR 0028](../decisions/0028-pilot-parameters.md)). A larger payment needs an admin `approve_claim` for that exact amount, through the time lock; MUTAV may pay bank-first meanwhile.
- Queue fills are admin actions and carry admin-set `nav_bounds`, so an operator change to the registry cannot move value through a fill.

The maximum financial loss from a compromised operator is therefore the admin-set claim caps.

## Multisigs and time locks

Two Squads v4 multisigs with the same members hold authority.

| Multisig | Holds | Devnet time lock | Real pilot time lock |
|---|---|---|---|
| Admin multisig | `VaultConfig.admin` | 5 minutes | 24 hours |
| Upgrade multisig | Program upgrade authority | 1 hour | 7 days |

Rules:

- Every admin action is time-locked, the admin's own `pause` included; the pauser and guardians pause without delay, and the pauser's `revoke_operator` is immediate. The Squads time lock counts from approval.
- Both multisigs have no config authority, so members, threshold and time lock change only through their own proposals.
- Members approve, reject, cancel and execute proposals in the Squads app, never in the pilot app's `/admin` (audit #2, NEW-R3-1 and NEW-R3-2; founder decision 2026-10-29). No member approves a proposal before checking it on their own machine with `bun run verify-proposal` ([Verify a proposal](verify-proposal.md)) and seeing `MATCH`. `/admin` composes proposals and shows them decoded, read-only, with every argument open (Squads config actions included), as a cross-check from the same origin that built them, not as proof. `pause` and `revoke_operator` stay one click in `/admin`: they only reduce authority. In-app approval exists only in localnet builds, for the demo and the e2e.
- `/admin` never asks a wallet to sign an admin-multisig action (#152); role keys (the pauser, guardians, a proposed key) and permissionless calls sign from the connected wallet (Julia 2026-12-10). For admin actions it exports the vault transaction, and a member creates the proposal by importing it into the Squads app. When a member creates a proposal, the wallet preview must show only `vault_transaction_create` and `proposal_create` (a Squads config change made elsewhere: `config_transaction_create` and `proposal_create`). Refuse to sign anything else: an approval, an execute or any other instruction in a create means the bytes are not what this app composes off localnet. The wallet cannot show what the vault transaction holds; `bun run verify-proposal` checks that before anyone approves.
- The deploy scripts check the exact member set, the exact threshold, that the multisig account is owned by Squads v4, and that the time lock meets the agreed floor (300 s and 3,600 s on devnet).
- Before approving any proposal, each member runs [`verify-proposal`](verify-proposal.md) on their own machine against an intent file merged before the proposal was created, approves only on `MATCH`, and approves from a second interface (never the one that composed it). Members never sign with a durable nonce.
- Every proposal follows the [signing ceremony](signing-ceremony.md): the intent is committed first, each member verifies the proposal on their own machine, and approvals come from different interfaces.
- The [governance watch](governance-watch.md) checks both multisigs, the program, the config PDA, durable nonces on member keys and reserve outflows every 6 hours against `governance/expected-state.<cluster>.json`, and mails any difference. It covers time locks longer than about 6 hours.
- On devnet the multisigs are 2-of-2, with two devnet wallets standing in for the founders. Hardware-held keys replace the stand-ins before real money.
- Once the exit fallback is built, the upgrade time lock is at least its maximum queue wait (7 days and 7 days on the real pilot), so holders can leave before an upgrade they disagree with takes effect. `max_queue_wait_secs` ships at 0. See [Known limitations](known-limitations.md) for when the exit fallback is built.

```mermaid
flowchart TB
    M1["Member key 1"] & M2["Member key 2"] --> AM["Admin multisig<br/>short time lock"]
    M1 & M2 --> UM["Upgrade multisig<br/>long time lock"]
    AM -->|"VaultConfig.admin"| CFG["VaultConfig"]
    UM -->|"upgrade authority"| PRG["mutav program"]
    AM -->|"propose_role"| PEND["pending operator / pauser<br/>(72 h expiry)"]
    PEND -->|"accept_role (new key signs)"| CFG
    AM -->|"propose_admin, cancel_pending,<br/>set_guardians, revoke_pauser"| CFG
    PK["Pauser key"] -->|"pause, revoke_operator"| CFG
    GK["Guardian keys (up to 3)"] -->|"pause"| CFG
```

## Role changes

| Change | How | Notes |
|---|---|---|
| Operator or pauser | Admin `propose_role(role, key)`, then the new key signs `accept_role(role)`. | A typo can never appoint a dead address. Each role has its own pending key, which expires 72 hours after the proposal (`HandoverExpired`; nothing pending is `NoPendingHandover`). A second proposal while one waits fails with `HandoverPending`. Acceptance re-checks that the roles are distinct and not the default key. |
| Reserve admin | Admin `propose_admin(key)`, then the new admin signs `accept_admin`. | Its own pending key and 72-hour expiry. Acceptance clears the pending operator and pauser handovers the old admin proposed. Squads members are rotated through a Squads proposal while both old and new keys are live. |
| Cancel a handover | Admin `cancel_pending(role)`. | Clears the pending key for that role (operator, pauser or admin). |
| Remove the operator | Pauser or admin `revoke_operator`. | Immediate. Sets the operator to the default key and clears the pending operator key. The pending pauser is left alone, so a doubtful pauser cannot cancel its own replacement. |
| Remove the pauser | Admin `propose_config_change` with a lone `RevokePauser` param (audit #5 NEW-P2-1). | After the config delay; the admin or a guardian may veto, the pauser may not. Activation sets the pauser to the default key and clears the pending pauser key. `revoke_pauser` only clears a pending pauser. Appoint a guardian first if fewer than two vetoers besides the admin would remain. |
| Guardians | Admin `set_guardians([key; 3])` sets all three slots in one step; the guardian does not accept. | The default key empties a slot. A repeated key or any current role key (admin, operator, pauser) is refused with `RolesNotDistinct`. A mistyped guardian costs nothing the admin cannot fix in the next proposal. |
| Payments account | Admin `set_payments_account`. | BRS mint, distinct from the treasury, not owned by the operator, the capital wallet or the vault authority. |
| Treasury account | Admin `set_treasury_account`. | The token account is inspected; it may not be owned by the operator. |

All roles are distinct keys. The operator and pauser can never equal the admin or each other.

## Program-owned authority

| Authority | Holder | Purpose |
|---|---|---|
| Vault authority | PDA `["authority", config]`, no data | Owns every reserve token account. Mint and freeze authority of the share mint. Never passed into an adapter CPI. |
| Share mint authority | Vault authority PDA | Mints only in `claim_shares`. |
| Share freeze authority | Vault authority PDA | Unused in v1. Kept so share transfers can be restricted later without a new mint. |

The reserve's BRS is split across separate token accounts (`reserve`, `pending_deposits`, `pending_redemptions`, `claims`, `unsolicited`, plus the income inbox), so one freeze does not trap every balance.

## External authorities

| Authority | Holder | What it can do |
|---|---|---|
| BRS mint authority | The issuer's minting program | Mint BRS. |
| BRS freeze authority | A single issuer key | Freeze any BRS account, the reserve's included. See [Incident response](incident-response.md#frozen-reserve). |

This trust in the issuer is disclosed, not hidden. The single-key freeze authority is acceptable for devnet and is raised with the issuer before mainnet.

## Where keys live

No signing key exists in the program, the client or the pilot app.

| Surface | Rule | How it is checked |
|---|---|---|
| Program | Holds no keys. Authority comes from signers and PDAs. | Review. |
| TypeScript client (`@mutav-finance/mutav-protocol-solana`) | Composes instructions and reads accounts. Never signs. | [`scripts/check-no-keys.sh`](../../scripts/check-no-keys.sh) runs in CI. |
| Pilot app | The connected wallet signs. The server composes unsigned transactions. On devnet, transactions are sent through the wallet; the relay runs only on localnet and only forwards fully signed transactions. | Code review and app tests. |
| Deploy scripts | Only `deploy.ts` takes keypair paths. Keys inside the repository are refused. | Script tests. |
| Repository | No keypair files. `*.json` keypairs are gitignored. | [`SECURITY.md`](../../SECURITY.md) treats a committed key as a vulnerability. |

| Key | Devnet | Later |
|---|---|---|
| Operator | A keypair generated at deploy, stored outside the repository with owner-only file permissions, used by hand from the operator console. | A KMS-backed key in the MUTAV platform (`mutav-app`), used from Convex actions. |
| Pauser | A separate keypair generated at deploy, stored outside the repository. | Set at deploy for the real pilot. |
| Guardian | One key held by a founder, separate from the pauser. | An automated monitor may hold a guardian key. |
| Admin and upgrade members | Two devnet wallets standing in for the founders. | Hardware-held founder keys. |
| Program keypair | Outside the repository. | Same. |

## Sources

- [Specification §2 Roles and keys](../spec.md#2-roles-and-keys), [§2.1 Money flows](../spec.md#21-three-separate-mutav-money-flows-adr-0009-and-issuer-income-adr-0017), [§3.3 Vault authority and token accounts](../spec.md#33-vault-authority-and-token-accounts)
- [Specification §14.5 Upgrade runbook](../spec.md#145-upgrade-runbook)
- [Verify a proposal before you approve it](verify-proposal.md)
- [`SECURITY.md`](../../SECURITY.md), [`CLAUDE.md`](../../CLAUDE.md) (no signing-key code)
- [`scripts/check-no-keys.sh`](../../scripts/check-no-keys.sh), [`scripts/devnet/`](../../scripts/devnet/)
- [`scripts/governance/`](../../scripts/governance/), [`governance/expected-state.devnet.json`](../../governance/expected-state.devnet.json)
- Code: [`programs/mutav/src/instructions/admin/`](../../programs/mutav/src/instructions/admin/), [`programs/mutav/src/state/config.rs`](../../programs/mutav/src/state/config.rs)
- Technical reference §2.5 and §3, devnet release design (branch `docs/protocol-reference`, PR #32)
- Role instructions: [`programs/mutav/src/instructions/admin/roles.rs`](../../programs/mutav/src/instructions/admin/roles.rs), [`revoke_operator.rs`](../../programs/mutav/src/instructions/admin/revoke_operator.rs)
- [Squads v4 documentation](https://docs.squads.so/)

## Decisions

- [ADR 0002: One core program plus adapter programs with capped sub-authorities](../decisions/0002-core-program-and-capped-adapters.md)
- [ADR 0003: Claim payments operated by MUTAV through a whitelisted payments account](../decisions/0003-payments-operated-by-mutav.md)
- [ADR 0009: Separate MUTAV money flows](../decisions/0009-separate-mutav-money-flows.md)
- [ADR 0020: Operator/admin separation and operator-compromise recovery](../decisions/0020-operator-admin-separation-and-recovery.md)
- [ADR 0021: Claims: approval, amendment and exact payment](../decisions/0021-claims-approval-amendment-exact-payment.md)
- [ADR 0028: Pilot parameters](../decisions/0028-pilot-parameters.md)
- [ADR 0025: Exit fallback: a cooldown exit after `max_queue_wait_secs`](../decisions/0025-exit-fallback-cooldown-exit.md)
- [ADR 0026: Program simplification for the freeze](../decisions/0026-program-simplification-for-the-freeze.md)
- [ADR 0027: Multi-asset adapters, liquidity floor and rebalancing](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) (Proposed; who moves assets and the emergency path are decided)
