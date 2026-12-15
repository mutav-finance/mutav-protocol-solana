# Authority model and security baseline (chain-neutral)

This page sets one authority model and one security baseline for every MUTAV deployment, whatever the chain. It names the roles without chain terms, sets three security levels (L0 to L2), and gives each chain a conformance table that maps every requirement to a mechanism on that chain. It is for auditors, partners and anyone who adds a chain.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

**This page is Proposed, not accepted.** It was drafted on 2026-10-25 and is proposed in [ADR 0031](../decisions/0031-chain-neutral-authority-model-and-security-levels.md), which is still Proposed. It becomes binding when ADR 0031 is accepted, before the real Solana deploy ([#91](https://github.com/mutav-finance/mutav-protocol-solana/issues/91)).

The audit package relies on two parts of it:

- the role definitions under [Roles](#roles), which the [threat model](audit-package/threat-model.md) applies to the program;
- the [L1 requirements](#l1-capped-pilot-on-mainnet), which the [audit scope](audit-package/scope.md) names as the bar for a mainnet deployment.

Items marked **(proposed)** go beyond a decision already recorded in the spec or an accepted ADR. Everything else restates the [specification, section 2](../spec.md#2-roles-and-keys) and the accepted ADRs. [Governance and keys](governance-and-keys.md) is the map of what is built on Solana.

## The rule

A deployment on any chain may hold the capital of a level only once that chain's conformance table is fully green for that level. Any exception at L1 or L2 needs an ADR that names the requirement, the reason, the compensating control and the date it ends. At L0 an exception is recorded in the deployment record (`deployments/<cluster>.json`) **(proposed)**. A test time lock below the floor is such an exception ([Status](../status.md#what-runs-where)).

## Roles

The model has five on-chain roles and one off-chain layer. A role is a power over the reserve program; a key or account holds it. Distinct roles are held by distinct keys, and the program refuses a key that would hold two of them.

### Protocol admin

Looks after the reserve's financial health and security through ceilings. It never judges a single contract ([ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md)).

| May | Must never |
|---|---|
| Create reserves and products, and promote a reserve out of its sandbox | Register or close guarantees, file or pay claims |
| Set the limits: reserve cap, per-guarantee cap, claim caps per call and per window, request minimum and maximum, coverage ratio, stress buffer, NAV-move guard, fee take. A tightening applies at once; a loosening waits the config delay and can be vetoed. (The queue wait and the reinstatement age are fields with value 0; no feature uses them) | Loosen a limit at once |
| Propose a new operator, pauser or protocol admin and cancel a pending handover. The new key accepts within 72 hours; a new operator and a new protocol admin wait a delay first | Act without its time lock. Every protocol-admin action waits it out, its own pause included |
| Fill an empty guardian slot, or appoint a pauser into an empty seat, in one step; remove or replace a guardian or the pauser only after the config delay, vetoable by the other vetoers but not by the key being removed (audit #5 NEW-P2-1) | Move reserve money to any destination outside the program's fixed list |
| Propose a new payments, treasury, rent-collector, compliance or external custody account, which takes effect after a 48-hour delay and can be vetoed; set the capital-provider allowlist | Change program code. That is the upgrade authority |
| Fill the deposit and redemption queues within NAV bounds it sets; park a pending request for its owner to collect; clear a NAV halt | Be held by a single key at L1 or above |
| Pause and unpause; revoke the operator | Sign anything it has not decoded, or pre-sign a transaction that stays valid for later use (the Drift lesson, [litepaper §6](../litepaper.md#6-governance-and-separation-of-powers)) |
| Approve the exact amount of a claim above the per-call cap; withdraw a claim filing | |
| Book and return unsolicited money and book MUTAV's backstop. Built, and inert until its limits are set: post the value of one capped portion held outside the program, and move reserve money to its one fixed custody account ([ADR 0043](../decisions/0043-external-holdings-slot.md)). Not built: moving assets between the reserve and an adapter ([ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md), Proposed) | |

### Upgrade authority

Replaces the program's code. It is a separate authority from the protocol admin, with a longer time lock, so code changes only after public notice.

| May | Must never |
|---|---|
| Deploy and upgrade the program; sign its initialisation | Hold the protocol-admin role or any role inside the reserve |
| | Upgrade to a build whose hash does not match a published, reproducible build of a tagged commit |
| | Take effect sooner than its time lock; once the exit fallback is built, sooner than the longest queue wait, so holders can leave first ([governance](governance-and-keys.md#the-two-multisigs)) |
| | Be held by a single key at L1 or above |

### Operator

Runs contracts, agencies and the guarantee and claim cycle. It holds the contract facts. It may be held by a separate company from the protocol admin ([ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md)).

| May | Must never |
|---|---|
| Open agency books; register guarantees; propose a cover adjustment; record a liability end; amend references; close guarantees | Move money anywhere except a claim payment to the payments account and the fee take to the treasury |
| Book guarantee fees and issuer income | Change limits, roles, money accounts or the allowlist |
| File and pay claims, within the claim caps per call and per window; record settlement | Fill capital queues or book unsolicited money |
| | Own the payments or treasury account |
| | Pay above the per-call cap without the protocol admin's approval of the exact amount |
| | Be held as a plain key file or used by hand at L1 or above **(proposed; the spec already places it in a KMS)** |

Not every registry action can be undone. A false registration is voided by the operator (`close_guarantee` with reason VOID). A false claim filing is withdrawn by the protocol admin (`withdraw_filing`), and the operator files again under a new notice reference. A close is final. `amend_claim`, `refile_claim` and `reinstate_guarantee` are deferred, with none planned ([Known limitations](known-limitations.md#deferred-features)). A claim payment is irreversible, so the money a lost operator key can take is bounded by the claim caps the protocol admin sets.

**Single-registrant assumption.** The pilot platform holds an offer's required coverage off-chain for a hold period before signatures (mutav-app ADR 0010). That is sound only because one operator is the sole caller of `register_guarantee` on a reserve, so the platform sees every consumer of free capital. **A reserve with more than one operator or registrant must move that hold on-chain** (a reservation with an expiry, by ADR and spec change) before the second registrant goes live.

### Pauser

A separate key for emergencies. It acts at once.

| May | Must never |
|---|---|
| Pause (capital flows, new guarantees and raised cover; claims stay open) | Unpause, appoint any key, or change any limit |
| Revoke the operator | Be the same key as the protocol admin, the operator or a guardian |
| Veto a pending change: a loosening config change, a new destination account, a protocol-admin handover, a claim approval that waits its delay, a cover adjustment. Retire a product | Veto its own removal |
| Mark the external portion down at once. It can never raise it ([ADR 0043](../decisions/0043-external-holdings-slot.md)). Not built: the risk-reducing adapter actions listed for guardians | Be held by the same custodian as the operator key at L1 or above **(proposed)** |

The vetoes are built ([Governance and keys](governance-and-keys.md#delayed-changes-and-who-can-veto-them)). [ADR 0034](../decisions/0034-role-split-hardening.md) (accepted 2026-12-10) also decided a tighten-only set (lower some caps, zero the cover-adjustment cap, stop new deposits) and a pause that expires. Neither is built.

### Guardians

Up to three keys. The protocol admin fills an empty slot in one step. Removing or replacing a guardian waits the config delay.

| May | Must never |
|---|---|
| Pause; revoke the operator ([ADR 0044](../decisions/0044-guardians-may-revoke-the-operator.md)) | Unpause, change limits, or appoint |
| Veto the same pending changes as the pauser, and a pending operator handover. Retire a product | Veto its own removal |
| Mark the external portion down at once. It can never raise it ([ADR 0043](../decisions/0043-external-holdings-slot.md)). Not built: the adapter actions of [ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) (Proposed): disable an adapter, raise its haircut, and pull an impaired adapter's value back into the reserve | Move value anywhere except back into the reserve; lower a haircut or raise a limit |

The vetoes are built. The tighten-only set and the expiring pause that [ADR 0034](../decisions/0034-role-split-hardening.md) decided for guardians too are not built.

### Off-chain: MUTAV staff and the admin app

MUTAV staff roles and the admin app (mutav-app's `apps/admin`) run the back office. **They hold no on-chain authority.** A staff role is not the protocol admin.

| May | Must never |
|---|---|
| Prove identity, run back-office workflows, prepare and display proposals | Hold, store or export a protocol key (a multisig member key, the pauser or a guardian) |
| Ask the operator service to act, within the operator's own caps | Sign a protocol-admin action on a member's behalf. Members sign with their own wallets; an app only composes |

Capital providers act only for their own wallet, and anyone may run the permissionless cranks. Neither is an authority over the reserve.

## Security levels

| Level | Where | Capital it may hold |
|---|---|---|
| **L0** | Testnet or devnet | Test tokens only. No real value |
| **L1** | Capped pilot on mainnet | The guarantor's own capital, under the on-chain reserve cap (R$1M for the Brazil pilot, [ADR 0028](../decisions/0028-pilot-parameters.md)). Not open to public investment |
| **L2** | Mainnet with outside capital | Capital from parties other than the guarantor, under a regulated vehicle where the market requires one |

Each level includes every requirement of the level below. L1 collects what the repository already requires before real money (the [pilot start conditions](../pilot/brazil-pilot.md#8-start-conditions-kpis-and-status), [ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md), [spec §14.5](../spec.md#145-upgrade-runbook)). L2 is **proposed** throughout.

### L0: testnet and devnet

- **Multisig custody.** The protocol admin and the upgrade authority are threshold multisigs of the chain's standard kind, even with stand-in members.
- **Time locks.** Both run a time lock above zero, with the upgrade lock longer than the protocol-admin lock. Floors are set per chain (Solana: 300 s and 3,600 s, [ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md)).
- **Operator.** A separate key, in a key file kept outside the repository. Claim caps are set to the values planned for L1.
- **Builds.** The deployed executable's hash is recorded with the commit and the build method.
- **Review.** Internal review before each deploy.
- **Pauser.** A separate pauser key and at least one guardian: two vetoers besides the protocol admin (audit #5 NEW-P2-1).
- **Limits.** The reserve cap and claim caps are set to the L1 values.
- **Keys.** No signing key in the program, the client or the app; tooling refuses mainnet.

### L1: capped pilot on mainnet

- **Multisig custody.**
  - Threshold multisig for the protocol admin and a second one for the upgrade authority.
  - Every member key on a hardware wallet. No stand-ins.
  - Each member key held by a different person, so no single person can act **(proposed wording; the spec says "real members" before real money)**.
  - The multisigs' own membership, threshold and time lock change only through their own time-locked proposals.
- **Time locks.** Protocol admin ≥ 24 hours; upgrade authority ≥ 7 days ([ADR 0020](../decisions/0020-operator-admin-separation-and-recovery.md)).
- **Operator.**
  - The key lives in a KMS and is used only by the operator service ([spec §2](../spec.md#2-roles-and-keys)).
  - Claim caps per call and per rolling window are set; a payment above the per-call cap needs the protocol admin's approval of the exact amount (Brazil pilot: R$15k and R$20k per 31 days, [ADR 0028](../decisions/0028-pilot-parameters.md)).
- **Builds.** A fresh deploy from a verifiable, reproducible release build of a tagged commit, under the program ID declared in the code. Its hash is published and anyone can reproduce it.
- **Review.**
  - An internal security audit of the exact release commit.
  - An independent security review by reviewers outside MUTAV. Whether it is a full audit is open.
- **Pauser.**
  - A pauser key distinct from every other role, plus at least two guardians, so a rotation never drops below two vetoers besides the protocol admin (audit #5 NEW-P2-1).
  - A published incident runbook covering operator, pauser and protocol-admin compromise, a frozen reserve and an upgrade rollback ([Incident response](incident-response.md)).
  - A drill of that runbook before capital goes in **(proposed)**.
- **Limits.**
  - The on-chain reserve cap is set.
  - The NAV-move guard is set to a real pilot value below 100%. The value is set by ADR before the deploy **(proposed; the value is not decided)**.
- **Monitoring.**
  - An operator-activity feed (registrations, closes, filings and payments of the last 24 hours).
  - An alert on a change of the payments account's owner.
  - An alert when the reserve falls under required coverage.
  - Live before capital goes in **(proposed as a gate; ADR 0020 lists them as app and ops work)**.
- **Disclosure.** Committed capital is published before launch. The token issuer's trust (freeze authority) is disclosed and raised with the issuer.

### L2: outside capital (proposed)

- **Multisig custody.**
  - At least one independent signer on both multisigs, with no employment or equity tie to the guarantor.
  - A threshold that tolerates the loss of one member key, for example 2-of-3, rather than 2-of-2.
- **Time locks.**
  - Upgrade authority ≥ 7 days and ≥ the exit fallback's longest queue wait. The exit fallback is built and enabled.
  - Protocol-admin time lock ≥ 24 hours.
- **Operator.**
  - If the operator is a separate company, an attestation of the registry and of claim settlements before the protocol admin relies on operator data (decided in [ADR 0020 §10](../decisions/0020-operator-admin-separation-and-recovery.md); its form is open).
  - Claim caps sized against the outside capital, by ADR.
- **Builds.** As L1, with verification shown on public explorers.
- **Review.**
  - A full external audit of the release commit by a recognised firm.
  - Every Critical and High finding fixed and re-checked.
  - The report published.
  - A public bug bounty.
- **Pauser.**
  - A guardian held by an automated monitor that pauses on defined triggers.
  - A published, dated drill of the incident runbook.
- **Limits.** Reserve cap and NAV-move guard re-set by ADR for the outside capital; caps raised only in time-locked steps.
- **Monitoring.** 24/7 alerting with a named on-call rota, and public status for pauses and halts.

## Conformance: Solana

Assessed 2026-10-25 against the v1 devnet program ([Status](../status.md#what-runs-where)); rows corrected 2026-12-15 where facts changed. The mechanism column names the current program's accounts. "L1" says whether the requirement is met for the capped mainnet pilot. It is not met on any row that needs real members, real locks or a release build, because a devnet deployment is L0 by design.

| # | Requirement | Mechanism on Solana | L0 deployment, as assessed | L1 |
|---|---|---|---|---|
| 1 | Protocol admin is a threshold multisig | Squads v4 vault = `ProtocolConfig.admin`; deploy scripts check owner, members and threshold | 2-of-2 | Met in form |
| 2 | Upgrade authority is a separate multisig | Second Squads v4 vault = program upgrade authority | 2-of-2, same members | Met in form |
| 3 | Hardware keys, real members, separate custodians | Squads members | Stand-in keys | **Not met** |
| 4 | Protocol-admin time lock ≥ 24 h | Squads time lock, checked against a floor (300 s) by the deploy scripts | A test exception below the floor ([Status](../status.md#what-runs-where)) | **Not met** |
| 5 | Upgrade time lock ≥ 7 d | Squads time lock on the upgrade multisig, floor 3,600 s | A test exception below the floor ([Status](../status.md#what-runs-where)) | **Not met** |
| 6 | Multisig settings change only through their own proposals | Squads `configAuthority` unset, checked by `scripts/devnet/lib/squads.ts` | Checked | Met |
| 7 | Decode before signing; no durable-nonce pre-signing | Signer practice; `/admin` decodes proposals read-only, members approve in the Squads app after `bun run verify-proposal` ([Verify a proposal](verify-proposal.md)) | Practice | Practice, not enforceable |
| 8 | Operator key in a KMS | A KMS key used only by the operator service | L0: key file outside the repo | **Not met** |
| 9 | Claim caps per call and per window; approval above | `caps.max_claim_per_call`, `caps.max_claim_per_period` (31 days), `approve_claim` | R$15k / R$20k, locked by `verify.ts` | Met |
| 10 | Distinct roles; two-step handover | Program checks (`RolesNotDistinct`, 72 h pending keys) | In the program | Met |
| 11 | Separate pauser and a guardian | `ProtocolConfig.pauser`, `set_guardians` | Separate pauser key; one guardian | Met in form; L1 custody not set |
| 12 | Verifiable release build under the declared ID | `solana-verify` in `release.yml`; declared ID `8scC79jk…` | Local `anchor build` under a throwaway ID | **Not met** ([#91](https://github.com/mutav-finance/mutav-protocol-solana/issues/91)) |
| 13 | Published executable hash | `deployments/*.json`, `solana-verify get-program-hash` | Published for the local build | Met for L0 |
| 14 | Internal security audit of the release commit | Internal review, with a dated row in [Reviews and audits](reviews-and-audits.md) | Five internal reviews and a whole-repo audit (fixed in #203) are done. None is of the release commit, which is not chosen | **Not met** for the release commit |
| 15 | Independent security review | External reviewers | An outside review ran on 2026-12-03; it was not a full audit. The scope for an external audit is written ([audit package](audit-package/scope.md)); the auditor and date are not chosen | **Not met** |
| 16 | Incident runbook | [Incident response](incident-response.md) | Written | Met; drill **(proposed)** not run |
| 17 | Reserve cap | `caps.max_tvl` | R$1M | Met |
| 18 | NAV-move guard below 100% | `caps.max_nav_move_bps` | `10_000` (100%, guard off in effect) | **Not met** |
| 19 | Monitoring | An operator-activity feed, an alert on a change of the payments account's owner, an alert on under-coverage (`ModeChanged`) | | **Not met** |
| 20 | No keys in the audited surface; mainnet refused by tooling | `check-no-keys.sh` in CI over the client, the app and the scripts (a pattern scan, not a proof; the gaps of [#149](https://github.com/mutav-finance/mutav-protocol-solana/issues/149) are fixed, #180); `lib/cluster.ts` and script genesis checks | Scanned in CI; mainnet refusal enforced | Met |
| 21 | Issuer freeze authority disclosed and raised | Disclosure pages; issuer conversation | Disclosed | **Not met** (not yet raised) |

Decided in [ADR 0034](../decisions/0034-role-split-hardening.md) (accepted 2026-12-10): an on-chain advance-nonce refusal for row 7, built in [#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187) (`DurableNonceRefused`), and a no-spending-limit check next to row 6, not built yet ([#123](https://github.com/mutav-finance/mutav-protocol-solana/issues/123)).

L1 is reached when rows 3, 4, 5, 8, 12, 14, 15, 18, 19 and 21 turn green on the mainnet deploy, and the start conditions outside security (counsel, instruments, payment provider, capital) are met.

## Adding a chain

1. **Map the roles.** For each role above, name the account or contract that holds it on the new chain, and confirm the program refuses a key holding two roles. State how many operators can register against each reserve; more than one breaks the [single-registrant assumption](#operator).
2. **Check the program rules.** Confirm the coverage gate, claim caps, pause scope (claims never stopped), fixed outflow destinations and internal accounting hold as on the reference implementation, with tests.
3. **Pick the custody mechanisms.** A threshold multisig with a time lock for the protocol admin, a second for upgrades, and a locked configuration for both. Record the floors the deploy tooling checks.
4. **Pick the build path.** A verifiable, reproducible build and a way for anyone to compare the deployed hash.
5. **Write the conformance table** on this page, one row per requirement, with the mechanism and its status.
6. **Record the mapping in an ADR**, together with any exception and its end date.
7. **Deploy at L0** and publish the deployment record.
8. **Move up a level** only when the table is green for it, under [the rule](#the-rule).
9. **Update the glossary** with the chain's names for each role.

## Sources

- [Specification §2 Roles and keys](../spec.md#2-roles-and-keys), [§14.5 Upgrade runbook](../spec.md#145-upgrade-runbook)
- [Governance and keys](governance-and-keys.md), [Incident response](incident-response.md), [Reviews and audits](reviews-and-audits.md), [Known limitations](known-limitations.md)
- [Brazil pilot §8 Start conditions](../pilot/brazil-pilot.md#8-start-conditions-kpis-and-status)
- [Litepaper §6 Governance and separation of powers](../litepaper.md#6-governance-and-separation-of-powers)
- [`programs/mutav/src/constants.rs`](../../programs/mutav/src/constants.rs), [`programs/mutav/src/state/protocol.rs`](../../programs/mutav/src/state/protocol.rs)
