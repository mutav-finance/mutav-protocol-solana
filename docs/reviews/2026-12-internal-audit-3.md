# MUTAV reserve program: internal security audit #3

*Review date: 2026-12-01. Target: PR #129 (`feat/adjust-cover`) at [`23d9ce4`](https://github.com/mutav-finance/mutav-protocol-solana/commit/23d9ce4), against base [`296e01c`](https://github.com/mutav-finance/mutav-protocol-solana/commit/296e01c) (`main`). Reviewed by the MUTAV team with AI-assisted adversarial review. This is an internal review, not an independent audit.*

**Status: final.** Every finding is fixed on PR #129 (`feat/adjust-cover`) at `7ffe3a0`; section 3 names the commit for each.

## Contents

1. [Overview](#1-overview)
2. [Severity definitions](#2-severity-definitions)
3. [Summary of findings](#3-summary-of-findings)
4. [Detailed findings](#4-detailed-findings)
5. [Design decisions taken during the review](#5-design-decisions-taken-during-the-review)
6. [Confirmed-sound properties](#6-confirmed-sound-properties)
7. [OWASP Smart Contract Top 10 (2026): changes since the last review](#7-owasp-smart-contract-top-10-2026-changes-since-the-last-review)
8. [Deferred items and residual risks](#8-deferred-items-and-residual-risks)

---

## 1. Overview

### 1.1 Purpose

PR #129 adds the yearly rent adjustment of ADR 0032: the operator proposes a raise of a guarantee's covers, the pauser or a guardian can cancel it during a 48-hour delay, and anyone can finalize it afterwards, inside a per-step cap (`caps.max_cover_adjust_bps`, field 113) that is valid only until a date (`max_cover_adjust_until`, field 114). Both fields are 0 at initialize, so the feature ships switched off.

This is a light audit before merge, by the founder's choice. It had three goals:

- find security and economic faults in the three new instructions (`adjust_cover`, `finalize_cover_adjustment`, `cancel_cover_adjustment`) and their carves;
- prove that the existing code the PR touches behaves as before for v1 accounts;
- check the off-chain support (client, app, governance watch, scripts, CI) for gaps that would weaken the veto the design relies on.

### 1.2 Scope

| Component | Path | Range | Files changed | Notes |
|---|---|---|---|---|
| Program | `programs/mutav` | `296e01c..23d9ce4` | 12 | +737 / −16. Three new instructions, carves in `Guarantee`, `VaultConfig` and `Caps`, `ConfigParam` 113/114, `validate_config` reads the Clock, `close_guarantee` clears a pending adjustment. |
| Client | `clients/js` | `296e01c..23d9ce4` | Generated plus `configParamsDiff` | Codama-regenerated for the new instructions, events, errors and fields. |
| Pilot app | `app/` | `296e01c..23d9ce4` | 11 | Role map, config diff, compose, mock chain, tests. |
| Scripts and CI | `scripts/`, `.github/workflows` | `296e01c..23d9ce4` | 6 | Governance watch (`checks.ts`, `expected.ts`), devnet compose, `ci.yml` seeds for the model test. |
| Tests | `tests/` | `296e01c..23d9ce4` | Read, not run | LiteSVM and property tests for the new instructions and carves. |

The whole PR is 64 files, +7,266 / −90 lines, most of it tests, the generated client and the ADR, research and spec text.

What the target is, and is not:

- **The target is a PR branch, not the deployed bytes.** The deployed program is still `v1.0.0-devnet` (`833c114`), audited in [internal audit #2](2026-10-internal-audit-2.md). `git diff 833c114 296e01c -- programs/` is empty, so this audit's program delta is exactly PR #129.
- **This is a light audit before merge.** The full audit comes after the layout pass of ADRs 0033, 0035 and 0036.

Out of scope:

- PR #133 (tests and one spec sentence) and the docs PRs #125 and #131 were not reviewed in depth;
- findings of audit #2 that are still open are not re-reported;
- third-party programs (Squads v4, the BRS mint program).

### 1.3 Method

1. **Three parallel read-only finders:**
   - **R1, new program logic:** the three instructions, the window arithmetic, the re-checks at finalize, the carves, `ConfigParam` 113/114 and `close_guarantee`, under a compromised operator key;
   - **R2, behavioural equivalence:** every touched existing site, read against the base. R2 also ran `scripts/idl-compat.ts` against the released `v1.0.0-devnet` IDL: no incompatible change;
   - **R3, off-chain:** `clients/js/src`, `app/`, `scripts/`, the `.github/` diff, `verify-proposal` and the `idl-compat` gate.
2. **Main-session verification.** Both Medium findings were re-checked against the source at `23d9ce4` by code trace. Each finding carries a mark:
   - ✅ confirmed by reading the source in the main session (a code trace, not a test);
   - ◐ as the finder wrote it, not re-checked in the main session.
3. **Deduplication.** R1 and R2 both reported the missing event when `close_guarantee` drops a pending adjustment. It is one finding here (E-R1-2). IDs are unique within this report and keep each finder's prefix (R1, R2, R3).

### 1.4 Limitations

- **This is an internal review, not an independent audit.** The reviewers had full access to the team's design intent, which can hide assumptions an outside auditor would question.
- **No tests or builds were run** by the main session. Every finding comes from reading source and documents. The one tool run was R2's `idl-compat` check, against a `target/idl/mutav.json` built from the PR tree. Every proposed fix needs a LiteSVM test in its fix PR.
- **The target is not the deployed bytes** (section 1.2). Nothing here has been deployed or sent to any cluster.
- Live devnet accounts were not inspected for non-zero padding. The base never writes padding, so they should all be zero.

### 1.5 Result in one paragraph

The new instructions are well bound: seeds, signers and roles are right, finalize re-checks every gate against current state, the coverage gate mirrors `register_guarantee`, and the touched existing code is equivalent to the base for v1 accounts. No Critical or High fault was found. There are two Medium findings, and both only matter once field 113 leaves 0. First, the delay does not stop the operator from raising a cover and claiming against it at once: finalize is permissionless and nothing after it looks at the adjustment, so finalize, `file_claim` and `pay_claim` in one transaction pay the raised cover without protocol-admin approval, up to the per-call cap (NEW-R1-1). That breaks ADR 0032's statement that adjusting and filing in one transaction is no longer possible. Second, the 48-hour veto that ADR 0032 relies on has no alert and no tool: the governance watch reads only the config account, and no script or app path composes `cancel_cover_adjustment` (NEW-R3-6). The rest are event gaps, an app compose guard that is only a comment, a role map that hides the pauser's and guardians' veto, and documentation and test hygiene.

### 1.6 Status of earlier findings

Audit #2's findings are unchanged by this PR: it touches no claim, role or capital path other than as described in section 6. The design review of PR #129 (2026-11-28) raised M1, the risk that the operator raises a cover once it knows a claim is coming. The 48-hour delay and the finalize re-check close M1 only for claims filed during the delay. NEW-R1-1 shows the gap that remains.

---

## 2. Severity definitions

| Severity | Meaning |
|---|---|
| **Critical** | Direct loss or permanent lock of reserve assets by an unprivileged party, with no precondition. None found. |
| **High** | Loss of reserve assets or an irreversible operational fault reachable through a normal path or a single compromised hot key, or a fault that would force a per-account migration after the freeze. None found. |
| **Medium** | A broken invariant, a bypass of a cap or guard, a denial of service on a core flow, or a loss that needs an unusual but realistic condition. |
| **Low** | Defence in depth, a missing bound, an edge case with limited impact, or an operational hazard with a known workaround. |
| **Informational** | Documentation, test coverage, events or code quality, with no direct security impact. |

Where an internal working note gave a split rating (for example "Low to Medium"), this report uses the lower rating unless the finding breaks the cap-bounded-loss principle.

---

## 3. Summary of findings

17 findings: **0 Critical, 0 High, 2 Medium, 3 Low, 12 Informational.**

Every finding is **Fixed** on PR #129 and its proposed fix was **Accepted**. Resolution is the fix as proposed; the commits are on the PR branch. A fix that changes who can move funds, what is gated or what the caps mean needs an ADR (here, an amendment to ADR 0032) and a spec update in the same PR, as the repository rules require.

| ID | Title | Severity | Component | Resolution | Status | Decision |
|---|---|---|---|---|---|---|
| NEW-R1-1 | Finalize, file and pay in one transaction pay a raised cover without approval; the delay alone does not close M1 | Medium ✅ | Program | Proposed: `pay_claim` requires `approved_amount == amount` for a filing within a cooldown after `cover_adjusted_at`; no new bytes; amend ADR 0032 decision 9 and spec §5.2 | Fixed in #129 (`0150c73`) | Accepted |
| NEW-R3-6 | The 48-hour veto on a pending cover adjustment has no alert and no tool | Medium ✅ | Scripts, app, runbook | Proposed: a pending-adjustment watch check; a pauser and guardian cancel command (Ledger) and runbook; both gates before field 113 leaves 0 | Fixed in #129 (`7bcaae5`, `d2a767b`, `7ffe3a0`) | Accepted |
| E-R1-2 | `close_guarantee` drops a pending adjustment without an event, and the new events miss fields (also R2 E-1) | Low ◐ | Program | Proposed: emit `CoverAdjustmentCancelled` in `close_guarantee`; add `cover_adjusted_at`, `cover_anniversary_at` to `CoverAdjusted` and `refs_hash` to `CoverAdjustmentCancelled` before the IDL freeze | Fixed in #129 (`1b6dd33`, `a30072e`) | Accepted |
| A-R3-10 | `/api/tx/build` lets `req.caps` set the cover adjustment cap, although the code says the forms never edit it | Low ◐ | App | Proposed: pick only the editable caps keys, apply every locked carve from chain last; one test | Fixed in #129 (`d2a767b`) | Accepted |
| A-R3-11 | The role map lists `cancel_cover_adjustment` as operator-only | Low ◐ | App | Proposed: a role list for the instruction, or a pauser duty entry that links the cancel runbook | Fixed in #129 (`d2a767b`) | Accepted |
| NEW-R1-3 | Once the delay passes, anyone can lock in a wrong proposal; the correction window is exactly the delay | Informational ◐ | Program, ADR | Proposed: none in the program; re-verify each proposal off-chain before `ready_at`; say so in ADR 0032 | Fixed in #129 (`0150c73`) | Accepted |
| NEW-R1-4 | Zero timestamps double as sentinels; a proposal at `unix_timestamp == 0` breaks them | Informational ◐ | Program, tests | Proposed: `require!(now > 0)` in `adjust_cover`, or keep fixtures off a zero clock | Fixed in #129 (`f342ed3`) | Accepted |
| L-R1-5 | A later binary that tightens `MAX_COVER_ADJUST_VALIDITY_SECS` would make every `set_config` fail for a while | Informational ◐ | Program | Proposed: a comment on the constant, or check the date bound only when field 114 changes | Fixed in #129 (`0150c73`) | Accepted |
| NEW-R2-1 | A rollback to v1 leaves stale pending data on closed guarantees | Informational ◐ | Runbook | Proposed: rollback runbook step; readers trust `pending_at` only while `ACTIVE` | Fixed in #129 (`7ffe3a0`) | Accepted |
| NEW-R2-2 | After a rollback from a binary with wider bounds, `set_config` fails until fields 113/114 are reset | Informational ◐ | Runbook | Proposed: rollback runbook step | Fixed in #129 (`7ffe3a0`) | Accepted |
| L-R2-3 | Stale padding figures in the spec | Informational ◐ | Docs | Proposed: correct `Caps` (30, spare 6), rule R2, `ClaimFiling` (190, spare 76) | Fixed in #129 (`08a9e4a`) | Accepted |
| L-R2-4 | Carve tests miss a few assertions | Informational ◐ | Tests | Proposed: three more zero assertions, both new fields in `committed_fixtures_decode`, padding across propose, finalize and cancel | Fixed in #129 (`08a9e4a`) | Accepted |
| NEW-R2-5 | `idl-compat` accepts any type for a carved field (rule R3 not enforced) | Informational ◐ | Scripts | Proposed: reject `bool` and enums among carved fields | Fixed in #129 (`fe3c800`) | Accepted |
| NEW-R2-6 | The `MAX_CONFIG_PARAMS` comment is now false | Informational ◐ | Program | Proposed: reword the comment | Fixed in #129 (`f342ed3`) | Accepted |
| A-R3-12 | The field 114 risk text is relative, not time-aware | Informational ◐ | App | Proposed (optional): compare with `now`; "date already past: adjustments stay off" | Fixed in #129 (`ba307f6`) | Accepted |
| S-R3-5 | `expected-state.devnet.json` keeps the old `executableHash` | Informational ◐ | Deploy | Proposed: add the hash update to the deploy checklist | Fixed in #129 (`7ffe3a0`) | Accepted |
| S-R3-6 | `MUTAV_MODEL_SEED` falls back silently on a value that does not parse | Informational ◐ | Tests, CI | Proposed: panic on a set value that does not parse | Fixed in #129 (`ce3b821`) | Accepted |

---

## 4. Detailed findings

Locations refer to `23d9ce4`. Program paths are relative to `programs/mutav/src/`. Values are the pilot parameters of ADR 0028, as in `deployments/devnet.json`: `max_claim_per_call` R$15k, `max_claim_per_period` R$20k per 31 UTC days. Book figures use the ADR 0028 plan: R$26.4k default leg and R$13.2k exit leg per guarantee.

### 4.1 Program

#### NEW-R1-1. Finalize, file and pay in one transaction pay a raised cover without approval; the delay alone does not close M1

- **Severity:** Medium ✅ (confirmed by code trace, not by a test). A bypass of a guard that ADR 0032 states. Not High: the payout stays bounded by the claim caps and by one cap step per guarantee per year, and a compromised operator key can already pay claims up to the caps on existing cover.
- **Location:**
  - `instructions/operator/adjust_cover.rs:179-186` (`check_step` blocks a finalize only on `open_claims == 0` and `default_paid == exit_paid == 0`);
  - `instructions/operator/adjust_cover.rs:296-341` (`finalize_cover_adjustment`: no signer, no constraint on later claims);
  - `instructions/operator/file_claim.rs:66-73` (requires only `ACTIVE` and amount ≤ unprovisioned cover);
  - `instructions/operator/pay_claim.rs:130-135` (approval needed only above `max_claim_per_call`);
  - ADR 0032 decision 9; spec §5.2.
- **Description:**
  - The finalize re-check catches a claim filed *during* the 48-hour delay: an open claim or a paid amount blocks it.
  - After a successful finalize, nothing looks at the adjustment. `file_claim` and `pay_claim` see only the raised cover.
  - `finalize_cover_adjustment` is permissionless, so the operator can put it in the same transaction as its own `file_claim` and `pay_claim`.
  - ADR 0032 decision 9 says the operator "can no longer adjust and file in one transaction". With the proposal made 48 hours earlier, it can: finalize and file are one transaction. The market rule in the ADR ("a change reported after a claim has started is refused") is not enforced either, because the claim starts off-chain, before the filing, and no on-chain field shows it (ADR 0012's notice fields are not built).
- **Impact:** once field 113 leaves 0, the operator can raise a cover it already knows will be claimed and have the raised part paid with no protocol-admin approval, up to `max_claim_per_call` per payment and within `max_claim_per_period`. The approval path that review M1 meant to force is skipped. The extra room per guarantee is one cap step per year.
- **Failure scenario (pilot caps, cap 1,000 bps dated):**
  1. A guarantee has a R$26.4k default leg. The operator (mutav-app) learns off-chain that the tenant has missed rent.
  2. It proposes `default_cover = R$29.04k`. For 48 hours the pauser and guardians see absolute covers and an opaque `refs_hash`. The step is inside the cap, so they have no reason to veto.
  3. At `ready_at` the operator sends one transaction: `finalize_cover_adjustment(id)`, `file_claim(id, DEFAULT, …)` and `pay_claim`. The finalize passes, because no claim exists yet. The filing passes against the raised cover. Each payment of at most R$15k passes without approval.
  4. The last R$2.64k of the leg is paid against cover raised after the default began, and no protocol-admin signature saw it.
- **Mitigating:** money out stays inside the claim caps that already bound an operator compromise (audit #2, section 6). The fix narrows the gap between the stated rule and the code; it does not change that bound.
- **Resolution (proposed):** in `pay_claim`, also require the protocol admin's exact approval (`filing.approved_amount == amount`, the existing ADR 0021 path) when the filing falls within a cooldown after the adjustment:

  ```rust
  // A claim filed within the post-adjustment cooldown needs the protocol admin's approval
  // (ADR 0032, audit #3 NEW-R1-1).
  let after_adjust = g.cover_adjusted_at != 0
      && filing.filed_at < g.cover_adjusted_at + COVER_ADJUST_WINDOW_SECS + CLAIM_AFTER_ADJUST_SECS;
  if amount > caps.max_claim_per_call || after_adjust {
      require!(filing.approved_amount == amount, MutavError::ClaimCallCapExceeded);
  }
  ```

  - `cover_adjusted_at` is the proposal time, and a finalize lands at most `COVER_ADJUST_WINDOW_SECS` later, so adding the window covers every finalize. `CLAIM_AFTER_ADJUST_SECS` is a new constant (for example 30 days).
  - **No new bytes:** it uses `Guarantee.cover_adjusted_at` and `ClaimFiling.filed_at`, which exist.
  - Alternatives: carve `cover_finalized_at: i64` from `Guarantee._reserved` (131 → 123; the ADR 0012 88 bytes still fit) to key on the exact finalize time; or cap an unapproved payment on such a claim at the pre-adjustment cover (16 more bytes for the old legs).
  - The change is to what is gated, so it needs an ADR 0032 amendment (decision 9) and a spec §5.2 update in the same PR. The coverage gate still never blocks a claim payment: this adds an approval, not a coverage check, and the existing property test stays.
  - Tests: finalize + file + pay in one transaction is refused without approval and passes with it; a filing after the cooldown pays as before.
- **Reference:** ADR 0032 decision 9, ADR 0021, ADR 0020; design review M1 ([2026-11-28](2026-11-28-adjust-cover-design-review.md), on the PR branch); spec §5.2.

#### E-R1-2. `close_guarantee` drops a pending adjustment without an event, and the new events miss fields

Reported by R1 (E-1) and R2 (E-1); merged.

- **Severity:** Low ◐. No funds at risk; indexers, keepers and the governance watch are misled.
- **Location:** `instructions/operator/close_guarantee.rs:92-93` (`clear_pending(g)`), event at `:95-106`; `events.rs` (`CoverAdjusted`, `CoverAdjustmentCancelled`, `CoverAdjustmentProposed`, `GuaranteeClosed` at `:348`).
- **Description:**
  - `close_guarantee` clears a pending adjustment, but neither `CoverAdjustmentCancelled` nor `GuaranteeClosed` records it.
  - `CoverAdjusted` does not carry `cover_adjusted_at` (the proposal time, up to 30 days before `ts`) or `cover_anniversary_at` (the window anchor). Monitoring "one step per window" and scheduling the next window, which ADR 0032 asks mutav-app to do from the anchor, need both.
  - `CoverAdjustmentCancelled` does not carry the dropped `refs_hash` or covers, so an indexer with a gap cannot match it.
  - `CoverAdjustmentProposed` does not carry `expires_at` (`ts + 30 days`); it can be derived.
- **Impact:** an indexer that rebuilds pending adjustments from the three adjustment events keeps a phantom entry forever unless it also joins on `GuaranteeClosed`. A keeper retries a finalize that fails. The `/admin` pending list and the watch show a proposal that no longer exists.
- **Failure scenario:** at T the operator proposes (`CoverAdjustmentProposed { ready_at: T+48h }`). At T+1h it closes the guarantee (`GuaranteeClosed` only). At T+48h a keeper calls `finalize_cover_adjustment` and gets an error; the pending list still shows the proposal.
- **Resolution (proposed):** before the IDL freeze, add `cover_adjusted_at` and `cover_anniversary_at` to `CoverAdjusted` and `refs_hash` to `CoverAdjustmentCancelled`. In `close_guarantee`, when `pending_at != 0`, emit `CoverAdjustmentCancelled { by: operator }` before clearing. Appending fields to the new events costs nothing now; later it is an IDL change.
- **Reference:** ADR 0032; spec §9 (events).

#### NEW-R1-3. Once the delay passes, anyone can lock in a wrong proposal; the correction window is exactly the delay

- **Severity:** Informational ◐. A consequence of ADR 0032 decisions 6 and 9 as written, not a bug.
- **Location:** `instructions/operator/adjust_cover.rs:296-341`.
- **Description:** a proposal can be corrected (cancel, then propose again) only before finalize. From `ready_at` on, anyone can finalize, and decision 6 rules out a decrease.
- **Impact:** a proposal that is wrong but inside the cap stays until the guarantee closes. It costs coverage headroom only.
- **Failure scenario:** `exit_cover` is proposed 9.9% higher when the index says 4.5%. Nobody notices within 48 hours; a third party finalizes; the extra cover stays.
- **Resolution (proposed):** none in the program. mutav-app re-verifies each proposal against the lease index before `ready_at`, and the governance watch diffs each `CoverAdjustmentProposed` against the operator's expected value (with NEW-R3-6). Say in ADR 0032's operations note that a correction must land within the 48 hours.
- **Reference:** ADR 0032 decisions 6 and 9.

#### NEW-R1-4. Zero timestamps double as sentinels; a proposal at `unix_timestamp == 0` breaks them

- **Severity:** Informational ◐. Cannot happen on a real cluster; affects test clocks only.
- **Location:** `instructions/operator/adjust_cover.rs:251`, `:275`, `:336`.
- **Description:** `pending_at = now` and `cover_anniversary_at = pending_at` both use 0 to mean "none".
- **Impact:** with the default LiteSVM clock at 0, a proposal records nothing as pending: a second proposal is accepted, finalize refuses with `AdjustmentNotReady`, and a later finalize never sets an anchor. A test could pass or fail for the wrong reason.
- **Failure scenario:** a new test uses a fresh LiteSVM without setting the clock and asserts the wrong behaviour.
- **Resolution (proposed):** `require!(now > 0, MutavError::InvalidParameter)` in `handle_adjust_cover`, or keep fixtures off a zero clock (`claim_invariants.rs` already uses `.max(1_750_000_000)`).
- **Reference:** spec §5.2.

#### L-R1-5. A later binary that tightens `MAX_COVER_ADJUST_VALIDITY_SECS` would make every `set_config` fail for a while

- **Severity:** Informational ◐. Cannot happen under this binary.
- **Location:** `instructions/admin/mod.rs:120-127` (`validate_config` requires `0 ≤ max_cover_adjust_until ≤ now + 45 days` on every `set_config`).
- **Description:** under this binary the bound cannot brick `set_config`: a valid value only becomes more valid with time, the cluster clock does not go back, and a past date is allowed. A later upgrade that lowers the constant (say to 30 days) would refuse every `set_config` until the stored date fits, unless the same call also lowers field 114.
- **Impact:** for up to the difference (15 days in the example), unrelated changes fail with `InvalidParameter`, including an emergency lowering of `coverage_ratio_bps`, unless the proposal also carries field 114.
- **Failure scenario:** field 114 is set to `now + 44 days`; an upgrade sets the constant to 30 days; the next day an emergency `set_config` fails.
- **Resolution (proposed):** a comment on the constant ("never lower without migrating `max_cover_adjust_until`"), or check the date bound only when field 114 is in the change set and accept any stored value otherwise. The rollback form of the same mechanism is NEW-R2-2.
- **Reference:** ADR 0026 (whole-config validation).

#### NEW-R2-1. A rollback to v1 leaves stale pending data on closed guarantees

- **Severity:** Informational ◐. Harmless on chain; misleads off-chain readers.
- **Location:** `state/guarantee.rs:51-63`; layout rule R6 (bytes survive a rollback).
- **Description:** after this binary is deployed and a proposal is pending on guarantee G, a rollback to `v1.0.0-devnet` runs v1's `close_guarantee`, which does not clear `pending_*`. After a re-upgrade, G is `CLOSED` with `pending_at != 0`.
- **Impact:** none on chain: finalize fails `GuaranteeNotActive` (`adjust_cover.rs:181`), `adjust_cover` fails `AdjustmentPending`, and `cancel_cover_adjustment` (no status check) clears it. Readers that trust `pending_at != 0` show a phantom proposal.
- **Failure scenario:** as described.
- **Resolution (proposed):** a rollback runbook step: cancel every pending adjustment (or let it finalize) before rolling back. Readers treat `pending_at` as meaningful only while `status == ACTIVE`.
- **Reference:** spec §14.2, §14.5.

#### NEW-R2-2. After a rollback from a binary with wider bounds, `set_config` fails until fields 113/114 are reset

- **Severity:** Informational ◐. Recoverable in one transaction.
- **Location:** `instructions/admin/mod.rs:116-127`, called on every `set_config` (`set_config.rs:181`).
- **Description:** a later binary raises `MAX_COVER_ADJUST_VALIDITY_SECS` to 90 days and the protocol admin posts `until = now + 80 days`, or a `max_cover_adjust_bps` above 5,000. On rollback to this binary, every `set_config` revalidates the whole config and fails `InvalidParameter`.
- **Impact:** the `/admin` compose path sends only a diff, so its form fails and the proposal must be hand-built with compliant values for 113/114.
- **Failure scenario:** as described; a `CoverageRatioBps` change after the rollback fails.
- **Resolution (proposed):** none in code. Rollback runbook: "reset fields 113/114 into this binary's bounds in the first `set_config`".
- **Reference:** ADR 0026; L-R1-5.

#### NEW-R2-6. The `MAX_CONFIG_PARAMS` comment is now false

- **Severity:** Informational ◐.
- **Location:** `constants.rs:131-133` ("There are fewer settable fields than this"); there are now exactly 16 `ConfigParam` variants.
- **Description and impact:** the comment no longer holds. The next variant makes "set everything in one call" impossible, which is harmless because `set_config` is sparse.
- **Failure scenario:** none; a reader is misled.
- **Resolution (proposed):** reword to "at most as many settable fields as this".
- **Reference:** spec §9.

### 4.2 Documentation, tests and tooling

#### L-R2-3. Stale padding figures in the spec

- **Severity:** Informational ◐.
- **Location:** `docs/spec.md:1488` (`Caps` row: `_reserved` 32, spare 8; now 30 and 6); `docs/spec.md:1475` (rule R2 says nested structs end with `[u8; 32]`); `docs/spec.md:1491,1508` (`ClaimFiling._reserved` 192, while `state/claim.rs:58` is 190, already at base).
- **Description and impact:** the layout table disagrees with the code. A later carve planned from the spec could overrun.
- **Failure scenario:** a carve sized from the spec's 8 spare `Caps` bytes fails the size assert, or worse, is redesigned on wrong numbers.
- **Resolution (proposed):** set the `Caps` row to `30 | ≥ 24 | 6`, reword R2 ("their own `_reserved`, 32 at v1"), and correct `ClaimFiling` to 190 (spare 76).
- **Reference:** spec §14.2.

#### L-R2-4. Carve tests miss a few assertions

- **Severity:** Informational ◐. Behaviour is correct by construction; these are regression guards.
- **Location:** `tests/tests/layout/book.rs:52-59` (v1-zero decode for 3 of the 6 `Guarantee` carves: not `pending_default_cover`, `pending_exit_cover`, `pending_refs_hash`); `tests/tests/layout/main.rs:355-383` (`committed_fixtures_decode` does not assert `max_cover_adjust_until == 0` or `caps.max_cover_adjust_bps == 0`); `tests/tests/guarantees.rs:401-417` (padding survives `close_guarantee` only).
- **Description and impact:** a later change that broke these fields' zero default or padding preservation would not be caught.
- **Failure scenario:** a future carve shifts an offset; the missing assertions do not fail.
- **Resolution (proposed):** add the three fields to the zero assertion; assert both new fields are 0 in `committed_fixtures_decode`; extend the `Guarantee` padding test with `[0xa5; 131]` across propose → finalize and propose → cancel.
- **Reference:** spec §14.7.

#### NEW-R2-5. `idl-compat` accepts any type for a carved field (rule R3 not enforced)

- **Severity:** Informational ◐. Not triggered here: the carves are `i64`, `u64`, `u16` and `[u8; 32]`.
- **Location:** `scripts/idl-compat.ts:194-220` (`checkStruct`).
- **Description:** a field carved from `_reserved` passes with any type.
- **Impact:** a future carve of a `bool` or a Borsh enum would pass, and any non-0/1 padding byte left by an older binary would make the account undecodable.
- **Failure scenario:** a `bool` flag is carved; one account has a stray padding byte; every instruction touching it fails to deserialize.
- **Resolution (proposed):** in `checkStruct`, reject `bool` and `defined` enums among the carved fields (`fb[kept.length .. fb.length-1]`).
- **Reference:** spec §14.2 (rule R3).

#### S-R3-6. `MUTAV_MODEL_SEED` falls back silently on a value that does not parse

- **Severity:** Informational ◐.
- **Location:** `tests/tests/adjust_cover_props.rs:1882-1887`; `.github/workflows/ci.yml:84`.
- **Description and impact:** a value that does not parse falls back to the default seed, so a typo in CI would quietly run seed 1 twice and lose the coverage of the second seed.
- **Failure scenario:** `ci.yml` sets `MUTAV_MODEL_SEED=0x2a` and the test runs seed 1.
- **Resolution (proposed):** panic on a set value that does not parse.
- **Reference:** none.

### 4.3 Governance, app and deploy

#### NEW-R3-6. The 48-hour veto on a pending cover adjustment has no alert and no tool

- **Severity:** Medium ✅. The veto is the guard ADR 0032 relies on, and today nothing watches for it or can exercise it. No live exposure while `caps.max_cover_adjust_bps == 0`, the default.
- **Location:**
  - `scripts/governance/lib/checks.ts:151-193` (`checkConfig` reads only the config account, never guarantees, their pending adjustments or `CoverAdjustmentProposed` events);
  - `app/lib/server/compose.ts` (no case for `adjust_cover`, `cancel_cover_adjustment` or `finalize_cover_adjustment`);
  - `cancel_cover_adjustment` appears only in the `app/lib/roles.ts` and `app/lib/operator.ts` lists; no script under `scripts/` composes it.
- **Description:** ADR 0032 lets the pauser or a guardian cancel a proposal during the 48-hour delay. Nothing alerts them that a proposal exists, and they have no app or CLI path to send the cancel.
- **Impact:** a compromised operator key can propose the full cap on many guarantees. After 48 hours anyone finalizes, and the reserved cover grows. An adjustment does not pay out by itself, but it uses up free capital (new guarantees and fills are refused sooner) and enlarges the cover that can be claimed (see NEW-R1-1).
- **Failure scenario:** with field 113 at 1,000 bps, the attacker proposes +10% on all 97 guarantees of the month-6 book (about R$384k of extra cover). Nobody is alerted. 48 hours later a single transaction batch finalizes them.
- **Resolution (proposed):** both are **gates before field 113 leaves 0**, and belong on ADR 0032's "enable adjustments" checklist:
  1. a governance watch check that lists guarantees with `pending_at != 0` (or `CoverAdjustmentProposed` logs in the window) and raises HIGH above an expected count or bps;
  2. a `scripts/devnet` cancel command with a pauser or guardian signer (Ledger-capable), and a short runbook.
- **Reference:** ADR 0032; `docs/security/governance-watch.md`, `docs/security/incident-response.md`.

#### A-R3-10. `/api/tx/build` lets `req.caps` set the cover adjustment cap, although the code says the forms never edit it

- **Severity:** Low ◐. A signer is still warned, but the guard is only a comment.
- **Location:** `app/lib/server/compose.ts:655` (spreads `...(req.caps ?? {})` after `maxCoverAdjustBps: c.caps.maxCoverAdjustBps`); `app/app/api/tx/build/route.ts:28` (body decoded untyped); `app/lib/admin.ts:72` (`capsError` checks only min ≤ max).
- **Description:** the server composes whatever caps the request carries. The comment and `CONFIG_FIELD_NOT_EDITED` say the forms cannot change field 113.
- **Impact:** a member, or a script driving the app, can compose a Squads `set_config` that switches adjustments on. The decoder flags it (`FLAG_ANY_CHANGE`) and the watch alerts. The same holds for the other locked carves (`stressBuffer`, `maxQueueWaitSecs`, `maxReinstateAge`).
- **Failure scenario:** a POST with `caps: { maxCoverAdjustBps: 450 }` yields a proposal carrying param 113.
- **Resolution (proposed):** pick only the six keys in `tx-kinds.ts:78` from `req.caps` (or reject unknown keys with a `ComposeError`), then apply the on-chain value of every locked carve last. One test: `caps.maxCoverAdjustBps` in a request yields no param 113.
- **Reference:** audit #2 NEW-R3-2 (decoded config changes).

#### A-R3-11. The role map lists `cancel_cover_adjustment` as operator-only

- **Severity:** Low ◐.
- **Location:** `app/lib/roles.ts:101`; `app/lib/operator.ts:39-43`.
- **Description:** the pauser and guardian views (`instructionsBy`) do not show the veto ADR 0032 expects them to use.
- **Impact:** a pauser opening the app during an incident does not learn that the cancel is their duty.
- **Failure scenario:** a guardian looks for the veto in the app during the 48 hours and finds it listed under the operator only.
- **Resolution (proposed):** allow a role list (`["operator", "pauser", "guardian"]`), or add a pauser duty entry that points to the cancel runbook of NEW-R3-6.
- **Reference:** ADR 0032; NEW-R3-6.

#### A-R3-12. The field 114 risk text is relative, not time-aware

- **Severity:** Informational ◐. An over-flag; no under-flagging found.
- **Location:** `app/lib/config-diff.ts:131`.
- **Description:** 0 → date and any later date are flagged; 113 is flagged on any change; shortening and 0 → 0 are unflagged and safe. A date already in the past is still labelled "turns adjustments on".
- **Impact:** a signer sees a warning that is not true, which trains them to ignore warnings.
- **Failure scenario:** a proposal sets field 114 to a past date as an off switch and shows "turns adjustments on".
- **Resolution (proposed, optional):** compare with `now` and say "date already past: adjustments stay off".
- **Reference:** none.

#### S-R3-5. `expected-state.devnet.json` keeps the old `executableHash`

- **Severity:** Informational ◐. Intended flow.
- **Location:** `governance/expected-state.devnet.json`.
- **Description and impact:** the watch goes CRITICAL on the upgrade until the hash is updated. The two new fields are present (`"0"` and `0`).
- **Failure scenario:** the upgrade executes and the watch pages everyone.
- **Resolution (proposed):** put the hash update on the deploy checklist next to the two new fields.
- **Reference:** `docs/security/governance-watch.md`.

---

## 5. Design decisions taken during the review

- **NEW-R1-1's fix:** the post-adjustment approval cooldown in `pay_claim` (no new bytes), `COVER_ADJUST_CLAIM_COOLDOWN_SECS` = 60 days, landed in PR #129 before merge, with the ADR 0032 amendment and the spec §5.2 update.
- **The enable gate:** field 113 stays 0 until NEW-R1-1's fix, the pending-adjustment watch check and the cancel command and runbook (NEW-R3-6) have landed. All three are in PR #129.

The review itself records findings and proposed fixes only. Julia decides each one; fixes come as separate commits or PRs that cite the finding IDs, each with its tests first. This report is updated with each finding's resolution as its fix lands.

---

## 6. Confirmed-sound properties

**New instructions (R1)**
- **Account binding.** All three instructions bind `config` by `[CONFIG_SEED, reserve_mint]` and bump, `state` and `reserve` by seeds on `config`, and `guarantee` by `[GUARANTEE_SEED, config, id]`. Configs and guarantees cannot be mixed, and the event `id` equals `g.id` through the seed. `reserve` is the PDA token account, owner-checked by `InterfaceAccount`.
- **Signers and roles.** `adjust_cover` needs `is_operator` (default or revoked keys refused). `cancel_cover_adjustment` takes the operator, a non-default pauser or a non-default guardian slot; the protocol admin and a pending operator are refused, and a guardian of one config cannot cancel on another. `finalize_cover_adjustment` has no signer by design.
- **Window arithmetic.** `in_new_window` uses checked subtraction, refuses `k = 0` and requires `k > ⌊max(0, last − anchor)/Y⌋`; a property test checks it against an enumeration oracle at i64 extremes. The const assert `DELAY < WINDOW ≤ INTERVAL` plus the 30-day expiry mean a finalize cannot fall into a later window. The earliest second step follows the first by about Y − W (335 days).
- **Re-checks at finalize.** `check_step` runs against current state: pause, mode, frozen reserve, under-coverage, `ACTIVE`, open or paid claims, the cap and its date, per-leg bounds against current covers, `max_cover_per_guarantee`, and the coverage post-condition with current `c`, provisions, `stress_buffer` and `brs_balance`. A cap raised after the proposal cannot enlarge it; a lowered, zeroed or expired cap refuses it.
- **Pending proposals reserve no capital**, and each finalize re-checks the gate in turn, so concurrent proposals cannot overshoot free capital together.
- **Claims during the delay.** Only `pay_claim` lowers `open_claims`, and there is no reject path, so a claim filed during the delay blocks the finalize for good (but see NEW-R1-1 for claims filed after).
- **Invariants 2, 3 and 18.** Finalize adds `Δ = new_total − old_total` to `remaining_cover_total` only when nothing is paid; provisions and paid amounts are untouched; `close_guarantee` releases the remaining cover from the adjusted covers. A proposal changes no total.
- **Coverage gate** mirrors `register_guarantee` (`register_guarantee.rs:74-108`); required coverage rounds up and `state.coverage_required` is rewritten from the same inputs.
- **Rounding and overflow.** `max_adjusted_cover` is a u128 floor in the reserve's favour and fails on u64 overflow; totals use checked adds; a zero leg stays zero.
- **`close_guarantee`** clears pending for both close reasons; a closed guarantee cannot be finalized.
- **`set_config` 113/114.** Variants appended, field ids new, `CONFIG_FIELDS` extended, duplicates refused, a negative date refused, a past date accepted as an off switch, neither field in `NEEDS_REFRESH`. `CapsInput` and `apply_caps` never touch field 113, and `initialize` writes 0 to both, so the feature starts off.
- **Compute and transaction size** are trivial: no CPI other than `emit_cpi`, about six accounts, 80 bytes of arguments.
- **Griefing.** A permissionless finalize can only apply what the operator proposed, when the program allows it. A single guardian can veto every proposal, which is within its power to pause.
- **Pause.** Pause alone blocks every finalize. A pending proposal expires 30 days after it was proposed.

**Equivalence of touched existing code (R2)**
- Every touched site is equivalent to the base for v1 accounts (new fields zero). The only new behaviour in existing instructions is `close_guarantee` zeroing the four pending fields and `validate_config` bounding fields 113/114.
- No `_reserved` byte is read by program logic (tests only).
- Sizes are pinned: `VaultConfig` 1,181 bytes (`_reserved` 411 → 403), `Caps` 106 (32 → 30), `Guarantee` 377 (203 → 131, still ≥ the 88 bytes ADR 0012 needs). Offsets after the carves do not move; pattern round trips pass.
- Discriminators, error codes, existing events, account order and `ConfigParam` tags are unchanged: seven errors appended after `ClaimRevisionMismatch`, three events and three entry points added, `MaxCoverAdjustBps` = tag 14 and `MaxCoverAdjustUntil` = tag 15 appended.
- `register_guarantee`, `file_claim`, `pay_claim`, `refresh` and `coverage.rs` have no diff.
- `initialize`'s new Clock read cannot fail in practice; v1 configs (0/0) pass the new `validate_config` checks.
- `idl-compat` run against the released `v1.0.0-devnet` IDL: no incompatible change.
- Field id 114 for a top-level field sits in the `Caps` range 100..199; this is documented in spec §9 with precedent (`caps.max_nav_move_bps` = 206), and no consumer infers type from the range.

**Off-chain (R3)**
- **Decoder.** `FIELD` maps both variants; `configFieldValues` reads both fields, so `from` is real; written-equal fields are still listed; the no-config path flags both. The three adjustment instructions inside a Squads proposal are flagged as not protocol-admin instructions (`proposal-decode.ts:316`); `verify-proposal` rates any other MUTAV instruction `high`.
- **Client.** `configParamsDiff` emits 113/114; 16 kinds = `MAX_CONFIG_PARAMS`; carves match the program; `finalize_cover_adjustment` has no signer and no payer, `adjust_cover` and `cancel_cover_adjustment` take the right signers, matching the IDL. The CI stale-client gate is unchanged.
- **Watch.** Both fields are in `ExpectedState`, parsed strictly, compared at HIGH severity and covered by tests.
- **Supply chain.** No change to `package.json`, lockfiles or Cargo manifests.
- **Devnet compose.** `composeSetCaps` carries both fields from chain, so there is no reset.
- **No keys.** No signing code was added to the client or the app server.

---

## 7. OWASP Smart Contract Top 10 (2026): changes since the last review

The full mapping is in the pre-devnet review, and the design checklist is in [Reviews and audits](../security/reviews-and-audits.md#owasp-smart-contract-top-10-2026-as-a-checklist). This table shows only what changed with PR #129.

| Category | Change | References |
|---|---|---|
| SC01 Access Control | New roles on new instructions are bound correctly. The pauser and guardian veto has no tool and is hidden in the app's role map; the app composes a locked cap from an untyped request. | NEW-R3-6, A-R3-11, A-R3-10 |
| SC02 Business Logic | A raised cover can be claimed and paid without approval in the finalize transaction; the correction window is only the delay. | NEW-R1-1, NEW-R1-3 |
| SC03 Price Oracle Manipulation | No change. Still no oracle read; the cap step is fixed at proposal, not read from an index. | Section 6 |
| SC04 Flash Loan Attacks | No change. Not applicable. | |
| SC05 Lack of Input Validation | Fields 113/114 are bounded. Zero-time sentinels; a Clock-dependent whole-config bound that later binaries can trip; carved-field types not checked by `idl-compat`. | NEW-R1-4, L-R1-5, NEW-R2-2, NEW-R2-5 |
| SC06 Unchecked External Calls | No change. The new instructions make no CPI other than `emit_cpi`. | Section 6 |
| SC07 Arithmetic Errors | No change. Window arithmetic and cover rounding confirmed sound. | Section 6 |
| SC08 Reentrancy | No change. Not applicable. | |
| SC09 Integer Overflow and Underflow | No change. Checked adds and u128 math in the new code. | Section 6 |
| SC10 Proxy and Upgradeability | Carves and IDL are compatible. Rollback leaves stale pending data and can block `set_config`; the watch's expected hash needs a deploy step. | NEW-R2-1, NEW-R2-2, S-R3-5, L-R2-3, L-R2-4 |

---

## 8. Deferred items and residual risks

### 8.1 Not reviewed in depth

- PR #133 (tests and one spec sentence).
- Docs PRs #125 and #131.
- The deployed bytes: this audit covers PR #129 at `23d9ce4`, not what runs on devnet.

### 8.2 Proposed gates before field 113 leaves 0

- NEW-R1-1's approval cooldown in `pay_claim`, with the ADR 0032 amendment.
- A governance watch check for pending adjustments (NEW-R3-6).
- A pauser and guardian cancel command, Ledger-capable, and its runbook (NEW-R3-6).
- The app role map shows the veto (A-R3-11), and compose cannot set field 113 from a request (A-R3-10).

### 8.3 Carried forward

- The full audit after the layout pass of ADRs 0033, 0035 and 0036.
- Audit #2's open findings and gates (its section 8.3), unchanged by this PR.
- An independent audit before outside capital.

### 8.4 Residual risks

- **While adjustments are off** (field 113 = 0, the default), the new instructions refuse every proposal, so neither Medium finding is exposed.
- **Once adjustments are on,** a compromised operator can raise covers by one cap step per guarantee per year. Money out stays inside the claim caps that already bound an operator compromise; with NEW-R1-1's fix, a claim on freshly raised cover also needs a protocol-admin approval.
- **A wrong proposal not caught within 48 hours stays** until the guarantee closes (NEW-R1-3). It costs coverage headroom only.
- **A rollback** leaves stale pending data and may need fields 113/114 reset in the first `set_config` (NEW-R2-1, NEW-R2-2).
