# Upgrades and layout

How the program changes after the devnet deploy: who can upgrade it, how long each change waits, which account changes are allowed, and how a release moves from a tagged commit to an executed upgrade.

> **Since the layout pass (merged 2026-12-10):** this page describes the deployed devnet binary (`v1.0.0-devnet`, layout v1). The program on `main` replaces `VaultConfig` with a `ProtocolConfig` and one `ReserveConfig` per reserve, and adds products, agency books, closable records and delayed config changes ([ADRs 0033–0036 and 0038](../meta/decisions.md#architecture-decision-records)). Until this page is rewritten, the [specification](../spec.md) is the reference for that program.

## Two multisigs

Authority is split across two Squads v4 multisigs with the same members.

| Multisig | Holds | Time lock: devnet | Time lock: real-money pilot |
|---|---|---|---|
| **Admin multisig** | `VaultConfig.admin`: configuration, roles, guardians, fills, parking requests, claim approvals, unpause, unsolicited money | 5 minutes | 24 hours |
| **Upgrade multisig** | The program upgrade authority, the IDL, `initialize` | 1 hour | 7 days |

Why two:

- Day-to-day admin work (filling queues, approving an above-cap claim amount) needs a short wait.
- Replacing the program needs a long wait, so holders and observers can react before it executes.
- The exit fallback (future work; `max_queue_wait_secs` ships at 0) ties the two together: the upgrade time lock is kept at or above `max_queue_wait_secs`, so a holder can leave through the fallback before an upgrade lands (7 days and 7 days on a real-money pilot).

Rules for both multisigs:

- **No config authority.** `config_authority` is the default key, so members, threshold and time lock change only through the multisig's own time-locked proposals.
- **The time lock counts from approval.**
- **No multisig config change during an upgrade window,** because it makes in-flight proposals stale.
- **Pause is not time-locked.** The pauser and guardians can pause capital flows and new guarantees at any time, including during a pending upgrade. The pauser's `revoke_operator` is not time-locked either.
- On devnet both are 2-of-2 with two devnet wallets standing in for the founders. Hardware-wallet keys replace them before real money.

The deploy scripts check each multisig before use: owner program is Squads v4, the exact member set, the exact threshold, and a time lock at or above the floor (300 seconds for admin and 3,600 seconds for upgrade on devnet).

## First deploy

```mermaid
flowchart TD
  A["dry-run.ts: rehearse against a local validator"] --> B["deploy.ts: deploy the program, then hand the upgrade authority to the upgrade multisig vault"]
  B --> C["init.ts: initialize as an unsigned proposal on the upgrade multisig"]
  C --> D["allowlist.ts, roles.ts, caps.ts: admin proposals"]
  D --> E["Members approve and execute after the time lock"]
  E --> F["verify.ts: authorities, roles, multisigs, every configured value"]
  F --> G["Dump live VaultConfig and VaultState into tests/fixtures/layout/v1/"]
```

- `deploy.ts` is the only script that touches keys, and only by passing keypair paths kept outside the repo to the Solana CLI. It derives the upgrade vault from config and refuses any other authority.
- `initialize` can only be signed by the program's upgrade authority, so it cannot be front-run. It sets the admin straight to the admin multisig vault.
- `initialize` and `verify.ts` require a 6-decimal reserve mint.
- Every script refuses a cluster other than devnet, checked by genesis hash.

## Layout rules

Every program-owned account follows these rules, so later versions add fields without migrating live accounts.

| Rule | Statement |
|---|---|
| R1 | The first fields are `version: u8` (1 in v1) and `bump: u8` |
| R1b | An account with a version above the binary's, or an unknown status, is refused with `UnsupportedVersion` |
| R2 | Fixed-size types only. Statuses are `u8` constants. No `Option`, `Vec`, `String` or enums with data. Nested config structs end with their own `_reserved: [u8; 32]` |
| R3 | Carved fields read zero as the safe default. Carved flags are `u8` or bits in a `u64`, never `bool` |
| R4 | `_reserved` is the last field, initialised to zero, never read or written by logic. Fields are carved from its front |
| R5 | Append-only. Never reorder, retype or delete a field; a retired field becomes `_deprecated_<name>`. Never rename an account struct |
| R6 | Code updates accounts in place, so bytes written by a newer binary survive a rollback |
| R7 | Sizes are pinned with a compile-time assertion per account |
| R8 | Large accounts are boxed in instruction contexts |

**Zero means off.** Anchor decodes accounts with Borsh and ignores trailing bytes. Splitting `_reserved` into a new field plus a shorter `_reserved` reads the same bytes on a live account, and the new field reads zero. Every later field is designed so that zero is the correct behaviour before it is used.

## The layout freeze

The first devnet deploy freezes layout v1.

**Before the freeze**, these edits land together and the golden fixtures (`tests/fixtures/layout/v1/`) are regenerated once more:

- larger padding for `Guarantee` (203 after the removed display fields and `close_reason`) and `ClaimFiling` (192), which also absorbs the former `Payout` record;
- removal of the payout SLA fields, of the per-agency cap with the `AgencyExposure` account, and of the state listed in [ADR 0026](../decisions/0026-program-simplification-for-the-freeze.md) (`HolderState`, `FeeReceipt`, `Payout`, the phase-2 exit parameters and earmark, the global TESOURO price fields, the cached `stable_assets`, the income take, partial-fill fields, `pending_notices`, the inline adapter slots and `claim_period_secs`);
- the carves listed in [Accounts](accounts.md#fields-carved-for-the-devnet-release);
- account-list changes, such as the seeds-checked `reserve` in `register_guarantee` and `clear_fulfil_halt`;
- the `reason` argument of `close_guarantee`, the `nav_bounds` arguments of both fill instructions and `clear_fulfil_halt`, the `Eligibility` argument of both request instructions, the `expected_amount` argument of `pay_claim`, the sparse `set_config(Vec<ConfigParam>)` and `advance_queue_head(queue, max)`;
- the new instructions, events and errors, and the removal of dead errors, events and always-false fields, renumbered once before the freeze.

**After the freeze**, every change is either a carve from padding or a new account, checked against the v1 fixtures. Existing instructions, events and errors keep their shape.

### Layout tests

| Test | What it proves |
|---|---|
| Golden layout | Frozen v1 copies of each struct match the committed sizes and field offsets, and v1 bytes decode under the current structs |
| v1 to v2 decode | A test-only v2 with carved fields decodes v1 bytes; carved fields read zero; v1 fields keep values and offsets |
| Live fixtures | Accounts dumped at launch decode in CI |
| Padding preservation | Random bytes injected into `_reserved` survive every instruction |
| Padding zero at init | Every `init` leaves `_reserved` all zero |
| Version guard | An account with `version = 2` or an unknown status is refused by every instruction that reads it |
| Feature flags | `set_config` refuses any bit outside `SUPPORTED_FEATURES` (0 in v1) |
| Reserved room | The remaining padding holds every planned carve: phase-2 exit fields (275 + 88 bytes), the fiança-lifecycle fields, partial-fill and price-protection request fields |

## Client and IDL compatibility

| Change | Allowed |
|---|---|
| New instruction, account type, event or error (appended) | Yes. Publish the client as a minor version |
| New `ConfigParam` variant (appended) | Yes. Variants are never removed or reordered, because Borsh encodes an enum by variant index |
| Field carved from `_reserved` | Yes. Existing sizes and offsets unchanged. Regenerate the client |
| Changing an existing instruction's arguments or accounts | No. Add a `_v2` instruction |
| Changing an existing event's fields | No. Add a new event |
| Reordering, retyping or removing fields or errors; changing an account's size | No |

- The IDL lives in a Program Metadata account written by the upgrade authority, in a follow-up proposal of the upgrade multisig after the upgrade executes (spec §14.5 step 6).
- The `idl-compat` CI job diffs the IDL against the last release and fails on any "No" row, including a removed or reordered `ConfigParam` variant.
- Errors are numbered from 6000 in enum order and are append-only. `ConfigUpdated` field ids are append-only; retired ids, such as the payout SLA's, are never reused. Retired seeds (`agency`, `payout`, `holder`) are never reused.
- Indexers decode accounts by discriminator and skip unknown events. `mutav-app` deploys decoders that tolerate the new fields and events before the program changes.

## Release workflow

```mermaid
sequenceDiagram
  participant Dev as PR and CI
  participant Rel as release.yml
  participant Ms as Upgrade multisig members
  participant Chain as Solana
  Dev->>Dev: ADR and spec in the same PR, no diff in the pay_claim path, all suites green
  Dev->>Chain: Rehearse on a fork of the live cluster, then on devnet
  Rel->>Rel: Verifiable build, record the executable hash
  Rel->>Chain: Write buffer, set buffer authority to the upgrade vault
  Rel->>Ms: One vault transaction: extend if needed, then Upgrade
  Ms->>Ms: Reproduce the hash, decode every instruction, check the multisig
  Ms->>Chain: Approve, wait for the time lock, execute
  Chain-->>Dev: Verify the on-chain hash, smoke-check carved fields read zero
  Rel->>Ms: Follow-up vault transaction: IDL write, verify record
```

1. **Before merge.** ADR and spec update in the same PR. New fields carved from `_reserved`. No diff in the `pay_claim` path. CI green: layout and fixture tests, padding preservation, `idl-compat`, Codama regenerated with no diff, the full LiteSVM suite.
2. **Rehearse.** Deploy the new binary over a Surfpool fork of the live cluster and run the fork tests against real accounts, including pending requests. Then run the full flow on devnet with the same threshold and time lock.
3. **Build and buffer.** `release.yml` (manual) runs a verifiable build, records the executable hash, writes the buffer and sets its authority to the upgrade vault. The buffer hash must equal the build hash.
4. **Propose.** One Squads vault transaction holds `ExtendProgramChecked` first when the new binary is larger than ProgramData, then `Upgrade`, and nothing else. The IDL write and the verify record go in a follow-up proposal, with its own intent, after the upgrade executes. [`upgrade-proposal.ts`](../../scripts/release/upgrade-proposal.ts) builds the upgrade instructions.
5. **Review.** Each signer reproduces the hash from the tag and decodes every instruction in the stored message. Only the loader is allowed in the upgrade; the follow-up's intent pins the Program Metadata and verify-program writes by data hash. Any `SetAuthority` is a reason to reject. Each signer also checks that the multisig has no config authority and the agreed time lock.
6. **Execute and verify.** Execute after the time lock. The on-chain hash must equal the build hash. Smoke checks: `refresh` succeeds, `VaultConfig` and `VaultState` decode with the new client, and every carved field reads zero.
7. **Enable features later.** An optional feature is turned on by a separate, time-locked `set_config` after an observation period with the code live and the feature off.

The release workflow never executes an upgrade. Members execute after the time lock.

## Rollback

- **Fast.** The pauser or a guardian pauses. An admin proposal clears any feature flag. With adapters, guardians and the pauser can also disable or impair an adapter at once ([ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md)).
- **Slow.** A time-locked upgrade back to the previous verified binary, whose artefact and hash are kept in the release notes. This is safe because older binaries preserve `_reserved` bytes they do not understand (R6) and refuse accounts a later migration rewrote (R1b).

## Planned carves after the freeze

These arrive without migration, as carves or new accounts:

| Item | Where it goes |
|---|---|
| Partial fills at the queue head | Carved from `RedeemRequest` padding, held by the padding test |
| Cumulative baseline for the NAV-move guard | Carved from padding |
| Rest of the requester price protection | `min_shares_out` and `min_assets_out` are already carved; anything further comes from request padding |
| Exit fallback fill path | Uses `max_queue_wait_secs`, already carved (0, off) |
| Claim-notice gate | A counter carved from `VaultState` padding; `ClaimNotice` is a new account. Built with the exit fallback |
| Fiança lifecycle fields, `reinstate_guarantee` and the remaining Wave 2 claim instructions (`amend_claim`, `refile_claim`, withdrawal) | The grown `Guarantee` and `ClaimFiling` padding; `max_reinstate_age` is already carved, and `approved_amount` and `revision` are in use by `approve_claim` |
| Adapters and a second reserve asset | `adapter_count` and `adapter_bitmap`, already carved at 0, and one `AdapterState` PDA per adapter ([ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md)) |
| Phase-2 instant exit | Exit parameters carved from `VaultConfig` and `InstantExitState` from `VaultState`; `SUPPORTED_FEATURES` stays 0 until then |
| A take on issuer income | A carve, once a take is decided (spec §12 Q47) |

## Sources

- [Protocol specification, §14 Upgrade readiness](../spec.md#14-upgrade-readiness), [§14.2 Padding and version](../spec.md#142-padding-and-version), [§14.4 Client and IDL compatibility](../spec.md#144-client-and-idl-compatibility), [§14.5 Upgrade runbook](../spec.md#145-upgrade-runbook), [§14.6 Rollback](../spec.md#146-rollback), [§14.7 Layout-stability tests](../spec.md#147-layout-stability-tests), [§12 Open questions (Q15)](../spec.md#12-open-questions)
- Release: [`.github/workflows/release.yml`](../../.github/workflows/release.yml), [`scripts/release/upgrade-proposal.ts`](../../scripts/release/upgrade-proposal.ts)
- Compatibility: [`scripts/idl-compat.ts`](../../scripts/idl-compat.ts), [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)
- Deploy: [`scripts/devnet/`](../../scripts/devnet/) and the [repository README](../../README.md#deploying)
- Sizes and seeds: [`programs/mutav/src/constants.rs`](../../programs/mutav/src/constants.rs); fixtures in [`tests/fixtures/layout/`](../../tests/fixtures/layout/)
- [Squads v4 documentation](https://docs.squads.so/), [solana-verify](https://github.com/Ellipsis-Labs/solana-verifiable-build), [Solana programs: deploying and upgrading](https://solana.com/docs/programs/deploying)

## Decisions

- [ADR 0001: Record architecture decisions](../decisions/0001-record-architecture-decisions.md)
- [ADR 0011: Phase-2 instant exit and upgrade readiness](../decisions/0011-phase2-instant-exit-and-upgrade-readiness.md)
- [ADR 0012: Guarantees aligned with a limited fiança onerosa](../decisions/0012-fianca-aligned-guarantee-lifecycle.md) (padding sized for its fields)
- [ADR 0018: BRS-only pilot reserve](../decisions/0018-brs-only-pilot-reserve.md) (adapter slots and the settlement floor)
- [ADR 0019: v1 layout for the devnet release](../decisions/0019-v1-layout-for-the-devnet-release.md) (padding, removals and carved fields)
- [ADR 0028: Pilot parameters](../decisions/0028-pilot-parameters.md) (time locks and values for devnet and the pilot)
- [ADR 0020: Operator/admin separation and operator-compromise recovery](../decisions/0020-operator-admin-separation-and-recovery.md) (two multisigs, two-step handover, guardians)
- [ADR 0025: Exit fallback: a cooldown exit after `max_queue_wait_secs`](../decisions/0025-exit-fallback-cooldown-exit.md)
- [ADR 0026: Program simplification for the freeze](../decisions/0026-program-simplification-for-the-freeze.md)
- [ADR 0027: Multi-asset adapters, liquidity floor and rebalancing](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) (Proposed; decided points noted in the ADR)
