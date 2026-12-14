# MUTAV reserve program: internal audit #5, the layout pass

*Review date: 2026-12-09. Target: PR #187 (`feat/layout-pass`) at [`41c854d`](https://github.com/mutav-finance/mutav-protocol-solana/commit/41c854d), against base [`5ed7769`](https://github.com/mutav-finance/mutav-protocol-solana/commit/5ed7769) (`main`, the pilot program). Reviewed by the MUTAV team with AI-assisted adversarial review. This is an internal review, not an independent audit.*

**Status: final.** Merged with its fixes in [#187](https://github.com/mutav-finance/mutav-protocol-solana/pull/187) (`d30b1e8`, 2026-12-10). Of 30 findings (4 Medium, 15 Low, 11 Informational), 26 are fixed, including all four Mediums and S-R4-3 (closed by #170); NEW-P2-2 and AV-P2-4 are fixed in part (re-checked 2026-12-14). Two Informational findings stay open: AV-P1-1 and AV-P1-2. The follow-up review's 14 findings and the delta re-review's 4 are fixed or documented. Current status of every finding: [known issues](../security/audit-package/known-issues.md).

This is an **internal review, not an independent audit.**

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

PR #187 is the layout pass of ADRs 0033–0036 and 0038: segmented reserves (`ReserveConfig` per reserve under one `ProtocolConfig`), the role split and its hardening, products as on-chain accounts, the lean guarantee record with per-agency `AgencyBook`s, the generic lifecycle (liability end, claims tail, record reclaim), sequenced and hashed reserve events (ADR 0036 decision 14), the pending-config path for loosenings (ADR 0038 decision 7) and durable-nonce refusal on protocol-admin instructions. It also claims to fix outside-review issues #139 to #144.

This is the full audit that audit #3 deferred to after the layout pass. It had three goals:

- find security and economic faults in the new layout, its writers and its lifecycle, under a compromised operator key and a careless protocol admin;
- check the principles the design states: a claim payment is never refused for coverage, cap-bounded loss for a compromised operator key, no signing-key code, Σ books == `VaultState`, every reserve event sequenced and hashed, loosenings wait the config delay, nonce refusal, role distinctness;
- check the off-chain support (client, pilot app, governance watch, verify-proposal, release and CI) for gaps that would weaken those guards.

### 1.2 Scope

| Component | Path | Range | Files changed | Notes |
|---|---|---|---|---|
| Program | `programs/mutav` | `5ed7769..41c854d` | 63 | +8,483 / −2,259. New account set, writers, lifecycle, events, pending-config path, nonce refusal. |
| Tests | `tests/` | `5ed7769..41c854d` | 53 | Read, not run. |
| Client | `clients/js` | `5ed7769..41c854d` | 203 | Mostly Codama-generated; hand-written reads, hashes and the event decoder reviewed. |
| Pilot app | `app/` | `5ed7769..41c854d` | 68 | Proposal decoder, composers, read routes and cache. |
| Scripts and CI | `scripts/`, `governance/`, `.github/` | `5ed7769..41c854d` | 37 | Governance watch, verify-proposal, deploy and release, gitleaks. |

The whole PR is 440 files, +68,587 / −17,807 lines, most of it tests, the generated client, ADR and spec text.

What the target is, and is not:

- **The target is a PR branch, not the deployed bytes.** The live devnet deployment (`GhPkq…`) still runs the pilot program.
- **The layout is not frozen yet.** Findings that change accounts or events must be decided before the freeze.

Out of scope:

- findings of audits #1 to #4 and of the outside review (#139 to #156), unless the layout pass regressed them;
- decisions locked in accepted ADRs;
- the "Accepted deviations of the layout pass" in [known limitations](../security/known-limitations.md), which are not re-reported;
- third-party programs (Squads v4, the BRS mint program, Anchor's event CPI beyond reading its source);
- mutav-app.

### 1.3 Method

1. **Four parallel read-only finders,** on snapshots of the target and the base:

   | Finder | Area |
   |---|---|
   | P1 | Registry and claim money path: guarantees, books, filings, the lifecycle, `pay_claim`, record reclaim |
   | P2 | Config, roles and capital: reserves, products, the pending-config path, roles, guardians, the share lock, capital equivalence with the base |
   | R3 | Client and pilot app: hashes, the event decoder, book verification, the proposal decoder, composers, read routes |
   | R4 | Scripts, governance, release and CI: the watch, verify-proposal, deploy and promote, release flavours, gitleaks |

2. **Main-session verification.** Every Medium was re-checked against the source at `41c854d` by code trace. Each Medium carries a mark:
   - ✅ confirmed by reading the source in the main session (a code trace, not a test);
   - ◐ plausible from the code, a design finding whose rating depends on the threat model.

   Lows and Informationals are as the finders wrote them.
3. **One rating changed.** P1 rated L-P1-1 Low and named it a candidate Medium. The main session confirmed the trace and **raised it to Medium as a guard bypass** (section 5).
4. IDs are unique within this report and keep each finder's prefix and tag.

### 1.4 Limitations

- **This is an internal review, not an independent audit.** The reviewers had full access to the team's design intent, which can hide assumptions an outside auditor would question.
- **Nothing was built or run by the finders.** Every finding comes from reading source and documents. The main session verified the Mediums by code trace only. Every proposed fix needs a LiteSVM test in its fix PR.
- **The target is not the deployed bytes** (section 1.2). Nothing here has been sent to any cluster.
- ADR 0038 and ADR 0036 decisions 14 and 15 were read from their branches (`docs/adr-pre-audit-hardening`, `docs/adr-0036-lean-guarantee`), not from `main`.

### 1.5 Result in one paragraph

The layout holds its central properties: `pay_claim` is never refused for coverage, every writer keeps Σ books == `VaultState`, every reserve event is sequenced and hashed, the client's hashes match the program's, and loosening detection covers every direction. No Critical or High fault was found. There are four Medium findings. First, anyone can pre-fund the predictable locked-shares address of the next reserve and block every `init_reserve` for good, which becomes permanent at the freeze (AV-P2-1). Second, the operator can record a backdated liability end and release a guarantee at once, skipping the claims tail (L-P1-1). Third, the app's proposal decoder does not decode the five new protocol-admin instructions, so approvers vote on opaque loosenings (A-R3-1). Fourth, a single protocol-admin transaction can remove every guardian and the pauser at once, after which nobody can veto a pending change (NEW-P2-1, a design finding). The rest are bounds, watch and verify gaps, read paths that do not hold under load or an upgrade, and documentation. **4 Medium, 15 Low, 11 Informational.**

### 1.6 Status of earlier findings

- Outside review #139 to #144: the layout pass claims to fix them. The finders found no regression; the fixes themselves are verified with their issues.
- #145 (verify-proposal not bound to the deployment file) is still open (since closed by #170); its fix is PR #170 on `main`. S-R4-3 is the same class and must be checked against it.
- #152 (approvers vote on opaque instructions): A-R3-1 is a new instance for the instructions added by the layout pass.
- #188 (devnet short-delays build): S-R4-6 adds the release-flavour aspect.
- Audit #4 (scale) findings against the layout text: L-1 (`IncomeReceipt` size) is resolved by plan D11 (143 bytes, write-once); the rest stay with audit #4.

---

## 2. Severity definitions

| Severity | Meaning |
|---|---|
| **Critical** | Direct loss or permanent lock of reserve assets by an unprivileged party, with no precondition. None found. |
| **High** | Loss of reserve assets or an irreversible operational fault reachable through a normal path or a single compromised hot key, or a fault that would force a per-account migration after the freeze. None found. |
| **Medium** | A broken invariant, a bypass of a cap or guard, a denial of service on a core flow, or a loss that needs an unusual but realistic condition. |
| **Low** | Defence in depth, a missing bound, an edge case with limited impact, or an operational hazard with a known workaround. |
| **Informational** | Documentation, test coverage, events or code quality, with no direct security impact. |

Where a finder gave a split rating, this report uses the lower one unless the finding breaks the cap-bounded-loss principle or bypasses a stated guard.

---

## 3. Summary of findings

30 findings: **0 Critical, 0 High, 4 Medium, 15 Low, 11 Informational.**

Every finding is **Open** unless its Status says Fixed, Accepted or Via (fixed by another PR). Resolution is the proposed fix; Decision is Julia's. A fix that changes who can move reserve assets, what is gated or what the caps mean needs an ADR amendment and a spec update in the same PR.

| ID | Title | Severity | Component | Resolution | Status | Decision |
|---|---|---|---|---|---|---|
| AV-P2-1 | Pre-funding the next locked-shares address blocks every `init_reserve` | Medium ✅ | Program | Anchor-`init`-style create: top up rent, `allocate` and `assign` with the locked seeds when the address holds lamports; test pre-funding | Fixed (1c223a9) | |
| L-P1-1 | A backdated liability end releases a guarantee at once, skipping the claims tail | Medium ✅ (raised from Low) | Program | Lower-bound the end timestamp (registration time, or `now − claims_tail_secs`); or document as operator trust | Fixed (112dd27, then 5e90845) | Benchmark re-review (Julia 2026-12-09): `registered_day` swapped for `end_recorded_day`; the tail runs from `max(end, (end_recorded_day + 1) × 86_400)` (5e90845). R5P-5 moot |
| A-R3-1 | The proposal decoder does not decode the five new protocol-admin instructions | Medium ✅ | App | Decoder entries for all five; show `PendingParam` from → to and "loosens, after config delay"; test that every protocol-admin kind decodes | Fixed (fd5cd19, 63b8da9) | Benchmark re-review (2026-12-10): a cancel names its target and, live, shows the pending slot |
| NEW-P2-1 | One protocol-admin transaction can remove every vetoer, then loosen with nobody to cancel | Medium ◐ | Program, ADR 0038 | Removing or replacing a non-empty guardian slot, and revoking the pauser, go through the pending path; or snapshot the veto set per pending record | Fixed (2591de7, 0aa985b, cf6291a) | Benchmark re-review (2026-12-10): ops floor of two vetoers besides the admin in verify, verify-proposal and the watch; runbook "appoint the replacement first" |
| E-P1-1 | `record_late_settlement` checks nothing about the filing | Low | Program | Bind the filing PDA by seeds and require it empty (reclaimed); or an indexer rule | Fixed (ee40646, 62c2e93) | Benchmark re-review (2026-12-10): indexer rule in spec §5.4 and known limitations |
| A-R3-2 | Any signature keeps the `?fresh` window open | Low | App | Open the window only from `/api/tx/send` or for build-issued hashes, never on a failed transaction | Fixed (da424de, 8e0bef8) | Benchmark re-review (2026-12-10): staged WAF rule named before mainnet |
| A-R3-3 | The per-agency page is uncached and fans out to many account reads | Low | App | LRU keyed by agency and page; drop queue reads from the page path; fewer lookups | Fixed (b0d8643, 25cb02b) | Benchmark re-review (2026-12-10): page-aligned from; per-guarantee filing lookups kept |
| C-R3-1 | `verifyAgencyBook` brackets without `minContextSlot` and on the reserve-wide `event_seq` | Low | Client | `minContextSlot` on every read; bracket on book bytes or a per-book counter (pre-freeze) | Fixed (7d6197c, f596049) | Bracket on the book bytes, no per-book counter; Benchmark re-review (2026-12-10): the book in every chunk, byte-equal copies |
| C-R3-2 | `listGuaranteesByBook` reads `finalized` while books read `confirmed` | Low | Client, app | A commitment or `minContextSlot` option; pass the app's read commitment | Fixed (7d6197c, f596049) | Benchmark re-review (2026-12-10): listing bracketed by a fresh event_seq; the finding premise (finalized) was wrong: kit sends confirmed |
| A-R3-4 | An unknown event makes `/api/history` and `/api/ledger` fail after an upgrade | Low | Client, app | Catch per transaction; count undecoded events | Fixed (207454e, 1da5a0b) | Benchmark re-review (2026-12-10): per-event skip through onUndecoded |
| S-R4-1 | The pauser's cancel command needs an `agency_key` only the operator side has | Low | Scripts | Recover `agency_key` from the books the watch already reads; print it; make the flag a cross-check | Fixed (3dddcbf) |  |
| S-R4-2 | The governance watch does not compare several new config fields and roles | Low | Scripts | Compare the listed fields; require the multisig bindings in the schema | Fixed (c5f2097, 7f111d7) | Benchmark re-review (2026-12-10): exhaustiveness test against the decoders and CONFIG_FIELDS |
| S-R4-3 | verify-proposal does not bind the program ID to the deployment file | Low | Scripts | Bind to `deployments/<cluster>.json`; check against PR #170 (#145) | Via #170 |  |
| S-R4-4 | The deploy verify passes with a pending config change and skips new fields | Low | Scripts | Refuse pending configs; compare the new fields and `configDelaySecs` | Fixed (aa6cbb1, bcba7d9) | Benchmark re-review (2026-12-10): program-owned pending only; the three carves compared; coverage tests |
| S-R4-5 | `init` promotes the reserve before guardians are set, without the sandbox verify | Low | Scripts | Roles before promote; promote runs the post-deploy checks and the sandbox comparison | Fixed (3b22625, b4c00b5) | Promote runs the sandbox verify and requires guardians and the allowlist root, so roles come first; Benchmark re-review (2026-12-10): dry run runs the real promote step; runbook order |
| S-R4-8 | The gitleaks config has no rule for Solana keypairs | Low | CI | Custom rules for the JSON byte array and base58 secret forms; widen `.gitignore` | Fixed (36539d3, 25b8eec) | Benchmark re-review (2026-12-10): gitleaks in CI, pinned |
| NEW-P2-2 | Some loosenings do not wait the config delay | Low | Program, ADR 0038 | Route `promote_reserve` and `activate_product` through the pending path; document the rest | Fixed in part (0f72f67) | Julia 2026-12-09, after the benchmark re-review: `activate_product` waits the config delay from `created_at`, guardians veto by `retire_product`; `promote_reserve`, `set_allowlist_root`, `unpause` stay immediate (2db28cc), watch HIGH on each and on `ProductCreated` |
| AV-P2-2 | Role changes need every `ReserveConfig` in one transaction, with no cap on reserves | Low | Program, ADR 0033 | A `MAX_RESERVES` constant under the lock limit; correct ADR 0033 | Fixed (82b9037) | Julia 2026-12-09, option b1: permanent `OperatorKey` markers; role changes pass only the new key's marker, O(1) in reserves; a former operator key never takes a protocol role; ADR 0033 §6 corrected (lookup tables do not raise the 64-lock limit) |
| F-P2-1 | A holder self-burn keeps fees flowing to shares nobody can redeem | Low | Program | Compare against mint supply minus escrow; or document | Fixed (ee7f18c) | Julia 2026-12-09, option a′: `VaultState.unclaimed_shares`; the gate is `share_mint.supply + unclaimed_shares > LOCKED_MIN_SHARES`, BACKSTOP exempt; invariant 5 becomes ≤ |
| S-R4-6 | Nothing marks a short-delays binary; release and docs disagree on the devnet build | Informational | Scripts, CI (#188) | A build-flavour marker refused outside localnet and devnet; one devnet build, aligned docs | Fixed (bcba7d9) | release.yml features input refused off devnet; the hash is the gate; devnet is the short-delays build |
| S-R4-7 | `<FILL>` placeholders fail the watch on every run until step 4.7 | Informational | Scripts | A legacy-mode check until the redeploy, or merge with the fill | Fixed (956a713) | schedule commented out until the step 4.7 fill |
| E-P1-2 | `ClaimFiling.revision` is never incremented; two comments are stale | Informational | Program | Remove or use the field; fix the comments | Fixed (f61aed7) | field kept for the Wave 2 amend; three comments |
| F-P1-1 | The spec still states the pre-ADR 0021 payment bound | Informational | Spec | Update invariant 7 and §5 to "pays exactly the provision" | Fixed (b04f31e) | |
| AV-P1-1 | Checked book subtraction on close against saturating in `pay_claim` | Informational | Program | Use one policy; a drifted book should not block closes forever | Open | |
| L-P1-2 | At `tail_until` a claim can be filed and the guarantee released in the same second | Informational | Program | `close_allowed` uses `now > tail_until` | Fixed (211ab93) | |
| AV-P1-2 | `withdraw_excess_rent` ignores its disable bit and pause | Informational | Program | Honour `DISABLED_OP_RECLAIM` and pause, or document why not | Open | |
| AV-P2-3 | Cross-field config rules block an emergency cut; two disable bits are never read | Informational | Program | Allow a paired move that tightens on net; wire or remove the bits | Fixed (fa7151e) | Bit 0 is the per-reserve deposit stop (`request_deposit`, `fulfil_deposits` refuse, `DepositsStopped`); bit 1 refused; cross-field guards kept |
| AV-P2-4 | `initialize_protocol` accepts any `rent_collector` | Informational | Program | Apply `check_destination` kind 3 | Fixed (bcba7d9) | off-chain check in init.ts and verify.ts; known-limitations row |
| D-P2-1 | Known limitations contradict themselves on the devnet build flag | Informational | Docs, deploy | Correct the text; mainnet deploy asserts `config_delay_secs ≥ 86,400` | Fixed (bcba7d9) | row deleted; verify requires config_delay_secs ≥ 86,400 off localnet and devnet |
| I-R3-1 | The receipts read scans everything before paging; the per-agency page always reports complete | Informational | App | Page at the source; report completeness honestly | Fixed (b0d8643, 25cb02b) | honest page completeness; dataSlice receipt scan |

---

## 4. Detailed findings

Locations refer to `41c854d`. Program paths are relative to `programs/mutav/src/`. Amounts use the pilot parameters of ADR 0028 where they matter.

### 4.1 Medium

#### AV-P2-1. Pre-funding the next locked-shares address blocks every `init_reserve`

- **Severity:** Medium ✅ (code trace). Denial of service on a core flow by an unprivileged party. Not High today only because a program upgrade can fix it; **after the freeze it would be High** (permanent: no new reserve could ever be created).
- **Location:**
  - `instructions/admin/init.rs:545-557` (`lock_min_shares` calls `system_program::create_account` on the PDA `["locked_shares", reserve_config]`);
  - `instructions/admin/init.rs:161` (`args.reserve_index == protocol.reserve_count`);
  - `known-limitations.md:64` names this class for the pending-config account; this create was missed.
- **Description:**
  - `reserve_config` is `["segment", reserve_count LE]`, and the locked-shares account is a PDA of it. Both are predictable from the program ID alone, before deploy.
  - `create_account` fails with `AccountAlreadyInUse` when the target already holds lamports.
  - The reserve index must equal `reserve_count`, so the protocol admin cannot skip the blocked index.
- **Impact:** no new reserve can be created while the address holds lamports. ADR 0033's horizontal scale stops.
- **Failure scenario:**
  1. An attacker derives the locked-shares PDA for `reserve_count = 1` and transfers 890,880 lamports (rent for a 165-byte token account) to it.
  2. Every `init_reserve` for index 1 reverts with `AccountAlreadyInUse`.
  3. Index 2 cannot be used either, since the index must equal `reserve_count`. Only an upgrade recovers.
- **Resolution (proposed):** create the account the way Anchor's `init` does. If the address holds lamports, top up to rent exemption from the payer, then `allocate` and `assign` with the locked seeds; otherwise `create_account`. Add a LiteSVM test that pre-funds the address and then initializes the reserve. Sweep every other raw `create_account` on a predictable PDA for the same pattern.
- **Reference:** ADR 0033; known limitations ("Second pending config change").

#### L-P1-1. A backdated liability end releases a guarantee at once, skipping the claims tail

- **Severity:** Medium ✅ (code trace), **raised from Low by the main session.** P1 rated it Low because the reserve loses nothing; it bypasses a stated guard (the claims tail of ADR 0036 and the close rules of ADR 0012) with a single compromised operator key, which the severity table places at Medium. Julia decides the final rating.
- **Location:**
  - `instructions/operator/record_liability_end.rs:117-119` (for a reason without guarantor notice, only `ts > 0 && ts <= now`);
  - `state/guarantee.rs:166-167` (`RELEASED` from `ENDING`/`ENDED` needs only `now >= tail_until`);
  - `state/guarantee.rs:138` (`can_file` refuses after `tail_until`).
- **Description:**
  - The end timestamp has no lower bound beyond 1. It can predate the guarantee's registration by years.
  - `tail_until` is computed from the end timestamp, so a backdated end gives a tail already in the past.
  - The guarantee goes to `ENDED` and `close_guarantee(RELEASED)` passes in the same transaction, whatever the lease's real state, including a guarantee with paid claims that would otherwise wait out the tail.
- **Impact:** the agency loses live cover it is paying for, and cannot file claims the lease still allows. The reserve loses nothing; required coverage falls. The operator can do this to any guarantee without the protocol admin.
- **Failure scenario:**
  1. A guarantee is `ACTIVE`, registered on 2026-12-01, with a 90-day claims tail.
  2. A compromised operator key calls `record_liability_end` with `ts = 1` and a reason that is not by guarantor notice. Status becomes `ENDED`; `tail_until` is 1970 plus 90 days.
  3. In the same transaction, `close_guarantee(RELEASED)` passes. The tenant defaults the next month; `file_claim` fails with `GuaranteeNotActive`.
- **Resolution (proposed):** require `ts >= registered_at` (store it in the record's reserved bytes before the freeze), or, with no new bytes, `ts >= now − claims_tail_secs`, so the tail always runs at least to `now`. Or accept it as operator trust and say so in ADR 0036 and known limitations. Add a negative test with a backdated end.
- **Reference:** ADR 0036 (lifecycle, claims tail); ADR 0012 (close rules); plan D26.

#### A-R3-1. The proposal decoder does not decode the five new protocol-admin instructions

- **Severity:** Medium ✅ (code trace: none of the five names appears in `app/lib/proposal-decode.ts`). A bypass of the guard that approvers read what they sign, on exactly the instructions ADR 0038 routes through the config delay. Same class as #152.
- **Location:** `app/lib/proposal-decode.ts:126` (`CONFIG_AT`), `:342` (default `[]`), `:373` ("not an admin instruction" warning); the app composes them at `app/lib/server/compose.ts:917`, `:984`, `:1016`.
- **Description:** `ProposeConfigChange`, `CancelConfigChange`, `ActivateConfigChange`, `SetAgencyExposureLimit` and `WithdrawFiling` fall to the default branch. The `/admin` view shows a warning row and no arguments. Every loosening the app composes carries one of them.
- **Impact:** Squads approvers vote on a loosening without seeing which field moves or to what value. A blind-signed loosening reaches the config delay, where only the guardians' watch stands between it and activation.
- **Failure scenario:** the app composes `ProposeConfigChange` raising `max_claim_per_period` from R$20k to R$2M. The approver sees "not an admin instruction" with no parameters and approves, as the proposal looks like the routine ones before it.
- **Resolution (proposed):** `CONFIG_AT` entries for all five (the config account at index 3 for a reserve target or 2 for the protocol in Propose; 2 in Cancel; 1 in Activate; 2 in `SetAgencyExposureLimit`; 2 in `WithdrawFiling`). Decode `PendingParam` values as from → to, flag each "loosens, applies after the config delay". A unit test: every kind in `ADMIN_KINDS` decodes with no warning row and at least one argument. verify-proposal already does this (section 6); the app must match it.
- **Reference:** #152; ADR 0038 decision 7.

#### NEW-P2-1. One protocol-admin transaction can remove every vetoer, then loosen with nobody to cancel

- **Severity:** Medium ◐ (design finding). Medium if a compromised or blind-signed protocol-admin transaction is in the threat model, as ADR 0038's "survives any one guardian's veto" implies; Low if it is not. Julia decides the threat model.
- **Location:** `instructions/admin/roles.rs:259` (`set_guardians`, one step); `instructions/admin/revoke_operator.rs:112` (`revoke_pauser`, immediate); `state/protocol.rs:92` (`can_veto` = pauser or guardian).
- **Description:** the vetoers of a pending change are read at cancel time. Setting the guardians and revoking the pauser take effect at once, while loosenings wait the config delay.
- **Impact:** the delay protects nothing if the set of people who can use it can be emptied first. Loosenings, a protocol-admin handover or a destination change then activate unopposed.
- **Failure scenario:**
  1. One protocol-admin Squads transaction (compromised, or blind-signed as in A-R3-1) calls `set_guardians([default; 3])` and `revoke_pauser`, then `propose_config_change` raising the claim caps.
  2. Nobody satisfies `can_veto`. After the delay, anyone activates the change.
- **Resolution (proposed):** removing or replacing a non-empty guardian slot, and revoking the pauser, go through the pending path with the config delay (filling an empty slot stays instant). Or snapshot the veto set into each pending record at propose time, so later role changes do not affect it. Amend ADR 0038.
- **Reference:** ADR 0038 decision 7; ADR 0020; ADR 0034.

### 4.2 Low: program

#### E-P1-1. `record_late_settlement` checks nothing about the filing

- **Severity:** Low. **Location:** `instructions/operator/record_late_settlement.rs:37-57`.
- **Description:** the instruction takes the filing reference without checking that the filing exists, existed, or was reclaimed. Two calls can record conflicting sequenced settlement commitments for one filing.
- **Impact:** the sequenced event stream carries commitments an indexer cannot tie to a real filing. No reserve assets move.
- **Resolution (proposed):** pass the filing PDA as an `UncheckedAccount` bound by seeds and require it empty (reclaimed); or define the indexer rule that drops a settlement for an unknown or live filing.

#### NEW-P2-2. Some loosenings do not wait the config delay

- **Severity:** Low. **Location:** `instructions/admin/init.rs:447` (`promote_reserve`); `instructions/admin/products.rs` (about `:292`, `activate_product`: a new version of a masked product ID is eligible at once); `set_allowlist_root`; `init_reserve` plus `promote_reserve` in one transaction at the loosest bounds; `unpause`.
- **Description:** ADR 0038 decision 7 says loosening waits the config delay. These paths widen what the operator can do without it.
- **Resolution (proposed):** route `promote_reserve` and `activate_product` through `propose_config_change`; document the others (allowlist root, unpause, init at bounds) as accepted in ADR 0038 and known limitations.

#### AV-P2-2. Role changes need every `ReserveConfig` in one transaction, with no cap on reserves

- **Severity:** Low. **Location:** `instructions/admin/mod.rs:100` (`refuse_operator_keys` reads every reserve as remaining accounts); `instructions/admin/init.rs:376` (no cap on `reserve_count`); ADR 0033 line 94.
- **Description:** a transaction locks at most 64 accounts, and address lookup tables do not raise that limit (ADR 0033 says they do).
- **Impact:** past about 55 reserves, guardian and role changes cannot be sent.
- **Resolution (proposed):** a `MAX_RESERVES` constant well under the lock limit, checked in `init_reserve`; correct ADR 0033.

#### F-P2-1. A holder self-burn keeps fees flowing to shares nobody can redeem

- **Severity:** Low. **Location:** `instructions/operator/contribute_fees.rs:99`, `instructions/operator/sweep_income.rs:106` (gate on `shares_outstanding > LOCKED`).
- **Description:** a holder can burn shares through the token program. `shares_outstanding` is not reduced, so after every real holder redeems, the counter still exceeds the locked minimum and fees and income are accepted, accruing to shares that no longer exist.
- **Resolution (proposed):** compare against the mint supply minus escrow, or document the case.

### 4.3 Low: client and app

#### A-R3-2. Any signature keeps the `?fresh` window open

- **Severity:** Low. **Location:** `app/app/api/tx/status/route.ts:17`; `app/lib/server/read-cache.ts:136-147` (`noteTransaction`).
- **Description:** `noteTransaction` runs for any signature passed to the status route, including failed and foreign ones. An attacker polls with any signature and keeps the uncached read window open forever. Known limitations accept the window itself; this is the trigger.
- **Resolution (proposed):** open the window only from `/api/tx/send` or for hashes the build route issued; or only when the transaction touches this reserve's config or reserve account; never on `err`.

#### A-R3-3. The per-agency page is uncached and fans out to many account reads

- **Severity:** Low. **Location:** `app/app/api/accounts/route.ts:25-29`; `app/lib/server/chain.ts:327`, `:377` (`MAX_FILING_LOOKUPS`).
- **Description:** each anonymous `?agency` request runs up to 32 `getProgramAccounts` lookups plus queue reads, with no cache.
- **Resolution (proposed):** an LRU keyed by agency and page start; drop the queue reads from the page path; lower the lookup and event limits.

#### C-R3-1. `verifyAgencyBook` brackets without `minContextSlot` and on the reserve-wide `event_seq`

- **Severity:** Low. **Location:** `clients/js/src/reads.ts:207-223`, `:150`.
- **Description:** the verifier reads the book, the records and the book again, and accepts if `event_seq` did not move. Without `minContextSlot`, a later read can come from an older slot. And `event_seq` is reserve-wide, so on a busy reserve the bracket never closes.
- **Resolution (proposed):** read with context and `minContextSlot`; bracket on the book's bytes; or a per-book counter in `AgencyBook` (a program change, before the freeze; audit #4 NEW-2).

#### C-R3-2. `listGuaranteesByBook` reads `finalized` while books read `confirmed`

- **Severity:** Low. **Location:** `clients/js/src/reads.ts:150`.
- **Description:** for about 13 seconds after a write, the book shows a record the list does not, and the app's reconcile banner falsely reports the list incomplete.
- **Resolution (proposed):** a commitment or `minContextSlot` option; the app passes its read commitment.

#### A-R3-4. An unknown event makes `/api/history` and `/api/ledger` fail after an upgrade

- **Severity:** Low. **Location:** `clients/js/src/events.ts:87` (throws on an unknown discriminator); `app/lib/server/chain.ts:489-515` (rethrows).
- **Description:** a program upgrade that adds an event turns both routes into 502s until the app is redeployed with the new client.
- **Resolution (proposed):** catch per transaction in the app, skip and count undecoded events, show the count.

### 4.4 Low: scripts, governance and CI

#### S-R4-1. The pauser's cancel command needs an `agency_key` only the operator side has

- **Severity:** Low (a regression of the layout pass against audit #3 NEW-R3-6). **Location:** `scripts/release/cancel-cover-adjustment.ts:113-114`, `:137`; the watch alert at `checks.ts:396-398` (the alert prints a placeholder).
- **Description:** the layout guarantee PDA needs the agency key. The command requires `--agency-key`, which only the operator's systems hold, and the watch alert does not print it.
- **Impact:** the pauser cannot veto a burst of adjustments without a trusted source for each key.
- **Resolution (proposed):** recover `agency_key` by matching `guaranteePda(reserve, book.agencyKey, seq)` over the books `checkLimits` already reads; print it in the alert; keep `--agency-key` as an optional cross-check.

#### S-R4-2. The governance watch does not compare several new config fields and roles

- **Severity:** Low. **Location:** `scripts/governance/lib/expected.ts:194-258`; `scripts/governance/lib/checks.ts:192-283`.
- **Description:** not compared: `ProtocolConfig.reserve_count` and `product_count`, `ReserveConfig` feature flags, `mutav_capital_wallet`, the allowlist root, `reserve_admin`, `share_mint`, the token program, the KYC fields. The schema does not require `protocol.admin == multisigs.admin.vault`, `upgradeAuthority == multisigs.upgrade.vault`, or a default `configAuthority`.
- **Resolution (proposed):** compare each field; make the three bindings schema requirements.

#### S-R4-3. verify-proposal does not bind the program ID to the deployment file

- **Severity:** Low (pre-existing). **Location:** `scripts/release/lib/intent.ts:142`; `scripts/release/verify-proposal.ts:199`.
- **Description:** `mutavProgramId` comes from the intent, not from `deployments/<cluster>.json`. Same class as #145.
- **Resolution (proposed):** bind it to the deployment file; check overlap with PR #170 on `main` before fixing twice.

#### S-R4-4. The deploy verify passes with a pending config change and skips new fields

- **Severity:** Low. **Location:** `scripts/devnet/lib/compare.ts:30-58`; `scripts/devnet/lib/checks.ts:101-141` (`verify.ts`).
- **Description:** verify passes while a `pending_config` account exists, and does not compare `config_delay_secs`, `max_open_provisions`, `max_cover_adjust_bps`/`until` or `reserve_count`.
- **Resolution (proposed):** refuse when a pending config exists; compare the fields; add `configDelaySecs` to the expected state.

#### S-R4-5. `init` promotes the reserve before guardians are set, without the sandbox verify

- **Severity:** Low. **Location:** `scripts/devnet/init.ts:14-19`, `:96-98`.
- **Description:** between promote and the role step, only the pauser can veto. Promote does not run the sandbox verify.
- **Resolution (proposed):** set roles before promote; or promote runs `postDeployChecks` and the comparison with the sandbox caps, and requires guardians and the allowlist root.

#### S-R4-8. The gitleaks config has no rule for Solana keypairs

- **Severity:** Low. **Location:** `.gitleaks.toml` (replaces the shared config); `.gitignore` (only `*-keypair.json` and `keys/*.json`); `payer.json` used by `deploy.ts` and `release.yml`.
- **Description:** a 64-number JSON array or an 88-character base58 secret is not detected, and `payer.json` is not ignored.
- **Resolution (proposed):** custom rules for both forms; ignore `payer.json` and similar names.

### 4.5 Informational

- **S-R4-6. Nothing marks a short-delays binary; release and docs disagree on the devnet build** (finder rated Low/Info; #188). `release.yml` builds the default flavour for devnet while the docs say devnet runs short-delays. Upgrading a devnet that set `config_delay` to 60 s onto a default build puts it below the 24-hour floor, and the next `set_protocol_config` fails. `expected-state` says `configDelaySecs` 172,800 against 60. Fix: a build-flavour marker that `upgrade-check` and `release` refuse outside localnet and devnet; decide the devnet build; align `release.yml`, known limitations and the expected state.
- **S-R4-7. `<FILL>` placeholders fail the watch on every run until step 4.7.** The watch exits 2 from merge until the fill, and the live `GhPkq…` deployment goes unwatched. Fix: a legacy-mode check until the redeploy, or merge with the 4.7 fill.
- **E-P1-2. `ClaimFiling.revision` is never incremented; two comments are stale.** `file_claim.rs:244-246` and `approve_claim.rs:65-66` describe an older rule; `is_supported` now accepts `CLAIM_WITHDRAWN` (`state/claim.rs:48-55`). Fix: use or drop the field; correct the comments.
- **F-P1-1. The spec still states the pre-ADR 0021 payment bound.** `docs/spec.md:589` (invariant 7) and `:910`. The code pays exactly the provision (`pay_claim.rs:144-149`). Fix: update the spec.
- **AV-P1-1. Checked book subtraction on close against saturating in `pay_claim`.** `close_guarantee.rs:153-160`, `withdraw_filing.rs:129-132`. A drifted book would block closes forever; no drift path was found. Fix: one policy for all writers.
- **L-P1-2. At `tail_until` a claim can be filed and the guarantee released in the same second.** `state/guarantee.rs:138` (`now <= tail_until`) and `:167` (`now >= tail_until`). Harmless. Fix: `close_allowed` uses `>`.
- **AV-P1-2. `withdraw_excess_rent` ignores its disable bit and pause.** `instructions/public/reclaim.rs:304-331`. It moves only excess lamports to `rent_collector`. Fix: honour `DISABLED_OP_RECLAIM` and pause, or document.
- **AV-P2-3. Cross-field config rules block an emergency cut; two disable bits are never read.** `instructions/admin/mod.rs:189-195`: lowering `max_tvl` or `max_request` alone can fail a cross-field rule unless a loosening moves with it. `DISABLED_OP` bits 0 and 1 are not read. Fix: allow a paired move that tightens on net; wire or remove the bits.
- **AV-P2-4. `initialize_protocol` accepts any `rent_collector`.** `instructions/admin/init.rs:109`, including a program-owned account. Fix: apply `check_destination` kind 3.
- **D-P2-1. Known limitations contradict themselves on the devnet build flag.** `known-limitations.md:66` says no devnet build flag exists; row 41 and the short-delays flavour say otherwise. Both builds write `target/deploy/mutav.so`. Fix: correct the text; the mainnet deploy asserts `config_delay_secs ≥ 86,400`.
- **I-R3-1. The receipts read scans everything before paging; the per-agency page always reports complete.** `app/lib/server/chain.ts:422`; `?agency` always sets `listing.complete = true`. Fix: page at the source; set `complete` from the book counts.

---

## 5. Design decisions taken during the review

- **L-P1-1 raised to Medium** by the main session, as a guard bypass reachable with a single compromised operator key (section 4.1). Flagged for Julia's confirmation.
- **NEW-P2-1's rating depends on the threat model** for the protocol-admin multisig. The report rates it Medium ◐; Julia decides.

The review itself records findings and proposed fixes only. Julia decides each one; fixes come as separate commits or PRs that cite the finding IDs, each with its tests first.

---

## 6. Confirmed-sound properties

**Registry and claim money path (P1)**
- **`pay_claim` is never refused for coverage.** No coverage gate, under-coverage check or new-cover budget sits on the claim payment path; the property test is kept.
- **Σ books == `VaultState`** for every writer: register, file, pay, withdraw, end, close, reclaim.
- **Seeds bind reserve and agency:** a guarantee is `[GUARANTEE, reserve, agency_key, seq]` and cannot be read against another reserve's book or another agency's.
- **The status machine** allows only the transitions ADR 0036 and plan D26 state; `ACTIVE → RELEASED` is refused.
- **The cooldown** covers registration as well as cover adjustments.
- **Rent destinations** are `rent_collector` or the original payer, never the operator.
- **Decisions d2 and d3** use `u128` products and round up in the reserve's favour.
- **Every reserve event goes through `emit_logged`** (the `Sequenced` trait), so it carries `event_seq` and `event_hash`. The only raw emit is `RentWithdrawn`, which touches no reserve balance.

**Config, roles and capital (P2)**
- **Loosening detection** covers every direction of every field, protocol and reserve.
- **The delay** is `max(config_delay_secs, floor)`, fixed at propose; activation re-validates the whole config.
- **Roles** are two-step where ADR 0034 requires, and distinctness holds across protocol admin, pauser, guardians and every reserve's operator and pending operator.
- **Destinations** wait 48 hours plus 72 hours.
- **Nonce refusal** covers every protocol-admin instruction that the ADR lists.
- **Decision d9 seeds** and overflow checks; **d8** FIFO order; **d4** baseline; **d1** the share lock cannot be moved.
- **Capital equivalence with the base:** deposits, redemptions, fills, NAV and share math behave as on `5ed7769`, apart from the deliberate changes the plan lists (per-reserve state, the locked minimum, the new caps).

**Client and app (R3)**
- **Hashes:** `refs_hash`, `event_hash` and the guarantee leaf are byte-identical in TypeScript and Rust (shared vectors).
- **`decodeMutavEvents` cannot be forged:** it accepts an event only from an inner instruction of MUTAV signed by its event-authority PDA (Anchor 1.2.2 `handlers.rs:328`).
- `verifyAgencyBook` asserts counts and dense seqs (apart from C-R3-1's bracket); loosening checks in the app mirror the program; D28 respected; sysvar defaults correct; `withReserveConfigs` passes every reserve; claim approvals batch within limits.
- **No signing code** in the client or the app server; CSP intact; copy and banners use the agreed wording.

**Scripts, governance and CI (R4)**
- **verify-proposal decodes and risk-flags every new protocol-admin instruction,** strictly: trailing data, the sysvar address, exact remaining accounts, no address lookup tables, no raw MUTAV or loader instructions, a durable nonce fatal, a batch summary.
- `approve-claims.ts` is correct; the watch covers pending state; the composers split tightening and loosening.
- **No keys** in scripts; CI is byte-identical and SHA-pinned; `idl-compat` is stricter than before.

---

## 7. OWASP Smart Contract Top 10 (2026): changes since the last review

The full mapping is in the pre-devnet review, and the design checklist is in [Reviews and audits](../security/reviews-and-audits.md#owasp-smart-contract-top-10-2026-as-a-checklist). This table shows only what changed with PR #187.

| Category | Change | References |
|---|---|---|
| SC01 Access Control | Roles, distinctness and nonce refusal are sound. The veto set can be emptied in one step; some loosenings skip the delay; approvers cannot read five new instructions. | NEW-P2-1, NEW-P2-2, A-R3-1, AV-P2-2 |
| SC02 Business Logic | A backdated liability end skips the claims tail; a late settlement is not tied to its filing; fees can accrue to burnt shares. | L-P1-1, E-P1-1, F-P2-1 |
| SC03 Price Oracle Manipulation | No change. Still no oracle read. | Section 6 |
| SC04 Flash Loan Attacks | No change. Not applicable. | |
| SC05 Lack of Input Validation | Unbounded end timestamp and `rent_collector`; no cap on reserves. | L-P1-1, AV-P2-4, AV-P2-2 |
| SC06 Unchecked External Calls | A raw `create_account` on a predictable PDA can be blocked by pre-funding. | AV-P2-1 |
| SC07 Arithmetic Errors | No change. `u128` and rounding in the reserve's favour confirmed. | Section 6 |
| SC08 Reentrancy | No change. Not applicable. | |
| SC09 Integer Overflow and Underflow | No new fault; checked against saturating book subtraction is inconsistent. | AV-P1-1 |
| SC10 Proxy and Upgradeability / DoS | Reserve creation can be blocked (permanent after the freeze); read routes fail on a new event; release flavours are not marked. | AV-P2-1, A-R3-4, S-R4-6, D-P2-1 |

---

## 8. Deferred items and residual risks

### 8.1 Not reviewed in depth, or not checkable

- **Nothing was built or run.** Compute limits (for example `pay_claim` at 170k) are the step agents' measurements, not re-measured; behaviour under LiteSVM is inferred from the source.
- **The deployed bytes:** this audit covers PR #187 at `41c854d`, not what runs on devnet (`GhPkq…`).
- **Anchor's event CPI** was checked by reading its source (1.2.2), not by test. Squads v4 and the BRS mint program are out of scope.
- **The fixes for #139 to #144** were not re-verified here; they are verified with their issues.
- **mutav-app** (the operator path, KMS signing) was not reviewed.
- **The gitleaks rules** were read, not run against sample keys.
- Scale properties stay with audit #4.

### 8.2 Proposed gates

Before the layout freeze:

1. AV-P2-1 fixed, with a pre-funding test (after the freeze it is High and cannot be fixed).
2. L-P1-1 decided: the lower bound (needs `registered_at` in reserved bytes, or the no-byte variant), or documented as operator trust.
3. NEW-P2-1 decided: the pending path for vetoer removal, or a veto-set snapshot per pending record.
4. C-R3-1's per-book counter decided, since it changes `AgencyBook`.

Before the first loosening proposal is sent through the app:

5. A-R3-1 fixed, so approvers see every parameter.

Before mainnet:

6. S-R4-6 and D-P2-1: one marked build flavour per cluster.
7. S-R4-2, S-R4-4 and S-R4-5: the watch and the deploy verify cover the new fields, and roles are set before promote.

### 8.3 Carried forward

- Audit #4's open findings and gates, unchanged except L-1 (resolved by plan D11).
- Outside review #145 to #156 still open.
- An independent audit before outside capital.

### 8.4 Residual risks

- **A compromised operator key** can still end and release guarantees early until L-P1-1 is fixed. Reserve assets stay inside the claim caps; agencies lose cover.
- **A compromised or blind-signed protocol-admin transaction** can empty the veto set before a loosening (NEW-P2-1); the config delay then protects nothing. A-R3-1 makes the blind-signed case more likely in the app.
- **Reserve creation** can be blocked by anyone until AV-P2-1 is fixed; today an upgrade recovers it.
- The book verifier cannot prove a consistent read on a busy reserve until C-R3-1 is resolved; the coverage proof itself stays O(1) from `VaultState`.

## Follow-up review (41c854d..5ce2bcf)

A targeted review of the fixes for this audit and the layout-pass step 2.13 (ADR 0024 unsolicited money and backstops), program and TypeScript side. `pay_claim.rs` is byte-identical to 41c854d. Confirmed sound: AV-P2-1 complete; the L-P1-1 bypasses closed; the NEW-P2-1 single-change paths; skim totals against every writer; no double counting; a return cannot reach tracked money or the locked shares; every event sequenced; durable-nonce refusal; R9.

| ID | Severity | Finding | Status |
|---|---|---|---|
| R5P-1 / R5T-1 | Medium | One pending change could bundle `RevokePauser` with every `Guardian` removal (up to 8 params): each removed vetoer is barred from vetoing its own removal, so only the admin could veto, and the #192 protection was bypassed by batching. | Fixed (ca71447): a `Guardian` or `RevokePauser` param must be the only param of its proposal (`VetoerChangeMustStandAlone`). TS: verify-proposal fatal on a mixed proposal and failing on the removal of the last vetoer besides the admin (dc53b8d); the watch raises a separate CRITICAL for it (806ef6b); the composers never mix (35037e8). |
| R5P-2 | Low | `classify_unsolicited` and `return_unsolicited` move money at once, outside the config delay, with no watch signal. | Fixed (806ef6b): the governance watch alerts HIGH on every `UnsolicitedClassified` and `UnsolicitedReturned` since its last run (bounded read); runbook note (9b0e1fc). No program change. |
| R5P-3 | Info | The burn's NAV-guard credit used the last published NAV, possibly stale. | Fixed (e56a654): a burn needs `last_refresh_slot` = the current slot (`RefreshRequired`). |
| R5P-4 | Low | No counter of burned surplus shares, so `minted − redeemed` stops reconciling with `shares_outstanding`. | Fixed (e56a654): `VaultState.burned_surplus_shares_total`, carved from `_reserved` (R9 keeps 224 spare), in `UnsolicitedReturned`. Benchmark re-review (2026-12-10): invariant 6a and `assert_share_identity` (0a8cb0e) |
| R5P-5 | Info | `registered_day` floors to the UTC day, so a stated end may precede the registration by up to 86,399 s. | Documented (9b0e1fc); the composer refuses an earlier day (35037e8). |
| R5P-6 | Info | A `Lamports` return could take SOL from any program-owned account (another reserve's, the `ProtocolConfig`), with the event attributed to the calling reserve. | Fixed (e56a654): only this reserve's `ReserveConfig`, `VaultState` or vault authority. |
| R5P-7 | Info | `book_unsolicited` and `sweep_income` share the `"income"` receipt seed, so references of one kind can pre-empt the other's. | Fixed (9a03f35): `book_unsolicited` receipts use their own `"unasked"` seed (Julia 2026-12-09); the domain-separated reference forms (9b0e1fc) stay. |
| R5T-2 | Low | The runbook and spec said `/admin` checks that a return's destination sent the transfer; nothing did. | Fixed (dc53b8d, 889d813, 9b0e1fc): `ref_hash = sha256(transfer signature bytes)`; `/admin` and `verify-proposal --transfer-sig` read the transfer and check sender, amount and 30 days (`clients/js` `returnTransferProblems`). Redesigned (c03d883, Julia 2026-12-09, design B): `return_unsolicited` pays only the compliance account (`DEST_COMPLIANCE`, 48 h delay with veto); the transfer check is a record check; refunds and screening off-chain. |
| R5T-3 | Low | `deployment-and-operations.md` and `incident-response.md` still described the unsolicited instructions as a later upgrade and the backstop as `contribute_fees`. | Documented (9b0e1fc). Benchmark re-review (2026-12-10): full sweep of 32 docs, ADR 0029 amendment and a guard test (082ee6d) |
| R5T-4 | Low | The decoders said a tightening in `propose_config_change` is refused (it is accepted and waits the delay); an exposure-limit param showed no "from". | Fixed (889d813, 9b0e1fc). Benchmark re-review (2026-12-10): no-book and same-value labels (63b8da9) |
| R5T-5 | Low | `roles.ts` could put two `propose_config_change` in one Squads proposal (fails after the vote); no composer checked for a pending change. | Fixed (35037e8, dc53b8d): one per proposal, refused while one is pending (its `ready_at` shown); verify-proposal fails on two. Benchmark re-review (2026-12-10): verify-proposal warns on an existing pending slot (38da741) |
| R5T-6 | Low/Info | The watch's age walk-back could be held at HIGH by dust transfers and under-reports when the newest money leaves first. | Fixed and documented (806ef6b, 9b0e1fc): dust inflows never date the balance; the scan limits are documented. Benchmark re-review (2026-12-10): dated from the last balance at or below R$10, paged (cc4e3c4) |
| R5T-7 | Info | The `record_liability_end` composer did not check `registered_day`; the app did not show it. | Fixed (35037e8). |
| R5T-8 | Info | Return amounts in raw base units, the foreign mint not shown; the watch's veto line named the pauser even when the pauser is the one removed. | Fixed (889d813, 806ef6b). Benchmark re-review (2026-12-10): the watch prints BRS and shares (3f8eb7b) |

Added test (da02f0e): a wound-down reserve (only `LOCKED_MIN_SHARES`) with an open provision it cannot pay takes a `BACKSTOP` booking and pays the claim; the same amount as `UNSOLICITED`, and `contribute_fees`, are refused.

Not changed: guarantees registered before `registered_day` existed read 0 (no lower bound); devnet is redeployed fresh, so none exist.

## Delta re-review (..79de31a)

A re-review of the program batch and the off-chain adjustments (2026-12-10). All four fixes approved by Julia on 2026-12-10.

| ID | Severity | Finding | Status |
|---|---|---|---|
| DR-1 | Low | `propose_destination(4)` (the compliance account) checked only not-default and not-program-owned: a token account, another program's account or a key used as an operator was accepted; so was a reserve's vault authority (a System-owned PDA), and a return could then land in that reserve's own token accounts. | Fixed (a55a89b): kind 4 must be owned by the System program (a wallet or a Squads vault; a never-funded address reads as System-owned and is accepted, as for the rent collector) and its `["operator_key", key]` marker, passed as `other_account`, must not exist (`RolesNotDistinct`; wrong address `InvalidParameter`), at proposal and at activation. `return_unsolicited` refuses `compliance == vault_authority` (kind 4 is protocol-wide, so this per-reserve check sits in the return). Composers pass the marker. |
| DR-2 | Info | On devnet promote needs `compliance_account` to match the file, which only `propose_destination(4)` sets, under the fixed 48 h delay (short-delays does not shorten it); the runbook did not say so. | Documented (7add0a9): destinations.ts (compliance) → 48 h → activate before promote, in the README, the step table and the deploy diagram. The dry run proposes it and asserts that activation and promote wait; the 48 h itself cannot pass on a local validator. |
| DR-3 | Info | verify-proposal's operator-marker check skipped `accept_admin` by a vault and `activate_config_change` with `Guardian` params; the watch did not flag a pending guardian that was used as an operator key. | Fixed (4858951): both checked (the params read from the pending account); the watch raises HIGH on such a pending guardian. |
| DR-4 | Info | The `/admin` token return to the compliance account's ATA failed when the ATA did not exist. | Fixed (81374df): an idempotent ATA create first, the signing vault paying; the decoder names it. |
