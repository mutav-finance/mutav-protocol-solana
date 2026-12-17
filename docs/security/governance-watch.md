# Governance watch

This page says what the governance watch checks, how to run it, and what it cannot see. It is for multisig members, the pauser and the guardians, and for an auditor reviewing the off-chain controls.

> This page describes the program on `main`. What is deployed may differ. See [Status](../status.md).

A time lock protects the reserve only if someone notices a proposal before it executes. The governance watch is a stateless, read-only script, designed to run on a schedule. It compares the chain against a file in this repository and reports any difference, or any failure to check, as an alert.

The watch holds no keys and writes nothing on-chain. The repository is the source of truth: [`governance/expected-state.devnet.json`](../../governance/expected-state.devnet.json) says what the multisigs, the program and the MUTAV config must look like, and every executed proposal updates it in a reviewed PR.

It is one alert channel. A second, independent alert channel is required before L1 ([baseline](baseline.md#l1-capped-pilot-on-mainnet)); which one is open.

## What it checks

A test keeps the coverage complete: every decoded `ProtocolConfig` and `ReserveConfig` field, caps included, is compared or listed in `WATCH_IGNORED` with a reason, and every mutable name in the program's `CONFIG_FIELDS` is compared (audit #5 S-R4-2). Only reserve 0 and version 1 of product 1 are watched; a second reserve or product needs its own entry.

In the table, "vetoer" means the pauser or a guardian. Bracketed IDs name the review finding or decision a check comes from.

| Check | What is compared | Severity |
|---|---|---|
| Multisigs (protocol admin, upgrade) | Owner is Squads v4; the vault PDA derives from the multisig; exact members and permissions, threshold, time lock and `config_authority` (expected `Pubkey::default()`, an autonomous multisig). | CRITICAL |
| Proposals | Every transaction index above `lastKnownTransactionIndex`. Each is reported with the intent path `governance/intents/<cluster>/<first 8 chars of the multisig>/<index>.json` and whether that file is committed. No intent file: "unexpected proposal: run `bun run verify-proposal` before anyone approves". Also any proposal at or below the mark whose status is Active or Approved [#147]. | HIGH |
| Program | Owner is BPF Loader Upgradeable; ProgramData upgrade authority equals the upgrade vault; the executable hash (sha256 of the program bytes, trailing zeros trimmed, as `solana-verify get-program-hash`) equals `program.executableHash`; off localnet and devnet, ProgramData holds no `short-delays` build-flavour marker (`MUTAV_BUILD_FLAVOUR=short-delays`, #188), whatever hash the file expects. | CRITICAL |
| `ProtocolConfig` | `admin`, `pauser`, guardians and the two-vetoer floor, `rent_collector`, `compliance_account`, `config_delay_secs`; every pending protocol-admin, pauser, rent collector or compliance handover (with ready and expiry times). For a pending protocol admin, the message also says whether the key is vault 0 of `protocol.pendingAdminMultisig`, an autonomous Squads v4 multisig with a time lock at or above `multisigs.admin.timeLockSecs`. If the file does not name that multisig, or any part fails, it says the key is NOT shown to be such a vault: veto it. [[ADR 0040](../decisions/0040-accept-operator-waits-the-config-delay.md)] | CRITICAL |
| Operator-key markers | A key once used as an operator never takes a protocol role. For each protocol role key (the protocol admin, the pauser, the guardians, a pending protocol admin or pauser), the `["operator_key", key]` marker must not exist as a program account. The program refuses such a key, so a hit means the chain or the program is not what it should be. At most 7 reads. [audit #5 AV-P2-2] | CRITICAL |
| `ProtocolConfig` | `fee_take_bps`, `min_coverage_ratio_bps`, `max_cover_adjust_bps_ceiling`, `reserve_count`, `product_count`, the pause flag. | HIGH |
| `ReserveConfig` (reserve 0 only) | Index, jurisdiction, `reserve_mint`, `operator`, `reserve_admin`, `share_mint` (its PDA), `reserve_token_program`, `payments_account`, `treasury_account`, `mutav_capital_wallet`, KYC attester and program; every pending operator handover or money destination. | CRITICAL |
| `ReserveConfig` (reserve 0 only) | Every decoded cap (one missing from the expected state is a finding), `coverage_ratio_bps`, `max_cover_adjust_until`, `product_mask`, risk band, `close_delay_secs`, `settle_grace_secs`, `disabled_ops`, the sandbox flag, allowlist root, attestation type and epoch, `feature_flags`. | HIGH |
| External slot, when the reserve has one | `max_held_bps` is at or below the slot's `cap_bps`. The program does not check it: above the cap, a redemption fill could push the slot over it. [[ADR 0045](../decisions/0045-settlement-floor-after-each-fill.md)] | HIGH |
| `Product` (product 1 v1 only) | The sha256 of its immutable bytes (CRITICAL) and its status (HIGH). | CRITICAL, HIGH |
| Pending cover adjustments | Every `PendingAdjustment` account: the guarantee, covers before and after, step in bps and `ready_at`, which is the account's `pending_at` plus the product's `adjust_delay_secs` (at least 24 h). More than `pendingAdjustments.alertCount` (default 3) proposed in the last `pendingAdjustments.windowSecs` (default 24 h), or more than that many at the full cap: CRITICAL. The veto is [Veto a cover adjustment](incident-response.md#veto-a-cover-adjustment). [ADR 0032; audit #3 NEW-R3-6] | HIGH, or CRITICAL |
| Pending config changes | The transient `["pending_config", target]` of the protocol and of the reserve: its params, `ready_at` and expiry, and the veto (`cancel_config_change` by a vetoer or the protocol admin). [ADR 0038 d7] | CRITICAL while it can activate; HIGH once expired |
| ADR 0038 limits | From 70% of each cap: new cover in the last 31 days against `max_new_cover_per_period` (d2), `VaultState.provisions` against `max_open_provisions` (d5), and each agency's `remaining_cover_sum` against its `exposure_limit` (d3), closest first, at most 20 listed. A cap at 0 is off. | HIGH |
| Unsolicited money [ADR 0024] | An untracked surplus above R$10 in `reserve`, `pending_deposits` or `claims` (balance minus `brs_balance`, `pending_deposits_total`, `claimable_assets_total`, in BRS): run `skim`. A balance above R$10 in `unsolicited` for more than 30 days: book or return it ([runbook](incident-response.md#unsolicited-money-and-backstops)). The R$10 line is a balance rule [audit #5 R5T-6]: the watch walks the account's transactions of the last 30 days newest first (100 per page, 5 pages). A post-balance at or below R$10 among them means the money is younger than 30 days. With none, the balance the 30 days opened with decides: the pre-balance of the oldest transaction read, or the balance now when nothing moved. Above R$10, it is reported ("since before" the start of the 30 days), so many transfers under R$10 that add up above it are reported. History older than 30 days is not read (the rule does not need it, and the message says so): a node that pruned it cannot fail the run. A transaction with no post-balance for the account is skipped, never a low point. One inside the 30 days that the RPC lists but does not serve fails the check (exit 2): skipped, it could hide a low point. No low point in 500 transactions is reported as older than the scan. | HIGH |
| Unsolicited moves [audit #5 R5P-2] | Every `UnsolicitedClassified` and `UnsolicitedReturned` in the last `reserve.outflowWindowSecs` (7 h, longer than the 6-hour interval the watch is designed for, so each run covers the time since the last), read from the [reserve state scan](#reserve-state-scan). Amounts in BRS and shares; foreign tokens in base units with their mint, lamports as lamports [audit #5 R5T-8]. `classify_unsolicited` and `return_unsolicited` move money at once, outside the config delay: check each one against the [runbook](incident-response.md#unsolicited-money-and-backstops) (classify only after every statement of the period was swept; a return goes only to the compliance account, which the program enforces; check `ref_hash` names a real transfer into the reserve). | HIGH |
| Immediate loosenings [audit #5 NEW-P2-2] | Every `promote_reserve` (`ReservePromoted`) and `set_allowlist_root` (`AllowlistRootUpdated`) of the last `reserve.outflowWindowSecs` in the [reserve state scan](#reserve-state-scan), and every `unpause` (`Unpaused`), `create_product` (`ProductCreated`) and `activate_product` (`ProductStatusChanged` to ACTIVE) in the `ProtocolConfig`'s transactions of the same window (its own walk: 100 signatures a page, 5 pages; stopped at that bound it is HIGH "scan incomplete" too). The first three loosen without the config delay by design; confirm each was planned (an intent file), else pause and treat it as a protocol-admin compromise. A product draft activates only after the config delay from its creation: if a `ProductCreated` was not planned, retire the draft (`retire_product`, pauser or guardian) before then. | HIGH |
| Beneficiary changes [ADR 0036 d15c] | More than 3 `RefsAmended` with reason 3 (a beneficiary change) for one agency in the last 7 days, read from the [reserve state scan](#reserve-state-scan), which goes back to the start of the 7 days, so a burst of cheap `refresh` writes cannot push a change out of view. The reserve state is the one fixed account every `amend_refs` writes (the guarantee and agency book are per guarantee and per agency; the operator key would miss changes signed before a rotation). A new mandate moves no money on chain, so there is no delay to veto; the rate is the signal of a compromised operator or platform redirecting off-chain payouts: check each new mandate with the agency before any payout. | CRITICAL |
| Reserve state scan | The walks of the reserve state's transactions that the three checks above read ([how it works](#reserve-state-scan)). A walk stops at a safety cap of 10 000 signatures; hitting it is one finding, "scan incomplete: N signatures read, window not covered", with the time it reached and, for each window, "7.0 h window covered" or "NOT covered" and the same for the 7 days: events older than that time were not read, never silence. | HIGH |
| Vetoers under the floor [audit #5 R5P-1, NEW-P2-1] | Off localnet, fewer than two vetoers besides the protocol admin set now (pauser and guardians). A pending protocol change whose role param leaves none ("removes the last vetoer") or one ("under the floor of 2"): veto it unless the replacement is appointed first. | CRITICAL |
| Durable nonces | Any System nonce account whose authority is a member key of either multisig (a pre-signed approval that can be replayed later, as in the Drift incident of 2026). | HIGH |
| Reserve outflows | Sum of decreases of the reserve token account over the last `outflowWindowSecs` (7 h: a 6-hour interval plus margin) above `outflowAlertThreshold`; also a scan that hits its page bound before leaving the window. | HIGH |

How the reads work:

- **Proposals.** The Multisig account's `transaction_index` is the last index created. Indexes up to `lastKnownTransactionIndex` were acknowledged by the PR that raised it. For each newer index the watcher checks whether the transaction and proposal PDAs exist. It lists at most 20 new indexes per multisig. It also decodes the Proposal of every index from 1 (`getMultipleAccounts`, 100 per call) and alerts on any Active or Approved one, whatever `lastKnownTransactionIndex` says: Squads v4 still executes an Approved proposal after it goes stale, and only a threshold cancel ([signing ceremony](signing-ceremony.md) step 14) stops it. Full transaction decoding is `verify-proposal`'s job ([`verify-proposal.md`](verify-proposal.md)); the two share the Squads PDAs and the Proposal decoder (`scripts/release/lib/squads-tx.ts`).
- **Nonce accounts.** `getProgramAccounts` on the System program with a `dataSize` filter of 80 and a `memcmp` on the authority at offset 8, once per member key. The layout (solana-sdk `nonce/src/state.rs` and `versions.rs`, bincode) is: `0..4` `Versions` tag (u32), `4..8` `State` tag (u32), `8..40` authority, `40..72` durable nonce, `72..80` lamports per signature. `State::size()` is 80.
- **Pending cover adjustments.** Read from the transient `PendingAdjustment` accounts of the MUTAV program, never by scanning every guarantee. Each one's guarantee and product are then read and decoded with the client; `ready_at` is `pending_at` plus that product's `adjust_delay_secs`. Each pending adjustment is reported on every run until it is finalized or cancelled. The product delay is at least 24 hours, so a 6-hour interval leaves at least 18 hours to veto.
- **Agency books.** One `getProgramAccounts` on the MUTAV program, filtered by the `AgencyBook` discriminator and data size: one account per agency, never closed. At scale (thousands of agencies), read the books near their limit from the platform event indexer instead and spot-check them against the chain (TODO(indexer) in `scripts/governance/lib/source.ts`). The new-cover window is rolled to the run's time the way `register_guarantee` rolls it.
- **Outflows.** `getSignaturesForAddress` on the reserve token account, newest first, 100 per page and at most 5 pages; then each successful transaction's pre and post token balances for that account (lookup-table addresses included). Balances count every transfer out, CPIs included. Claim payments, redemptions and fee takes are legitimate outflows: set the threshold above the normal 7-hour volume.
- <a id="reserve-state-scan"></a>**Reserve state scan.** Unsolicited moves, immediate loosenings and beneficiary changes all read events of instructions that take the reserve state (`VaultState`) account, so the watch walks that account's transactions (`getSignaturesForAddress`, newest first, 1 000 a page) instead of one walk per check. It walks twice: the last 7 h for the unsolicited moves and immediate loosenings, then the 7 days of the beneficiary rule. The second walk fetches no transaction of the first again (see Transactions below); it exists so that a transaction older than 7 h that the RPC does not serve fails only the beneficiary check, and what happened since the last run is still reported. Each successful transaction is fetched and its events decoded; a missing block time counts as inside the window. A walk stops at **10 000 signatures** (10 pages). Stopped there, the run reports one HIGH "scan incomplete: N signatures read, window not covered" (check `reserve state scan`) with the time it reached and a verdict per window: "7.0 h window covered" means the unsolicited moves and immediate loosenings are complete and only beneficiary changes older than that time are uncounted; "7.0 h window NOT covered" means all three are short. The checks still report what was read. Either way, read the reserve state's history in an explorer before closing the alert.
- <a id="transactions-per-run"></a>**Transactions.** The scans read one `getTransaction` per signature, and the source keeps each result for the run, so a transaction that several scans list (a claim payment writes the reserve state, reads the `ProtocolConfig` and moves the reserve token account) is fetched once. They go out 6 at a time (`FETCH_CONCURRENCY`); an HTTP 429 is retried with backoff per call. A listed transaction that the RPC does not serve (a lagging or pruned node) fails the check that needs it and the run exits 2: no scan skips one. Expected calls per run:
  - `getTransaction`: **S + P + T + U**, where S is the successful reserve state transactions of the last 7 days (at most 10 000), P and T the `ProtocolConfig` and reserve token account transactions of the last 7 h that are not among them (at most 500 each, usually few), and U the transactions of `unsolicited` in the last 30 days back to its last low point (at most 500, and only while it holds more than R$10).
  - `getSignaturesForAddress`: one per 1 000 reserve state transactions of the 7 days, the same again for the 7 h walk (one call unless a 7 h window holds more than 1 000), plus one per 100 for the `ProtocolConfig` and for the reserve token account (4 calls on a quiet week).
  - Example: 2 400 reserve state transactions a week (100 per 7 h) is about 2 400 `getTransaction` and 7 `getSignaturesForAddress`. At 0.2 s a call and 6 in flight that is under 2 minutes; at the cap, about 6 minutes of the job's 15. The public devnet RPC publishes a limit of 40 calls per 10 s per method, which allows about 3 600 in 15 minutes whatever the parallelism: past roughly 3 000 state transactions a week, set `DEVNET_RPC_URL` ([Alert settings](#alert-settings)), or the job times out (the alert step still runs).
  - Every run re-reads the whole 7 days: the watch is stateless. Keeping a cursor between runs (the last signature read and the events still inside the window) would cut S to the transactions since the last run; it is a follow-up, with the event indexer feed below.

Exit codes and alerts:

| Exit | Meaning | Alert |
|---|---|---|
| 0 | No findings. | None, except a heartbeat run, which reports "alive, no findings". |
| 1 | One or more findings. | Alert, run marked failed. |
| 2 | The watch could not complete: RPC error, malformed expected state, cluster refused. Findings from the checks that did run are still listed. | Alert, run marked failed. |

Silence is not success: an exit 2 alerts like an exit 1. If an earlier step fails (checkout, Bun), the alert step still runs and sends a stand-in report.

The cluster guard is the one the devnet and release scripts use ([`scripts/devnet/lib/cluster.ts`](../../scripts/devnet/lib/cluster.ts)): an explicit http(s) URL, devnet's genesis hash, mainnet refused by URL and by genesis hash. The report prints the RPC host, never the URL path, which can carry an API token.

## Run it locally

```sh
bun run governance-watch -- --expected governance/expected-state.devnet.json \
  --url https://api.devnet.solana.com --confirm-cluster devnet
```

`--url` falls back to `RPC_URL`. `--report <file>` also writes the report to a file.

## Schedule and its limits

The workflow is [`.github/workflows/governance-watch.yml`](../../.github/workflows/governance-watch.yml). It is designed to run every 6 hours and on demand (`workflow_dispatch`), with a weekly heartbeat run that reports its result even when it is 0: a missing heartbeat means the watch itself is down. The expected-state file for devnet holds placeholders until the devnet redeploy ([Status](../status.md#what-runs-where)), and the watch needs a filled file to run. Proposals are rare, so a sparse interval was chosen (founder decision, 2026-11-01).

<a id="limits"></a>

- **Only time locks longer than about 6 hours are covered.** A proposal approved right after a run can execute before the next one if its time lock is shorter than the interval. GitHub can also delay scheduled runs, sometimes by an hour or more under load. The real pilot's time locks of 24 hours (protocol admin) and 7 days (upgrade) are covered. A test deployment at the floors of 300 s and 3,600 s is not: there the watch reports what already happened.
- The outflow check samples a 7-hour window per run, so a run that is skipped or delayed past the margin leaves a gap.
- The [reserve state scan](#reserve-state-scan) reads every reserve state transaction of the last 7 days, up to **10 000**. Anyone can write the state (`refresh`) or list it in a transaction, so a spammer paying about 0.05 SOL can push the week past the cap: every such run raises HIGH "scan incomplete" and the events older than the point it reached go unreported, loud, not silent. Each transaction is fetched ([calls per run](#transactions-per-run)), so a busy week needs an RPC without the public rate limit. Before the reserve nears 10 000 state transactions a week, keep a cursor between runs or feed the events from the platform event indexer (TODO(indexer) in `scripts/governance/lib/source.ts`).
- The scans need an RPC that serves the transactions it lists inside the windows they read: 7 days of the reserve state, 7 h of the `ProtocolConfig` and the reserve token account, 30 days of `unsolicited`. One it does not serve fails the checks whose window holds it (exit 2): a failed run, never a quiet one. Nothing older is fetched.
- It is one channel. A second, independent alert channel is required before L1 and is open (SEAL guidance: at least one alert path through a party outside the core team).
- **It does not watch the external slot** ([ADR 0043](../decisions/0043-external-holdings-slot.md); built, inert). Before the slot's cap leaves 0 it needs alerts for a pending raise, a value near its maximum age, and any transfer out of the custody account that is not a `move_to_custody` or `return_from_custody`: that money still counts in the booked value until a loss is posted ([known limitations](known-limitations.md#limits-of-the-build)). Until then, check the custody account's transfers by hand before booking unsolicited money.
- It does not decode proposals. A proposal with an intent file is still HIGH until it executes and the expected state is updated; the members check it with `verify-proposal`.

## Updating the expected state

`governance/expected-state.<cluster>.json` changes **in the same PR** that records an executed proposal:

1. The intent file for index *N* is merged before the proposal is created ([signing ceremony](signing-ceremony.md)).
2. While the proposal waits, every run reports index *N* as a new proposal (HIGH). That is expected: it is the cue that the time lock is running.
3. After execution, open a PR that sets `lastKnownTransactionIndex` to *N* and changes whatever the proposal changed (a member, the threshold, a role, a cap, the executable hash after an upgrade: `program.executableHash` is the step 1 hash of [spec §14.5](../spec.md#145-upgrade-runbook), and the watch is CRITICAL until it is updated). Values come from the intent file and are confirmed on-chain by the next run.
4. For a protocol-admin handover, set `protocol.pendingAdminMultisig` to the new multisig in the same PR as the intent file. Remove it when the handover ends, with `multisigs.admin` and `protocol.admin` updated if it was accepted.
5. A cancelled or rejected proposal also raises `lastKnownTransactionIndex`, with nothing else changed.

u64 values are decimal strings (JSON numbers lose precision above 2^53). The file holds addresses and parameters only, never key material.

The parser refuses a file whose `protocol.admin` is not `multisigs.admin.vault`, whose `program.upgradeAuthority` is not `multisigs.upgrade.vault`, or whose multisigs are not autonomous (`configAuthority` the default key), so the watch can never trust a role it does not watch (audit #5 S-R4-2). Besides the fields above, it compares `ProtocolConfig.reserve_count` and `product_count` (HIGH), the reserve's `reserve_admin`, `reserve_token_program`, `mutav_capital_wallet`, KYC attester and attestation program and its `share_mint` against the PDA (CRITICAL), and its feature flags, investor allowlist root, attestation type and attester epoch (HIGH).

The committed devnet file holds `<FILL…>` placeholders for the current program's accounts. The devnet redeploy fills them and replaces the program ID, the reserve token account and `lastKnownTransactionIndex` ([Status](../status.md#what-runs-where)). Until then every placeholder is a run error.

<a id="alert-settings"></a>

## Alert settings

The alert step reads three settings from the workflow's environment. If one is missing, the step fails the run with a message that names it and links here. A secret value is never printed.

| Name | Kind |
|---|---|
| `RESEND_API_KEY` | Secret |
| `ALERT_FROM` | Variable |
| `ALERT_TO` | Variable |

## Sources

- [`scripts/governance/watch.ts`](../../scripts/governance/watch.ts), [`scripts/governance/notify.ts`](../../scripts/governance/notify.ts), [`scripts/governance/lib/`](../../scripts/governance/lib/); tests in [`scripts/test/governance-watch.test.ts`](../../scripts/test/governance-watch.test.ts) and [`governance-notify.test.ts`](../../scripts/test/governance-notify.test.ts)
- Squads v4 Multisig layout: [`scripts/devnet/lib/squads.ts`](../../scripts/devnet/lib/squads.ts)
- Nonce account layout: [solana-sdk `nonce/src/state.rs`](https://github.com/anza-xyz/solana-sdk/blob/master/nonce/src/state.rs), [`versions.rs`](https://github.com/anza-xyz/solana-sdk/blob/master/nonce/src/versions.rs)
- [Signing ceremony](signing-ceremony.md), [Governance and keys](governance-and-keys.md)
